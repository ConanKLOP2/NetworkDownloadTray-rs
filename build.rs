// Common-controls v6 (visual styles for the ListView, buttons) and per-monitor DPI come from app.manifest.
fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}/app.manifest");
        // DLL planting: static imports resolve from System32 only (0x800). wtsapi32 is delay-loaded because
        // its own static import of SspiCli ignores that flag; main() restricts the search before the first call.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:wtsapi32.dll");
        // Only the diagnostics window and dark menus need these (comctl32 included); loading them late keeps them under the same rule.
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:dwmapi.dll");
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:uxtheme.dll");
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:comctl32.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        // The unit-test build may import nothing from the delay-loaded DLLs (LNK4199).
        println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
        // Hybrid CRT: vcruntime is linked statically (crt-static), UCRT stays the one shipped with Windows.
        println!("cargo:rustc-link-arg-bins=/NODEFAULTLIB:libucrt.lib");
        println!("cargo:rustc-link-arg-bins=/DEFAULTLIB:ucrt.lib");
        if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
            println!("cargo:rustc-link-arg-bins=/CETCOMPAT");
        }
    }
}
