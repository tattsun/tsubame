//! Deleting an AppContainer profile must not follow links planted in its
//! folder.
//!
//! An elevated engine host makes a profile for each start of the inference
//! process and deletes it again (`worker/windows.rs`), and `uninstall.ps1`
//! deletes the profiles left behind, elevated. The profile's folder is in
//! the user's own `%LOCALAPPDATA%\Packages`, where every program of the
//! user, also one at medium integrity, can create a junction. If
//! `DeleteAppContainerProfile` followed one, such a program could make an
//! administrator's process delete whatever the junction pointed at. This
//! asks Windows (second security review): junctions at the top and inside
//! `AC`, and a directory symbolic link where the test may create one (the
//! elevated CI runner may; an ordinary program may not, without developer
//! mode).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Security::FreeSid;
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// `mklink <kind> <link> <target>`; whether the link was made.
fn mklink(kind: &str, link: &Path, target: &Path) -> bool {
    Command::new("cmd")
        .args(["/C", "mklink", kind])
        .arg(link)
        .arg(target)
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn deleting_a_profile_does_not_follow_links_planted_in_it() {
    let id = std::process::id();
    let name = format!("tsubame.test.links.{id}");
    let wide_name = wide(&name);
    let display = wide("tsubame test");
    let mut sid = null_mut();
    // SAFETY: the strings are NUL-terminated and outlive the call; no
    // capabilities; the SID it allocates is freed once.
    let hr = unsafe {
        CreateAppContainerProfile(
            wide_name.as_ptr(),
            display.as_ptr(),
            display.as_ptr(),
            null(),
            0,
            &mut sid,
        )
    };
    assert_eq!(hr, 0, "CreateAppContainerProfile: {hr:#x}");
    // SAFETY: allocated by CreateAppContainerProfile, freed once.
    unsafe { FreeSid(sid) };

    let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"))
        .join("Packages")
        .join(&name);
    let inside = folder.join("AC");
    std::fs::create_dir_all(&inside).expect("the profile's folder");

    // What nothing may delete.
    let canary = std::env::temp_dir().join(format!("tsubame-profile-canary-{id}"));
    let files = ["a.txt", "deep\\b.txt"];
    std::fs::create_dir_all(canary.join("deep")).unwrap();
    for file in files {
        std::fs::write(canary.join(file), format!("canary {file}")).unwrap();
    }
    let mut planted = vec![];
    for (kind, link) in [
        ("/J", folder.join("junction")),
        ("/J", inside.join("junction")),
        ("/D", inside.join("symlink")),
    ] {
        if mklink(kind, &link, &canary) {
            planted.push(format!("{kind} {}", link.display()));
        } else {
            println!("could not make {kind} {}", link.display());
        }
    }
    println!("planted: {planted:?}");

    // SAFETY: the name is NUL-terminated and outlives the call.
    let deleted = unsafe { DeleteAppContainerProfile(wide_name.as_ptr()) };
    let intact: Vec<_> = files
        .iter()
        .filter(|file| {
            std::fs::read_to_string(canary.join(file))
                .is_ok_and(|text| text == format!("canary {file}"))
        })
        .collect();
    let folder_left = folder.exists();
    println!(
        "DeleteAppContainerProfile: {deleted:#x}; its folder left: {folder_left}; canary intact: {intact:?}"
    );

    // Whatever happened, nothing of the test stays (neither removal
    // follows a link).
    let _ = std::fs::remove_dir_all(&folder);
    let _ = std::fs::remove_dir_all(&canary);

    assert!(
        planted.len() >= 2,
        "the junctions were not made: {planted:?}"
    );
    assert_eq!(
        intact.len(),
        files.len(),
        "deleting the profile deleted through a link: only {intact:?} of {files:?} are left"
    );
    assert_eq!(deleted, 0, "DeleteAppContainerProfile: {deleted:#x}");
}
