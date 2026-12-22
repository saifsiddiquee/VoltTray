use std::mem;
use std::ptr;
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

/// Converts (r, g, b, a) straight alpha to premultiplied BGRA u32 for Win32 DIB.
#[inline]
fn bgra(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let af = a as u32;
    let rp = (r as u32 * af + 127) / 255;
    let gp = (g as u32 * af + 127) / 255;
    let bp = (b as u32 * af + 127) / 255;
    (af << 24) | (rp << 16) | (gp << 8) | bp
}

/// Renders a crisp 32x32 vertical battery icon matching the lowest connected device %.
/// Returns `HICON` that the caller owns and must free with `DestroyIcon`.
pub fn create_battery_icon(lowest_percent: Option<u8>, low_threshold: u8) -> HICON {
    const SIZE: i32 = 32;
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [unsafe { mem::zeroed() }],
    };

    let mut bits: *mut core::ffi::c_void = ptr::null_mut();
    let hbm_color = unsafe {
        CreateDIBSection(
            ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            ptr::null_mut(),
            0,
        )
    };
    if hbm_color.is_null() || bits.is_null() {
        return ptr::null_mut();
    }

    let pixels =
        unsafe { std::slice::from_raw_parts_mut(bits as *mut u32, (SIZE * SIZE) as usize) };
    pixels.fill(0);

    let (fill_r, fill_g, fill_b) = match lowest_percent {
        None => (130, 140, 152), // muted slate gray when no devices found
        Some(p) if p <= low_threshold => (235, 68, 68), // red
        Some(p) if p < 50 => (245, 166, 35), // amber
        Some(_) => (52, 199, 89), // emerald green
    };

    let outline = bgra(235, 240, 245, 245);
    let inner_bg = bgra(28, 32, 38, 220);
    let fill_col = bgra(fill_r, fill_g, fill_b, 255);

    // Battery cap (top center)
    for y in 2..=4 {
        for x in 12..=19 {
            pixels[(y * SIZE + x) as usize] = outline;
        }
    }

    // Battery body outline: x in 6..=25, y in 5..=29
    let (left, right, top, bottom) = (6, 25, 5, 29);
    for y in top..=bottom {
        for x in left..=right {
            // Soften outer 4 corners by 1 pixel
            let is_corner = (x == left || x == right) && (y == top || y == bottom);
            if is_corner {
                continue;
            }
            let is_border =
                x <= left + 1 || x >= right - 1 || y <= top + 1 || y >= bottom - 1;
            pixels[(y * SIZE + x) as usize] = if is_border { outline } else { inner_bg };
        }
    }

    // Interior fill area: x in 9..=22, y in 8..=26 (height = 19 px)
    let inner_top = 8;
    let inner_bottom = 26;
    let inner_h = inner_bottom - inner_top + 1;
    if let Some(p) = lowest_percent {
        let clamped = p.min(100) as i32;
        let fill_h = ((inner_h * clamped) + 50) / 100;
        let fill_h = if clamped > 0 { fill_h.max(2) } else { 0 };
        let start_y = inner_bottom - fill_h + 1;
        for y in start_y..=inner_bottom {
            for x in 9..=22 {
                pixels[(y * SIZE + x) as usize] = fill_col;
            }
        }
    } else {
        // Subtle horizontal dash in center for "no devices"
        for y in 16..=18 {
            for x in 11..=20 {
                pixels[(y * SIZE + x) as usize] = fill_col;
            }
        }
    }

    let hbm_mask = unsafe { CreateBitmap(SIZE, SIZE, 1, 1, ptr::null()) };
    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let hicon = unsafe { CreateIconIndirect(&icon_info) };

    unsafe {
        if !hbm_mask.is_null() {
            DeleteObject(hbm_mask);
        }
        DeleteObject(hbm_color);
    }

    hicon
}
