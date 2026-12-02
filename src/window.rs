//! The diagnostics window. It is created when first shown and destroyed when hidden, so a tray-only
//! process holds none of its memory. Rule: no reference into `STATE`/`UI` lives across a call that can
//! re-enter a window procedure (CreateWindow, SendMessage, TrackPopupMenu, MessageBox, ShowWindow...).
use crate::adapters::{decide, for_each_row, Mode};
use crate::model::*;
use crate::settings::{Settings, SettingsService};
use crate::startup::WindowsStartup;
use crate::state;
use core::ffi::c_void;
use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const ID_TITLE: i32 = 100;
const ID_SUB: i32 = 101;
const ID_LIVE: i32 = 102;
const ID_CAP: i32 = 103;
const ID_SPEED: i32 = 104;
const ID_ADAPTER: i32 = 105;
const ID_COUNT: i32 = 106;
const ID_FILTER: i32 = 107;
const ID_REFRESH: i32 = 108;
const ID_COPY: i32 = 109;
const ID_LIST: i32 = 110;
const ID_HINT: i32 = 111;
const ID_AUTO: i32 = 112;
const ID_MIN: i32 = 113;
const ID_DIAG: i32 = 114;
const ID_PATH: i32 = 115;
const ID_TRAY: i32 = 116;
const ID_TOTRAY: i32 = 117;
const ID_EXIT: i32 = 118;
const FIRST_ID: i32 = ID_TITLE;
const LAST_ID: i32 = ID_EXIT;
const CMD_INCLUDE: usize = 201;
const CMD_EXCLUDE: usize = 202;
const CMD_AUTOMATIC: usize = 203;
const LIST_REFRESH_TICKS: u32 = 5;
const CF_UNICODETEXT: u32 = 13;
const SS_LEFT: u32 = 0;
const SS_CENTER: u32 = 1;
const SS_NOPREFIX: u32 = 0x80;
const SS_CENTERIMAGE: u32 = 0x200;
const SS_ENDELLIPSIS: u32 = 0x4000;

struct Ui {
    hwnd: HWND,
    dpi: i32,
    font: HFONT,
    big: HFONT,
    title: HFONT,
    entries: Vec<Entry>,
    view: Vec<u32>,
    filter: Filter,
    sort: Option<Sort>,
    ticks: u32,
    menu_open: bool,
    shown: Option<(bool, bool, u32)>,
}

impl Ui {
    const fn new() -> Ui {
        Ui {
            hwnd: null_mut(),
            dpi: 96,
            font: null_mut(),
            big: null_mut(),
            title: null_mut(),
            entries: Vec::new(),
            view: Vec::new(),
            filter: Filter::All,
            sort: None,
            ticks: 0,
            menu_open: false,
            shown: None,
        }
    }
}

static mut UI: Ui = Ui::new();

fn ui() -> &'static mut Ui {
    // UI thread only; callers use the result within one statement.
    unsafe { &mut *std::ptr::addr_of_mut!(UI) }
}

unsafe fn item(id: i32) -> HWND {
    GetDlgItem(ui().hwnd, id)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

unsafe fn set_text(id: i32, s: &str) {
    SetWindowTextW(item(id), wide(s).as_ptr());
}

unsafe fn msgbox(text: &str, caption: &str) {
    MessageBoxW(
        ui().hwnd,
        wide(text).as_ptr(),
        wide(caption).as_ptr(),
        MB_OK | MB_ICONWARNING,
    );
}

// ---- lifecycle ----

pub unsafe fn show() {
    if ui().hwnd.is_null() {
        create();
    }
    let h = ui().hwnd;
    if h.is_null() {
        return;
    }
    ShowWindow(
        h,
        if IsIconic(h) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        },
    );
    SetForegroundWindow(h);
    ui().shown = None;
    update_speed();
    refresh_list();
    update_tray_status();
}

pub unsafe fn destroy() {
    let h = ui().hwnd;
    if !h.is_null() {
        DestroyWindow(h);
    }
}

