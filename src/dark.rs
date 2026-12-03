//! The dark look of the surfaces Windows draws itself: popup menus and our message boxes.
use crate::skin;
use core::mem::{size_of, transmute, zeroed};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering::Relaxed};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Controls::{NMCUSTOMDRAW, NMHDR, NM_CUSTOMDRAW};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// First build where uxtheme ordinal 135 is `SetPreferredAppMode` (Windows 10 1903).
const MENU_BUILD: u32 = 18362;
const MODE_DEFAULT: i32 = 0;
const MODE_FORCE_DARK: i32 = 2;

/// Whether menus were ever switched, so a light desktop never touches the undocumented exports.
static MENUS_DARK: AtomicBool = AtomicBool::new(false);
static HOOK: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(null_mut());

fn windows_build() -> u32 {
    type RtlGetVersion = unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32;
    unsafe {
        let ntdll = GetModuleHandleW(w!("ntdll.dll").as_ptr());
        let Some(f) = GetProcAddress(ntdll, c"RtlGetVersion".as_ptr().cast()) else {
            return 0;
        };
        let f: RtlGetVersion = transmute(f);
        let mut v: OSVERSIONINFOW = zeroed();
        v.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
        if f(&mut v) == 0 {
            v.dwBuildNumber
        } else {
            0
        }
    }
}

/// Call before `TrackPopupMenu`. Windows has no documented dark menu, so this uses the uxtheme
/// exports by ordinal; where they are missing the menu simply stays light.
pub unsafe fn prepare_menus(dark: bool) {
    if (!dark && !MENUS_DARK.load(Relaxed)) || windows_build() < MENU_BUILD {
        return;
    }
    let uxtheme = LoadLibraryExW(
        w!("uxtheme.dll").as_ptr(),
        null_mut(),
        LOAD_LIBRARY_SEARCH_SYSTEM32,
    );
    if uxtheme.is_null() {
        return;
    }
    let (Some(set_mode), Some(flush)) = (
        GetProcAddress(uxtheme, 135 as *const u8),
        GetProcAddress(uxtheme, 136 as *const u8),
    ) else {
        return;
    };
    let set_mode: unsafe extern "system" fn(i32) -> i32 = transmute(set_mode);
    let flush: unsafe extern "system" fn() = transmute(flush);
    set_mode(if dark { MODE_FORCE_DARK } else { MODE_DEFAULT });
    flush();
    MENUS_DARK.store(dark, Relaxed);
}

/// `MessageBoxW` that follows the dark look: the box is subclassed as it activates and paints its own
/// background, text and buttons. If the hook cannot be set the box is the normal light one.
pub unsafe fn message_box(owner: HWND, text: &[u16], caption: &[u16], flags: u32, dark: bool) {
    if dark {
        let hook = SetWindowsHookExW(WH_CBT, Some(cbt_proc), null_mut(), GetCurrentThreadId());
        HOOK.store(hook, Relaxed);
    }
    MessageBoxW(owner, text.as_ptr(), caption.as_ptr(), flags);
    unhook();
}

unsafe fn unhook() {
    let hook = HOOK.swap(null_mut(), Relaxed);
    if !hook.is_null() {
        UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn cbt_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HCBT_ACTIVATE as i32 {
        let h = wp as HWND;
        let mut class = [0u16; 8];
        let n = GetClassNameW(h, class.as_mut_ptr(), class.len() as i32) as usize;
        if class[..n] == w!("#32770")[..6] {
            unhook();
            // A real brush: the icon static paints through a memory DC, where the stock DC brush is white.
            let brush = CreateSolidBrush(skin::BG);
            if SetWindowSubclass(h, Some(box_proc), 3, brush as usize) == 0 {
                DeleteObject(brush as HGDIOBJ);
                return CallNextHookEx(null_mut(), code, wp, lp);
            }
            let on = 1i32;
            DwmSetWindowAttribute(
                h,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                &on as *const i32 as *const _,
                size_of::<i32>() as u32,
            );
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}

unsafe fn fill_client(h: HWND, dc: HDC) {
    let mut rc: RECT = zeroed();
    GetClientRect(h, &mut rc);
    skin::fill(dc, &rc, skin::BG);
}

unsafe extern "system" fn box_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    brush: usize,
) -> LRESULT {
    match msg {
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            skin::ctl_colour(wp as HDC, skin::BG, skin::TEXT);
            return brush as LRESULT;
        }
        WM_ERASEBKGND => {
            fill_client(h, wp as HDC);
            return 1;
        }
        // The box paints a white body and a grey button strip here.
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            fill_client(h, dc);
            EndPaint(h, &ps);
            return 0;
        }
        WM_NOTIFY if (*(lp as *const NMHDR)).code == NM_CUSTOMDRAW => {
            let dpi = GetDpiForWindow(h) as i32;
            return skin::draw_button(&*(lp as *const NMCUSTOMDRAW), dpi, false);
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(h, Some(box_proc), id);
            DeleteObject(brush as HGDIOBJ);
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_running_windows_build_is_read() {
        assert!(windows_build() >= 10240);
    }
}
