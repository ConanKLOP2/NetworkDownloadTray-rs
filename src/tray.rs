use crate::adapters::{Overrides, SystemNative};
use crate::applog;
use crate::provider::Provider;
use crate::render::{format_text, icon_size, make_icon, write_tip, Source};
use crate::settings::Settings;
use crate::tracker::Tracker;
use core::mem::{size_of, zeroed};
use core::ptr::null_mut;
use std::io::Write;
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::System::Performance::QueryPerformanceCounter;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRAY: u32 = WM_APP + 1;
// NIN_SELECT | NINF_KEY: the icon was activated with the keyboard.
const NIN_KEYSELECT: u32 = WM_USER + 1;

/// What a `WM_TRAY` callback asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// Context menu at the anchor the shell gave, or at the cursor when there is none.
    Menu(Option<(i32, i32)>),
    Open,
    Ignore,
}

/// With `NOTIFYICON_VERSION_4` the high word of `lp` is the icon id and `wp` holds the anchor, which is
/// the icon's corner for keyboard activation. Without it (the version call failed) the high word is 0.
pub fn tray_event(wp: WPARAM, lp: LPARAM) -> TrayEvent {
    let msg = (lp & 0xFFFF) as u32;
    let v4 = (lp >> 16) & 0xFFFF != 0;
    match msg {
        // Version 4 sends WM_RBUTTONUP as well as WM_CONTEXTMENU: only one of them may open the menu.
        WM_CONTEXTMENU if v4 => TrayEvent::Menu(Some((
            wp as u16 as i16 as i32,
            (wp >> 16) as u16 as i16 as i32,
        ))),
        WM_CONTEXTMENU | WM_RBUTTONUP if !v4 => TrayEvent::Menu(None),
        WM_LBUTTONDBLCLK => TrayEvent::Open,
        NIN_KEYSELECT if v4 => TrayEvent::Open,
        _ => TrayEvent::Ignore,
    }
}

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
    /// Included adapters and read result of the last sample.
    pub included: usize,
    pub read_ok: bool,
    pub show_msg: u32,
    pub locked: bool,
    pub disconnected: bool,
    pub icon_px: i32,
    pub icon_stale: bool,
    /// Cached taskbar theme, and the one the shown icon was drawn for.
    pub light: bool,
    pub icon_light: bool,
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
            // "Measuring" until the first sample says otherwise, like the initial "..." icon.
            last: (true, true, 0),
            included: 0,
            read_ok: true,
            show_msg: 0,
            locked: false,
            disconnected: false,
            icon_px: 0,
            icon_stale: false,
            light: false,
            icon_light: false,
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
    /// Opts in to `NOTIFYICON_VERSION_4` callbacks; needed again after every add.
    fn set_version(&self, n: &NOTIFYICONDATAW) -> bool;
}

pub struct SystemShell;

impl Shell for SystemShell {
    fn add(&self, n: &NOTIFYICONDATAW) -> bool {
        unsafe { Shell_NotifyIconW(NIM_ADD, n) != 0 }
    }

    fn modify(&self, n: &NOTIFYICONDATAW) -> bool {
        unsafe { Shell_NotifyIconW(NIM_MODIFY, n) != 0 }
    }

    fn set_version(&self, n: &NOTIFYICONDATAW) -> bool {
        let mut n = *n;
        n.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        unsafe { Shell_NotifyIconW(NIM_SETVERSION, &n) != 0 }
    }
}

unsafe fn full_nid(hwnd: HWND, icon: HICON, tip: [u16; 128]) -> NOTIFYICONDATAW {
    let mut n = nid_for(hwnd);
    // NIF_SHOWTIP: version 4 hides the standard tooltip without it.
    n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    n.uCallbackMessage = WM_TRAY;
    n.hIcon = icon;
    n.szTip = tip;
    n
}

// A failed NIM_ADD may only mean the icon is already there (spurious TaskbarCreated), and a failed
// NIM_MODIFY may only mean the icon is gone: so each is the fallback of the other.
fn modify_or_add(sh: &impl Shell, n: &NOTIFYICONDATAW) -> bool {
    versioned(sh, n, sh.modify(n) || sh.add(n))
}

fn versioned(sh: &impl Shell, n: &NOTIFYICONDATAW, registered: bool) -> bool {
    if registered && !sh.set_version(n) {
        applog::error("Set tray icon version", "the shell refused version 4");
    }
    registered
}

// Raw pointer, not `&mut State`: Shell_NotifyIconW does a cross-process SendMessageTimeout and can
// dispatch sent messages that re-enter wndproc and touch the state.
pub unsafe fn tray_add(sp: *mut State) {
    tray_add_with(sp, &SystemShell);
}

