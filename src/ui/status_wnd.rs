use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, EndPaint, InvalidateRect, SetBkColor, SetBkMode, HBRUSH,
    PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::UI::Controls::{
    LVCFMT_LEFT, LVCF_FMT, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVITEMW, LVM_DELETEALLITEMS,
    LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE,
    LVM_SETITEMTEXTW, LVNI_SELECTED, LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT, LVS_REPORT,
    LVS_SINGLESEL, PBM_SETPOS, PBM_SETRANGE32, PROGRESS_CLASSW, WC_LISTVIEWW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetDlgItem, GetWindowRect, RegisterClassExW, SendMessageW, SetForegroundWindow, ShowWindow,
    SystemParametersInfoW, TrackPopupMenu, BS_PUSHBUTTON, MF_SEPARATOR, MF_STRING, SPI_GETWORKAREA,
    SW_HIDE, SW_RESTORE, SW_SHOW, TPM_RIGHTALIGN, TPM_TOPALIGN, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_PAINT, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::config::sync_log_path;
use crate::ondemand::{is_stub_path, to_stub_path};
use crate::sync_engine::{dehydrate_by_path, load_sync_state, save_sync_state};
use crate::types::{EngineStatus, PinState};
use crate::ui::{
    apply_font, confirm_dlg, create_ui_font, draw_line, draw_onedrive_cloud, fill_solid_rect,
    format_bytes_human, global_engine, load_res_icon, module_handle, progress_dlg, set_window_text,
    settings_dlg, shell_open_target, show_error_box, show_info_box, to_wide, tray, white_brush,
    wizard_dlg, FontWeightKind, COLOR_BORDER_GRAY, COLOR_ERR_BG, COLOR_FOOTER_BG,
    COLOR_ONEDRIVE_BLUE, COLOR_SURFACE_WHITE, COLOR_WARN_BG, IDI_APP_MAIN,
};

const STATUS_CLASS: &str = "KanoAyuOneDriveFlyoutWnd";

const IDC_LBL_TITLE: i32 = 3001;
const IDC_LBL_SUBTITLE: i32 = 3002;
const IDC_BTN_GEAR: i32 = 3003;

const IDC_LBL_ALERT: i32 = 3005;
const IDC_BTN_ALERT_ACT: i32 = 3006;

const IDC_TAB_ACTIVITY: i32 = 3010;
const IDC_TAB_ONDEMAND: i32 = 3011;

const IDC_LIST_ACTIVITY: i32 = 3020;
const IDC_LIST_ONDEMAND: i32 = 3021;

const IDC_BTN_OD_OPEN: i32 = 3030;
const IDC_BTN_OD_PIN: i32 = 3031;
const IDC_BTN_OD_FREE: i32 = 3032;

const IDC_LBL_QUOTA: i32 = 3040;
const IDC_BAR_QUOTA: i32 = 3041;
const IDC_BTN_OPEN_DIR: i32 = 3042;
const IDC_BTN_OPEN_WEB: i32 = 3043;
const IDC_BTN_SYNC_OR_SIGNIN: i32 = 3044;

const IDM_GEAR_SETTINGS: usize = 3501;
const IDM_GEAR_SIGNIN: usize = 3502;
const IDM_GEAR_PAUSE: usize = 3503;
const IDM_GEAR_CONFIRM: usize = 3504;
const IDM_GEAR_RESYNC: usize = 3505;
const IDM_GEAR_LOG: usize = 3506;
const IDM_GEAR_EXIT: usize = 3507;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Activity,
    OnDemand,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlertMode {
    None,
    PendingConfirm,
    SyncError,
}

static STATUS_HWND: AtomicUsize = AtomicUsize::new(0);
static CURRENT_TAB: AtomicUsize = AtomicUsize::new(0);
static CURRENT_ALERT: AtomicUsize = AtomicUsize::new(0);

pub fn show_status_window() {
    let existing = STATUS_HWND.load(Ordering::Relaxed) as HWND;
    if !existing.is_null() {
        unsafe {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
        refresh_window_contents(existing);
        return;
    }

    let class_w = to_wide(STATUS_CLASS);
    let hinst = module_handle();

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(status_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: load_res_icon(IDI_APP_MAIN, 32, 32),
        hCursor: ptr::null_mut(),
        hbrBackground: white_brush(),
        lpszMenuName: ptr::null(),
        lpszClassName: class_w.as_ptr(),
        hIconSm: load_res_icon(IDI_APP_MAIN, 16, 16),
    };

    unsafe {
        RegisterClassExW(&wc);
    }

    let mut work = RECT {
        left: 0,
        top: 0,
        right: 1024,
        bottom: 768,
    };
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as *mut _, 0);
    }

    let w = 416;
    let h = 550;
    let x = (work.right - w - 10).max(work.left + 8);
    let y = (work.bottom - h - 10).max(work.top + 8);

    let title_w = to_wide("OneDrive — KanoAyu OneDrive Client");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            x,
            y,
            w,
            h,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        )
    };

    if hwnd.is_null() {
        return;
    }

    STATUS_HWND.store(hwnd as usize, Ordering::Relaxed);
    build_controls(hwnd);
    switch_tab(hwnd, ActiveTab::Activity);
    refresh_window_contents(hwnd);

    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

