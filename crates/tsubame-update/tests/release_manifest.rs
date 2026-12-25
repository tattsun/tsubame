//! The manifests `scripts/release-manifest.py` writes, read as the
//! updaters read them: the macOS manifest that `macos-manifest` writes for
//! the signed package (docs/updater.md, "macOS"), which no Windows updater
//! takes, and the Windows one, which the Mac's updater does not take.
//!
//! Needs `python3`, so Unix only (the Windows job reads the Windows
//! manifest with the updater it built, windows.yml).
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use tsubame_update::manifest::{self, Platform};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "tsubame-release-manifest-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs release-manifest.py; its output file, or its error.
fn write(dir: &Path, args: &[&str], installer: &str) -> Result<Vec<u8>, String> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/release-manifest.py");
    let output = dir.join("manifest.json");
    let _ = std::fs::remove_file(&output);
    let ran = Command::new("python3")
        .args(["-I", "-B"])
        .arg(&script)
        .args(["--version", "0.6.0", "--minimum-version", "0.1.0"])
        .args(args)
        .arg("--output")
        .arg(&output)
        .arg(dir.join(installer))
        .output()
        .expect("python3 is needed for this test");
    if ran.status.success() {
        Ok(std::fs::read(&output).unwrap())
    } else {
        Err(String::from_utf8_lossy(&ran.stderr).into_owned())
    }
}

#[test]
fn the_macos_manifest_is_the_macs_alone() {
    let dir = scratch("macos");
    let package = "tsubame-0.6.0-macos-arm64.pkg";
    std::fs::write(dir.join(package), vec![7u8; 4321]).unwrap();
    std::fs::write(dir.join("tsubame-0.6.0-x64.msi"), vec![8u8; 1234]).unwrap();

    let mac = write(
        &dir,
        &["--authenticode", "off", "--platform", "macos"],
        package,
    )
    .unwrap();
    let read = manifest::parse_on(Platform::Macos, &mac, false).unwrap();
    assert_eq!(read.version.to_string(), "0.6.0");
    assert_eq!(read.installers.len(), 1);
    let installer = &read.installers[0];
    assert_eq!(
        (
            installer.arch.as_str(),
            installer.name.as_str(),
            installer.size
        ),
        ("arm64", package, 4321)
    );
    assert_eq!(
        installer.url,
        format!("https://github.com/tattsun/tsubame/releases/download/v0.6.0/{package}")
    );
    assert!(!read.authenticode && read.publisher.is_empty());
    // Not a manifest any Windows updater takes.
    assert!(manifest::parse(&mac).is_err());
    assert!(manifest::parse_trial(&mac).is_err());

    // A trial's, as a trial's only.
    let trial = write(
        &dir,
        &["--authenticode", "off", "--platform", "macos", "--trial"],
        package,
    )
    .unwrap();
    assert!(manifest::parse_on(Platform::Macos, &trial, true).is_ok());
    assert!(manifest::parse_on(Platform::Macos, &trial, false).is_err());

    // The script refuses what the updater would.
    let msi = write(
        &dir,
        &["--authenticode", "off", "--platform", "macos"],
        "tsubame-0.6.0-x64.msi",
    )
    .unwrap_err();
    assert!(msi.contains("macos-<arm64|x64>.pkg"), "{msi}");
    let signed = write(
        &dir,
        &[
            "--authenticode",
            "on",
            "--publisher",
            "Example",
            "--platform",
            "macos",
        ],
        package,
    )
    .unwrap_err();
    assert!(signed.contains("no Authenticode signature"), "{signed}");

    // The Windows manifest, which the Mac's updater does not take.
    let windows = write(&dir, &["--authenticode", "off"], "tsubame-0.6.0-x64.msi").unwrap();
    assert!(manifest::parse(&windows).is_ok());
    assert!(manifest::parse_on(Platform::Macos, &windows, false).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
