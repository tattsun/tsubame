//! Puts tsubame's icon, the swallow, into `tsubame-host.exe` when building
//! for Windows with Microsoft's linker (or LLVM's), so that Windows shows it
//! for the engine host: in Task Manager, and in Settings > Apps > Startup,
//! where it starts when a user signs in. On macOS it links Foundation into
//! the host (below). Nothing to do elsewhere.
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
    // macOS: Foundation and the Objective-C runtime, for the engine host
    // and its tests alone. A release finds its app group's container
    // through Foundation (`tsubame_ipc::store::group_container`); no other
    // program of tsubame that links tsubame-ipc gets them from here.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        for arg in ["-framework", "Foundation", "-lobjc"] {
            println!("cargo:rustc-link-arg-bin=tsubame-host={arg}");
            println!("cargo:rustc-link-arg-tests={arg}");
        }
    }
    resource::embed(
        "rustc-link-arg-bin=tsubame-host",
        &resource::Program {
            file: "tsubame-host.exe",
            description: "tsubame の変換エンジン",
            dll: false,
        },
    );
}
