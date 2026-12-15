use std::env;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::COLOR_BTNFACE;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    SHBrowseForFolderW, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgItem, GetSystemMetrics, PostMessageW,
    RegisterClassExW, SendMessageW, SetForegroundWindow, ShowWindow, BM_GETCHECK, BM_SETCHECK,
    BS_AUTOCHECKBOX, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBS_DROPDOWNLIST,
    ES_AUTOHSCROLL, ES_READONLY, SM_CXSCREEN, SM_CYSCREEN, SW_RESTORE, SW_SHOW, WM_CLOSE,
    WM_COMMAND, WM_DESTROY, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

use crate::auth::{
    build_authorize_url, clear_tokens, complete_manual_paste, poll_device_token, run_loopback_pkce,
    save_tokens, start_device_code, NATIVE_REDIRECT_URI,
};
use crate::config::save_config;
use crate::registry::{apply_autostart, apply_shell_integration};
use crate::security::PkcePair;
use crate::types::{RegistryOp, SyncMode, ToggleState};
use crate::ui::{
    apply_font, copy_to_clipboard, create_ui_font, get_window_text, global_engine, load_res_icon,
    module_handle, set_window_text, shell_open_target, show_error_box, show_info_box, status_wnd,
    to_wide, FontWeightKind, IDI_APP_MAIN, WM_APP_AUTH_RESULT, WM_APP_DEVICE_PROMPT,
};

const SETTINGS_CLASS: &str = "KanoAyuOneDriveSettingsWnd";

const IDC_EDIT_CLIENT_ID: i32 = 4001;
const IDC_EDIT_TENANT: i32 = 4002;
const IDC_BTN_GUIDE: i32 = 4003;
const IDC_BTN_LOGIN_DEVICE: i32 = 4004;
const IDC_BTN_LOGIN_PKCE: i32 = 4005;
const IDC_BTN_LOGIN_MANUAL: i32 = 4006;
const IDC_BTN_SIGNOUT: i32 = 4007;

const IDC_EDIT_DEVICE_INFO: i32 = 4010;
const IDC_BTN_COPY_CODE: i32 = 4011;
const IDC_BTN_OPEN_DEVURL: i32 = 4012;

const IDC_EDIT_MANUAL_URL: i32 = 4015;
const IDC_BTN_APPLY_MANUAL: i32 = 4016;

const IDC_EDIT_SYNC_DIR: i32 = 4020;
const IDC_BTN_BROWSE_DIR: i32 = 4021;
const IDC_COMBO_MODE: i32 = 4022;
const IDC_EDIT_WARN_MB: i32 = 4023;
const IDC_EDIT_POLL_SEC: i32 = 4024;
const IDC_CHK_AUTOSTART: i32 = 4025;
const IDC_BTN_REG_SHELL: i32 = 4026;
const IDC_BTN_UNREG_SHELL: i32 = 4027;
const IDC_BTN_SAVE: i32 = 4028;

const BST_CHECKED: usize = 1;

static SETTINGS_HWND: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct AuthUiScratch {
    device_code_text: String,
    device_url: String,
    auth_message: String,
    auth_ok: bool,
    manual_pkce: Option<PkcePair>,
    cancel_flag: Option<Arc<AtomicBool>>,
}

static AUTH_SCRATCH: OnceLock<Mutex<AuthUiScratch>> = OnceLock::new();

fn scratch() -> &'static Mutex<AuthUiScratch> {
    AUTH_SCRATCH.get_or_init(|| Mutex::new(AuthUiScratch::default()))
}

