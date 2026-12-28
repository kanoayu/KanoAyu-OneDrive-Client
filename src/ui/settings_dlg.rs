use std::env;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, SetBkColor, SetBkMode, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Controls::{PBM_SETPOS, PBM_SETRANGE32, PROGRESS_CLASSW};
use windows_sys::Win32::UI::Shell::{
    SHBrowseForFolderW, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgItem, GetSystemMetrics, PostMessageW,
    RegisterClassExW, SendMessageW, SetForegroundWindow, ShowWindow, BM_GETCHECK, BM_SETCHECK,
    BS_AUTOCHECKBOX, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBS_DROPDOWNLIST,
    ES_AUTOHSCROLL, ES_READONLY, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_RESTORE, SW_SHOW, WM_CLOSE,
    WM_COMMAND, WM_CTLCOLORSTATIC, WM_DESTROY, WM_PAINT, WNDCLASSEXW, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::auth::{
    clear_tokens, poll_device_token, run_loopback_pkce, save_tokens, start_device_code,
};
use crate::config::{export_bundled_client_id, resolve_client_id, save_config, sync_log_path};
use crate::registry::{apply_autostart, apply_shell_integration};
use crate::types::{RegistryOp, SyncMode, ToggleState};
use crate::ui::{
    apply_font, copy_to_clipboard, create_ui_font, draw_line, draw_onedrive_cloud, fill_solid_rect,
    format_bytes_human, get_window_text, global_engine, load_res_icon, module_handle,
    set_window_text, shell_open_target, show_error_box, show_info_box, status_wnd, to_wide,
    white_brush, wizard_dlg, FontWeightKind, COLOR_BORDER_GRAY, COLOR_ONEDRIVE_BLUE,
    COLOR_SIDEBAR_BG, COLOR_SURFACE_WHITE, IDI_APP_MAIN, WM_APP_AUTH_RESULT, WM_APP_DEVICE_PROMPT,
};

const SETTINGS_CLASS: &str = "KanoAyuOneDriveSettingsV2";
const BST_CHECKED: usize = 1;

// Left navigation rail buttons
const IDC_NAV_SYNC: i32 = 4001;
const IDC_NAV_ACCOUNT: i32 = 4002;
const IDC_NAV_ADVANCED: i32 = 4003;
const IDC_NAV_ABOUT: i32 = 4004;

// Page 0: Sync & Backup
const IDC_P0_TITLE: i32 = 4100;
const IDC_P0_LBL_DIR: i32 = 4101;
const IDC_EDIT_SYNC_DIR: i32 = 4102;
const IDC_BTN_BROWSE_DIR: i32 = 4103;
const IDC_P0_LBL_MODE: i32 = 4104;
const IDC_COMBO_MODE: i32 = 4105;
const IDC_P0_LBL_WARN: i32 = 4106;
const IDC_EDIT_WARN_MB: i32 = 4107;
const IDC_P0_LBL_POLL: i32 = 4108;
const IDC_EDIT_POLL_SEC: i32 = 4109;
const IDC_CHK_AUTOSTART: i32 = 4110;
const IDC_BTN_REG_SHELL: i32 = 4111;
const IDC_BTN_UNREG_SHELL: i32 = 4112;
const IDC_P0_NOTE: i32 = 4113;

// Page 1: Account
const IDC_P1_TITLE: i32 = 4200;
const IDC_P1_USER: i32 = 4201;
const IDC_P1_AUTH_SRC: i32 = 4202;
const IDC_P1_QUOTA_TXT: i32 = 4203;
const IDC_P1_QUOTA_BAR: i32 = 4204;
const IDC_BTN_OPEN_WIZARD: i32 = 4205;
const IDC_BTN_SIGNOUT: i32 = 4206;
const IDC_BTN_FORCE_RESYNC: i32 = 4207;
const IDC_BTN_OPEN_LOG: i32 = 4208;

// Page 2: Advanced (Custom Entra ID / Bundling)
const IDC_P2_TITLE: i32 = 4300;
const IDC_P2_DESC: i32 = 4301;
const IDC_P2_LBL_CID: i32 = 4302;
const IDC_EDIT_CLIENT_ID: i32 = 4303;
const IDC_P2_LBL_TENANT: i32 = 4304;
const IDC_EDIT_TENANT: i32 = 4305;
const IDC_BTN_EXPORT_CID: i32 = 4306;
const IDC_BTN_ENTRA_GUIDE: i32 = 4307;
const IDC_BTN_DEV_LOGIN: i32 = 4308;
const IDC_BTN_PKCE_LOGIN: i32 = 4309;
const IDC_EDIT_DEV_CODE: i32 = 4310;

// Page 3: About
const IDC_P3_TITLE: i32 = 4400;
const IDC_P3_BODY: i32 = 4401;

// Bottom bar
const IDC_BTN_SAVE: i32 = 4901;
const IDC_BTN_CLOSE: i32 = 4902;

const PAGE0_IDS: &[i32] = &[
    IDC_P0_TITLE,
    IDC_P0_LBL_DIR,
    IDC_EDIT_SYNC_DIR,
    IDC_BTN_BROWSE_DIR,
    IDC_P0_LBL_MODE,
    IDC_COMBO_MODE,
    IDC_P0_LBL_WARN,
    IDC_EDIT_WARN_MB,
    IDC_P0_LBL_POLL,
    IDC_EDIT_POLL_SEC,
    IDC_CHK_AUTOSTART,
    IDC_BTN_REG_SHELL,
    IDC_BTN_UNREG_SHELL,
    IDC_P0_NOTE,
];

const PAGE1_IDS: &[i32] = &[
    IDC_P1_TITLE,
    IDC_P1_USER,
    IDC_P1_AUTH_SRC,
    IDC_P1_QUOTA_TXT,
    IDC_P1_QUOTA_BAR,
    IDC_BTN_OPEN_WIZARD,
    IDC_BTN_SIGNOUT,
    IDC_BTN_FORCE_RESYNC,
    IDC_BTN_OPEN_LOG,
];

const PAGE2_IDS: &[i32] = &[
    IDC_P2_TITLE,
    IDC_P2_DESC,
    IDC_P2_LBL_CID,
    IDC_EDIT_CLIENT_ID,
    IDC_P2_LBL_TENANT,
    IDC_EDIT_TENANT,
    IDC_BTN_EXPORT_CID,
    IDC_BTN_ENTRA_GUIDE,
    IDC_BTN_DEV_LOGIN,
    IDC_BTN_PKCE_LOGIN,
    IDC_EDIT_DEV_CODE,
];

const PAGE3_IDS: &[i32] = &[IDC_P3_TITLE, IDC_P3_BODY];

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    Sync,
    Account,
    Advanced,
    About,
}

