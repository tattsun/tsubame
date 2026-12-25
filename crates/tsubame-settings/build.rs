//! Embeds `windows/tsubame-settings.manifest` into `tsubame-settings.exe`
//! when building for Windows with Microsoft's linker (or LLVM's, which
//! understands the same options). Without the manifest Windows would give
//! the program version 5 of the common controls, which have no visual
//! themes (the list view and the scroll bars take them, see
//! `src/win/theme.rs`), and treat it as unaware of DPI.
//!
//! Also embeds tsubame's icon, the swallow: Explorer and the Start menu's
//! shortcuts show it for the program, and its windows load it
//! (`src/win/mod.rs`).
//!
//! Only linker options and a resource file written by
//! `packaging/windows/icon/resource.rs`: no resource compiler, no crate.

#[path = "../../packaging/windows/icon/resource.rs"]
mod resource;

// Refuses a Windows build without Control Flow Guard, /CETCOMPAT and
// /DEPENDENTLOADFLAG (see .cargo/config.toml).
#[path = "../../packaging/windows/hardening.rs"]
mod hardening;

fn main() {
    hardening::require();
    resource::embed(
        "rustc-link-arg-bin=tsubame-settings",
        &resource::Program {
            file: "tsubame-settings.exe",
            description: "tsubame の設定",
            dll: false,
        },
    );
    let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("windows")
        .join("tsubame-settings.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "windows" && env == "msvc" {
        println!("cargo:rustc-link-arg-bin=tsubame-settings=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=tsubame-settings=/MANIFESTINPUT:{}",
            manifest.display()
        );
        // The execution level is in the manifest; the linker is not to add
        // a second one.
        println!("cargo:rustc-link-arg-bin=tsubame-settings=/MANIFESTUAC:NO");
    }
}
