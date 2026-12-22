use std::collections::HashSet;
use std::mem;
use std::ptr;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, SetForegroundWindow,
    TrackPopupMenu, HICON, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP,
};

use crate::config::{self, Config};
use crate::icon;
use crate::providers::{self, DeviceBattery};

pub const WM_TRAYICON: u32 = WM_APP + 1;

pub const CMD_REFRESH: usize = 1001;
pub const CMD_TOGGLE_NOTIFICATIONS: usize = 1002;
pub const CMD_TOGGLE_AUTOSTART: usize = 1003;
pub const CMD_EXIT: usize = 1004;

pub const CMD_THRESHOLD_10: usize = 1110;
pub const CMD_THRESHOLD_15: usize = 1115;
pub const CMD_THRESHOLD_20: usize = 1120;
pub const CMD_THRESHOLD_30: usize = 1130;

pub const CMD_INTERVAL_30: usize = 1230;
pub const CMD_INTERVAL_60: usize = 1260;
pub const CMD_INTERVAL_120: usize = 12120;
pub const CMD_INTERVAL_300: usize = 12300;

fn copy_wide_trunc(dst: &mut [u16], text: &str) {
    dst.fill(0);
    if dst.is_empty() {
        return;
    }
    let max_chars = dst.len() - 1;
    for (i, ch) in text.encode_utf16().take(max_chars).enumerate() {
        dst[i] = ch;
    }
}

pub struct TrayApp {
    hwnd: HWND,
    current_icon: HICON,
    pub config: Config,
    pub devices: Vec<DeviceBattery>,
    alerted_keys: HashSet<String>,
}

impl TrayApp {
    pub fn new(hwnd: HWND, config: Config) -> Self {
        Self {
            hwnd,
            current_icon: ptr::null_mut(),
            config,
            devices: Vec::new(),
            alerted_keys: HashSet::new(),
        }
    }

    pub fn install(&mut self) {
        self.devices = providers::scan_all();
        let lowest = self.devices.first().map(|d| d.percent);
        self.current_icon = icon::create_battery_icon(lowest, self.config.low_battery_threshold);

        let mut nid: NOTIFYICONDATAW = unsafe { mem::zeroed() };
        nid.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = self.current_icon;
        copy_wide_trunc(&mut nid.szTip, &self.build_tooltip());

        unsafe {
            Shell_NotifyIconW(NIM_ADD, &nid);
        }
        self.check_low_battery_alerts();
    }