static SETTINGS_HWND: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct SettingsAuthScratch {
    device_code: String,
    device_url: String,
    auth_ok: bool,
    auth_msg: String,
    cancel_flag: Option<Arc<AtomicBool>>,
}

static SCRATCH: OnceLock<Mutex<SettingsAuthScratch>> = OnceLock::new();

fn scratch() -> &'static Mutex<SettingsAuthScratch> {
    SCRATCH.get_or_init(|| Mutex::new(SettingsAuthScratch::default()))
}

pub fn show_settings_window() {
    let existing = SETTINGS_HWND.load(Ordering::Relaxed) as HWND;
    if !existing.is_null() {
        unsafe {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
        load_values_into_ui(existing);
        return;
    }

    let class_w = to_wide(SETTINGS_CLASS);
    let hinst = module_handle();

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(settings_wnd_proc),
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

    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let w = 680;
    let h = 500;
    let x = (sw - w) / 2;
    let y = (sh - h) / 2;

    let title_w = to_wide("Microsoft OneDrive の設定 — KanoAyu OneDrive Client");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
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

    SETTINGS_HWND.store(hwnd as usize, Ordering::Relaxed);
    build_controls(hwnd);
    load_values_into_ui(hwnd);
    switch_page(hwnd, SettingsPage::Sync);

    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

fn build_controls(hwnd: HWND) {
    let font = create_ui_font(-13, FontWeightKind::Regular);
    let bold = create_ui_font(-14, FontWeightKind::Bold);
    let h1 = create_ui_font(-18, FontWeightKind::Bold);

    // Left Sidebar Navigation (x=12..156)
    add_btn(hwnd, IDC_NAV_SYNC, "同期とバックアップ", 12, 74, 144, 34, bold);
    add_btn(hwnd, IDC_NAV_ACCOUNT, "アカウント", 12, 114, 144, 34, bold);
    add_btn(hwnd, IDC_NAV_ADVANCED, "詳細設定 (認証ID)", 12, 154, 144, 34, bold);
    add_btn(hwnd, IDC_NAV_ABOUT, "バージョン情報", 12, 194, 144, 34, bold);

    // Page 0: Sync & Backup (x=188..648)
    add_label(hwnd, IDC_P0_TITLE, "同期とバックアップ", 188, 20, 440, 26, h1);
    add_label(hwnd, IDC_P0_LBL_DIR, "OneDrive フォルダーの場所:", 188, 60, 440, 20, bold);
    add_edit(hwnd, IDC_EDIT_SYNC_DIR, 188, 84, 360, 24, font, 0);
    add_btn(hwnd, IDC_BTN_BROWSE_DIR, "変更...", 556, 83, 88, 26, font);

    add_label(hwnd, IDC_P0_LBL_MODE, "ファイル オンデマンド設定:", 188, 124, 440, 20, bold);
    let combo = unsafe {
        CreateWindowExW(
            0,
            to_wide("COMBOBOX").as_ptr(),
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST as u32,
            188,
            148,
            456,
            120,
            hwnd,
            IDC_COMBO_MODE as usize as _,
            module_handle(),
            ptr::null(),
        )
    };
    apply_font(combo, font);
    add_combo_item(combo, "ファイル オンデマンド (.odstub・ディスク容量を節約・推奨)");
    add_combo_item(combo, "すべてのファイルをこのデバイスにダウンロード (フル同期)");

    add_label(hwnd, IDC_P0_LBL_WARN, "大容量ファイル確認閾値 (MB):", 188, 190, 190, 20, font);
    add_edit(hwnd, IDC_EDIT_WARN_MB, 382, 187, 74, 24, font, 0);

    add_label(hwnd, IDC_P0_LBL_POLL, "定期チェック間隔 (秒):", 470, 190, 120, 20, font);
    add_edit(hwnd, IDC_EDIT_POLL_SEC, 594, 187, 50, 24, font, 0);

    let chk = unsafe {
        CreateWindowExW(
            0,
            to_wide("BUTTON").as_ptr(),
            to_wide("OS サインイン時に OneDrive を自動的に開始する").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            188,
            232,
            440,
            24,
            hwnd,
            IDC_CHK_AUTOSTART as usize as _,
            module_handle(),
            ptr::null(),
        )
    };
    apply_font(chk, font);

    add_btn(
        hwnd,
        IDC_BTN_REG_SHELL,
        "エクスプローラー連携 (.odstub / 右クリック) を登録",
        188,
        270,
        286,
        30,
        font,
    );
    add_btn(hwnd, IDC_BTN_UNREG_SHELL, "連携を解除", 482, 270, 162, 30, font);

    add_label(
        hwnd,
        IDC_P0_NOTE,
        "※ desktop.ini・Thumbs.db・システムファイルは自動でアップロード対象から除外されます。\n※ .pst / .sqlite / .vhdx / .lnk 等の問題ファイルは同期前に確認画面を表示します。",
        188,
        318,
        456,
        46,
        font,
    );

    // Page 1: Account
    add_label(hwnd, IDC_P1_TITLE, "アカウント", 188, 20, 440, 26, h1);
    add_label(hwnd, IDC_P1_USER, "アカウント: 確認中...", 188, 62, 456, 22, bold);
    add_label(hwnd, IDC_P1_AUTH_SRC, "認証方式: -", 188, 88, 456, 20, font);
    add_label(hwnd, IDC_P1_QUOTA_TXT, "ストレージ使用量: -", 188, 124, 456, 20, font);

    let bar = unsafe {
        CreateWindowExW(
            0,
            PROGRESS_CLASSW,
            ptr::null(),
            WS_CHILD | WS_VISIBLE,
            188,
            150,
            456,
            16,
            hwnd,
            IDC_P1_QUOTA_BAR as usize as _,
            module_handle(),
            ptr::null(),
        )
    };
    unsafe {
        SendMessageW(bar, PBM_SETRANGE32, 0, 100);
    }

    add_btn(hwnd, IDC_BTN_OPEN_WIZARD, "サインイン / アカウント設定ウィザードを開く", 188, 190, 310, 32, bold);
    add_btn(hwnd, IDC_BTN_SIGNOUT, "この PC のリンク解除", 506, 190, 138, 32, font);

    add_btn(hwnd, IDC_BTN_FORCE_RESYNC, "すべて再同期 (デルタキャッシュ再構築)", 188, 240, 260, 30, font);
    add_btn(hwnd, IDC_BTN_OPEN_LOG, "同期診断ログを開く (sync.log)", 456, 240, 188, 30, font);

    // Page 2: Advanced (Custom Client ID)
    add_label(hwnd, IDC_P2_TITLE, "詳細設定（開発者・法人向けカスタム Client ID）", 188, 20, 460, 26, h1);
    add_label(
        hwnd,
        IDC_P2_DESC,
        "通常は空欄のままでも Entra ID 不要でサインインできます。\n開発者が無料で1つ登録した Client ID を「client_id.txt」へ書き出して同梱すると、\n配布先の全ユーザーが Entra ID 登録不要のまま自動PKCE・デバイスコード認証を使えます。",
        188,
        56,
        460,
        58,
        font,
    );
    add_label(hwnd, IDC_P2_LBL_CID, "カスタム Client ID (任意):", 188, 126, 170, 20, font);
    add_edit(hwnd, IDC_EDIT_CLIENT_ID, 188, 150, 332, 24, font, 0);
    add_label(hwnd, IDC_P2_LBL_TENANT, "Tenant:", 528, 126, 100, 20, font);
    add_edit(hwnd, IDC_EDIT_TENANT, 528, 150, 116, 24, font, 0);

    add_btn(hwnd, IDC_BTN_EXPORT_CID, "配布用 client_id.txt に書き出し", 188, 188, 224, 28, font);
    add_btn(hwnd, IDC_BTN_ENTRA_GUIDE, "無料 Client ID 登録ガイド", 420, 188, 224, 28, font);

    add_btn(hwnd, IDC_BTN_DEV_LOGIN, "このIDでデバイスコード認証", 188, 232, 224, 30, bold);
    add_btn(hwnd, IDC_BTN_PKCE_LOGIN, "このIDでブラウザ認証 (PKCE)", 420, 232, 224, 30, font);

    add_edit(hwnd, IDC_EDIT_DEV_CODE, 188, 274, 456, 24, font, ES_READONLY as u32);

    // Page 3: About
    add_label(hwnd, IDC_P3_TITLE, "KanoAyu OneDrive Client v1.1.0", 188, 20, 440, 26, h1);
    let about_text = concat!(
        "LiberNT / ReactOS / Windows 対応 超軽量 Rust 製 OneDrive クライアント\n\n",
        "・言語 / UI: Rust + 純粋 Win32 GDI (WebView2 / cldflt.sys 不要)\n",
        "・通信: rustls + webpki-roots (OS の SChannel に依存しない TLS 1.2/1.3)\n",
        "・互換レイヤ: Static CRT (+crt-static) + YY-Thunks v1.2.3 (NT 5.1〜NT 10.0)\n",
        "・ファイル保護: desktop.ini 等の自動除外 + 問題ファイル確認キュー\n",
        "・ライセンス: MIT License (Copyright (c) 2026 KanoAyu)"
    );
    add_label(hwnd, IDC_P3_BODY, about_text, 188, 62, 456, 220, font);

    // Bottom buttons
    add_btn(hwnd, IDC_BTN_SAVE, "設定を保存", 448, 412, 116, 32, bold);
    add_btn(hwnd, IDC_BTN_CLOSE, "閉じる", 572, 412, 76, 32, font);
}

fn switch_page(hwnd: HWND, page: SettingsPage) {
    let groups = [
        (SettingsPage::Sync, PAGE0_IDS),
        (SettingsPage::Account, PAGE1_IDS),
        (SettingsPage::Advanced, PAGE2_IDS),
        (SettingsPage::About, PAGE3_IDS),
    ];

    for (p, ids) in groups {
        let cmd = if p == page { SW_SHOW } else { SW_HIDE };
        for &id in ids {
            unsafe {
                ShowWindow(GetDlgItem(hwnd, id), cmd);
            }
        }
    }
}

fn load_values_into_ui(hwnd: HWND) {
    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };

    let (cfg, signed_in, quota) = {
        let g = eng.state.lock().unwrap();
        (g.config.clone(), g.is_signed_in, g.quota.clone())
    };
    let (_, src) = resolve_client_id(&cfg);

    unsafe {
        set_window_text(GetDlgItem(hwnd, IDC_EDIT_SYNC_DIR), &cfg.sync_dir);
        set_window_text(GetDlgItem(hwnd, IDC_EDIT_CLIENT_ID), &cfg.client_id);
        set_window_text(GetDlgItem(hwnd, IDC_EDIT_TENANT), &cfg.tenant);
        set_window_text(
            GetDlgItem(hwnd, IDC_EDIT_WARN_MB),
            &cfg.large_file_warn_mb.to_string(),
        );
        set_window_text(
            GetDlgItem(hwnd, IDC_EDIT_POLL_SEC),
            &cfg.poll_interval_secs.to_string(),
        );

        let mode_idx = match cfg.sync_mode {
            SyncMode::OnDemand => 0usize,
            SyncMode::FullSync => 1usize,
        };
        SendMessageW(GetDlgItem(hwnd, IDC_COMBO_MODE), CB_SETCURSEL, mode_idx, 0);

        let chk_val = match cfg.auto_start {
            ToggleState::Enabled => BST_CHECKED,
            ToggleState::Disabled => 0,
        };
        SendMessageW(GetDlgItem(hwnd, IDC_CHK_AUTOSTART), BM_SETCHECK, chk_val, 0);

        let user_txt = if signed_in {
            if quota.owner_name.is_empty() {
                "アカウント: サインイン済み (OneDrive)".to_string()
            } else {
                format!("アカウント: {} (サインイン済み)", quota.owner_name)
            }
        } else {
            "アカウント: 未サインイン".to_string()
        };
        set_window_text(GetDlgItem(hwnd, IDC_P1_USER), &user_txt);
        set_window_text(
            GetDlgItem(hwnd, IDC_P1_AUTH_SRC),
            &format!("現在の認証IDソース: {}", src.label_ja()),
        );

        let (q_txt, pct) = if quota.total_bytes > 0 {
            let p = ((quota.used_bytes.saturating_mul(100)) / quota.total_bytes).min(100);
            (
                format!(
                    "ストレージ使用量: {} / {} ({}%)",
                    format_bytes_human(quota.used_bytes),
                    format_bytes_human(quota.total_bytes),
                    p
                ),
                p as usize,
            )
        } else {
            ("ストレージ使用量: サインイン後に表示されます".to_string(), 0usize)
        };
        set_window_text(GetDlgItem(hwnd, IDC_P1_QUOTA_TXT), &q_txt);
        SendMessageW(GetDlgItem(hwnd, IDC_P1_QUOTA_BAR), PBM_SETPOS, pct, 0);
    }
}

fn persist_current_form(hwnd: HWND) -> Result<bool, String> {
    let eng = global_engine().ok_or_else(|| "エンジン未初期化".to_string())?;

    let cid = unsafe { get_window_text(GetDlgItem(hwnd, IDC_EDIT_CLIENT_ID)) }
        .trim()
        .to_string();
    let tenant = unsafe { get_window_text(GetDlgItem(hwnd, IDC_EDIT_TENANT)) }
        .trim()
        .to_string();
    let sync_dir = unsafe { get_window_text(GetDlgItem(hwnd, IDC_EDIT_SYNC_DIR)) }
        .trim()
        .to_string();
    let warn_mb = unsafe { get_window_text(GetDlgItem(hwnd, IDC_EDIT_WARN_MB)) }
        .trim()
        .parse::<u64>()
        .unwrap_or(100);
    let poll_secs = unsafe { get_window_text(GetDlgItem(hwnd, IDC_EDIT_POLL_SEC)) }
        .trim()
        .parse::<u64>()
        .unwrap_or(30)
        .max(10);

    let mode_sel = unsafe { SendMessageW(GetDlgItem(hwnd, IDC_COMBO_MODE), CB_GETCURSEL, 0, 0) };
    let sync_mode = if mode_sel == 1 {
        SyncMode::FullSync
    } else {
        SyncMode::OnDemand
    };

    let auto_chk = unsafe { SendMessageW(GetDlgItem(hwnd, IDC_CHK_AUTOSTART), BM_GETCHECK, 0, 0) };
    let auto_start = if auto_chk == BST_CHECKED as isize {
        ToggleState::Enabled
    } else {
        ToggleState::Disabled
    };

    let dir_changed = {
        let mut g = eng.state.lock().unwrap();
        let changed = !sync_dir.is_empty() && !g.config.sync_dir.eq_ignore_ascii_case(&sync_dir);
        g.config.client_id = cid;
        g.config.tenant = if tenant.is_empty() {
            "common".to_string()
        } else {
            tenant
        };
        if !sync_dir.is_empty() {
            g.config.sync_dir = sync_dir;
        }
        g.config.sync_mode = sync_mode;
        g.config.large_file_warn_mb = warn_mb;
        g.config.poll_interval_secs = poll_secs;
        g.config.auto_start = auto_start;
        save_config(&g.data_dir, &g.config).map_err(|e| e.to_string())?;
        changed
    };

    if let Ok(exe) = env::current_exe() {
        let op = match auto_start {
            ToggleState::Enabled => RegistryOp::Register,
            ToggleState::Disabled => RegistryOp::Unregister,
        };
        let _ = apply_autostart(&exe, op);
    }

    Ok(dir_changed)
}

fn on_save_settings(hwnd: HWND) {
    match persist_current_form(hwnd) {
        Ok(dir_changed) => {
            if let Some(eng) = global_engine() {
                if dir_changed {
                    eng.reset_for_new_sync_dir();
                } else {
                    eng.trigger_sync();
                }
            }
            status_wnd::refresh_if_open();
            show_info_box(hwnd, "保存しました", "設定を保存し、同期を更新しました。");
            load_values_into_ui(hwnd);
        }
        Err(e) => show_error_box(hwnd, "保存エラー", &e),
    }
}

fn start_custom_device_login(hwnd: HWND) {
    let _ = persist_current_form(hwnd);
    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };
    let (data_dir, cfg) = {
        let g = eng.state.lock().unwrap();
        (g.data_dir.clone(), g.config.clone())
    };
    let (cid, _) = resolve_client_id(&cfg);
    let tenant = cfg.tenant.clone();

    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut s = scratch().lock().unwrap();
        if let Some(prev) = &s.cancel_flag {
            prev.store(true, Ordering::Relaxed);
        }
        s.cancel_flag = Some(Arc::clone(&cancel));
    }

    let hwnd_usize = hwnd as usize;
    thread::spawn(move || match start_device_code(&cid, &tenant) {
        Ok(prompt) => {
            {
                let mut s = scratch().lock().unwrap();
                s.device_code = prompt.user_code.clone();
                s.device_url = prompt.verification_uri.clone();
            }
            unsafe {
                PostMessageW(hwnd_usize as HWND, WM_APP_DEVICE_PROMPT, 0, 0);
            }
            let res = poll_device_token(&cid, &tenant, &prompt, &cancel);
            finish_adv_auth(hwnd_usize, &data_dir, res);
        }
        Err(e) => finish_adv_auth(hwnd_usize, &data_dir, Err(e)),
    });
}