pub fn show_settings_window() {
    let existing = SETTINGS_HWND.load(Ordering::Relaxed) as HWND;
    if !existing.is_null() {
        unsafe {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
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
        hbrBackground: (COLOR_BTNFACE + 1) as _,
        lpszMenuName: ptr::null(),
        lpszClassName: class_w.as_ptr(),
        hIconSm: load_res_icon(IDI_APP_MAIN, 16, 16),
    };

    unsafe {
        RegisterClassExW(&wc);
    }

    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let w = 620;
    let h = 580;
    let x = (sw - w) / 2;
    let y = (sh - h) / 2;

    let title_w = to_wide("KanoAyu OneDrive Client — アカウントと同期設定");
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

    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

fn build_controls(hwnd: HWND) {
    let font = create_ui_font(-13, FontWeightKind::Regular);
    let bold = create_ui_font(-14, FontWeightKind::Bold);

    add_label(hwnd, "1. Microsoft Entra ID (Azure) アカウント連携", 14, 10, 420, 20, bold);
    add_btn(hwnd, IDC_BTN_GUIDE, "無料登録ガイドを表示", 442, 8, 152, 24, font);

    add_label(hwnd, "Client ID:", 14, 40, 80, 20, font);
    add_edit(hwnd, IDC_EDIT_CLIENT_ID, 98, 37, 320, 24, font, 0);

    add_label(hwnd, "Tenant:", 428, 40, 56, 20, font);
    add_edit(hwnd, IDC_EDIT_TENANT, 488, 37, 106, 24, font, 0);

    add_btn(hwnd, IDC_BTN_LOGIN_DEVICE, "デバイスコード認証 (推奨)", 14, 72, 186, 28, font);
    add_btn(hwnd, IDC_BTN_LOGIN_PKCE, "ブラウザ認証 (PKCE)", 208, 72, 146, 28, font);
    add_btn(hwnd, IDC_BTN_LOGIN_MANUAL, "手動URL認証", 362, 72, 114, 28, font);
    add_btn(hwnd, IDC_BTN_SIGNOUT, "サインアウト", 484, 72, 110, 28, font);

    add_label(hwnd, "デバイスコード:", 14, 112, 104, 20, font);
    add_edit(hwnd, IDC_EDIT_DEVICE_INFO, 122, 109, 250, 24, font, ES_READONLY as u32);
    add_btn(hwnd, IDC_BTN_COPY_CODE, "コードコピー", 380, 108, 102, 26, font);
    add_btn(hwnd, IDC_BTN_OPEN_DEVURL, "認証ページ開く", 490, 108, 104, 26, font);

    add_label(hwnd, "手動リダイレクトURL:", 14, 146, 134, 20, font);
    add_edit(hwnd, IDC_EDIT_MANUAL_URL, 152, 143, 330, 24, font, 0);
    add_btn(hwnd, IDC_BTN_APPLY_MANUAL, "URLから完了", 490, 142, 104, 26, font);

    add_label(hwnd, "2. 同期フォルダー・ファイルオンデマンド設定", 14, 188, 460, 20, bold);

    add_label(hwnd, "同期フォルダー:", 14, 218, 104, 20, font);
    add_edit(hwnd, IDC_EDIT_SYNC_DIR, 122, 215, 380, 24, font, 0);
    add_btn(hwnd, IDC_BTN_BROWSE_DIR, "参照...", 510, 214, 84, 26, font);

    add_label(hwnd, "同期モード:", 14, 254, 104, 20, font);
    let combo = unsafe {
        CreateWindowExW(
            0,
            to_wide("COMBOBOX").as_ptr(),
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST as u32,
            122,
            250,
            300,
            120,
            hwnd,
            IDC_COMBO_MODE as usize as _,
            module_handle(),
            ptr::null(),
        )
    };
    apply_font(combo, font);
    add_combo_item(combo, "ファイルオンデマンド (.odstub・推奨)");
    add_combo_item(combo, "フル同期 (すべてのファイルをダウンロード)");

    add_label(hwnd, "大容量確認閾値 (MB):", 14, 290, 148, 20, font);
    add_edit(hwnd, IDC_EDIT_WARN_MB, 166, 287, 80, 24, font, 0);

    add_label(hwnd, "同期間隔 (秒):", 276, 290, 104, 20, font);
    add_edit(hwnd, IDC_EDIT_POLL_SEC, 384, 287, 80, 24, font, 0);

    add_label(hwnd, "3. OS統合 (LiberNT / ReactOS エクスプローラー連携)", 14, 334, 480, 20, bold);

    let chk = unsafe {
        CreateWindowExW(
            0,
            to_wide("BUTTON").as_ptr(),
            to_wide("OS起動時にタスクバー(トレイ)へ自動常駐する").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            14,
            364,
            400,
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
        ".odstub 関連付け＆右クリックメニューを登録 (HKCU)",
        14,
        400,
        340,
        28,
        font,
    );
    add_btn(hwnd, IDC_BTN_UNREG_SHELL, "エクスプローラー連携を解除", 364, 400, 230, 28, font);

    add_label(
        hwnd,
        "※ desktop.ini・Thumbs.db・システムファイルは自動でアップロード対象から除外されます。",
        14,
        444,
        580,
        20,
        font,
    );

    add_btn(hwnd, IDC_BTN_SAVE, "設定を保存して閉じる", 414, 496, 180, 34, bold);
}

fn load_values_into_ui(hwnd: HWND) {
    let cfg = match global_engine() {
        Some(e) => e.state.lock().unwrap().config.clone(),
        None => return,
    };

    unsafe {
        set_window_text(GetDlgItem(hwnd, IDC_EDIT_CLIENT_ID), &cfg.client_id);
        set_window_text(GetDlgItem(hwnd, IDC_EDIT_TENANT), &cfg.tenant);
        set_window_text(GetDlgItem(hwnd, IDC_EDIT_SYNC_DIR), &cfg.sync_dir);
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
    }
}

fn read_client_and_tenant(hwnd: HWND) -> (String, String) {
    let cid = unsafe { get_window_text(GetDlgItem(hwnd, IDC_EDIT_CLIENT_ID)) }
        .trim()
        .to_string();
    let tenant = unsafe { get_window_text(GetDlgItem(hwnd, IDC_EDIT_TENANT)) }
        .trim()
        .to_string();
    (cid, if tenant.is_empty() { "common".to_string() } else { tenant })
}

fn start_device_login_flow(hwnd: HWND) {
    let (cid, tenant) = read_client_and_tenant(hwnd);
    if cid.is_empty() {
        show_error_box(
            hwnd,
            "Client ID 未入力",
            "先に Entra ID の Client ID を入力してください。「無料登録ガイドを表示」で手順を確認できます。",
        );
        return;
    }

    let data_dir = match global_engine() {
        Some(e) => e.state.lock().unwrap().data_dir.clone(),
        None => return,
    };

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
                s.device_code_text = prompt.user_code.clone();
                s.device_url = prompt.verification_uri.clone();
            }
            unsafe {
                PostMessageW(hwnd_usize as HWND, WM_APP_DEVICE_PROMPT, 0, 0);
            }

            let res = poll_device_token(&cid, &tenant, &prompt, &cancel);
            finish_auth_on_worker(hwnd_usize, &data_dir, res);
        }
        Err(e) => {
            finish_auth_on_worker(hwnd_usize, &data_dir, Err(e));
        }
    });
}

