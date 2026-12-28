//! The diagnostics window. It is created when first shown and destroyed when hidden, so a tray-only
//! process holds none of its memory. Rule: no reference into `STATE`/`UI` lives across a call that can
//! re-enter a window procedure (CreateWindow, SendMessage, TrackPopupMenu, MessageBox, ShowWindow...).
use crate::adapters::{decide, for_each_row, Mode};
use crate::applog;
use crate::layout::{fit_columns, initial_rect, logical, plan, Area, COLS, COLUMN_ORDER};
use crate::model::*;
use crate::settings::{Settings, SettingsService};
use crate::skin;
use crate::startup::{Registration, StartupStore, WindowsStartup};
use crate::{dark, state, theme};
use core::ffi::c_void;
use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetFocus, GetKeyState, SetFocus, VK_ADD, VK_CONTROL,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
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
// Zero-sized statics placed before a control in creation order: its accessible name and Alt mnemonic.
const ID_FILTER_LABEL: i32 = 119;
const ID_LIST_LABEL: i32 = 120;
const FIRST_ID: i32 = ID_TITLE;
const LAST_ID: i32 = ID_LIST_LABEL;
// Posted once a header drag or divider double-click has changed a column (wp: column).
const WM_COLUMN_SIZED: u32 = WM_APP + 2;
// Posted after a DPI change, once the list view has done its own rescaling.
const WM_REFIT: u32 = WM_APP + 3;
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
    /// Speed, included count and read result on screen, with the adapter description.
    shown: Option<((bool, bool, u32), usize, bool)>,
    shown_desc: Vec<u16>,
    seen_included: usize,
    badge: Badge,
    dark: bool,
    /// Speed panel, checkbox panel and list rectangle, painted behind the controls when dark.
    panels: [Area; 3],
    focus: HWND,
    /// Tray registration the status line was last written for.
    tray_shown: bool,
}

impl Ui {
    const fn new() -> Ui {
        const EMPTY: Area = Area {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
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
            shown_desc: Vec::new(),
            seen_included: 0,
            badge: Badge::Live,
            dark: false,
            panels: [EMPTY; 3],
            focus: null_mut(),
            tray_shown: false,
        }
    }
}

/// What the user chose in the window. It outlives the window, which is destroyed when hidden.
struct Session {
    filter: Filter,
    sort: Option<Sort>,
    /// Logical widths of the columns the user resized.
    widths: [Option<i32>; COLS],
}

static mut UI: Ui = Ui::new();
static mut SESSION: Session = Session {
    filter: Filter::All,
    sort: None,
    widths: [None; COLS],
};

fn ui() -> &'static mut Ui {
    // UI thread only; never hold the reference across a call that can re-enter a window procedure.
    unsafe { &mut *std::ptr::addr_of_mut!(UI) }
}

fn session() -> &'static mut Session {
    // Same rule as `ui`.
    unsafe { &mut *std::ptr::addr_of_mut!(SESSION) }
}

