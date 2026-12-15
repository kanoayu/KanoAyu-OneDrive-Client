#![windows_subsystem = "windows"]

mod auth;
mod config;
mod filter;
mod graph;
mod hash;
mod ondemand;
mod registry;
mod security;
mod sync_engine;
mod types;
mod ui;

use std::env;
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

use crate::config::{app_data_dir, load_config};
use crate::registry::{apply_autostart, apply_shell_integration};
use crate::sync_engine::{dehydrate_by_path, SharedEngine};
use crate::types::{PinState, RegistryOp};
use crate::ui::tray::TRAY_WND_CLASS;
use crate::ui::{
    init_common_controls, progress_dlg, run_tray_app, shell_open_target, show_error_box,
    show_info_box, to_wide, StartVisibility, WM_APP_SHOW_STATUS, WM_APP_STATE_UPDATED,
};

const SINGLE_INSTANCE_MUTEX: &str = "Local\\KanoAyuOneDriveClient_SingleInstance";

enum CliCommand {
    RunGui(StartVisibility),
    OpenStub(PathBuf),
    PinPath(PathBuf),
    DehydratePath(PathBuf),
    RegisterShell,
    UnregisterShell,
}

fn main() {
    let cmd = parse_cli_args();

    match cmd {
        CliCommand::RegisterShell => handle_shell_cli(RegistryOp::Register),
        CliCommand::UnregisterShell => handle_shell_cli(RegistryOp::Unregister),
        CliCommand::OpenStub(path) => handle_open_stub(path, PinState::Hydrated),
        CliCommand::PinPath(path) => handle_open_stub(path, PinState::AlwaysKeep),
        CliCommand::DehydratePath(path) => handle_dehydrate_cli(path),
        CliCommand::RunGui(vis) => run_resident_client(vis),
    }
}

fn parse_cli_args() -> CliCommand {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        return CliCommand::RunGui(StartVisibility::ShowStatus);
    }

    match args[0].as_str() {
        "--background" => CliCommand::RunGui(StartVisibility::BackgroundOnly),
        "--register-shell" => CliCommand::RegisterShell,
        "--unregister-shell" => CliCommand::UnregisterShell,
        "--open-stub" if args.len() >= 2 => CliCommand::OpenStub(PathBuf::from(&args[1])),
        "--pin" if args.len() >= 2 => CliCommand::PinPath(PathBuf::from(&args[1])),
        "--dehydrate" if args.len() >= 2 => CliCommand::DehydratePath(PathBuf::from(&args[1])),
        _ => CliCommand::RunGui(StartVisibility::ShowStatus),
    }
}

fn run_resident_client(visibility: StartVisibility) {
    let mutex_name = to_wide(SINGLE_INSTANCE_MUTEX);
    let _mutex = unsafe { CreateMutexW(ptr::null(), 1, mutex_name.as_ptr()) };

    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        notify_existing_instance(WM_APP_SHOW_STATUS);
        return;
    }

    let data_dir = app_data_dir();
    let cfg = load_config(&data_dir);
    let engine = Arc::new(SharedEngine::new(data_dir, cfg));

    run_tray_app(engine, visibility);
}

fn handle_shell_cli(op: RegistryOp) {
    let exe = match env::current_exe() {
        Ok(p) => p,
        Err(_) => return,
    };

    let _ = apply_shell_integration(&exe, op);
    if op == RegistryOp::Unregister {
        let _ = apply_autostart(&exe, RegistryOp::Unregister);
    }
}

fn handle_open_stub(path: PathBuf, pin_after: PinState) {
    init_common_controls();

    let data_dir = app_data_dir();
    let cfg = load_config(&data_dir);

    match progress_dlg::hydrate_with_progress(data_dir, cfg, &path, pin_after) {
        Ok(real_file) => {
            notify_existing_instance(WM_APP_STATE_UPDATED);
            if pin_after == PinState::Hydrated {
                shell_open_target(&real_file.to_string_lossy());
            } else {
                show_info_box(
                    ptr::null_mut(),
                    "KanoAyu OneDrive Client",
                    "ファイルをダウンロードし、「このデバイス上に常に保持」に設定しました。",
                );
            }
        }
        Err(err) => {
            show_error_box(ptr::null_mut(), "OneDrive オンデマンド取得エラー", &err);
        }
    }
}

fn handle_dehydrate_cli(path: PathBuf) {
    let data_dir = app_data_dir();
    let cfg = load_config(&data_dir);

    match dehydrate_by_path(&data_dir, &cfg, &path) {
        Ok(_) => {
            notify_existing_instance(WM_APP_STATE_UPDATED);
            show_info_box(
                ptr::null_mut(),
                "空き領域を増やしました",
                "ローカルファイルを削除し、OneDrive オンライン専用プレースホルダー (.odstub) へ切り替えました。",
            );
        }
        Err(err) => {
            show_error_box(ptr::null_mut(), "空き領域化できません", &err);
        }
    }
}

fn notify_existing_instance(msg: u32) {
    let cls = to_wide(TRAY_WND_CLASS);
    unsafe {
        let hwnd = FindWindowW(cls.as_ptr(), ptr::null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, msg, 0, 0);
        }
    }
}
