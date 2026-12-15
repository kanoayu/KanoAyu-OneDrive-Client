use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

use crate::auth::{ensure_fresh_token, load_tokens};
use crate::config::{atomic_write_bytes, normalize_rel_path, save_config, AppConfig};
use crate::filter::evaluate_path;
use crate::graph::{self, RemoteDeltaItem};
use crate::hash::hash_file_quick_xor;
use crate::ondemand::{
    dehydrate_local_file, is_stub_path, read_stub, strip_stub_suffix, to_stub_path, write_stub,
    StubFile,
};
use crate::security::safe_join_sync_path;
use crate::types::{
    ActivityEntry, ApprovalAction, DriveQuota, EngineStatus, FilterDecision, PinState,
    SyncItemState, SyncMode, PendingApprovalItem,
};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct SyncStateStore {
    pub delta_link: Option<String>,
    pub items: BTreeMap<String, SyncItemState>,
}

pub struct RuntimeState {
    pub data_dir: PathBuf,
    pub config: AppConfig,
    pub store: SyncStateStore,
    pub status: EngineStatus,
    pub status_text: String,
    pub quota: DriveQuota,
    pub is_signed_in: bool,
    pub is_paused: bool,
    pub pending_approvals: Vec<PendingApprovalItem>,
    pub once_allowed_paths: HashSet<String>,
    pub activities: Vec<ActivityEntry>,
    pub notify_hwnd: usize,
}

pub struct SharedEngine {
    pub state: Arc<Mutex<RuntimeState>>,
    pub wake: Arc<Condvar>,
    pub shutdown: Arc<AtomicBool>,
}

impl SharedEngine {
    pub fn new(data_dir: PathBuf, config: AppConfig) -> Self {
        let store = load_sync_state(&data_dir);
        let is_signed_in = load_tokens(&data_dir).is_some();
        let initial_status = if is_signed_in {
            EngineStatus::Idle
        } else {
            EngineStatus::Offline
        };
        let initial_text = if is_signed_in {
            "最新の状態です".to_string()
        } else {
            "未サインイン（ローカル監視・問題ファイル保護のみ稼働中）".to_string()
        };

        let rt = RuntimeState {
            data_dir,
            config,
            store,
            status: initial_status,
            status_text: initial_text,
            quota: DriveQuota::default(),
            is_signed_in,
            is_paused: false,
            pending_approvals: Vec::new(),
            once_allowed_paths: HashSet::new(),
            activities: Vec::new(),
            notify_hwnd: 0,
        };

        Self {
            state: Arc::new(Mutex::new(rt)),
            wake: Arc::new(Condvar::new()),
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn trigger_sync(&self) {
        self.wake.notify_all();
    }

    pub fn record_activity(&self, rel_path: &str, summary: &str) {
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(_) => return,
        };

        push_activity(&mut guard, rel_path, summary);
    }

    pub fn start_workers(self: &Arc<Self>, on_ui_notify: impl Fn(usize, u32) + Send + Sync + 'static) {
        let engine_sync = Arc::clone(self);
        let notifier = Arc::new(on_ui_notify);
        let notifier_sync = Arc::clone(&notifier);

        thread::spawn(move || {
            run_sync_loop(engine_sync, notifier_sync);
        });

        let engine_watch = Arc::clone(self);
        thread::spawn(move || {
            run_fs_watcher(engine_watch);
        });
    }

    pub fn apply_approval(&self, rel_path: &str, action: ApprovalAction) -> Result<String, String> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "状態ロック取得失敗".to_string())?;

        let norm = normalize_rel_path(rel_path);
        let idx = guard
            .pending_approvals
            .iter()
            .position(|p| normalize_rel_path(&p.rel_path) == norm);

        let item = match idx {
            Some(i) => guard.pending_approvals.remove(i),
            None => return Ok("対象項目は既に処理済みです".to_string()),
        };