fn start_pkce_login_flow(hwnd: HWND) {
    let (cid, tenant) = read_client_and_tenant(hwnd);
    if cid.is_empty() {
        show_error_box(hwnd, "Client ID 未入力", "先に Entra ID の Client ID を入力してください。");
        return;
    }

    let data_dir = match global_engine() {
        Some(e) => e.state.lock().unwrap().data_dir.clone(),
        None => return,
    };

    let hwnd_usize = hwnd as usize;
    thread::spawn(move || {
        let res = run_loopback_pkce(&cid, &tenant, |url| {
            shell_open_target(url);
        });
        finish_auth_on_worker(hwnd_usize, &data_dir, res);
    });
}

fn start_manual_login_flow(hwnd: HWND) {
    let (cid, tenant) = read_client_and_tenant(hwnd);
    if cid.is_empty() {
        show_error_box(hwnd, "Client ID 未入力", "先に Entra ID の Client ID を入力してください。");
        return;
    }

    let pkce = match PkcePair::generate() {
        Ok(p) => p,
        Err(e) => {
            show_error_box(hwnd, "エラー", &e.to_string());
            return;
        }
    };

    let url = match build_authorize_url(&cid, &tenant, NATIVE_REDIRECT_URI, &pkce) {
        Ok(u) => u,
        Err(e) => {
            show_error_box(hwnd, "エラー", &e.to_string());
            return;
        }
    };

    scratch().lock().unwrap().manual_pkce = Some(pkce);
    copy_to_clipboard(hwnd, &url);
    shell_open_target(&url);

    show_info_box(
        hwnd,
        "手動URL認証を開始しました",
        "認証URLをクリップボードへコピーしてブラウザを開きました。\nサインイン後に遷移したURL（?code=...を含む）を「手動リダイレクトURL」欄に貼り付けて「URLから完了」を押してください。",
    );
}