fn start_custom_pkce_login(hwnd: HWND) {
    let _ = persist_current_form(hwnd);
    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };
    let (data_dir, cfg) = {
        let g = eng.state.lock().unwrap();
        (g.data_dir.clone(), g.config.clone())
    };
    let (cid, _) = resolve_client_id(&cfg);
    let tenant = cfg.tenant.clone();

    let hwnd_usize = hwnd as usize;
    thread::spawn(move || {
        let res = run_loopback_pkce(&cid, &tenant, |url| shell_open_target(url));
        finish_adv_auth(hwnd_usize, &data_dir, res);
    });
}

fn finish_adv_auth(
    hwnd_usize: usize,
    data_dir: &std::path::Path,
    res: Result<crate::auth::StoredTokens, crate::auth::AuthError>,
) {
    let (ok, msg) = match res {
        Ok(tokens) => match save_tokens(data_dir, &tokens) {
            Ok(_) => (true, "サインインが完了しました！同期を開始します。".to_string()),
            Err(e) => (false, e.to_string()),
        },
        Err(e) => (false, e.to_string()),
    };

    {
        let mut s = scratch().lock().unwrap();
        s.auth_ok = ok;
        s.auth_msg = msg;
    }

    if ok {
        if let Some(eng) = global_engine() {
            {
                let mut g = eng.state.lock().unwrap();
                g.is_signed_in = true;
                g.last_error = None;
            }
            eng.trigger_sync();
        }
    }

    unsafe {
        PostMessageW(hwnd_usize as HWND, WM_APP_AUTH_RESULT, 0, 0);
    }
}

