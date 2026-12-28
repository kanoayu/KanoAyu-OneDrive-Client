use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::types::{ClientIdSource, SyncMode, ToggleState};

pub const PUBLIC_OSS_CLIENT_ID: &str = "d50ca740-c83f-4d1b-b616-12c519384f0c";
const MAX_LOG_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub client_id: String,
    #[serde(default = "default_tenant")]
    pub tenant: String,
    #[serde(default = "default_sync_dir_str")]
    pub sync_dir: String,
    #[serde(default = "default_sync_mode")]
    pub sync_mode: SyncMode,
    #[serde(default = "default_poll_secs")]
    pub poll_interval_secs: u64,
    #[serde(default = "default_warn_mb")]
    pub large_file_warn_mb: u64,
    #[serde(default = "default_auto_start")]
    pub auto_start: ToggleState,
    #[serde(default)]
    pub custom_ignored_rel_paths: Vec<String>,
    #[serde(default)]
    pub always_allowed_rel_paths: Vec<String>,
}

fn default_tenant() -> String {
    "common".to_string()
}

fn default_sync_dir_str() -> String {
    default_sync_dir().to_string_lossy().into_owned()
}

fn default_sync_mode() -> SyncMode {
    SyncMode::OnDemand
}

fn default_poll_secs() -> u64 {
    30
}

fn default_warn_mb() -> u64 {
    100
}

fn default_auto_start() -> ToggleState {
    ToggleState::Disabled
}

impl Default for AppConfig {
    fn default() -> Self {
        let env_client = env::var("KANOAYU_ONEDRIVE_CLIENT_ID").unwrap_or_default();

        Self {
            client_id: env_client,
            tenant: default_tenant(),
            sync_dir: default_sync_dir_str(),
            sync_mode: default_sync_mode(),
            poll_interval_secs: default_poll_secs(),
            large_file_warn_mb: default_warn_mb(),
            auto_start: default_auto_start(),
            custom_ignored_rel_paths: Vec::new(),
            always_allowed_rel_paths: Vec::new(),
        }
    }
}

pub fn app_data_dir() -> PathBuf {
    if let Ok(appdata) = env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("KanoAyuOneDrive");
        }
    }

    if let Ok(profile) = env::var("USERPROFILE") {
        if !profile.is_empty() {
            return PathBuf::from(profile)
                .join("AppData")
                .join("Roaming")
                .join("KanoAyuOneDrive");
        }
    }

    PathBuf::from(".").join("KanoAyuOneDriveData")
}

pub fn default_sync_dir() -> PathBuf {
    if let Ok(profile) = env::var("USERPROFILE") {
        if !profile.is_empty() {
            return PathBuf::from(profile).join("OneDrive");
        }
    }

    PathBuf::from("C:\\OneDrive")
}

pub fn resolve_client_id(cfg: &AppConfig) -> (String, ClientIdSource) {
    let custom = cfg.client_id.trim();
    if !custom.is_empty() {
        return (custom.to_string(), ClientIdSource::CustomConfig);
    }

    if let Some(compile_id) = option_env!("KANOAYU_BUILTIN_CLIENT_ID") {
        let trimmed = compile_id.trim();
        if !trimmed.is_empty() {
            return (trimmed.to_string(), ClientIdSource::BundledFile);
        }
    }

    if let Some(file_id) = read_bundled_client_id() {
        return (file_id, ClientIdSource::BundledFile);
    }

    (
        PUBLIC_OSS_CLIENT_ID.to_string(),
        ClientIdSource::BuiltinOssPreset,
    )
}

fn read_bundled_client_id() -> Option<String> {
    let exe = env::current_exe().ok()?;
    let dir = exe.parent()?;
    let path = dir.join("client_id.txt");
    let raw = fs::read_to_string(path).ok()?;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        return Some(trimmed.to_string());
    }

    None
}

pub fn export_bundled_client_id(data_dir: &Path, client_id: &str) -> io::Result<PathBuf> {
    let trimmed = client_id.trim();
    if trimmed.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Client ID が空のため書き出せません",
        ));
    }

    let content = format!(
        "# KanoAyu OneDrive Client bundled Public Client ID\r\n{}\r\n",
        trimmed
    );

    if let Ok(exe) = env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let target = exe_dir.join("client_id.txt");
            if fs::write(&target, content.as_bytes()).is_ok() {
                return Ok(target);
            }
        }
    }

    let fallback = data_dir.join("client_id.txt");
    atomic_write_bytes(&fallback, content.as_bytes())?;
    Ok(fallback)
}

pub fn sync_log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("sync.log")
}

pub fn append_sync_log(data_dir: &Path, line: &str) {
    let _ = fs::create_dir_all(data_dir);
    let path = sync_log_path(data_dir);

    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_LOG_BYTES {
            let backup = data_dir.join("sync.log.old");
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(&path, &backup);
        }
    }

    let mut file = match OpenOptions::new().create(true).append(true).open(&path) {
        Ok(f) => f,
        Err(_) => return,
    };

    let stamp = log_timestamp();
    let _ = writeln!(file, "[{}] {}", stamp, line);
}

fn log_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let jst = secs + 9 * 3600;
    let h = (jst / 3600) % 24;
    let m = (jst / 60) % 60;
    let s = jst % 60;
    format!("{:02}:{:02}:{:02}", h, m, s)
}

pub fn load_config(data_dir: &Path) -> AppConfig {
    let path = data_dir.join("config.json");
    let raw = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(_) => return AppConfig::default(),
    };

    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_config(data_dir: &Path, cfg: &AppConfig) -> io::Result<()> {
    fs::create_dir_all(data_dir)?;

    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let target = data_dir.join("config.json");
    atomic_write_bytes(&target, json.as_bytes())
}

pub fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }

    let tmp_name = format!(
        "{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("data")
    );
    let tmp_path = target.with_file_name(tmp_name);

    fs::write(&tmp_path, bytes)?;

    if target.exists() {
        let _ = fs::remove_file(target);
    }

    fs::rename(&tmp_path, target)
}

pub fn normalize_rel_path(rel_path: &str) -> String {
    rel_path
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string()
}

impl AppConfig {
    pub fn is_always_allowed(&self, rel_path: &str) -> bool {
        let target = normalize_rel_path(rel_path).to_ascii_lowercase();
        self.always_allowed_rel_paths
            .iter()
            .any(|p| normalize_rel_path(p).to_ascii_lowercase() == target)
    }

    pub fn is_custom_ignored(&self, rel_path: &str) -> bool {
        let target = normalize_rel_path(rel_path).to_ascii_lowercase();
        self.custom_ignored_rel_paths
            .iter()
            .any(|p| normalize_rel_path(p).to_ascii_lowercase() == target)
    }

    pub fn add_always_allowed(&mut self, rel_path: &str) {
        let norm = normalize_rel_path(rel_path);
        if self.is_always_allowed(&norm) {
            return;
        }
        self.always_allowed_rel_paths.push(norm);
    }

    pub fn add_custom_ignored(&mut self, rel_path: &str) {
        let norm = normalize_rel_path(rel_path);
        if self.is_custom_ignored(&norm) {
            return;
        }
        self.custom_ignored_rel_paths.push(norm);
    }
}
