use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::COLOR_BTNFACE;
use windows_sys::Win32::UI::Controls::{
    LVCFMT_LEFT, LVCF_FMT, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVITEMW, LVM_DELETEALLITEMS,
    LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE,
    LVM_SETITEMTEXTW, LVNI_SELECTED, LVS_EX_FULLROWSELECT, LVS_EX_GRIDLINES, LVS_REPORT,
    LVS_SINGLESEL, PBM_SETPOS, PBM_SETRANGE32, PROGRESS_CLASSW, WC_LISTVIEWW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgItem, RegisterClassExW, SendMessageW,
    SetForegroundWindow, ShowWindow, SystemParametersInfoW, BS_PUSHBUTTON, SPI_GETWORKAREA,
    SW_HIDE, SW_RESTORE, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_DESTROY, WNDCLASSEXW, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::ondemand::{is_stub_path, to_stub_path};
use crate::sync_engine::{dehydrate_by_path, load_sync_state, save_sync_state};
use crate::types::PinState;
use crate::ui::{
    apply_font, confirm_dlg, create_ui_font, format_bytes_human, global_engine, load_res_icon,
    module_handle, progress_dlg, set_window_text, settings_dlg, shell_open_target, show_error_box,
    show_info_box, to_wide, FontWeightKind, IDI_APP_MAIN,
};

const STATUS_CLASS: &str = "KanoAyuOneDriveStatusWnd";

const IDC_LBL_ACCOUNT: i32 = 3001;
const IDC_LBL_STATUS: i32 = 3002;
const IDC_LBL_QUOTA: i32 = 3003;
const IDC_BAR_QUOTA: i32 = 3004;

const IDC_BTN_OPEN_DIR: i32 = 3010;
const IDC_BTN_SYNC_NOW: i32 = 3011;
const IDC_BTN_CONFIRM: i32 = 3012;
const IDC_BTN_SETTINGS: i32 = 3013;

const IDC_TAB_ACTIVITY: i32 = 3020;
const IDC_TAB_ONDEMAND: i32 = 3021;

const IDC_LIST_ACTIVITY: i32 = 3030;
const IDC_LIST_ONDEMAND: i32 = 3031;

const IDC_BTN_OD_OPEN: i32 = 3040;
const IDC_BTN_OD_PIN: i32 = 3041;
const IDC_BTN_OD_FREE: i32 = 3042;
const IDC_BTN_OD_REFRESH: i32 = 3043;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Activity,
    OnDemand,
}

static STATUS_HWND: AtomicUsize = AtomicUsize::new(0);
static CURRENT_TAB: AtomicUsize = AtomicUsize::new(0);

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
        hbrBackground: (COLOR_BTNFACE + 1) as _,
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

    let w = 600;
    let h = 500;
    let x = (work.right - w - 12).max(work.left + 12);
    let y = (work.bottom - h - 12).max(work.top + 12);

    let title_w = to_wide("KanoAyu OneDrive Client — 同期ステータス・ファイルオンデマンド");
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
    let font = create_ui_font(-13, FontWeightKind::Regular);
    let bold = create_ui_font(-15, FontWeightKind::Bold);

    create_label(hwnd, IDC_LBL_ACCOUNT, "KanoAyu OneDrive Client", 14, 10, 560, 22, bold);
    create_label(hwnd, IDC_LBL_STATUS, "状態を確認中...", 14, 34, 560, 20, font);
    create_label(hwnd, IDC_LBL_QUOTA, "容量: 未サインイン", 14, 56, 280, 18, font);

    let bar = unsafe {
        CreateWindowExW(
            0,
            PROGRESS_CLASSW,
            ptr::null(),
            WS_CHILD | WS_VISIBLE,
            304,
            56,
            266,
            16,
            hwnd,
            IDC_BAR_QUOTA as usize as _,
            hinst,
            ptr::null(),
        )
    };
    unsafe {
        SendMessageW(bar, PBM_SETRANGE32, 0, 100);
    }

    create_btn(hwnd, IDC_BTN_OPEN_DIR, "フォルダーを開く", 14, 84, 130, 28, font);
    create_btn(hwnd, IDC_BTN_SYNC_NOW, "今すぐ同期", 152, 84, 100, 28, font);
    create_btn(hwnd, IDC_BTN_CONFIRM, "確認待ち (0)", 260, 84, 146, 28, font);
    create_btn(hwnd, IDC_BTN_SETTINGS, "アカウント・設定", 414, 84, 156, 28, font);

    create_btn(hwnd, IDC_TAB_ACTIVITY, "最近のアクティビティ", 14, 122, 170, 26, bold);
    create_btn(hwnd, IDC_TAB_ONDEMAND, "ファイルオンデマンド管理", 190, 122, 190, 26, bold);

    let lv_act = create_listview(hwnd, IDC_LIST_ACTIVITY, 14, 154, 556, 256, font);
    insert_col(lv_act, 0, "時刻", 72);
    insert_col(lv_act, 1, "ファイル", 210);
    insert_col(lv_act, 2, "処理内容", 268);

    let lv_od = create_listview(hwnd, IDC_LIST_ONDEMAND, 14, 154, 556, 256, font);
    insert_col(lv_od, 0, "ファイルパス", 240);
    insert_col(lv_od, 1, "オンデマンド状態", 190);
    insert_col(lv_od, 2, "サイズ", 118);

    create_btn(hwnd, IDC_BTN_OD_OPEN, "ダウンロードして開く", 14, 420, 148, 30, font);
    create_btn(hwnd, IDC_BTN_OD_PIN, "常にデバイスに保持", 170, 420, 142, 30, font);
    create_btn(hwnd, IDC_BTN_OD_FREE, "空き領域を増やす", 320, 420, 142, 30, font);
    create_btn(hwnd, IDC_BTN_OD_REFRESH, "一覧更新", 470, 420, 100, 30, font);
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
        ShowWindow(GetDlgItem(hwnd, IDC_BTN_OD_REFRESH), show_od);
    }
}