pub fn refresh_if_open() {
    let hwnd = STATUS_HWND.load(Ordering::Relaxed) as HWND;
    if !hwnd.is_null() {
        refresh_window_contents(hwnd);
    }
}

fn build_controls(hwnd: HWND) {
    let hinst = module_handle();
    let font = create_ui_font(-12, FontWeightKind::Regular);
    let bold = create_ui_font(-14, FontWeightKind::Bold);
    let small_bold = create_ui_font(-12, FontWeightKind::Bold);

    create_label(hwnd, IDC_LBL_TITLE, "OneDrive", 68, 16, 266, 22, bold);
    create_label(hwnd, IDC_LBL_SUBTITLE, "状態を確認中...", 68, 40, 266, 18, font);
    create_btn(hwnd, IDC_BTN_GEAR, "設定 ▾", 336, 20, 56, 28, font);

    create_label(hwnd, IDC_LBL_ALERT, "", 14, 78, 282, 22, small_bold);
    create_btn(hwnd, IDC_BTN_ALERT_ACT, "確認する", 304, 74, 88, 26, font);

    create_btn(hwnd, IDC_TAB_ACTIVITY, "最近のアクティビティ", 12, 112, 186, 26, small_bold);
    create_btn(hwnd, IDC_TAB_ONDEMAND, "ファイル オンデマンド", 204, 112, 188, 26, small_bold);

    let lv_act = create_listview(hwnd, IDC_LIST_ACTIVITY, 12, 144, 380, 262, font);
    insert_col(lv_act, 0, "時刻", 58);
    insert_col(lv_act, 1, "ファイル", 142);
    insert_col(lv_act, 2, "ステータス", 174);

    let lv_od = create_listview(hwnd, IDC_LIST_ONDEMAND, 12, 144, 380, 224, font);
    insert_col(lv_od, 0, "ファイル名", 168);
    insert_col(lv_od, 1, "状態", 132);
    insert_col(lv_od, 2, "サイズ", 74);

    create_btn(hwnd, IDC_BTN_OD_OPEN, "開く / 取得", 12, 374, 120, 28, font);
    create_btn(hwnd, IDC_BTN_OD_PIN, "常に保持", 140, 374, 118, 28, font);
    create_btn(hwnd, IDC_BTN_OD_FREE, "空き領域を増やす", 266, 374, 126, 28, font);

    create_label(hwnd, IDC_LBL_QUOTA, "ストレージ: 取得中...", 14, 424, 376, 18, font);

    let bar = unsafe {
        CreateWindowExW(
            0,
            PROGRESS_CLASSW,
            ptr::null(),
            WS_CHILD | WS_VISIBLE,
            14,
            446,
            376,
            12,
            hwnd,
            IDC_BAR_QUOTA as usize as _,
            hinst,
            ptr::null(),
        )
    };
    unsafe {
        SendMessageW(bar, PBM_SETRANGE32, 0, 100);
    }

    create_btn(hwnd, IDC_BTN_OPEN_DIR, "フォルダーを開く", 14, 468, 120, 32, font);
    create_btn(hwnd, IDC_BTN_OPEN_WEB, "オンラインで表示", 142, 468, 122, 32, font);
    create_btn(hwnd, IDC_BTN_SYNC_OR_SIGNIN, "今すぐ同期", 272, 468, 118, 32, small_bold);
}

