use std::fmt;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::atomic_write_bytes;
use crate::security::{protect_bytes, unprotect_bytes, PkcePair};
use crate::types::AuthPkceMode;

pub const OAUTH_SCOPES_FULL: &str = "Files.ReadWrite Files.ReadWrite.All User.Read offline_access";
pub const OAUTH_SCOPES_BASIC: &str = "Files.ReadWrite User.Read offline_access";
pub const NATIVE_REDIRECT_URI: &str = "https://login.microsoftonline.com/common/oauth2/nativeclient";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_epoch: u64,
    pub account_name: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub tenant: String,
}

#[derive(Debug, Clone)]
pub struct DeviceCodePrompt {
    pub user_code: String,
    pub verification_uri: String,
    pub device_code: String,
    pub interval_secs: u64,
    pub expires_in: u64,
    #[allow(dead_code)]
    pub message: String,
}

#[derive(Debug)]
pub enum AuthError {
    MissingClientId,
    NotSignedIn,
    Cancelled,
    Timeout,
    StateMismatch,
    Http(String),
    Parse(String),
    Io(String),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuthError::MissingClientId => write!(f, "Client ID が取得できませんでした。"),
            AuthError::NotSignedIn => write!(f, "OneDrive アカウントにサインインしていません。"),
            AuthError::Cancelled => write!(f, "サインインがキャンセルされました。"),
            AuthError::Timeout => write!(f, "サインイン待機がタイムアウトしました。"),
            AuthError::StateMismatch => write!(f, "OAuth state 検証に失敗しました(CSRF保護)。"),
            AuthError::Http(s) => write!(f, "認証通信エラー: {}", s),
            AuthError::Parse(s) => write!(f, "認証レスポンス解析エラー: {}", s),
            AuthError::Io(s) => write!(f, "認証データ保存エラー: {}", s),
        }
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct DeviceCodeResponse {
    user_code: String,
    device_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct ErrorResponse {
    error: Option<String>,
    error_description: Option<String>,
}

pub fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn load_tokens(data_dir: &Path) -> Option<StoredTokens> {
    let path = data_dir.join("auth.dat");
    let raw = fs::read(&path).ok()?;
    let plain = unprotect_bytes(&raw).ok()?;
    serde_json::from_slice(&plain).ok()
}

pub fn save_tokens(data_dir: &Path, tokens: &StoredTokens) -> Result<(), AuthError> {
    let json = serde_json::to_vec(tokens).map_err(|e| AuthError::Parse(e.to_string()))?;
    let protected = protect_bytes(&json).map_err(|e| AuthError::Io(e.to_string()))?;
    let path = data_dir.join("auth.dat");

    atomic_write_bytes(&path, &protected).map_err(|e| AuthError::Io(e.to_string()))
}

pub fn clear_tokens(data_dir: &Path) {
    let path = data_dir.join("auth.dat");
    let _ = fs::remove_file(path);
}

pub fn start_device_code(client_id: &str, tenant: &str) -> Result<DeviceCodePrompt, AuthError> {
    let cid = validate_client_id(client_id)?;
    let url = format!(
        "https://login.microsoftonline.com/{}/oauth2/v2.0/devicecode",
        sanitize_tenant(tenant)
    );

    let first = ureq::post(&url)
        .timeout(Duration::from_secs(30))
        .send_form(&[("client_id", cid), ("scope", OAUTH_SCOPES_FULL)]);

    let parsed: DeviceCodeResponse = match read_json_response(first) {
        Ok(ok) => ok,
        Err(AuthError::Http(msg)) if is_scope_error(&msg) => {
            let retry = ureq::post(&url)
                .timeout(Duration::from_secs(30))
                .send_form(&[("client_id", cid), ("scope", OAUTH_SCOPES_BASIC)]);
            read_json_response(retry)?
        }
        Err(e) => return Err(e),
    };

    Ok(DeviceCodePrompt {
        user_code: parsed.user_code,
        verification_uri: parsed.verification_uri,
        device_code: parsed.device_code,
        interval_secs: parsed.interval.unwrap_or(5).max(3),
        expires_in: parsed.expires_in,
        message: parsed.message.unwrap_or_default(),
    })
}

pub fn poll_device_token(
    client_id: &str,
    tenant: &str,
    prompt: &DeviceCodePrompt,
    cancel_flag: &AtomicBool,
) -> Result<StoredTokens, AuthError> {
    let cid = validate_client_id(client_id)?;
    let t = sanitize_tenant(tenant);
    let url = token_endpoint(t);
    let deadline = now_epoch_secs().saturating_add(prompt.expires_in);
    let mut interval = prompt.interval_secs.max(3);

    while now_epoch_secs() < deadline {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(AuthError::Cancelled);
        }

        thread::sleep(Duration::from_secs(interval));

        if cancel_flag.load(Ordering::Relaxed) {
            return Err(AuthError::Cancelled);
        }

        let resp = ureq::post(&url)
            .timeout(Duration::from_secs(30))
            .send_form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", cid),
                ("device_code", prompt.device_code.as_str()),
            ]);

        match resp {
            Ok(ok_resp) => {
                let body: TokenResponse = ok_resp
                    .into_json()
                    .map_err(|e| AuthError::Parse(e.to_string()))?;
                return Ok(tokens_from_response(body, None, cid, t));
            }
            Err(ureq::Error::Status(_, err_resp)) => {
                let err_obj: ErrorResponse = err_resp.into_json().unwrap_or(ErrorResponse {
                    error: None,
                    error_description: None,
                });
                let code = err_obj.error.as_deref().unwrap_or("");

                if code == "authorization_pending" {
                    continue;
                }

                if code == "slow_down" {
                    interval = interval.saturating_add(5);
                    continue;
                }

                let desc = err_obj
                    .error_description
                    .unwrap_or_else(|| code.to_string());
                return Err(AuthError::Http(desc));
            }
            Err(e) => return Err(AuthError::Http(e.to_string())),
        }
    }

    Err(AuthError::Timeout)
}