/// Lets Tab/Esc work between the child controls. Returns true when the message was consumed.
pub unsafe fn dialog_message(msg: &MSG) -> bool {
    let h = ui().hwnd;
    !h.is_null() && IsDialogMessageW(h, msg) != 0
}

unsafe fn create() {
    let hinst = GetModuleHandleW(null());
    let icc = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    };
    InitCommonControlsEx(&icc);
    let mut wc: WNDCLASSEXW = zeroed();
    wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
    wc.lpfnWndProc = Some(wndproc);
    wc.hInstance = hinst;
    wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    wc.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
    wc.hbrBackground = (COLOR_BTNFACE + 1) as usize as HBRUSH;
    wc.lpszClassName = w!("NdtRustMainWnd").as_ptr();
    RegisterClassExW(&wc);
    let dpi = GetDpiForSystem() as i32;
    let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let w = (1100 * dpi / 96).min(sw);
    let h = (760 * dpi / 96).min(sh);
    CreateWindowExW(
        0,
        wc.lpszClassName,
        w!("Network Download Tray").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        (sw - w) / 2,
        (sh - h) / 2,
        w,
        h,
        null_mut(),
        null_mut(),
        hinst,
        null(),
    );
}

unsafe fn ctl(parent: HWND, id: i32, class: &[u16], text: &[u16], style: u32, ex: u32) -> HWND {
    CreateWindowExW(
        ex,
        class.as_ptr(),
        text.as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        0,
        0,
        0,
        0,
        parent,
        id as usize as HMENU,
        GetModuleHandleW(null()),
        null(),
    )
}

unsafe fn create_controls(hwnd: HWND) {
    let st = w!("STATIC");
    let bt = w!("BUTTON");
    let left = SS_LEFT | SS_NOPREFIX;
    let center = SS_CENTER | SS_NOPREFIX;
    let tab = WS_TABSTOP;
    ctl(hwnd, ID_TITLE, st, w!("Network Download"), left, 0);
    ctl(
        hwnd,
        ID_SUB,
        st,
        w!("Download only \u{b7} real-time Mbps"),
        left,
        0,
    );
    ctl(
        hwnd,
        ID_LIVE,
        st,
        w!("STARTING"),
        center | SS_CENTERIMAGE | WS_BORDER,
        0,
    );
    ctl(hwnd, ID_CAP, st, w!("DOWNLOAD SPEED"), center, 0);
    ctl(
        hwnd,
        ID_SPEED,
        st,
        w!("Measuring..."),
        center | SS_CENTERIMAGE,
        0,
    );
    ctl(hwnd, ID_ADAPTER, st, w!("Reading adapters"), center, 0);
    ctl(
        hwnd,
        ID_COUNT,
        st,
        w!("ADAPTER DIAGNOSTICS"),
        left | SS_CENTERIMAGE,
        0,
    );
    let combo = ctl(
        hwnd,
        ID_FILTER,
        w!("COMBOBOX"),
        w!(""),
        (CBS_DROPDOWNLIST as u32) | WS_VSCROLL | tab,
        0,
    );
    let items: [&[u16]; 3] = [w!("All adapters"), w!("Included"), w!("Excluded")];
    for t in items {
        SendMessageW(combo, CB_ADDSTRING, 0, t.as_ptr() as LPARAM);
    }
    SendMessageW(combo, CB_SETCURSEL, 0, 0);
    ctl(
        hwnd,
        ID_REFRESH,
        bt,
        w!("Refresh"),
        BS_PUSHBUTTON as u32 | tab,
        0,
    );
    ctl(
        hwnd,
        ID_COPY,
        bt,
        w!("Copy selected"),
        BS_PUSHBUTTON as u32 | tab,
        0,
    );
    let list = ctl(
        hwnd,
        ID_LIST,
        w!("SysListView32"),
        w!(""),
        LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL | LVS_SHOWSELALWAYS | tab,
        WS_EX_CLIENTEDGE,
    );
    SendMessageW(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        0,
        (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP) as LPARAM,
    );
    for (i, (title, _)) in COLUMNS.iter().enumerate() {
        let t = wide(title);
        let mut c: LVCOLUMNW = zeroed();
        c.mask = LVCF_TEXT | LVCF_WIDTH;
        c.pszText = t.as_ptr() as *mut u16;
        SendMessageW(list, LVM_INSERTCOLUMNW, i, &c as *const _ as LPARAM);
    }
    ctl(
        hwnd,
        ID_HINT,
        st,
        w!("Right-click an adapter: Include / Exclude / Automatic. Automatic virtual detection is a heuristic; use Include only for the intended interface."),
        left,
        0,
    );
    let chk = BS_AUTOCHECKBOX as u32 | tab;
    ctl(hwnd, ID_AUTO, bt, w!("Start with Windows"), chk, 0);
    ctl(hwnd, ID_MIN, bt, w!("Start minimized to tray"), chk, 0);
    ctl(hwnd, ID_DIAG, bt, w!("Show adapter diagnostics"), chk, 0);
    ctl(hwnd, ID_PATH, st, w!(""), left | SS_ENDELLIPSIS, 0);
    ctl(
        hwnd,
        ID_TRAY,
        st,
        w!("Waiting for tray"),
        left | SS_ENDELLIPSIS | SS_CENTERIMAGE,
        0,
    );
    ctl(
        hwnd,
        ID_TOTRAY,
        bt,
        w!("Minimize to Tray"),
        BS_PUSHBUTTON as u32 | tab,
        0,
    );
    ctl(hwnd, ID_EXIT, bt, w!("Exit"), BS_PUSHBUTTON as u32 | tab, 0);

    let (auto, min, diag) = {
        let s = &state().settings;
        (
            s.auto_start_with_windows,
            s.start_minimized_to_tray,
            s.show_diagnostics,
        )
    };
    set_check(ID_AUTO, auto);
    set_check(ID_MIN, min);
    set_check(ID_DIAG, diag);
    update_startup_path();
}