fn switch_tab(hwnd: HWND, tab: ActiveTab) {
    CURRENT_TAB.store(
        match tab {
            ActiveTab::Activity => 0,
            ActiveTab::OnDemand => 1,
        },
        Ordering::Relaxed,
    );

    let show_act = if tab == ActiveTab::Activity { SW_SHOW } else { SW_HIDE };
    let show_od = if tab == ActiveTab::OnDemand { SW_SHOW } else { SW_HIDE };

    unsafe {
        ShowWindow(GetDlgItem(hwnd, IDC_LIST_ACTIVITY), show_act);
        ShowWindow(GetDlgItem(hwnd, IDC_LIST_ONDEMAND), show_od);
        ShowWindow(GetDlgItem(hwnd, IDC_BTN_OD_OPEN), show_od);
        ShowWindow(GetDlgItem(hwnd, IDC_BTN_OD_PIN), show_od);
        ShowWindow(GetDlgItem(hwnd, IDC_BTN_OD_FREE), show_od);
    }
}

fn refresh_window_contents(hwnd: HWND) {
    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };

    let (title, sub, alert_mode, alert_txt, quota_txt, quota_pct, signed_in, activities, od_items) = {
        let g = eng.state.lock().unwrap();
        let t = match g.status {
            EngineStatus::Idle => "OneDrive は最新の状態です".to_string(),
            EngineStatus::Syncing => "ファイルを同期しています...".to_string(),
            EngineStatus::Paused => "同期は一時停止中です".to_string(),
            EngineStatus::NeedsAttention => "確認が必要な項目があります".to_string(),
            EngineStatus::Offline => "OneDrive にサインインしていません".to_string(),
        };

        let s = if g.is_signed_in {
            if g.quota.owner_name.is_empty() {
                "OneDrive — 個人用".to_string()
            } else {
                format!("OneDrive — {}", g.quota.owner_name)
            }
        } else {
            "下の「サインイン」から連携を開始できます".to_string()
        };

        let (amode, atxt) = if !g.pending_approvals.is_empty() {
            (
                AlertMode::PendingConfirm,
                format!(
                    "⚠ 問題ファイル {} 件のアップロードを確認待ち",
                    g.pending_approvals.len()
                ),
            )
        } else if let Some(err) = &g.last_error {
            (AlertMode::SyncError, format!("⚠ {}", err))
        } else {
            (AlertMode::None, String::new())
        };

        let (q_txt, q_pct) = if g.quota.total_bytes > 0 {
            let pct = ((g.quota.used_bytes.saturating_mul(100)) / g.quota.total_bytes).min(100);
            (
                format!(
                    "OneDrive ストレージ: {} / {} 使用中 ({}%)",
                    format_bytes_human(g.quota.used_bytes),
                    format_bytes_human(g.quota.total_bytes),
                    pct
                ),
                pct as usize,
            )
        } else if g.is_signed_in {
            ("OneDrive ストレージ: 容量情報を取得中...".to_string(), 0usize)
        } else {
            ("ローカル問題ファイル保護が稼働中です".to_string(), 0usize)
        };

        let items: Vec<(String, PinState, u64)> = g
            .store
            .items
            .values()
            .filter(|v| !v.is_folder)
            .map(|v| (v.rel_path.clone(), v.pin_state, v.size))
            .collect();

        (
            t,
            s,
            amode,
            atxt,
            q_txt,
            q_pct,
            g.is_signed_in,
            g.activities.clone(),
            items,
        )
    };

    CURRENT_ALERT.store(
        match alert_mode {
            AlertMode::None => 0,
            AlertMode::PendingConfirm => 1,
            AlertMode::SyncError => 2,
        },
        Ordering::Relaxed,
    );

    unsafe {
        set_window_text(GetDlgItem(hwnd, IDC_LBL_TITLE), &title);
        set_window_text(GetDlgItem(hwnd, IDC_LBL_SUBTITLE), &sub);
        set_window_text(GetDlgItem(hwnd, IDC_LBL_QUOTA), &quota_txt);
        SendMessageW(GetDlgItem(hwnd, IDC_BAR_QUOTA), PBM_SETPOS, quota_pct, 0);
        set_window_text(
            GetDlgItem(hwnd, IDC_BTN_SYNC_OR_SIGNIN),
            if signed_in { "今すぐ同期" } else { "サインイン" },
        );

        let show_alert = if alert_mode == AlertMode::None {
            SW_HIDE
        } else {
            SW_SHOW
        };
        ShowWindow(GetDlgItem(hwnd, IDC_LBL_ALERT), show_alert);
        ShowWindow(GetDlgItem(hwnd, IDC_BTN_ALERT_ACT), show_alert);
        set_window_text(GetDlgItem(hwnd, IDC_LBL_ALERT), &alert_txt);
        set_window_text(
            GetDlgItem(hwnd, IDC_BTN_ALERT_ACT),
            if alert_mode == AlertMode::SyncError {
                "ログを見る"
            } else {
                "確認する"
            },
        );
        InvalidateRect(hwnd, ptr::null(), 1);
    }

    let lv_act = unsafe { GetDlgItem(hwnd, IDC_LIST_ACTIVITY) };
    if !lv_act.is_null() {
        unsafe {
            SendMessageW(lv_act, LVM_DELETEALLITEMS, 0, 0);
        }
        for (idx, act) in activities.iter().enumerate() {
            insert_row(lv_act, idx as i32, &act.timestamp, &act.rel_path, &act.summary);
        }
    }

    let lv_od = unsafe { GetDlgItem(hwnd, IDC_LIST_ONDEMAND) };
    if !lv_od.is_null() {
        unsafe {
            SendMessageW(lv_od, LVM_DELETEALLITEMS, 0, 0);
        }
        for (idx, (rel, pin, size)) in od_items.iter().enumerate() {
            insert_row(lv_od, idx as i32, rel, pin.label_ja(), &format_bytes_human(*size));
        }
    }
}