pub fn build_authorize_url(
    client_id: &str,
    tenant: &str,
    redirect_uri: &str,
    pkce: &PkcePair,
    mode: AuthPkceMode,
) -> Result<String, AuthError> {
    let cid = validate_client_id(client_id)?;
    let base = format!(
        "https://login.microsoftonline.com/{}/oauth2/v2.0/authorize?client_id={}&response_type=code&redirect_uri={}&response_mode=query&scope={}&state={}",
        sanitize_tenant(tenant),
        urlencoding::encode(cid),
        urlencoding::encode(redirect_uri),
        urlencoding::encode(OAUTH_SCOPES_FULL),
        urlencoding::encode(&pkce.state),
    );

    if mode == AuthPkceMode::StandardNative {
        return Ok(base);
    }

    Ok(format!(
        "{}&code_challenge={}&code_challenge_method=S256",
        base,
        urlencoding::encode(&pkce.challenge),
    ))
}

pub fn run_loopback_pkce(
    client_id: &str,
    tenant: &str,
    open_browser: impl FnOnce(&str),
) -> Result<StoredTokens, AuthError> {
    let cid = validate_client_id(client_id)?;
    let t = sanitize_tenant(tenant);
    let pkce = PkcePair::generate().map_err(|e| AuthError::Io(e.to_string()))?;

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| AuthError::Io(format!("ローカル待受失敗: {}", e)))?;
    let port = listener
        .local_addr()
        .map_err(|e| AuthError::Io(e.to_string()))?
        .port();

    listener
        .set_nonblocking(true)
        .map_err(|e| AuthError::Io(e.to_string()))?;

    let redirect_uri = format!("http://localhost:{}/", port);
    let auth_url = build_authorize_url(cid, t, &redirect_uri, &pkce, AuthPkceMode::WithPkce)?;
    open_browser(&auth_url);

    let callback_target = wait_loopback_request(&listener, 180)?;
    let (code, state) = parse_callback_query(&callback_target)?;

    if state != pkce.state {
        return Err(AuthError::StateMismatch);
    }

    exchange_auth_code(cid, t, &code, &redirect_uri, Some(&pkce.verifier))
}

