use std::mem;
use std::ptr;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData,
    HidD_GetProductString, HidD_SetFeature, HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS,
    PHIDP_PREPARSED_DATA,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, ERROR_NO_MORE_ITEMS, GENERIC_READ, GENERIC_WRITE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};

use super::{BatteryProvider, DeviceBattery};

pub struct CompxProvider;

impl BatteryProvider for CompxProvider {
    fn scan(&self, out: &mut Vec<DeviceBattery>) {
        scan_compx_devices(out);
    }
}

/// Compx / Areson USB Vendor ID used by many 2.4 GHz wireless mice
/// (Ironcat, Attack Shark, Zaopin, Ajazz, Kysona, VGN, etc.).
const COMPX_VID: u16 = 0x25A7;
const COMPX_INPUT_USAGE_PAGE: u16 = 0xFF01;
const COMPX_FEAT_USAGE_PAGE: u16 = 0xFF02;
const COMPX_REPORT_LEN: usize = 17;
const COMPX_READ_TIMEOUT_MS: u32 = 500;

struct CompxPair {
    pid: u16,
    product: String,
    feat_path: Option<Vec<u16>>,
    in_path: Option<Vec<u16>>,
}

/// Computes the Compx 17-byte report checksum: `0x55 - sum(bytes[0..16])` mod 256.
#[inline]
fn compx_checksum(frame: &[u8; COMPX_REPORT_LEN]) -> u8 {
    let sum: u8 = frame[..COMPX_REPORT_LEN - 1]
        .iter()
        .fold(0u8, |acc, &b| acc.wrapping_add(b));
    0x55u8.wrapping_sub(sum)
}

