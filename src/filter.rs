use crate::config::{normalize_rel_path, AppConfig};
use crate::types::{FilterDecision, ProblemKind, ProblemReport};

pub const ATTR_HIDDEN: u32 = 0x02;
pub const ATTR_SYSTEM: u32 = 0x04;
pub const ATTR_TEMPORARY: u32 = 0x100;

const HARD_IGNORE_EXACT: &[&str] = &[
    "desktop.ini",
    "thumbs.db",
    "ehthumbs.db",
    "ehthumbs_vista.db",
    ".ds_store",
    ".lock",
    "sync_state.json",
    "hiberfil.sys",
    "pagefile.sys",
    "swapfile.sys",
];

const HARD_IGNORE_DIRS: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    "recycler",
    "recycled",
    ".kanoayu-onedrive",
];

const HARD_IGNORE_EXTS: &[&str] = &["tmp", "temp", "part", "crdownload", "odstub"];

const RESERVED_DEVICES: &[&str] = &[
    "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6", "com7",
    "com8", "com9", "lpt0", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

const DATABASE_EXTS: &[&str] = &[
    "pst", "ost", "mdb", "accdb", "laccdb", "sqlite", "sqlite3", "db-wal", "db-shm",
];

const VIRTUAL_DISK_EXTS: &[&str] = &["vhd", "vhdx", "vmdk", "vdi", "qcow2", "iso"];

const ONENOTE_EXTS: &[&str] = &["one", "onetoc2"];

const SHORTCUT_EXTS: &[&str] = &["lnk", "url"];

const DEV_DIRS: &[&str] = &[".git", "node_modules", "target"];

pub fn evaluate_path(
    rel_path: &str,
    file_size: u64,
    win32_attrs: u32,
    cfg: &AppConfig,
) -> FilterDecision {
    let norm = normalize_rel_path(rel_path);
    if norm.is_empty() {
        return FilterDecision::HardIgnore;
    }

    if is_hard_ignored(&norm, win32_attrs, cfg) {
        return FilterDecision::HardIgnore;
    }

    if let Some(name_problem) = check_onedrive_name(&norm) {
        return FilterDecision::NeedsConfirm(name_problem);
    }

    if cfg.is_always_allowed(&norm) {
        return FilterDecision::Allow;
    }

    if let Some(sync_problem) = check_risky_content(&norm, file_size, win32_attrs, cfg) {
        return FilterDecision::NeedsConfirm(sync_problem);
    }

    FilterDecision::Allow
}

pub fn suggest_safe_name(name: &str) -> String {
    let mut cleaned = String::with_capacity(name.len());
    let invalid_chars = ['"', '*', ':', '<', '>', '?', '/', '\\', '|'];

    for ch in name.chars() {
        if invalid_chars.contains(&ch) || ch.is_control() {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }

    let trimmed = cleaned.trim().trim_end_matches('.').to_string();
    if trimmed.is_empty() {
        return "renamed_file".to_string();
    }

    let lower_stem = stem_lowercase(&trimmed);
    if RESERVED_DEVICES.contains(&lower_stem.as_str()) {
        return format!("_{}", trimmed);
    }

    trimmed
}

fn is_hard_ignored(norm: &str, win32_attrs: u32, cfg: &AppConfig) -> bool {
    if (win32_attrs & ATTR_SYSTEM) != 0 || (win32_attrs & ATTR_TEMPORARY) != 0 {
        return true;
    }

    if cfg.is_custom_ignored(norm) {
        return true;
    }

    let segments: Vec<&str> = norm.split('/').collect();
    for &seg in &segments {
        let lower = seg.to_ascii_lowercase();
        if HARD_IGNORE_DIRS.contains(&lower.as_str()) {
            return true;
        }
    }

    let file_name = segments.last().copied().unwrap_or_default();
    let lower_name = file_name.to_ascii_lowercase();

    if HARD_IGNORE_EXACT.contains(&lower_name.as_str()) {
        return true;
    }

    if lower_name.starts_with("~$")
        || lower_name.starts_with(".~lock.")
        || lower_name.starts_with("._")
    {
        return true;
    }

    if let Some(ext) = extension_lowercase(&lower_name) {
        if HARD_IGNORE_EXTS.contains(&ext.as_str()) {
            return true;
        }
    }

    false
}

fn check_onedrive_name(norm: &str) -> Option<ProblemReport> {
    if norm.chars().count() > 400 {
        return Some(ProblemReport {
            kind: ProblemKind::PathTooLong,
            reason_ja: "OneDriveのパス長上限(400文字)を超えているため同期エラーになります。"
                .to_string(),
            suggested_name: None,
        });
    }

    let file_name = norm.rsplit('/').next().unwrap_or(norm);
    let invalid_chars = ['"', '*', ':', '<', '>', '?', '\\', '|'];

    if file_name.starts_with(' ')
        || file_name.ends_with(' ')
        || file_name.ends_with('.')
        || file_name.chars().any(|c| invalid_chars.contains(&c) || c.is_control())
    {
        return Some(ProblemReport {
            kind: ProblemKind::InvalidName,
            reason_ja: "OneDriveで使用できない文字、または先頭・末尾の空白/ピリオドが含まれています。"
                .to_string(),
            suggested_name: Some(suggest_safe_name(file_name)),
        });
    }

    let lower_name = file_name.to_ascii_lowercase();
    let lower_stem = stem_lowercase(&lower_name);

    if RESERVED_DEVICES.contains(&lower_stem.as_str()) || lower_name.starts_with("_vti_") {
        return Some(ProblemReport {
            kind: ProblemKind::ReservedName,
            reason_ja: "Windows/OneDriveの予約語(CON/NUL/_vti_等)のためアップロード時に失敗します。"
                .to_string(),
            suggested_name: Some(suggest_safe_name(file_name)),
        });
    }

    None
}

fn check_risky_content(
    norm: &str,
    file_size: u64,
    win32_attrs: u32,
    cfg: &AppConfig,
) -> Option<ProblemReport> {
    for seg in norm.split('/') {
        let lower = seg.to_ascii_lowercase();
        if DEV_DIRS.contains(&lower.as_str()) {
            return Some(ProblemReport {
                kind: ProblemKind::DevDirectory,
                reason_ja: "開発用ディレクトリ(.git/node_modules/target)の同期は大量競合やリポジトリ破損の原因になります。"
                    .to_string(),
                suggested_name: None,
            });
        }
    }

    let file_name = norm.rsplit('/').next().unwrap_or(norm);
    let lower_name = file_name.to_ascii_lowercase();

    if let Some(ext) = extension_lowercase(&lower_name) {
        if DATABASE_EXTS.contains(&ext.as_str()) {
            return Some(ProblemReport {
                kind: ProblemKind::DatabaseFile,
                reason_ja: "データベース/メールファイル(.pst/.sqlite等)は同期中に破損・ロック競合する恐れがあります。"
                    .to_string(),
                suggested_name: None,
            });
        }

        if VIRTUAL_DISK_EXTS.contains(&ext.as_str()) {
            return Some(ProblemReport {
                kind: ProblemKind::VirtualDisk,
                reason_ja: "仮想ディスク/ISOイメージは容量・更新負荷が非常に大きく同期トラブルの原因になります。"
                    .to_string(),
                suggested_name: None,
            });
        }

        if ONENOTE_EXTS.contains(&ext.as_str()) {
            return Some(ProblemReport {
                kind: ProblemKind::OneNoteLocal,
                reason_ja: "ローカルのOneNote(.one)を直接アップロードするとOneDrive側でノート破損が起きやすくなります。"
                    .to_string(),
                suggested_name: None,
            });
        }

        if SHORTCUT_EXTS.contains(&ext.as_str()) {
            return Some(ProblemReport {
                kind: ProblemKind::ShortcutFile,
                reason_ja: "ショートカット(.lnk/.url)は別PC環境と同期するとリンク切れや競合を起こします。"
                    .to_string(),
                suggested_name: None,
            });
        }
    }

    if (win32_attrs & ATTR_HIDDEN) != 0 {
        return Some(ProblemReport {
            kind: ProblemKind::HiddenFile,
            reason_ja: "隠し属性(Hidden)が付いたファイルです。意図せず環境依存ファイルを上げる前に確認してください。"
                .to_string(),
            suggested_name: None,
        });
    }

    let warn_bytes = cfg.large_file_warn_mb.saturating_mul(1024 * 1024);
    if warn_bytes > 0 && file_size >= warn_bytes {
        let mb = file_size / (1024 * 1024);
        return Some(ProblemReport {
            kind: ProblemKind::LargeFile,
            reason_ja: format!(
                "大容量ファイル({} MB)のため、帯域や容量消費を防ぐためアップロード前に確認します。",
                mb
            ),
            suggested_name: None,
        });
    }

    None
}

fn extension_lowercase(lower_name: &str) -> Option<String> {
    let idx = lower_name.rfind('.')?;
    if idx + 1 >= lower_name.len() {
        return None;
    }

    Some(lower_name[idx + 1..].to_string())
}

fn stem_lowercase(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    match lower.find('.') {
        Some(idx) => lower[..idx].to_string(),
        None => lower,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_files_are_hard_ignored() {
        let cfg = AppConfig::default();

        assert_eq!(evaluate_path("desktop.ini", 120, 0, &cfg), FilterDecision::HardIgnore);
        assert_eq!(evaluate_path("Docs/DESKTOP.INI", 120, 0, &cfg), FilterDecision::HardIgnore);
        assert_eq!(evaluate_path("Photos/Thumbs.db", 2048, 0, &cfg), FilterDecision::HardIgnore);
        assert_eq!(evaluate_path("$RECYCLE.BIN/del.txt", 10, 0, &cfg), FilterDecision::HardIgnore);
        assert_eq!(evaluate_path("~$Report.docx", 162, 0, &cfg), FilterDecision::HardIgnore);
        assert_eq!(evaluate_path(".~lock.sheet.ods#", 64, 0, &cfg), FilterDecision::HardIgnore);
        assert_eq!(evaluate_path("memo.txt.odstub", 200, 0, &cfg), FilterDecision::HardIgnore);
        assert_eq!(
            evaluate_path("bootstat.dat", 512, ATTR_SYSTEM, &cfg),
            FilterDecision::HardIgnore
        );
    }

    #[test]
    fn problematic_files_require_confirmation() {
        let cfg = AppConfig::default();

        assert!(matches!(
            evaluate_path("Mail/outlook.pst", 1024, 0, &cfg),
            FilterDecision::NeedsConfirm(r) if r.kind == ProblemKind::DatabaseFile
        ));
        assert!(matches!(
            evaluate_path("Desktop/App.lnk", 1024, 0, &cfg),
            FilterDecision::NeedsConfirm(r) if r.kind == ProblemKind::ShortcutFile
        ));
        assert!(matches!(
            evaluate_path("VM/librent.vhdx", 1024, 0, &cfg),
            FilterDecision::NeedsConfirm(r) if r.kind == ProblemKind::VirtualDisk
        ));
        assert!(matches!(
            evaluate_path("Notes/CON.txt", 100, 0, &cfg),
            FilterDecision::NeedsConfirm(r) if r.kind == ProblemKind::ReservedName
        ));
        assert!(matches!(
            evaluate_path("Notes/badname.", 100, 0, &cfg),
            FilterDecision::NeedsConfirm(r) if r.kind == ProblemKind::InvalidName
        ));
        assert!(matches!(
            evaluate_path("Video/movie.mp4", 150 * 1024 * 1024, 0, &cfg),
            FilterDecision::NeedsConfirm(r) if r.kind == ProblemKind::LargeFile
        ));
    }

    #[test]
    fn normal_files_are_allowed() {
        let cfg = AppConfig::default();

        assert_eq!(evaluate_path("Docs/report.docx", 4096, 0, &cfg), FilterDecision::Allow);
        assert_eq!(evaluate_path("Images/photo.png", 102400, 0, &cfg), FilterDecision::Allow);
    }
}
