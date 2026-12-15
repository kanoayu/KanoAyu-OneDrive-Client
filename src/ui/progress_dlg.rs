use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::thread;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::COLOR_BTNFACE;
use windows_sys::Win32::UI::Controls::{PBM_SETPOS, PBM_SETRANGE32, PROGRESS_CLASSW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW, ShowWindow,
    TranslateMessage, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WM_APP, WM_DESTROY, WNDCLASSEXW,
    WS_CAPTION, WS_CHILD, WS_SYSMENU, WS_VISIBLE,
};

use crate::config::AppConfig;
use crate::sync_engine::hydrate_stub_file;
use crate::types::PinState;
use crate::ui::{
    apply_font, create_ui_font, format_bytes_human, load_res_icon, module_handle, set_window_text,
    to_wide, FontWeightKind, IDI_APP_MAIN,
};

const WM_PROG_UPDATE: u32 = WM_APP + 50;
const WM_PROG_DONE: u32 = WM_APP + 51;

struct ProgressState {
    label_hwnd: HWND,
    bar_hwnd: HWND,
    status_text: String,
    percent: i32,
    result: Option<Result<PathBuf, String>>,
}

unsafe impl Send for ProgressState {}

pub fn hydrate_with_progress(
    data_dir: PathBuf,
    cfg: AppConfig,
    stub_path: &Path,
    pin_after: PinState,
) -> Result<PathBuf, String> {
    let class_w = to_wide("KanoAyuHydrateProgressWnd");
    let hinst = module_handle();

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(progress_wnd_proc),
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
    let width = 420;
    let height = 140;
    let x = (sw - width) / 2;
    let y = (sh - height) / 2;

    let title_w = to_wide("OneDrive からファイルをダウンロード中...");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            width,
            height,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        )
    };

    let font = create_ui_font(-14, FontWeightKind::Regular);
    let file_label = stub_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("ファイル");

    let static_cls = to_wide("STATIC");
    let init_txt = to_wide(&format!("{} を取得しています...", file_label));
    let label_hwnd = unsafe {
        CreateWindowExW(
            0,
            static_cls.as_ptr(),
            init_txt.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            16,
            16,
            375,
            24,
            hwnd,
            ptr::null_mut(),
            hinst,
            ptr::null(),
        )
    };
    apply_font(label_hwnd, font);

    let bar_hwnd = unsafe {
        CreateWindowExW(
            0,
            PROGRESS_CLASSW,
            ptr::null(),
            WS_CHILD | WS_VISIBLE,
            16,
            52,
            375,
            24,
            hwnd,
            ptr::null_mut(),
            hinst,
            ptr::null(),
        )
    };
    unsafe {
        SendMessageW(bar_hwnd, PBM_SETRANGE32, 0, 100);
        ShowWindow(hwnd, SW_SHOW);
    }

    let shared = Arc::new(Mutex::new(ProgressState {
        label_hwnd,
        bar_hwnd,
        status_text: format!("{} を取得しています...", file_label),
        percent: 0,
        result: None,
    }));

    let worker_shared = Arc::clone(&shared);
    let stub_owned = stub_path.to_path_buf();
    let hwnd_usize = hwnd as usize;

    thread::spawn(move || {
        let res = hydrate_stub_file(&data_dir, &cfg, &stub_owned, pin_after, |done, total| {
            let pct = if total > 0 {
                ((done.saturating_mul(100)) / total).min(100) as i32
            } else {
                50
            };

            if let Ok(mut s) = worker_shared.lock() {
                s.percent = pct;
                s.status_text = format!(
                    "ダウンロード中: {} / {} ({}%)",
                    format_bytes_human(done),
                    format_bytes_human(total),
                    pct
                );
            }

            unsafe {
                PostMessageW(hwnd_usize as HWND, WM_PROG_UPDATE, 0, 0);
            }
        });

        if let Ok(mut s) = worker_shared.lock() {
            s.result = Some(res);
        }

        unsafe {
            PostMessageW(hwnd_usize as HWND, WM_PROG_DONE, 0, 0);
        }
    });

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_PROG_UPDATE {
                if let Ok(s) = shared.lock() {
                    set_window_text(s.label_hwnd, &s.status_text);
                    SendMessageW(s.bar_hwnd, PBM_SETPOS, s.percent as WPARAM, 0);
                }
                continue;
            }

            if msg.message == WM_PROG_DONE {
                DestroyWindow(hwnd);
                break;
            }

            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    let final_res = shared
        .lock()
        .ok()
        .and_then(|mut s| s.result.take())
        .unwrap_or_else(|| Err("ダウンロードが中断されました".to_string()));

    final_res
}

unsafe extern "system" fn progress_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}
