//! Lightweight HID interface probe for inspecting 2.4 GHz wireless dongles
//! (VID/PID, product string, usage page/usage, and report sizes).

#[cfg(test)]
pub mod probe {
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
        CloseHandle, GetLastError, ERROR_NO_MORE_ITEMS, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    #[derive(Debug)]
    pub struct HidInterfaceInfo {
        pub vid: u16,
        pub pid: u16,
        pub usage_page: u16,
        pub usage: u16,
        pub input_len: u16,
        pub output_len: u16,
        pub feature_len: u16,
        pub product: String,
    }

    pub fn probe_hid_interfaces() -> Vec<HidInterfaceInfo> {
        let mut results = Vec::new();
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
            return results;
        }

        let mut index: u32 = 0;
        loop {
            let mut if_data: SP_DEVICE_INTERFACE_DATA = unsafe { mem::zeroed() };
            if_data.cbSize = mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;

            let ok =
                unsafe { SetupDiEnumDeviceInterfaces(hdev, ptr::null(), &hid_guid, index, &mut if_data) };
            if ok == 0 {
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

            let ok = unsafe {
                SetupDiGetDeviceInterfaceDetailW(
                    hdev,
                    &if_data,
                    detail,
                    req_size,
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                continue;
            }

            let path_ptr = unsafe { ptr::addr_of!((*detail).DevicePath) as *const u16 };
            // Open with zero desired access so Windows allows inspecting metadata
            // even for exclusive keyboards/mice.
            let handle = unsafe {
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
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                continue;
            }

            let mut attrs = HIDD_ATTRIBUTES {
                Size: mem::size_of::<HIDD_ATTRIBUTES>() as u32,
                VendorID: 0,
                ProductID: 0,
                VersionNumber: 0,
            };
            let got_attrs = unsafe { HidD_GetAttributes(handle, &mut attrs) != 0 };

            let mut product_buf = [0u16; 128];
            let product = if unsafe {
                HidD_GetProductString(
                    handle,
                    product_buf.as_mut_ptr() as *mut core::ffi::c_void,
                    (product_buf.len() * 2) as u32,
                )
            } != 0
            {
                let end = product_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(product_buf.len());
                String::from_utf16_lossy(&product_buf[..end]).trim().to_string()
            } else {
                String::new()
            };

            let mut usage_page = 0u16;
            let mut usage = 0u16;
            let mut input_len = 0u16;
            let mut output_len = 0u16;
            let mut feature_len = 0u16;

            let mut preparsed: PHIDP_PREPARSED_DATA = 0;
            if unsafe { HidD_GetPreparsedData(handle, &mut preparsed) != 0 && preparsed != 0 } {
                let mut caps: HIDP_CAPS = unsafe { mem::zeroed() };
                if unsafe { HidP_GetCaps(preparsed, &mut caps) } != 0 {
                    usage_page = caps.UsagePage;
                    usage = caps.Usage;
                    input_len = caps.InputReportByteLength;
                    output_len = caps.OutputReportByteLength;
                    feature_len = caps.FeatureReportByteLength;
                }
                unsafe { HidD_FreePreparsedData(preparsed) };
            }

            unsafe { CloseHandle(handle) };

            if got_attrs {
                results.push(HidInterfaceInfo {
                    vid: attrs.VendorID,
                    pid: attrs.ProductID,
                    usage_page,
                    usage,
                    input_len,
                    output_len,
                    feature_len,
                    product,
                });
            }
        }

        unsafe { SetupDiDestroyDeviceInfoList(hdev) };
        results.sort_by_key(|i| (i.vid, i.pid, i.usage_page, i.usage));
        results
    }
}

#[cfg(test)]
mod tests {
    use super::probe::probe_hid_interfaces;

    #[test]
    fn list_hid_vendor_interfaces() {
        let all = probe_hid_interfaces();
        println!("Found {} total HID interface(s):", all.len());
        println!(
            "{:<11} {:<10} {:<7} {:<7} {:<7} {:<7} {}",
            "VID:PID", "UsagePage", "Usage", "InLen", "OutLen", "FeatLen", "Product"
        );
        for info in &all {
            let tag = if info.usage_page >= 0xFF00 { " [VENDOR]" } else { "" };
            println!(
                "{:04X}:{:04X}   0x{:04X}     0x{:04X}  {:<7} {:<7} {:<7} {}{}",
                info.vid,
                info.pid,
                info.usage_page,
                info.usage,
                info.input_len,
                info.output_len,
                info.feature_len,
                info.product,
                tag
            );
        }
    }
}
