use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, SetBkColor, SetBkMode, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgItem, GetSystemMetrics, KillTimer,
    PostMessageW, RegisterClassExW, SetForegroundWindow, SetTimer, ShowWindow, BS_PUSHBUTTON,
    ES_AUTOHSCROLL, ES_READONLY, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_RESTORE, SW_SHOW, WM_CLOSE,
    WM_COMMAND, WM_CTLCOLORSTATIC, WM_DESTROY, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::auth::{
    build_authorize_url, complete_manual_paste, looks_like_native_callback, poll_device_token,
    run_loopback_pkce, save_tokens, start_device_code, NATIVE_REDIRECT_URI,
};
use crate::config::{resolve_client_id, save_config};
use crate::security::PkcePair;
use crate::types::{AuthPkceMode, ClientIdSource};
use crate::ui::{
    apply_font, copy_to_clipboard, create_ui_font, draw_line, draw_onedrive_cloud, fill_solid_rect,
    get_window_text, global_engine, load_res_icon, module_handle, read_clipboard_text,
    set_window_text, settings_dlg, shell_open_target, show_error_box, show_info_box, status_wnd,
    to_wide, white_brush, FontWeightKind, COLOR_BORDER_GRAY, COLOR_ONEDRIVE_BLUE,
    COLOR_SURFACE_WHITE, IDI_APP_MAIN, WM_APP_AUTH_RESULT, WM_APP_DEVICE_PROMPT,
};

const WIZARD_CLASS: &str = "KanoAyuOneDriveSetupWizard";
const CLIPBOARD_TIMER_ID: usize = 9101;

const IDC_LBL_MODE_DESC: i32 = 5001;
const IDC_BTN_PRIMARY_SIGNIN: i32 = 5002;
const IDC_BTN_DEVICE_SIGNIN: i32 = 5003;
const IDC_LBL_STEP_HINT: i32 = 5004;
const IDC_EDIT_CALLBACK_URL: i32 = 5005;
const IDC_BTN_COMPLETE_URL: i32 = 5006;
const IDC_EDIT_DEV_CODE: i32 = 5007;
const IDC_BTN_COPY_DEVCODE: i32 = 5008;
const IDC_BTN_ADVANCED: i32 = 5009;
const IDC_BTN_SKIP: i32 = 5010;

static WIZARD_HWND: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct WizardScratch {
    pkce: Option<PkcePair>,
    pkce_mode: Option<AuthPkceMode>,
    active_cid: String,
    active_tenant: String,
    device_code: String,
    device_url: String,
    watching_clipboard: bool,
    last_seen_clip: String,
    auth_ok: bool,
    auth_msg: String,
    cancel_flag: Option<Arc<AtomicBool>>,
}

static WIZARD_SCRATCH: OnceLock<Mutex<WizardScratch>> = OnceLock::new();

fn scratch() -> &'static Mutex<WizardScratch> {
    WIZARD_SCRATCH.get_or_init(|| Mutex::new(WizardScratch::default()))
}

