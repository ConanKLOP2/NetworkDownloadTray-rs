use crate::applog;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Same JSON shape as the .NET `AppSettings` (PascalCase, case-sensitive on read).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub adapter_overrides: BTreeMap<String, bool>,
    pub auto_start_with_windows: bool,
    pub start_minimized_to_tray: bool,
    pub show_diagnostics: bool,
}

impl Settings {
    pub const fn new() -> Self {
        Settings {
            adapter_overrides: BTreeMap::new(),
            auto_start_with_windows: false,
            start_minimized_to_tray: false,
            show_diagnostics: true,
        }
    }
}

/// Set when an existing settings file could not be read, or was corrupt and could not be backed up:
/// the in-memory defaults must never overwrite it.
pub static LOAD_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set when a corrupt settings file was replaced by defaults (the window says so).
pub static LOAD_CORRUPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Like .NET `File.ReadAllText`: honors UTF-8 / UTF-16 BOMs, otherwise UTF-8.
fn decode(bytes: &[u8]) -> Option<String> {
    let utf16 = |b: &[u8], le: bool| {
        if !b.len().is_multiple_of(2) {
            return None;
        }
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16(&units).ok()
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).ok(),
        _ => String::from_utf8(bytes.to_vec()).ok(),
    }
}

pub struct SettingsService {
    path: PathBuf,
}

