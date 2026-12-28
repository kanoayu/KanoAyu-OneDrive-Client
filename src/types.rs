use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncMode {
    OnDemand,
    FullSync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinState {
    OnlineOnly,
    Hydrated,
    AlwaysKeep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineStatus {
    Idle,
    Syncing,
    Paused,
    NeedsAttention,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToggleState {
    Enabled,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientIdSource {
    CustomConfig,
    BundledFile,
    BuiltinOssPreset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthPkceMode {
    WithPkce,
    StandardNative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryOp {
    Register,
    Unregister,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAction {
    AllowOnce,
    AlwaysAllow,
    ExcludeForever,
    AutoRenameAndAllow,
    DecideLater,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProblemKind {
    InvalidName,
    ReservedName,
    PathTooLong,
    DatabaseFile,
    VirtualDisk,
    OneNoteLocal,
    ShortcutFile,
    DevDirectory,
    HiddenFile,
    LargeFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemReport {
    pub kind: ProblemKind,
    pub reason_ja: String,
    pub suggested_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterDecision {
    Allow,
    HardIgnore,
    NeedsConfirm(ProblemReport),
}

#[derive(Debug, Clone)]
pub struct PendingApprovalItem {
    pub rel_path: String,
    pub file_size: u64,
    pub report: ProblemReport,
}

#[derive(Debug, Clone)]
pub struct ActivityEntry {
    pub timestamp: String,
    pub rel_path: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncItemState {
    pub item_id: String,
    pub rel_path: String,
    pub is_folder: bool,
    pub size: u64,
    pub e_tag: String,
    pub quick_xor_hash: String,
    pub last_modified: String,
    pub pin_state: PinState,
}

#[derive(Debug, Clone, Default)]
pub struct DriveQuota {
    pub owner_name: String,
    pub used_bytes: u64,
    pub total_bytes: u64,
}

impl ProblemKind {
    pub fn label_ja(self) -> &'static str {
        match self {
            ProblemKind::InvalidName => "OneDrive非対応文字・末尾記号",
            ProblemKind::ReservedName => "予約済みデバイス名",
            ProblemKind::PathTooLong => "パス長上限超過",
            ProblemKind::DatabaseFile => "データベース/メールファイル",
            ProblemKind::VirtualDisk => "仮想ディスク/大容量イメージ",
            ProblemKind::OneNoteLocal => "ローカルOneNoteファイル",
            ProblemKind::ShortcutFile => "ショートカットファイル",
            ProblemKind::DevDirectory => "開発・ビルド用ディレクトリ",
            ProblemKind::HiddenFile => "隠しファイル",
            ProblemKind::LargeFile => "大容量ファイル",
        }
    }
}

impl PinState {
    pub fn label_ja(self) -> &'static str {
        match self {
            PinState::OnlineOnly => "オンラインのみ (.odstub)",
            PinState::Hydrated => "このデバイスで利用可能",
            PinState::AlwaysKeep => "このデバイス上に常に保持",
        }
    }
}

impl ClientIdSource {
    pub fn label_ja(self) -> &'static str {
        match self {
            ClientIdSource::CustomConfig => "カスタム Entra ID (設定値)",
            ClientIdSource::BundledFile => "配布同梱 Client ID (client_id.txt)",
            ClientIdSource::BuiltinOssPreset => "既定パブリック認証 (Entra ID 不要)",
        }
    }
}