fn show_gear_menu(hwnd: HWND) {
    let (pending_cnt, is_paused) = match global_engine() {
        Some(e) => {
            let g = e.state.lock().unwrap();
            (g.pending_approvals.len(), g.is_paused)
        }
        None => (0, false),
    };

    let hmenu = unsafe { CreatePopupMenu() };
    if hmenu.is_null() {
        return;
    }

    append_item(hmenu, IDM_GEAR_SETTINGS, "設定...");
    append_item(hmenu, IDM_GEAR_SIGNIN, "アカウントの追加 / サインイン...");
    unsafe {
        AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
    }
    append_item(
        hmenu,
        IDM_GEAR_PAUSE,
        if is_paused { "同期を再開" } else { "同期を一時停止" },
    );
    append_item(
        hmenu,
        IDM_GEAR_CONFIRM,
        &format!("確認待ちの問題ファイル ({} 件)...", pending_cnt),
    );
    append_item(hmenu, IDM_GEAR_RESYNC, "すべて再同期 (キャッシュ再構築)");
    append_item(hmenu, IDM_GEAR_LOG, "同期診断ログを開く (sync.log)");
    unsafe {
        AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
    }
    append_item(hmenu, IDM_GEAR_EXIT, "OneDrive の終了");

    let btn = unsafe { GetDlgItem(hwnd, IDC_BTN_GEAR) };
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let pt = if !btn.is_null() && unsafe { GetWindowRect(btn, &mut rc) } != 0 {
        POINT {
            x: rc.right,
            y: rc.bottom,
        }
    } else {
        POINT { x: 400, y: 100 }
    };

    unsafe {
        SetForegroundWindow(hwnd);
        TrackPopupMenu(
            hmenu,
            TPM_RIGHTALIGN | TPM_TOPALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            ptr::null(),
        );
        DestroyMenu(hmenu);
    }
}

fn append_item(
    hmenu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
    id: usize,
    text: &str,
) {
    let w = to_wide(text);
    unsafe {
        AppendMenuW(hmenu, MF_STRING, id, w.as_ptr());
    }
}

fn selected_od_rel_path(hwnd: HWND) -> Option<String> {
    let lv = unsafe { GetDlgItem(hwnd, IDC_LIST_ONDEMAND) };
    if lv.is_null() {
        return None;
    }

    let sel = unsafe { SendMessageW(lv, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as LPARAM) };
    if sel < 0 {
        return None;
    }

    let eng = global_engine()?;
    let g = eng.state.lock().unwrap();
    g.store
        .items
        .values()
        .filter(|v| !v.is_folder)
        .nth(sel as usize)
        .map(|v| v.rel_path.clone())
}

