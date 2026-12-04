//! Error log in `%LocalAppData%\NetworkDownloadTray\app.log` (the folder and rotation of the .NET `AppLog`).
use std::fmt::Display;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetSystemTime;

const MAX_BYTES: u64 = 256 * 1024;
const MAX_DETAIL: usize = 2_000;
const INTERVAL: Duration = Duration::from_secs(5);

/// Rate limit per operation; the file is bounded by rotating to `app.log.previous`.
struct Log {
    last: Mutex<Vec<(&'static str, Instant)>>,
}

impl Log {
    const fn new() -> Self {
        Log {
            last: Mutex::new(Vec::new()),
        }
    }

    /// False when the entry was rate limited or could not be written. A limited entry allocates nothing.
    fn write(
        &self,
        dir: &Path,
        operation: &'static str,
        detail: &dyn Display,
        now: Instant,
    ) -> bool {
        // Held across the write so two threads cannot rotate at once.
        let Ok(mut last) = self.last.lock() else {
            return false;
        };
        match last.iter_mut().find(|(op, _)| *op == operation) {
            Some((_, t)) if now.saturating_duration_since(*t) < INTERVAL => return false,
            Some((_, t)) => *t = now,
            None => last.push((operation, now)),
        }
        append(dir, operation, &detail.to_string()).is_ok()
    }
}

fn append(dir: &Path, operation: &str, detail: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("app.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        std::fs::rename(&path, dir.join("app.log.previous"))?;
    }
    let mut t: SYSTEMTIME = unsafe { core::mem::zeroed() };
    unsafe { GetSystemTime(&mut t) };
    let detail: String = detail.chars().take(MAX_DETAIL).collect();
    let line = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z [rust] {operation}: {detail}\n",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    );
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

#[cfg(not(test))]
fn folder() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(base).join("NetworkDownloadTray"))
}

// Tests never write into the user's real log. One shared folder, bounded by the rotation, so runs
// do not pile up folders in %TEMP%.
#[cfg(test)]
fn folder() -> Option<PathBuf> {
    Some(std::env::temp_dir().join("ndt-rs-test-applog"))
}

static LOG: Log = Log::new();

/// Never fails and never touches the window state: safe to call from anywhere.
pub fn error(operation: &'static str, detail: impl Display) {
    if let Some(dir) = folder() {
        LOG.write(&dir, operation, &detail, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ndt-rs-{}-log-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn each_operation_is_rate_limited_separately() {
        let dir = temp_dir("limit");
        let log = Log::new();
        let t = Instant::now();
        assert!(log.write(&dir, "A", &"first", t));
        assert!(!log.write(&dir, "A", &"too soon", t + Duration::from_secs(4)));
        assert!(log.write(&dir, "B", &"other", t));
        assert!(log.write(&dir, "A", &"later", t + INTERVAL));
        let text = std::fs::read_to_string(dir.join("app.log")).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert!(text.contains("[rust] A: first") && text.contains("[rust] B: other"));
        assert!(!text.contains("too soon"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_limited_entry_does_not_allocate() {
        let dir = temp_dir("alloc");
        let log = Log::new();
        let t = Instant::now();
        log.write(&dir, "A", &"first", t);
        let before = crate::alloc_count::get();
        assert!(!log.write(&dir, "A", &"again", t));
        assert_eq!(crate::alloc_count::get() - before, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_is_bounded() {
        let dir = temp_dir("rotate");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.log");
        std::fs::write(&path, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        std::fs::write(dir.join("app.log.previous"), "older").unwrap();
        let log = Log::new();
        assert!(log.write(&dir, "A", &"y".repeat(10_000), Instant::now()));
        assert!(std::fs::metadata(&path).unwrap().len() < MAX_DETAIL as u64 + 100);
        assert_eq!(
            std::fs::metadata(dir.join("app.log.previous"))
                .unwrap()
                .len(),
            MAX_BYTES + 1
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unwritable_folder_is_ignored() {
        let dir = temp_dir("blocked");
        std::fs::write(&dir, "a file, not a folder").unwrap();
        assert!(!Log::new().write(&dir, "A", &"x", Instant::now()));
        let _ = std::fs::remove_file(&dir);
    }
}