unsafe fn set_check(id: i32, on: bool) {
    SendMessageW(item(id), BM_SETCHECK, on as WPARAM, 0);
}

unsafe fn checked(id: i32) -> bool {
    SendMessageW(item(id), BM_GETCHECK, 0, 0) == BST_CHECKED as LRESULT
}

// ---- fonts, DPI and layout ----

unsafe fn make_fonts(dpi: i32) {
    let mut lf: LOGFONTW = zeroed();
    SystemParametersInfoForDpi(
        SPI_GETICONTITLELOGFONT,
        size_of::<LOGFONTW>() as u32,
        &mut lf as *mut _ as *mut c_void,
        0,
        dpi as u32,
    );
    let font = CreateFontIndirectW(&lf);
    lf.lfWeight = 600;
    lf.lfHeight = -(22 * dpi / 96);
    let title = CreateFontIndirectW(&lf);
    lf.lfHeight = -(42 * dpi / 96);
    let big = CreateFontIndirectW(&lf);
    let (of, ob, ot) = {
        let u = ui();
        let old = (u.font, u.big, u.title);
        u.font = font;
        u.big = big;
        u.title = title;
        u.dpi = dpi;
        old
    };
    for id in FIRST_ID..=LAST_ID {
        let f = match id {
            ID_TITLE => title,
            ID_SPEED => big,
            _ => font,
        };
        SendMessageW(item(id), WM_SETFONT, f as WPARAM, 1);
    }
    for f in [of, ob, ot] {
        if !f.is_null() {
            DeleteObject(f);
        }
    }
    let list = item(ID_LIST);
    for (i, (_, w)) in COLUMNS.iter().enumerate() {
        SendMessageW(list, LVM_SETCOLUMNWIDTH, i, (w * dpi / 96) as LPARAM);
    }
}