impl SettingsService {
    /// `%AppData%\NetworkDownloadTray\settings.json`.
    pub fn default_path() -> PathBuf {
        let mut p = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default());
        p.push("NetworkDownloadTray");
        p.push("settings.json");
        p
    }

    pub fn new(path: PathBuf) -> Self {
        SettingsService { path }
    }

    /// Missing, unreadable or corrupt files give defaults; a corrupt file is copied to `<name>.corrupt` first.
    pub fn load(&self) -> Settings {
        let bytes = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    LOAD_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
                    applog::error(
                        "Read settings",
                        format_args!("{}: {e}", self.path.display()),
                    );
                }
                return Settings::new();
            }
        };
        match decode(&bytes).as_deref().and_then(parse) {
            Some(s) => s,
            None => {
                let mut name = self.path.clone().into_os_string();
                name.push(".corrupt");
                let backup = match std::fs::copy(&self.path, name) {
                    Ok(_) => "backed up to .corrupt".to_string(),
                    Err(e) => {
                        LOAD_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
                        format!("backup failed: {e}")
                    }
                };
                LOAD_CORRUPT.store(true, std::sync::atomic::Ordering::Relaxed);
                let path = self.path.display();
                applog::error(
                    "Parse settings",
                    format_args!("{path} is corrupt, using defaults; {backup}"),
                );
                Settings::new()
            }
        }
    }

    /// Temp file in the same directory, flushed to disk, then renamed over the target.
    pub fn save(&self, settings: &Settings) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut name = self.path.clone().into_os_string();
        name.push(format!(
            ".{}-{}.tmp",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let tmp = Path::new(&name);
        let result = (|| {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(tmp)?;
            f.write_all(serialize(settings).as_bytes())?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(tmp, &self.path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }
}

fn serialize(s: &Settings) -> String {
    let mut o = String::from("{\r\n  \"AdapterOverrides\": {");
    for (i, (k, v)) in s.adapter_overrides.iter().enumerate() {
        o.push_str(if i == 0 { "\r\n    " } else { ",\r\n    " });
        quote(&mut o, k);
        o.push_str(if *v { ": true" } else { ": false" });
    }
    if !s.adapter_overrides.is_empty() {
        o.push_str("\r\n  ");
    }
    let b = |v: bool| if v { "true" } else { "false" };
    o.push_str(&format!(
        "}},\r\n  \"AutoStartWithWindows\": {},\r\n  \"StartMinimizedToTray\": {},\r\n  \"ShowDiagnostics\": {}\r\n}}",
        b(s.auto_start_with_windows),
        b(s.start_minimized_to_tray),
        b(s.show_diagnostics)
    ));
    o
}

fn quote(o: &mut String, s: &str) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04X}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
}

/// None = what System.Text.Json would reject (syntax error, wrong type, trailing data, depth > 64).
fn parse(text: &str) -> Option<Settings> {
    let mut p = Parser {
        b: text.as_bytes(),
        i: 0,
        depth: 0,
    };
    let mut s = Settings::new();
    p.ws();
    if p.lit(b"null") {
        p.end()?;
        return Some(s);
    }
    p.object(|p, key| {
        match key.as_str() {
            "AdapterOverrides" => {
                s.adapter_overrides.clear();
                if !p.lit(b"null") {
                    let map = &mut s.adapter_overrides;
                    p.object(|p, k| {
                        map.insert(k, p.boolean()?);
                        Some(())
                    })?;
                }
            }
            "AutoStartWithWindows" => s.auto_start_with_windows = p.boolean()?,
            "StartMinimizedToTray" => s.start_minimized_to_tray = p.boolean()?,
            "ShowDiagnostics" => s.show_diagnostics = p.boolean()?,
            _ => p.skip()?,
        }
        Some(())
    })?;
    p.end()?;
    Some(s)
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    depth: u32,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while matches!(self.b.get(self.i), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.i += 1;
        }
    }

    fn end(&mut self) -> Option<()> {
        self.ws();
        (self.i == self.b.len()).then_some(())
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.b.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        let hit = self.peek() == Some(c);
        self.i += hit as usize;
        hit
    }

    fn lit(&mut self, word: &[u8]) -> bool {
        self.ws();
        let hit = self.b[self.i..].starts_with(word);
        self.i += word.len() * hit as usize;
        hit
    }

    fn boolean(&mut self) -> Option<bool> {
        if self.lit(b"true") {
            Some(true)
        } else if self.lit(b"false") {
            Some(false)
        } else {
            None
        }
    }

    fn nest(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= 64).then_some(())
    }

    fn object(&mut self, mut each: impl FnMut(&mut Self, String) -> Option<()>) -> Option<()> {
        if !self.eat(b'{') {
            return None;
        }
        self.nest()?;
        if !self.eat(b'}') {
            loop {
                let key = self.string()?;
                if !self.eat(b':') {
                    return None;
                }
                each(self, key)?;
                if self.eat(b'}') {
                    break;
                }
                if !self.eat(b',') {
                    return None;
                }
            }
        }
        self.depth -= 1;
        Some(())
    }

    fn skip(&mut self) -> Option<()> {
        match self.peek()? {
            b'{' => self.object(|p, _| p.skip()),
            b'[' => {
                self.i += 1;
                self.nest()?;
                if !self.eat(b']') {
                    loop {
                        self.skip()?;
                        if self.eat(b']') {
                            break;
                        }
                        if !self.eat(b',') {
                            return None;
                        }
                    }
                }
                self.depth -= 1;
                Some(())
            }
            b'"' => self.string().map(drop),
            _ if self.lit(b"true") || self.lit(b"false") || self.lit(b"null") => Some(()),
            _ => self.number(),
        }
    }

    fn number(&mut self) -> Option<()> {
        let digits = |p: &mut Self| {
            let start = p.i;
            while matches!(p.b.get(p.i), Some(b'0'..=b'9')) {
                p.i += 1;
            }
            p.i - start
        };
        self.i += (self.b.get(self.i) == Some(&b'-')) as usize;
        if self.b.get(self.i) == Some(&b'0') {
            self.i += 1;
        } else if digits(self) == 0 {
            return None;
        }
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            if digits(self) == 0 {
                return None;
            }
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            self.i += matches!(self.b.get(self.i), Some(b'+' | b'-')) as usize;
            if digits(self) == 0 {
                return None;
            }
        }
        Some(())
    }

    fn hex4(&mut self) -> Option<u32> {
        let h = self.b.get(self.i..self.i + 4)?;
        self.i += 4;
        h.iter()
            .try_fold(0u32, |a, &c| Some(a * 16 + (c as char).to_digit(16)?))
    }

    fn string(&mut self) -> Option<String> {
        if self.peek() != Some(b'"') {
            return None;
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                0..=0x1F => return None,
                b'\\' => {
                    let e = *self.b.get(self.i)?;
                    self.i += 1;
                    let ch = match e {
                        b'"' | b'\\' | b'/' => e as char,
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let cp = if (0xD800..0xDC00).contains(&hi)
                                && self.b[self.i..].starts_with(b"\\u")
                            {
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..0xE000).contains(&lo) {
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    return None;
                                }
                            } else {
                                hi
                            };
                            char::from_u32(cp).unwrap_or('\u{FFFD}')
                        }
                        _ => return None,
                    };
                    out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                }
                _ => out.push(c),
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    /// Held by every test that makes `load` set `LOAD_FAILED` or `LOAD_CORRUPT`; both start and end clear.
    pub(crate) struct Flags {
        _turn: std::sync::MutexGuard<'static, ()>,
    }

    impl Flags {
        pub(crate) fn lock() -> Flags {
            static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            Flags::clear();
            Flags { _turn: turn }
        }

        pub(crate) fn clear() {
            LOAD_FAILED.store(false, Relaxed);
            LOAD_CORRUPT.store(false, Relaxed);
        }
    }

    impl Drop for Flags {
        fn drop(&mut self) {
            Flags::clear();
        }
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    const ID: &str = "{12345678-9ABC-DEF0-0123-456789ABCDEF}";

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ndt-rs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn sample() -> Settings {
        let mut s = Settings::new();
        s.adapter_overrides.insert(ID.into(), true);
        s.adapter_overrides.insert("{x\"y\\z}".into(), false);
        s.auto_start_with_windows = true;
        s.show_diagnostics = false;
        s
    }

    #[test]
    fn defaults_match_net() {
        let s = Settings::new();
        assert!(s.adapter_overrides.is_empty());
        assert!(!s.auto_start_with_windows && !s.start_minimized_to_tray && s.show_diagnostics);
    }

    #[test]
    fn serialization_round_trips() {
        for s in [Settings::new(), sample()] {
            assert_eq!(parse(&serialize(&s)), Some(s));
        }
    }

    #[test]
    fn output_has_net_shape() {
        assert_eq!(
            serialize(&Settings::new()),
            "{\r\n  \"AdapterOverrides\": {},\r\n  \"AutoStartWithWindows\": false,\r\n  \"StartMinimizedToTray\": false,\r\n  \"ShowDiagnostics\": true\r\n}"
        );
    }

    #[test]
    fn reads_net_written_file() {
        let json = "\u{feff}{\r\n  \"AdapterOverrides\": {\r\n    \"{12345678-9ABC-DEF0-0123-456789ABCDEF}\": true,\r\n    \"{AAAAAAAA-0000-0000-0000-000000000001}\": false\r\n  },\r\n  \"AutoStartWithWindows\": true,\r\n  \"StartMinimizedToTray\": true,\r\n  \"ShowDiagnostics\": false\r\n}";
        let s = parse(json.strip_prefix('\u{feff}').unwrap()).unwrap();
        assert_eq!(s.adapter_overrides.len(), 2);
        assert!(s.adapter_overrides[ID]);
        assert!(s.auto_start_with_windows && s.start_minimized_to_tray && !s.show_diagnostics);
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let s = parse(
            r#"{"Future":{"a":[1,-2.5e3,{"b":null}],"c":"\u00e9\ud83d\ude00"},"AutoStartWithWindows":true,"autostartwithwindows":"ignored"}"#,
        )
        .unwrap();
        assert!(s.auto_start_with_windows && s.show_diagnostics && !s.start_minimized_to_tray);
        assert!(s.adapter_overrides.is_empty());
        assert_eq!(parse("{}"), Some(Settings::new()));
        assert_eq!(parse("null"), Some(Settings::new()));
        assert_eq!(parse(r#"{"AdapterOverrides":null}"#), Some(Settings::new()));
    }

    #[test]
    fn escapes_in_keys_decode() {
        let s = parse(r#"{"AdapterOverrides":{"\u007Bk\u007D\n":true}}"#).unwrap();
        assert!(s.adapter_overrides["{k}\n"]);
    }

    #[test]
    fn invalid_json_is_rejected() {
        for bad in [
            "",
            "[]",
            "{",
            "{\"a\":1,}",
            "{\"AutoStartWithWindows\":1}",
            "{\"AutoStartWithWindows\":null}",
            "{\"AdapterOverrides\":{\"k\":\"yes\"}}",
            "{\"AdapterOverrides\":[]}",
            "{} x",
            "{\"a\":01}",
            "{\"a\":\"\\q\"}",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
        let deep = format!("{{\"a\":{}{}}}", "[".repeat(70), "]".repeat(70));
        assert!(parse(&deep).is_none());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = temp_dir("roundtrip");
        let svc = SettingsService::new(dir.join("sub").join("settings.json"));
        assert_eq!(svc.load(), Settings::new());
        svc.save(&sample()).unwrap();
        assert_eq!(svc.load(), sample());
        svc.save(&Settings::new()).unwrap();
        assert_eq!(svc.load(), Settings::new());
        let left: Vec<_> = std::fs::read_dir(dir.join("sub"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 1, "temp file left behind: {left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_is_backed_up_and_defaults_returned() {
        let _flags = Flags::lock();
        let dir = temp_dir("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();
        let svc = SettingsService::new(path.clone());
        assert_eq!(svc.load(), Settings::new());
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.json.corrupt")).unwrap(),
            "{ not json"
        );
        assert!(LOAD_CORRUPT.load(Relaxed) && !LOAD_FAILED.load(Relaxed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn utf16_bom_files_load_like_dotnet() {
        let json = r#"{"AdapterOverrides":{"{AAAAAAAA-0000-0000-0000-000000000001}":true},"ShowDiagnostics":false}"#;
        let mut le = vec![0xFF, 0xFE];
        le.extend(json.encode_utf16().flat_map(u16::to_le_bytes));
        let mut be = vec![0xFE, 0xFF];
        be.extend(json.encode_utf16().flat_map(u16::to_be_bytes));
        for bytes in [le, be] {
            let s = parse(&decode(&bytes).unwrap()).unwrap();
            assert!(!s.show_diagnostics);
            assert_eq!(s.adapter_overrides.len(), 1);
        }
        assert!(decode(&[0xFF, 0xFE, 0x41]).is_none());
    }

    #[test]
    fn default_path_is_under_appdata() {
        let p = SettingsService::default_path();
        assert!(p.ends_with(Path::new("NetworkDownloadTray").join("settings.json")));
    }

    #[test]
    fn a_failed_corrupt_backup_blocks_saving_and_leaves_the_file() {
        let _flags = Flags::lock();
        let dir = temp_dir("nobackup");
        // A folder where the backup should go makes the copy fail.
        std::fs::create_dir_all(dir.join("settings.json.corrupt")).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(SettingsService::new(path.clone()).load(), Settings::new());
        assert!(LOAD_CORRUPT.load(Relaxed) && LOAD_FAILED.load(Relaxed));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_utf8_bom_file_loads_from_disk() {
        let _flags = Flags::lock();
        let dir = temp_dir("bom");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend(serialize(&sample()).bytes());
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(SettingsService::new(path).load(), sample());
        assert!(!LOAD_CORRUPT.load(Relaxed));
        assert_eq!(file_names(&dir), ["settings.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn control_characters_in_keys_are_escaped_and_round_trip() {
        let mut s = Settings::new();
        s.adapter_overrides
            .insert("a\u{1}b\tc\rd\ne\u{1f}".into(), true);
        let json = serialize(&s);
        assert!(
            json.contains(r#""a\u0001b\tc\rd\ne\u001F": true"#),
            "{json}"
        );
        assert_eq!(parse(&json), Some(s));
    }

    // A second name for the old file keeps the old bytes only if the save replaced the file instead of
    // rewriting it in place.
    #[test]
    fn saving_replaces_the_file_instead_of_rewriting_it() {
        let dir = temp_dir("atomic");
        let path = dir.join("settings.json");
        let svc = SettingsService::new(path.clone());
        svc.save(&sample()).unwrap();
        std::fs::hard_link(&path, dir.join("old.json")).unwrap();
        svc.save(&Settings::new()).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("old.json")).unwrap(),
            serialize(&sample())
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            serialize(&Settings::new())
        );
        assert_eq!(file_names(&dir), ["old.json", "settings.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_replace_keeps_the_old_file_and_removes_the_temp_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_dir("locked");
        let path = dir.join("settings.json");
        let svc = SettingsService::new(path.clone());
        svc.save(&sample()).unwrap();
        // Shared for reading and writing but not deleting: the file could be rewritten, not replaced.
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(&path)
            .unwrap();
        assert!(svc.save(&Settings::new()).is_err());
        assert_eq!(file_names(&dir), ["settings.json"]);
        drop(holder);
        assert_eq!(svc.load(), sample());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn with_unknown(value: &str) -> Option<Settings> {
        parse(&format!(r#"{{"Future":{value},"ShowDiagnostics":false}}"#))
    }

    #[test]
    fn unknown_fields_of_every_json_kind_are_skipped() {
        for ok in [
            "true",
            "false",
            "null",
            "[true,false,null]",
            r#"{"a":true,"b":false,"c":null}"#,
            "0",
            "-0",
            "10",
            "0.5",
            "-12.25",
            "1e5",
            "1E+5",
            "2.5e-3",
            "[0,1]",
        ] {
            let s = with_unknown(ok).unwrap_or_else(|| panic!("{ok}"));
            assert!(!s.show_diagnostics, "{ok}");
        }
        for bad in [
            "-", "+1", ".5", "1.", "1.e2", "1e", "1e+", "00", "-01", "tru", "[1 2]",
        ] {
            assert!(with_unknown(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_depth_limit_counts_nesting_not_siblings() {
        let many = vec![r#"{},[],{"a":1},[1]"#; 40].join(",");
        assert!(with_unknown(&format!("[{many}]")).is_some());
        // The root object is level 1.
        for (open, close) in [("[", "]"), (r#"{"a":"#, "}")] {
            let nested = |n: usize| format!("{}1{}", open.repeat(n), close.repeat(n));
            assert!(with_unknown(&nested(63)).is_some(), "{open}");
            assert!(with_unknown(&nested(64)).is_none(), "{open}");
        }
    }

    #[test]
    fn string_escapes_and_control_characters_follow_json() {
        let key = |k: &str| {
            parse(&format!(r#"{{"AdapterOverrides":{{"{k}":true}}}}"#))
                .map(|s| s.adapter_overrides.into_keys().next().unwrap())
        };
        assert_eq!(key(r#"\b\f\/\\\""#).as_deref(), Some("\u{8}\u{c}/\\\""));
        for (escaped, want) in [
            (r"\ud800\udc00", "\u{10000}"),
            (r"\ud83d\ude00", "\u{1F600}"),
            (r"\udbff\udfff", "\u{10FFFF}"),
            (r"\ud800x", "\u{FFFD}x"),
        ] {
            assert_eq!(key(escaped).as_deref(), Some(want), "{escaped}");
        }
        assert_eq!(key(r"\ud800\u0041"), None);
        for raw in ["\u{0}", "\u{1}", "\n", "\u{1f}"] {
            assert_eq!(key(raw), None, "{raw:?}");
        }
        assert_eq!(key(" ").as_deref(), Some(" "));
    }
}