unsafe fn tray_add_with(sp: *mut State, sh: &impl Shell) {
    let n = full_nid((*sp).hwnd, (*sp).icon, (*sp).tip);
    let ok = versioned(sh, &n, sh.add(&n) || sh.modify(&n));
    (*sp).registered = ok;
    if !ok {
        applog::error(
            "Add tray icon",
            "the shell did not accept the icon; retrying",
        );
    }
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
    let (text, len, tip, read_ok) = {
        let s = &mut *sp;
        let now = now_secs(s.qpf);
        s.tracker.begin(now);
        let read_ok = s
            .provider
            .read((now * 1000.0) as u64, &s.overrides, &mut s.tracker);
        let reading = s.tracker.finish();

        let available = reading.available();
        let measuring = reading.measuring();
        let value = reading.value();
        s.last = (available, measuring, value);
        s.included = reading.included;
        s.read_ok = read_ok;
        let (text, len) = format_text(value, available, measuring);
        if let Some(path) = &s.log {
            log_line(path, reading.included, reading.speed, &text[..len]);
        }

        let source = match reading.included {
            _ if !read_ok => Source::ReadFailed,
            1 => Source::Adapter(s.provider.description()),
            n => Source::Count(n),
        };
        let mut tip = [0u16; 128];
        write_tip(&mut tip, measuring, available, value, source);
        (text, len, tip, read_ok)
    };
    if !read_ok {
        applog::error("Read network adapters", "GetIfTable2 failed");
    }
    commit(sp, text, len, tip);
}

/// Re-reads the taskbar theme and redraws if it (or the icon size) changed.
pub unsafe fn refresh_theme(sp: *mut State) {
    let light = crate::theme::system_uses_light();
    (*sp).light = light;
    refresh_icon(sp);
}

/// Rebuilds and pushes the icon at once when the taskbar icon size or theme changed, also while sampling
/// is paused. A failed update stays stale and is retried.
pub unsafe fn refresh_icon(sp: *mut State) {
    refresh_icon_with(sp, &SystemShell, make_icon);
}

type BuildIcon = unsafe fn(i32, &[u8], bool) -> HICON;

unsafe fn refresh_icon_with(sp: *mut State, sh: &impl Shell, build_icon: BuildIcon) {
    if (*sp).committing {
        (*sp).resize_pending = true;
        return;
    }
    let (hwnd, started, text_len, px, stale) = {
        let s = &*sp;
        let stale = s.icon_stale || s.light != s.icon_light;
        (s.hwnd, s.started, s.text_len, s.icon_px, stale)
    };
    if !started || text_len == 0 || (!stale && icon_size(hwnd) == px) {
        return;
    }
    let (text, len, tip) = {
        let s = &mut *sp;
        s.icon_stale = true;
        (s.text, s.text_len, s.tip)
    };
    commit_with(sp, sh, text, len, tip, build_icon);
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
    build_icon: BuildIcon,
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
        commit_with(sp, sh, t, l, p, build_icon);
    }
    if std::mem::take(&mut (*sp).resize_pending) {
        refresh_icon_with(sp, sh, build_icon);
    }
}

