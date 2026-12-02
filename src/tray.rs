use crate::adapters::{Overrides, SystemNative};
use crate::provider::Provider;
use crate::render::{format_text, icon_size, make_icon, write_tip};
use crate::settings::Settings;
use crate::tracker::Tracker;
use core::mem::{size_of, zeroed};
use core::ptr::null_mut;
use std::io::Write;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Performance::QueryPerformanceCounter;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRAY: u32 = WM_APP + 1;

pub struct State {
    pub hwnd: HWND,
    pub icon: HICON,
    pub taskbar_created: u32,
    pub tracker: Tracker,
    pub provider: Provider<SystemNative>,
    pub settings: Settings,
    pub overrides: Overrides,
    pub qpf: f64,
    pub text: [u8; 4],
    pub text_len: usize,
    pub tip: [u16; 128],
    pub log: Option<String>,
    pub started: bool,
    pub registered: bool,
    pub last: (bool, bool, u32),
    pub show_msg: u32,
    pub locked: bool,
    pub disconnected: bool,
    pub icon_px: i32,
    pub icon_stale: bool,
    committing: bool,
    deferred: Option<([u8; 4], usize, [u16; 128])>,
    resize_pending: bool,
}

impl State {
    pub const fn new() -> Self {
        State {
            hwnd: null_mut(),
            icon: null_mut(),
            taskbar_created: 0,
            tracker: Tracker::new(),
            provider: Provider::new(SystemNative::new()),
            settings: Settings::new(),
            overrides: Overrides::new(),
            qpf: 1.0,
            text: [0; 4],
            text_len: 0,
            tip: [0; 128],
            log: None,
            started: false,
            registered: false,
            last: (false, false, 0),
            show_msg: 0,
            locked: false,
            disconnected: false,
            icon_px: 0,
            icon_stale: false,
            committing: false,
            deferred: None,
            resize_pending: false,
        }
    }

    /// Installs new settings. Overrides change which counters feed the speed, so the baseline is dropped
    /// (one "measuring" tick, no spike). The UI thread owns both, so a plain field swap is enough.
    pub fn apply_settings(&mut self, settings: Settings) {
        self.overrides = Overrides::from_settings(&settings.adapter_overrides);
        self.settings = settings;
        self.reset_measurements();
    }

    /// Drops the baseline and forces a full native read. Sampling is synchronous on the UI thread,
    /// so there is no in-flight reading to discard: the next tick is the one "measuring" tick.
    pub fn reset_measurements(&mut self) {
        self.tracker.reset();
        self.provider.invalidate();
    }

    /// Sampling pauses while the session is locked or disconnected (tracked separately: a connect
    /// event can arrive while the lock screen is still up).
    pub fn paused(&self) -> bool {
        self.locked || self.disconnected
    }

    pub fn lock(&mut self) {
        self.locked = true;
        self.reset_measurements();
    }

    pub fn disconnect(&mut self) {
        self.disconnected = true;
        self.reset_measurements();
    }

    /// True when the caller should (re)start the timer.
    pub fn unlock(&mut self) -> bool {
        self.locked = false;
        self.reset_measurements();
        self.started && !self.paused()
    }

    pub fn connect(&mut self) -> bool {
        self.disconnected = false;
        self.reset_measurements();
        self.started && !self.paused()
    }

    /// Suspend only resets; the timer is never stopped (see AGENTS.md of the .NET app).
    pub fn suspend(&mut self) {
        self.reset_measurements();
    }

    /// True when the caller should (re)start the timer.
    pub fn resume(&mut self) -> bool {
        self.reset_measurements();
        self.started && !self.paused()
    }
}

fn now_secs(qpf: f64) -> f64 {
    let mut c = 0i64;
    unsafe { QueryPerformanceCounter(&mut c) };
    c as f64 / qpf
}

pub unsafe fn nid(s: &State) -> NOTIFYICONDATAW {
    nid_for(s.hwnd)
}

unsafe fn nid_for(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut n: NOTIFYICONDATAW = zeroed();
    n.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = hwnd;
    n.uID = 1;
    n
}

/// The shell calls, behind a trait so tests can simulate a flaky or duplicate-rejecting shell.
pub trait Shell {
    fn add(&self, n: &NOTIFYICONDATAW) -> bool;
    fn modify(&self, n: &NOTIFYICONDATAW) -> bool;
}

