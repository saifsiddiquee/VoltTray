use std::mem;
use windows_sys::Win32::UI::Input::XboxController::{
    XInputGetBatteryInformation, BATTERY_DEVTYPE_GAMEPAD, BATTERY_LEVEL_EMPTY, BATTERY_LEVEL_FULL,
    BATTERY_LEVEL_LOW, BATTERY_LEVEL_MEDIUM, BATTERY_TYPE_ALKALINE, BATTERY_TYPE_DISCONNECTED,
    BATTERY_TYPE_NIMH, BATTERY_TYPE_WIRED, XINPUT_BATTERY_INFORMATION, XUSER_MAX_COUNT,
};

use super::{BatteryProvider, DeviceBattery};

pub struct XInputProvider;

impl BatteryProvider for XInputProvider {
    fn scan(&self, out: &mut Vec<DeviceBattery>) {
        for slot in 0..XUSER_MAX_COUNT {
            let mut info: XINPUT_BATTERY_INFORMATION = unsafe { mem::zeroed() };
            if unsafe { XInputGetBatteryInformation(slot, BATTERY_DEVTYPE_GAMEPAD, &mut info) } != 0
            {
                continue;
            }
            if info.BatteryType == BATTERY_TYPE_DISCONNECTED
                || info.BatteryType == BATTERY_TYPE_WIRED
            {
                continue;
            }
            let kind = match info.BatteryType {
                BATTERY_TYPE_ALKALINE | BATTERY_TYPE_NIMH => "",
                _ => " (approx)",
            };
            let percent = match info.BatteryLevel {
                BATTERY_LEVEL_EMPTY => 5,
                BATTERY_LEVEL_LOW => 25,
                BATTERY_LEVEL_MEDIUM => 60,
                BATTERY_LEVEL_FULL => 100,
                _ => continue,
            };
            out.push(DeviceBattery {
                key: format!("xinput:{slot}"),
                name: format!("XInput Controller #{}{kind}", slot + 1),
                percent,
            });
        }
    }
}
