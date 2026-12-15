use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::atomic_write_bytes;
use crate::hash::hash_file_quick_xor;
use crate::types::SyncItemState;

pub const STUB_SUFFIX: &str = ".odstub";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StubFile {
    pub version: u32,
    pub item_id: String,
    pub remote_path: String,
    pub original_name: String,
    pub size: u64,
    pub e_tag: String,
    pub quick_xor_hash: String,
    pub last_modified: String,
}

#[derive(Debug)]
pub enum OnDemandError {
    Io(std::io::Error),
    Parse(String),
    UnsyncedLocalChanges,
    NotTrackedInCloud,
}

impl fmt::Display for OnDemandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OnDemandError::Io(e) => write!(f, "ファイルI/Oエラー: {}", e),
            OnDemandError::Parse(s) => write!(f, "スタブ解析エラー: {}", s),
            OnDemandError::UnsyncedLocalChanges => {
                write!(
                    f,
                    "ローカルに未同期の変更があるため空き領域化を中止しました。先に同期を完了してください。"
                )
            }
            OnDemandError::NotTrackedInCloud => {
                write!(f, "クラウドに同期済みのファイルではないためオンラインのみ化できません。")
            }
        }
    }
}

impl From<std::io::Error> for OnDemandError {
    fn from(value: std::io::Error) -> Self {
        OnDemandError::Io(value)
    }
}

pub fn is_stub_path(path: &Path) -> bool {
    let name = match path.file_name().and_then(|s| s.to_str()) {
        Some(n) => n,
        None => return false,
    };

    name.to_ascii_lowercase().ends_with(STUB_SUFFIX)
}

pub fn to_stub_path(real_path: &Path) -> PathBuf {
    let mut os = real_path.as_os_str().to_os_string();
    os.push(STUB_SUFFIX);
    PathBuf::from(os)
}

pub fn strip_stub_suffix(stub_path: &Path) -> Option<PathBuf> {
    if !is_stub_path(stub_path) {
        return None;
    }

    let name = stub_path.file_name()?.to_str()?;
    let trimmed = &name[..name.len() - STUB_SUFFIX.len()];
    if trimmed.is_empty() {
        return None;
    }

    Some(stub_path.with_file_name(trimmed))
}

pub fn write_stub(stub_path: &Path, stub: &StubFile) -> Result<(), OnDemandError> {
    let json = serde_json::to_string_pretty(stub)
        .map_err(|e| OnDemandError::Parse(e.to_string()))?;

    atomic_write_bytes(stub_path, json.as_bytes())?;
    Ok(())
}

pub fn read_stub(stub_path: &Path) -> Result<StubFile, OnDemandError> {
    let text = fs::read_to_string(stub_path)?;
    serde_json::from_str(&text).map_err(|e| OnDemandError::Parse(e.to_string()))
}

pub fn dehydrate_local_file(
    real_path: &Path,
    synced: &SyncItemState,
) -> Result<PathBuf, OnDemandError> {
    if synced.item_id.is_empty() {
        return Err(OnDemandError::NotTrackedInCloud);
    }

    if !synced.quick_xor_hash.is_empty() {
        let local_hash = hash_file_quick_xor(real_path)?;
        if local_hash != synced.quick_xor_hash {
            return Err(OnDemandError::UnsyncedLocalChanges);
        }
    } else {
        let meta = fs::metadata(real_path)?;
        if meta.len() != synced.size {
            return Err(OnDemandError::UnsyncedLocalChanges);
        }
    }

    let original_name = real_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();

    let stub = StubFile {
        version: 1,
        item_id: synced.item_id.clone(),
        remote_path: synced.rel_path.clone(),
        original_name,
        size: synced.size,
        e_tag: synced.e_tag.clone(),
        quick_xor_hash: synced.quick_xor_hash.clone(),
        last_modified: synced.last_modified.clone(),
    };

    let stub_path = to_stub_path(real_path);
    write_stub(&stub_path, &stub)?;
    fs::remove_file(real_path)?;

    Ok(stub_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::PinState;

    #[test]
    fn stub_roundtrip_and_safe_dehydrate() {
        let tmp = std::env::temp_dir().join("kanoayu_od_test_dehydrate");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let real = tmp.join("sample.txt");
        fs::write(&real, b"hello onedrive").unwrap();
        let hash = hash_file_quick_xor(&real).unwrap();

        let synced = SyncItemState {
            item_id: "ITEM123".to_string(),
            rel_path: "sample.txt".to_string(),
            is_folder: false,
            size: 14,
            e_tag: "ETAG1".to_string(),
            quick_xor_hash: hash,
            last_modified: "2026-12-15T00:00:00Z".to_string(),
            pin_state: PinState::Hydrated,
        };

        // Modify locally -> dehydrate MUST refuse!
        fs::write(&real, b"unsynced edit!").unwrap();
        let err = dehydrate_local_file(&real, &synced);
        assert!(matches!(err, Err(OnDemandError::UnsyncedLocalChanges)));
        assert!(real.exists());

        // Restore synced bytes -> dehydrate MUST succeed!
        fs::write(&real, b"hello onedrive").unwrap();
        let stub_path = dehydrate_local_file(&real, &synced).unwrap();
        assert!(!real.exists());
        assert!(stub_path.exists());

        let parsed = read_stub(&stub_path).unwrap();
        assert_eq!(parsed.item_id, "ITEM123");
        assert_eq!(strip_stub_suffix(&stub_path).unwrap(), real);

        let _ = fs::remove_dir_all(&tmp);
    }
}