unsafe fn item(id: i32) -> HWND {
    GetDlgItem(ui().hwnd, id)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Leaves an unchanged control alone, so screen readers hear no name change.
unsafe fn set_text(id: i32, s: &str) {
    let control = item(id);
    let new = wide(s);
    if GetWindowTextLengthW(control) as usize == new.len() - 1 {
        let mut old = vec![0u16; new.len()];
        GetWindowTextW(control, old.as_mut_ptr(), old.len() as i32);
        if old == new {
            return;
        }
    }
    SetWindowTextW(control, new.as_ptr());
}

unsafe fn msgbox(text: &str, caption: &str) {
    let (owner, is_dark) = {
        let u = ui();
        (u.hwnd, u.dark)
    };
    dark::message_box(
        owner,
        &wide(text),
        &wide(caption),
        MB_OK | MB_ICONWARNING,
        is_dark,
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
    let focus = GetFocus();
    if focus.is_null() || IsChild(h, focus) == 0 {
        restore_focus();
    }
    ui().shown = None;
    update_speed();
    ui().seen_included = state().included;
    refresh_list();
    update_tray_status();
}

pub unsafe fn destroy() {
    let h = ui().hwnd;
    if !h.is_null() {
        DestroyWindow(h);
    }
}

/// One-shot trim of the working set (never from the 1 s tick). Pages the tick needs fault back in.
pub unsafe fn trim_working_set() {
    // The pseudo-handle is always valid and no pointers are passed; a failure is harmless.
    SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
}

/// Lets Tab, Esc and the Alt mnemonics work between the child controls. Returns true when the message was consumed.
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
    let hwnd = CreateWindowExW(
        0,
        wc.lpszClassName,
        w!("Network Download Tray").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        hinst,
        null(),
    );
    if !hwnd.is_null() {
        fit_to_work_area(hwnd);
    }
}

/// Default size at the window's own DPI, inside the work area of its monitor (not under the taskbar).
unsafe fn fit_to_work_area(hwnd: HWND) {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut mi) == 0 {
        return;
    }
    let work = mi.rcWork;
    let r = initial_rect(
        Area {
            x: work.left,
            y: work.top,
            w: work.right - work.left,
            h: work.bottom - work.top,
        },
        GetDpiForWindow(hwnd) as i32,
    );
    SetWindowPos(
        hwnd,
        null_mut(),
        r.x,
        r.y,
        r.w,
        r.h,
        SWP_NOZORDER | SWP_NOACTIVATE,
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
    ctl(
        hwnd,
        ID_FILTER_LABEL,
        st,
        w!("&Filter"),
        left & !SS_NOPREFIX,
        0,
    );
    let combo = ctl(
        hwnd,
        ID_FILTER,
        w!("COMBOBOX"),
        w!(""),
        (CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32 | WS_VSCROLL | tab,
        0,
    );
    SetWindowSubclass(combo, Some(combo_proc), 2, 0);
    let items: [&[u16]; 3] = [w!("All adapters"), w!("Included"), w!("Excluded")];
    for t in items {
        SendMessageW(combo, CB_ADDSTRING, 0, t.as_ptr() as LPARAM);
    }
    let (filter, sort) = {
        let s = session();
        (s.filter, s.sort)
    };
    {
        let u = ui();
        u.filter = filter;
        u.sort = sort;
    }
    SendMessageW(combo, CB_SETCURSEL, filter as usize, 0);
    ctl(
        hwnd,
        ID_REFRESH,
        bt,
        w!("&Refresh"),
        BS_PUSHBUTTON as u32 | tab,
        0,
    );
    ctl(
        hwnd,
        ID_COPY,
        bt,
        w!("&Copy selected"),
        BS_PUSHBUTTON as u32 | tab,
        0,
    );
    ctl(
        hwnd,
        ID_LIST_LABEL,
        st,
        w!("&Adapters"),
        left & !SS_NOPREFIX,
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
    SendMessageW(
        list,
        LVM_SETCOLUMNORDERARRAY,
        COLS,
        COLUMN_ORDER.as_ptr() as LPARAM,
    );
    SetWindowSubclass(list, Some(list_proc), 1, 0);
    sort_arrows();
    ctl(
        hwnd,
        ID_HINT,
        st,
        w!("Right-click an adapter (or press Shift+F10): Include / Exclude / Automatic. Automatic virtual detection is a heuristic; use Include only for the intended interface."),
        left,
        0,
    );
    let chk = BS_AUTOCHECKBOX as u32 | tab;
    ctl(hwnd, ID_AUTO, bt, w!("Start &with Windows"), chk, 0);
    ctl(hwnd, ID_MIN, bt, w!("Start &minimized to tray"), chk, 0);
    ctl(hwnd, ID_DIAG, bt, w!("Show adapter &diagnostics"), chk, 0);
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
        w!("Minimize to &Tray"),
        BS_PUSHBUTTON as u32 | tab,
        0,
    );
    ctl(
        hwnd,
        ID_EXIT,
        bt,
        w!("E&xit"),
        BS_PUSHBUTTON as u32 | tab,
        0,
    );

    let (min, diag) = {
        let s = &state().settings;
        (s.start_minimized_to_tray, s.show_diagnostics)
    };
    set_check(ID_MIN, min);
    set_check(ID_DIAG, diag);
    update_startup();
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
}

unsafe fn place(id: i32, a: Area) {
    SetWindowPos(
        item(id),
        null_mut(),
        a.x,
        a.y,
        a.w,
        a.h,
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
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let p = plan(rc.right, rc.bottom, dpi, ui().dark);
    let (title, big) = {
        let u = ui();
        u.panels = [p.speed_panel, p.check_panel, p.list];
        (u.title, u.big)
    };
    let none = Area::default();
    for (id, a) in [
        (ID_TITLE, p.title),
        (ID_SUB, p.sub.unwrap_or(none)),
        (ID_LIVE, p.live),
        (ID_CAP, p.cap.unwrap_or(none)),
        (ID_SPEED, p.speed),
        (ID_ADAPTER, p.adapter),
        (ID_COUNT, p.count),
        (
            ID_FILTER_LABEL,
            Area {
                w: 0,
                h: 0,
                ..p.filter
            },
        ),
        (ID_REFRESH, p.refresh),
        (ID_COPY, p.copy),
        (
            ID_LIST_LABEL,
            Area {
                w: 0,
                h: 0,
                ..p.list
            },
        ),
        (ID_LIST, p.list),
        (ID_HINT, p.hint.unwrap_or(none)),
        (ID_AUTO, p.checks[0]),
        (ID_MIN, p.checks[1]),
        (ID_DIAG, p.checks[2]),
        (ID_PATH, p.path),
        (ID_TRAY, p.tray),
        (ID_TOTRAY, p.to_tray),
        (ID_EXIT, p.exit),
    ] {
        place(id, a);
    }
    place_combo(p.filter, dpi);
    let speed_font = if p.compact { title } else { big };
    SendMessageW(item(ID_SPEED), WM_SETFONT, speed_font as WPARAM, 1);
    update_visibility(p.compact);
    fit_list();
}

/// A drop-down list chooses its own closed height: adjust the selection field until it matches the
/// buttons beside it.
unsafe fn place_combo(a: Area, dpi: i32) {
    let combo = item(ID_FILTER);
    // The height passed here is that of the open list.
    place(
        ID_FILTER,
        Area {
            h: 200 * dpi / 96,
            ..a
        },
    );
    let mut r: RECT = zeroed();
    GetWindowRect(combo, &mut r);
    let height = r.bottom - r.top;
    SendMessageW(combo, CB_SETITEMHEIGHT, 0, (22 * dpi / 96) as LPARAM);
    let field = SendMessageW(combo, CB_GETITEMHEIGHT, usize::MAX, 0) as i32;
    if height != a.h && field > 0 {
        let wanted = (field + a.h - height).max(1);
        SendMessageW(combo, CB_SETITEMHEIGHT, usize::MAX, wanted as LPARAM);
    }
}

unsafe fn update_visibility(compact: bool) {
    let diagnostics = state().settings.show_diagnostics;
    let show = |id: i32, on: bool| {
        ShowWindow(item(id), if on { SW_SHOWNA } else { SW_HIDE });
    };
    show(ID_SUB, !compact);
    show(ID_CAP, !compact);
    for id in [
        ID_COUNT,
        ID_FILTER_LABEL,
        ID_FILTER,
        ID_REFRESH,
        ID_COPY,
        ID_LIST_LABEL,
        ID_LIST,
    ] {
        show(id, diagnostics);
    }
    show(ID_HINT, diagnostics && !compact);
}

// ---- columns ----

/// Makes the columns fill the list, keeping the widths the user chose.
unsafe fn fit_list() {
    let list = item(ID_LIST);
    let header = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
    // Never fight a drag that is in progress.
    if !header.is_null() && GetCapture() == header {
        return;
    }
    let mut rc: RECT = zeroed();
    GetClientRect(list, &mut rc);
    if rc.right <= 0 {
        return;
    }
    let wanted = fit_columns(rc.right, ui().dpi, &session().widths);
    for (i, w) in wanted.into_iter().enumerate() {
        if SendMessageW(list, LVM_GETCOLUMNWIDTH, i, 0) as i32 != w {
            SendMessageW(list, LVM_SETCOLUMNWIDTH, i, w as LPARAM);
        }
    }
}

unsafe fn column_sized(col: usize) {
    if col >= COLS {
        return;
    }
    let px = SendMessageW(item(ID_LIST), LVM_GETCOLUMNWIDTH, col, 0) as i32;
    session().widths[col] = Some(logical(px, ui().dpi));
    fit_list();
}

unsafe fn sort_arrows() {
    let header = SendMessageW(item(ID_LIST), LVM_GETHEADER, 0, 0) as HWND;
    let sort = ui().sort;
    for i in 0..COLS {
        let mut it: HDITEMW = zeroed();
        it.mask = HDI_FORMAT;
        if SendMessageW(header, HDM_GETITEMW, i, &mut it as *mut _ as LPARAM) == 0 {
            continue;
        }
        it.fmt &= !(HDF_SORTUP | HDF_SORTDOWN);
        if let Some(s) = sort.filter(|s| s.col == i) {
            it.fmt |= if s.asc { HDF_SORTUP } else { HDF_SORTDOWN };
        }
        SendMessageW(header, HDM_SETITEMW, i, &it as *const _ as LPARAM);
    }
}

/// Ctrl+NumPad+ makes the list autosize every column without a header notification: remember the
/// result as the user's widths, or the next refresh would undo it.
unsafe fn columns_autosized(list: HWND) {
    let dpi = ui().dpi;
    for col in 0..COLS {
        let px = SendMessageW(list, LVM_GETCOLUMNWIDTH, col, 0) as i32;
        session().widths[col] = Some(logical(px, dpi));
    }
}

/// The header reports to the list view, so resizing and the dark header are picked up here.
unsafe extern "system" fn list_proc(
    list: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NOTIFY {
        let nm = &*(lp as *const NMHDR);
        if nm.hwndFrom == SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND {
            match nm.code {
                HDN_ENDTRACKW | HDN_DIVIDERDBLCLICKW => {
                    let col = (*(lp as *const NMHEADERW)).iItem as usize;
                    // The new width is in place only after the list view has handled this.
                    PostMessageW(ui().hwnd, WM_COLUMN_SIZED, col, 0);
                }
                NM_CUSTOMDRAW if ui().dark => {
                    let (dpi, sort) = {
                        let u = ui();
                        (u.dpi, u.sort)
                    };
                    return skin::draw_header(&*(lp as *const NMCUSTOMDRAW), dpi, sort);
                }
                _ => {}
            }
        }
    } else if msg == WM_KEYDOWN && wp == VK_ADD as WPARAM && GetKeyState(VK_CONTROL as i32) < 0 {
        let result = DefSubclassProc(list, msg, wp, lp);
        columns_autosized(list);
        return result;
    } else if msg == WM_NCDESTROY {
        RemoveWindowSubclass(list, Some(list_proc), id);
    }
    DefSubclassProc(list, msg, wp, lp)
}

/// The dark filter paints itself; focus and selection changes must reach that paint.
unsafe extern "system" fn combo_proc(
    combo: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_PAINT && ui().dark {
        let dpi = ui().dpi;
        skin::draw_combo(combo, dpi);
        return 0;
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(combo, Some(combo_proc), id);
    }
    let result = DefSubclassProc(combo, msg, wp, lp);
    if ui().dark
        && matches!(
            msg,
            WM_SETFOCUS | WM_KILLFOCUS | WM_UPDATEUISTATE | CB_SETCURSEL
        )
    {
        InvalidateRect(combo, null(), 0);
    }
    result
}

// ---- theme ----

unsafe fn apply_skin(dark: bool) {
    ui().dark = dark;
    let targets = skin::Targets {
        window: ui().hwnd,
        list: item(ID_LIST),
        combo: item(ID_FILTER),
        badge: item(ID_LIVE),
    };
    skin::apply(&targets, dark);
}

unsafe fn refresh_theme() {
    let dark = theme::window_dark();
    if dark != ui().dark {
        apply_skin(dark);
        // The panels (and the inset inside them) exist only in the dark look.
        layout();
    }
}

unsafe fn paint_background(dc: HDC) {
    let (hwnd, dpi, panels) = {
        let u = ui();
        (u.hwnd, u.dpi, u.panels)
    };
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    skin::fill(dc, &rc, skin::BG);
    let rect = |a: Area, grow: i32| RECT {
        left: a.x - grow,
        top: a.y - grow,
        right: a.x + a.w + grow,
        bottom: a.y + a.h + grow,
    };
    skin::panel(dc, &rect(panels[0], 0), dpi);
    skin::panel(dc, &rect(panels[1], 0), dpi);
    if state().settings.show_diagnostics {
        skin::list_frame(dc, &rect(panels[2], 1));
    }
}

unsafe fn control_colour(dc: HDC, control: HWND) -> LRESULT {
    let (background, text) = match GetDlgCtrlID(control) {
        ID_TITLE => (skin::BG, skin::WHITE),
        ID_SUB | ID_HINT => (skin::BG, skin::MUTED),
        ID_COUNT => (skin::BG, skin::ACCENT),
        ID_LIVE => skin::badge_colours(ui().badge),
        ID_CAP => (skin::PANEL, skin::ACCENT),
        ID_SPEED => (skin::PANEL, skin::WHITE),
        ID_ADAPTER | ID_PATH => (skin::PANEL, skin::MUTED),
        ID_AUTO | ID_MIN | ID_DIAG => (skin::PANEL, skin::SECONDARY),
        _ => (skin::BG, skin::SECONDARY),
    };
    skin::ctl_colour(dc, background, text)
}

// ---- focus ----

unsafe fn save_focus() {
    let focus = GetFocus();
    if !focus.is_null() && IsChild(ui().hwnd, focus) != 0 {
        ui().focus = focus;
    }
}

/// The control that had the keyboard before, else the list (or the first checkbox without diagnostics).
unsafe fn restore_focus() {
    let hwnd = ui().hwnd;
    if hwnd.is_null() {
        return;
    }
    let usable = |h: HWND| {
        !h.is_null()
            && IsChild(hwnd, h) != 0
            && GetWindowLongW(h, GWL_STYLE) as u32 & WS_VISIBLE != 0
    };
    let mut target = ui().focus;
    if !usable(target) {
        target = item(if state().settings.show_diagnostics {
            ID_LIST
        } else {
            ID_AUTO
        });
    }
    SetFocus(target);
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

unsafe fn selected_row(list: HWND) -> LRESULT {
    SendMessageW(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as LPARAM)
}

unsafe fn selected_id() -> Option<String> {
    let i = selected_row(item(ID_LIST));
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
    let (n, pos, count) = {
        let u = ui();
        build_view(&u.entries, u.filter, u.sort, &mut u.view);
        let pos = sel.and_then(|id| u.view.iter().position(|&e| u.entries[e as usize].id == id));
        (u.view.len(), pos, count_text(&u.entries))
    };
    if SendMessageW(list, LVM_GETITEMCOUNT, 0, 0) != n as LRESULT {
        SendMessageW(
            list,
            LVM_SETITEMCOUNT,
            n,
            (LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL) as LPARAM,
        );
    }
    // Reselecting the same row would make screen readers announce it again on every refresh.
    if usize::try_from(selected_row(list)).ok() != pos {
        select_row(list, pos);
    }
    InvalidateRect(list, null(), 0);
    set_text(ID_COUNT, &count);
    // The vertical scrollbar may have appeared or gone.
    fit_list();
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
    let key = {
        let s = state();
        (s.last, s.included, s.read_ok)
    };
    {
        let desc = state().provider.description();
        let u = ui();
        if u.shown == Some(key) && u.shown_desc == desc {
            return;
        }
        u.shown = Some(key);
        u.shown_desc.clear();
        u.shown_desc.extend_from_slice(desc);
    }
    let ((available, measuring, value), included, read_ok) = key;
    let badge = Badge::of(available, read_ok);
    ui().badge = badge;
    let line = if measuring && included == 0 {
        "Reading adapters".to_string()
    } else {
        let diagnostics = state().settings.show_diagnostics;
        let u = ui();
        adapter_line(read_ok, included, &u.shown_desc, diagnostics, u.filter)
    };
    set_text(ID_SPEED, &speed_text(available, measuring, value));
    set_text(ID_LIVE, badge.text());
    set_text(ID_ADAPTER, &line);
    if ui().dark {
        InvalidateRect(item(ID_LIVE), null(), 1);
    }
}

unsafe fn update_tray_status() {
    let registered = state().registered;
    ui().tray_shown = registered;
    let mut text = if registered {
        format!(
            "Tray ready \u{b7} {}px",
            crate::render::icon_size(state().hwnd)
        )
    } else {
        "Waiting for tray (see app.log)".to_string()
    };
    if let Some(problem) = settings_problem() {
        text.push_str(" \u{b7} ");
        text.push_str(problem);
    }
    set_text(ID_TRAY, &text);
}

fn settings_problem() -> Option<&'static str> {
    use std::sync::atomic::Ordering::Relaxed;
    if crate::settings::LOAD_FAILED.load(Relaxed) {
        Some("Settings unreadable (see app.log)")
    } else if crate::settings::LOAD_CORRUPT.load(Relaxed) {
        Some("Settings were corrupt: defaults loaded")
    } else {
        None
    }
}

/// The Run value is shared with the .NET app, so the box is ticked only when it starts this executable.
fn startup_view(registration: &Registration) -> (bool, String) {
    match registration {
        Registration::None => (false, "Not registered for Windows sign-in".to_string()),
        Registration::ThisCopy(c) => (true, c.clone()),
        Registration::OtherCopy(c) => (
            false,
            format!("Registered for another copy (tick to replace): {c}"),
        ),
    }
}

unsafe fn update_startup() {
    let (on, text) = match WindowsStartup::system().registration() {
        Ok(r) => startup_view(&r),
        Err(e) => {
            applog::error("Read Windows startup", &e);
            (
                state().settings.auto_start_with_windows,
                format!("Could not read Windows startup: {e}"),
            )
        }
    };
    set_check(ID_AUTO, on);
    set_text(ID_PATH, &text);
}

/// Called after every sampling tick. Does nothing (and allocates nothing) while the window is hidden.
pub unsafe fn on_tick() {
    let h = ui().hwnd;
    if h.is_null() || IsIconic(h) != 0 {
        return;
    }
    update_speed();
    if ui().tray_shown != state().registered {
        update_tray_status();
    }
    let included = state().included;
    let due = {
        let u = ui();
        list_due(u, included)
    };
    if due {
        refresh_list();
    }
}

/// Counts one tick and says whether the list should be read again.
fn list_due(u: &mut Ui, included: usize) -> bool {
    u.ticks += 1;
    // The list and its count follow an adapter that came or went in the same tick as the speed.
    if u.seen_included != included {
        u.seen_included = included;
        u.ticks = LIST_REFRESH_TICKS;
    }
    u.ticks >= LIST_REFRESH_TICKS && !u.menu_open
}

// ---- settings ----

/// Writes `ns` unless the file could not be read at startup; the error is the text to show.
fn try_save(ns: &Settings, service: &SettingsService) -> Result<(), String> {
    if crate::settings::LOAD_FAILED.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("The existing settings file could not be read or backed up at startup, so changes are not saved to avoid overwriting it. See app.log, then restart the app.".to_string());
    }
    service.save(ns).map_err(|e| {
        applog::error("Save settings", &e);
        e.to_string()
    })
}

/// Saves `ns`; on failure tells the user and leaves the in-memory settings untouched.
unsafe fn save(ns: &Settings) -> bool {
    match try_save(ns, &SettingsService::new(SettingsService::default_path())) {
        Ok(()) => true,
        Err(message) => {
            msgbox(&message, "Could not save settings");
            false
        }
    }
}

/// `settings` with the override of adapter `id` set to `mode`, once `save` has accepted them.
fn changed_override(
    mut settings: Settings,
    id: String,
    mode: Mode,
    save: impl FnOnce(&Settings) -> bool,
) -> Option<Settings> {
    match mode {
        Mode::Include => settings.adapter_overrides.insert(id, true),
        Mode::Exclude => settings.adapter_overrides.insert(id, false),
        Mode::Automatic => settings.adapter_overrides.remove(&id),
    };
    save(&settings).then_some(settings)
}

unsafe fn set_override(mode: Mode) {
    let Some(id) = selected_id() else { return };
    let current = state().settings.clone();
    let Some(ns) = changed_override(current, id, mode, |ns| unsafe { save(ns) }) else {
        return;
    };
    state().apply_settings(ns);
    refresh_list();
}

/// Outcome of a checkbox click.
enum FlagChange {
    Saved(Settings),
    /// The file was not written; a changed Run value has been put back, unless that failed too.
    NotSaved(Option<std::io::Error>),
    ReadStartupFailed(std::io::Error),
    ChangeStartupFailed(std::io::Error),
}

/// Applies checkbox `id`: for Start with Windows the Run value first, then the file.
fn change_flag<S: StartupStore>(
    id: i32,
    on: bool,
    mut ns: Settings,
    startup: &mut WindowsStartup<S>,
    save: impl FnOnce(&Settings) -> bool,
) -> FlagChange {
    let mut startup_before: Option<Option<String>> = None;
    match id {
        ID_AUTO => {
            match startup.registered_command() {
                Ok(c) => startup_before = Some(c),
                Err(e) => return FlagChange::ReadStartupFailed(e),
            }
            if let Err(e) = startup.set_enabled(on) {
                return FlagChange::ChangeStartupFailed(e);
            }
            ns.auto_start_with_windows = startup.is_enabled().unwrap_or(on);
        }
        ID_MIN => ns.start_minimized_to_tray = on,
        _ => ns.show_diagnostics = on,
    }
    if save(&ns) {
        FlagChange::Saved(ns)
    } else {
        FlagChange::NotSaved(startup_before.and_then(|before| startup.restore(before).err()))
    }
}

unsafe fn on_flag_changed(id: i32) {
    let on = checked(id);
    let current = state().settings.clone();
    let mut startup = WindowsStartup::system();
    match change_flag(id, on, current, &mut startup, |ns| unsafe { save(ns) }) {
        FlagChange::Saved(ns) => state().settings = ns,
        FlagChange::NotSaved(restore_error) => {
            let prev = {
                let s = &state().settings;
                match id {
                    ID_AUTO => s.auto_start_with_windows,
                    ID_MIN => s.start_minimized_to_tray,
                    _ => s.show_diagnostics,
                }
            };
            set_check(id, prev);
            if let Some(e) = restore_error {
                applog::error("Restore Windows startup", &e);
                msgbox(&e.to_string(), "Could not restore Windows startup");
            }
        }
        FlagChange::ReadStartupFailed(e) => {
            applog::error("Read Windows startup", &e);
            msgbox(&e.to_string(), "Could not read Windows startup");
            update_startup();
            return;
        }
        FlagChange::ChangeStartupFailed(e) => {
            applog::error("Change Windows startup", &e);
            msgbox(&e.to_string(), "Could not change Windows startup");
            update_startup();
            return;
        }
    }
    update_startup();
    if id == ID_DIAG {
        layout();
        repaint_all(ui().hwnd);
        ui().shown = None;
        update_speed();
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
        trim_working_set();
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
        // Shift+F10 or the Menu key: open under the selected row, wherever the mouse is.
        let Ok(row) = usize::try_from(selected_row(list)) else {
            return;
        };
        SendMessageW(list, LVM_ENSUREVISIBLE, row, 0);
        let mut r: RECT = zeroed();
        r.left = LVIR_BOUNDS as i32;
        if SendMessageW(list, LVM_GETITEMRECT, row, &mut r as *mut _ as LPARAM) == 0 {
            return;
        }
        let mut pt = POINT {
            x: r.left.max(0) + 24 * ui().dpi / 96,
            y: r.bottom,
        };
        ClientToScreen(list, &mut pt);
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
    dark::prepare_menus(ui().dark);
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

unsafe fn notify(lp: LPARAM) -> LRESULT {
    let nm = &*(lp as *const NMHDR);
    let id = nm.idFrom as i32;
    if nm.code == NM_CUSTOMDRAW {
        if !ui().dark {
            return CDRF_DODEFAULT as LRESULT;
        }
        let dpi = ui().dpi;
        let cd = || &*(lp as *const NMCUSTOMDRAW);
        return match id {
            ID_LIST => skin::draw_row(lp),
            ID_REFRESH | ID_COPY | ID_TOTRAY => skin::draw_button(cd(), dpi, false),
            ID_EXIT => skin::draw_button(cd(), dpi, true),
            ID_AUTO | ID_MIN | ID_DIAG => skin::draw_checkbox(cd(), dpi),
            _ => CDRF_DODEFAULT as LRESULT,
        };
    }
    if id != ID_LIST {
        return 0;
    }
    match nm.code {
        LVN_GETDISPINFOW => {
            let di = &mut *(lp as *mut NMLVDISPINFOW);
            if di.item.mask & LVIF_TEXT == 0 || di.item.pszText.is_null() || di.item.cchTextMax < 1
            {
                return 0;
            }
            let u = ui();
            let Some(&e) = u.view.get(di.item.iItem as usize) else {
                return 0;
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
            let sort = Some(Sort::click(ui().sort, col));
            ui().sort = sort;
            session().sort = sort;
            sort_arrows();
            apply_view();
        }
        _ => {}
    }
    0
}

/// Esc closes an open filter list first, otherwise it hides the window like the close button.
unsafe fn escape() {
    let combo = item(ID_FILTER);
    if SendMessageW(combo, CB_GETDROPPEDSTATE, 0, 0) != 0 {
        SendMessageW(combo, CB_SHOWDROPDOWN, 0, 0);
    } else {
        hide_to_tray();
    }
}

unsafe fn command(wp: WPARAM) {
    let (id, code) = ((wp & 0xFFFF) as i32, ((wp >> 16) & 0xFFFF) as u32);
    match id {
        ID_FILTER if code == CBN_SELCHANGE => {
            let i = SendMessageW(item(ID_FILTER), CB_GETCURSEL, 0, 0);
            let filter = Filter::from_index(i);
            ui().filter = filter;
            session().filter = filter;
            apply_view();
            // The advice under the speed depends on what the filter leaves in the list.
            ui().shown = None;
            update_speed();
        }
        ID_REFRESH if code == BN_CLICKED => refresh_list(),
        ID_COPY if code == BN_CLICKED => copy_selected(),
        ID_AUTO | ID_MIN | ID_DIAG if code == BN_CLICKED => on_flag_changed(id),
        ID_TOTRAY if code == BN_CLICKED => hide_to_tray(),
        ID_EXIT if code == BN_CLICKED => exit_app(),
        // IDCANCEL, sent by IsDialogMessageW for Esc.
        2 => escape(),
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
            if theme::window_dark() {
                apply_skin(true);
            }
            layout();
            0
        }
        WM_SIZE => {
            if wp != SIZE_MINIMIZED as WPARAM && !ui().hwnd.is_null() {
                layout();
                repaint_all(hwnd);
                if GetFocus() == hwnd {
                    restore_focus();
                }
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
            PostMessageW(hwnd, WM_REFIT, 0, 0);
            0
        }
        WM_REFIT => {
            fit_list();
            0
        }
        WM_COLUMN_SIZED => {
            column_sized(wp);
            0
        }
        // Theme, high contrast and system colour changes are broadcast to top-level windows.
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            refresh_theme();
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SYSCOLORCHANGE => {
            refresh_theme();
            // Common controls only learn of new system colours from their parent.
            let list = item(ID_LIST);
            SendMessageW(list, WM_SYSCOLORCHANGE, wp, lp);
            skin::list_colours(list, ui().dark);
            repaint_all(hwnd);
            0
        }
        WM_ERASEBKGND if ui().dark => {
            paint_background(wp as HDC);
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN if ui().dark => control_colour(wp as HDC, lp as HWND),
        WM_CTLCOLORLISTBOX | WM_CTLCOLOREDIT if ui().dark => {
            skin::ctl_colour(wp as HDC, skin::LIST_BG, skin::TEXT)
        }
        // Remember the focused control and give it back, as a dialog would.
        WM_ACTIVATE => {
            if wp & 0xFFFF == WA_INACTIVE as WPARAM {
                save_focus();
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SYSCOMMAND => {
            if wp & 0xFFF0 == SC_MINIMIZE as WPARAM {
                save_focus();
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SETFOCUS => {
            restore_focus();
            0
        }
        WM_COMMAND => {
            command(wp);
            0
        }
        WM_NOTIFY => notify(lp),
        WM_DRAWITEM if wp == ID_FILTER as WPARAM => {
            let (dpi, dark) = {
                let u = ui();
                (u.dpi, u.dark)
            };
            skin::draw_combo_item(&*(lp as *const DRAWITEMSTRUCT), dpi, dark);
            1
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
    use crate::settings::tests::Flags;
    use crate::settings::LOAD_FAILED;
    use std::cell::RefCell;
    use std::io;
    use std::rc::Rc;
    use std::sync::atomic::Ordering::Relaxed;

    /// Tests that touch the window globals (`UI`, `SESSION`, `STATE`) take turns.
    fn turn() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A never-shown window standing in for the diagnostics window; the globals start and end closed.
    struct Host {
        hwnd: HWND,
        _turn: std::sync::MutexGuard<'static, ()>,
    }

    impl Host {
        unsafe fn new() -> Host {
            let turn = turn();
            let icc = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES,
            };
            InitCommonControlsEx(&icc);
            let hwnd = CreateWindowExW(
                0,
                w!("STATIC").as_ptr(),
                null(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!hwnd.is_null());
            *ui() = Ui::new();
            ui().hwnd = hwnd;
            Host { hwnd, _turn: turn }
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.hwnd) };
            *ui() = Ui::new();
            state().settings = Settings::new();
        }
    }

    // Reads (never writes) the real Run value for the Start with Windows box.
    #[test]
    fn every_control_id_is_created_exactly_once() {
        unsafe {
            let host = Host::new();
            state().settings.start_minimized_to_tray = true;
            state().settings.show_diagnostics = false;
            create_controls(host.hwnd);
            let mut ids = Vec::new();
            let mut child = GetWindow(host.hwnd, GW_CHILD);
            while !child.is_null() {
                ids.push(GetDlgCtrlID(child));
                child = GetWindow(child, GW_HWNDNEXT);
            }
            ids.sort_unstable();
            assert_eq!(ids, (FIRST_ID..=LAST_ID).collect::<Vec<_>>());
            assert!(checked(ID_MIN));
            assert!(!checked(ID_DIAG));
        }
    }

    /// Size of `text` in `font`: one line, or wrapped to `wrap` pixels.
    unsafe fn measure(font: HFONT, text: &str, flags: u32, wrap: Option<i32>) -> (i32, i32) {
        let t = wide(text);
        let dc = GetDC(null_mut());
        let old = SelectObject(dc, font as HGDIOBJ);
        let mut r: RECT = zeroed();
        r.right = wrap.unwrap_or(0);
        let mode = wrap.map_or(DT_SINGLELINE, |_| DT_WORDBREAK);
        DrawTextW(dc, t.as_ptr(), -1, &mut r, DT_CALCRECT | mode | flags);
        SelectObject(dc, old);
        ReleaseDC(null_mut(), dc);
        (r.right, r.bottom)
    }

    unsafe fn label(id: i32) -> String {
        let mut t = [0u16; 512];
        let n = GetWindowTextW(item(id), t.as_mut_ptr(), t.len() as i32);
        String::from_utf16_lossy(&t[..n as usize])
    }

    // Having a control is not the same as being able to read it: measures the real texts in the real
    // fonts. Left out because they have no longest value: one adapter's description and the exe path.
    // Reads (never writes) the real Run value.
    #[test]
    fn fixed_texts_fit_their_controls() {
        unsafe {
            let host = Host::new();
            state().settings.show_diagnostics = true;
            create_controls(host.hwnd);
            let mut cut = Vec::new();
            for dpi in [96, 120, 144, 168, 192] {
                make_fonts(dpi);
                let d = |v: i32| v * dpi / 96;
                let (font, title, big) = (ui().font, ui().title, ui().big);
                // The minimum size, the default size and the smallest screens of the layout tests.
                for (cw, ch) in [(784, 611), (1084, 721), (837, 410), (1080, 538)] {
                    for panels in [false, true] {
                        let p = plan(d(cw), d(ch), dpi, panels);
                        let mut line = |what: &str, f: HFONT, text: &str, flags: u32, room: i32| {
                            let (w, _) = measure(f, text, flags, None);
                            if w > room {
                                cut.push(format!(
                                    "{cw}x{ch}@{dpi} panels={panels} {what} {text:?}: {w} > {room}"
                                ));
                            }
                        };
                        let plain = DT_NOPREFIX;
                        line("title", title, &label(ID_TITLE), plain, p.title.w);
                        if let Some(a) = p.sub {
                            line("subtitle", font, &label(ID_SUB), plain, a.w);
                        }
                        if let Some(a) = p.cap {
                            line("caption", font, &label(ID_CAP), plain, a.w);
                        }
                        for t in ["STARTING", "LIVE", "NO ADAPTER", "OFFLINE"] {
                            line("badge", font, t, plain, p.live.w - d(4));
                        }
                        let speed = if p.compact { title } else { big };
                        for t in [
                            speed_text(false, true, 0),
                            speed_text(false, false, 0),
                            speed_text(true, false, 100_000),
                        ] {
                            line("speed", speed, &t, plain, p.speed.w);
                        }
                        for t in [label(ID_COUNT), "999 included / 999 adapters".into()] {
                            line("count", font, &t, plain, p.count.w);
                        }
                        for t in ["All adapters", "Included", "Excluded"] {
                            // The rest of the drop-down is its arrow.
                            line("filter", font, t, plain, p.filter.w - d(30));
                        }
                        for (id, a) in [
                            (ID_REFRESH, p.refresh),
                            (ID_COPY, p.copy),
                            (ID_TOTRAY, p.to_tray),
                            (ID_EXIT, p.exit),
                        ] {
                            line("button", font, &label(id), 0, a.w - d(8));
                        }
                        for (id, a) in [ID_AUTO, ID_MIN, ID_DIAG].into_iter().zip(p.checks) {
                            // The box and its gap, as the dark look draws them.
                            line("checkbox", font, &label(id), 0, a.w - d(22));
                        }
                        for t in [
                            "Waiting for tray (see app.log) \u{b7} Settings unreadable (see app.log)",
                            "Tray ready \u{b7} 40px \u{b7} Settings were corrupt: defaults loaded",
                        ] {
                            line("tray status", font, t, plain, p.tray.w);
                        }

                        let mut block = |what: &str, text: &str, a: Area| {
                            let (w, h) = measure(font, text, DT_NOPREFIX, Some(a.w));
                            if w > a.w || h > a.h {
                                cut.push(format!(
                                    "{cw}x{ch}@{dpi} panels={panels} {what} {text:?}: {w}x{h} > {}x{}",
                                    a.w, a.h
                                ));
                            }
                        };
                        if let Some(a) = p.hint {
                            block("hint", &label(ID_HINT), a);
                        }
                        for t in [
                            adapter_line(false, 0, &[], true, Filter::All),
                            adapter_line(true, 0, &[], true, Filter::All),
                            adapter_line(true, 0, &[], true, Filter::Included),
                            adapter_line(true, 0, &[], false, Filter::All),
                            adapter_line(true, 999, &[], true, Filter::All),
                        ] {
                            block("adapter line", &t, p.adapter);
                        }
                    }
                }
            }
            assert!(cut.is_empty(), "{} cut off:\n{}", cut.len(), cut.join("\n"));
        }
    }

    fn adapter(name: &str, included: bool) -> Entry {
        Entry {
            id: format!("{{{name}}}"),
            name: name.into(),
            desc: format!("{name} adapter"),
            typ: 6,
            status: 1,
            in_octets: 0,
            included,
            mode: Mode::Automatic,
            reason: "",
        }
    }

    #[test]
    fn the_selected_adapter_stays_selected_when_the_rows_move() {
        unsafe {
            let host = Host::new();
            let list = ctl(
                host.hwnd,
                ID_LIST,
                w!("SysListView32"),
                w!(""),
                LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL,
                0,
            );
            assert!(!list.is_null());
            ui().entries = vec![adapter("a", true), adapter("b", false), adapter("c", true)];
            apply_view_keeping(None);
            assert_eq!(selected_id(), None);
            select_row(list, Some(1));
            assert_eq!(selected_id().as_deref(), Some("{b}"));
            let selection = || (selected_row(list), selected_id());
            let b_at = |row| (row, Some("{b}".to_string()));

            // A new snapshot in another order, as after a refresh.
            let sel = selected_id();
            ui().entries = vec![adapter("c", true), adapter("a", true), adapter("b", false)];
            apply_view_keeping(sel);
            assert_eq!(selection(), b_at(2));

            ui().sort = Some(Sort { col: 1, asc: true });
            apply_view();
            assert_eq!(selection(), b_at(1));

            ui().filter = Filter::Included;
            apply_view();
            assert_eq!(selected_id(), None, "the row left the view");
            assert_eq!(SendMessageW(list, LVM_GETITEMCOUNT, 0, 0), 2);
        }
    }

    #[test]
    fn list_text_is_cut_to_the_buffer_the_list_view_offers() {
        let _turn = turn();
        ui().entries = vec![adapter("Ethernet", true)];
        ui().view = vec![0];
        let ask = |row: i32, room: i32| {
            let mut buf = [0xFFFFu16; 16];
            unsafe {
                let mut di: NMLVDISPINFOW = zeroed();
                di.hdr.idFrom = ID_LIST as usize;
                di.hdr.code = LVN_GETDISPINFOW;
                di.item.mask = LVIF_TEXT;
                di.item.iItem = row;
                di.item.iSubItem = 1;
                di.item.pszText = buf.as_mut_ptr();
                di.item.cchTextMax = room;
                notify(&mut di as *mut _ as LPARAM);
            }
            buf
        };
        let expect = |text: &str| {
            let mut buf = [0xFFFFu16; 16];
            let w = wide(text);
            buf[..w.len()].copy_from_slice(&w);
            buf
        };
        assert_eq!(ask(0, 4), expect("Eth"));
        assert_eq!(ask(0, 9), expect("Ethernet"));
        assert_eq!(ask(0, 16), expect("Ethernet"));
        assert_eq!(ask(0, 1), expect(""));
        assert_eq!(ask(0, 0), [0xFFFF; 16]);
        assert_eq!(ask(7, 16), [0xFFFF; 16], "no such row");
        *ui() = Ui::new();
    }

    #[test]
    fn the_list_is_read_every_fifth_tick_or_when_the_count_changes() {
        let mut u = Ui::new();
        for tick in 1..LIST_REFRESH_TICKS {
            assert!(!list_due(&mut u, 0), "{tick}");
        }
        assert!(list_due(&mut u, 0));
        u.ticks = 0;
        assert!(list_due(&mut u, 1), "an adapter came");
        u.ticks = 0;
        assert!(!list_due(&mut u, 1));
        u.menu_open = true;
        assert!(!list_due(&mut u, 2), "never under an open menu");
        u.menu_open = false;
        assert!(list_due(&mut u, 2), "but right after it closes");
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ndt-rs-{}-window-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn settings_that_could_not_be_read_are_never_overwritten() {
        let _flags = Flags::lock();
        let dir = temp_dir("unreadable");
        // Reading a folder fails with something other than "not found".
        let loaded = SettingsService::new(dir.clone()).load();
        assert_eq!(loaded, Settings::new());
        assert!(LOAD_FAILED.load(Relaxed));
        assert_eq!(
            settings_problem(),
            Some("Settings unreadable (see app.log)")
        );
        let target = dir.join("settings.json");
        std::fs::write(&target, "keep me").unwrap();
        let service = SettingsService::new(target.clone());
        let refused = try_save(&loaded, &service).unwrap_err();
        assert!(refused.contains("not saved"), "{refused}");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep me");

        Flags::clear();
        SettingsService::new(dir.join("absent.json")).load();
        assert!(!LOAD_FAILED.load(Relaxed), "a missing file is fine");
        assert_eq!(settings_problem(), None);
        try_save(&loaded, &service).unwrap();
        assert_eq!(service.load(), loaded);
        // A plain write error is reported too.
        assert!(try_save(&loaded, &SettingsService::new(dir.clone())).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_settings_are_announced_but_can_be_saved_over() {
        let _flags = Flags::lock();
        let dir = temp_dir("corrupt");
        let target = dir.join("settings.json");
        std::fs::write(&target, "{").unwrap();
        let service = SettingsService::new(target);
        let loaded = service.load();
        assert_eq!(
            settings_problem(),
            Some("Settings were corrupt: defaults loaded")
        );
        try_save(&loaded, &service).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn include_exclude_and_automatic_change_that_adapter_only() {
        let mut base = Settings::new();
        base.adapter_overrides.insert("{other}".into(), false);
        let apply = |s: &Settings, mode| {
            let mut saved = None;
            let out = changed_override(s.clone(), "{id}".into(), mode, |ns| {
                saved = Some(ns.clone());
                true
            });
            assert_eq!(out, saved, "what is installed is what was saved");
            out.unwrap()
        };
        let included = apply(&base, Mode::Include);
        assert_eq!(included.adapter_overrides.get("{id}"), Some(&true));
        let excluded = apply(&included, Mode::Exclude);
        assert_eq!(excluded.adapter_overrides.get("{id}"), Some(&false));
        assert_eq!(excluded.adapter_overrides.get("{other}"), Some(&false));
        assert_eq!(apply(&excluded, Mode::Automatic), base);
        assert_eq!(
            changed_override(base, "{id}".into(), Mode::Include, |_| false),
            None
        );
    }

    #[derive(Default)]
    struct Run {
        value: Option<String>,
        writes: u32,
        fail_read: bool,
        /// Writes beyond this many fail.
        write_limit: Option<u32>,
    }

    #[derive(Clone, Default)]
    struct FakeRun(Rc<RefCell<Run>>);

    impl StartupStore for FakeRun {
        fn read(&self) -> io::Result<Option<String>> {
            let run = self.0.borrow();
            if run.fail_read {
                return Err(io::Error::from_raw_os_error(5));
            }
            Ok(run.value.clone())
        }
        fn write(&mut self, command: Option<&str>) -> io::Result<()> {
            let mut run = self.0.borrow_mut();
            if run.write_limit.is_some_and(|n| run.writes >= n) {
                return Err(io::Error::from_raw_os_error(5));
            }
            run.writes += 1;
            run.value = command.map(str::to_string);
            Ok(())
        }
    }

    const OURS: &str = r#""C:\x\ndt-rust-tray.exe""#;
    const THEIRS: &str = r#""C:\Net\NetworkDownloadTray.exe" --kept"#;

    fn startup(run: &FakeRun) -> WindowsStartup<FakeRun> {
        let exe = std::path::PathBuf::from(OURS.trim_matches('"'));
        WindowsStartup::with(run.clone(), Some(exe), |_| true)
    }

    fn run_with(value: Option<&str>) -> FakeRun {
        let run = FakeRun::default();
        run.0.borrow_mut().value = value.map(str::to_string);
        run
    }

    #[test]
    fn each_checkbox_changes_its_own_setting() {
        let run = run_with(Some(THEIRS));
        let click = |id, on| {
            let out = change_flag(id, on, Settings::new(), &mut startup(&run), |_| true);
            match out {
                FlagChange::Saved(s) => s,
                _ => panic!("not saved"),
            }
        };
        let mut want = Settings::new();
        want.start_minimized_to_tray = true;
        assert_eq!(click(ID_MIN, true), want);
        let mut want = Settings::new();
        want.show_diagnostics = false;
        assert_eq!(click(ID_DIAG, false), want);
        assert_eq!(
            run.0.borrow().writes,
            0,
            "only Start with Windows writes Run"
        );

        let mut want = Settings::new();
        want.auto_start_with_windows = true;
        assert_eq!(click(ID_AUTO, true), want);
        assert_eq!(run.0.borrow().value.as_deref(), Some(OURS));
        assert_eq!(click(ID_AUTO, false), Settings::new());
        assert_eq!(run.0.borrow().value, None);
    }

    #[test]
    fn a_failed_save_puts_the_previous_run_value_back() {
        for before in [Some(THEIRS), None] {
            for on in [true, false] {
                let run = run_with(before);
                let out = change_flag(ID_AUTO, on, Settings::new(), &mut startup(&run), |_| {
                    let now = run.0.borrow().value.clone();
                    assert_eq!(now.as_deref(), on.then_some(OURS), "Run is changed first");
                    false
                });
                assert!(matches!(out, FlagChange::NotSaved(None)));
                assert_eq!(run.0.borrow().value.as_deref(), before, "{on}");
            }
        }
        let run = run_with(Some(THEIRS));
        let out = change_flag(ID_MIN, true, Settings::new(), &mut startup(&run), |_| false);
        assert!(matches!(out, FlagChange::NotSaved(None)));
        assert_eq!(run.0.borrow().writes, 0);

        let run = run_with(Some(THEIRS));
        run.0.borrow_mut().write_limit = Some(1);
        let out = change_flag(ID_AUTO, true, Settings::new(), &mut startup(&run), |_| {
            false
        });
        assert!(
            matches!(out, FlagChange::NotSaved(Some(_))),
            "restore failed"
        );
    }

    #[test]
    fn nothing_is_saved_when_the_run_value_cannot_be_read_or_written() {
        let save = |_: &Settings| -> bool { panic!("must not save") };
        let run = run_with(Some(THEIRS));
        run.0.borrow_mut().fail_read = true;
        let out = change_flag(ID_AUTO, false, Settings::new(), &mut startup(&run), save);
        assert!(matches!(out, FlagChange::ReadStartupFailed(_)));
        assert_eq!(run.0.borrow().writes, 0);

        let run = run_with(Some(THEIRS));
        run.0.borrow_mut().write_limit = Some(0);
        let out = change_flag(ID_AUTO, true, Settings::new(), &mut startup(&run), save);
        assert!(matches!(out, FlagChange::ChangeStartupFailed(_)));
        assert_eq!(run.0.borrow().value.as_deref(), Some(THEIRS));
    }

    #[test]
    fn startup_box_is_ticked_only_for_this_copy() {
        let c = || "C:\\a.exe".to_string();
        assert!(!startup_view(&Registration::None).0);
        assert_eq!(startup_view(&Registration::ThisCopy(c())), (true, c()));
        let (on, text) = startup_view(&Registration::OtherCopy(c()));
        assert!(!on && text.starts_with("Registered for another copy"));
        assert!(text.ends_with(&c()));
    }

    // The real diagnostics window, never shown. Reads (never writes) the real Run value.
    #[test]
    fn closing_to_the_tray_frees_the_fonts_and_keeps_the_filter_and_widths() {
        let _turn = turn();
        unsafe {
            state().registered = true;
            create();
            let first = ui().hwnd;
            assert!(!first.is_null() && IsWindowVisible(first) == 0);
            SendMessageW(item(ID_FILTER), CB_SETCURSEL, 1, 0);
            command(ID_FILTER as WPARAM | (CBN_SELCHANGE as WPARAM) << 16);
            SendMessageW(item(ID_LIST), LVM_SETCOLUMNWIDTH, 8, 333);
            column_sized(8);
            let width = session().widths[8];
            assert!(width.is_some());
            let fonts = [ui().font, ui().big, ui().title];
            // GetObjectType still answers for a deleted font; GetObjectW does not.
            let alive = |f: HFONT| {
                let mut lf: LOGFONTW = zeroed();
                let size = size_of::<LOGFONTW>() as i32;
                GetObjectW(f, size, &mut lf as *mut _ as *mut c_void) != 0
            };
            assert!(fonts.iter().all(|&f| alive(f)));

            SendMessageW(first, WM_CLOSE, 0, 0);
            assert!(IsWindow(first) == 0 && ui().hwnd.is_null());
            assert!(!fonts.iter().any(|&f| alive(f)));

            create();
            assert!(!ui().hwnd.is_null());
            assert_eq!(ui().filter, Filter::Included);
            assert_eq!(SendMessageW(item(ID_FILTER), CB_GETCURSEL, 0, 0), 1);
            assert_eq!(session().widths[8], width);
            // The new list really got it back (within DPI rounding).
            let restored = SendMessageW(item(ID_LIST), LVM_GETCOLUMNWIDTH, 8, 0);
            assert!((restored - 333).abs() <= 1, "{restored}");
            // IDCANCEL, as sent for Esc while the filter list is closed.
            command(2);
            assert!(ui().hwnd.is_null());

            state().registered = false;
            *session() = Session {
                filter: Filter::All,
                sort: None,
                widths: [None; COLS],
            };
        }
    }
}