fn handle_ondemand_open_or_pin(hwnd: HWND, pin_after: PinState) {
    let rel = match selected_od_rel_path(hwnd) {
        Some(r) => r,
        None => {
            show_info_box(hwnd, "選択してください", "操作するファイルを一覧から選択してください。");
            return;
        }
    };

    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };

    let (data_dir, cfg) = {
        let g = eng.state.lock().unwrap();
        (g.data_dir.clone(), g.config.clone())
    };

    let real_path = PathBuf::from(&cfg.sync_dir).join(rel.replace('/', "\\"));
    let stub_path = to_stub_path(&real_path);

    if real_path.exists() && !is_stub_path(&real_path) {
        if pin_after == PinState::AlwaysKeep {
            let mut store = load_sync_state(&data_dir);
            if let Some(entry) = store.items.get_mut(&rel) {
                entry.pin_state = PinState::AlwaysKeep;
            }
            save_sync_state(&data_dir, &store);
            eng.state.lock().unwrap().store = store;
            refresh_window_contents(hwnd);
            show_info_box(hwnd, "完了", "このデバイス上に常に保持する設定にしました。");
            return;
        }

        shell_open_target(&real_path.to_string_lossy());
        return;
    }

    if !stub_path.exists() {
        show_error_box(hwnd, "ファイル不在", "対象の .odstub またはローカルファイルが見つかりません。");
        return;
    }

    match progress_dlg::hydrate_with_progress(data_dir.clone(), cfg, &stub_path, pin_after) {
        Ok(hydrated) => {
            eng.state.lock().unwrap().store = load_sync_state(&data_dir);
            refresh_window_contents(hwnd);
            if pin_after == PinState::Hydrated {
                shell_open_target(&hydrated.to_string_lossy());
            } else {
                show_info_box(hwnd, "ダウンロード完了", "このデバイス上に常に保持する設定で取得しました。");
            }
        }
        Err(err) => show_error_box(hwnd, "ダウンロードエラー", &err),
    }
}

fn handle_ondemand_free_space(hwnd: HWND) {
    let rel = match selected_od_rel_path(hwnd) {
        Some(r) => r,
        None => {
            show_info_box(hwnd, "選択してください", "空き領域化するファイルを一覧から選択してください。");
            return;
        }
    };

    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };

    let (data_dir, cfg) = {
        let g = eng.state.lock().unwrap();
        (g.data_dir.clone(), g.config.clone())
    };

    let real_path = PathBuf::from(&cfg.sync_dir).join(rel.replace('/', "\\"));
    if !real_path.exists() {
        show_info_box(hwnd, "オンラインのみ", "このファイルは既にオンラインのみ (.odstub) 状態です。");
        return;
    }

    match dehydrate_by_path(&data_dir, &cfg, &real_path) {
        Ok(_) => {
            eng.state.lock().unwrap().store = load_sync_state(&data_dir);
            eng.record_activity(&rel, "空き領域を増やす (.odstub オンラインのみ化)");
            refresh_window_contents(hwnd);
            show_info_box(
                hwnd,
                "空き領域を増やしました",
                "ローカル実体を削除し、オンライン専用プレースホルダー(.odstub)へ切り替えました。",
            );
        }
        Err(err) => show_error_box(hwnd, "空き領域化できません", &err),
    }
}

fn open_sync_log() {
    if let Some(eng) = global_engine() {
        let path = sync_log_path(&eng.state.lock().unwrap().data_dir);
        if !path.exists() {
            let _ = std::fs::write(&path, "KanoAyu OneDrive Client sync log\r\n");
        }
        shell_open_target(&path.to_string_lossy());
    }
}

fn footer_brush() -> HBRUSH {
    static BR: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let v = *BR.get_or_init(|| unsafe { CreateSolidBrush(COLOR_FOOTER_BG) as usize });
    v as HBRUSH
}

fn warn_brush() -> HBRUSH {
    static BR: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let v = *BR.get_or_init(|| unsafe { CreateSolidBrush(COLOR_WARN_BG) as usize });
    v as HBRUSH
}

fn err_brush() -> HBRUSH {
    static BR: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let v = *BR.get_or_init(|| unsafe { CreateSolidBrush(COLOR_ERR_BG) as usize });
    v as HBRUSH
}

