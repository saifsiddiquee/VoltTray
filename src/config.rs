use std::env;
use std::fs;
use std::path::PathBuf;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};

#[derive(Clone, Debug)]
pub struct Config {
    pub poll_interval_secs: u32,
    pub low_battery_threshold: u8,
    pub notifications_enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            poll_interval_secs: 60,
            low_battery_threshold: 20,
            notifications_enabled: true,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let appdata = env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("VoltTray").join("config.ini"))
}

impl Config {
    pub fn load() -> Self {
        let mut cfg = Self::default();
        let Some(path) = config_path() else {
            return cfg;
        };
        let Ok(contents) = fs::read_to_string(path) else {
            return cfg;
        };
        for line in contents.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if let Some((key, val)) = line.split_once('=') {
                let key = key.trim();
                let val = val.trim();
                match key {
                    "poll_interval_secs" => {
                        if let Ok(v) = val.parse::<u32>() {
                            cfg.poll_interval_secs = v.clamp(10, 3600);
                        }
                    }
                    "low_battery_threshold" => {
                        if let Ok(v) = val.parse::<u8>() {
                            cfg.low_battery_threshold = v.clamp(5, 80);
                        }
                    }
                    "notifications_enabled" => {
                        cfg.notifications_enabled = val == "1" || val.eq_ignore_ascii_case("true");
                    }
                    _ => {}
                }
            }
        }
        cfg
    }

    pub fn save(&self) {
        let Some(path) = config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = format!(
            "# VoltTray configuration\n\
             poll_interval_secs={}\n\
             low_battery_threshold={}\n\
             notifications_enabled={}\n",
            self.poll_interval_secs,
            self.low_battery_threshold,
            if self.notifications_enabled { 1 } else { 0 }
        );
        let _ = fs::write(path, body);
    }
}

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APP_VALUE_NAME: &str = "VoltTray";

pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_autostart_enabled() -> bool {
    let subkey = to_wide_null(RUN_SUBKEY);
    let value_name = to_wide_null(APP_VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut val_type: u32 = 0;
        let mut size: u32 = 0;
        let status = RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null(),
            &mut val_type,
            std::ptr::null_mut(),
            &mut size,
        );
        RegCloseKey(hkey);
        status == 0 && val_type == REG_SZ && size > 0
    }
}

pub fn set_autostart_enabled(enabled: bool) -> bool {
    let subkey = to_wide_null(RUN_SUBKEY);
    let value_name = to_wide_null(APP_VALUE_NAME);
    let mut hkey: HKEY = std::ptr::null_mut();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey) != 0 {
            return false;
        }
        let status = if enabled {
            let Ok(exe) = env::current_exe() else {
                RegCloseKey(hkey);
                return false;
            };
            let cmd = format!("\"{}\"", exe.to_string_lossy());
            let wide = to_wide_null(&cmd);
            let byte_len = (wide.len() * std::mem::size_of::<u16>()) as u32;
            RegSetValueExW(
                hkey,
                value_name.as_ptr(),
                0,
                REG_SZ,
                wide.as_ptr() as *const u8,
                byte_len,
            )
        } else {
            RegDeleteValueW(hkey, value_name.as_ptr())
        };
        RegCloseKey(hkey);
        status == 0
    }
}