pub fn show_setup_wizard() {
    let existing = WIZARD_HWND.load(Ordering::Relaxed) as HWND;
    if !existing.is_null() {
        unsafe {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
        refresh_mode_ui(existing);
        return;
    }

    let class_w = to_wide(WIZARD_CLASS);
    let hinst = module_handle();

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wizard_wnd_proc),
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
    let w = 480;
    let h = 450;
    let x = (sw - w) / 2;
    let y = (sh - h) / 2;

    let title_w = to_wide("Microsoft OneDrive を設定 — KanoAyu OneDrive Client");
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

    WIZARD_HWND.store(hwnd as usize, Ordering::Relaxed);
    build_controls(hwnd);
    refresh_mode_ui(hwnd);

    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

fn build_controls(hwnd: HWND) {
    let font = create_ui_font(-13, FontWeightKind::Regular);
    let bold = create_ui_font(-14, FontWeightKind::Bold);
    let title_f = create_ui_font(-20, FontWeightKind::Bold);

    add_label(hwnd, 0, "OneDrive を設定", 78, 22, 320, 28, title_f);
    add_label(
        hwnd,
        0,
        "Microsoft アカウントでサインインすると、ファイルをオンデマンド同期できます。",
        24,
        66,
        420,
        20,
        font,
    );
    add_label(hwnd, IDC_LBL_MODE_DESC, "", 24, 92, 420, 36, font);

    add_btn(
        hwnd,
        IDC_BTN_PRIMARY_SIGNIN,
        "Microsoft アカウントでサインイン",
        24,
        138,
        416,
        36,
        bold,
    );
    add_btn(
        hwnd,
        IDC_BTN_DEVICE_SIGNIN,
        "スマホ・別PCからサインイン (デバイスコード認証)",
        24,
        182,
        416,
        30,
        font,
    );

    add_label(
        hwnd,
        IDC_LBL_STEP_HINT,
        "サインイン後のリダイレクトURL (アドレスバーをコピーすると自動完了します):",
        24,
        228,
        420,
        34,
        font,
    );
    add_edit(hwnd, IDC_EDIT_CALLBACK_URL, 24, 266, 316, 26, font, 0);
    add_btn(hwnd, IDC_BTN_COMPLETE_URL, "認証を完了", 348, 265, 92, 28, bold);

    add_edit(hwnd, IDC_EDIT_DEV_CODE, 24, 304, 316, 24, font, ES_READONLY as u32);
    add_btn(hwnd, IDC_BTN_COPY_DEVCODE, "コードコピー", 348, 303, 92, 26, font);

    add_btn(
        hwnd,
        IDC_BTN_ADVANCED,
        "詳細設定 (独自 Client ID / 同期先)...",
        24,
        366,
        250,
        28,
        font,
    );
    add_btn(hwnd, IDC_BTN_SKIP, "後でサインイン", 320, 366, 120, 28, font);
}

fn refresh_mode_ui(hwnd: HWND) {
    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };

    let cfg = eng.state.lock().unwrap().config.clone();
    let (_, source) = resolve_client_id(&cfg);

    let (desc, primary_btn, show_device, show_url_box) = match source {
        ClientIdSource::BuiltinOssPreset => (
            "認証方式: 既定パブリック認証（Entra ID 作成不要・そのまま無料サインイン可能）\nボタンを押すとブラウザが開きます。完了後にURL欄をコピーするだけで連携できます。",
            "Microsoft アカウントでサインイン (Entra ID 不要)",
            SW_HIDE,
            SW_SHOW,
        ),
        ClientIdSource::BundledFile | ClientIdSource::CustomConfig => (
            "認証方式: 専用パブリック Client ID 設定済み（自動ブラウザ連携・デバイスコード両対応）\nReactOS / LiberNT にモダンブラウザが無い場合はデバイスコード認証が便利です。",
            "ブラウザでサインイン (自動連携・PKCE)",
            SW_SHOW,
            SW_HIDE,
        ),
    };

    unsafe {
        set_window_text(GetDlgItem(hwnd, IDC_LBL_MODE_DESC), desc);
        set_window_text(GetDlgItem(hwnd, IDC_BTN_PRIMARY_SIGNIN), primary_btn);
        ShowWindow(GetDlgItem(hwnd, IDC_BTN_DEVICE_SIGNIN), show_device);
        ShowWindow(GetDlgItem(hwnd, IDC_LBL_STEP_HINT), show_url_box);
        ShowWindow(GetDlgItem(hwnd, IDC_EDIT_CALLBACK_URL), show_url_box);
        ShowWindow(GetDlgItem(hwnd, IDC_BTN_COMPLETE_URL), show_url_box);
        ShowWindow(GetDlgItem(hwnd, IDC_EDIT_DEV_CODE), SW_HIDE);
        ShowWindow(GetDlgItem(hwnd, IDC_BTN_COPY_DEVCODE), SW_HIDE);
    }
}

