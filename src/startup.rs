use core::ptr::{null, null_mut};
use std::io;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;

/// The HKCU Run value, behind a trait so tests use a fake.
pub trait StartupStore {
    /// `Ok(None)` means the value is absent; access/query failures are `Err`.
    fn read(&self) -> io::Result<Option<String>>;
    fn write(&mut self, command: Option<&str>) -> io::Result<()>;
}

fn run_key() -> *const u16 {
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run").as_ptr()
}

fn app_name() -> *const u16 {
    w!("NetworkDownloadTray").as_ptr()
}

pub struct RegistryStartupStore;

fn check(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

impl StartupStore for RegistryStartupStore {
    fn read(&self) -> io::Result<Option<String>> {
        unsafe { read_value(run_key(), app_name()) }
    }

    fn write(&mut self, command: Option<&str>) -> io::Result<()> {
        unsafe { write_value(run_key(), app_name(), command) }
    }
}

/// A string value under HKCU; `path` and `name` are NUL-terminated. Absent or not a string is `None`.
unsafe fn read_value(path: *const u16, name: *const u16) -> io::Result<Option<String>> {
    let mut key: HKEY = null_mut();
    match RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, KEY_QUERY_VALUE, &mut key) {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        rc => return Err(io::Error::from_raw_os_error(rc as i32)),
    }
    let mut typ = 0;
    let mut len = 0u32;
    let mut buf: Vec<u16> = Vec::new();
    let mut rc = RegQueryValueExW(key, name, null(), &mut typ, null_mut(), &mut len);
    if rc == ERROR_SUCCESS {
        buf.resize((len as usize).div_ceil(2), 0);
        len = (buf.len() * 2) as u32;
        rc = RegQueryValueExW(
            key,
            name,
            null(),
            &mut typ,
            buf.as_mut_ptr() as *mut u8,
            &mut len,
        );
    }
    RegCloseKey(key);
    if rc == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(rc)?;
    if typ != REG_SZ && typ != REG_EXPAND_SZ {
        return Ok(None);
    }
    buf.truncate(len as usize / 2);
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok(Some(String::from_utf16_lossy(&buf[..end])))
}

/// Writes (creating the key) or, for `None`, deletes a REG_SZ value under HKCU.
unsafe fn write_value(path: *const u16, name: *const u16, command: Option<&str>) -> io::Result<()> {
    let mut key: HKEY = null_mut();
    check(RegCreateKeyExW(
        HKEY_CURRENT_USER,
        path,
        0,
        null(),
        REG_OPTION_NON_VOLATILE,
        KEY_SET_VALUE,
        null(),
        &mut key,
        null_mut(),
    ))?;
    let rc = match command {
        None => match RegDeleteValueW(key, name) {
            ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
            rc => rc,
        },
        Some(c) => {
            let v: Vec<u16> = c.encode_utf16().chain([0]).collect();
            RegSetValueExW(
                key,
                name,
                0,
                REG_SZ,
                v.as_ptr() as *const u8,
                (v.len() * 2) as u32,
            )
        }
    };
    RegCloseKey(key);
    check(rc)
}

/// What the Run value (shared with the .NET app, same value name) points at.
#[derive(Debug, PartialEq, Eq)]
pub enum Registration {
    None,
    ThisCopy(String),
    OtherCopy(String),
}

/// Port of the .NET `WindowsStartupService`; the registered command is the quoted exe path, no arguments.
pub struct WindowsStartup<S: StartupStore> {
    store: S,
    exe: Option<PathBuf>,
    exists: fn(&Path) -> bool,
}

impl WindowsStartup<RegistryStartupStore> {
    pub fn system() -> Self {
        Self::with(RegistryStartupStore, std::env::current_exe().ok(), |p| {
            p.is_file()
        })
    }
}

impl<S: StartupStore> WindowsStartup<S> {
    pub(crate) fn with(store: S, exe: Option<PathBuf>, exists: fn(&Path) -> bool) -> Self {
        WindowsStartup { store, exe, exists }
    }

    pub fn registered_command(&self) -> io::Result<Option<String>> {
        self.store.read()
    }