        match action {
            ApprovalAction::DecideLater => {
                guard.pending_approvals.push(item);
                return Ok("保留のままにしました".to_string());
            }
            ApprovalAction::AllowOnce => {
                guard.once_allowed_paths.insert(norm.clone());
                push_activity(&mut guard, &norm, "今回のみアップロードを許可しました");
            }
            ApprovalAction::AlwaysAllow => {
                guard.config.add_always_allowed(&norm);
                let _ = save_config(&guard.data_dir, &guard.config);
                push_activity(&mut guard, &norm, "常にアップロード許可リストへ追加");
            }
            ApprovalAction::ExcludeForever => {
                guard.config.add_custom_ignored(&norm);
                let _ = save_config(&guard.data_dir, &guard.config);
                push_activity(&mut guard, &norm, "除外リストへ追加（アップロードしません）");
            }
            ApprovalAction::AutoRenameAndAllow => {
                let renamed = rename_problem_file(&guard.config.sync_dir, &item)?;
                guard.once_allowed_paths.insert(renamed.clone());
                push_activity(
                    &mut guard,
                    &renamed,
                    "安全なファイル名へリネームしてアップロード許可",
                );
            }
        }

        drop(guard);
        self.trigger_sync();
        Ok("処理しました".to_string())
    }
}

pub const UI_MSG_STATE_CHANGED: u32 = 1;
pub const UI_MSG_NEEDS_CONFIRM: u32 = 2;

pub fn load_sync_state(data_dir: &Path) -> SyncStateStore {
    let path = data_dir.join("sync_state.json");
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => return SyncStateStore::default(),
    };

    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_sync_state(data_dir: &Path, store: &SyncStateStore) {
    if let Ok(json) = serde_json::to_string_pretty(store) {
        let path = data_dir.join("sync_state.json");
        let _ = atomic_write_bytes(&path, json.as_bytes());
    }
}

fn run_sync_loop(engine: Arc<SharedEngine>, notifier: Arc<dyn Fn(usize, u32) + Send + Sync>) {
    loop {
        if engine.shutdown.load(Ordering::Relaxed) {
            break;
        }

        let (interval, paused, hwnd) = {
            let g = engine.state.lock().unwrap();
            (g.config.poll_interval_secs.max(10), g.is_paused, g.notify_hwnd)
        };

        if !paused {
            let had_new_confirm = run_one_sync_cycle(&engine);
            let current_hwnd = engine.state.lock().unwrap().notify_hwnd;
            let target_hwnd = if current_hwnd != 0 { current_hwnd } else { hwnd };

            notifier(target_hwnd, UI_MSG_STATE_CHANGED);
            if had_new_confirm {
                notifier(target_hwnd, UI_MSG_NEEDS_CONFIRM);
            }
        }

        let guard = engine.state.lock().unwrap();
        let _ = engine
            .wake
            .wait_timeout(guard, Duration::from_secs(interval));
    }
}

fn run_fs_watcher(engine: Arc<SharedEngine>) {
    let sync_dir = {
        let g = engine.state.lock().unwrap();
        PathBuf::from(&g.config.sync_dir)
    };

    let _ = fs::create_dir_all(&sync_dir);
    let wide: Vec<u16> = sync_dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let handle: HANDLE = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };

    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return;
    }

    let mut buffer = [0u8; 8192];
    let filter_flags = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE;

    while !engine.shutdown.load(Ordering::Relaxed) {
        let mut bytes_returned = 0u32;
        let ok = unsafe {
            ReadDirectoryChangesW(
                handle,
                buffer.as_mut_ptr() as *mut _,
                buffer.len() as u32,
                1,
                filter_flags,
                &mut bytes_returned,
                std::ptr::null_mut(),
                None,
            )
        };

        if ok == 0 {
            // Gracefully fall back to periodic tree scanner on ReactOS/LiberNT filesystems
            break;
        }

        if bytes_returned > 0 {
            thread::sleep(Duration::from_millis(600));
            engine.trigger_sync();
        }
    }

    unsafe {
        CloseHandle(handle);
    }
}

pub fn scan_local_and_filter(
    sync_root: &Path,
    cfg: &AppConfig,
    once_allowed: &HashSet<String>,
) -> (Vec<(String, PathBuf, u64)>, Vec<PendingApprovalItem>) {
    let mut allowed = Vec::new();
    let mut needs_confirm = Vec::new();

    if !sync_root.exists() {
        let _ = fs::create_dir_all(sync_root);
        return (allowed, needs_confirm);
    }

    walk_local_dir(sync_root, sync_root, cfg, once_allowed, &mut allowed, &mut needs_confirm);
    (allowed, needs_confirm)
}

