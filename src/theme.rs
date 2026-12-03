//! Taskbar and app themes. Read only; read at startup and on theme notifications, never on the sampling
//! tick.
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

fn personalize_is(value: &[u16], want: u32) -> bool {
    unsafe {
        let mut key: HKEY = null_mut();
        let path = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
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
    personalize_is(w!("SystemUsesLightTheme"), 1)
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
    dark_window(personalize_is(w!("AppsUseLightTheme"), 0), high_contrast())
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn reading_the_settings_does_not_fail() {
        let _ = (system_uses_light(), window_dark());
    }
}