    pub fn remove(&mut self) {
        let mut nid: NOTIFYICONDATAW = unsafe { mem::zeroed() };
        nid.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.current_icon.is_null() {
                DestroyIcon(self.current_icon);
                self.current_icon = ptr::null_mut();
            }
        }
    }

    pub fn refresh(&mut self) {
        self.devices = providers::scan_all();
        let lowest = self.devices.first().map(|d| d.percent);
        let new_icon = icon::create_battery_icon(lowest, self.config.low_battery_threshold);

        let mut nid: NOTIFYICONDATAW = unsafe { mem::zeroed() };
        nid.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_TIP;
        nid.hIcon = new_icon;
        copy_wide_trunc(&mut nid.szTip, &self.build_tooltip());

        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
            if !self.current_icon.is_null() {
                DestroyIcon(self.current_icon);
            }
        }
        self.current_icon = new_icon;
        self.check_low_battery_alerts();
    }

    fn build_tooltip(&self) -> String {
        if self.devices.is_empty() {
            return "VoltTray: No battery devices".to_string();
        }
        let mut lines = Vec::with_capacity(self.devices.len());
        for d in &self.devices {
            lines.push(format!("{}: {}%", d.name, d.percent));
        }
        lines.join("\n")
    }

    fn check_low_battery_alerts(&mut self) {
        let threshold = self.config.low_battery_threshold;
        let reset_at = threshold.saturating_add(5);

        // Remove keys for disconnected devices or devices charged above hysteresis threshold.
        self.alerted_keys.retain(|k| {
            self.devices
                .iter()
                .any(|d| &d.key == k && d.percent < reset_at)
        });

        if !self.config.notifications_enabled {
            return;
        }

        let mut newly_low: Vec<(String, String, u8)> = Vec::new();
        for d in &self.devices {
            if d.percent <= threshold && !self.alerted_keys.contains(&d.key) {
                newly_low.push((d.key.clone(), d.name.clone(), d.percent));
            }
        }

        for (key, name, percent) in newly_low {
            self.alerted_keys.insert(key);
            self.show_notification("Low Battery", &format!("{name} is at {percent}%"));
        }
    }

    pub fn show_notification(&self, title: &str, message: &str) {
        let mut nid: NOTIFYICONDATAW = unsafe { mem::zeroed() };
        nid.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_WARNING;
        copy_wide_trunc(&mut nid.szInfoTitle, title);
        copy_wide_trunc(&mut nid.szInfo, message);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn show_context_menu(&self) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }

            if self.devices.is_empty() {
                let label = config::to_wide_null("No battery-reporting devices");
                AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, label.as_ptr());
            } else {
                for d in &self.devices {
                    let marker = if d.percent <= self.config.low_battery_threshold {
                        "!"
                    } else {
                        "•"
                    };
                    let text = format!("{marker} {} — {}%", d.name, d.percent);
                    let wide = config::to_wide_null(&text);
                    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide.as_ptr());
                }
            }

            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());

            let refresh_lbl = config::to_wide_null("Refresh Now");
            AppendMenuW(menu, MF_STRING, CMD_REFRESH, refresh_lbl.as_ptr());

            // Low battery threshold submenu
            let thresh_menu = CreatePopupMenu();
            for (val, cmd) in [
                (10u8, CMD_THRESHOLD_10),
                (15u8, CMD_THRESHOLD_15),
                (20u8, CMD_THRESHOLD_20),
                (30u8, CMD_THRESHOLD_30),
            ] {
                let flag = if self.config.low_battery_threshold == val {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                let lbl = config::to_wide_null(&format!("{val}%"));
                AppendMenuW(thresh_menu, MF_STRING | flag, cmd, lbl.as_ptr());
            }
            let thresh_lbl = config::to_wide_null("Low Battery Alert");
            AppendMenuW(
                menu,
                MF_POPUP,
                thresh_menu as usize,
                thresh_lbl.as_ptr(),
            );

            // Poll interval submenu
            let int_menu = CreatePopupMenu();
            for (secs, label, cmd) in [
                (30u32, "30 seconds", CMD_INTERVAL_30),
                (60u32, "1 minute", CMD_INTERVAL_60),
                (120u32, "2 minutes", CMD_INTERVAL_120),
                (300u32, "5 minutes", CMD_INTERVAL_300),
            ] {
                let flag = if self.config.poll_interval_secs == secs {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                let lbl = config::to_wide_null(label);
                AppendMenuW(int_menu, MF_STRING | flag, cmd, lbl.as_ptr());
            }
            let int_lbl = config::to_wide_null("Refresh Interval");
            AppendMenuW(menu, MF_POPUP, int_menu as usize, int_lbl.as_ptr());

            let notif_flag = if self.config.notifications_enabled {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let notif_lbl = config::to_wide_null("Notifications");
            AppendMenuW(
                menu,
                MF_STRING | notif_flag,
                CMD_TOGGLE_NOTIFICATIONS,
                notif_lbl.as_ptr(),
            );

            let auto_flag = if config::is_autostart_enabled() {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let auto_lbl = config::to_wide_null("Start with Windows");
            AppendMenuW(
                menu,
                MF_STRING | auto_flag,
                CMD_TOGGLE_AUTOSTART,
                auto_lbl.as_ptr(),
            );

            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            let exit_lbl = config::to_wide_null("Exit");
            AppendMenuW(menu, MF_STRING, CMD_EXIT, exit_lbl.as_ptr());

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                ptr::null(),
            );
            DestroyMenu(menu);
        }
    }
}