fn create_label(
    parent: HWND,
    id: i32,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: windows_sys::Win32::Graphics::Gdi::HFONT,
) {
    let ctrl = unsafe {
        CreateWindowExW(
            0,
            to_wide("STATIC").as_ptr(),
            to_wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE,
            x,
            y,
            w,
            h,
            parent,
            id as usize as _,
            module_handle(),
            ptr::null(),
        )
    };
    apply_font(ctrl, font);
}

fn create_btn(
    parent: HWND,
    id: i32,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: windows_sys::Win32::Graphics::Gdi::HFONT,
) {
    let ctrl = unsafe {
        CreateWindowExW(
            0,
            to_wide("BUTTON").as_ptr(),
            to_wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            x,
            y,
            w,
            h,
            parent,
            id as usize as _,
            module_handle(),
            ptr::null(),
        )
    };
    apply_font(ctrl, font);
}

fn create_listview(
    parent: HWND,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: windows_sys::Win32::Graphics::Gdi::HFONT,
) -> HWND {
    let lv = unsafe {
        CreateWindowExW(
            0,
            WC_LISTVIEWW,
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | LVS_REPORT | LVS_SINGLESEL,
            x,
            y,
            w,
            h,
            parent,
            id as usize as _,
            module_handle(),
            ptr::null(),
        )
    };
    apply_font(lv, font);

    unsafe {
        SendMessageW(
            lv,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as LPARAM,
        );
    }

    lv
}

fn insert_col(lv: HWND, idx: i32, title: &str, width: i32) {
    let mut w = to_wide(title);
    let col = LVCOLUMNW {
        mask: LVCF_FMT | LVCF_WIDTH | LVCF_TEXT,
        fmt: LVCFMT_LEFT,
        cx: width,
        pszText: w.as_mut_ptr(),
        cchTextMax: w.len() as i32,
        iSubItem: idx,
        iImage: 0,
        iOrder: 0,
        cxMin: 0,
        cxDefault: 0,
        cxIdeal: 0,
    };

    unsafe {
        SendMessageW(lv, LVM_INSERTCOLUMNW, idx as WPARAM, &col as *const _ as LPARAM);
    }
}

fn insert_row(lv: HWND, row: i32, c0: &str, c1: &str, c2: &str) {
    let mut w0 = to_wide(c0);
    let item = LVITEMW {
        mask: LVIF_TEXT,
        iItem: row,
        iSubItem: 0,
        state: 0,
        stateMask: 0,
        pszText: w0.as_mut_ptr(),
        cchTextMax: w0.len() as i32,
        iImage: 0,
        lParam: 0,
        iIndent: 0,
        iGroupId: 0,
        cColumns: 0,
        puColumns: ptr::null_mut(),
        piColFmt: ptr::null_mut(),
        iGroup: 0,
    };

    unsafe {
        SendMessageW(lv, LVM_INSERTITEMW, 0, &item as *const _ as LPARAM);
    }

    set_sub(lv, row, 1, c1);
    set_sub(lv, row, 2, c2);
}

fn set_sub(lv: HWND, row: i32, col: i32, text: &str) {
    let mut w = to_wide(text);
    let item = LVITEMW {
        mask: LVIF_TEXT,
        iItem: row,
        iSubItem: col,
        state: 0,
        stateMask: 0,
        pszText: w.as_mut_ptr(),
        cchTextMax: w.len() as i32,
        iImage: 0,
        lParam: 0,
        iIndent: 0,
        iGroupId: 0,
        cColumns: 0,
        puColumns: ptr::null_mut(),
        piColFmt: ptr::null_mut(),
        iGroup: 0,
    };

    unsafe {
        SendMessageW(lv, LVM_SETITEMTEXTW, row as WPARAM, &item as *const _ as LPARAM);
    }
}

