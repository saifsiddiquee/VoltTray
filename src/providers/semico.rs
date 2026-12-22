use std::mem;
use std::ptr;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData,
    HidD_GetProductString, HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS, PHIDP_PREPARSED_DATA,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, ERROR_NO_MORE_ITEMS, GENERIC_READ, GENERIC_WRITE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows_sys::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};

use super::{BatteryProvider, DeviceBattery};

pub struct SemicoProvider;

impl BatteryProvider for SemicoProvider {
    fn scan(&self, out: &mut Vec<DeviceBattery>) {
        scan_semico_devices(out);
    }
}

/// China Resource Semico USB Vendor ID used by AJAZZ AK820 Max/Plus, Attack Shark X98, etc.
const SEMICO_VID: u16 = 0x1A2C;
const SEMICO_USAGE_PAGE: u16 = 0xFF02;
const SEMICO_USAGE: u16 = 0x0002;
const SEMICO_REPORT_LEN: usize = 65;
const SEMICO_READ_TIMEOUT_MS: u32 = 500;

const MAGIC: [u8; 4] = [0xAA, 0x55, 0xCC, 0x33];
const CMD_BATTERY: u8 = 0x0E;

fn parse_semico_response(buf: &[u8]) -> Option<(u8, u8)> {
    let offset = if buf.len() >= 8 && buf[1..5] == MAGIC && buf[5] == CMD_BATTERY {
        1
    } else if buf.len() >= 7 && buf[0..4] == MAGIC && buf[4] == CMD_BATTERY {
        0
    } else {
        return None;
    };
    let percent = buf[offset + 5];
    let state = buf[offset + 6];
    if percent > 100 {
        return None;
    }
    Some((percent, state))
}

fn query_semico_path(path: &[u16]) -> Option<(u8, u8)> {
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        return None;
    }

    let read_event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    let write_event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if read_event.is_null() || write_event.is_null() {
        unsafe {
            if !read_event.is_null() {
                CloseHandle(read_event);
            }
            if !write_event.is_null() {
                CloseHandle(write_event);
            }
            CloseHandle(h);
        }
        return None;
    }

    let mut resp = [0u8; SEMICO_REPORT_LEN];
    let mut ov_r: OVERLAPPED = unsafe { mem::zeroed() };
    ov_r.hEvent = read_event;
    let mut read_bytes = 0u32;
    let r_res = unsafe {
        ReadFile(
            h,
            resp.as_mut_ptr(),
            SEMICO_REPORT_LEN as u32,
            &mut read_bytes,
            &mut ov_r,
        )
    };
    let r_err = unsafe { GetLastError() };

    let mut req = [0u8; SEMICO_REPORT_LEN];
    req[0] = 0x00;
    req[1..5].copy_from_slice(&MAGIC);
    req[5] = CMD_BATTERY;

    let mut ov_w: OVERLAPPED = unsafe { mem::zeroed() };
    ov_w.hEvent = write_event;
    let mut written = 0u32;
    let w_res = unsafe {
        WriteFile(
            h,
            req.as_ptr(),
            SEMICO_REPORT_LEN as u32,
            &mut written,
            &mut ov_w,
        )
    };
    let w_err = unsafe { GetLastError() };

    let write_ok = if w_res != 0 {
        true
    } else if w_err == ERROR_IO_PENDING {
        let wait = unsafe { WaitForSingleObject(write_event, SEMICO_READ_TIMEOUT_MS) };
        if wait == WAIT_OBJECT_0 {
            let mut got = 0u32;
            unsafe { GetOverlappedResult(h, &ov_w, &mut got, 0) != 0 }
        } else {
            unsafe { CancelIo(h) };
            false
        }
    } else {
        false
    };

    let mut parsed = None;
    if write_ok {
        for attempt in 0..4 {
            let got_packet = if attempt == 0 && r_res != 0 {
                read_bytes as usize
            } else if attempt == 0 && r_err == ERROR_IO_PENDING {
                let wait = unsafe { WaitForSingleObject(read_event, SEMICO_READ_TIMEOUT_MS) };
                if wait == WAIT_OBJECT_0 {
                    let mut got = 0u32;
                    if unsafe { GetOverlappedResult(h, &ov_r, &mut got, 0) } != 0 {
                        got as usize
                    } else {
                        0
                    }
                } else {
                    unsafe { CancelIo(h) };
                    0
                }
            } else {
                unsafe { ResetEvent(read_event) };
                ov_r = unsafe { mem::zeroed() };
                ov_r.hEvent = read_event;
                let mut n = 0u32;
                let rr = unsafe {
                    ReadFile(
                        h,
                        resp.as_mut_ptr(),
                        SEMICO_REPORT_LEN as u32,
                        &mut n,
                        &mut ov_r,
                    )
                };
                let re = unsafe { GetLastError() };
                if rr != 0 {
                    n as usize
                } else if re == ERROR_IO_PENDING {
                    let wait = unsafe { WaitForSingleObject(read_event, SEMICO_READ_TIMEOUT_MS) };
                    if wait == WAIT_OBJECT_0 {
                        let mut got = 0u32;
                        if unsafe { GetOverlappedResult(h, &ov_r, &mut got, 0) } != 0 {
                            got as usize
                        } else {
                            0
                        }
                    } else {
                        unsafe { CancelIo(h) };
                        0
                    }
                } else {
                    0
                }
            };

            if got_packet == 0 {
                break;
            }
            if let Some(val) = parse_semico_response(&resp[..got_packet]) {
                parsed = Some(val);
                break;
            }
        }
    } else if r_res == 0 && r_err == ERROR_IO_PENDING {
        unsafe { CancelIo(h) };
    }

    unsafe {
        CloseHandle(write_event);
        CloseHandle(read_event);
        CloseHandle(h);
    }
    parsed
}

