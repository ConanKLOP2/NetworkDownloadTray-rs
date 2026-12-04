//! Test-only helpers.
use core::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::*;

const PARENT: &str = "Software\\NetworkDownloadTray.Tests";

static REGISTRY: Mutex<()> = Mutex::new(());

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// A uniquely named key under HKCU\Software\NetworkDownloadTray.Tests, deleted on drop. Not created
/// until something writes to it.
pub struct TempKey {
    pub path: Vec<u16>,
    _turn: MutexGuard<'static, ()>,
}

impl TempKey {
    pub fn new(tag: &str) -> TempKey {
        let turn = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        TempKey {
            path: wide(&format!("{PARENT}\\{tag}-{}-{nanos}", std::process::id())),
            _turn: turn,
        }
    }

    pub fn set(&self, name: &str, typ: u32, data: &[u8]) {
        unsafe {
            let mut key: HKEY = null_mut();
            let rc = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                self.path.as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            );
            assert_eq!(rc, ERROR_SUCCESS);
            let rc = RegSetValueExW(
                key,
                wide(name).as_ptr(),
                0,
                typ,
                data.as_ptr(),
                data.len() as u32,
            );
            RegCloseKey(key);
            assert_eq!(rc, ERROR_SUCCESS);
        }
    }

    /// Type and bytes of a value that must exist.
    pub fn raw(&self, name: &str) -> (u32, Vec<u8>) {
        unsafe {
            let mut typ = 0;
            let mut data = vec![0u8; 4096];
            let mut len = data.len() as u32;
            let rc = RegGetValueW(
                HKEY_CURRENT_USER,
                self.path.as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_ANY | RRF_NOEXPAND,
                &mut typ,
                data.as_mut_ptr().cast(),
                &mut len,
            );
            assert_eq!(rc, ERROR_SUCCESS);
            data.truncate(len as usize);
            (typ, data)
        }
    }
}

impl Drop for TempKey {
    fn drop(&mut self) {
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, self.path.as_ptr());
            // Only succeeds once the parent has no keys left.
            RegDeleteKeyW(HKEY_CURRENT_USER, wide(PARENT).as_ptr());
        }
    }
}