pub struct SystemShell;

impl Shell for SystemShell {
    fn add(&self, n: &NOTIFYICONDATAW) -> bool {
        unsafe { Shell_NotifyIconW(NIM_ADD, n) != 0 }
    }

    fn modify(&self, n: &NOTIFYICONDATAW) -> bool {
        unsafe { Shell_NotifyIconW(NIM_MODIFY, n) != 0 }
    }
}

unsafe fn full_nid(hwnd: HWND, icon: HICON, tip: [u16; 128]) -> NOTIFYICONDATAW {
    let mut n = nid_for(hwnd);
    n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    n.uCallbackMessage = WM_TRAY;
    n.hIcon = icon;
    n.szTip = tip;
    n
}

// A failed NIM_ADD may only mean the icon is already there (spurious TaskbarCreated), and a failed
// NIM_MODIFY may only mean the icon is gone: so each is the fallback of the other.
fn modify_or_add(sh: &impl Shell, n: &NOTIFYICONDATAW) -> bool {
    sh.modify(n) || sh.add(n)
}

// Raw pointer, not `&mut State`: Shell_NotifyIconW does a cross-process SendMessageTimeout and can
// dispatch sent messages that re-enter wndproc and touch the state.
pub unsafe fn tray_add(sp: *mut State) {
    tray_add_with(sp, &SystemShell);
}

unsafe fn tray_add_with(sp: *mut State, sh: &impl Shell) {
    let n = full_nid((*sp).hwnd, (*sp).icon, (*sp).tip);
    let ok = sh.add(&n) || sh.modify(&n);
    (*sp).registered = ok;
}

fn log_line(path: &str, included: usize, speed: f64, text: &[u8]) {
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
            core::str::from_utf8(text).unwrap_or("?")
        );
    }
}

pub unsafe fn tick(sp: *mut State) {
    let (text, len, tip) = {
        let s = &mut *sp;
        let now = now_secs(s.qpf);
        s.tracker.begin(now);
        s.provider
            .read((now * 1000.0) as u64, &s.overrides, &mut s.tracker);
        let reading = s.tracker.finish();

        let available = reading.available();
        let measuring = reading.measuring();
        let value = reading.value();
        s.last = (available, measuring, value);
        let (text, len) = format_text(value, available, measuring);
        if let Some(path) = &s.log {
            log_line(path, reading.included, reading.speed, &text[..len]);
        }

        let mut tip = [0u16; 128];
        write_tip(&mut tip, measuring, available, value);
        (text, len, tip)
    };
    commit(sp, text, len, tip);
}

/// Rebuilds the icon when the taskbar icon size changed (display, DPI or settings change).
pub unsafe fn refresh_icon_size(sp: *mut State) {
    if (*sp).committing {
        (*sp).resize_pending = true;
        return;
    }
    let (hwnd, started, text_len, px) = {
        let s = &*sp;
        (s.hwnd, s.started, s.text_len, s.icon_px)
    };
    if !started || text_len == 0 || icon_size(hwnd) == px {
        return;
    }
    let (text, len, tip) = {
        let s = &mut *sp;
        s.icon_stale = true;
        (s.text, s.text_len, s.tip)
    };
    commit(sp, text, len, tip);
}

unsafe fn commit(sp: *mut State, text: [u8; 4], len: usize, tip: [u16; 128]) {
    commit_with(sp, &SystemShell, text, len, tip, make_icon);
}

// State is committed only after the shell accepted the update, so a failed update is retried on
// the next tick instead of being cached as shown. No reference into `*sp` lives across a shell call.
unsafe fn commit_with(
    sp: *mut State,
    sh: &impl Shell,
    text: [u8; 4],
    len: usize,
    tip: [u16; 128],
    build_icon: unsafe fn(HWND, &[u8]) -> HICON,
) {
    // A shell call can re-enter via sent messages; a nested commit is replayed after the outer one so the
    // shell and the cache always end on the same (latest) icon.
    if (*sp).committing {
        (*sp).deferred = Some((text, len, tip));
        return;
    }
    (*sp).committing = true;
    commit_once(sp, sh, text, len, tip, build_icon);
    (*sp).committing = false;
    if let Some((t, l, p)) = (*sp).deferred.take() {
        (*sp).resize_pending = false;
        commit_with(sp, sh, t, l, p, build_icon);
    } else if std::mem::take(&mut (*sp).resize_pending) {
        refresh_icon_size(sp);
    }
}