pub fn complete_manual_paste(
    client_id: &str,
    tenant: &str,
    pasted_url: &str,
    pkce: &PkcePair,
    mode: AuthPkceMode,
) -> Result<StoredTokens, AuthError> {
    let cid = validate_client_id(client_id)?;
    let t = sanitize_tenant(tenant);
    let (code, state) = parse_callback_query(pasted_url.trim())?;

    if !state.is_empty() && state != pkce.state {
        return Err(AuthError::StateMismatch);
    }

    let verifier = match mode {
        AuthPkceMode::WithPkce => Some(pkce.verifier.as_str()),
        AuthPkceMode::StandardNative => None,
    };

    exchange_auth_code(cid, t, &code, NATIVE_REDIRECT_URI, verifier)
}

pub fn ensure_fresh_token(
    data_dir: &Path,
    fallback_client_id: &str,
    fallback_tenant: &str,
) -> Result<StoredTokens, AuthError> {
    let existing = load_tokens(data_dir).ok_or(AuthError::NotSignedIn)?;
    let now = now_epoch_secs();

    if existing.expires_at_epoch > now.saturating_add(120) {
        return Ok(existing);
    }

    if existing.refresh_token.is_empty() {
        return Err(AuthError::NotSignedIn);
    }

    let cid_str = if !existing.client_id.trim().is_empty() {
        existing.client_id.trim()
    } else {
        fallback_client_id.trim()
    };
    let cid = validate_client_id(cid_str)?;

    let tenant_str = if !existing.tenant.trim().is_empty() {
        existing.tenant.trim()
    } else {
        fallback_tenant.trim()
    };
    let t = sanitize_tenant(tenant_str);
    let url = token_endpoint(t);

    let first = ureq::post(&url)
        .timeout(Duration::from_secs(30))
        .send_form(&[
            ("client_id", cid),
            ("scope", OAUTH_SCOPES_FULL),
            ("refresh_token", existing.refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ]);

    let body: TokenResponse = match read_json_response(first) {
        Ok(ok) => ok,
        Err(AuthError::Http(msg)) if is_scope_error(&msg) => {
            let retry = ureq::post(&url)
                .timeout(Duration::from_secs(30))
                .send_form(&[
                    ("client_id", cid),
                    ("scope", OAUTH_SCOPES_BASIC),
                    ("refresh_token", existing.refresh_token.as_str()),
                    ("grant_type", "refresh_token"),
                ]);
            read_json_response(retry)?
        }
        Err(e) => return Err(e),
    };

    let refreshed = tokens_from_response(body, Some(&existing), cid, t);
    save_tokens(data_dir, &refreshed)?;

    Ok(refreshed)
}

fn exchange_auth_code(
    client_id: &str,
    tenant: &str,
    code: &str,
    redirect_uri: &str,
    verifier: Option<&str>,
) -> Result<StoredTokens, AuthError> {
    let url = token_endpoint(tenant);
    let mut fields = vec![
        ("client_id", client_id),
        ("scope", OAUTH_SCOPES_FULL),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("grant_type", "authorization_code"),
    ];

    if let Some(v) = verifier {
        fields.push(("code_verifier", v));
    }

    let first = ureq::post(&url)
        .timeout(Duration::from_secs(30))
        .send_form(&fields);

    let body: TokenResponse = match read_json_response(first) {
        Ok(ok) => ok,
        Err(AuthError::Http(msg)) if is_scope_error(&msg) => {
            fields[1] = ("scope", OAUTH_SCOPES_BASIC);
            let retry = ureq::post(&url)
                .timeout(Duration::from_secs(30))
                .send_form(&fields);
            read_json_response(retry)?
        }
        Err(e) => return Err(e),
    };

    Ok(tokens_from_response(body, None, client_id, tenant))
}

fn wait_loopback_request(listener: &TcpListener, timeout_secs: u64) -> Result<String, AuthError> {
    let deadline = now_epoch_secs().saturating_add(timeout_secs);

    while now_epoch_secs() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let mut reader = BufReader::new(&stream);
                let mut request_line = String::new();
                let _ = reader.read_line(&mut request_line);

                let html = concat!(
                    "<!DOCTYPE html><html><head><meta charset=\"utf-8\">",
                    "<title>KanoAyu OneDrive Client</title></head>",
                    "<body style=\"font-family:sans-serif;padding:28px;color:#222;\">",
                    "<h2 style=\"color:#0078D4;\">OneDrive サインイン完了</h2>",
                    "<p>このブラウザタブを閉じて、KanoAyu OneDrive Client へお戻りください。</p>",
                    "</body></html>"
                );
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    html.len(),
                    html
                );
                let _ = stream.write_all(reply.as_bytes());
                let _ = stream.flush();

                let path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .to_string();
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(200));
            }
            Err(e) => return Err(AuthError::Io(e.to_string())),
        }
    }

    Err(AuthError::Timeout)
}