fn apply_manual_redirect(hwnd: HWND) {
    let (cid, tenant) = read_client_and_tenant(hwnd);
    let pasted = unsafe { get_window_text(GetDlgItem(hwnd, IDC_EDIT_MANUAL_URL)) };
    let pkce = match scratch().lock().unwrap().manual_pkce.clone() {
        Some(p) => p,
        None => {
            show_error_box(hwnd, "手順エラー", "先に「手動URL認証」ボタンを押してください。");
            return;
        }
    };

    let data_dir = match global_engine() {
        Some(e) => e.state.lock().unwrap().data_dir.clone(),
        None => return,
    };

    let res = complete_manual_paste(&cid, &tenant, &pasted, &pkce);
    finish_auth_on_worker(hwnd as usize, &data_dir, res);
}

fn finish_auth_on_worker(
    hwnd_usize: usize,
    data_dir: &std::path::Path,
    res: Result<crate::auth::StoredTokens, crate::auth::AuthError>,
) {
    let (ok, msg) = match res {
        Ok(tokens) => match save_tokens(data_dir, &tokens) {
            Ok(_) => (true, "OneDrive アカウントへのサインインが完了しました！同期を開始します。".to_string()),
            Err(e) => (false, e.to_string()),
        },
        Err(e) => (false, e.to_string()),
    };

    {
        let mut s = scratch().lock().unwrap();
        s.auth_ok = ok;
        s.auth_message = msg;
    }

    if ok {
        if let Some(eng) = global_engine() {
            eng.state.lock().unwrap().is_signed_in = true;
            eng.trigger_sync();
        }
    }

    unsafe {
        PostMessageW(hwnd_usize as HWND, WM_APP_AUTH_RESULT, 0, 0);
    }
}

fn save_and_close(hwnd: HWND) {
    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };

    let (cid, tenant) = read_client_and_tenant(hwnd);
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

    let save_res = {
        let mut g = eng.state.lock().unwrap();
        g.config.client_id = cid;
        g.config.tenant = tenant;
        if !sync_dir.is_empty() {
            g.config.sync_dir = sync_dir;
        }
        g.config.sync_mode = sync_mode;
        g.config.large_file_warn_mb = warn_mb;
        g.config.poll_interval_secs = poll_secs;
        g.config.auto_start = auto_start;
        save_config(&g.data_dir, &g.config)
    };

    if let Ok(exe) = env::current_exe() {
        let op = match auto_start {
            ToggleState::Enabled => RegistryOp::Register,
            ToggleState::Disabled => RegistryOp::Unregister,
        };
        let _ = apply_autostart(&exe, op);
    }

    if let Err(e) = save_res {
        show_error_box(hwnd, "保存エラー", &format!("設定保存に失敗しました: {}", e));
        return;
    }

    eng.trigger_sync();
    status_wnd::refresh_if_open();
    unsafe {
        DestroyWindow(hwnd);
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
        "【Microsoft Entra ID 無料 Client ID 登録手順】\n\n",
        "1. 別PCやスマホから https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade を開きます。\n",
        "2. 「新規登録」を押し、サポートされるアカウントの種類で\n",
        "   「任意の組織ディレクトリ内のアカウントと個人の Microsoft アカウント」を選択します。\n",
        "3. リダイレクト URI に「モバイルおよびデスクトップ アプリケーション」を選び、\n",
        "   ・http://localhost\n",
        "   ・https://login.microsoftonline.com/common/oauth2/nativeclient\n",
        "   の2つを追加します。\n",
        "4. 「認証」→「詳細設定」→「パブリック クライアント フローを許可する」を「はい」にします。\n",
        "5. 「概要」の「アプリケーション (クライアント) ID」を本画面の Client ID へ入力してください。"
    );

    show_info_box(hwnd, "Entra ID 無料アプリ登録ガイド", guide);
}

