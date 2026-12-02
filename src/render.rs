use core::ptr::null;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const FG: u32 = 0xFFFFD237;

const GLYPHS: [[&str; 7]; 11] = [
    [
        "11111", "10001", "10001", "10001", "10001", "10001", "11111",
    ],
    [
        "00100", "01100", "00100", "00100", "00100", "00100", "01110",
    ],
    [
        "11110", "00001", "00001", "01110", "10000", "10000", "11111",
    ],
    [
        "11110", "00001", "00001", "01110", "00001", "00001", "11110",
    ],
    [
        "10010", "10010", "10010", "11111", "00010", "00010", "00010",
    ],
    [
        "11111", "10000", "10000", "11110", "00001", "00001", "11110",
    ],
    [
        "01110", "10000", "10000", "11110", "10001", "10001", "01110",
    ],
    [
        "11111", "00001", "00010", "00100", "01000", "01000", "01000",
    ],
    [
        "01110", "10001", "10001", "01110", "10001", "10001", "01110",
    ],
    [
        "01110", "10001", "10001", "01111", "00001", "00001", "01110",
    ],
    [
        "00000", "00000", "00000", "00000", "00000", "00100", "00100",
    ],
];
const COMPACT: [[&str; 7]; 10] = [
    ["111", "101", "101", "101", "101", "101", "111"],
    ["010", "110", "010", "010", "010", "010", "111"],
    ["110", "001", "001", "010", "100", "100", "111"],
    ["110", "001", "001", "110", "001", "001", "110"],
    ["101", "101", "101", "111", "001", "001", "001"],
    ["111", "100", "100", "110", "001", "001", "110"],
    ["011", "100", "100", "111", "101", "101", "111"],
    ["111", "001", "001", "010", "010", "100", "100"],
    ["111", "101", "101", "111", "101", "101", "111"],
    ["111", "101", "101", "111", "001", "001", "110"],
];
const DASH: [&str; 7] = [
    "00000", "00000", "00000", "11111", "00000", "00000", "00000",
];

