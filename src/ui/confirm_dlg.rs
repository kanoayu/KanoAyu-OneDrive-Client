use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::COLOR_BTNFACE;
use windows_sys::Win32::UI::Controls::{
    LVCFMT_LEFT, LVCF_FMT, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVITEMW, LVM_DELETEALLITEMS,
    LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE,
    LVM_SETITEMTEXTW, LVNI_SELECTED, LVS_EX_FULLROWSELECT, LVS_EX_GRIDLINES, LVS_REPORT,
    LVS_SINGLESEL, WC_LISTVIEWW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgItem, GetSystemMetrics, RegisterClassExW,
    SendMessageW, SetForegroundWindow, ShowWindow, BS_PUSHBUTTON, SM_CXSCREEN, SM_CYSCREEN,
    SW_RESTORE, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_DESTROY, WNDCLASSEXW, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::types::ApprovalAction;
use crate::ui::{
    apply_font, create_ui_font, format_bytes_human, global_engine, load_res_icon, module_handle,
    show_error_box, show_info_box, to_wide, FontWeightKind, IDI_TRAY_WARN,
};

const CONFIRM_CLASS: &str = "KanoAyuOneDriveConfirmWnd";

const IDC_LIST_PENDING: i32 = 2001;
const IDC_BTN_ALLOW_ONCE: i32 = 2002;
const IDC_BTN_ALLOW_ALWAYS: i32 = 2003;
const IDC_BTN_AUTORENAME: i32 = 2004;
const IDC_BTN_EXCLUDE: i32 = 2005;
const IDC_BTN_LATER: i32 = 2006;

static CONFIRM_HWND: AtomicUsize = AtomicUsize::new(0);

pub fn show_confirm_window() {
    let existing = CONFIRM_HWND.load(Ordering::Relaxed) as HWND;
    if !existing.is_null() {
        unsafe {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
        populate_list(existing);
        return;
    }

    let class_w = to_wide(CONFIRM_CLASS);
    let hinst = module_handle();

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(confirm_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: load_res_icon(IDI_TRAY_WARN, 32, 32),
        hCursor: ptr::null_mut(),
        hbrBackground: (COLOR_BTNFACE + 1) as _,
        lpszMenuName: ptr::null(),
        lpszClassName: class_w.as_ptr(),
        hIconSm: load_res_icon(IDI_TRAY_WARN, 16, 16),
    };

    unsafe {
        RegisterClassExW(&wc);
    }

    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let w = 680;
    let h = 420;
    let x = (sw - w) / 2;
    let y = (sh - h) / 2;

    let title_w = to_wide("OneDrive 同期確認 — 問題が発生する可能性があるファイル");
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

    CONFIRM_HWND.store(hwnd as usize, Ordering::Relaxed);
    build_controls(hwnd);
    populate_list(hwnd);

    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

pub fn refresh_if_open() {
    let hwnd = CONFIRM_HWND.load(Ordering::Relaxed) as HWND;
    if !hwnd.is_null() {
        populate_list(hwnd);
    }
}

fn build_controls(hwnd: HWND) {
    let hinst = module_handle();
    let font = create_ui_font(-13, FontWeightKind::Regular);
    let bold = create_ui_font(-14, FontWeightKind::Bold);

    let static_cls = to_wide("STATIC");
    let header_txt = to_wide("以下のファイルは OneDrive に同期すると問題が生じる可能性があるため保留中です。");
    let hdr = unsafe {
        CreateWindowExW(
            0,
            static_cls.as_ptr(),
            header_txt.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            14,
            12,
            640,
            22,
            hwnd,
            ptr::null_mut(),
            hinst,
            ptr::null(),
        )
    };
    apply_font(hdr, bold);

    let sub_txt = to_wide(
        "※ desktop.ini・Thumbs.db・一時ファイル・システム属性ファイルは自動で除外されており一覧には出ません。",
    );
    let sub = unsafe {
        CreateWindowExW(
            0,
            static_cls.as_ptr(),
            sub_txt.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            14,
            36,
            640,
            20,
            hwnd,
            ptr::null_mut(),
            hinst,
            ptr::null(),
        )
    };
    apply_font(sub, font);

    let lv = unsafe {
        CreateWindowExW(
            0,
            WC_LISTVIEWW,
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | LVS_REPORT | LVS_SINGLESEL,
            14,
            64,
            638,
            258,
            hwnd,
            IDC_LIST_PENDING as usize as _,
            hinst,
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

    insert_column(lv, 0, "ファイルパス", 180);
    insert_column(lv, 1, "種別", 130);
    insert_column(lv, 2, "サイズ", 70);
    insert_column(lv, 3, "検出理由", 250);

    create_button(hwnd, IDC_BTN_ALLOW_ONCE, "今回のみアップロード", 14, 336, 134, 30, font);
    create_button(hwnd, IDC_BTN_ALLOW_ALWAYS, "常に許可", 156, 336, 86, 30, font);
    create_button(hwnd, IDC_BTN_AUTORENAME, "自動リネーム許可", 250, 336, 126, 30, font);
    create_button(hwnd, IDC_BTN_EXCLUDE, "除外(上げない)", 384, 336, 130, 30, font);
    create_button(hwnd, IDC_BTN_LATER, "後で決める", 522, 336, 130, 30, font);
}

fn create_button(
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

fn insert_column(lv: HWND, idx: i32, title: &str, width: i32) {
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

fn populate_list(hwnd: HWND) {
    let lv = unsafe { GetDlgItem(hwnd, IDC_LIST_PENDING) };
    if lv.is_null() {
        return;
    }

    unsafe {
        SendMessageW(lv, LVM_DELETEALLITEMS, 0, 0);
    }

    let items = match global_engine() {
        Some(eng) => eng.state.lock().unwrap().pending_approvals.clone(),
        None => return,
    };

    for (row, item) in items.iter().enumerate() {
        let mut path_w = to_wide(&item.rel_path);
        let lv_item = LVITEMW {
            mask: LVIF_TEXT,
            iItem: row as i32,
            iSubItem: 0,
            state: 0,
            stateMask: 0,
            pszText: path_w.as_mut_ptr(),
            cchTextMax: path_w.len() as i32,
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
            SendMessageW(lv, LVM_INSERTITEMW, 0, &lv_item as *const _ as LPARAM);
        }

        set_subitem(lv, row as i32, 1, item.report.kind.label_ja());
        set_subitem(lv, row as i32, 2, &format_bytes_human(item.file_size));
        set_subitem(lv, row as i32, 3, &item.report.reason_ja);
    }
}

fn set_subitem(lv: HWND, row: i32, col: i32, text: &str) {
    let mut w = to_wide(text);
    let lv_item = LVITEMW {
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
        SendMessageW(lv, LVM_SETITEMTEXTW, row as WPARAM, &lv_item as *const _ as LPARAM);
    }
}

fn selected_rel_path(hwnd: HWND) -> Option<String> {
    let lv = unsafe { GetDlgItem(hwnd, IDC_LIST_PENDING) };
    if lv.is_null() {
        return None;
    }

    let sel = unsafe { SendMessageW(lv, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as LPARAM) };
    if sel < 0 {
        return None;
    }

    let eng = global_engine()?;
    let g = eng.state.lock().unwrap();
    g.pending_approvals
        .get(sel as usize)
        .map(|p| p.rel_path.clone())
}

fn handle_action(hwnd: HWND, action: ApprovalAction) {
    if action == ApprovalAction::DecideLater {
        unsafe {
            DestroyWindow(hwnd);
        }
        return;
    }

    let rel_path = match selected_rel_path(hwnd) {
        Some(p) => p,
        None => {
            show_info_box(hwnd, "選択してください", "処理するファイルを一覧から選択してください。");
            return;
        }
    };

    let eng = match global_engine() {
        Some(e) => e,
        None => return,
    };

    match eng.apply_approval(&rel_path, action) {
        Ok(_) => populate_list(hwnd),
        Err(err) => show_error_box(hwnd, "処理エラー", &err),
    }
}

unsafe extern "system" fn confirm_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            match id {
                IDC_BTN_ALLOW_ONCE => handle_action(hwnd, ApprovalAction::AllowOnce),
                IDC_BTN_ALLOW_ALWAYS => handle_action(hwnd, ApprovalAction::AlwaysAllow),
                IDC_BTN_AUTORENAME => handle_action(hwnd, ApprovalAction::AutoRenameAndAllow),
                IDC_BTN_EXCLUDE => handle_action(hwnd, ApprovalAction::ExcludeForever),
                IDC_BTN_LATER => handle_action(hwnd, ApprovalAction::DecideLater),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            CONFIRM_HWND.store(0, Ordering::Relaxed);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
