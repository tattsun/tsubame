//! The hardening every Windows program and DLL of tsubame is built with,
//! checked by the build scripts of the crates whose output is in the
//! package. They include this file with `#[path]`, as they do
//! `icon/resource.rs`; it is not a crate of its own.
//!
//! `.cargo/config.toml` asks for Control Flow Guard, /CETCOMPAT (x86 and
//! x64) and /DEPENDENTLOADFLAG:0x800 for every MSVC target. `RUSTFLAGS` in
//! the environment replaces that list instead of adding to it, and nothing
//! would say so: the programs would build, work and be weaker, and a program
//! started with strict Control Flow Guard or strict shadow stacks would
//! refuse to load the text service. [`require`] makes such a build fail, as
//! the `compile_error!` of every program's crate but tsubame-update makes one
//! without the static C runtime fail. scripts/check-pe-imports.py checks the
//! result, the runtime included, in the built files; for tsubame-update,
//! which has no such `compile_error!`, that is where a build without the
//! static runtime shows.

use std::path::PathBuf;

/// What a build is missing, as the flags to add; empty if nothing is.
pub fn missing(flags: &[String], arch: &str) -> Vec<&'static str> {
    // Codegen options in every spelling rustc takes: `-C x`, `-Cx`,
    // `--codegen x`, `--codegen=x`.
    let mut options = Vec::new();
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        if flag == "-C" || flag == "--codegen" {
            if let Some(option) = flags.next() {
                options.push(option.as_str());
            }
        } else if let Some(option) = flag
            .strip_prefix("--codegen=")
            .or_else(|| flag.strip_prefix("-C"))
        {
            options.push(option);
        }
    }
    // The last of each wins, as with rustc.
    let mut guard = false;
    let mut cet = false;
    let mut search = false;
    for option in options {
        let (name, value) = option.split_once('=').unwrap_or((option, ""));
        match name {
            "control-flow-guard" => {
                guard = matches!(value, "" | "yes" | "y" | "on" | "true" | "checks");
            }
            "link-arg" | "link-args" => {
                for argument in value.split_whitespace() {
                    let argument = argument.to_ascii_uppercase();
                    let Some(argument) = argument
                        .strip_prefix('/')
                        .or_else(|| argument.strip_prefix('-'))
                    else {
                        continue;
                    };
                    match argument.split_once(':') {
                        None if argument == "CETCOMPAT" => cet = true,
                        Some(("CETCOMPAT", "NO")) => cet = false,
                        Some(("DEPENDENTLOADFLAG", flags)) => {
                            let flags = match flags.strip_prefix("0X") {
                                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                                None => flags.parse().ok(),
                            };
                            search = flags.is_some_and(|flags| flags & 0x800 != 0);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let mut missing = Vec::new();
    if !guard {
        missing.push("-C control-flow-guard");
    }
    if !cet && (arch == "x86" || arch == "x86_64") {
        missing.push("-C link-arg=/CETCOMPAT");
    }
    if !search {
        missing.push("-C link-arg=/DEPENDENTLOADFLAG:0x800");
    }
    missing
}

/// The flags this build compiles the crate with.
fn rustflags() -> Vec<String> {
    std::env::var("CARGO_ENCODED_RUSTFLAGS")
        .unwrap_or_default()
        .split('\x1f')
        .filter(|flag| !flag.is_empty())
        .map(str::to_string)
        .collect()
}

fn msvc() -> bool {
    std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc")
}

/// Whether the Rust side of this build has Control Flow Guard on, for a
/// build script that compiles native code to follow (Windows, MSVC only).
#[allow(dead_code)]
pub fn control_flow_guard() -> bool {
    msvc() && !missing(&rustflags(), "").contains(&"-C control-flow-guard")
}

/// When building for Windows with MSVC, ends the build with a message if
/// the hardening flags are not all there. Elsewhere it does nothing.
#[allow(dead_code)]
pub fn require() {
    // Cargo runs a build script again when these change; a change of the
    // flags alone would not run it again.
    for name in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    if let Ok(target) = std::env::var("TARGET") {
        let name = target.to_ascii_uppercase().replace(['-', '.'], "_");
        println!("cargo:rerun-if-env-changed=CARGO_TARGET_{name}_RUSTFLAGS");
    }
    let mut directory = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    while let Some(here) = directory {
        let config = here.join(".cargo").join("config.toml");
        if config.is_file() {
            println!("cargo:rerun-if-changed={}", config.display());
            break;
        }
        directory = here.parent().map(PathBuf::from);
    }
    if !msvc() {
        return;
    }
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let missing = missing(&rustflags(), &arch);
    if missing.is_empty() {
        return;
    }
    // Cargo shows this text when the build script fails.
    eprintln!(
        "\nerror: tsubame's Windows programs and DLLs are built with Control Flow Guard, \
         /CETCOMPAT (x86 and x64) and /DEPENDENTLOADFLAG:0x800.\n\
         They are switched on in .cargo/config.toml; RUSTFLAGS in the environment replaces \
         that setting, so add these to it:\n\n    {}\n\n\
         (packaging/windows/hardening.rs; \"Hardening\" in docs/windows-frontend.md)\n",
        missing.join(" ")
    );
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::missing;

    fn flags(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn the_flags_of_the_configuration_are_enough() {
        let config = flags(
            "-C target-feature=+crt-static -C control-flow-guard \
             -C link-arg=/DEPENDENTLOADFLAG:0x800 -C link-arg=/CETCOMPAT",
        );
        assert!(missing(&config, "x86_64").is_empty());
        assert!(missing(&config, "x86").is_empty());
        assert!(missing(&config[..6], "aarch64").is_empty());
        assert_eq!(missing(&config[..6], "x86_64"), ["-C link-arg=/CETCOMPAT"]);
    }

    #[test]
    fn other_spellings_count() {
        let other = flags(
            "-Ccontrol-flow-guard=checks --codegen=link-args=-cetcompat|/dependentloadflag:2048",
        );
        let other: Vec<String> = other.iter().map(|flag| flag.replace('|', " ")).collect();
        assert!(missing(&other, "x86_64").is_empty());
    }

    #[test]
    fn a_replaced_list_is_caught() {
        let replaced = flags("-C target-feature=+crt-static");
        assert_eq!(missing(&replaced, "x86_64").len(), 3);
        assert_eq!(missing(&replaced, "aarch64").len(), 2);
        assert_eq!(missing(&[], "x86").len(), 3);
    }

    #[test]
    fn the_last_word_counts() {
        let off = flags(
            "-C control-flow-guard -C control-flow-guard=no -C link-arg=/CETCOMPAT -C link-arg=/CETCOMPAT:NO -C link-arg=/DEPENDENTLOADFLAG:0x1",
        );
        assert_eq!(missing(&off, "x86_64").len(), 3);
        let nochecks = flags("-C control-flow-guard=nochecks");
        assert!(missing(&nochecks, "aarch64").contains(&"-C control-flow-guard"));
    }
}