/// Icon text: "-" unavailable, "..." measuring, else the value (1-4 digits). Returns (bytes, len).
pub fn format_text(value: u32, available: bool, measuring: bool) -> ([u8; 4], usize) {
    let mut text = [0u8; 4];
    if !available {
        text[0] = b'-';
        return (text, 1);
    }
    if measuring {
        text[..3].copy_from_slice(b"...");
        return (text, 3);
    }
    let mut d = [0u8; 4];
    let mut v = value.min(9999);
    let mut k = 0;
    loop {
        d[k] = b'0' + (v % 10) as u8;
        k += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    for i in 0..k {
        text[i] = d[k - 1 - i];
    }
    (text, k)
}

// Renders the 16x16 logical bitmap as one u16 bit mask per row (bit x = pixel x).
pub fn render_logical(text: &[u8]) -> [u16; 16] {
    let mut rows = [0u16; 16];
    let compact = text.len() == 4;
    let width: i32 = if compact { 3 } else { 5 };
    let spacing: i32 = if text.len() == 3 { 0 } else { 1 };
    let n = text.len() as i32;
    let start_x = (16 - (n * width + (n - 1) * spacing)) / 2;
    for (i, &c) in text.iter().enumerate() {
        let glyph: &[&str; 7] = if c == b'-' {
            &DASH
        } else if compact && c.is_ascii_digit() {
            &COMPACT[(c - b'0') as usize]
        } else if c == b'.' {
            &GLYPHS[10]
        } else {
            &GLYPHS[(c - b'0') as usize]
        };
        for y in 0..7 {
            let g = glyph[y].as_bytes();
            for x in 0..width {
                if g[x as usize] == b'1' {
                    rows[5 + y] |= 1 << (start_x + i as i32 * (width + spacing) + x);
                }
            }
        }
    }
    rows
}

pub unsafe fn icon_size(hwnd: HWND) -> i32 {
    let tray = FindWindowW(w!("Shell_TrayWnd").as_ptr(), null());
    let mut dpi = if tray.is_null() {
        0
    } else {
        GetDpiForWindow(tray)
    };
    if dpi == 0 {
        dpi = GetDpiForWindow(hwnd);
    }
    if dpi == 0 {
        dpi = 96;
    }
    GetSystemMetricsForDpi(SM_CXSMICON, dpi).clamp(16, 64)
}

// Builds the HICON from an in-memory DIB (BITMAPINFOHEADER + BGRA bottom-up + 1-bit AND mask).
pub unsafe fn make_icon(hwnd: HWND, text: &[u8]) -> HICON {
    let size = icon_size(hwnd) as usize;
    let logical = render_logical(text);
    let mask_stride = size.div_ceil(32) * 4;
    let image_bytes = size * size * 4 + mask_stride * size;
    let mut buf = [0u8; 40 + 64 * 64 * 4 + 8 * 64];
    let total = 40 + image_bytes;
    buf[0..4].copy_from_slice(&40i32.to_le_bytes());
    buf[4..8].copy_from_slice(&(size as i32).to_le_bytes());
    buf[8..12].copy_from_slice(&(size as i32 * 2).to_le_bytes());
    buf[12..14].copy_from_slice(&1u16.to_le_bytes());
    buf[14..16].copy_from_slice(&32u16.to_le_bytes());
    buf[20..24].copy_from_slice(&(image_bytes as i32).to_le_bytes());
    let on = |y: usize, x: usize| (logical[y * 16 / size] >> (x * 16 / size)) & 1 != 0;
    let mut p = 40;
    for y in (0..size).rev() {
        for x in 0..size {
            if on(y, x) {
                buf[p..p + 4].copy_from_slice(&FG.to_le_bytes());
            }
            p += 4;
        }
    }
    for y in (0..size).rev() {
        for x in 0..size {
            if !on(y, x) {
                buf[p + x / 8] |= 0x80 >> (x % 8);
            }
        }
        p += mask_stride;
    }
    CreateIconFromResourceEx(
        buf.as_ptr(),
        total as u32,
        1,
        0x0003_0000,
        size as i32,
        size as i32,
        0,
    )
}

// Fixed-buffer formatting of "Download: N Mbps" etc. into the szTip wide buffer.
pub fn write_tip(tip: &mut [u16; 128], measuring: bool, available: bool, value: u32) {
    let mut n = 0;
    let mut put = |b: &[u8], n: &mut usize| {
        for &c in b {
            tip[*n] = c as u16;
            *n += 1;
        }
    };
    put(b"Download: ", &mut n);
    if !available {
        put(b"unavailable", &mut n);
    } else if measuring {
        put(b"measuring...", &mut n);
    } else {
        let mut d = [0u8; 10];
        let mut v = value;
        let mut k = 0;
        loop {
            d[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        while k > 0 {
            k -= 1;
            put(&d[k..k + 1], &mut n);
        }
        put(b" Mbps", &mut n);
    }
    while n < 128 {
        tip[n] = 0;
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: u32) -> String {
        let (t, n) = format_text(value, true, false);
        String::from_utf8(t[..n].to_vec()).unwrap()
    }

    #[test]
    fn formats_one_to_four_digits() {
        assert_eq!(text(0), "0");
        assert_eq!(text(7), "7");
        assert_eq!(text(42), "42");
        assert_eq!(text(999), "999");
        assert_eq!(text(1000), "1000");
        assert_eq!(text(9999), "9999");
    }

    #[test]
    fn clamps_at_9999() {
        assert_eq!(text(10_000), "9999");
        assert_eq!(text(u32::MAX), "9999");
    }

    #[test]
    fn measuring_and_unavailable_markers() {
        let (t, n) = format_text(5, true, true);
        assert_eq!(&t[..n], b"...");
        let (t, n) = format_text(5, false, false);
        assert_eq!(&t[..n], b"-");
    }

    #[test]
    fn single_digit_is_centered_in_5x7_font() {
        let rows = render_logical(b"1");
        assert!(rows[..5].iter().chain(&rows[12..]).all(|&r| r == 0));
        assert_eq!(rows[5], 1 << 7);
        assert_eq!(rows[11], 0b01110 << 5);
    }

    #[test]
    fn three_digits_use_5x7_glyphs_without_spacing() {
        let rows = render_logical(b"888");
        assert_eq!(rows[5], 0x39CE);
        assert_eq!(rows[8], 0x39CE);
    }

    #[test]
    fn four_digits_use_compact_3x7_glyphs() {
        let rows = render_logical(b"8888");
        assert_eq!(rows[5], 0x7777);
        assert_eq!(rows[6], 0b0101_0101_0101_0101);
        assert!(rows[..5].iter().chain(&rows[12..]).all(|&r| r == 0));
    }

    #[test]
    fn dash_and_dots() {
        assert_eq!(render_logical(b"-")[8], 0b11111 << 5);
        let dots = render_logical(b"...");
        let dot_row = (1 << 2) | (1 << 7) | (1 << 12);
        assert_eq!(dots[9], 0);
        assert_eq!((dots[10], dots[11], dots[12]), (dot_row, dot_row, 0));
    }

    fn tip_string(tip: &[u16; 128]) -> String {
        let n = tip.iter().position(|&c| c == 0).unwrap();
        String::from_utf16(&tip[..n]).unwrap()
    }

    #[test]
    fn tip_text() {
        let mut tip = [0xFFFFu16; 128];
        write_tip(&mut tip, false, false, 0);
        assert_eq!(tip_string(&tip), "Download: unavailable");
        write_tip(&mut tip, true, true, 0);
        assert_eq!(tip_string(&tip), "Download: measuring...");
        write_tip(&mut tip, false, true, 9999);
        assert_eq!(tip_string(&tip), "Download: 9999 Mbps");
        write_tip(&mut tip, false, true, 12_000);
        assert_eq!(tip_string(&tip), "Download: 12000 Mbps");
        write_tip(&mut tip, false, true, u32::MAX);
        assert_eq!(tip_string(&tip), "Download: 4294967295 Mbps");
        write_tip(&mut tip, false, true, 0);
        assert_eq!(tip_string(&tip), "Download: 0 Mbps");
    }
}
