#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

use dashx::overlay::win32_window::OVERLAY_CLASS_NAME;
use dashx::overlay::{run_daemon, WM_APP_OPEN_EDITOR};
use dashx::{parse_launch_args, LaunchMode};

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    match parse_launch_args(std::env::args()) {
        LaunchMode::Editor { pipe_name } => {
            if let Err(e) = dashx::editor::run_editor(pipe_name) {
                eprintln!("{e}");
            }
        }
        LaunchMode::Daemon {
            open_editor_on_start,
        } => {
            let mutex = unsafe { CreateMutexW(None, false, w!("Local\\DashXSingleInstanceMutex")) };
            if let Ok(h) = mutex {
                if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                    if let Ok(existing) = unsafe { FindWindowW(OVERLAY_CLASS_NAME, None) } {
                        unsafe {
                            let _ = PostMessageW(existing, WM_APP_OPEN_EDITOR, WPARAM(0), LPARAM(0));
                        }
                    }
                    unsafe {
                        let _ = CloseHandle(h);
                    }
                    return;
                }
            }

            if let Err(e) = run_daemon_with_optional_editor(open_editor_on_start) {
                eprintln!("{e}");
            }
        }
    }
}

fn run_daemon_with_optional_editor(open_editor_on_start: bool) -> Result<(), String> {
    if open_editor_on_start {
        // Post WM_APP_OPEN_EDITOR shortly after window creation so first manual launch shows editor
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(120));
            if let Ok(hwnd) = unsafe { FindWindowW(OVERLAY_CLASS_NAME, None) } {
                unsafe {
                    let _ = PostMessageW(hwnd, WM_APP_OPEN_EDITOR, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
    run_daemon()
}