unsafe fn commit_once(
    sp: *mut State,
    sh: &impl Shell,
    text: [u8; 4],
    len: usize,
    tip: [u16; 128],
    build_icon: unsafe fn(HWND, &[u8]) -> HICON,
) {
    let (hwnd, registered, old_icon, text_changed, tip_changed) = {
        let s = &*sp;
        (
            s.hwnd,
            s.registered,
            s.icon,
            s.icon_stale || len != s.text_len || text[..len] != s.text[..len],
            tip != s.tip,
        )
    };
    if !text_changed && !tip_changed && registered {
        return;
    }
    let mut new_icon: HICON = null_mut();
    let mut px = (*sp).icon_px;
    if text_changed {
        px = icon_size(hwnd);
        new_icon = build_icon(hwnd, &text[..len]);
    }
    let shown_icon = if new_icon.is_null() {
        old_icon
    } else {
        new_icon
    };
    let ok = if registered {
        let mut n = nid_for(hwnd);
        if !new_icon.is_null() {
            n.uFlags |= NIF_ICON;
            n.hIcon = new_icon;
        }
        if tip_changed {
            n.uFlags |= NIF_TIP;
            n.szTip = tip;
        }
        // A failed partial modify may mean the icon vanished: re-register in full (modify first, as the
        // failure may also have been transient while the icon still exists).
        (n.uFlags != 0 && sh.modify(&n)) || modify_or_add(sh, &full_nid(hwnd, shown_icon, tip))
    } else {
        // Not registered may be a lie (earlier failure while the icon still exists): modify first.
        modify_or_add(sh, &full_nid(hwnd, shown_icon, tip))
    };
    let s = &mut *sp;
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
        s.icon_px = px;
        s.icon_stale = false;
        s.text = text;
        s.text_len = len;
    }
    s.tip = tip;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applying_settings_swaps_overrides_and_drops_the_baseline() {
        let mut s = State::new();
        let g = [7u8; 16];
        s.tracker.begin(0.0);
        s.tracker.add(g, 0);
        s.tracker.finish();
        s.tracker.begin(1.0);
        s.tracker.add(g, 1_000_000);
        assert!(!s.tracker.finish().measuring());

        let mut settings = Settings::new();
        settings
            .adapter_overrides
            .insert(crate::adapters::guid_string(&g), false);
        s.apply_settings(settings);
        assert_eq!(s.overrides.get(&g), Some(false));
        s.tracker.begin(2.0);
        s.tracker.add(g, 2_000_000);
        let r = s.tracker.finish();
        assert!(r.measuring());
        assert_eq!(r.value(), 0);
    }

    fn with_baseline() -> State {
        let mut s = State::new();
        s.started = true;
        let g = [7u8; 16];
        for (t, o) in [(0.0, 0), (1.0, 1_000_000)] {
            s.tracker.begin(t);
            s.tracker.add(g, o);
            s.tracker.finish();
        }
        s
    }

    fn measuring_after(s: &mut State) -> bool {
        s.tracker.begin(2.0);
        s.tracker.add([7u8; 16], 2_000_000);
        s.tracker.finish().measuring()
    }

    #[test]
    fn lock_pauses_and_unlock_resumes_with_a_reset() {
        let mut s = with_baseline();
        s.lock();
        assert!(s.locked);
        assert!(s.unlock(), "timer restarts after unlock");
        assert!(!s.locked);
        assert!(measuring_after(&mut s));
    }

    #[test]
    fn suspend_only_resets_and_resume_restarts_unless_locked() {
        let mut s = with_baseline();
        s.suspend();
        assert!(!s.locked, "suspend never pauses sampling");
        assert!(measuring_after(&mut s));
        let mut s = with_baseline();
        assert!(s.resume());
        assert!(measuring_after(&mut s));
        s.lock();
        assert!(!s.resume(), "a locked session stays paused after wake");
        assert!(!State::new().resume(), "not started yet");
    }

    #[test]
    fn reset_forces_a_full_native_read() {
        let mut s = with_baseline();
        s.provider.native = SystemNative::new();
        s.reset_measurements();
        let mut t = Tracker::new();
        t.begin(0.0);
        s.provider.read(0, &s.overrides, &mut t);
        assert!(s.provider.last_read_full);
    }

    use std::cell::Cell;

    /// Icon present in the notification area; `fail_modify` fails that many modifies first (busy shell).
    struct FakeShell {
        exists: Cell<bool>,
        fail_modify: Cell<u32>,
    }

    impl Shell for FakeShell {
        fn add(&self, _: &NOTIFYICONDATAW) -> bool {
            !self.exists.replace(true)
        }

        fn modify(&self, _: &NOTIFYICONDATAW) -> bool {
            if self.fail_modify.get() > 0 {
                self.fail_modify.set(self.fail_modify.get() - 1);
                return false;
            }
            self.exists.get()
        }
    }

    unsafe fn fake_icon(_: HWND, _: &[u8]) -> HICON {
        1usize as HICON
    }

    unsafe fn no_icon(_: HWND, _: &[u8]) -> HICON {
        null_mut()
    }

    fn shown(sh: &FakeShell, s: &mut State, text: &[u8], mk: unsafe fn(HWND, &[u8]) -> HICON) {
        let mut t = [0u8; 4];
        t[..text.len()].copy_from_slice(text);
        let mut tip = [0u16; 128];
        tip[0] = text[0] as u16;
        unsafe { commit_with(s, sh, t, text.len(), tip, mk) };
    }

    struct ReentrantShell {
        sp: *mut State,
        fired: Cell<bool>,
    }

    impl Shell for ReentrantShell {
        fn add(&self, _: &NOTIFYICONDATAW) -> bool {
            true
        }

        fn modify(&self, _: &NOTIFYICONDATAW) -> bool {
            if !self.fired.replace(true) {
                let mut t = [0u8; 4];
                t[0] = b'9';
                unsafe { commit_with(self.sp, self, t, 1, [0; 128], fake_icon) };
            }
            true
        }
    }

    #[test]
    fn a_nested_commit_is_replayed_after_the_outer_one() {
        let mut s = State::new();
        let sh = ReentrantShell {
            sp: &mut s,
            fired: Cell::new(false),
        };
        let mut t = [0u8; 4];
        t[0] = b'1';
        unsafe {
            commit_with(sh.sp, &sh, t, 1, [0; 128], fake_icon);
        }
        assert_eq!(s.text[0], b'9', "latest commit wins in the cache");
        assert!(!s.committing && s.deferred.is_none());
    }

    #[test]
    fn a_transient_modify_failure_recovers_while_the_icon_still_exists() {
        let sh = FakeShell {
            exists: Cell::new(false),
            fail_modify: Cell::new(0),
        };
        let mut s = State::new();
        shown(&sh, &mut s, b"1", fake_icon);
        assert!(s.registered);
        sh.fail_modify.set(2);
        shown(&sh, &mut s, b"2", fake_icon);
        assert!(!s.registered, "modify and the duplicate add both failed");
        assert_eq!(s.text[0], b'1', "failure is not cached as shown");
        shown(&sh, &mut s, b"2", fake_icon);
        assert!(s.registered, "next tick modifies first");
        assert_eq!(s.text[0], b'2');
    }

    #[test]
    fn a_missing_icon_build_still_recovers_a_lost_registration() {
        let sh = FakeShell {
            exists: Cell::new(true),
            fail_modify: Cell::new(0),
        };
        let mut s = State::new();
        s.registered = false;
        shown(&sh, &mut s, b"3", no_icon);
        assert!(
            s.registered,
            "tip-only re-register modifies the existing icon"
        );
    }

    #[test]
    fn taskbar_created_after_an_explorer_restart_adds_the_icon() {
        let sh = FakeShell {
            exists: Cell::new(false),
            fail_modify: Cell::new(0),
        };
        let mut s = State::new();
        unsafe { tray_add_with(&mut s, &sh) };
        assert!(s.registered);
        unsafe { tray_add_with(&mut s, &sh) };
        assert!(
            s.registered,
            "a spurious second TaskbarCreated keeps it registered"
        );
    }

    #[test]
    fn connect_while_locked_stays_paused() {
        let mut s = with_baseline();
        s.lock();
        s.disconnect();
        assert!(!s.connect(), "still locked");
        assert!(s.locked && s.paused());
        assert!(s.unlock());
        assert!(!s.paused());
    }
}
