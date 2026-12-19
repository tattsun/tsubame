//! Puts tsubame's icon, the swallow, into `tsubame-host.exe` when building
//! for Windows with Microsoft's linker (or LLVM's), so that Windows shows it
//! for the engine host: in Task Manager, and in Settings > Apps > Startup,
//! where it starts when a user signs in. Nothing to do elsewhere.
//!
//! No resource compiler and no crate: `packaging/windows/icon/resource.rs`
//! writes the compiled resource file itself.

#[path = "../../packaging/windows/icon/resource.rs"]
mod resource;

// Refuses a Windows build without Control Flow Guard, /CETCOMPAT and
// /DEPENDENTLOADFLAG (see .cargo/config.toml).
#[path = "../../packaging/windows/hardening.rs"]
mod hardening;

fn main() {
    hardening::require();
    println!("cargo:rerun-if-changed=build.rs");
    resource::embed(
        "rustc-link-arg-bin=tsubame-host",
        &resource::Program {
            file: "tsubame-host.exe",
            description: "tsubame の変換エンジン",
            dll: false,
        },
    );
}
