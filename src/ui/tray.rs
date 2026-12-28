use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetForegroundWindow, TrackPopupMenu, TranslateMessage, MF_SEPARATOR, MF_STRING, MSG,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

use crate::config::sync_log_path;
use crate::types::EngineStatus;
use crate::ui::{
    confirm_dlg, global_engine, load_res_icon, module_handle, settings_dlg, shell_open_target,
    status_wnd, to_wide, wizard_dlg, IDI_TRAY_PAUSED, IDI_TRAY_SYNCED, IDI_TRAY_SYNCING,
    IDI_TRAY_WARN, WM_APP_NEEDS_CONFIRM, WM_APP_SHOW_STATUS, WM_APP_STATE_UPDATED, WM_APP_TRAY,
};

pub const TRAY_WND_CLASS: &str = "KanoAyuOneDriveHiddenWnd";

const TRAY_ICON_UID: u32 = 1;
const IDM_OPEN_STATUS: usize = 1001;
const IDM_OPEN_FOLDER: usize = 1002;
const IDM_OPEN_ONLINE: usize = 1003;
const IDM_SYNC_NOW: usize = 1004;
const IDM_FORCE_RESYNC: usize = 1005;
const IDM_OPEN_CONFIRM: usize = 1006;
const IDM_TOGGLE_PAUSE: usize = 1007;
const IDM_SIGNIN_WIZARD: usize = 1008;
const IDM_SETTINGS: usize = 1009;
const IDM_OPEN_LOG: usize = 1010;
const IDM_EXIT: usize = 1011;

static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

pub fn create_tray_window() -> HWND {
    let class_w = to_wide(TRAY_WND_CLASS);
    let hinst = module_handle();

    let tb_msg_name = to_wide("TaskbarCreated");
    let tb_msg = unsafe { RegisterWindowMessageW(tb_msg_name.as_ptr()) };
    TASKBAR_CREATED_MSG.store(tb_msg, Ordering::Relaxed);

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(tray_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: load_res_icon(IDI_TRAY_SYNCED, 32, 32),
        hCursor: ptr::null_mut(),
        hbrBackground: ptr::null_mut(),
        lpszMenuName: ptr::null(),
        lpszClassName: class_w.as_ptr(),
        hIconSm: load_res_icon(IDI_TRAY_SYNCED, 16, 16),
    };

    unsafe {
        RegisterClassExW(&wc);
    }

    let title_w = to_wide("KanoAyu OneDrive Client");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        )
    };

    if !hwnd.is_null() {
        add_tray_icon(hwnd);
    }

    hwnd
}

pub fn run_message_loop() {
    let mut msg: MSG = unsafe { std::mem::zeroed() };

    unsafe {
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub fn request_app_exit() {
    let cls = to_wide(TRAY_WND_CLASS);
    unsafe {
        let hwnd = windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(cls.as_ptr(), ptr::null());
        if !hwnd.is_null() {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                hwnd,
                WM_COMMAND,
                IDM_EXIT,
                0,
            );
        } else {
            PostQuitMessage(0);
        }
    }
}

fn add_tray_icon(hwnd: HWND) {
    let mut nid = build_tray_nid(hwnd);
    unsafe {
        Shell_NotifyIconW(NIM_ADD, &mut nid);
    }
}

fn update_tray_icon(hwnd: HWND) {
    let mut nid = build_tray_nid(hwnd);
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &mut nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;

    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &mut nid);
    }
}

fn show_warn_balloon(hwnd: HWND, title: &str, body: &str) {
    let mut nid = build_tray_nid(hwnd);
    nid.uFlags |= NIF_INFO;
    nid.dwInfoFlags = NIIF_WARNING;

    let mut title_buf = [0u16; 64];
    copy_utf16_into(&mut title_buf, title);
    nid.szInfoTitle = title_buf;

    let mut info_buf = [0u16; 256];
    copy_utf16_into(&mut info_buf, body);
    nid.szInfo = info_buf;

    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &mut nid);
    }
}

fn build_tray_nid(hwnd: HWND) -> NOTIFYICONDATAW {
    let (status, tip_text) = match global_engine() {
        Some(eng) => {
            let g = eng.state.lock().unwrap();
            (g.status, format!("OneDrive - {}", g.status_text))
        }
        None => (EngineStatus::Offline, "KanoAyu OneDrive Client".to_string()),
    };

    let icon_id = match status {
        EngineStatus::Idle => IDI_TRAY_SYNCED,
        EngineStatus::Syncing => IDI_TRAY_SYNCING,
        EngineStatus::NeedsAttention => IDI_TRAY_WARN,
        EngineStatus::Paused | EngineStatus::Offline => IDI_TRAY_PAUSED,
    };

    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_APP_TRAY;
    nid.hIcon = load_res_icon(icon_id, 16, 16);

    let mut tip_buf = [0u16; 128];
    copy_utf16_into(&mut tip_buf, &tip_text);
    nid.szTip = tip_buf;

    nid
}

fn copy_utf16_into(dst: &mut [u16], src: &str) {
    dst.fill(0);
    let max_chars = dst.len().saturating_sub(1);

    for (i, unit) in src.encode_utf16().take(max_chars).enumerate() {
        dst[i] = unit;
    }
}