unsafe fn place(id: i32, x: i32, y: i32, w: i32, h: i32) {
    SetWindowPos(
        item(id),
        null_mut(),
        x,
        y,
        w.max(0),
        h.max(0),
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

// Statics with SS_CENTER keep their old pixels after a resize unless every child is invalidated.
unsafe fn repaint_all(hwnd: HWND) {
    RedrawWindow(
        hwnd,
        null(),
        null_mut(),
        RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
    );
}

unsafe fn layout() {
    let hwnd = ui().hwnd;
    let dpi = ui().dpi;
    let d = |v: i32| v * dpi / 96;
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let (cw, ch) = (rc.right, rc.bottom);
    let m = d(24);
    let w = cw - 2 * m;
    let mut y = m;
    place(ID_LIVE, cw - m - d(110), y, d(110), d(28));
    place(ID_TITLE, m, y, w - d(124), d(32));
    place(ID_SUB, m, y + d(34), w - d(124), d(20));
    y += d(68);
    place(ID_CAP, m, y, w, d(18));
    place(ID_SPEED, m, y + d(18), w, d(64));
    place(ID_ADAPTER, m, y + d(82), w, d(40));
    y += d(138);

    let by = ch - m - d(34);
    place(ID_TRAY, m, by, w - d(280), d(34));
    place(ID_EXIT, cw - m - d(90), by, d(90), d(34));
    place(ID_TOTRAY, cw - m - d(90) - d(8) - d(150), by, d(150), d(34));
    let sy = by - d(76);
    let cb = [(ID_AUTO, 190), (ID_MIN, 220), (ID_DIAG, 220)];
    let mut x = m;
    for (id, cwid) in cb {
        place(id, x, sy, d(cwid), d(26));
        x += d(cwid + 8);
    }
    place(ID_PATH, m, sy + d(30), w, d(20));

    let top = y;
    let bottom = sy - d(12);
    let (bw, gap) = (d(120), d(6));
    let right = m + w;
    place(ID_COPY, right - bw, top, bw, d(28));
    place(ID_REFRESH, right - 2 * bw - gap, top, bw, d(28));
    place(
        ID_FILTER,
        right - 2 * bw - gap - d(135) - gap,
        top,
        d(135),
        d(200),
    );
    place(
        ID_COUNT,
        m,
        top,
        w - 2 * bw - d(135) - 3 * gap - d(8),
        d(28),
    );
    place(ID_LIST, m, top + d(34), w, bottom - top - d(34) - d(40));
    place(ID_HINT, m, bottom - d(34), w, d(34));
}

unsafe fn show_diagnostics_controls(on: bool) {
    let cmd = if on { SW_SHOW } else { SW_HIDE };
    for id in [ID_COUNT, ID_FILTER, ID_REFRESH, ID_COPY, ID_LIST, ID_HINT] {
        ShowWindow(item(id), cmd);
    }
}

// ---- data ----

fn collect_entries() {
    let u = ui();
    u.entries.clear();
    let entries = &mut u.entries;
    let overrides = &state().overrides;
    unsafe {
        for_each_row(|r| entries.push(Entry::new(r, &decide(r, overrides))));
    }
}

unsafe fn selected_id() -> Option<String> {
    let i = SendMessageW(
        item(ID_LIST),
        LVM_GETNEXTITEM,
        usize::MAX,
        LVNI_SELECTED as LPARAM,
    );
    let u = ui();
    let e = u.view.get(usize::try_from(i).ok()?)?;
    Some(u.entries.get(*e as usize)?.id.clone())
}

unsafe fn select_row(list: HWND, i: Option<usize>) {
    let mut it: LVITEMW = zeroed();
    it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(
        list,
        LVM_SETITEMSTATE,
        usize::MAX,
        &it as *const _ as LPARAM,
    );
    if let Some(i) = i {
        it.state = LVIS_SELECTED | LVIS_FOCUSED;
        SendMessageW(list, LVM_SETITEMSTATE, i, &it as *const _ as LPARAM);
    }
}

/// Rebuilds the visible rows from `entries`, keeping the selected adapter selected.
unsafe fn apply_view() {
    apply_view_keeping(selected_id());
}

/// `sel` must be captured before `entries` is replaced: the old view indexes the old snapshot.
unsafe fn apply_view_keeping(sel: Option<String>) {
    if ui().hwnd.is_null() {
        return;
    }
    let list = item(ID_LIST);
    let (n, pos, count, adapter) = {
        let u = ui();
        build_view(&u.entries, u.filter, u.sort, &mut u.view);
        let pos = sel.and_then(|id| u.view.iter().position(|&e| u.entries[e as usize].id == id));
        (
            u.view.len(),
            pos,
            count_text(&u.entries),
            adapter_text(&u.entries),
        )
    };
    SendMessageW(
        list,
        LVM_SETITEMCOUNT,
        n,
        (LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL) as LPARAM,
    );
    select_row(list, pos);
    InvalidateRect(list, null(), 0);
    set_text(ID_COUNT, &count);
    set_text(ID_ADAPTER, &adapter);
}

unsafe fn refresh_list() {
    if ui().hwnd.is_null() {
        return;
    }
    let sel = selected_id();
    collect_entries();
    ui().ticks = 0;
    apply_view_keeping(sel);
}

unsafe fn update_speed() {
    let cur = state().last;
    if ui().shown == Some(cur) {
        return;
    }
    ui().shown = Some(cur);
    set_text(ID_SPEED, &speed_text(cur.0, cur.1, cur.2));
    set_text(ID_LIVE, live_text(cur.0));
}

unsafe fn update_tray_status() {
    let text = if state().registered {
        format!(
            "Tray ready \u{b7} {}px",
            crate::render::icon_size(state().hwnd)
        )
    } else {
        "Waiting for tray".to_string()
    };
    set_text(ID_TRAY, &text);
}

unsafe fn update_startup_path() {
    let text = match WindowsStartup::system().registered_command() {
        Ok(Some(c)) => c,
        Ok(None) => "Not registered for Windows sign-in".to_string(),
        Err(e) => format!("Could not read Windows startup: {e}"),
    };
    set_text(ID_PATH, &text);
}

/// Called after every sampling tick. Does nothing (and allocates nothing) while the window is hidden.
pub unsafe fn on_tick() {
    let h = ui().hwnd;
    if h.is_null() || IsIconic(h) != 0 {
        return;
    }
    update_speed();
    let due = {
        let u = ui();
        u.ticks += 1;
        u.ticks >= LIST_REFRESH_TICKS && !u.menu_open
    };
    if due {
        refresh_list();
    }
}

// ---- settings ----

/// Saves `ns`; on failure tells the user and leaves the in-memory settings untouched.
unsafe fn save(ns: &Settings) -> bool {
    if crate::settings::LOAD_FAILED.load(std::sync::atomic::Ordering::Relaxed) {
        msgbox(
            "The existing settings file could not be read at startup, so changes are not saved to avoid overwriting it. Close other programs using it and restart the app.",
            "Could not save settings",
        );
        return false;
    }
    match SettingsService::new(SettingsService::default_path()).save(ns) {
        Ok(()) => true,
        Err(e) => {
            msgbox(&e.to_string(), "Could not save settings");
            false
        }
    }
}

unsafe fn set_override(mode: Mode) {
    let Some(id) = selected_id() else { return };
    let mut ns = state().settings.clone();
    match mode {
        Mode::Include => ns.adapter_overrides.insert(id, true),
        Mode::Exclude => ns.adapter_overrides.insert(id, false),
        Mode::Automatic => ns.adapter_overrides.remove(&id),
    };
    if !save(&ns) {
        return;
    }
    state().apply_settings(ns);
    refresh_list();
}

unsafe fn on_flag_changed(id: i32) {
    let on = checked(id);
    let mut ns = state().settings.clone();
    let mut startup_before: Option<Option<String>> = None;
    match id {
        ID_AUTO => {
            let mut startup = WindowsStartup::system();
            match startup.registered_command() {
                Ok(c) => startup_before = Some(c),
                Err(e) => {
                    msgbox(&e.to_string(), "Could not read Windows startup");
                    set_check(ID_AUTO, ns.auto_start_with_windows);
                    update_startup_path();
                    return;
                }
            }
            if let Err(e) = startup.set_enabled(on) {
                msgbox(&e.to_string(), "Could not change Windows startup");
                set_check(ID_AUTO, ns.auto_start_with_windows);
                update_startup_path();
                return;
            }
            ns.auto_start_with_windows = startup.is_enabled().unwrap_or(on);
        }
        ID_MIN => ns.start_minimized_to_tray = on,
        _ => ns.show_diagnostics = on,
    }
    if save(&ns) {
        state().settings = ns;
    } else {
        let prev = {
            let s = &state().settings;
            match id {
                ID_AUTO => s.auto_start_with_windows,
                ID_MIN => s.start_minimized_to_tray,
                _ => s.show_diagnostics,
            }
        };
        set_check(id, prev);
        if let Some(before) = startup_before {
            if let Err(e) = WindowsStartup::system().restore(before) {
                msgbox(&e.to_string(), "Could not restore Windows startup");
            }
        }
    }
    update_startup_path();
    if id == ID_DIAG {
        show_diagnostics_controls(state().settings.show_diagnostics);
        refresh_list();
    }
}

unsafe fn copy_selected() {
    let Some(id) = selected_id() else { return };
    let text = {
        let u = ui();
        match u.entries.iter().find(|e| e.id == id) {
            Some(e) => wide(&copy_text(e)),
            None => return,
        }
    };
    if OpenClipboard(ui().hwnd) == 0 {
        msgbox(
            "The clipboard is in use by another program.",
            "Clipboard busy",
        );
        return;
    }
    EmptyClipboard();
    let bytes = text.len() * 2;
    let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if !mem.is_null() {
        let p = GlobalLock(mem) as *mut u16;
        if !p.is_null() {
            core::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
            GlobalUnlock(mem);
            if SetClipboardData(CF_UNICODETEXT, mem as HANDLE).is_null() {
                GlobalFree(mem);
            }
        } else {
            GlobalFree(mem);
        }
    }
    CloseClipboard();
}

unsafe fn hide_to_tray() {
    if state().registered {
        destroy();
    } else {
        msgbox(
            "Tray is unavailable. The window will stay open so you can control the app.",
            "Network Download Tray",
        );
    }
}

unsafe fn exit_app() {
    let tray = state().hwnd;
    destroy();
    DestroyWindow(tray);
}

unsafe fn context_menu(lp: LPARAM) {
    let list = item(ID_LIST);
    let (mut x, mut y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    if x == -1 && y == -1 {
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        (x, y) = (pt.x, pt.y);
    } else {
        let mut hit: LVHITTESTINFO = zeroed();
        hit.pt = POINT { x, y };
        ScreenToClient(list, &mut hit.pt);
        let i = SendMessageW(list, LVM_HITTEST, 0, &mut hit as *mut _ as LPARAM);
        match usize::try_from(i) {
            Ok(i) => select_row(list, Some(i)),
            Err(_) => return,
        }
    }
    let Some(id) = selected_id() else { return };
    let mode = ui().entries.iter().find(|e| e.id == id).map(|e| e.mode);
    let menu = CreatePopupMenu();
    let items: [(usize, &[u16], Mode); 3] = [
        (CMD_INCLUDE, w!("Include"), Mode::Include),
        (CMD_EXCLUDE, w!("Exclude"), Mode::Exclude),
        (CMD_AUTOMATIC, w!("Automatic"), Mode::Automatic),
    ];
    for (cmd, label, m) in items {
        let flags = if mode == Some(m) {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        AppendMenuW(menu, flags, cmd, label.as_ptr());
    }
    let hwnd = ui().hwnd;
    ui().menu_open = true;
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    if ui().hwnd.is_null() {
        return;
    }
    ui().menu_open = false;
    match cmd as usize {
        CMD_INCLUDE => set_override(Mode::Include),
        CMD_EXCLUDE => set_override(Mode::Exclude),
        CMD_AUTOMATIC => set_override(Mode::Automatic),
        _ => {}
    }
}

unsafe fn notify(lp: LPARAM) {
    let nm = &*(lp as *const NMHDR);
    if nm.idFrom != ID_LIST as usize {
        return;
    }
    match nm.code {
        LVN_GETDISPINFOW => {
            let di = &mut *(lp as *mut NMLVDISPINFOW);
            if di.item.mask & LVIF_TEXT == 0 || di.item.pszText.is_null() || di.item.cchTextMax < 1
            {
                return;
            }
            let u = ui();
            let Some(&e) = u.view.get(di.item.iItem as usize) else {
                return;
            };
            let text = cell(&u.entries[e as usize], di.item.iSubItem as usize);
            let max = di.item.cchTextMax as usize - 1;
            let mut n = 0;
            for c in text.encode_utf16().take(max) {
                *di.item.pszText.add(n) = c;
                n += 1;
            }
            *di.item.pszText.add(n) = 0;
        }
        LVN_COLUMNCLICK => {
            let col = (*(lp as *const NMLISTVIEW)).iSubItem as usize;
            let u = ui();
            u.sort = Some(Sort::click(u.sort, col));
            apply_view();
        }
        _ => {}
    }
}

unsafe fn command(wp: WPARAM) {
    let (id, code) = ((wp & 0xFFFF) as i32, ((wp >> 16) & 0xFFFF) as u32);
    match id {
        ID_FILTER if code == CBN_SELCHANGE => {
            let i = SendMessageW(item(ID_FILTER), CB_GETCURSEL, 0, 0);
            ui().filter = Filter::from_index(i);
            apply_view();
        }
        ID_REFRESH if code == BN_CLICKED => refresh_list(),
        ID_COPY if code == BN_CLICKED => copy_selected(),
        ID_AUTO | ID_MIN | ID_DIAG if code == BN_CLICKED => on_flag_changed(id),
        ID_TOTRAY if code == BN_CLICKED => hide_to_tray(),
        ID_EXIT if code == BN_CLICKED => exit_app(),
        2 => hide_to_tray(),
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            ui().hwnd = hwnd;
            let dpi = GetDpiForWindow(hwnd) as i32;
            create_controls(hwnd);
            make_fonts(dpi);
            show_diagnostics_controls(state().settings.show_diagnostics);
            layout();
            0
        }
        WM_SIZE => {
            if wp != SIZE_MINIMIZED as WPARAM && !ui().hwnd.is_null() {
                layout();
                repaint_all(hwnd);
            }
            0
        }
        WM_GETMINMAXINFO => {
            let dpi = ui().dpi;
            let mm = &mut *(lp as *mut MINMAXINFO);
            let (mut x, mut y) = (800 * dpi / 96, 650 * dpi / 96);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                x = x.min(mi.rcWork.right - mi.rcWork.left);
                y = y.min(mi.rcWork.bottom - mi.rcWork.top);
            }
            mm.ptMinTrackSize = POINT { x, y };
            0
        }
        WM_DPICHANGED => {
            make_fonts((wp >> 16 & 0xFFFF) as i32);
            let r = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            layout();
            repaint_all(hwnd);
            0
        }
        WM_COMMAND => {
            command(wp);
            0
        }
        WM_NOTIFY => {
            notify(lp);
            0
        }
        WM_CONTEXTMENU if wp as HWND == item(ID_LIST) => {
            context_menu(lp);
            0
        }
        WM_CLOSE => {
            hide_to_tray();
            0
        }
        WM_NCDESTROY => {
            let (f, b, t) = {
                let u = ui();
                (u.font, u.big, u.title)
            };
            for h in [f, b, t] {
                if !h.is_null() {
                    DeleteObject(h);
                }
            }
            *ui() = Ui::new();
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_ids_are_contiguous_and_unique() {
        assert_eq!((LAST_ID - FIRST_ID + 1) as usize, 19);
    }

    #[test]
    fn the_window_is_closed_until_shown() {
        assert!(ui().hwnd.is_null());
        assert_eq!(wide("ab"), [97, 98, 0]);
    }
}