fn walk_local_dir(
    root: &Path,
    dir: &Path,
    cfg: &AppConfig,
    once_allowed: &HashSet<String>,
    allowed: &mut Vec<(String, PathBuf, u64)>,
    needs_confirm: &mut Vec<PendingApprovalItem>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let rel = match path.strip_prefix(root) {
            Ok(r) => normalize_rel_path(&r.to_string_lossy()),
            Err(_) => continue,
        };

        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };

        let attrs = meta.file_attributes();

        if meta.is_dir() {
            match evaluate_path(&rel, 0, attrs, cfg) {
                FilterDecision::HardIgnore => continue,
                FilterDecision::NeedsConfirm(report) => {
                    if !once_allowed.contains(&rel) {
                        needs_confirm.push(PendingApprovalItem {
                            rel_path: rel,
                            file_size: 0,
                            report,
                        });
                        continue;
                    }
                }
                FilterDecision::Allow => {}
            }

            walk_local_dir(root, &path, cfg, once_allowed, allowed, needs_confirm);
            continue;
        }

        if is_stub_path(&path) {
            continue;
        }

        let size = meta.len();
        match evaluate_path(&rel, size, attrs, cfg) {
            FilterDecision::HardIgnore => continue,
            FilterDecision::NeedsConfirm(report) => {
                if once_allowed.contains(&rel) {
                    allowed.push((rel, path, size));
                } else {
                    needs_confirm.push(PendingApprovalItem {
                        rel_path: rel,
                        file_size: size,
                        report,
                    });
                }
            }
            FilterDecision::Allow => {
                allowed.push((rel, path, size));
            }
        }
    }
}

fn run_one_sync_cycle(engine: &SharedEngine) -> bool {
    let (data_dir, cfg, once_allowed) = {
        let mut g = engine.state.lock().unwrap();
        g.status = EngineStatus::Syncing;
        g.status_text = "同期チェック中...".to_string();
        (
            g.data_dir.clone(),
            g.config.clone(),
            g.once_allowed_paths.clone(),
        )
    };

    let sync_root = PathBuf::from(&cfg.sync_dir);
    let (upload_candidates, found_confirm) = scan_local_and_filter(&sync_root, &cfg, &once_allowed);

    let mut has_new_confirm = false;
    {
        let mut g = engine.state.lock().unwrap();
        let prev_set: HashSet<String> = g
            .pending_approvals
            .iter()
            .map(|p| p.rel_path.clone())
            .collect();

        for item in &found_confirm {
            if !prev_set.contains(&item.rel_path) {
                has_new_confirm = true;
                push_activity(
                    &mut g,
                    &item.rel_path,
                    &format!("確認待ち: {}", item.report.kind.label_ja()),
                );
            }
        }

        g.pending_approvals = found_confirm;
    }

    let token_res = ensure_fresh_token(&data_dir, &cfg.client_id, &cfg.tenant);
    let tokens = match token_res {
        Ok(t) => t,
        Err(_) => {
            let mut g = engine.state.lock().unwrap();
            g.is_signed_in = false;
            update_idle_status(&mut g, "未サインイン（ローカル問題ファイル保護が稼働中）");
            return has_new_confirm;
        }
    };

    {
        let mut g = engine.state.lock().unwrap();
        g.is_signed_in = true;
    }

    if let Ok(quota) = graph::get_drive_info(&tokens.access_token) {
        let mut g = engine.state.lock().unwrap();
        g.quota = quota;
    }

    let delta_link = engine.state.lock().unwrap().store.delta_link.clone();
    if let Ok((remote_items, new_delta)) =
        graph::fetch_delta(&tokens.access_token, delta_link.as_deref())
    {
        apply_remote_delta(engine, &tokens.access_token, &sync_root, &cfg, remote_items);

        let mut g = engine.state.lock().unwrap();
        if !new_delta.is_empty() {
            g.store.delta_link = Some(new_delta);
        }
        save_sync_state(&data_dir, &g.store);
    }

    upload_approved_locals(engine, &tokens.access_token, &data_dir, upload_candidates);

    let mut g = engine.state.lock().unwrap();
    update_idle_status(&mut g, "最新の状態です");
    save_sync_state(&data_dir, &g.store);

    has_new_confirm
}