fn show_tray_context_menu(hwnd: HWND) {
    let (pending_cnt, is_paused, is_signed_in) = match global_engine() {
        Some(eng) => {
            let g = eng.state.lock().unwrap();
            (g.pending_approvals.len(), g.is_paused, g.is_signed_in)
        }
        None => (0, false, false),
    };

    let hmenu = unsafe { CreatePopupMenu() };
    if hmenu.is_null() {
        return;
    }

    append_menu_item(hmenu, IDM_OPEN_STATUS, "OneDrive フライアウトを表示");
    append_menu_item(hmenu, IDM_OPEN_FOLDER, "フォルダーを開く");
    append_menu_item(hmenu, IDM_OPEN_ONLINE, "オンラインで表示");
    unsafe {
        AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
    }

    if !is_signed_in {
        append_menu_item(hmenu, IDM_SIGNIN_WIZARD, "OneDrive にサインイン...");
    }

    append_menu_item(hmenu, IDM_SYNC_NOW, "今すぐ同期");
    append_menu_item(hmenu, IDM_FORCE_RESYNC, "すべて再同期 (キャッシュ再構築)");
    append_menu_item(
        hmenu,
        IDM_OPEN_CONFIRM,
        &format!("確認待ちファイルを確認 ({} 件)...", pending_cnt),
    );
    append_menu_item(
        hmenu,
        IDM_TOGGLE_PAUSE,
        if is_paused { "同期を再開" } else { "同期を一時停止" },
    );

    unsafe {
        AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
    }
    append_menu_item(hmenu, IDM_SETTINGS, "設定...");
    append_menu_item(hmenu, IDM_OPEN_LOG, "同期ログを開く");
    append_menu_item(hmenu, IDM_EXIT, "OneDrive の終了");

    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            ptr::null(),
        );
        DestroyMenu(hmenu);
    }
}

fn append_menu_item(
    hmenu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
    id: usize,
    text: &str,
) {
    let w = to_wide(text);
    unsafe {
        AppendMenuW(hmenu, MF_STRING, id, w.as_ptr());
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let tb_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if tb_msg != 0 && msg == tb_msg {
        add_tray_icon(hwnd);
        return 0;
    }

    match msg {
        WM_APP_TRAY => {
            let ev = (lparam as u32) & 0xFFFF;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                status_wnd::show_status_window();
            } else if ev == WM_RBUTTONUP {
                show_tray_context_menu(hwnd);
            }
            0
        }
        WM_APP_STATE_UPDATED => {
            update_tray_icon(hwnd);
            status_wnd::refresh_if_open();
            confirm_dlg::refresh_if_open();
            0
        }
        WM_APP_NEEDS_CONFIRM => {
            update_tray_icon(hwnd);
            let cnt = global_engine()
                .map(|e| e.state.lock().unwrap().pending_approvals.len())
                .unwrap_or(0);

            if cnt > 0 {
                show_warn_balloon(
                    hwnd,
                    "OneDrive 同期の確認が必要です",
                    &format!(
                        "問題が発生する可能性のあるファイルが {} 件検出されたためアップロードを保留しました。",
                        cnt
                    ),
                );
                confirm_dlg::show_confirm_window();
            }
            0
        }
        WM_APP_SHOW_STATUS => {
            status_wnd::show_status_window();
            0
        }
        WM_COMMAND => {
            handle_tray_command(hwnd, (wparam & 0xFFFF) as usize);
            0
        }
        WM_DESTROY => {
            remove_tray_icon(hwnd);
            if let Some(eng) = global_engine() {
                eng.shutdown.store(true, Ordering::Relaxed);
                eng.trigger_sync();
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn handle_tray_command(hwnd: HWND, id: usize) {
    match id {
        IDM_OPEN_STATUS => status_wnd::show_status_window(),
        IDM_OPEN_FOLDER => {
            if let Some(eng) = global_engine() {
                let dir = eng.state.lock().unwrap().config.sync_dir.clone();
                let _ = std::fs::create_dir_all(&dir);
                shell_open_target(&dir);
            }
        }
        IDM_OPEN_ONLINE => shell_open_target("https://onedrive.live.com"),
        IDM_SYNC_NOW => {
            if let Some(eng) = global_engine() {
                eng.trigger_sync();
            }
        }
        IDM_FORCE_RESYNC => {
            if let Some(eng) = global_engine() {
                eng.force_resync();
            }
        }
        IDM_OPEN_CONFIRM => confirm_dlg::show_confirm_window(),
        IDM_SIGNIN_WIZARD => wizard_dlg::show_setup_wizard(),
        IDM_TOGGLE_PAUSE => {
            if let Some(eng) = global_engine() {
                {
                    let mut g = eng.state.lock().unwrap();
                    g.is_paused = !g.is_paused;
                    g.status = if g.is_paused {
                        EngineStatus::Paused
                    } else {
                        EngineStatus::Idle
                    };
                    g.status_text = if g.is_paused {
                        "同期は一時停止中です".to_string()
                    } else {
                        "同期を再開しました".to_string()
                    };
                }
                update_tray_icon(hwnd);
                status_wnd::refresh_if_open();
                eng.trigger_sync();
            }
        }
        IDM_SETTINGS => settings_dlg::show_settings_window(),
        IDM_OPEN_LOG => {
            if let Some(eng) = global_engine() {
                let log = sync_log_path(&eng.state.lock().unwrap().data_dir);
                if !log.exists() {
                    let _ = std::fs::write(&log, "KanoAyu OneDrive Client sync log\r\n");
                }
                shell_open_target(&log.to_string_lossy());
            }
        }
        IDM_EXIT => {
            remove_tray_icon(hwnd);
            if let Some(eng) = global_engine() {
                eng.shutdown.store(true, Ordering::Relaxed);
                eng.trigger_sync();
            }
            unsafe {
                PostQuitMessage(0);
            }
        }
        _ => {}
    }
}