fn browse_sync_folder(hwnd: HWND) {
    let title = to_wide("OneDrive 同期フォルダーを選択");
    let bi = BROWSEINFOW {
        hwndOwner: hwnd,
        pidlRoot: ptr::null_mut(),
        pszDisplayName: ptr::null_mut(),
        lpszTitle: title.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
        lpfn: None,
        lParam: 0,
        iImage: 0,
    };

    unsafe {
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return;
        }

        let mut path_buf = [0u16; 1024];
        if SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr()) != 0 {
            let len = path_buf.iter().position(|&c| c == 0).unwrap_or(0);
            let folder = String::from_utf16_lossy(&path_buf[..len]);
            set_window_text(GetDlgItem(hwnd, IDC_EDIT_SYNC_DIR), &folder);
        }

        CoTaskMemFree(pidl as *const _);
    }
}

fn show_entra_guide(hwnd: HWND) {
    let guide = concat!(
        "【開発者向け：1つの無料 Client ID で全ユーザーに配布する手順】\n\n",
        "※ 一般ユーザーに Entra ID を作らせる必要はありません！\n",
        "※ Azure 有料契約や無料試用版(クレカ)も不要です。\n\n",
        "1. https://entra.microsoft.com へ通常の Microsoft アカウントでサインイン。\n",
        "2.「アプリの登録」→「新規登録」で\n",
        "  「任意の組織ディレクトリ内のアカウントと個人の Microsoft アカウント」を選択。\n",
        "3. リダイレクトURI（モバイルおよびデスクトップ）に\n",
        "   ・http://localhost\n",
        "   ・https://login.microsoftonline.com/common/oauth2/nativeclient\n",
        "   を追加し、「パブリック クライアント フローを許可する」を「はい」にします。\n",
        "4. 発行された Client ID を「配布用 client_id.txt に書き出し」して exe と同じ\n",
        "   フォルダーへ同梱すれば、全ユーザーがゼロ設定でサインインできます！"
    );
    show_info_box(hwnd, "無料 Client ID 登録ガイド", guide);
}

