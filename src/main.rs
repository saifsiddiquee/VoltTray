#![windows_subsystem = "windows"]

mod config;
mod hid_probe;
mod icon;
mod providers;
mod tray;

use std::cell::RefCell;
use std::mem;
use std::ptr;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
    PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage, MSG, WM_COMMAND, WM_DESTROY,
    WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};

use config::Config;
use tray::{
    TrayApp, CMD_EXIT, CMD_INTERVAL_120, CMD_INTERVAL_30, CMD_INTERVAL_300, CMD_INTERVAL_60,
    CMD_REFRESH, CMD_THRESHOLD_10, CMD_THRESHOLD_15, CMD_THRESHOLD_20, CMD_THRESHOLD_30,
    CMD_TOGGLE_AUTOSTART, CMD_TOGGLE_NOTIFICATIONS, WM_TRAYICON,
};

const TIMER_POLL_ID: usize = 1;

thread_local! {
    static APP: RefCell<Option<TrayApp>> = const { RefCell::new(None) };
}

fn reset_poll_timer(hwnd: HWND, interval_secs: u32) {
    unsafe {
        KillTimer(hwnd, TIMER_POLL_ID);
        SetTimer(hwnd, TIMER_POLL_ID, interval_secs.saturating_mul(1000), None);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wparam == TIMER_POLL_ID {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.refresh();
                    }
                });
            }
            0
        }
        WM_TRAYICON => {
            let event = (lparam & 0xFFFF) as u32;
            if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow().as_ref() {
                        app.show_context_menu();
                    }
                });
            }
            0
        }
        WM_COMMAND => {
            let cmd = wparam & 0xFFFF;
            match cmd {
                CMD_REFRESH => {
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow_mut().as_mut() {
                            app.refresh();
                        }
                    });
                }
                CMD_TOGGLE_NOTIFICATIONS => {
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow_mut().as_mut() {
                            app.config.notifications_enabled = !app.config.notifications_enabled;
                            app.config.save();
                        }
                    });
                }
                CMD_TOGGLE_AUTOSTART => {
                    let current = config::is_autostart_enabled();
                    config::set_autostart_enabled(!current);
                }
                CMD_THRESHOLD_10 | CMD_THRESHOLD_15 | CMD_THRESHOLD_20 | CMD_THRESHOLD_30 => {
                    let new_thresh = match cmd {
                        CMD_THRESHOLD_10 => 10,
                        CMD_THRESHOLD_15 => 15,
                        CMD_THRESHOLD_20 => 20,
                        CMD_THRESHOLD_30 => 30,
                        _ => 20,
                    };
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow_mut().as_mut() {
                            app.config.low_battery_threshold = new_thresh;
                            app.config.save();
                            app.refresh();
                        }
                    });
                }
                CMD_INTERVAL_30 | CMD_INTERVAL_60 | CMD_INTERVAL_120 | CMD_INTERVAL_300 => {
                    let new_secs = match cmd {
                        CMD_INTERVAL_30 => 30,
                        CMD_INTERVAL_60 => 60,
                        CMD_INTERVAL_120 => 120,
                        CMD_INTERVAL_300 => 300,
                        _ => 60,
                    };
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow_mut().as_mut() {
                            app.config.poll_interval_secs = new_secs;
                            app.config.save();
                        }
                    });
                    reset_poll_timer(hwnd, new_secs);
                }
                CMD_EXIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_POLL_ID);
            APP.with(|cell| {
                if let Some(mut app) = cell.borrow_mut().take() {
                    app.remove();
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        // Ensure only a single instance runs at a time.
        let mutex_name = config::to_wide_null("Local\\VoltTray_SingleInstance_Mutex");
        let _mutex = CreateMutexW(ptr::null(), 1, mutex_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        let hinstance = GetModuleHandleW(ptr::null());
        let class_name = config::to_wide_null("VoltTrayWindowClass");

        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }

        let cfg = Config::load();
        let interval_secs = cfg.poll_interval_secs;

        let mut app = TrayApp::new(hwnd, cfg);
        app.install();
        APP.with(|cell| {
            *cell.borrow_mut() = Some(app);
        });

        reset_poll_timer(hwnd, interval_secs);

        // Idle blocking message loop: 0% CPU when waiting for timer or tray click.
        let mut msg: MSG = mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