fn on_primary_signin(hwnd: HWND) {
    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };

    let (data_dir, cfg) = {
        let g = eng.state.lock().unwrap();
        (g.data_dir.clone(), g.config.clone())
    };

    let (cid, source) = resolve_client_id(&cfg);
    let tenant = if cfg.tenant.trim().is_empty() {
        "common".to_string()
    } else {
        cfg.tenant.clone()
    };

    if source == ClientIdSource::BuiltinOssPreset {
        let pkce = match PkcePair::generate() {
            Ok(p) => p,
            Err(e) => {
                show_error_box(hwnd, "エラー", &e.to_string());
                return;
            }
        };

        let url = match build_authorize_url(
            &cid,
            &tenant,
            NATIVE_REDIRECT_URI,
            &pkce,
            AuthPkceMode::StandardNative,
        ) {
            Ok(u) => u,
            Err(e) => {
                show_error_box(hwnd, "認証エラー", &e.to_string());
                return;
            }
        };

        {
            let mut s = scratch().lock().unwrap();
            s.pkce = Some(pkce);
            s.pkce_mode = Some(AuthPkceMode::StandardNative);
            s.active_cid = cid;
            s.active_tenant = tenant;
            s.watching_clipboard = true;
            s.last_seen_clip = read_clipboard_text(hwnd).unwrap_or_default();
        }

        unsafe {
            SetTimer(hwnd, CLIPBOARD_TIMER_ID, 500, None);
        }
        shell_open_target(&url);
        show_info_box(
            hwnd,
            "ブラウザでサインインしてください",
            "ブラウザで Microsoft アカウントへサインインし、アクセスを許可すると白い画面へ遷移します。\n\nその画面のアドレスバー（https://login.microsoftonline.com/common/oauth2/nativeclient?code=...）をコピー（Ctrl+C）すると自動でサインインが完了します！",
        );
        return;
    }

    let hwnd_usize = hwnd as usize;
    thread::spawn(move || {
        let res = run_loopback_pkce(&cid, &tenant, |url| {
            shell_open_target(url);
        });
        finish_wizard_auth(hwnd_usize, &data_dir, res);
    });
}

fn on_device_signin(hwnd: HWND) {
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
            finish_wizard_auth(hwnd_usize, &data_dir, res);
        }
        Err(e) => finish_wizard_auth(hwnd_usize, &data_dir, Err(e)),
    });
}

fn on_complete_url(hwnd: HWND, pasted_override: Option<String>) {
    let url_text = pasted_override
        .unwrap_or_else(|| unsafe { get_window_text(GetDlgItem(hwnd, IDC_EDIT_CALLBACK_URL)) });

    let (pkce, mode, cid, tenant) = {
        let mut s = scratch().lock().unwrap();
        s.watching_clipboard = false;
        let p = match s.pkce.clone() {
            Some(v) => v,
            None => {
                show_error_box(
                    hwnd,
                    "手順エラー",
                    "先に「Microsoft アカウントでサインイン」ボタンを押してください。",
                );
                return;
            }
        };
        (
            p,
            s.pkce_mode.unwrap_or(AuthPkceMode::StandardNative),
            s.active_cid.clone(),
            s.active_tenant.clone(),
        )
    };

    unsafe {
        KillTimer(hwnd, CLIPBOARD_TIMER_ID);
    }

    let data_dir = match global_engine() {
        Some(e) => e.state.lock().unwrap().data_dir.clone(),
        None => return,
    };

    let hwnd_usize = hwnd as usize;
    thread::spawn(move || {
        let res = complete_manual_paste(&cid, &tenant, &url_text, &pkce, mode);
        finish_wizard_auth(hwnd_usize, &data_dir, res);
    });
}