fn refresh_window_contents(hwnd: HWND) {
    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };

    let (account, status_txt, quota_txt, quota_pct, pending_cnt, activities, od_items) = {
        let g = eng.state.lock().unwrap();
        let acc = if g.is_signed_in {
            if g.quota.owner_name.is_empty() {
                "サインイン済み (OneDrive)".to_string()
            } else {
                format!("OneDrive — {}", g.quota.owner_name)
            }
        } else {
            "OneDrive — 未サインイン（設定からログインしてください）".to_string()
        };

        let (q_txt, q_pct) = if g.quota.total_bytes > 0 {
            let pct = ((g.quota.used_bytes.saturating_mul(100)) / g.quota.total_bytes).min(100);
            (
                format!(
                    "使用容量: {} / {} ({}%)",
                    format_bytes_human(g.quota.used_bytes),
                    format_bytes_human(g.quota.total_bytes),
                    pct
                ),
                pct as usize,
            )
        } else {
            ("容量情報: 同期後に表示されます".to_string(), 0usize)
        };

        let items: Vec<(String, PinState, u64)> = g
            .store
            .items
            .values()
            .filter(|v| !v.is_folder)
            .map(|v| (v.rel_path.clone(), v.pin_state, v.size))
            .collect();

        (
            acc,
            g.status_text.clone(),
            q_txt,
            q_pct,
            g.pending_approvals.len(),
            g.activities.clone(),
            items,
        )
    };

    unsafe {
        set_window_text(GetDlgItem(hwnd, IDC_LBL_ACCOUNT), &account);
        set_window_text(GetDlgItem(hwnd, IDC_LBL_STATUS), &format!("状態: {}", status_txt));
        set_window_text(GetDlgItem(hwnd, IDC_LBL_QUOTA), &quota_txt);
        SendMessageW(GetDlgItem(hwnd, IDC_BAR_QUOTA), PBM_SETPOS, quota_pct, 0);
        set_window_text(
            GetDlgItem(hwnd, IDC_BTN_CONFIRM),
            &format!("確認待ち ({})", pending_cnt),
        );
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
    let cls = to_wide("STATIC");
    let txt = to_wide(text);
    let ctrl = unsafe {
        CreateWindowExW(
            0,
            cls.as_ptr(),
            txt.as_ptr(),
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
    let cls = to_wide("BUTTON");
    let txt = to_wide(text);
    let btn = unsafe {
        CreateWindowExW(
            0,
            cls.as_ptr(),
            txt.as_ptr(),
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
    apply_font(btn, font);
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
            (LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES) as LPARAM,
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
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            match id {
                IDC_BTN_OPEN_DIR => {
                    if let Some(eng) = global_engine() {
                        let dir = eng.state.lock().unwrap().config.sync_dir.clone();
                        let _ = std::fs::create_dir_all(&dir);
                        shell_open_target(&dir);
                    }
                }
                IDC_BTN_SYNC_NOW => {
                    if let Some(eng) = global_engine() {
                        eng.trigger_sync();
                    }
                }
                IDC_BTN_CONFIRM => confirm_dlg::show_confirm_window(),
                IDC_BTN_SETTINGS => settings_dlg::show_settings_window(),
                IDC_TAB_ACTIVITY => {
                    switch_tab(hwnd, ActiveTab::Activity);
                    refresh_window_contents(hwnd);
                }
                IDC_TAB_ONDEMAND => {
                    switch_tab(hwnd, ActiveTab::OnDemand);
                    refresh_window_contents(hwnd);
                }
                IDC_BTN_OD_OPEN => handle_ondemand_open_or_pin(hwnd, PinState::Hydrated),
                IDC_BTN_OD_PIN => handle_ondemand_open_or_pin(hwnd, PinState::AlwaysKeep),
                IDC_BTN_OD_FREE => handle_ondemand_free_space(hwnd),
                IDC_BTN_OD_REFRESH => refresh_window_contents(hwnd),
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
