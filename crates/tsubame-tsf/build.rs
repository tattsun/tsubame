//! Puts tsubame's icon, the swallow, into the text service's DLL when
//! building for Windows with Microsoft's linker (or LLVM's). The profile is
//! registered with it (`src/register.rs`): Windows shows it for tsubame in
//! its list of input methods and in the input indicator. The test probe
//! gets none.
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
        "rustc-link-arg-cdylib",
        &resource::Program {
            file: "tsubame_tsf.dll",
            description: "tsubame 日本語入力",
            dll: true,
        },
    );
}
