#![windows_subsystem = "windows"]

macro_rules! w {
    ($s:literal) => {{
        const N: usize = $s.len() + 1;
        const fn conv() -> [u16; N] {
            let b = $s.as_bytes();
            let mut o = [0u16; N];
            let mut i = 0;
            while i < b.len() {
                o[i] = b[i] as u16;
                i += 1;
            }
            o
        }
        static W: [u16; N] = conv();
        &W
    }};
}

use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut, read_unaligned};
use std::io::Write;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const TIMER_ID: usize = 1;
const ROWS: usize = 8;
const STRIDE: usize = 1352;
const GUID_OFF: usize = 12;
const ALIAS_OFF: usize = 28;
const DESC_OFF: usize = 542;
const TYPE_OFF: usize = 1128;
const STATUS_OFF: usize = 1156;
const INOCTETS_OFF: usize = 1208;
const FG: u32 = 0xFFFFD237;

const MARKERS: [&[u8]; 15] = [
    b"virtual",
    b"wan miniport",
    b"wfp",
    b"filter",
    b"qos packet scheduler",
    b"network monitor",
    b"wi-fi direct",
    b"loopback",
    b"bluetooth",
    b"kernel debug",
    b"vmware",
    b"virtualbox",
    b"hyper-v",
    b"tap-windows",
    b"wireguard",
];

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

struct State {
    hwnd: HWND,
    icon: HICON,
    taskbar_created: u32,
    prev: Vec<([u8; 16], u64)>,
    scratch: Vec<([u8; 16], u64)>,
    ts: f64,
    has_ts: bool,
    qpf: f64,
    text: [u8; 4],
    text_len: usize,
    tip: [u16; 128],
    log: Option<String>,
    started: bool,
    registered: bool,
}

static mut STATE: State = State {
    hwnd: null_mut(),
    icon: null_mut(),
    taskbar_created: 0,
    prev: Vec::new(),
    scratch: Vec::new(),
    ts: 0.0,
    has_ts: false,
    qpf: 1.0,
    text: [0; 4],
    text_len: 0,
    tip: [0; 128],
    log: None,
    started: false,
    registered: false,
};

fn state() -> &'static mut State {
    // Single UI thread owns the state (window procedure and message loop run on it).
    unsafe { &mut *std::ptr::addr_of_mut!(STATE) }
}

fn now_secs(s: &State) -> f64 {
    let mut c = 0i64;
    unsafe { QueryPerformanceCounter(&mut c) };
    c as f64 / s.qpf
}

