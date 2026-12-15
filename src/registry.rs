use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

use crate::types::RegistryOp;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "KanoAyuOneDrive";

const EXT_KEY: &str = "Software\\Classes\\.odstub";
const PROGID_KEY: &str = "Software\\Classes\\KanoAyu.OneDriveStub";
const DEHYDRATE_KEY: &str = "Software\\Classes\\*\\shell\\KanoAyuOneDriveDehydrate";

pub fn apply_autostart(exe_path: &Path, op: RegistryOp) -> Result<(), String> {
    match op {
        RegistryOp::Register => {
            let cmd = format!("\"{}\" --background", exe_path.display());
            set_hkcu_string(RUN_KEY, Some(RUN_VALUE), &cmd)
        }
        RegistryOp::Unregister => delete_hkcu_value(RUN_KEY, RUN_VALUE),
    }
}

pub fn apply_shell_integration(exe_path: &Path, op: RegistryOp) -> Result<(), String> {
    match op {
        RegistryOp::Register => register_shell(exe_path),
        RegistryOp::Unregister => unregister_shell(),
    }
}

fn register_shell(exe_path: &Path) -> Result<(), String> {
    let exe = exe_path.display().to_string();

    set_hkcu_string(EXT_KEY, None, "KanoAyu.OneDriveStub")?;
    set_hkcu_string(
        PROGID_KEY,
        None,
        "KanoAyu OneDrive オンラインファイル (.odstub)",
    )?;
    set_hkcu_string(
        &format!("{}\\DefaultIcon", PROGID_KEY),
        None,
        &format!("\"{}\",5", exe),
    )?;

    set_hkcu_string(
        &format!("{}\\shell\\open", PROGID_KEY),
        None,
        "ダウンロードして開く (OneDrive)",
    )?;
    set_hkcu_string(
        &format!("{}\\shell\\open\\command", PROGID_KEY),
        None,
        &format!("\"{}\" --open-stub \"%1\"", exe),
    )?;

    set_hkcu_string(
        &format!("{}\\shell\\pin", PROGID_KEY),
        None,
        "このデバイス上に常に保持する (OneDrive)",
    )?;
    set_hkcu_string(
        &format!("{}\\shell\\pin\\command", PROGID_KEY),
        None,
        &format!("\"{}\" --pin \"%1\"", exe),
    )?;

    set_hkcu_string(
        DEHYDRATE_KEY,
        None,
        "空き領域を増やす (OneDrive オンラインのみにする)",
    )?;
    set_hkcu_string(
        &format!("{}\\command", DEHYDRATE_KEY),
        None,
        &format!("\"{}\" --dehydrate \"%1\"", exe),
    )?;

    Ok(())
}

fn unregister_shell() -> Result<(), String> {
    delete_hkcu_tree(EXT_KEY);
    delete_hkcu_tree(PROGID_KEY);
    delete_hkcu_tree(DEHYDRATE_KEY);
    Ok(())
}

fn set_hkcu_string(subkey: &str, value_name: Option<&str>, data: &str) -> Result<(), String> {
    let subkey_w = to_wide(subkey);
    let mut hkey: HKEY = ptr::null_mut();

    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            ptr::null_mut(),
        )
    };

    if status != 0 {
        return Err(format!("レジストリキー作成失敗 ({}): {}", subkey, status));
    }

    let val_w = value_name.map(to_wide);
    let val_ptr = val_w.as_ref().map(|v| v.as_ptr()).unwrap_or(ptr::null());
    let data_w = to_wide(data);
    let byte_len = (data_w.len() * std::mem::size_of::<u16>()) as u32;

    let set_status = unsafe {
        RegSetValueExW(
            hkey,
            val_ptr,
            0,
            REG_SZ,
            data_w.as_ptr() as *const u8,
            byte_len,
        )
    };

    unsafe {
        RegCloseKey(hkey);
    }

    if set_status != 0 {
        return Err(format!("レジストリ値書込失敗 ({}): {}", subkey, set_status));
    }

    Ok(())
}

fn delete_hkcu_value(subkey: &str, value_name: &str) -> Result<(), String> {
    let subkey_w = to_wide(subkey);
    let mut hkey: HKEY = ptr::null_mut();

    let status = unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, KEY_SET_VALUE, &mut hkey)
    };

    if status != 0 {
        return Ok(());
    }

    let val_w = to_wide(value_name);
    unsafe {
        RegDeleteValueW(hkey, val_w.as_ptr());
        RegCloseKey(hkey);
    }

    Ok(())
}

fn delete_hkcu_tree(subkey: &str) {
    let subkey_w = to_wide(subkey);
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, subkey_w.as_ptr());
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
