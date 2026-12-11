//! Self-contained deployment: the Windows App Runtime's files are staged next
//! to the program and its activation manifest is embedded
//! (windows-reactor-setup). Only when building on Windows for Windows; a
//! check from another system (`cargo clippy --target ...`) skips it.

fn main() {
    let target_windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    if target_windows && cfg!(windows) {
        windows_reactor_setup::as_self_contained();
    }
}
