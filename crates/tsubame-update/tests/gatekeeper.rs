//! Gatekeeper's assessment of installing a package, as the Mac's updater
//! asks it of the Security framework ([`tsubame_update::mac::assess`]), from
//! a test outside App Sandbox (packaging/macos/ci-update.sh asks it from the
//! sandboxed test build): a package `pkgbuild` makes here, unsigned, is
//! refused by Gatekeeper's own verdict (the one before the override on a
//! Mac with its assessments switched off), and a file that is not there is
//! no assessment, without stopping the program.
#![cfg(target_os = "macos")]

use std::path::PathBuf;
use std::process::Command;
use tsubame_update::{mac, macos};

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("tsubame-gatekeeper-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn an_unsigned_package_is_refused_by_gatekeeper_itself() {
    let dir = scratch("unsigned");
    let package = dir.join("unsigned.pkg");
    let status = Command::new("/usr/bin/pkgbuild")
        .args([
            "--quiet",
            "--nopayload",
            "--identifier",
            "io.github.tattsun.tsubame.test",
        ])
        .args(["--version", "1.0.0"])
        .arg(&package)
        .status()
        .expect("pkgbuild");
    assert!(status.success(), "pkgbuild: {status}");
    let assessment = mac::assess(&package).expect("an assessment");
    let verdict = macos::gatekeeper_verdict(&assessment, "0000000000");
    assert!(
        matches!(&verdict, macos::Verdict::Refused(why) if why.contains("not accepted (source: ")),
        "{assessment:?}: {verdict:?}"
    );
    match assessment.overridden.as_deref() {
        None => assert_eq!(assessment.verdict, Some(false), "{assessment:?}"),
        Some(overridden) => {
            assert_eq!(overridden, macos::SWITCHED_OFF, "{assessment:?}");
            assert_eq!(assessment.own_verdict, Some(false), "{assessment:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_package_that_is_not_there_is_no_assessment() {
    let missing = scratch("missing").join("not-there.pkg");
    let answer = mac::assess(&missing);
    assert!(answer.is_err(), "{answer:?}");
}