// Renders the 16x16 logical bitmap as one u16 bit mask per row (bit x = pixel x).
fn render_logical(text: &[u8]) -> [u16; 16] {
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

unsafe fn icon_size(s: &State) -> i32 {
    let tray = FindWindowW(w!("Shell_TrayWnd").as_ptr(), null());
    let mut dpi = if tray.is_null() {
        0
    } else {
        GetDpiForWindow(tray)
    };
    if dpi == 0 {
        dpi = GetDpiForWindow(s.hwnd);
    }
    if dpi == 0 {
        dpi = 96;
    }
    GetSystemMetricsForDpi(SM_CXSMICON, dpi).clamp(16, 64)
}

// Builds the HICON from an in-memory DIB (BITMAPINFOHEADER + BGRA bottom-up + 1-bit AND mask).
unsafe fn make_icon(s: &State, text: &[u8]) -> HICON {
    let size = icon_size(s) as usize;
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
fn write_tip(tip: &mut [u16; 128], text: &[u8], measuring: bool, available: bool, value: u32) {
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
        let _ = text;
        let mut d = [0u8; 5];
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

unsafe fn contains_marker(hay: &[u16; 520], len: usize) -> bool {
    for m in MARKERS {
        if m.len() > len {
            continue;
        }
        'outer: for i in 0..=(len - m.len()) {
            for (j, &mc) in m.iter().enumerate() {
                let c = hay[i + j];
                let lc = if (b'A' as u16..=b'Z' as u16).contains(&c) {
                    c + 32
                } else {
                    c
                };
                if lc != mc as u16 {
                    continue 'outer;
                }
            }
            return true;
        }
    }
    false
}

unsafe fn wide_len(p: *const u8, max: usize) -> usize {
    let mut n = 0;
    while n < max && read_unaligned((p as *const u16).add(n)) != 0 {
        n += 1;
    }
    n
}

unsafe fn is_virtual(row: *const u8) -> bool {
    let mut hay = [0u16; 520];
    let a = row.add(ALIAS_OFF);
    let d = row.add(DESC_OFF);
    let al = wide_len(a, 256);
    let dl = wide_len(d, 256);
    for (i, slot) in hay.iter_mut().enumerate().take(al) {
        *slot = read_unaligned((a as *const u16).add(i));
    }
    hay[al] = b' ' as u16;
    for (i, slot) in hay[al + 1..].iter_mut().enumerate().take(dl) {
        *slot = read_unaligned((d as *const u16).add(i));
    }
    contains_marker(&hay, al + 1 + dl)
}

unsafe fn nid(s: &State) -> NOTIFYICONDATAW {
    let mut n: NOTIFYICONDATAW = zeroed();
    n.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = s.hwnd;
    n.uID = 1;
    n
}

unsafe fn add_icon(s: &State, icon: HICON, tip: [u16; 128]) -> bool {
    let mut n = nid(s);
    n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    n.uCallbackMessage = WM_TRAY;
    n.hIcon = icon;
    n.szTip = tip;
    Shell_NotifyIconW(NIM_ADD, &n) != 0
}

unsafe fn tray_add(s: &mut State) {
    s.registered = add_icon(s, s.icon, s.tip);
}

unsafe fn tick(s: &mut State) {
    let now = now_secs(s);
    let mut table: *mut MIB_IF_TABLE2 = null_mut();
    let mut included = 0usize;
    let mut bytes = 0f64;
    let mut comparable = false;
    let elapsed = if s.has_ts { now - s.ts } else { 0.0 };
    let in_window = elapsed > 0.0 && elapsed <= 10.0;
    if GetIfTable2(&mut table) == 0 && !table.is_null() {
        let base = table as *const u8;
        let n = read_unaligned(base as *const u32) as usize;
        for i in 0..n {
            let row = base.add(ROWS + i * STRIDE);
            let status = read_unaligned(row.add(STATUS_OFF) as *const i32);
            let typ = read_unaligned(row.add(TYPE_OFF) as *const u32);
            if status != 1 || !matches!(typ, 6 | 62 | 117 | 71) || is_virtual(row) {
                continue;
            }
            included += 1;
            let guid: [u8; 16] = read_unaligned(row.add(GUID_OFF) as *const [u8; 16]);
            let v = read_unaligned(row.add(INOCTETS_OFF) as *const u64);
            if in_window {
                if let Some(&(_, before)) = s.prev.iter().find(|(g, _)| *g == guid) {
                    if v >= before {
                        bytes += (v - before) as f64;
                        comparable = true;
                    }
                }
            }
            s.scratch.push((guid, v));
        }
        FreeMibTable(table as *const _);
    }
    core::mem::swap(&mut s.prev, &mut s.scratch);
    s.scratch.clear();
    s.ts = now;
    s.has_ts = true;

    let available = included > 0;
    let measuring = available && !comparable;
    let speed = if comparable {
        bytes / elapsed * 8.0 / 1_000_000.0
    } else {
        0.0
    };
    let value = (speed.min(9999.0) + 0.5) as u32;
    let mut text = [0u8; 4];

    let len = if !available {
        text[0] = b'-';
        1
    } else if measuring {
        text[..3].copy_from_slice(b"...");
        3
    } else {
        let mut d = [0u8; 4];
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
        for i in 0..k {
            text[i] = d[k - 1 - i];
        }
        k
    };
    if let Some(path) = &s.log {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let unix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let _ = writeln!(
                f,
                "{:.3}\tadapters={}\tMbps={:.4}\ttext={}",
                unix,
                included,
                speed,
                core::str::from_utf8(&text[..len]).unwrap_or("?")
            );
        }
    }

    let mut tip = [0u16; 128];
    write_tip(&mut tip, &text[..len], measuring, available, value);
    let text_changed = len != s.text_len || text[..len] != s.text[..len];
    let tip_changed = tip != s.tip;
    if !text_changed && !tip_changed && s.registered {
        return;
    }
    // State is committed only after the shell accepted the update, so a failed
    // NIM_MODIFY/NIM_ADD is retried on the next tick instead of being cached as shown.
    let mut n = nid(s);
    let mut new_icon: HICON = null_mut();
    if text_changed {
        new_icon = make_icon(s, &text[..len]);
        if !new_icon.is_null() {
            n.uFlags |= NIF_ICON;
            n.hIcon = new_icon;
        }
    }
    if tip_changed {
        n.uFlags |= NIF_TIP;
        n.szTip = tip;
    }
    let shown_icon = if new_icon.is_null() { s.icon } else { new_icon };
    let ok = if s.registered && n.uFlags != 0 {
        Shell_NotifyIconW(NIM_MODIFY, &n) != 0
    } else {
        false
    };
    let ok = ok || add_icon(s, shown_icon, tip);
    s.registered = ok;
    if !ok {
        if !new_icon.is_null() {
            DestroyIcon(new_icon);
        }
        return;
    }
    if !new_icon.is_null() {
        if !s.icon.is_null() {
            DestroyIcon(s.icon);
        }
        s.icon = new_icon;
        s.text = text;
        s.text_len = len;
    }
    s.tip = tip;
}

// Takes the window handle by value: no reference to STATE may live across TrackPopupMenu,
// which re-enters wndproc (WM_ENTERMENULOOP, WM_TIMER).
unsafe fn show_menu(hwnd: HWND) {
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, 1, w!("Exit").as_ptr());
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    if cmd == 1 {
        DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let s = state();
    if s.started && msg == s.taskbar_created {
        tray_add(s);
        return 0;
    }
    match msg {
        WM_TIMER if wp == TIMER_ID => {
            tick(s);
            0
        }
        WM_TRAY => {
            let m = (lp & 0xFFFF) as u32;
            if m == WM_RBUTTONUP || m == WM_CONTEXTMENU {
                show_menu(s.hwnd);
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_ID);
            let n = nid(s);
            Shell_NotifyIconW(NIM_DELETE, &n);
            if !s.icon.is_null() {
                DestroyIcon(s.icon);
                s.icon = null_mut();
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    unsafe {
        let args: Vec<String> = std::env::args().collect();
        let s = state();
        if let Some(i) = args.iter().position(|a| a == "--log") {
            s.log = args.get(i + 1).cloned();
        }
        let m = CreateMutexW(
            null(),
            0,
            w!("Local\\NetworkDownloadTrayRustProto").as_ptr(),
        );
        if m.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        SetProcessDpiAwarenessContext(-4isize as _);
        let mut f = 0i64;
        QueryPerformanceFrequency(&mut f);
        s.qpf = f as f64;
        s.taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated").as_ptr());
        let hinst = GetModuleHandleW(null());
        let mut wc: WNDCLASSEXW = zeroed();
        wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = hinst;
        wc.lpszClassName = w!("NdtRustTrayWnd").as_ptr();
        RegisterClassExW(&wc);
        s.hwnd = CreateWindowExW(
            0,
            wc.lpszClassName,
            null(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if s.hwnd.is_null() {
            return;
        }
        let init = *b"...\0";
        s.text[..3].copy_from_slice(&init[..3]);
        s.text_len = 3;
        write_tip(&mut s.tip, b"...", true, true, 0);
        s.icon = make_icon(s, b"...");
        s.started = true;
        tray_add(s);
        SetTimer(s.hwnd, TIMER_ID, 1000, None);
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
