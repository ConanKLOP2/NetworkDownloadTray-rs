//! Dark colours of the diagnostics window (the palette of the .NET app) and the drawing the common
//! controls cannot do themselves. Light and high contrast keep the native look and the system colours.
//! Nothing here owns a GDI object: fills go through the stock DC brush and pen.
use crate::layout::COLS;
use crate::model::{Badge, Sort, COLUMNS};
use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const fn rgb(v: u32) -> COLORREF {
    (v & 0xFF) << 16 | (v & 0xFF00) | v >> 16
}

pub const BG: COLORREF = rgb(0x0B1220);
pub const PANEL: COLORREF = rgb(0x111C2E);
const BORDER: COLORREF = rgb(0x263750);
pub const LIST_BG: COLORREF = rgb(0x0B1424);
const ROW: COLORREF = rgb(0x111C2E);
const ROW_ALT: COLORREF = rgb(0x152236);
pub const WHITE: COLORREF = rgb(0xFFFFFF);
pub const TEXT: COLORREF = rgb(0xF1F5F9);
pub const SECONDARY: COLORREF = rgb(0xCBD5E1);
pub const MUTED: COLORREF = rgb(0x94A3B8);
pub const ACCENT: COLORREF = rgb(0x7DD3FC);
const BUTTON: COLORREF = rgb(0x1E3A50);
const BUTTON_HOT: COLORREF = rgb(0x2A4C68);
const PRESSED: COLORREF = rgb(0x164E63);
const PRIMARY: COLORREF = rgb(0x0E7490);
const HEADER: COLORREF = rgb(0x1E293B);
const HEADER_LINE: COLORREF = rgb(0x334155);
const BOX_LINE: COLORREF = rgb(0x64748B);
const SELECTED: COLORREF = rgb(0x164E63);

/// (background, text) of the status badge.
pub fn badge_colours(badge: Badge) -> (COLORREF, COLORREF) {
    match badge {
        Badge::Live => (rgb(0x123B36), rgb(0x6EE7B7)),
        Badge::NoAdapter => (rgb(0x3F2D12), rgb(0xFCD34D)),
        Badge::Offline => (rgb(0x3F1D1D), rgb(0xFCA5A5)),
    }
}

pub unsafe fn fill(dc: HDC, rc: &RECT, colour: COLORREF) {
    SetDCBrushColor(dc, colour);
    FillRect(dc, rc, GetStockObject(DC_BRUSH) as HBRUSH);
}

pub unsafe fn frame(dc: HDC, rc: &RECT, colour: COLORREF) {
    SetDCBrushColor(dc, colour);
    FrameRect(dc, rc, GetStockObject(DC_BRUSH) as HBRUSH);
}