fn apply_remote_delta(
    engine: &SharedEngine,
    access_token: &str,
    sync_root: &Path,
    cfg: &AppConfig,
    items: Vec<RemoteDeltaItem>,
) {
    for item in items {
        let segments: Vec<String> = item
            .rel_path
            .split('/')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();

        if segments.is_empty() {
            continue;
        }

        let local_path = match safe_join_sync_path(sync_root, &segments) {
            Ok(p) => p,
            Err(_) => continue,
        };

        if item.is_deleted {
            handle_remote_delete(engine, &item, &local_path);
            continue;
        }

        if item.is_folder {
            let _ = fs::create_dir_all(&local_path);
            let mut g = engine.state.lock().unwrap();
            g.store.items.insert(
                item.rel_path.clone(),
                SyncItemState {
                    item_id: item.id,
                    rel_path: item.rel_path,
                    is_folder: true,
                    size: 0,
                    e_tag: item.e_tag,
                    quick_xor_hash: String::new(),
                    last_modified: item.last_modified,
                    pin_state: PinState::Hydrated,
                },
            );
            continue;
        }

        apply_remote_file(engine, access_token, cfg, &item, &local_path);
    }
}

fn handle_remote_delete(engine: &SharedEngine, item: &RemoteDeltaItem, local_path: &Path) {
    let stub_path = to_stub_path(local_path);
    if stub_path.exists() {
        let _ = fs::remove_file(&stub_path);
    }

    let mut g = engine.state.lock().unwrap();
    g.store.items.retain(|_, v| v.item_id != item.id);
    push_activity(&mut g, &item.rel_path, "クラウド側で削除を検出");
}

fn apply_remote_file(
    engine: &SharedEngine,
    access_token: &str,
    cfg: &AppConfig,
    item: &RemoteDeltaItem,
    local_path: &Path,
) {
    let existing = engine
        .state
        .lock()
        .unwrap()
        .store
        .items
        .get(&item.rel_path)
        .cloned();

    if let Some(prev) = &existing {
        if !prev.e_tag.is_empty() && prev.e_tag == item.e_tag {
            return;
        }
    }

    let should_download = match cfg.sync_mode {
        SyncMode::FullSync => true,
        SyncMode::OnDemand => {
            local_path.exists()
                || existing
                    .as_ref()
                    .map(|e| e.pin_state == PinState::AlwaysKeep)
                    .unwrap_or(false)
        }
    };

    if should_download {
        preserve_conflict_if_edited(local_path, existing.as_ref());

        if graph::download_item(access_token, &item.id, local_path, |_, _| {}).is_ok() {
            let stub_path = to_stub_path(local_path);
            if stub_path.exists() {
                let _ = fs::remove_file(stub_path);
            }

            let pin = existing
                .map(|e| e.pin_state)
                .unwrap_or(PinState::Hydrated);
            let mut g = engine.state.lock().unwrap();
            g.store.items.insert(
                item.rel_path.clone(),
                SyncItemState {
                    item_id: item.id.clone(),
                    rel_path: item.rel_path.clone(),
                    is_folder: false,
                    size: item.size,
                    e_tag: item.e_tag.clone(),
                    quick_xor_hash: item.quick_xor_hash.clone(),
                    last_modified: item.last_modified.clone(),
                    pin_state: pin,
                },
            );
            push_activity(&mut g, &item.rel_path, "クラウドからダウンロード完了");
        }
        return;
    }

    let stub = StubFile {
        version: 1,
        item_id: item.id.clone(),
        remote_path: item.rel_path.clone(),
        original_name: item.name.clone(),
        size: item.size,
        e_tag: item.e_tag.clone(),
        quick_xor_hash: item.quick_xor_hash.clone(),
        last_modified: item.last_modified.clone(),
    };

    let stub_path = to_stub_path(local_path);
    if write_stub(&stub_path, &stub).is_ok() {
        let mut g = engine.state.lock().unwrap();
        g.store.items.insert(
            item.rel_path.clone(),
            SyncItemState {
                item_id: item.id.clone(),
                rel_path: item.rel_path.clone(),
                is_folder: false,
                size: item.size,
                e_tag: item.e_tag.clone(),
                quick_xor_hash: item.quick_xor_hash.clone(),
                last_modified: item.last_modified.clone(),
                pin_state: PinState::OnlineOnly,
            },
        );
        push_activity(&mut g, &item.rel_path, "オンデマンドプレースホルダーを作成");
    }
}