fn finish_wizard_auth(
    hwnd_usize: usize,
    data_dir: &std::path::Path,
    res: Result<crate::auth::StoredTokens, crate::auth::AuthError>,
) {
    let (ok, msg) = match res {
        Ok(tokens) => match save_tokens(data_dir, &tokens) {
            Ok(_) => (
                true,
                "サインインが完了しました！OneDrive の同期を開始します。".to_string(),
            ),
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
                let _ = save_config(&g.data_dir, &g.config);
            }
            eng.trigger_sync();
        }
    }

    unsafe {
        PostMessageW(hwnd_usize as HWND, WM_APP_AUTH_RESULT, 0, 0);
    }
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

unsafe extern "system" fn wizard_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            fill_solid_rect(hdc, 0, 0, 500, 480, COLOR_SURFACE_WHITE);
            fill_solid_rect(hdc, 0, 0, 500, 5, COLOR_ONEDRIVE_BLUE);
            draw_onedrive_cloud(hdc, 24, 18, 105);
            draw_line(hdc, 20, 348, 444, 348, COLOR_BORDER_GRAY);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as windows_sys::Win32::Graphics::Gdi::HDC;
            SetBkMode(hdc, TRANSPARENT as i32);
            SetBkColor(hdc, COLOR_SURFACE_WHITE);
            white_brush() as LRESULT
        }
        WM_TIMER => {
            if wparam == CLIPBOARD_TIMER_ID {
                let watching = scratch().lock().unwrap().watching_clipboard;
                if watching {
                    if let Some(clip) = read_clipboard_text(hwnd) {
                        let is_new = {
                            let mut s = scratch().lock().unwrap();
                            if clip != s.last_seen_clip && looks_like_native_callback(&clip) {
                                s.last_seen_clip = clip.clone();
                                true
                            } else {
                                false
                            }
                        };

                        if is_new {
                            set_window_text(GetDlgItem(hwnd, IDC_EDIT_CALLBACK_URL), &clip);
                            on_complete_url(hwnd, Some(clip));
                        }
                    }
                }
            }
            0
        }
        WM_APP_DEVICE_PROMPT => {
            let (code, url) = {
                let s = scratch().lock().unwrap();
                (s.device_code.clone(), s.device_url.clone())
            };
            ShowWindow(GetDlgItem(hwnd, IDC_EDIT_DEV_CODE), SW_SHOW);
            ShowWindow(GetDlgItem(hwnd, IDC_BTN_COPY_DEVCODE), SW_SHOW);
            set_window_text(
                GetDlgItem(hwnd, IDC_EDIT_DEV_CODE),
                &format!("コード: {}  ({})", code, url),
            );
            copy_to_clipboard(hwnd, &code);
            show_info_box(
                hwnd,
                "デバイスコード認証",
                &format!(
                    "スマホまたは別PCのブラウザで\n{}\nを開き、次のコードを入力してください：\n\n  {}\n\n（コードはクリップボードにコピー済みです）",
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
                show_info_box(hwnd, "OneDrive サインイン完了", &text);
                DestroyWindow(hwnd);
                status_wnd::show_status_window();
            } else {
                show_error_box(hwnd, "サインインエラー", &text);
            }
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            match id {
                IDC_BTN_PRIMARY_SIGNIN => on_primary_signin(hwnd),
                IDC_BTN_DEVICE_SIGNIN => on_device_signin(hwnd),
                IDC_BTN_COMPLETE_URL => on_complete_url(hwnd, None),
                IDC_BTN_COPY_DEVCODE => {
                    let code = scratch().lock().unwrap().device_code.clone();
                    if !code.is_empty() {
                        copy_to_clipboard(hwnd, &code);
                    }
                }
                IDC_BTN_ADVANCED => {
                    DestroyWindow(hwnd);
                    settings_dlg::show_settings_window();
                }
                IDC_BTN_SKIP => {
                    DestroyWindow(hwnd);
                    status_wnd::show_status_window();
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
            KillTimer(hwnd, CLIPBOARD_TIMER_ID);
            if let Some(flag) = scratch().lock().unwrap().cancel_flag.take() {
                flag.store(true, Ordering::Relaxed);
            }
            WIZARD_HWND.store(0, Ordering::Relaxed);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
