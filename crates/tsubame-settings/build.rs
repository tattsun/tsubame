//! Embeds `windows/tsubame-settings.manifest` into `tsubame-settings.exe`
//! when building for Windows with Microsoft's linker (or LLVM's, which
//! understands the same options). Without the manifest Windows would give
//! the program version 5 of the common controls, which has no task dialogs,
//! and treat it as unaware of DPI.
//!
//! Only linker options: no resource compiler, no crate.

fn main() {
    let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("windows")
        .join("tsubame-settings.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "windows" && env == "msvc" {
        // The prototype of TSU-53 needs the same: common controls 6 (custom
        // draw of buttons) and per-monitor DPI awareness.
        for bin in ["tsubame-settings", "tsubame-settings-prototype-win32"] {
            println!("cargo:rustc-link-arg-bin={bin}=/MANIFEST:EMBED");
            println!(
                "cargo:rustc-link-arg-bin={bin}=/MANIFESTINPUT:{}",
                manifest.display()
            );
            // The execution level is in the manifest; the linker is not to
            // add a second one.
            println!("cargo:rustc-link-arg-bin={bin}=/MANIFESTUAC:NO");
        }
    }
}
