#![cfg_attr(not(test), windows_subsystem = "windows")]

// Const UTF-8 to UTF-16: returns the unit count; fills `out` unless it is empty (counting pass).
const fn utf16_walk(s: &str, out: &mut [u16]) -> usize {
    let b = s.as_bytes();
    let (mut i, mut n) = (0, 0);
    while i < b.len() {
        let c = b[i] as u32;
        let (cp, len) = if c < 0x80 {
            (c, 1)
        } else if c < 0xE0 {
            (((c & 0x1F) << 6) | (b[i + 1] as u32 & 0x3F), 2)
        } else if c < 0xF0 {
            (
                ((c & 0x0F) << 12) | ((b[i + 1] as u32 & 0x3F) << 6) | (b[i + 2] as u32 & 0x3F),
                3,
            )
        } else {
            (
                ((c & 0x07) << 18)
                    | ((b[i + 1] as u32 & 0x3F) << 12)
                    | ((b[i + 2] as u32 & 0x3F) << 6)
                    | (b[i + 3] as u32 & 0x3F),
                4,
            )
        };
        i += len;
        if cp >= 0x10000 {
            let v = cp - 0x10000;
            if !out.is_empty() {
                out[n] = 0xD800 + (v >> 10) as u16;
                out[n + 1] = 0xDC00 + (v & 0x3FF) as u16;
            }
            n += 2;
        } else {
            if !out.is_empty() {
                out[n] = cp as u16;
            }
            n += 1;
        }
    }
    n
}

macro_rules! w {
    ($s:literal) => {{
        const N: usize = crate::utf16_walk($s, &mut []) + 1;
        const fn conv() -> [u16; N] {
            let mut o = [0u16; N];
            crate::utf16_walk($s, &mut o);
            o
        }
        static W: [u16; N] = conv();
        &W
    }};
}

mod adapters;
#[cfg(test)]
mod alloc_count;
mod applog;
mod dark;
mod layout;
mod model;
mod provider;
mod render;
mod settings;
#[cfg(test)]
mod sha256;
mod skin;
mod startup;
#[cfg(test)]
mod test_support;
mod theme;
mod tracker;
mod tray;
mod window;

#[cfg(test)]
#[global_allocator]
static ALLOC: alloc_count::Counting = alloc_count::Counting;

use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut};
use render::{make_icon, write_tip, Source};
use tray::{
    nid, refresh_icon, refresh_theme, tick, tray_add, tray_event, State, TrayEvent, WM_TRAY,
};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Performance::QueryPerformanceFrequency;
use windows_sys::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, Sleep};
use windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const TIMER_ID: usize = 1;
// WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK
const WTS_CONNECT: [usize; 2] = [1, 3];
const WTS_DISCONNECT: [usize; 2] = [2, 4];
const WTS_LOCK: usize = 7;
const WTS_UNLOCK: usize = 8;
const PBT_RESUME: [usize; 3] = [6, 7, 0x12];

static mut STATE: State = State::new();

fn state() -> &'static mut State {
    // Single UI thread owns the state (window procedure and message loop run on it).
    unsafe { &mut *std::ptr::addr_of_mut!(STATE) }
}