fn scan_semico_devices(out: &mut Vec<DeviceBattery>) {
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
        let meta = unsafe {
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
        if meta == INVALID_HANDLE_VALUE || meta.is_null() {
            continue;
        }

        let mut attrs = HIDD_ATTRIBUTES {
            Size: mem::size_of::<HIDD_ATTRIBUTES>() as u32,
            VendorID: 0,
            ProductID: 0,
            VersionNumber: 0,
        };
        let mut target_info: Option<(u16, String, Vec<u16>)> = None;

        if unsafe { HidD_GetAttributes(meta, &mut attrs) != 0 } && attrs.VendorID == SEMICO_VID {
            let mut pp: PHIDP_PREPARSED_DATA = 0;
            if unsafe { HidD_GetPreparsedData(meta, &mut pp) != 0 && pp != 0 } {
                let mut caps: HIDP_CAPS = unsafe { mem::zeroed() };
                if unsafe { HidP_GetCaps(pp, &mut caps) } != 0
                    && caps.UsagePage == SEMICO_USAGE_PAGE
                    && caps.Usage == SEMICO_USAGE
                    && caps.InputReportByteLength as usize == SEMICO_REPORT_LEN
                    && caps.OutputReportByteLength as usize == SEMICO_REPORT_LEN
                {
                    let mut pbuf = [0u16; 128];
                    let product = if unsafe {
                        HidD_GetProductString(
                            meta,
                            pbuf.as_mut_ptr() as *mut core::ffi::c_void,
                            (pbuf.len() * 2) as u32,
                        )
                    } != 0
                    {
                        let end = pbuf.iter().position(|&c| c == 0).unwrap_or(pbuf.len());
                        let s = String::from_utf16_lossy(&pbuf[..end]).trim().to_string();
                        if s.is_empty() {
                            format!("Semico Keyboard {:04X}", attrs.ProductID)
                        } else {
                            s
                        }
                    } else {
                        format!("Semico Keyboard {:04X}", attrs.ProductID)
                    };
                    let mut len = 0usize;
                    while unsafe { *path_ptr.add(len) } != 0 {
                        len += 1;
                    }
                    let path_vec =
                        unsafe { std::slice::from_raw_parts(path_ptr, len + 1).to_vec() };
                    target_info = Some((attrs.ProductID, product, path_vec));
                }
                unsafe { HidD_FreePreparsedData(pp) };
            }
        }
        unsafe { CloseHandle(meta) };

        if let Some((pid, product, path_vec)) = target_info {
            if let Some((percent, state)) = query_semico_path(&path_vec) {
                if state == 0 && percent == 0 {
                    continue;
                }
                out.push(DeviceBattery {
                    key: format!("semico:{:04x}:{:04x}", SEMICO_VID, pid),
                    name: product,
                    percent,
                });
            }
        }
    }

    unsafe { SetupDiDestroyDeviceInfoList(hdev) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_semico_frame() {
        let mut buf = [0u8; 65];
        buf[1..5].copy_from_slice(&MAGIC);
        buf[5] = CMD_BATTERY;
        buf[6] = 85;
        buf[7] = 1;
        assert_eq!(parse_semico_response(&buf), Some((85, 1)));
    }
}
