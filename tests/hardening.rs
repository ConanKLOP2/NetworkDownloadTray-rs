//! Regression test for the linker hardening of the shipped executable (build.rs, .cargo/config.toml).
#![cfg(all(windows, target_env = "msvc"))]

struct Pe(Vec<u8>);

impl Pe {
    fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.0[at..at + 2].try_into().unwrap())
    }
    fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.0[at..at + 4].try_into().unwrap())
    }
    fn optional(&self) -> usize {
        self.u32(0x3C) as usize + 24
    }
    fn offset(&self, rva: u32) -> usize {
        let pe = self.u32(0x3C) as usize;
        let first = self.optional() + self.u16(pe + 20) as usize;
        (0..self.u16(pe + 6) as usize)
            .map(|i| first + i * 40)
            .find_map(|s| {
                let (va, len) = (self.u32(s + 12), self.u32(s + 16));
                (rva >= va && rva - va < len).then(|| (rva - va + self.u32(s + 20)) as usize)
            })
            .expect("RVA outside every section")
    }
    /// (file offset, size) of a PE32+ data directory.
    fn directory(&self, index: usize) -> (usize, usize) {
        let at = self.optional() + 112 + index * 8;
        let rva = self.u32(at);
        assert_ne!(rva, 0, "data directory {index} is missing");
        (self.offset(rva), self.u32(at + 4) as usize)
    }
    /// Lower-case DLL names of an import (stride 20, name at 12) or delay import (32, 4) directory.
    fn dlls(&self, index: usize, stride: usize, name: usize) -> Vec<String> {
        let (start, _) = self.directory(index);
        (0..)
            .map(|i| self.u32(start + i * stride + name))
            .take_while(|&rva| rva != 0)
            .map(|rva| {
                let s = &self.0[self.offset(rva)..];
                let end = s.iter().position(|&b| b == 0).unwrap();
                String::from_utf8_lossy(&s[..end]).to_ascii_lowercase()
            })
            .collect()
    }
}

impl Pe {
    /// Names imported (not delay-loaded) from `dll`.
    fn imported_names(&self, dll: &str) -> Vec<String> {
        let (start, _) = self.directory(1);
        let text = |at: usize| {
            let s = &self.0[at..];
            let end = s.iter().position(|&b| b == 0).unwrap();
            String::from_utf8_lossy(&s[..end]).into_owned()
        };
        let descriptor = (0..)
            .map(|i| start + i * 20)
            .take_while(|&d| self.u32(d + 12) != 0)
            .find(|&d| text(self.offset(self.u32(d + 12))).eq_ignore_ascii_case(dll))
            .expect("DLL is not imported");
        let thunks = self.offset(self.u32(descriptor));
        (0..)
            .map(|i| {
                let at = thunks + i * 8;
                u64::from_le_bytes(self.0[at..at + 8].try_into().unwrap())
            })
            .take_while(|&t| t != 0)
            .filter(|&t| t >> 63 == 0)
            .map(|t| text(self.offset(t as u32) + 2))
            .collect()
    }

    /// The first resource of type `kind`.
    fn resource(&self, kind: u32) -> &[u8] {
        let (root, _) = self.directory(2);
        let entries = |dir: usize| {
            let n = (self.u16(dir + 12) + self.u16(dir + 14)) as usize;
            (0..n).map(move |i| dir + 16 + i * 8)
        };
        let child = |entry: usize| root + (self.u32(entry + 4) & 0x7FFF_FFFF) as usize;
        let of_kind = entries(root)
            .find(|&e| self.u32(e) == kind)
            .expect("resource type is missing");
        let name = entries(child(of_kind)).next().unwrap();
        let language = entries(child(name)).next().unwrap();
        let data = child(language);
        let at = self.offset(self.u32(data));
        &self.0[at..at + self.u32(data + 4) as usize]
    }
}

fn exe() -> Pe {
    Pe(std::fs::read(env!("CARGO_BIN_EXE_ndt-rust-tray")).unwrap())
}

#[test]
fn imports_cannot_be_planted_and_need_no_redistributable() {
    let pe = exe();
    let (imports, delayed) = (pe.dlls(1, 20, 12), pe.dlls(13, 32, 4));
    assert!(imports.contains(&"iphlpapi.dll".into()), "{imports:?}");
    // wtsapi32 pulls SspiCli from the application directory when it is a static import.
    for dll in ["wtsapi32.dll", "dwmapi.dll", "uxtheme.dll", "comctl32.dll"] {
        assert!(!imports.contains(&dll.into()), "{imports:?}");
        assert!(delayed.contains(&dll.into()), "{delayed:?}");
    }
    assert!(
        !imports
            .iter()
            .chain(&delayed)
            .any(|d| d.starts_with("vcruntime")),
        "{imports:?}"
    );
    // IMAGE_LOAD_CONFIG_DIRECTORY64.DependentLoadFlags = LOAD_LIBRARY_SEARCH_SYSTEM32
    let (config, _) = pe.directory(10);
    assert_eq!(pe.u16(config + 78), 0x800);
}

#[test]
fn control_flow_guard_and_cet_are_enabled() {
    let pe = exe();
    assert_ne!(pe.u16(pe.optional() + 70) & 0x4000, 0, "GUARD_CF");
    let (config, _) = pe.directory(10);
    assert_ne!(pe.u32(config + 136), 0, "GuardCFFunctionCount");
    if cfg!(target_arch = "x86_64") {
        let (debug, size) = pe.directory(6);
        // IMAGE_DEBUG_TYPE_EX_DLLCHARACTERISTICS (20), bit 0 = CET compatible
        let cet = (debug..debug + size)
            .step_by(28)
            .any(|e| pe.u32(e + 12) == 20 && pe.u32(pe.u32(e + 24) as usize) & 1 != 0);
        assert!(cet, "CETCOMPAT");
    }
}

#[test]
fn run_time_dll_loads_are_restricted() {
    // main() must narrow the search path before the delay-loaded DLLs are resolved.
    let names = exe().imported_names("kernel32.dll");
    assert!(
        names.iter().any(|n| n == "SetDefaultDllDirectories"),
        "{names:?}"
    );
}

#[test]
fn the_manifest_asks_for_visual_styles_and_per_monitor_dpi() {
    let pe = exe();
    // RT_MANIFEST
    let manifest = String::from_utf8_lossy(pe.resource(24));
    assert!(
        manifest.contains("Microsoft.Windows.Common-Controls") && manifest.contains("6.0.0.0"),
        "{manifest}"
    );
    assert!(manifest.contains("PerMonitorV2"), "{manifest}");
}