fn add_label(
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

fn add_edit(
    parent: HWND,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: windows_sys::Win32::Graphics::Gdi::HFONT,
    extra: u32,
) {
    let ctrl = unsafe {
        CreateWindowExW(
            0,
            to_wide("EDIT").as_ptr(),
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32 | extra,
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

fn add_btn(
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

fn add_combo_item(combo: HWND, text: &str) {
    let w = to_wide(text);
    unsafe {
        SendMessageW(combo, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            fill_solid_rect(hdc, 0, 0, 168, 520, COLOR_SIDEBAR_BG);
            fill_solid_rect(hdc, 168, 0, 700, 520, COLOR_SURFACE_WHITE);
            fill_solid_rect(hdc, 0, 0, 700, 4, COLOR_ONEDRIVE_BLUE);
            draw_onedrive_cloud(hdc, 58, 20, 110);
            draw_line(hdc, 168, 4, 168, 520, COLOR_BORDER_GRAY);
            draw_line(hdc, 168, 398, 700, 398, COLOR_BORDER_GRAY);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as windows_sys::Win32::Graphics::Gdi::HDC;
            SetBkMode(hdc, TRANSPARENT as i32);
            SetBkColor(hdc, COLOR_SURFACE_WHITE);
            white_brush() as LRESULT
        }
        WM_APP_DEVICE_PROMPT => {
            let (code, url) = {
                let s = scratch().lock().unwrap();
                (s.device_code.clone(), s.device_url.clone())
            };
            set_window_text(
                GetDlgItem(hwnd, IDC_EDIT_DEV_CODE),
                &format!("コード: {}  ({})", code, url),
            );
            copy_to_clipboard(hwnd, &code);
            show_info_box(
                hwnd,
                "デバイスコード認証",
                &format!(
                    "ブラウザで {} を開き、コード {} を入力してください。\n（クリップボードにコピー済みです）",
                    url, code
                ),
            );
            0
        }
        WM_APP_AUTH_RESULT => {
            let (ok, text) = {
                let s = scratch().lock().unwrap();
                (s.auth_ok, s.auth_msg.clone())
            };
            if ok {
                show_info_box(hwnd, "サインイン完了", &text);
                load_values_into_ui(hwnd);
                status_wnd::refresh_if_open();
            } else {
                show_error_box(hwnd, "サインインエラー", &text);
            }
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            match id {
                IDC_NAV_SYNC => switch_page(hwnd, SettingsPage::Sync),
                IDC_NAV_ACCOUNT => {
                    load_values_into_ui(hwnd);
                    switch_page(hwnd, SettingsPage::Account);
                }
                IDC_NAV_ADVANCED => switch_page(hwnd, SettingsPage::Advanced),
                IDC_NAV_ABOUT => switch_page(hwnd, SettingsPage::About),
                IDC_BTN_BROWSE_DIR => browse_sync_folder(hwnd),
                IDC_BTN_REG_SHELL => {
                    if let Ok(exe) = env::current_exe() {
                        match apply_shell_integration(&exe, RegistryOp::Register) {
                            Ok(_) => show_info_box(
                                hwnd,
                                "登録完了",
                                ".odstub 関連付けおよび右クリックメニューを登録しました。",
                            ),
                            Err(e) => show_error_box(hwnd, "登録エラー", &e),
                        }
                    }
                }
                IDC_BTN_UNREG_SHELL => {
                    if let Ok(exe) = env::current_exe() {
                        let _ = apply_shell_integration(&exe, RegistryOp::Unregister);
                        show_info_box(hwnd, "解除完了", "エクスプローラー連携を解除しました。");
                    }
                }
                IDC_BTN_OPEN_WIZARD => {
                    let _ = persist_current_form(hwnd);
                    wizard_dlg::show_setup_wizard();
                }
                IDC_BTN_SIGNOUT => {
                    if let Some(eng) = global_engine() {
                        let data_dir = eng.state.lock().unwrap().data_dir.clone();
                        clear_tokens(&data_dir);
                        {
                            let mut g = eng.state.lock().unwrap();
                            g.is_signed_in = false;
                            g.last_error = None;
                        }
                        eng.trigger_sync();
                        load_values_into_ui(hwnd);
                        status_wnd::refresh_if_open();
                        show_info_box(hwnd, "リンク解除完了", "この PC と OneDrive の連携を解除しました。");
                    }
                }
                IDC_BTN_FORCE_RESYNC => {
                    if let Some(eng) = global_engine() {
                        eng.force_resync();
                        show_info_box(hwnd, "再同期を開始しました", "クラウドの全ファイル一覧を再取得して同期します。");
                    }
                }
                IDC_BTN_OPEN_LOG => {
                    if let Some(eng) = global_engine() {
                        let log = sync_log_path(&eng.state.lock().unwrap().data_dir);
                        if !log.exists() {
                            let _ = std::fs::write(&log, "KanoAyu OneDrive Client sync log\r\n");
                        }
                        shell_open_target(&log.to_string_lossy());
                    }
                }
                IDC_BTN_EXPORT_CID => {
                    let cid = get_window_text(GetDlgItem(hwnd, IDC_EDIT_CLIENT_ID));
                    if let Some(eng) = global_engine() {
                        let data_dir = eng.state.lock().unwrap().data_dir.clone();
                        match export_bundled_client_id(&data_dir, &cid) {
                            Ok(path) => show_info_box(
                                hwnd,
                                "書き出し完了",
                                &format!(
                                    "配布用 client_id.txt を出力しました:\n{}\n\nこのファイルを KanoAyuOneDrive.exe と同じフォルダーに同梱すれば、配布ユーザーは Entra ID 不要でサインインできます。",
                                    path.display()
                                ),
                            ),
                            Err(e) => show_error_box(hwnd, "書き出しエラー", &e.to_string()),
                        }
                    }
                }
                IDC_BTN_ENTRA_GUIDE => show_entra_guide(hwnd),
                IDC_BTN_DEV_LOGIN => start_custom_device_login(hwnd),
                IDC_BTN_PKCE_LOGIN => start_custom_pkce_login(hwnd),
                IDC_BTN_SAVE => on_save_settings(hwnd),
                IDC_BTN_CLOSE => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if let Some(flag) = scratch().lock().unwrap().cancel_flag.take() {
                flag.store(true, Ordering::Relaxed);
            }
            SETTINGS_HWND.store(0, Ordering::Relaxed);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