/// Sends a battery query feature report (`0x08, 0x04, ..., 0x49`) on `0xFF02` and
/// reads the 17-byte response (`0x09, 0x04, ..., <pct>, <charging>, ...`) from `0xFF01`.
fn query_compx_pair(feat_path: &[u16], in_path: &[u16]) -> Option<(u8, bool)> {
    let h_in = unsafe {
        CreateFileW(
            in_path.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            ptr::null_mut(),
        )
    };
    if h_in == INVALID_HANDLE_VALUE || h_in.is_null() {
        return None;
    }

    let h_feat = unsafe {
        CreateFileW(
            feat_path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    if h_feat == INVALID_HANDLE_VALUE || h_feat.is_null() {
        unsafe { CloseHandle(h_in) };
        return None;
    }

    let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if event.is_null() {
        unsafe {
            CloseHandle(h_feat);
            CloseHandle(h_in);
        }
        return None;
    }

    let mut resp = [0u8; COMPX_REPORT_LEN];
    let mut ov: OVERLAPPED = unsafe { mem::zeroed() };
    ov.hEvent = event;
    let mut read_bytes = 0u32;

    // Queue overlapped read BEFORE sending SetFeature so we never miss a fast reply.
    let read_res = unsafe {
        ReadFile(
            h_in,
            resp.as_mut_ptr(),
            COMPX_REPORT_LEN as u32,
            &mut read_bytes,
            &mut ov,
        )
    };
    let read_err = unsafe { GetLastError() };

    let mut req = [0u8; COMPX_REPORT_LEN];
    req[0] = 0x08;
    req[1] = 0x04;
    req[COMPX_REPORT_LEN - 1] = compx_checksum(&req);

    let set_ok = unsafe {
        HidD_SetFeature(
            h_feat,
            req.as_mut_ptr() as *mut core::ffi::c_void,
            req.len() as u32,
        )
    };

    let got_packet = if set_ok == 0 {
        if read_res == 0 && read_err == ERROR_IO_PENDING {
            unsafe { CancelIo(h_in) };
        }
        false
    } else if read_res != 0 {
        read_bytes as usize == COMPX_REPORT_LEN
    } else if read_err == ERROR_IO_PENDING {
        let wait = unsafe { WaitForSingleObject(event, COMPX_READ_TIMEOUT_MS) };
        if wait == WAIT_OBJECT_0 {
            let mut got = 0u32;
            let ok = unsafe { GetOverlappedResult(h_in, &ov, &mut got, 0) };
            ok != 0 && got as usize == COMPX_REPORT_LEN
        } else {
            unsafe { CancelIo(h_in) };
            false
        }
    } else {
        false
    };

    unsafe {
        CloseHandle(event);
        CloseHandle(h_feat);
        CloseHandle(h_in);
    }

    if !got_packet {
        return None;
    }

    if (resp[0] != 0x08 && resp[0] != 0x09) || resp[1] != 0x04 {
        return None;
    }
    let percent = resp[6];
    if percent > 100 {
        return None;
    }
    let charging = resp[7] != 0;
    Some((percent, charging))
}

fn scan_compx_devices(out: &mut Vec<DeviceBattery>) {
    let mut hid_guid = unsafe { mem::zeroed() };
    unsafe { HidD_GetHidGuid(&mut hid_guid) };

    let hdev: HDEVINFO = unsafe {
        SetupDiGetClassDevsW(
            &hid_guid,
            ptr::null(),
            ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if hdev == INVALID_HANDLE_VALUE as HDEVINFO || hdev == 0 {
        return;
    }

    let mut pairs: Vec<CompxPair> = Vec::new();
    let mut index: u32 = 0;
    loop {
        let mut if_data: SP_DEVICE_INTERFACE_DATA = unsafe { mem::zeroed() };
        if_data.cbSize = mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;

        if unsafe {
            SetupDiEnumDeviceInterfaces(hdev, ptr::null(), &hid_guid, index, &mut if_data)
        } == 0
        {
            if unsafe { GetLastError() } == ERROR_NO_MORE_ITEMS {
                break;
            }
            index = index.wrapping_add(1);
            continue;
        }
        index = index.wrapping_add(1);

        let mut req_size: u32 = 0;
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                hdev,
                &if_data,
                ptr::null_mut(),
                0,
                &mut req_size,
                ptr::null_mut(),
            );
        }
        if req_size == 0 || req_size > 4096 {
            continue;
        }

        let mut buf = vec![0u8; req_size as usize];
        let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        unsafe {
            (*detail).cbSize = mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        }
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                hdev,
                &if_data,
                detail,
                req_size,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        } == 0
        {
            continue;
        }

        let path_ptr = unsafe { ptr::addr_of!((*detail).DevicePath) as *const u16 };
        let meta_handle = unsafe {
            CreateFileW(
                path_ptr,
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        if meta_handle == INVALID_HANDLE_VALUE || meta_handle.is_null() {
            continue;
        }

        let mut attrs = HIDD_ATTRIBUTES {
            Size: mem::size_of::<HIDD_ATTRIBUTES>() as u32,
            VendorID: 0,
            ProductID: 0,
            VersionNumber: 0,
        };
        if unsafe { HidD_GetAttributes(meta_handle, &mut attrs) != 0 }
            && attrs.VendorID == COMPX_VID
        {
            let mut preparsed: PHIDP_PREPARSED_DATA = 0;
            if unsafe { HidD_GetPreparsedData(meta_handle, &mut preparsed) != 0 && preparsed != 0 }
            {
                let mut caps: HIDP_CAPS = unsafe { mem::zeroed() };
                if unsafe { HidP_GetCaps(preparsed, &mut caps) } != 0 {
                    let is_feat = caps.UsagePage == COMPX_FEAT_USAGE_PAGE
                        && caps.FeatureReportByteLength as usize == COMPX_REPORT_LEN;
                    let is_in = caps.UsagePage == COMPX_INPUT_USAGE_PAGE
                        && caps.InputReportByteLength as usize == COMPX_REPORT_LEN;

                    if is_feat || is_in {
                        let mut len = 0usize;
                        while unsafe { *path_ptr.add(len) } != 0 {
                            len += 1;
                        }
                        let path_vec =
                            unsafe { std::slice::from_raw_parts(path_ptr, len + 1).to_vec() };

                        let entry = match pairs.iter_mut().find(|p| p.pid == attrs.ProductID) {
                            Some(p) => p,
                            None => {
                                let mut pbuf = [0u16; 128];
                                let product = if unsafe {
                                    HidD_GetProductString(
                                        meta_handle,
                                        pbuf.as_mut_ptr() as *mut core::ffi::c_void,
                                        (pbuf.len() * 2) as u32,
                                    )
                                } != 0
                                {
                                    let end =
                                        pbuf.iter().position(|&c| c == 0).unwrap_or(pbuf.len());
                                    let s =
                                        String::from_utf16_lossy(&pbuf[..end]).trim().to_string();
                                    if s.is_empty() {
                                        format!("Compx Wireless {:04X}", attrs.ProductID)
                                    } else {
                                        s
                                    }
                                } else {
                                    format!("Compx Wireless {:04X}", attrs.ProductID)
                                };
                                pairs.push(CompxPair {
                                    pid: attrs.ProductID,
                                    product,
                                    feat_path: None,
                                    in_path: None,
                                });
                                pairs.last_mut().unwrap()
                            }
                        };

                        if is_feat {
                            entry.feat_path = Some(path_vec);
                        } else {
                            entry.in_path = Some(path_vec);
                        }
                    }
                }
                unsafe { HidD_FreePreparsedData(preparsed) };
            }
        }

        unsafe { CloseHandle(meta_handle) };
    }

    unsafe { SetupDiDestroyDeviceInfoList(hdev) };

    for pair in pairs {
        if let (Some(fp), Some(ip)) = (pair.feat_path.as_deref(), pair.in_path.as_deref()) {
            if let Some((percent, charging)) = query_compx_pair(fp, ip) {
                let name = if charging {
                    format!("{} (charging)", pair.product)
                } else {
                    pair.product
                };
                out.push(DeviceBattery {
                    key: format!("compx:{:04x}:{:04x}", COMPX_VID, pair.pid),
                    name,
                    percent,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_matches_spec() {
        let mut req = [0u8; COMPX_REPORT_LEN];
        req[0] = 0x08;
        req[1] = 0x04;
        assert_eq!(compx_checksum(&req), 0x49);
    }
}
