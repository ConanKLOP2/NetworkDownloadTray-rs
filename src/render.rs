use core::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Digit colour on a dark taskbar (default) and on a light one (6:1 contrast on #F3F3F3).
const FG_DARK: u32 = 0xFFFFD237;
const FG_LIGHT: u32 = 0xFF7A5200;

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
// 4x7: three digits at 16 px, two or four at 20 px.
const NARROW: [[&str; 7]; 10] = [
    ["1111", "1001", "1001", "1001", "1001", "1001", "1111"],
    ["0010", "0110", "0010", "0010", "0010", "0010", "0111"],
    ["1110", "0001", "0001", "0110", "1000", "1000", "1111"],
    ["1110", "0001", "0001", "0110", "0001", "0001", "1110"],
    ["1001", "1001", "1001", "1111", "0001", "0001", "0001"],
    ["1111", "1000", "1000", "1110", "0001", "0001", "1110"],
    ["0110", "1000", "1000", "1110", "1001", "1001", "0110"],
    ["1111", "0001", "0001", "0010", "0100", "0100", "0100"],
    ["0110", "1001", "1001", "0110", "1001", "1001", "0110"],
    ["0110", "1001", "1001", "0111", "0001", "0001", "0110"],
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

/// (canvas size, first glyph row, per digit count: font width, x scale, y scale, gap in canvas pixels).
type Layout = (i32, usize, [(i32, i32, usize, i32); 4]);
const LAYOUTS: [Layout; 3] = [
    (
        16,
        5,
        [(5, 1, 1, 0), (5, 1, 1, 1), (4, 1, 1, 1), (3, 1, 1, 1)],
    ),
    (
        20,
        3,
        [(5, 2, 2, 0), (4, 2, 2, 2), (5, 1, 2, 2), (4, 1, 2, 1)],
    ),
    (
        24,
        5,
        [(5, 2, 2, 0), (5, 2, 2, 2), (3, 2, 2, 2), (5, 1, 2, 1)],
    ),
];
const MAX_CANVAS: usize = 24;
/// One bit mask per canvas row (bit x = pixel x).
type Canvas = [u32; MAX_CANVAS];

fn valid_text(text: &[u8]) -> bool {
    matches!(text, b"-" | b"...")
        || ((1..=4).contains(&text.len()) && text.iter().all(u8::is_ascii_digit))
}

/// Largest integer-scaled canvas that fits `size` (the smallest canvas on a tie): (layout, factor).
fn pick_canvas(size: usize) -> (&'static Layout, usize) {
    let mut best = (&LAYOUTS[0], 1);
    let mut covered = 0;
    for l in &LAYOUTS {
        let k = size / l.0 as usize;
        if l.0 as usize * k > covered {
            covered = l.0 as usize * k;
            best = (l, k);
        }
    }
    best
}

fn fill(c: &mut Canvas, x: i32, y: usize, w: i32, h: usize) {
    for row in &mut c[y..y + h] {
        *row |= ((1u32 << w) - 1) << x;
    }
}

/// Draws a valid text on the canvas of `layout`.
fn render_canvas(text: &[u8], layout: &Layout) -> Canvas {
    let mut c = [0u32; MAX_CANVAS];
    let &(base, top, rows) = layout;
    let dots = text == b"...";
    if dots && base != 16 {
        for x in if base == 20 { [3, 9, 15] } else { [3, 11, 19] } {
            fill(&mut c, x, top + 10, 2, 4);
        }
        return c;
    }
    let n = text.len() as i32;
    let (w, sx, sy, gap) = if dots {
        (5, 1, 1, 0)
    } else {
        rows[text.len() - 1]
    };
    let left = (base - (n * w * sx + (n - 1) * gap)) / 2;
    for (i, &ch) in text.iter().enumerate() {
        let glyph: &[&str; 7] = match ch {
            b'-' => &DASH,
            b'.' => &GLYPHS[10],
            _ if w == 5 => &GLYPHS[(ch - b'0') as usize],
            _ if w == 4 => &NARROW[(ch - b'0') as usize],
            _ => &COMPACT[(ch - b'0') as usize],
        };
        let x0 = left + i as i32 * (w * sx + gap);
        for (y, row) in glyph.iter().enumerate() {
            for (x, &bit) in row.as_bytes().iter().enumerate() {
                if bit == b'1' {
                    fill(&mut c, x0 + x as i32 * sx, top + y * sy, sx, sy);
                }
            }
        }
    }
    c
}

const MIN_SIZE: usize = 16;
const MAX_SIZE: usize = 64;
const DIB_MAX: usize = 40 + MAX_SIZE * MAX_SIZE * 4 + 8 * MAX_SIZE;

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
    GetSystemMetricsForDpi(SM_CXSMICON, dpi).clamp(MIN_SIZE as i32, MAX_SIZE as i32)
}

/// Writes the icon resource (BITMAPINFOHEADER + BGRA bottom-up + 1-bit AND mask) into a zeroed buffer
/// and returns its length; `None` for an invalid text or size.
fn encode_dib(buf: &mut [u8; DIB_MAX], text: &[u8], size: usize, light: bool) -> Option<usize> {
    if !valid_text(text) || !(MIN_SIZE..=MAX_SIZE).contains(&size) {
        return None;
    }
    let (layout, k) = pick_canvas(size);
    let canvas = render_canvas(text, layout);
    let used = layout.0 as usize * k;
    let offset = (size - used) / 2;
    let on = |y: usize, x: usize| {
        let (i, j) = (x.wrapping_sub(offset), y.wrapping_sub(offset));
        i < used && j < used && (canvas[j / k] >> (i / k)) & 1 != 0
    };
    let fg = if light { FG_LIGHT } else { FG_DARK };
    let mask_stride = size.div_ceil(32) * 4;
    let image_bytes = size * size * 4 + mask_stride * size;
    buf[0..4].copy_from_slice(&40i32.to_le_bytes());
    buf[4..8].copy_from_slice(&(size as i32).to_le_bytes());
    buf[8..12].copy_from_slice(&(size as i32 * 2).to_le_bytes());
    buf[12..14].copy_from_slice(&1u16.to_le_bytes());
    buf[14..16].copy_from_slice(&32u16.to_le_bytes());
    buf[20..24].copy_from_slice(&(image_bytes as i32).to_le_bytes());
    let mut p = 40;
    for y in (0..size).rev() {
        for x in 0..size {
            if on(y, x) {
                buf[p..p + 4].copy_from_slice(&fg.to_le_bytes());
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
    Some(40 + image_bytes)
}

/// Builds the HICON from an in-memory DIB; null for an invalid text or size.
pub unsafe fn make_icon(size: i32, text: &[u8], light: bool) -> HICON {
    let mut buf = [0u8; DIB_MAX];
    let Some(total) = encode_dib(&mut buf, text, size as usize, light) else {
        return null_mut();
    };
    CreateIconFromResourceEx(buf.as_ptr(), total as u32, 1, 0x0003_0000, size, size, 0)
}

/// Second tooltip line: what feeds the speed (the description line of the .NET tooltip).
pub enum Source<'a> {
    /// Nothing sampled yet.
    Unknown,
    /// The only included adapter's description.
    Adapter(&'a [u16]),
    Count(usize),
    ReadFailed,
}

/// UTF-16 units that fit in szTip besides the terminator.
const TIP_MAX: usize = 127;

fn put(tip: &mut [u16; 128], n: &mut usize, ascii: &[u8]) {
    for &c in ascii {
        if *n < TIP_MAX {
            tip[*n] = c as u16;
            *n += 1;
        }
    }
}

fn put_number(tip: &mut [u16; 128], n: &mut usize, mut v: u64) {
    let mut d = [0u8; 20];
    let mut k = d.len();
    loop {
        k -= 1;
        d[k] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    put(tip, n, &d[k..]);
}

/// Fills szTip without allocating: the "Download: ..." line plus the source line.
pub fn write_tip(
    tip: &mut [u16; 128],
    measuring: bool,
    available: bool,
    value: u32,
    source: Source,
) {
    tip.fill(0);
    let mut n = 0;
    put(tip, &mut n, b"Download: ");
    if !available {
        put(tip, &mut n, b"unavailable");
    } else if measuring {
        put(tip, &mut n, b"measuring...");
    } else {
        put_number(tip, &mut n, value as u64);
        put(tip, &mut n, b" Mbps");
    }
    match source {
        Source::Unknown => {}
        Source::Adapter(desc) => {
            put(tip, &mut n, b"\n");
            let mut take = desc.len().min(TIP_MAX - n);
            // Never cut a surrogate pair in half.
            if take > 0 && take < desc.len() && (0xD800..0xDC00).contains(&desc[take - 1]) {
                take -= 1;
            }
            tip[n..n + take].copy_from_slice(&desc[..take]);
        }
        Source::Count(0) => put(tip, &mut n, b"\nNo included adapter"),
        Source::Count(count) => {
            put(tip, &mut n, b"\n");
            put_number(tip, &mut n, count as u64);
            put(tip, &mut n, b" included adapters");
        }
        Source::ReadFailed => put(tip, &mut n, b"\nNetwork statistics unavailable"),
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

    fn at16(text: &[u8]) -> Canvas {
        render_canvas(text, &LAYOUTS[0])
    }

    #[test]
    fn single_digit_is_centered_in_5x7_font() {
        let rows = at16(b"1");
        assert!(rows[..5].iter().chain(&rows[12..]).all(|&r| r == 0));
        assert_eq!(rows[5], 1 << 7);
        assert_eq!(rows[11], 0b01110 << 5);
    }

    #[test]
    fn three_digits_use_4x7_glyphs_with_a_gap() {
        let rows = at16(b"888");
        assert_eq!(
            rows[5..12],
            [0x318C, 0x4A52, 0x4A52, 0x318C, 0x4A52, 0x4A52, 0x318C]
        );
        assert!(rows[..5].iter().chain(&rows[12..]).all(|&r| r == 0));
    }

    #[test]
    fn four_digits_use_compact_3x7_glyphs() {
        let rows = at16(b"8888");
        assert_eq!(rows[5], 0x7777);
        assert_eq!(rows[6], 0b0101_0101_0101_0101);
        assert!(rows[..5].iter().chain(&rows[12..]).all(|&r| r == 0));
    }

    #[test]
    fn dash_and_dots() {
        assert_eq!(at16(b"-")[8], 0b11111 << 5);
        let dots = at16(b"...");
        let dot_row = (1 << 2) | (1 << 7) | (1 << 12);
        assert_eq!(dots[9], 0);
        assert_eq!((dots[10], dots[11], dots[12]), (dot_row, dot_row, 0));
        for (layout, xs) in [(&LAYOUTS[1], [3, 9, 15]), (&LAYOUTS[2], [3, 11, 19])] {
            let c = render_canvas(b"...", layout);
            let row = xs.iter().fold(0u32, |a, x| a | 0b11 << x);
            let top = layout.1;
            for (y, &r) in c.iter().enumerate() {
                let lit = (top + 10..top + 14).contains(&y);
                assert_eq!(r, if lit { row } else { 0 }, "{} row {y}", layout.0);
            }
        }
    }

    #[test]
    fn canvas_and_factor_per_size() {
        for (size, want) in [
            (16, (16, 1)),
            (17, (16, 1)),
            (19, (16, 1)),
            (20, (20, 1)),
            (24, (24, 1)),
            (28, (24, 1)),
            (32, (16, 2)),
            (36, (16, 2)),
            (40, (20, 2)),
            (48, (16, 3)),
            (64, (16, 4)),
        ] {
            let (l, k) = pick_canvas(size);
            assert_eq!((l.0, k), want, "{size}");
        }
    }

    #[test]
    fn gap_columns_between_digits_are_empty() {
        for layout in &LAYOUTS {
            for n in 2..=4usize {
                let (w, sx, _, gap) = layout.2[n - 1];
                assert!(gap >= 1);
                let left = (layout.0 - (n as i32 * w * sx + (n as i32 - 1) * gap)) / 2;
                for d in b'0'..=b'9' {
                    let c = render_canvas(&[d; 4][..n], layout);
                    for i in 1..n as i32 {
                        let from = left + i * (w * sx + gap) - gap;
                        let mask = ((1u32 << gap) - 1) << from;
                        assert!(c.iter().all(|r| r & mask == 0), "{} x{n} {d}", layout.0);
                    }
                }
            }
        }
    }

    #[test]
    fn every_size_renders_every_valid_text_in_bounds() {
        // Rows outside the canvas and bits beyond it would be drawing out of bounds.
        for layout in &LAYOUTS {
            let check = |t: &[u8]| {
                let c = render_canvas(t, layout);
                assert!(c.iter().all(|r| r >> layout.0 == 0), "{t:?}");
                assert!(c[layout.0 as usize..].iter().all(|&r| r == 0), "{t:?}");
            };
            for v in 0..=9999 {
                let (t, n) = format_text(v, true, false);
                check(&t[..n]);
            }
            check(b"...");
            check(b"-");
        }
        for size in MIN_SIZE..=MAX_SIZE {
            let (layout, k) = pick_canvas(size);
            assert!(layout.0 as usize * k <= size);
            for t in [&b"..."[..], b"-", b"7", b"46", b"403", b"8888"] {
                let mut buf = [0u8; DIB_MAX];
                assert!(encode_dib(&mut buf, t, size, true).is_some());
            }
        }
    }

    #[test]
    fn invalid_input_is_rejected() {
        let mut buf = [0u8; DIB_MAX];
        for t in [
            &b""[..],
            b".",
            b"..",
            b"....",
            b"--",
            b"-.",
            b"12345",
            b"1.",
            b"a",
        ] {
            assert!(encode_dib(&mut buf, t, 16, false).is_none(), "{t:?}");
        }
        assert!(encode_dib(&mut buf, b"1", 15, false).is_none());
        assert!(encode_dib(&mut buf, b"1", 65, false).is_none());
    }

    /// SHA-256 of the .NET ICO file: a 22-byte header followed by exactly this DIB.
    fn ico_hash(text: &str, size: usize, light: bool) -> String {
        let mut buf = [0u8; DIB_MAX];
        let n = encode_dib(&mut buf, text.as_bytes(), size, light).unwrap();
        let s = size as u8;
        let mut ico = vec![0, 0, 1, 0, 1, 0, s, s, 0, 0, 1, 0, 32, 0];
        ico.extend((n as u32).to_le_bytes());
        ico.extend(22u32.to_le_bytes());
        ico.extend(&buf[..n]);
        crate::sha256::hex(&ico)
    }

    #[test]
    fn encoded_icons_match_the_shared_golden_hashes() {
        // Shared with the .NET renderer. 403@16, 88@20 and 999@24 were re-captured for the 4x7
        // three-digit font and the even-stroke 20/24 px layouts.
        #[rustfmt::skip]
        let dark = [
            ("0", 16, "8B5479FA26940DC4EB607A4E66EADE788EB01DD6783EBEFFB8B0D219B7C7D9DE"),
            ("46", 16, "589E4BFE4A892F13615B8AAB64D1A590C2D20754307EC8E7A7BE136D2208A9C6"),
            ("9999", 16, "244D2561967468191D96A85B6D9351ED3B451154C8ECB399229890A3B8CE0016"),
            ("...", 16, "976FFC2FBF4E74591C12C2F60129E445BF154FA2F45E21E8AB3F1BE57968C1BC"),
            ("-", 16, "50288D5765296F994537906E448CFCA07B1B49316236D3281D77D2496FE288CB"),
            ("8888", 32, "24302F57B23B92D55B4CB25C621F8C84E498EB6173F5F3A2FAE29C1F92356B8F"),
            ("46", 48, "CD821327B0B24574B25ECD4F67EA285B9F42BCAA2779E628C0C1ED5CCCC6E910"),
            ("46", 64, "2395CCF91F07936EC6204E98C140A6A18D5257CF8632EBB5252C92E8BB6D8D68"),
            ("403", 16, "64E44E620FBE4D84D4B4BFF85FC476FF5794CEDEA6A323D77169485E542EEB1A"),
            ("88", 20, "1204D7150A1B2A3D4964011A11FA85CBD2D696E60BB2643EF9614D82E454F8D2"),
            ("999", 24, "A1585E6845AB79D6E4B0232D84315EAE6030EA8F5A5822D9F3DB4E60F8F89262"),
            ("999", 20, "555DAFD151136A88A8B3D15E8720DCA66EF50F5EA8D237FE27C4B8532ADBD0F7"),
            ("...", 20, "8CFF4377953D78EFA94293C32CD01DE5A8589CCB92EADBB60F5A6A0BA16F7626"),
            ("...", 24, "7E4C61B837BE2B8E34DFEEF853EBDD8DCF1C3DA6A0A66FDF4A46336A7D222826"),
            ("8888", 20, "426DB9C3F2C64905846A27A50D103859242DED8B6F0E1F4482E5EE30AEC51C74"),
            ("8888", 24, "A5E64FFD11D9E868D080CC3CCC3A79C543A0EF822F5F08BFDF779A4E8983F968"),
        ];
        #[rustfmt::skip]
        let light = [
            ("46", 16, "D5A24327132F943753A1F929BE728BFB909BBF1658DCB628ED8BF4F0541BDC88"),
            ("403", 16, "C75FE15A082B96939E75C820292D3FC9E39E1B5A76FCFD81442526F88624B847"),
            ("9999", 16, "CEC10401BA9B295C057496D9A49401DDBC490401676EBDA6717E4AB3B23EE814"),
            ("88", 20, "99C14604990D723153E69241BF6CB3F69EF08D4618E87F522837F6587609A197"),
            ("999", 20, "DFFE2520186ACB49DAE73660182A96C5C1BCC84BBE3995958EFA7F7EDA4C3E92"),
            ("999", 24, "109DD5E98A7DBD1BE9EF0650A51B582C0DDE753277AC465D876CC8A7ADC9C56A"),
            ("8888", 32, "D63A2E7A33443B09BEAFA8DF67621FCE34502A03363EBB6A2A976C009FD3BC98"),
        ];
        for (set, is_light) in [(&dark[..], false), (&light[..], true)] {
            for &(t, size, want) in set {
                assert_eq!(
                    ico_hash(t, size, is_light),
                    want,
                    "{t}@{size} light={is_light}"
                );
            }
        }
    }

    #[test]
    fn real_icons_can_be_built_in_both_colours() {
        for size in [16, 20, 24, 28, 32, 40, 48, 64] {
            for light in [false, true] {
                unsafe {
                    let icon = make_icon(size, b"888", light);
                    assert!(!icon.is_null(), "{size}");
                    DestroyIcon(icon);
                }
            }
        }
    }

    fn tip_string(tip: &[u16; 128]) -> String {
        let n = tip.iter().position(|&c| c == 0).unwrap();
        String::from_utf16(&tip[..n]).unwrap()
    }

    fn tip(measuring: bool, available: bool, value: u32, source: Source) -> String {
        let mut tip = [0xFFFFu16; 128];
        write_tip(&mut tip, measuring, available, value, source);
        tip_string(&tip)
    }

    #[test]
    fn tip_text() {
        let plain = |m, a, v| tip(m, a, v, Source::Unknown);
        assert_eq!(plain(false, false, 0), "Download: unavailable");
        assert_eq!(plain(true, true, 0), "Download: measuring...");
        assert_eq!(plain(false, true, 9999), "Download: 9999 Mbps");
        assert_eq!(plain(false, true, 12_000), "Download: 12000 Mbps");
        assert_eq!(plain(false, true, u32::MAX), "Download: 4294967295 Mbps");
        assert_eq!(plain(false, true, 0), "Download: 0 Mbps");
    }

    #[test]
    fn tip_names_the_source_on_a_second_line() {
        let desc: Vec<u16> = "Intel Wi-Fi 6".encode_utf16().collect();
        assert_eq!(
            tip(false, true, 5, Source::Adapter(&desc)),
            "Download: 5 Mbps\nIntel Wi-Fi 6"
        );
        assert_eq!(
            tip(true, true, 0, Source::Count(2)),
            "Download: measuring...\n2 included adapters"
        );
        assert_eq!(
            tip(false, false, 0, Source::Count(0)),
            "Download: unavailable\nNo included adapter"
        );
        assert_eq!(
            tip(false, false, 0, Source::ReadFailed),
            "Download: unavailable\nNetwork statistics unavailable"
        );
    }

    #[test]
    fn a_long_description_is_cut_to_fit_without_splitting_a_surrogate_pair() {
        let long = vec![b'x' as u16; 300];
        let s = tip(false, true, 5, Source::Adapter(&long));
        assert_eq!(s.encode_utf16().count(), 127);
        // "Download: 5 Mbps\n" is 17 units; place a pair across the 127th unit.
        let mut pair = vec![b'x' as u16; 109];
        pair.extend("\u{1F600}tail".encode_utf16());
        let s = tip(false, true, 5, Source::Adapter(&pair));
        assert_eq!(s.encode_utf16().count(), 126);
        assert!(s.ends_with('x'));
    }

    // Sizes with a margin: the canvas is enlarged by a whole factor and centred, so the icon equals the
    // margin-free icon of the covered size, shifted by the (expected, spelled out) offset.
    #[test]
    fn a_size_with_a_margin_centres_the_enlarged_canvas() {
        let pixels = |size: usize| -> Vec<bool> {
            let mut buf = [0u8; DIB_MAX];
            assert!(encode_dib(&mut buf, b"8888", size, false).is_some());
            let stride = size.div_ceil(32) * 4;
            let mut out = Vec::new();
            for y in 0..size {
                let row = size - 1 - y;
                for x in 0..size {
                    let colour = 40 + (row * size + x) * 4;
                    let lit = buf[colour + 3] != 0;
                    let mask = 40 + size * size * 4 + row * stride + x / 8;
                    assert_eq!(buf[mask] & (0x80 >> (x % 8)) == 0, lit, "{size} {x},{y}");
                    out.push(lit);
                }
            }
            out
        };
        for (size, used, offset) in [
            (17, 16, 0),
            (19, 16, 1),
            (23, 20, 1),
            (28, 24, 2),
            (36, 32, 2),
            (63, 60, 1),
        ] {
            let (big, small) = (pixels(size), pixels(used));
            assert!(small.contains(&true));
            for y in 0..size {
                for x in 0..size {
                    let inside = (offset..offset + used).contains(&x)
                        && (offset..offset + used).contains(&y);
                    let want = inside && small[(y - offset) * used + x - offset];
                    assert_eq!(big[y * size + x], want, "{size} {x},{y}");
                }
            }
        }
    }
}
