//! `tsubame-update.exe`: see the library's documentation and
//! docs/updater.md. Windows only.

#[cfg(windows)]
fn main() {
    std::process::exit(tsubame_update::win::main(
        std::env::args().skip(1).collect(),
    ));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("tsubame-update runs on Windows only (docs/updater.md)");
    std::process::exit(2);
}