unsafe fn commit_once(
    sp: *mut State,
    sh: &impl Shell,
    text: [u8; 4],
    len: usize,
    tip: [u16; 128],
    build_icon: BuildIcon,
) {
    let (hwnd, registered, old_icon, light, text_changed, tip_changed) = {
        let s = &*sp;
        (
            s.hwnd,
            s.registered,
            s.icon,
            s.light,
            // The icon is keyed by (text, size, theme); a size change marks it stale.
            s.icon_stale
                || s.light != s.icon_light
                || len != s.text_len
                || text[..len] != s.text[..len],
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
        new_icon = build_icon(px, &text[..len], light);
        if new_icon.is_null() {
            applog::error("Build tray icon", std::io::Error::last_os_error());
        }
    }
    let shown_icon = if new_icon.is_null() {
        old_icon
    } else {
        new_icon
    };
    let ok = if registered {
        let mut n = nid_for(hwnd);
        n.uFlags = NIF_SHOWTIP;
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
        (n.uFlags != NIF_SHOWTIP && sh.modify(&n))
            || modify_or_add(sh, &full_nid(hwnd, shown_icon, tip))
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
        applog::error(
            "Update tray icon",
            "the shell rejected the update; retrying",
        );
        return;
    }
    if !new_icon.is_null() {
        if !s.icon.is_null() {
            DestroyIcon(s.icon);
        }
        s.icon = new_icon;
        s.icon_px = px;
        s.icon_light = light;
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
        versions: Cell<u32>,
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

        fn set_version(&self, _: &NOTIFYICONDATAW) -> bool {
            self.versions.set(self.versions.get() + 1);
            true
        }
    }

    // Fake handles (the system DestroyIcon just fails on them), distinct per theme.
    unsafe fn fake_icon(_: i32, _: &[u8], light: bool) -> HICON {
        (1 + light as usize) as HICON
    }

    unsafe fn no_icon(_: i32, _: &[u8], _: bool) -> HICON {
        null_mut()
    }

    fn fake_shell(exists: bool) -> FakeShell {
        FakeShell {
            exists: Cell::new(exists),
            fail_modify: Cell::new(0),
            versions: Cell::new(0),
        }
    }

    fn shown(sh: &FakeShell, s: &mut State, text: &[u8], mk: BuildIcon) {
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

        fn set_version(&self, _: &NOTIFYICONDATAW) -> bool {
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
        let sh = fake_shell(false);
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
        let sh = fake_shell(true);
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
        let sh = fake_shell(false);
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
    fn every_registration_opts_in_to_version_4() {
        let sh = fake_shell(false);
        let mut s = State::new();
        unsafe { tray_add_with(&mut s, &sh) };
        assert_eq!(sh.versions.get(), 1);
        shown(&sh, &mut s, b"1", fake_icon);
        assert_eq!(sh.versions.get(), 1, "a plain update needs no new opt-in");
        sh.exists.set(false);
        shown(&sh, &mut s, b"2", fake_icon);
        assert_eq!(sh.versions.get(), 2, "re-added after the icon vanished");
    }

    fn started_with_icon(sh: &FakeShell) -> State {
        let mut s = State::new();
        s.started = true;
        s.icon_px = unsafe { icon_size(s.hwnd) };
        shown(sh, &mut s, b"7", fake_icon);
        s
    }

    #[test]
    fn a_theme_change_redraws_at_once_even_while_paused() {
        let sh = fake_shell(false);
        let mut s = started_with_icon(&sh);
        s.lock();
        s.light = true;
        unsafe { refresh_icon_with(&mut s, &sh, fake_icon) };
        assert_eq!(s.icon, 2usize as HICON);
        assert!(s.icon_light && !s.icon_stale);
        assert_eq!(s.text[0], b'7');
        unsafe { refresh_icon_with(&mut s, &sh, no_icon) };
        assert!(!s.icon_stale, "nothing changed, nothing rebuilt");
    }

    #[test]
    fn a_failed_theme_redraw_stays_stale_and_is_retried() {
        let sh = fake_shell(false);
        let mut s = started_with_icon(&sh);
        s.light = true;
        // The partial modify and the full one fail, and the add is rejected as a duplicate.
        sh.fail_modify.set(2);
        unsafe { refresh_icon_with(&mut s, &sh, fake_icon) };
        assert!(s.icon_stale && !s.icon_light && !s.registered);
        // The next tick (same text and tooltip) retries.
        shown(&sh, &mut s, b"7", fake_icon);
        assert!(s.icon_light && !s.icon_stale && s.registered);
        assert_eq!(s.icon, 2usize as HICON);
    }

    #[test]
    fn a_theme_change_during_a_commit_is_not_lost_to_a_deferred_one() {
        struct ThemeFlip {
            sp: *mut State,
            fired: Cell<bool>,
        }
        impl Shell for ThemeFlip {
            fn add(&self, _: &NOTIFYICONDATAW) -> bool {
                true
            }
            fn modify(&self, _: &NOTIFYICONDATAW) -> bool {
                if !self.fired.replace(true) {
                    unsafe {
                        let mut t = [0u8; 4];
                        t[0] = b'8';
                        commit_with(self.sp, self, t, 1, [0; 128], fake_icon);
                        (*self.sp).light = true;
                        refresh_icon_with(self.sp, self, fake_icon);
                    }
                }
                true
            }
            fn set_version(&self, _: &NOTIFYICONDATAW) -> bool {
                true
            }
        }
        let mut s = State::new();
        s.started = true;
        let sh = ThemeFlip {
            sp: &mut s,
            fired: Cell::new(false),
        };
        let mut t = [0u8; 4];
        t[0] = b'1';
        unsafe { commit_with(sh.sp, &sh, t, 1, [0; 128], fake_icon) };
        assert!(s.icon_light && !s.icon_stale);
        assert_eq!((s.text[0], s.icon), (b'8', 2usize as HICON));
    }

    #[test]
    fn tray_callbacks_map_to_actions() {
        let v4 = |m: u32| (m | 1 << 16) as LPARAM;
        // x = -5 (a monitor left of the primary), y = 1040.
        let anchor = (0xFFFBusize | 1040 << 16) as WPARAM;
        assert_eq!(
            tray_event(anchor, v4(WM_CONTEXTMENU)),
            TrayEvent::Menu(Some((-5, 1040)))
        );
        assert_eq!(tray_event(anchor, v4(WM_RBUTTONUP)), TrayEvent::Ignore);
        assert_eq!(tray_event(anchor, v4(NIN_KEYSELECT)), TrayEvent::Open);
        assert_eq!(tray_event(anchor, v4(WM_USER)), TrayEvent::Ignore);
        assert_eq!(tray_event(anchor, v4(WM_LBUTTONDBLCLK)), TrayEvent::Open);
        let old = |m: u32| m as LPARAM;
        assert_eq!(tray_event(1, old(WM_RBUTTONUP)), TrayEvent::Menu(None));
        assert_eq!(tray_event(1, old(WM_LBUTTONDBLCLK)), TrayEvent::Open);
        assert_eq!(tray_event(1, old(WM_MOUSEMOVE)), TrayEvent::Ignore);
    }

    #[test]
    fn the_state_starts_as_measuring() {
        let (available, measuring, value) = State::new().last;
        assert_eq!(
            crate::model::speed_text(available, measuring, value),
            "Measuring..."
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
