//! The build scripts' check of the hardening flags
//! (`packaging/windows/hardening.rs`), on every platform: its own tests, and
//! that the flags `.cargo/config.toml` gives the Windows targets are what
//! it asks for, so that the two cannot drift apart unnoticed. CI's Windows
//! job then checks the built files themselves (scripts/check-pe-imports.py).

#[path = "../../../packaging/windows/hardening.rs"]
mod hardening;

/// The quoted strings of each `rustflags = [...]` list in the file, by the
/// table they are in.
fn rustflags(config: &str) -> Vec<(String, Vec<String>)> {
    let mut tables: Vec<(String, Vec<String>)> = Vec::new();
    let mut inside = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            tables.push((line.to_string(), Vec::new()));
            inside = false;
            continue;
        }
        if line.starts_with("rustflags") {
            inside = true;
        }
        if inside {
            let flags = &mut tables.last_mut().expect("rustflags outside a table").1;
            flags.extend(line.split('"').skip(1).step_by(2).map(str::to_string));
            if line.ends_with(']') {
                inside = false;
            }
        }
    }
    tables
}

#[test]
fn the_configuration_has_what_the_build_scripts_ask_for() {
    let config = include_str!("../../../.cargo/config.toml");
    let tables = rustflags(config);
    let flags_for = |arch: &str| -> Vec<String> {
        tables
            .iter()
            .filter(|(table, _)| {
                table.contains("windows")
                    && table.contains("target_env = \"msvc\"")
                    && (!table.contains("target_arch")
                        || table.contains(&format!("target_arch = \"{arch}\"")))
            })
            .flat_map(|(_, flags)| flags.iter().cloned())
            .collect()
    };
    for arch in ["x86_64", "x86", "aarch64"] {
        let flags = flags_for(arch);
        assert!(
            flags
                .iter()
                .any(|flag| flag == "target-feature=+crt-static"),
            "{arch}: {flags:?}"
        );
        assert_eq!(
            hardening::missing(&flags, arch),
            Vec::<&str>::new(),
            "{arch}: {flags:?}"
        );
    }
    // /CETCOMPAT is for x86 and x64 only: Microsoft's linker for ARM64
    // has no shadow stacks to be compatible with.
    assert!(
        !flags_for("aarch64")
            .iter()
            .any(|flag| flag.contains("CETCOMPAT")),
        "{tables:?}"
    );
}