    /// Whether Windows sign-in starts this executable or another one (the .NET app, another folder).
    pub fn registration(&self) -> io::Result<Registration> {
        let command = match self.registered_command()? {
            Some(c) if !c.trim().is_empty() => c,
            _ => return Ok(Registration::None),
        };
        let c = command.trim();
        let target = c
            .strip_prefix('"')
            .map_or(c, |t| t.split('"').next().unwrap_or(t));
        let ours = self
            .exe
            .as_deref()
            .and_then(Path::to_str)
            .is_some_and(|e| e.to_lowercase() == target.to_lowercase());
        Ok(if ours {
            Registration::ThisCopy(command)
        } else {
            Registration::OtherCopy(command)
        })
    }

    pub fn is_enabled(&self) -> io::Result<bool> {
        Ok(self
            .registered_command()?
            .is_some_and(|c| !c.trim().is_empty()))
    }

    /// Puts back the exact registry command captured earlier (or removes the value).
    pub fn restore(&mut self, command: Option<String>) -> io::Result<()> {
        self.store.write(command.as_deref())
    }

    pub fn set_enabled(&mut self, enabled: bool) -> io::Result<()> {
        if !enabled {
            return self.store.write(None);
        }
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidInput, m.to_string());
        let path = self
            .exe
            .as_deref()
            .ok_or_else(|| bad("Process path is unavailable."))?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let is_exe = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if !path.is_absolute()
            || !(self.exists)(path)
            || !is_exe
            || name.eq_ignore_ascii_case("dotnet.exe")
        {
            return Err(bad(concat!(
                "Run the published ",
                env!("CARGO_PKG_NAME"),
                ".exe before enabling startup."
            )));
        }
        let command = format!("\"{}\"", path.display());
        self.store.write(Some(&command))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{wide, TempKey};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<Option<String>>>);

    impl StartupStore for Fake {
        fn read(&self) -> io::Result<Option<String>> {
            Ok(self.0.borrow().clone())
        }
        fn write(&mut self, c: Option<&str>) -> io::Result<()> {
            *self.0.borrow_mut() = c.map(str::to_string);
            Ok(())
        }
    }

    fn svc(fake: &Fake, exe: Option<&str>) -> WindowsStartup<Fake> {
        WindowsStartup::with(fake.clone(), exe.map(PathBuf::from), |_| true)
    }

    #[test]
    fn restore_puts_back_the_exact_previous_command() {
        let fake = Fake::default();
        let dotnet = String::from("\"C:/old/NetworkDownloadTray.exe\"");
        *fake.0.borrow_mut() = Some(dotnet.clone());
        let mut s = svc(&fake, Some("C:/rust/ndt-rust-tray.exe"));
        s.set_enabled(false).unwrap();
        s.restore(Some(dotnet.clone())).unwrap();
        assert_eq!(fake.read().unwrap(), Some(dotnet));
        s.restore(None).unwrap();
        assert_eq!(fake.read().unwrap(), None);
    }

    #[test]
    fn enable_writes_quoted_exe_path_and_disable_clears_it() {
        let fake = Fake::default();
        let mut s = svc(&fake, Some(r"C:\Program Files\NDT\NetworkDownloadTray.exe"));
        assert!(!s.is_enabled().unwrap());
        s.set_enabled(true).unwrap();
        assert!(s.is_enabled().unwrap());
        assert_eq!(
            fake.read().unwrap().as_deref(),
            Some(r#""C:\Program Files\NDT\NetworkDownloadTray.exe""#)
        );
        s.set_enabled(false).unwrap();
        assert!(!s.is_enabled().unwrap() && fake.read().unwrap().is_none());
        s.set_enabled(false).unwrap();
    }

    #[test]
    fn registration_tells_this_copy_from_another() {
        let fake = Fake::default();
        let s = svc(&fake, Some(r"C:\Rust\ndt-rust-tray.exe"));
        let set = |c: &str| *fake.0.borrow_mut() = Some(c.to_string());
        assert_eq!(s.registration().unwrap(), Registration::None);
        set("  ");
        assert_eq!(s.registration().unwrap(), Registration::None);
        for own in [
            r#""c:\rust\NDT-RUST-TRAY.exe""#,
            r"C:\Rust\ndt-rust-tray.exe",
        ] {
            set(own);
            assert_eq!(
                s.registration().unwrap(),
                Registration::ThisCopy(own.into())
            );
        }
        for other in [
            r#""C:\Net\NetworkDownloadTray.exe""#,
            r#""C:\Rust\ndt-rust-tray.exe.old""#,
        ] {
            set(other);
            assert_eq!(
                s.registration().unwrap(),
                Registration::OtherCopy(other.into())
            );
        }
    }

    #[test]
    fn the_enable_error_names_this_executable() {
        let e = svc(&Fake::default(), Some(r"C:\x\app.dll"))
            .set_enabled(true)
            .unwrap_err();
        assert_eq!(
            e.to_string(),
            "Run the published ndt-rust-tray.exe before enabling startup."
        );
    }

    #[test]
    fn blank_registered_command_is_not_enabled() {
        let fake = Fake(Rc::new(RefCell::new(Some("  ".into()))));
        assert!(!svc(&fake, None).is_enabled().unwrap());
    }

    #[test]
    fn invalid_paths_are_rejected_and_leave_store_untouched() {
        let fake = Fake::default();
        for exe in [
            None,
            Some(r"NetworkDownloadTray.exe"),
            Some(r"C:\x\app.dll"),
            Some(r"C:\Program Files\dotnet\DOTNET.EXE"),
        ] {
            assert!(svc(&fake, exe).set_enabled(true).is_err(), "{exe:?}");
        }
        let mut missing = WindowsStartup::with(
            fake.clone(),
            Some(PathBuf::from(r"C:\x\NetworkDownloadTray.exe")),
            |_| false,
        );
        assert!(missing.set_enabled(true).is_err());
        assert!(fake.read().unwrap().is_none());
    }

    struct Denied;

    impl StartupStore for Denied {
        fn read(&self) -> io::Result<Option<String>> {
            Err(io::Error::from_raw_os_error(5))
        }
        fn write(&mut self, _: Option<&str>) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn read_failure_is_an_error_not_absence() {
        let s = WindowsStartup::with(Denied, None, |_| true);
        assert!(s.registered_command().is_err());
        assert!(s.is_enabled().is_err());
    }

    // Read-only: pins the key and value name of the real store, shared with the .NET app.
    #[test]
    fn the_real_store_reads_the_shared_run_value() {
        let text = |mut p: *const u16| {
            let mut units = Vec::new();
            unsafe {
                while *p != 0 {
                    units.push(*p);
                    p = p.add(1);
                }
            }
            String::from_utf16(&units).unwrap()
        };
        assert_eq!(
            text(run_key()),
            r"Software\Microsoft\Windows\CurrentVersion\Run"
        );
        assert_eq!(text(app_name()), "NetworkDownloadTray");
        let direct = unsafe {
            read_value(
                wide(r"Software\Microsoft\Windows\CurrentVersion\Run").as_ptr(),
                wide("NetworkDownloadTray").as_ptr(),
            )
        };
        assert_eq!(RegistryStartupStore.read().unwrap(), direct.unwrap());
    }

    #[test]
    fn registry_values_are_written_and_read_back_exactly() {
        let key = TempKey::new("startup");
        let name = wide("Value");
        let read = || unsafe { read_value(key.path.as_ptr(), name.as_ptr()) }.unwrap();
        let write = |c: Option<&str>| unsafe { write_value(key.path.as_ptr(), name.as_ptr(), c) };
        assert_eq!(read(), None, "no key yet");
        write(None).unwrap();
        assert_eq!(read(), None, "no value yet");

        let command = "\"C:\\Th\u{1b0} m\u{1ee5}c \u{1F600}\\ndt-rust-tray.exe\"";
        write(Some(command)).unwrap();
        assert_eq!(read().as_deref(), Some(command));
        let expected: Vec<u8> = wide(command).iter().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(key.raw("Value"), (REG_SZ, expected));

        write(None).unwrap();
        assert_eq!(read(), None);
        write(None).unwrap();
    }

    #[test]
    fn registry_strings_of_other_writers_are_understood() {
        let key = TempKey::new("startup-raw");
        let name = wide("Value");
        let read = || unsafe { read_value(key.path.as_ptr(), name.as_ptr()) }.unwrap();
        let bytes = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        key.set("Value", REG_EXPAND_SZ, &bytes("%TEMP%\\a.exe\0"));
        assert_eq!(read().as_deref(), Some("%TEMP%\\a.exe"));
        key.set("Value", REG_SZ, &bytes("unterminated"));
        assert_eq!(read().as_deref(), Some("unterminated"));
        key.set("Value", REG_SZ, &bytes("first\0second\0"));
        assert_eq!(read().as_deref(), Some("first"));
        key.set("Value", REG_SZ, &[]);
        assert_eq!(read().as_deref(), Some(""));
        key.set("Value", REG_DWORD, &1u32.to_le_bytes());
        assert_eq!(read(), None);
    }
}