// Takes the window handle by value: no reference to STATE may live across TrackPopupMenu,
// which re-enters wndproc (WM_ENTERMENULOOP, WM_TIMER).
unsafe fn show_menu(hwnd: HWND, anchor: Option<(i32, i32)>) {
    let mut pt: POINT = zeroed();
    match anchor {
        Some((x, y)) => pt = POINT { x, y },
        None => {
            GetCursorPos(&mut pt);
        }
    }
    SetForegroundWindow(hwnd);
    dark::prepare_menus(theme::window_dark());
    let menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, 1, w!("Open").as_ptr());
    AppendMenuW(menu, MF_STRING, 2, w!("Exit").as_ptr());
    SetMenuDefaultItem(menu, 1, 0);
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
    // Dismissed with Esc (a click elsewhere moves the foreground): give the keyboard back to the tray.
    if cmd == 0 && GetForegroundWindow() == hwnd {
        let n = nid(state());
        Shell_NotifyIconW(NIM_SETFOCUS, &n);
    }
    match cmd {
        1 => window::show(),
        2 => {
            window::destroy();
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}

// (Re)starts the 1 s timer and takes the first (measuring) sample right away, like .NET Resume.
unsafe fn sample_now(hwnd: HWND) {
    SetTimer(hwnd, TIMER_ID, 1000, None);
    tick(state());
    window::on_tick();
}

/// What the tray window does with the 1 s timer after a session or power message.
#[derive(Debug, PartialEq, Eq)]
enum Timer {
    Keep,
    Stop,
    Restart,
}

/// `WM_WTSSESSION_CHANGE` with the event in `wp`.
fn session_change(s: &mut State, wp: WPARAM) -> Timer {
    if WTS_DISCONNECT.contains(&wp) {
        s.disconnect();
        Timer::Stop
    } else if wp == WTS_LOCK {
        s.lock();
        Timer::Stop
    } else if WTS_CONNECT.contains(&wp) && s.connect() || wp == WTS_UNLOCK && s.unlock() {
        Timer::Restart
    } else {
        Timer::Keep
    }
}

/// `WM_POWERBROADCAST` with the event in `wp`.
fn power_event(s: &mut State, wp: WPARAM) -> Timer {
    if wp == PBT_APMSUSPEND as usize {
        s.suspend();
        Timer::Keep
    } else if PBT_RESUME.contains(&wp) && s.resume() {
        Timer::Restart
    } else {
        Timer::Keep
    }
}

unsafe fn apply_timer(hwnd: HWND, timer: Timer) {
    match timer {
        Timer::Keep => {}
        Timer::Stop => {
            KillTimer(hwnd, TIMER_ID);
        }
        Timer::Restart => sample_now(hwnd),
    }
}

// No `&mut State` is bound across calls here: window code (CreateWindow, MessageBox, TrackPopupMenu...)
// re-enters this procedure, so each arm re-fetches the state in a short scope.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (started, taskbar_created, show_msg) = {
        let s = state();
        (s.started, s.taskbar_created, s.show_msg)
    };
    if started && msg == taskbar_created {
        state().light = theme::system_uses_light();
        tray_add(state());
        refresh_icon(state());
        return 0;
    }
    if started && msg == show_msg {
        window::show();
        return 0;
    }
    match msg {
        WM_TIMER if wp == TIMER_ID => {
            if state().paused() {
                return 0;
            }
            tick(state());
            window::on_tick();
            0
        }
        WM_WTSSESSION_CHANGE => {
            let timer = session_change(state(), wp);
            apply_timer(hwnd, timer);
            0
        }
        WM_POWERBROADCAST => {
            let timer = power_event(state(), wp);
            apply_timer(hwnd, timer);
            1
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            refresh_icon(state());
            0
        }
        // Broadcast to top-level windows (this hidden one is) when the theme or a setting changes.
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            refresh_theme(state());
            0
        }
        WM_TRAY => {
            match tray_event(wp, lp) {
                TrayEvent::Menu(anchor) => show_menu(hwnd, anchor),
                TrayEvent::Open => window::show(),
                TrayEvent::Ignore => {}
            }
            0
        }
        WM_DESTROY => {
            WTSUnRegisterSessionNotification(hwnd);
            adapters::unwatch_changes();
            KillTimer(hwnd, TIMER_ID);
            let (n, icon) = {
                let s = state();
                (nid(s), core::mem::replace(&mut s.icon, null_mut()))
            };
            Shell_NotifyIconW(NIM_DELETE, &n);
            if !icon.is_null() {
                DestroyIcon(icon);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Value of the hidden `--log <file>` flag.
fn log_path(args: impl Iterator<Item = String>) -> Option<String> {
    let mut args = args.skip_while(|a| a != "--log");
    args.next()?;
    args.next()
}

/// Process owning `hwnd` (0 if there is none).
unsafe fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    pid
}

/// Creates the single-instance mutex, which stays open for the life of the process. `Some(true)` for the
/// first instance, `None` when the mutex cannot be created at all.
unsafe fn claim_instance(name: *const u16) -> Option<bool> {
    if CreateMutexW(null(), 0, name).is_null() {
        return None;
    }
    Some(GetLastError() != ERROR_ALREADY_EXISTS)
}

/// Second launch: ask the running instance to show its window.
unsafe fn show_running_instance(class: *const u16) {
    // The first instance may still be between CreateMutexW and CreateWindowExW.
    let mut other = FindWindowW(class, null());
    for _ in 0..40 {
        if !other.is_null() {
            break;
        }
        Sleep(50);
        other = FindWindowW(class, null());
    }
    if !other.is_null() {
        // Only the process that is asked to show its window may take the foreground.
        let pid = window_pid(other);
        if pid != 0 {
            AllowSetForegroundWindow(pid);
        }
        PostMessageW(
            other,
            RegisterWindowMessageW(w!("NdtRustShowWindow").as_ptr()),
            0,
            0,
        );
    }
}

fn opens_window_at_start(settings: &settings::Settings) -> bool {
    !settings.start_minimized_to_tray
}

fn main() {
    unsafe {
        // Must precede the first (delay-loaded) WTS call: run-time DLL loads search System32 only.
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        let sp: *mut State = state();
        (*sp).log = log_path(std::env::args());
        match claim_instance(w!("Local\\NetworkDownloadTrayRustProto").as_ptr()) {
            None => return,
            Some(false) => {
                show_running_instance(w!("NdtRustTrayWnd").as_ptr());
                return;
            }
            Some(true) => {}
        }
        SetProcessDpiAwarenessContext(-4isize as _);
        let mut f = 0i64;
        QueryPerformanceFrequency(&mut f);
        (*sp).qpf = f as f64;
        (*sp).apply_settings(
            settings::SettingsService::new(settings::SettingsService::default_path()).load(),
        );
        (*sp).taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated").as_ptr());
        (*sp).show_msg = RegisterWindowMessageW(w!("NdtRustShowWindow").as_ptr());
        let hinst = GetModuleHandleW(null());
        let mut wc: WNDCLASSEXW = zeroed();
        wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = hinst;
        wc.lpszClassName = w!("NdtRustTrayWnd").as_ptr();
        RegisterClassExW(&wc);
        (*sp).hwnd = CreateWindowExW(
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
        if (*sp).hwnd.is_null() {
            applog::error("Create tray window", std::io::Error::last_os_error());
            return;
        }
        (*sp).text = *b"...\0";
        (*sp).text_len = 3;
        write_tip(&mut (*sp).tip, true, true, 0, Source::Unknown);
        (*sp).light = theme::system_uses_light();
        (*sp).icon_light = (*sp).light;
        (*sp).icon_px = render::icon_size((*sp).hwnd);
        (*sp).icon = make_icon((*sp).icon_px, b"...", (*sp).light);
        (*sp).icon_stale = (*sp).icon.is_null();
        (*sp).started = true;
        tray_add(sp);
        if WTSRegisterSessionNotification((*sp).hwnd, 0) == 0 {
            applog::error(
                "Register session notifications",
                std::io::Error::last_os_error(),
            );
        }
        adapters::watch_changes();
        // Sample before the window can show, so it never paints a state that was never measured.
        sample_now((*sp).hwnd);
        let open = opens_window_at_start(&(*sp).settings);
        if open {
            window::show();
        } else {
            window::trim_working_set();
        }
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if !window::dialog_message(&msg) {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging as win;

    #[test]
    fn foreground_grant_targets_the_window_owner() {
        unsafe {
            let h = CreateWindowExW(
                0,
                w!("STATIC").as_ptr(),
                null(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!h.is_null());
            assert_eq!(window_pid(h), std::process::id());
            DestroyWindow(h);
            assert_eq!(window_pid(null_mut()), 0);
        }
    }

    fn args(v: &[&str]) -> impl Iterator<Item = String> {
        v.iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn w_macro_encodes_utf16() {
        assert_eq!(w!("\u{b7}")[..], [0xB7, 0]);
        assert_eq!(w!("a\u{1F600}")[..], [b'a' as u16, 0xD83D, 0xDE00, 0]);
        assert_eq!(w!("")[..], [0]);
    }

    #[test]
    fn log_flag_takes_the_next_argument() {
        assert_eq!(
            log_path(args(&["x.exe", "--log", "a.log"])),
            Some("a.log".into())
        );
        assert_eq!(log_path(args(&["x.exe"])), None);
        assert_eq!(log_path(args(&["x.exe", "--log"])), None);
    }

    fn started() -> State {
        let mut s = State::new();
        s.started = true;
        s
    }

    // The event numbers come from the Windows headers, not from the constants under test.
    #[test]
    fn session_messages_stop_and_restart_the_timer() {
        let mut s = started();
        let mut send = |event: u32| {
            let timer = session_change(&mut s, event as WPARAM);
            (timer, s.locked, s.disconnected)
        };
        assert_eq!(send(win::WTS_SESSION_LOCK), (Timer::Stop, true, false));
        assert_eq!(
            send(win::WTS_SESSION_UNLOCK),
            (Timer::Restart, false, false)
        );
        for (off, on) in [
            (win::WTS_CONSOLE_DISCONNECT, win::WTS_CONSOLE_CONNECT),
            (win::WTS_REMOTE_DISCONNECT, win::WTS_REMOTE_CONNECT),
        ] {
            assert_eq!(send(off), (Timer::Stop, false, true), "{off}");
            assert_eq!(send(on), (Timer::Restart, false, false), "{on}");
        }
        send(win::WTS_SESSION_LOCK);
        send(win::WTS_CONSOLE_DISCONNECT);
        assert_eq!(send(win::WTS_CONSOLE_CONNECT), (Timer::Keep, true, false));
        send(win::WTS_REMOTE_DISCONNECT);
        assert_eq!(send(win::WTS_SESSION_UNLOCK), (Timer::Keep, false, true));
        assert_eq!(
            send(win::WTS_REMOTE_CONNECT),
            (Timer::Restart, false, false)
        );
        for other in [
            win::WTS_SESSION_LOGON,
            win::WTS_SESSION_LOGOFF,
            win::WTS_SESSION_REMOTE_CONTROL,
        ] {
            assert_eq!(send(other), (Timer::Keep, false, false), "{other}");
        }
    }

    #[test]
    fn power_messages_never_stop_the_timer() {
        let mut s = started();
        let suspend = win::PBT_APMSUSPEND as WPARAM;
        assert_eq!(power_event(&mut s, suspend), Timer::Keep);
        assert!(!s.paused(), "the wake notification is not guaranteed");
        let wakes = [
            win::PBT_APMRESUMEAUTOMATIC,
            win::PBT_APMRESUMESUSPEND,
            win::PBT_APMRESUMECRITICAL,
        ];
        for wake in wakes {
            let timer = power_event(&mut s, wake as WPARAM);
            assert_eq!(timer, Timer::Restart, "{wake}");
        }
        let other = win::PBT_APMPOWERSTATUSCHANGE as WPARAM;
        assert_eq!(power_event(&mut s, other), Timer::Keep);
        s.lock();
        for wake in wakes {
            assert_eq!(power_event(&mut s, wake as WPARAM), Timer::Keep, "{wake}");
        }
    }

    fn unique(prefix: &str) -> Vec<u16> {
        test_support::wide(&format!("{prefix}-{}", std::process::id()))
    }

    #[test]
    fn only_the_first_claim_of_the_instance_mutex_is_first() {
        // Never the name of the real app.
        let name = unique("Local\\NdtRustTest-instance");
        unsafe {
            assert_eq!(claim_instance(name.as_ptr()), Some(true));
            assert_eq!(claim_instance(name.as_ptr()), Some(false));
        }
    }

    #[test]
    fn a_second_launch_asks_the_running_window_to_show() {
        let class = unique("NdtRustTestWnd");
        unsafe {
            let mut wc: WNDCLASSEXW = zeroed();
            wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = Some(DefWindowProcW);
            wc.hInstance = GetModuleHandleW(null());
            wc.lpszClassName = class.as_ptr();
            assert_ne!(RegisterClassExW(&wc), 0);
            let h = CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                wc.hInstance,
                null(),
            );
            assert!(!h.is_null());
            show_running_instance(class.as_ptr());
            let show = RegisterWindowMessageW(w!("NdtRustShowWindow").as_ptr());
            let mut msg: MSG = zeroed();
            assert_ne!(PeekMessageW(&mut msg, h, show, show, PM_REMOVE), 0);
            DestroyWindow(h);
            UnregisterClassW(class.as_ptr(), wc.hInstance);
        }
    }

    #[test]
    fn the_window_opens_at_start_unless_minimized_to_tray() {
        let mut s = settings::Settings::new();
        assert!(opens_window_at_start(&s));
        s.start_minimized_to_tray = true;
        assert!(!opens_window_at_start(&s));
    }
}