pub fn looks_like_native_callback(text: &str) -> bool {
    let t = text.trim();
    t.contains("nativeclient") && t.contains("code=")
}

fn parse_callback_query(input: &str) -> Result<(String, String), AuthError> {
    let query = match input.split_once('?') {
        Some((_, q)) => q.split('#').next().unwrap_or(q),
        None => {
            return Err(AuthError::Parse(
                "リダイレクトURLに ?code= が含まれていません".to_string(),
            ))
        }
    };

    let mut code = String::new();
    let mut state = String::new();
    let mut err_msg = String::new();

    for pair in query.split('&') {
        let (k, v) = match pair.split_once('=') {
            Some(kv) => kv,
            None => continue,
        };
        let val = urlencoding::decode(v).unwrap_or_default().into_owned();

        match k {
            "code" => code = val,
            "state" => state = val,
            "error_description" | "error" if err_msg.is_empty() => err_msg = val,
            _ => {}
        }
    }

    if !err_msg.is_empty() {
        return Err(AuthError::Http(err_msg));
    }

    if code.is_empty() {
        return Err(AuthError::Parse(
            "認証コード(code)を取得できませんでした".to_string(),
        ));
    }

    Ok((code, state))
}

fn tokens_from_response(
    resp: TokenResponse,
    prev: Option<&StoredTokens>,
    client_id: &str,
    tenant: &str,
) -> StoredTokens {
    let expires_in = resp.expires_in.unwrap_or(3600);
    let refresh = resp
        .refresh_token
        .or_else(|| prev.map(|p| p.refresh_token.clone()))
        .unwrap_or_default();
    let account = prev.map(|p| p.account_name.clone()).unwrap_or_default();

    StoredTokens {
        access_token: resp.access_token,
        refresh_token: refresh,
        expires_at_epoch: now_epoch_secs().saturating_add(expires_in),
        account_name: account,
        client_id: client_id.to_string(),
        tenant: tenant.to_string(),
    }
}

fn read_json_response<T: for<'de> Deserialize<'de>>(
    resp: Result<ureq::Response, ureq::Error>,
) -> Result<T, AuthError> {
    match resp {
        Ok(ok) => ok.into_json().map_err(|e| AuthError::Parse(e.to_string())),
        Err(ureq::Error::Status(code, err_resp)) => {
            let text = err_resp.into_string().unwrap_or_default();
            Err(AuthError::Http(format!("HTTP {}: {}", code, text)))
        }
        Err(e) => Err(AuthError::Http(e.to_string())),
    }
}

fn is_scope_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("invalid_scope") || lower.contains("aadsts70011")
}

fn validate_client_id(client_id: &str) -> Result<&str, AuthError> {
    let trimmed = client_id.trim();
    if trimmed.is_empty() {
        return Err(AuthError::MissingClientId);
    }

    Ok(trimmed)
}

fn sanitize_tenant(tenant: &str) -> &str {
    let t = tenant.trim();
    if t.is_empty() {
        return "common";
    }

    t
}

fn token_endpoint(tenant: &str) -> String {
    format!(
        "https://login.microsoftonline.com/{}/oauth2/v2.0/token",
        sanitize_tenant(tenant)
    )
}
