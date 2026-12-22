use std::collections::HashMap;
use std::mem;
use std::ptr;
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDevicePropertyW, DIGCF_ALLCLASSES, DIGCF_PRESENT, HDEVINFO, SP_DEVINFO_DATA,
};
use windows_sys::Win32::Devices::Properties::{
    DEVPROPKEY, DEVPROPTYPE, DEVPROP_TYPE_BYTE, DEVPROP_TYPE_GUID, DEVPROP_TYPE_STRING,
};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_NO_MORE_ITEMS, INVALID_HANDLE_VALUE};

use super::{BatteryProvider, DeviceBattery};

pub struct BluetoothProvider;

impl BatteryProvider for BluetoothProvider {
    fn scan(&self, out: &mut Vec<DeviceBattery>) {
        scan_bluetooth_devices(out);
    }
}

/// DEVPKEY_Bluetooth_Battery: {104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2
const DEVPKEY_BLUETOOTH_BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        data1: 0x104E_A319,
        data2: 0x6EE2,
        data3: 0x4701,
        data4: [0xBD, 0x47, 0x8D, 0xDB, 0xF4, 0x25, 0xBB, 0xE5],
    },
    pid: 2,
};

/// DEVPKEY_Device_DeviceDesc: {A45C254E-DF1C-4EFD-8020-67D146A850E0}, 2
const DEVPKEY_DEVICE_DESC: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        data1: 0xA45C_254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 2,
};

/// DEVPKEY_Device_FriendlyName: {A45C254E-DF1C-4EFD-8020-67D146A850E0}, 14
const DEVPKEY_DEVICE_FRIENDLY_NAME: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        data1: 0xA45C_254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};

/// DEVPKEY_Device_ContainerId: {8C7ED206-3F8A-4827-B3AB-AE9E1FAEFC6C}, 2
const DEVPKEY_DEVICE_CONTAINER_ID: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        data1: 0x8C7E_D206,
        data2: 0x3F8A,
        data3: 0x4827,
        data4: [0xB3, 0xAB, 0xAE, 0x9E, 0x1F, 0xAE, 0xFC, 0x6C],
    },
    pid: 2,
};

/// DEVPKEY_Device_BusReportedDeviceDesc: {540B947E-8B40-45BC-A8A2-6A0B894CBDA2}, 4
const DEVPKEY_DEVICE_BUS_REPORTED_DESC: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID {
        data1: 0x540B_947E,
        data2: 0x8B40,
        data3: 0x45BC,
        data4: [0xA8, 0xA2, 0x6A, 0x0B, 0x89, 0x4C, 0xBD, 0xA2],
    },
    pid: 4,
};

fn read_u8_prop(hdev: HDEVINFO, devinfo: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<u8> {
    let mut prop_type: DEVPROPTYPE = 0;
    let mut buf = [0u8; 4];
    let mut req_size: u32 = 0;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            hdev,
            devinfo,
            key,
            &mut prop_type,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &mut req_size,
            0,
        )
    };
    if ok == 0 || prop_type != DEVPROP_TYPE_BYTE || req_size < 1 {
        return None;
    }
    Some(buf[0])
}

fn read_string_prop(
    hdev: HDEVINFO,
    devinfo: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
    scratch: &mut Vec<u8>,
) -> Option<String> {
    let mut prop_type: DEVPROPTYPE = 0;
    let mut req_size: u32 = 0;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            hdev,
            devinfo,
            key,
            &mut prop_type,
            scratch.as_mut_ptr(),
            scratch.len() as u32,
            &mut req_size,
            0,
        )
    };
    if ok == 0 {
        if req_size as usize > scratch.len() && req_size <= 8192 {
            scratch.resize(req_size as usize, 0);
            let ok2 = unsafe {
                SetupDiGetDevicePropertyW(
                    hdev,
                    devinfo,
                    key,
                    &mut prop_type,
                    scratch.as_mut_ptr(),
                    scratch.len() as u32,
                    &mut req_size,
                    0,
                )
            };
            if ok2 == 0 {
                return None;
            }
        } else {
            return None;
        }
    }
    if prop_type != DEVPROP_TYPE_STRING || req_size < 2 {
        return None;
    }
    let u16_len = (req_size as usize) / 2;
    let mut wide = Vec::with_capacity(u16_len);
    for chunk in scratch[..u16_len * 2].chunks_exact(2) {
        let ch = u16::from_le_bytes([chunk[0], chunk[1]]);
        if ch == 0 {
            break;
        }
        wide.push(ch);
    }
    let s = String::from_utf16_lossy(&wide).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn read_guid_prop(hdev: HDEVINFO, devinfo: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<String> {
    let mut prop_type: DEVPROPTYPE = 0;
    let mut buf = [0u8; 16];
    let mut req_size: u32 = 0;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            hdev,
            devinfo,
            key,
            &mut prop_type,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &mut req_size,
            0,
        )
    };
    if ok == 0 || prop_type != DEVPROP_TYPE_GUID || req_size != 16 {
        return None;
    }
    if buf.iter().all(|&b| b == 0) {
        return None;
    }
    let d1 = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
    let d2 = u16::from_le_bytes([buf[4], buf[5]]);
    let d3 = u16::from_le_bytes([buf[6], buf[7]]);
    Some(format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        d1, d2, d3, buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15]
    ))
}