fn upload_approved_locals(
    engine: &SharedEngine,
    access_token: &str,
    data_dir: &Path,
    candidates: Vec<(String, PathBuf, u64)>,
) {
    for (rel, path, _size) in candidates {
        let local_hash = match hash_file_quick_xor(&path) {
            Ok(h) => h,
            Err(_) => continue,
        };

        let already_synced = {
            let g = engine.state.lock().unwrap();
            g.store
                .items
                .get(&rel)
                .map(|s| !s.quick_xor_hash.is_empty() && s.quick_xor_hash == local_hash)
                .unwrap_or(false)
        };

        if already_synced {
            continue;
        }

        match graph::upload_item(access_token, &rel, &path, |_, _| {}) {
            Ok(meta) => {
                let mut g = engine.state.lock().unwrap();
                g.once_allowed_paths.remove(&rel);
                g.store.items.insert(
                    rel.clone(),
                    SyncItemState {
                        item_id: meta.id,
                        rel_path: rel.clone(),
                        is_folder: false,
                        size: meta.size,
                        e_tag: meta.e_tag,
                        quick_xor_hash: if meta.quick_xor_hash.is_empty() {
                            local_hash
                        } else {
                            meta.quick_xor_hash
                        },
                        last_modified: meta.last_modified,
                        pin_state: PinState::Hydrated,
                    },
                );
                push_activity(&mut g, &rel, "OneDriveへアップロード完了");
                save_sync_state(data_dir, &g.store);
            }
            Err(e) => {
                let mut g = engine.state.lock().unwrap();
                push_activity(&mut g, &rel, &format!("アップロード失敗: {}", e));
            }
        }
    }
}

pub fn hydrate_stub_file(
    data_dir: &Path,
    cfg: &AppConfig,
    stub_path: &Path,
    pin_after: PinState,
    on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    let stub = read_stub(stub_path).map_err(|e| e.to_string())?;
    let real_path =
        strip_stub_suffix(stub_path).ok_or_else(|| "有効な .odstub ファイルではありません".to_string())?;

    let tokens = ensure_fresh_token(data_dir, &cfg.client_id, &cfg.tenant)
        .map_err(|e| e.to_string())?;

    graph::download_item(&tokens.access_token, &stub.item_id, &real_path, on_progress)
        .map_err(|e| e.to_string())?;

    let _ = fs::remove_file(stub_path);

    let mut store = load_sync_state(data_dir);
    store.items.insert(
        stub.remote_path.clone(),
        SyncItemState {
            item_id: stub.item_id,
            rel_path: stub.remote_path,
            is_folder: false,
            size: stub.size,
            e_tag: stub.e_tag,
            quick_xor_hash: stub.quick_xor_hash,
            last_modified: stub.last_modified,
            pin_state: pin_after,
        },
    );
    save_sync_state(data_dir, &store);

    Ok(real_path)
}

pub fn dehydrate_by_path(data_dir: &Path, cfg: &AppConfig, local_path: &Path) -> Result<PathBuf, String> {
    let sync_root = PathBuf::from(&cfg.sync_dir);
    let rel = local_path
        .strip_prefix(&sync_root)
        .map_err(|_| "OneDrive 同期フォルダー内のファイルのみオンライン化できます。".to_string())?;
    let norm = normalize_rel_path(&rel.to_string_lossy());

    let mut store = load_sync_state(data_dir);
    let item = store
        .items
        .get(&norm)
        .cloned()
        .ok_or_else(|| "このファイルはまだ OneDrive に同期されていません。".to_string())?;

    let stub_path = dehydrate_local_file(local_path, &item).map_err(|e| e.to_string())?;

    if let Some(entry) = store.items.get_mut(&norm) {
        entry.pin_state = PinState::OnlineOnly;
    }
    save_sync_state(data_dir, &store);

    Ok(stub_path)
}