unsafe extern "system" fn status_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            fill_solid_rect(hdc, 0, 0, 420, 414, COLOR_SURFACE_WHITE);
            fill_solid_rect(hdc, 0, 0, 420, 4, COLOR_ONEDRIVE_BLUE);
            draw_onedrive_cloud(hdc, 16, 18, 100);
            draw_line(hdc, 0, 66, 420, 66, COLOR_BORDER_GRAY);

            let alert = CURRENT_ALERT.load(Ordering::Relaxed);
            if alert == 1 {
                fill_solid_rect(hdc, 8, 70, 396, 104, COLOR_WARN_BG);
            } else if alert == 2 {
                fill_solid_rect(hdc, 8, 70, 396, 104, COLOR_ERR_BG);
            }

            fill_solid_rect(hdc, 0, 414, 420, 560, COLOR_FOOTER_BG);
            draw_line(hdc, 0, 414, 420, 414, COLOR_BORDER_GRAY);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as windows_sys::Win32::Graphics::Gdi::HDC;
            let ctrl = lparam as HWND;
            SetBkMode(hdc, TRANSPARENT as i32);

            if ctrl == GetDlgItem(hwnd, IDC_LBL_QUOTA) {
                SetBkColor(hdc, COLOR_FOOTER_BG);
                return footer_brush() as LRESULT;
            }

            if ctrl == GetDlgItem(hwnd, IDC_LBL_ALERT) {
                let alert = CURRENT_ALERT.load(Ordering::Relaxed);
                if alert == 1 {
                    SetBkColor(hdc, COLOR_WARN_BG);
                    return warn_brush() as LRESULT;
                }
                if alert == 2 {
                    SetBkColor(hdc, COLOR_ERR_BG);
                    return err_brush() as LRESULT;
                }
            }

            SetBkColor(hdc, COLOR_SURFACE_WHITE);
            white_brush() as LRESULT
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as usize;
            match id {
                x if x == IDC_BTN_GEAR as usize => show_gear_menu(hwnd),
                x if x == IDC_BTN_ALERT_ACT as usize => {
                    if CURRENT_ALERT.load(Ordering::Relaxed) == 2 {
                        open_sync_log();
                    } else {
                        confirm_dlg::show_confirm_window();
                    }
                }
                x if x == IDC_TAB_ACTIVITY as usize => {
                    switch_tab(hwnd, ActiveTab::Activity);
                    refresh_window_contents(hwnd);
                }
                x if x == IDC_TAB_ONDEMAND as usize => {
                    switch_tab(hwnd, ActiveTab::OnDemand);
                    refresh_window_contents(hwnd);
                }
                x if x == IDC_BTN_OD_OPEN as usize => {
                    handle_ondemand_open_or_pin(hwnd, PinState::Hydrated);
                }
                x if x == IDC_BTN_OD_PIN as usize => {
                    handle_ondemand_open_or_pin(hwnd, PinState::AlwaysKeep);
                }
                x if x == IDC_BTN_OD_FREE as usize => handle_ondemand_free_space(hwnd),
                x if x == IDC_BTN_OPEN_DIR as usize => {
                    if let Some(eng) = global_engine() {
                        let dir = eng.state.lock().unwrap().config.sync_dir.clone();
                        let _ = std::fs::create_dir_all(&dir);
                        shell_open_target(&dir);
                    }
                }
                x if x == IDC_BTN_OPEN_WEB as usize => {
                    shell_open_target("https://onedrive.live.com");
                }
                x if x == IDC_BTN_SYNC_OR_SIGNIN as usize => {
                    if let Some(eng) = global_engine() {
                        let signed_in = eng.state.lock().unwrap().is_signed_in;
                        if signed_in {
                            eng.trigger_sync();
                        } else {
                            wizard_dlg::show_setup_wizard();
                        }
                    }
                }
                IDM_GEAR_SETTINGS => settings_dlg::show_settings_window(),
                IDM_GEAR_SIGNIN => wizard_dlg::show_setup_wizard(),
                IDM_GEAR_PAUSE => {
                    if let Some(eng) = global_engine() {
                        {
                            let mut g = eng.state.lock().unwrap();
                            g.is_paused = !g.is_paused;
                            g.status = if g.is_paused {
                                EngineStatus::Paused
                            } else {
                                EngineStatus::Idle
                            };
                        }
                        eng.trigger_sync();
                        refresh_window_contents(hwnd);
                    }
                }
                IDM_GEAR_CONFIRM => confirm_dlg::show_confirm_window(),
                IDM_GEAR_RESYNC => {
                    if let Some(eng) = global_engine() {
                        eng.force_resync();
                    }
                }
                IDM_GEAR_LOG => open_sync_log(),
                IDM_GEAR_EXIT => tray::request_app_exit(),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            STATUS_HWND.store(0, Ordering::Relaxed);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
