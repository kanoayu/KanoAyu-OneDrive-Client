use std::env;
use std::fmt;
use std::path::{Path, PathBuf};
use std::ptr;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

const DPAPI_MAGIC: &[u8; 4] = b"KDP1";
const FALLBACK_MAGIC: &[u8; 4] = b"KFB1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityError {
    InvalidSegment(String),
    PathEscapesRoot,
    CryptoFailure(String),
}

impl fmt::Display for SecurityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SecurityError::InvalidSegment(s) => write!(f, "不正なパス要素: {}", s),
            SecurityError::PathEscapesRoot => write!(f, "同期フォルダー外へのパスを拒否しました"),
            SecurityError::CryptoFailure(s) => write!(f, "暗号化処理エラー: {}", s),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

impl PkcePair {
    pub fn generate() -> Result<Self, SecurityError> {
        let mut ver_bytes = [0u8; 32];
        let mut st_bytes = [0u8; 24];

        getrandom::getrandom(&mut ver_bytes)
            .map_err(|e| SecurityError::CryptoFailure(e.to_string()))?;
        getrandom::getrandom(&mut st_bytes)
            .map_err(|e| SecurityError::CryptoFailure(e.to_string()))?;

        let verifier = URL_SAFE_NO_PAD.encode(ver_bytes);
        let challenge = derive_pkce_s256(&verifier);
        let state = URL_SAFE_NO_PAD.encode(st_bytes);

        Ok(Self {
            verifier,
            challenge,
            state,
        })
    }
}

pub fn derive_pkce_s256(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

pub fn validate_remote_name(segment: &str) -> Result<(), SecurityError> {
    if segment.is_empty() || segment == "." || segment == ".." {
        return Err(SecurityError::InvalidSegment(segment.to_string()));
    }

    let forbidden = ['/', '\\', ':', '\0'];
    if segment.chars().any(|c| forbidden.contains(&c)) {
        return Err(SecurityError::InvalidSegment(segment.to_string()));
    }

    Ok(())
}

pub fn safe_join_sync_path(
    sync_root: &Path,
    segments: &[String],
) -> Result<PathBuf, SecurityError> {
    let mut joined = sync_root.to_path_buf();

    for seg in segments {
        validate_remote_name(seg)?;
        joined.push(seg);
    }

    if !joined.starts_with(sync_root) {
        return Err(SecurityError::PathEscapesRoot);
    }

    Ok(joined)
}

pub fn protect_bytes(plain: &[u8]) -> Result<Vec<u8>, SecurityError> {
    if let Ok(dpapi) = dpapi_encrypt(plain) {
        let mut out = Vec::with_capacity(4 + dpapi.len());
        out.extend_from_slice(DPAPI_MAGIC);
        out.extend_from_slice(&dpapi);
        return Ok(out);
    }

    let masked = fallback_xor_cipher(plain);
    let mut out = Vec::with_capacity(4 + masked.len());
    out.extend_from_slice(FALLBACK_MAGIC);
    out.extend_from_slice(&masked);
    Ok(out)
}

pub fn unprotect_bytes(blob: &[u8]) -> Result<Vec<u8>, SecurityError> {
    if blob.len() < 4 {
        return Err(SecurityError::CryptoFailure("認証データが短すぎます".to_string()));
    }

    let magic = &blob[..4];
    let body = &blob[4..];

    if magic == DPAPI_MAGIC {
        return dpapi_decrypt(body);
    }

    if magic == FALLBACK_MAGIC {
        return Ok(fallback_xor_cipher(body));
    }

    Err(SecurityError::CryptoFailure("不明な暗号化ヘッダーです".to_string()))
}

fn dpapi_encrypt(plain: &[u8]) -> Result<Vec<u8>, SecurityError> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &input,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };

    if ok == 0 || output.pbData.is_null() {
        return Err(SecurityError::CryptoFailure("DPAPI encrypt failed".to_string()));
    }

    let slice = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) };
    let result = slice.to_vec();

    unsafe {
        LocalFree(output.pbData as _);
    }

    Ok(result)
}

fn dpapi_decrypt(cipher: &[u8]) -> Result<Vec<u8>, SecurityError> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &input,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };

    if ok == 0 || output.pbData.is_null() {
        return Err(SecurityError::CryptoFailure("DPAPI decrypt failed".to_string()));
    }

    let slice = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) };
    let result = slice.to_vec();

    unsafe {
        LocalFree(output.pbData as _);
    }

    Ok(result)
}

fn fallback_xor_cipher(input: &[u8]) -> Vec<u8> {
    let host = env::var("COMPUTERNAME").unwrap_or_else(|_| "LIBERNT".to_string());
    let user = env::var("USERNAME").unwrap_or_else(|_| "USER".to_string());
    let seed = format!("KanoAyuOneDrive::{}::{}", host, user);

    let mut out = Vec::with_capacity(input.len());
    let mut counter: u32 = 0;

    for chunk in input.chunks(32) {
        let mut hasher = Sha256::new();
        hasher.update(seed.as_bytes());
        hasher.update(counter.to_le_bytes());
        let mask = hasher.finalize();

        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ mask[i]);
        }

        counter = counter.wrapping_add(1);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_rfc7636_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(derive_pkce_s256(verifier), expected);
    }

    #[test]
    fn reject_path_traversal() {
        let root = PathBuf::from("C:\\TestOneDrive");
        assert!(safe_join_sync_path(&root, &["..".into(), "evil.exe".into()]).is_err());
        assert!(safe_join_sync_path(&root, &["foo\\..\\bar".into()]).is_err());
        assert!(safe_join_sync_path(&root, &["C:".into(), "win.ini".into()]).is_err());
        assert!(safe_join_sync_path(&root, &["bad\0name".into()]).is_err());

        let valid = safe_join_sync_path(&root, &["Docs".into(), "memo.txt".into()]);
        assert_eq!(valid.unwrap(), root.join("Docs").join("memo.txt"));
    }

    #[test]
    fn dpapi_roundtrip() {
        let secret = b"access_token_sample_12345";
        let enc = protect_bytes(secret).expect("encrypt");
        assert_ne!(enc, secret);

        let dec = unprotect_bytes(&enc).expect("decrypt");
        assert_eq!(dec, secret);
    }
}
