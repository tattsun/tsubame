//! Puts tsubame's icon, the swallow, into `tsubame.exe` when building for
//! Windows with Microsoft's linker (or LLVM's), so that Windows shows it for
//! the command-line tool in Explorer. Nothing to do elsewhere.
//!
//! No resource compiler and no crate: `packaging/windows/icon/resource.rs`
//! writes the compiled resource file itself.

#[path = "../../packaging/windows/icon/resource.rs"]
mod resource;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    resource::embed("rustc-link-arg-bin=tsubame");
}