fn clean_device_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [
        " Hands-Free AG Audio",
        " Hands-Free AG",
        " Hands-Free",
        " Stereo",
        " Avrcp Transport",
    ] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            if !stripped.trim().is_empty() {
                s = stripped.trim().to_string();
                break;
            }
        }
    }
    s
}

/// Scans Bluetooth PnP devices exposing `DEVPKEY_Bluetooth_Battery`
/// (Classic HFP, Hands-Free, and Windows-managed BLE GATT Battery Service devices).
fn scan_bluetooth_devices(out: &mut Vec<DeviceBattery>) {
    let hdev = unsafe {
        SetupDiGetClassDevsW(
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_ALLCLASSES,
        )
    };
    if hdev == INVALID_HANDLE_VALUE as HDEVINFO || hdev == 0 {
        return;
    }

    let mut scratch = vec![0u8; 512];
    let mut by_key: HashMap<String, DeviceBattery> = HashMap::new();
    let mut index: u32 = 0;

    loop {
        let mut devinfo: SP_DEVINFO_DATA = unsafe { mem::zeroed() };
        devinfo.cbSize = mem::size_of::<SP_DEVINFO_DATA>() as u32;

        if unsafe { SetupDiEnumDeviceInfo(hdev, index, &mut devinfo) } == 0 {
            if unsafe { GetLastError() } == ERROR_NO_MORE_ITEMS {
                break;
            }
            index = index.wrapping_add(1);
            continue;
        }
        index = index.wrapping_add(1);

        let Some(raw_battery) = read_u8_prop(hdev, &devinfo, &DEVPKEY_BLUETOOTH_BATTERY) else {
            continue;
        };
        if raw_battery > 100 {
            continue;
        }

        let name = read_string_prop(hdev, &devinfo, &DEVPKEY_DEVICE_FRIENDLY_NAME, &mut scratch)
            .or_else(|| {
                read_string_prop(
                    hdev,
                    &devinfo,
                    &DEVPKEY_DEVICE_BUS_REPORTED_DESC,
                    &mut scratch,
                )
            })
            .or_else(|| read_string_prop(hdev, &devinfo, &DEVPKEY_DEVICE_DESC, &mut scratch))
            .map(|n| clean_device_name(&n))
            .unwrap_or_else(|| "Bluetooth Device".to_string());

        let key = read_guid_prop(hdev, &devinfo, &DEVPKEY_DEVICE_CONTAINER_ID)
            .unwrap_or_else(|| format!("name:{}", name.to_lowercase()));

        match by_key.get_mut(&key) {
            Some(existing) => {
                if existing.name == "Bluetooth Device" && name != "Bluetooth Device" {
                    existing.name = name;
                } else if name.len() < existing.name.len()
                    && !name.eq_ignore_ascii_case("bluetooth device")
                {
                    existing.name = name;
                }
                if raw_battery < existing.percent {
                    existing.percent = raw_battery;
                }
            }
            None => {
                by_key.insert(
                    key.clone(),
                    DeviceBattery {
                        key,
                        name,
                        percent: raw_battery,
                    },
                );
            }
        }
    }

    unsafe { SetupDiDestroyDeviceInfoList(hdev) };
    out.extend(by_key.into_values());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_name_strips_profiles() {
        assert_eq!(
            clean_device_name("WH-1000XM5 Hands-Free AG Audio"),
            "WH-1000XM5"
        );
        assert_eq!(clean_device_name("AirPods Pro Stereo"), "AirPods Pro");
        assert_eq!(clean_device_name("MX Master 3S"), "MX Master 3S");
    }
}
