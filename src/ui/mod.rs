pub mod confirm_dlg;
pub mod progress_dlg;
pub mod settings_dlg;
pub mod status_wnd;
pub mod tray;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::{Arc, OnceLock};

use windows_sys::Win32::Foundation::{GetLastError, HINSTANCE, HWND, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, GetStockObject, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_GUI_FONT, DEFAULT_PITCH, FF_DONTCARE, FW_BOLD, FW_NORMAL, HFONT, OUT_DEFAULT_PRECIS,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_LISTVIEW_CLASSES, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES,
    ICC_TAB_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowTextLengthW, GetWindowTextW, LoadImageW, MessageBoxW, PostMessageW, SendMessageW,
    SetWindowTextW, HICON, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, MB_ICONERROR,
    MB_ICONINFORMATION, MB_OK, SW_SHOWNORMAL, WM_APP, WM_SETFONT,
};

use crate::sync_engine::{SharedEngine, UI_MSG_NEEDS_CONFIRM, UI_MSG_STATE_CHANGED};

pub const IDI_APP_MAIN: u16 = 101;
pub const IDI_TRAY_SYNCED: u16 = 102;
pub const IDI_TRAY_SYNCING: u16 = 103;
pub const IDI_TRAY_WARN: u16 = 104;
pub const IDI_TRAY_PAUSED: u16 = 105;
#[allow(dead_code)]
pub const IDI_FILE_ODSTUB: u16 = 106;

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_STATE_UPDATED: u32 = WM_APP + 2;
pub const WM_APP_NEEDS_CONFIRM: u32 = WM_APP + 3;
pub const WM_APP_SHOW_STATUS: u32 = WM_APP + 4;
pub const WM_APP_AUTH_RESULT: u32 = WM_APP + 5;
pub const WM_APP_DEVICE_PROMPT: u32 = WM_APP + 6;

const CF_UNICODETEXT: u32 = 13;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartVisibility {
    ShowStatus,
    BackgroundOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontWeightKind {
    Regular,
    Bold,
}

static GLOBAL_ENGINE: OnceLock<Arc<SharedEngine>> = OnceLock::new();

pub fn init_global_engine(engine: Arc<SharedEngine>) {
    let _ = GLOBAL_ENGINE.set(engine);
}

pub fn global_engine() -> Option<&'static Arc<SharedEngine>> {
    GLOBAL_ENGINE.get()
}

pub fn init_common_controls() {
    let icc = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES | ICC_PROGRESS_CLASS | ICC_TAB_CLASSES | ICC_STANDARD_CLASSES,
    };

    unsafe {
        InitCommonControlsEx(&icc);
    }
}

pub fn module_handle() -> HINSTANCE {
    unsafe { GetModuleHandleW(ptr::null()) }
}

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn load_res_icon(id: u16, cx: i32, cy: i32) -> HICON {
    let hinst = module_handle();
    let flags = if cx == 0 && cy == 0 {
        LR_DEFAULTSIZE | LR_SHARED
    } else {
        LR_SHARED
    };

    unsafe { LoadImageW(hinst, id as usize as *const u16, IMAGE_ICON, cx, cy, flags) as HICON }
}

pub fn create_ui_font(height: i32, weight: FontWeightKind) -> HFONT {
    let w = match weight {
        FontWeightKind::Regular => FW_NORMAL as i32,
        FontWeightKind::Bold => FW_BOLD as i32,
    };

    for face in ["Meiryo UI", "MS UI Gothic"] {
        let face_w = to_wide(face);
        let font = unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                w,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_DONTCARE) as u32,
                face_w.as_ptr(),
            )
        };

        if !font.is_null() {
            return font;
        }
    }

    unsafe { GetStockObject(DEFAULT_GUI_FONT) as HFONT }
}

pub fn apply_font(hwnd: HWND, font: HFONT) {
    if hwnd.is_null() || font.is_null() {
        return;
    }

    unsafe {
        SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
    }
}

pub fn set_window_text(hwnd: HWND, text: &str) {
    if hwnd.is_null() {
        return;
    }

    let wide = to_wide(text);
    unsafe {
        SetWindowTextW(hwnd, wide.as_ptr());
    }
}

pub fn get_window_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }

    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }

    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if copied <= 0 {
        return String::new();
    }

    String::from_utf16_lossy(&buf[..copied as usize])
}

pub fn show_info_box(parent: HWND, title: &str, msg: &str) {
    let t = to_wide(title);
    let m = to_wide(msg);
    unsafe {
        MessageBoxW(parent, m.as_ptr(), t.as_ptr(), MB_OK | MB_ICONINFORMATION);
    }
}

pub fn show_error_box(parent: HWND, title: &str, msg: &str) {
    let t = to_wide(title);
    let m = to_wide(msg);
    unsafe {
        MessageBoxW(parent, m.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

pub fn shell_open_target(target: &str) {
    let verb = to_wide("open");
    let file = to_wide(target);

    unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL as i32,
        );
    }
}

pub fn copy_to_clipboard(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return;
        }

        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);

        if !hmem.is_null() {
            let dst = GlobalLock(hmem) as *mut u16;
            if !dst.is_null() {
                ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                GlobalUnlock(hmem);
                SetClipboardData(CF_UNICODETEXT, hmem);
            }
        }

        CloseClipboard();
    }
}

pub fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;

    if b >= GB {
        return format!("{:.2} GB", b / GB);
    }

    if b >= MB {
        return format!("{:.1} MB", b / MB);
    }

    if b >= KB {
        return format!("{:.1} KB", b / KB);
    }

    format!("{} B", bytes)
}

pub fn run_tray_app(engine: Arc<SharedEngine>, visibility: StartVisibility) {
    init_common_controls();
    init_global_engine(Arc::clone(&engine));

    let hwnd = tray::create_tray_window();
    if hwnd.is_null() {
        let code = unsafe { GetLastError() };
        show_error_box(
            ptr::null_mut(),
            "KanoAyu OneDrive Client",
            &format!("トレイウィンドウの初期化に失敗しました (Error {})", code),
        );
        return;
    }

    {
        let mut g = engine.state.lock().unwrap();
        g.notify_hwnd = hwnd as usize;
    }

    engine.start_workers(|target_hwnd, kind| {
        if target_hwnd == 0 {
            return;
        }

        let msg = match kind {
            UI_MSG_NEEDS_CONFIRM => WM_APP_NEEDS_CONFIRM,
            UI_MSG_STATE_CHANGED | _ => WM_APP_STATE_UPDATED,
        };

        unsafe {
            PostMessageW(target_hwnd as HWND, msg, 0, 0);
        }
    });

    if visibility == StartVisibility::ShowStatus {
        status_wnd::show_status_window();
    }

    tray::run_message_loop();
}