pub fn make_conflict_path(local_path: &Path) -> PathBuf {
    let stamp = now_compact_timestamp();
    let stem = local_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let name = match local_path.extension().and_then(|s| s.to_str()) {
        Some(ext) => format!("{} (競合コピー - {}).{}", stem, stamp, ext),
        None => format!("{} (競合コピー - {})", stem, stamp),
    };

    local_path.with_file_name(name)
}

fn preserve_conflict_if_edited(local_path: &Path, prev: Option<&SyncItemState>) {
    if !local_path.exists() {
        return;
    }

    let synced_hash = prev.map(|p| p.quick_xor_hash.as_str()).unwrap_or("");
    let local_hash = hash_file_quick_xor(local_path).unwrap_or_default();

    if !synced_hash.is_empty() && synced_hash == local_hash {
        return;
    }

    let conflict_path = make_conflict_path(local_path);
    let _ = fs::rename(local_path, conflict_path);
}

fn rename_problem_file(sync_dir: &str, item: &PendingApprovalItem) -> Result<String, String> {
    let suggested = item
        .report
        .suggested_name
        .as_deref()
        .ok_or_else(|| "この問題種別は自動リネーム対象外です".to_string())?;

    let root = PathBuf::from(sync_dir);
    let old_path = root.join(item.rel_path.replace('/', "\\"));
    let new_path = old_path.with_file_name(suggested);

    fs::rename(&old_path, &new_path).map_err(|e| format!("リネーム失敗: {}", e))?;

    let new_rel = new_path
        .strip_prefix(&root)
        .map(|p| normalize_rel_path(&p.to_string_lossy()))
        .unwrap_or_else(|_| suggested.to_string());

    Ok(new_rel)
}

fn update_idle_status(g: &mut RuntimeState, default_msg: &str) {
    if !g.pending_approvals.is_empty() {
        g.status = EngineStatus::NeedsAttention;
        g.status_text = format!(
            "確認待ちの問題ファイルが {} 件あります",
            g.pending_approvals.len()
        );
        return;
    }

    if g.is_paused {
        g.status = EngineStatus::Paused;
        g.status_text = "同期は一時停止中です".to_string();
        return;
    }

    g.status = if g.is_signed_in {
        EngineStatus::Idle
    } else {
        EngineStatus::Offline
    };
    g.status_text = default_msg.to_string();
}

fn push_activity(g: &mut RuntimeState, rel_path: &str, summary: &str) {
    g.activities.insert(
        0,
        ActivityEntry {
            timestamp: now_hms_label(),
            rel_path: rel_path.to_string(),
            summary: summary.to_string(),
        },
    );

    if g.activities.len() > 200 {
        g.activities.truncate(200);
    }
}

fn now_compact_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{}", secs)
}

fn now_hms_label() -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_scan_ignores_desktop_ini_and_flags_pst() {
        let tmp = std::env::temp_dir().join("kanoayu_od_test_scan");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        fs::write(tmp.join("desktop.ini"), b"[.ShellClassInfo]").unwrap();
        fs::write(tmp.join("Thumbs.db"), b"thumb").unwrap();
        fs::write(tmp.join("mail.pst"), b"pst-data").unwrap();
        fs::write(tmp.join("report.txt"), b"ok-data").unwrap();

        let cfg = AppConfig::default();
        let once = HashSet::new();
        let (allowed, confirm) = scan_local_and_filter(&tmp, &cfg, &once);

        assert_eq!(allowed.len(), 1);
        assert_eq!(allowed[0].0, "report.txt");

        assert_eq!(confirm.len(), 1);
        assert_eq!(confirm[0].rel_path, "mail.pst");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn conflict_copy_preserves_extension() {
        let p = PathBuf::from("C:\\OneDrive\\notes.docx");
        let c = make_conflict_path(&p);
        let name = c.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("notes (競合コピー - "));
        assert!(name.ends_with(").docx"));
    }
}
