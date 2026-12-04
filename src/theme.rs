//! Taskbar and app themes. Read only, and never on the sampling tick.
use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETHIGHCONTRAST};

/// A REG_DWORD equal to `want`; anything else (other type, size or value) is not.
fn is_dword(typ: u32, data: &[u8], want: u32) -> bool {
    typ == REG_DWORD && data == want.to_le_bytes()
}

fn personalize() -> &'static [u16] {
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
}

/// Whether HKCU `path` (NUL-terminated, like `value`) holds DWORD `want` under `value`.
fn value_is(path: &[u16], value: &[u16], want: u32) -> bool {
    unsafe {
        let mut key: HKEY = null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let mut typ = 0;
        let mut data = [0u8; 4];
        let mut len = data.len() as u32;
        let rc = RegQueryValueExW(
            key,
            value.as_ptr(),
            null(),
            &mut typ,
            data.as_mut_ptr(),
            &mut len,
        );
        RegCloseKey(key);
        rc == ERROR_SUCCESS && is_dword(typ, &data[..(len as usize).min(4)], want)
    }
}

/// `SystemUsesLightTheme` (the taskbar). Only DWORD 1 is light; errors mean dark.
pub fn system_uses_light() -> bool {
    taskbar_light(personalize())
}

fn taskbar_light(path: &[u16]) -> bool {
    value_is(path, w!("SystemUsesLightTheme"), 1)
}

fn apps_dark(path: &[u16]) -> bool {
    value_is(path, w!("AppsUseLightTheme"), 0)
}

fn high_contrast() -> bool {
    unsafe {
        let mut hc: HIGHCONTRASTW = zeroed();
        hc.cbSize = size_of::<HIGHCONTRASTW>() as u32;
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            &mut hc as *mut _ as *mut _,
            0,
        ) != 0
            && hc.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}

/// High contrast always keeps the system colours.
fn dark_window(apps_dark: bool, high_contrast: bool) -> bool {
    apps_dark && !high_contrast
}

/// Whether the diagnostics window draws itself dark: `AppsUseLightTheme` is DWORD 0 (Windows is light
/// when the value is missing) and high contrast is off.
pub fn window_dark() -> bool {
    dark_window(apps_dark(personalize()), high_contrast())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempKey;

    #[test]
    fn only_an_exact_dword_matches() {
        assert!(is_dword(REG_DWORD, &[1, 0, 0, 0], 1));
        assert!(is_dword(REG_DWORD, &[0, 0, 0, 0], 0));
        for (typ, data) in [
            (REG_DWORD, &[0u8, 0, 0, 0][..]),
            (REG_DWORD, &[2, 0, 0, 0]),
            (REG_DWORD, &[1, 0, 0, 1]),
            (REG_DWORD, &[1]),
            (REG_DWORD, &[]),
            (REG_SZ, &[1, 0, 0, 0]),
            (REG_BINARY, &[1, 0, 0, 0]),
        ] {
            assert!(!is_dword(typ, data, 1), "{typ} {data:?}");
        }
    }

    #[test]
    fn high_contrast_keeps_system_colours() {
        assert!(dark_window(true, false));
        assert!(!dark_window(true, true));
        assert!(!dark_window(false, false));
    }

    #[test]
    fn the_taskbar_and_the_window_follow_their_own_values() {
        let key = TempKey::new("theme");
        let state = || (taskbar_light(&key.path), apps_dark(&key.path));
        assert_eq!(
            state(),
            (false, false),
            "missing: dark taskbar, light window"
        );
        key.set("SystemUsesLightTheme", REG_DWORD, &1u32.to_le_bytes());
        assert_eq!(state(), (true, false));
        key.set("AppsUseLightTheme", REG_DWORD, &0u32.to_le_bytes());
        assert_eq!(state(), (true, true));
        key.set("SystemUsesLightTheme", REG_DWORD, &0u32.to_le_bytes());
        key.set("AppsUseLightTheme", REG_DWORD, &1u32.to_le_bytes());
        assert_eq!(state(), (false, false));
        key.set("SystemUsesLightTheme", REG_BINARY, &1u32.to_le_bytes());
        key.set("AppsUseLightTheme", REG_BINARY, &0u32.to_le_bytes());
        assert_eq!(state(), (false, false));
    }

    // Read-only. The comparison alone says little on a dark taskbar, so the key is pinned too.
    #[test]
    fn the_taskbar_probe_reads_the_personalize_key() {
        let path = crate::test_support::wide(
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        );
        assert_eq!(personalize(), &path[..]);
        assert_eq!(system_uses_light(), taskbar_light(&path));
    }
}
