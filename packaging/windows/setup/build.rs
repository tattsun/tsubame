//! The version resource of `tsubame_setup.dll`, the installer's custom
//! actions (`packaging/windows/icon/resource.rs`): the product's name and
//! version and what the file is, which SignPath Foundation requires of
//! every file it signs. No icon: the DLL is only in the installer's Binary
//! table, and nobody sees it. No resource compiler and no crate.

#[path = "../icon/resource.rs"]
mod resource;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    resource::embed_version(
        "rustc-link-arg-cdylib",
        &resource::Program {
            file: "tsubame_setup.dll",
            description: "tsubame のインストーラーの処理",
            dll: true,
        },
    );
}