pub unsafe fn rounded(dc: HDC, rc: &RECT, radius: i32, face: COLORREF, line: COLORREF) {
    let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    let pen = SelectObject(dc, GetStockObject(DC_PEN));
    SetDCBrushColor(dc, face);
    SetDCPenColor(dc, line);
    RoundRect(dc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(dc, brush);
    SelectObject(dc, pen);
}

pub unsafe fn panel(dc: HDC, rc: &RECT, dpi: i32) {
    rounded(dc, rc, 14 * dpi / 96, PANEL, BORDER);
}

pub unsafe fn list_frame(dc: HDC, rc: &RECT) {
    frame(dc, rc, BORDER);
}

/// Answer to a `WM_CTLCOLOR*` message.
pub unsafe fn ctl_colour(dc: HDC, background: COLORREF, text: COLORREF) -> LRESULT {
    SetTextColor(dc, text);
    SetBkColor(dc, background);
    SetBkMode(dc, OPAQUE as _);
    SetDCBrushColor(dc, background);
    GetStockObject(DC_BRUSH) as LRESULT
}

/// Label of a button with its font, honouring the keyboard-cue state (underlines appear with Alt).
unsafe fn label(cd: &NMCUSTOMDRAW, rc: &mut RECT, flags: u32, colour: COLORREF) -> bool {
    let button = cd.hdr.hwndFrom;
    let mut text = [0u16; 64];
    let n = GetWindowTextW(button, text.as_mut_ptr(), text.len() as i32);
    let ui_state = SendMessageW(button, WM_QUERYUISTATE, 0, 0) as u32;
    let mut flags = flags | DT_SINGLELINE | DT_VCENTER;
    if ui_state & UISF_HIDEACCEL != 0 {
        flags |= DT_HIDEPREFIX;
    }
    let font = SendMessageW(button, WM_GETFONT, 0, 0) as HGDIOBJ;
    let old = SelectObject(cd.hdc, font);
    SetBkMode(cd.hdc, TRANSPARENT as _);
    SetTextColor(cd.hdc, colour);
    DrawTextW(cd.hdc, text.as_ptr(), n, rc, flags);
    SelectObject(cd.hdc, old);
    cd.uItemState & CDIS_FOCUS != 0 && ui_state & UISF_HIDEFOCUS == 0
}

pub unsafe fn draw_button(cd: &NMCUSTOMDRAW, dpi: i32, primary: bool) -> LRESULT {
    if cd.dwDrawStage != CDDS_PREPAINT {
        return CDRF_DODEFAULT as LRESULT;
    }
    let mut rc = cd.rc;
    fill(cd.hdc, &rc, BG);
    let face = if cd.uItemState & CDIS_SELECTED != 0 {
        PRESSED
    } else if cd.uItemState & CDIS_HOT != 0 {
        BUTTON_HOT
    } else if primary {
        PRIMARY
    } else {
        BUTTON
    };
    rounded(cd.hdc, &rc, 8 * dpi / 96, face, face);
    if label(cd, &mut rc, DT_CENTER, TEXT) {
        rounded_outline(cd.hdc, &cd.rc, 8 * dpi / 96);
    }
    CDRF_SKIPDEFAULT as LRESULT
}

unsafe fn rounded_outline(dc: HDC, rc: &RECT, radius: i32) {
    let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    let pen = SelectObject(dc, GetStockObject(DC_PEN));
    SetDCPenColor(dc, ACCENT);
    RoundRect(dc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(dc, brush);
    SelectObject(dc, pen);
}

pub unsafe fn draw_checkbox(cd: &NMCUSTOMDRAW, dpi: i32) -> LRESULT {
    if cd.dwDrawStage != CDDS_PREPAINT {
        return CDRF_DODEFAULT as LRESULT;
    }
    let d = |v: i32| v * dpi / 96;
    fill(cd.hdc, &cd.rc, PANEL);
    let on = SendMessageW(cd.hdr.hwndFrom, BM_GETCHECK, 0, 0) == BST_CHECKED as LRESULT;
    let side = d(14);
    let top = (cd.rc.top + cd.rc.bottom - side) / 2;
    let bx = RECT {
        left: cd.rc.left + d(1),
        top,
        right: cd.rc.left + d(1) + side,
        bottom: top + side,
    };
    let hot = cd.uItemState & (CDIS_HOT | CDIS_SELECTED) != 0;
    let (face, line) = match (on, hot) {
        (true, _) => (PRIMARY, ACCENT),
        (false, true) => (LIST_BG, ACCENT),
        (false, false) => (LIST_BG, BOX_LINE),
    };
    rounded(cd.hdc, &bx, d(4), face, line);
    if on {
        let pen = CreatePen(PS_SOLID, d(2).max(1), WHITE);
        let old = SelectObject(cd.hdc, pen as HGDIOBJ);
        let at = |x: i32, y: i32| POINT {
            x: bx.left + side * x / 14,
            y: bx.top + side * y / 14,
        };
        let tick = [at(3, 7), at(6, 10), at(11, 4)];
        Polyline(cd.hdc, tick.as_ptr(), tick.len() as i32);
        SelectObject(cd.hdc, old);
        DeleteObject(pen as HGDIOBJ);
    }
    let mut text = cd.rc;
    text.left = bx.right + d(7);
    if label(cd, &mut text, DT_LEFT, SECONDARY) {
        frame(cd.hdc, &cd.rc, ACCENT);
    }
    CDRF_SKIPDEFAULT as LRESULT
}

/// `NM_CUSTOMDRAW` of the list header (it arrives at the list view, not at the window).
pub unsafe fn draw_header(cd: &NMCUSTOMDRAW, dpi: i32, sort: Option<Sort>) -> LRESULT {
    let d = |v: i32| v * dpi / 96;
    let header = cd.hdr.hwndFrom;
    match cd.dwDrawStage {
        CDDS_PREPAINT => {
            fill(cd.hdc, &cd.rc, HEADER);
            (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as LRESULT
        }
        CDDS_ITEMPREPAINT => {
            let col = cd.dwItemSpec;
            let rc = cd.rc;
            let pressed = cd.uItemState & CDIS_SELECTED != 0;
            fill(cd.hdc, &rc, if pressed { BUTTON } else { HEADER });
            fill(
                cd.hdc,
                &RECT {
                    left: rc.right - 1,
                    ..rc
                },
                HEADER_LINE,
            );
            fill(
                cd.hdc,
                &RECT {
                    top: rc.bottom - 1,
                    ..rc
                },
                HEADER_LINE,
            );
            if col < COLS {
                let title: [u16; 32] = {
                    let mut t = [0; 32];
                    for (o, c) in t.iter_mut().zip(COLUMNS[col].0.encode_utf16().take(31)) {
                        *o = c;
                    }
                    t
                };
                let mut text = RECT {
                    left: rc.left + d(6),
                    right: rc.right - d(6),
                    ..rc
                };
                let old = SelectObject(cd.hdc, SendMessageW(header, WM_GETFONT, 0, 0) as HGDIOBJ);
                SetBkMode(cd.hdc, TRANSPARENT as _);
                SetTextColor(cd.hdc, ACCENT);
                DrawTextW(
                    cd.hdc,
                    title.as_ptr(),
                    -1,
                    &mut text,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(cd.hdc, old);
            }
            if let Some(s) = sort.filter(|s| s.col == col) {
                sort_arrow(cd.hdc, &rc, dpi, s.asc);
            }
            CDRF_SKIPDEFAULT as LRESULT
        }
        CDDS_POSTPAINT => {
            // The theme paints the strip after the last column light again.
            let mut right = 0;
            for i in 0..COLS {
                let mut r: RECT = zeroed();
                SendMessageW(header, HDM_GETITEMRECT, i, &mut r as *mut _ as LPARAM);
                right = right.max(r.right);
            }
            let mut rest: RECT = zeroed();
            GetClientRect(header, &mut rest);
            if right < rest.right {
                rest.left = right;
                fill(cd.hdc, &rest, HEADER);
            }
            CDRF_DODEFAULT as LRESULT
        }
        _ => CDRF_DODEFAULT as LRESULT,
    }
}

unsafe fn sort_arrow(dc: HDC, rc: &RECT, dpi: i32, up: bool) {
    let half = (4 * dpi / 96).max(3);
    let x = (rc.left + rc.right) / 2;
    let (tip, base) = if up {
        (rc.top + 1, rc.top + 1 + half)
    } else {
        (rc.top + 1 + half, rc.top + 1)
    };
    let points = [
        POINT {
            x: x - half,
            y: base,
        },
        POINT { x, y: tip },
        POINT {
            x: x + half,
            y: base,
        },
    ];
    let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    let pen = SelectObject(dc, GetStockObject(DC_PEN));
    SetDCBrushColor(dc, ACCENT);
    SetDCPenColor(dc, ACCENT);
    Polygon(dc, points.as_ptr(), points.len() as i32);
    SelectObject(dc, brush);
    SelectObject(dc, pen);
}

/// `NM_CUSTOMDRAW` of the list rows: alternating backgrounds and the selection colour.
pub unsafe fn draw_row(lp: LPARAM) -> LRESULT {
    let cd = &mut *(lp as *mut NMLVCUSTOMDRAW);
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as LRESULT,
        CDDS_ITEMPREPAINT => {
            let row = cd.nmcd.dwItemSpec;
            // CDIS_SELECTED is unreliable with LVS_SHOWSELALWAYS: ask the list.
            let selected = SendMessageW(
                cd.nmcd.hdr.hwndFrom,
                LVM_GETITEMSTATE,
                row,
                LVIS_SELECTED as LPARAM,
            ) != 0;
            if selected {
                cd.nmcd.uItemState &= !(CDIS_SELECTED | CDIS_HOT);
                cd.clrTextBk = SELECTED;
                cd.clrText = WHITE;
            } else {
                cd.clrTextBk = if row.is_multiple_of(2) { ROW } else { ROW_ALT };
                cd.clrText = SECONDARY;
            }
            CDRF_NEWFONT as LRESULT
        }
        _ => CDRF_DODEFAULT as LRESULT,
    }
}

pub unsafe fn list_colours(list: HWND, dark: bool) {
    let (back, text) = if dark {
        (LIST_BG, SECONDARY)
    } else {
        (GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_WINDOWTEXT))
    };
    SendMessageW(list, LVM_SETBKCOLOR, 0, back as LPARAM);
    SendMessageW(list, LVM_SETTEXTBKCOLOR, 0, back as LPARAM);
    SendMessageW(list, LVM_SETTEXTCOLOR, 0, text as LPARAM);
}

unsafe fn theme(h: HWND, dark: bool, name: &[u16]) {
    if !h.is_null() {
        SetWindowTheme(h, if dark { name.as_ptr() } else { null() }, null());
    }
}

unsafe fn style_bit(h: HWND, index: i32, bit: u32, on: bool) {
    let old = GetWindowLongW(h, index) as u32;
    let new = if on { old | bit } else { old & !bit };
    SetWindowLongW(h, index, new as i32);
    frame_changed(h);
}

unsafe fn frame_changed(h: HWND) {
    SetWindowPos(
        h,
        null_mut(),
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
    );
}

pub struct Targets {
    pub window: HWND,
    pub list: HWND,
    pub combo: HWND,
    pub badge: HWND,
}

/// Switches the title bar and the common controls between the dark and the native look.
pub unsafe fn apply(t: &Targets, dark: bool) {
    let flag = dark as i32;
    DwmSetWindowAttribute(
        t.window,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        &flag as *const i32 as *const _,
        size_of::<i32>() as u32,
    );
    theme(t.list, dark, w!("DarkMode_Explorer"));
    list_colours(t.list, dark);
    theme(
        SendMessageW(t.list, LVM_GETTOOLTIPS, 0, 0) as HWND,
        dark,
        w!("DarkMode_Explorer"),
    );
    let mut info: COMBOBOXINFO = zeroed();
    info.cbSize = size_of::<COMBOBOXINFO>() as u32;
    if GetComboBoxInfo(t.combo, &mut info) != 0 {
        theme(info.hwndList, dark, w!("DarkMode_Explorer"));
    }
    // The sunken 3D edges stay light, so the dark look draws its own flat frames.
    style_bit(t.list, GWL_EXSTYLE, WS_EX_CLIENTEDGE, !dark);
    style_bit(t.badge, GWL_STYLE, WS_BORDER, !dark);
    frame_changed(t.window);
    RedrawWindow(
        t.window,
        null(),
        null_mut(),
        RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME,
    );
}

/// One entry of the owner-drawn filter, in its field or its open list. Drawing it ourselves keeps the
/// text centred at the height of the buttons; the light look uses system colours only.
pub unsafe fn draw_combo_item(item: &DRAWITEMSTRUCT, dpi: i32, dark: bool) {
    let field = item.itemState & ODS_COMBOBOXEDIT != 0;
    if field && dark {
        // The dark field is painted as a whole by `draw_combo`.
        InvalidateRect(item.hwndItem, null(), 0);
        return;
    }
    let selected = !field && item.itemState & ODS_SELECTED != 0;
    let (background, text) = match (dark, selected) {
        (true, true) => (SELECTED, WHITE),
        (true, false) => (LIST_BG, TEXT),
        (false, true) => (
            GetSysColor(COLOR_HIGHLIGHT),
            GetSysColor(COLOR_HIGHLIGHTTEXT),
        ),
        (false, false) => (GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_WINDOWTEXT)),
    };
    fill(item.hDC, &item.rcItem, background);
    let mut rc = item.rcItem;
    rc.left += 4 * dpi / 96;
    combo_text(item.hwndItem, item.hDC, item.itemID as usize, &mut rc, text);
    if field && item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0 {
        SetTextColor(item.hDC, GetSysColor(COLOR_WINDOWTEXT));
        SetBkColor(item.hDC, GetSysColor(COLOR_WINDOW));
        DrawFocusRect(item.hDC, &item.rcItem);
    }
}

unsafe fn combo_text(combo: HWND, dc: HDC, index: usize, rc: &mut RECT, colour: COLORREF) {
    // CB_GETLBTEXT has no bound: only the short fixed filter names are ever added.
    let length = SendMessageW(combo, CB_GETLBTEXTLEN, index, 0);
    let mut text = [0u16; 32];
    if !(0..text.len() as LRESULT).contains(&length) {
        return;
    }
    SendMessageW(combo, CB_GETLBTEXT, index, text.as_mut_ptr() as LPARAM);
    let old = SelectObject(dc, SendMessageW(combo, WM_GETFONT, 0, 0) as HGDIOBJ);
    SetBkMode(dc, TRANSPARENT as _);
    SetTextColor(dc, colour);
    DrawTextW(
        dc,
        text.as_ptr(),
        length as i32,
        rc,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );
    SelectObject(dc, old);
}

/// `WM_PAINT` of the closed filter in the dark look: a flat button with a chevron.
pub unsafe fn draw_combo(combo: HWND, dpi: i32) {
    let d = |v: i32| v * dpi / 96;
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(combo, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(combo, &mut rc);
    fill(dc, &rc, BG);
    let cues = SendMessageW(combo, WM_QUERYUISTATE, 0, 0) as u32 & UISF_HIDEFOCUS == 0;
    let line = if cues && GetFocus() == combo {
        ACCENT
    } else {
        BUTTON
    };
    rounded(dc, &rc, d(8), BUTTON, line);
    let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
    if let Ok(i) = usize::try_from(selected) {
        let mut text = RECT {
            left: rc.left + d(8),
            right: rc.right - d(24),
            ..rc
        };
        combo_text(combo, dc, i, &mut text, TEXT);
    }
    let (x, y) = (rc.right - d(14), (rc.top + rc.bottom) / 2);
    let pen = SelectObject(dc, GetStockObject(DC_PEN));
    SetDCPenColor(dc, SECONDARY);
    let chevron = [
        POINT {
            x: x - d(4),
            y: y - d(2),
        },
        POINT { x, y: y + d(2) },
        POINT {
            x: x + d(4) + 1,
            y: y - d(2) - 1,
        },
    ];
    Polyline(dc, chevron.as_ptr(), chevron.len() as i32);
    SelectObject(dc, pen);
    EndPaint(combo, &ps);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_colorrefs() {
        assert_eq!(rgb(0x0B1220), 0x0020120B);
    }
}
