use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::types::{SyncMode, ToggleState};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub client_id: String,
    pub tenant: String,
    pub sync_dir: String,
    pub sync_mode: SyncMode,
    pub poll_interval_secs: u64,
    pub large_file_warn_mb: u64,
    pub auto_start: ToggleState,
    pub custom_ignored_rel_paths: Vec<String>,
    pub always_allowed_rel_paths: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_sync = default_sync_dir()
            .to_string_lossy()
            .into_owned();
        let env_client = env::var("KANOAYU_ONEDRIVE_CLIENT_ID").unwrap_or_default();

        Self {
            client_id: env_client,
            tenant: "common".to_string(),
            sync_dir: default_sync,
            sync_mode: SyncMode::OnDemand,
            poll_interval_secs: 30,
            large_file_warn_mb: 100,
            auto_start: ToggleState::Disabled,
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