fn add_label(
    parent: HWND,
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
            ptr::null_mut(),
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
    extra_style: u32,
) {
    let ctrl = unsafe {
        CreateWindowExW(
            0,
            to_wide("EDIT").as_ptr(),
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32 | extra_style,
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
        WM_APP_DEVICE_PROMPT => {
            let (code, url) = {
                let s = scratch().lock().unwrap();
                (s.device_code_text.clone(), s.device_url.clone())
            };
            set_window_text(
                GetDlgItem(hwnd, IDC_EDIT_DEVICE_INFO),
                &format!("{} ({})", code, url),
            );
            copy_to_clipboard(hwnd, &code);
            show_info_box(
                hwnd,
                "デバイスコード認証",
                &format!(
                    "スマホまたは別PCのブラウザで\n{}\nを開き、次のコードを入力してください：\n\n  {}\n\n（コードはクリップボードにもコピー済みです）",
                    url, code
                ),
            );
            0
        }
        WM_APP_AUTH_RESULT => {
            let (ok, text) = {
                let s = scratch().lock().unwrap();
                (s.auth_ok, s.auth_message.clone())
            };
            if ok {
                show_info_box(hwnd, "サインイン完了", &text);
            } else {
                show_error_box(hwnd, "サインインエラー", &text);
            }
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            match id {
                IDC_BTN_GUIDE => show_entra_guide(hwnd),
                IDC_BTN_LOGIN_DEVICE => start_device_login_flow(hwnd),
                IDC_BTN_LOGIN_PKCE => start_pkce_login_flow(hwnd),
                IDC_BTN_LOGIN_MANUAL => start_manual_login_flow(hwnd),
                IDC_BTN_APPLY_MANUAL => apply_manual_redirect(hwnd),
                IDC_BTN_COPY_CODE => {
                    let code = scratch().lock().unwrap().device_code_text.clone();
                    if !code.is_empty() {
                        copy_to_clipboard(hwnd, &code);
                        show_info_box(hwnd, "コピー完了", &format!("コード {} をコピーしました。", code));
                    }
                }
                IDC_BTN_OPEN_DEVURL => {
                    let url = scratch().lock().unwrap().device_url.clone();
                    let target = if url.is_empty() {
                        "https://microsoft.com/devicelogin"
                    } else {
                        url.as_str()
                    };
                    shell_open_target(target);
                }
                IDC_BTN_SIGNOUT => {
                    if let Some(eng) = global_engine() {
                        let data_dir = eng.state.lock().unwrap().data_dir.clone();
                        clear_tokens(&data_dir);
                        eng.state.lock().unwrap().is_signed_in = false;
                        eng.trigger_sync();
                        show_info_box(hwnd, "サインアウト", "OneDrive アカウントの連携を解除しました。");
                    }
                }
                IDC_BTN_BROWSE_DIR => browse_sync_folder(hwnd),
                IDC_BTN_REG_SHELL => {
                    if let Ok(exe) = env::current_exe() {
                        match apply_shell_integration(&exe, RegistryOp::Register) {
                            Ok(_) => show_info_box(
                                hwnd,
                                "登録完了",
                                ".odstub 関連付けおよびエクスプローラー右クリックメニューを登録しました。",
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
                IDC_BTN_SAVE => save_and_close(hwnd),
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
