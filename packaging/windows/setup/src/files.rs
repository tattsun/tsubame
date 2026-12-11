//! Setting files aside before an upgrade, putting them back if it fails,
//! and finding what is left: plain file operations, tested on every
//! platform.
//!
//! Windows does not let a file that a program has loaded be overwritten or
//! deleted, but it does let it be renamed. tsubame's DLL is loaded into
//! every program the user types in, and its engine host keeps the
//! dictionary mapped, so an upgrade renames the files that may be held
//! (`<name>` becomes `<name>.old-<stamp>`) before Windows Installer writes
//! the new ones. Programs that are running keep the old file; programs
//! started afterwards load the new one; nothing needs a restart of Windows.
//! The renamed files are deleted afterwards where possible, and when
//! Windows next starts where not.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What a renamed file's name gets after its own name. `install.ps1`
/// renamed files in use the same way (`.old-<date and time>`), so its
/// left-overs are found too.
pub const ASIDE: &str = ".old-";

/// Whether a running program may hold a file of this name open: programs,
/// DLLs and the dictionary (mapped by the engine host). The model, which
/// the inference program maps, is not set aside: the engine hosts (and
/// with them the inference programs) are stopped right after this, and a
/// model fetched by hand into a build without one must survive an upgrade.
pub fn may_be_held(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !name.contains(ASIDE)
        && [".exe", ".dll", ".dic"]
            .iter()
            .any(|end| name.ends_with(end))
}

/// Whether a file is one that was set aside.
pub fn is_aside(name: &str) -> bool {
    name.contains(ASIDE)
}

/// Keeps a stamp to characters that are safe in a file name everywhere.
pub fn clean_stamp(stamp: &str) -> String {
    stamp
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect()
}

/// Every file under `dir`, deepest first, without following links.
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(entries) = fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                found.push(entry.path());
            }
        }
    }
    found.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    found
}

/// Every directory under `dir`, deepest first, `dir` itself last.
pub fn dirs_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = vec![dir.to_path_buf()];
    let mut index = 0;
    while index < found.len() {
        if let Ok(entries) = fs::read_dir(&found[index]) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    found.push(entry.path());
                }
            }
        }
        index += 1;
    }
    found.reverse();
    found
}

/// What happened to one file.
#[derive(Debug, PartialEq, Eq)]
pub enum Moved {
    /// Renamed from the first path to the second.
    Done(PathBuf, PathBuf),
    /// Could not be renamed; Windows Installer will deal with it as it
    /// does with any file in use (it replaces it when Windows restarts).
    Failed(PathBuf, String),
}

/// Renames every file under `dir` that a program may hold open to
/// `<name>.old-<stamp>`. Files that are not held are renamed too: what
/// matters is that their names are free for the new version, and that an
/// installation that fails can put every one of them back.
pub fn set_aside(dir: &Path, stamp: &str) -> Vec<Moved> {
    let stamp = clean_stamp(stamp);
    let mut moved = Vec::new();
    for file in files_under(dir) {
        let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !may_be_held(name) {
            continue;
        }
        let mut target = file.with_file_name(format!("{name}{ASIDE}{stamp}"));
        let mut count = 1;
        while target.exists() {
            count += 1;
            target = file.with_file_name(format!("{name}{ASIDE}{stamp}-{count}"));
        }
        match fs::rename(&file, &target) {
            Ok(()) => moved.push(Moved::Done(file, target)),
            Err(error) => moved.push(Moved::Failed(file, error.to_string())),
        }
    }
    moved
}

/// Puts back what [`set_aside`] renamed with this stamp, where nothing has
/// taken the original name since.
pub fn put_back(dir: &Path, stamp: &str) -> Vec<Moved> {
    let suffix = format!("{ASIDE}{}", clean_stamp(stamp));
    let mut moved = Vec::new();
    for file in files_under(dir) {
        let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(original) = name.strip_suffix(&suffix) else {
            continue;
        };
        let target = file.with_file_name(original);
        if target.exists() {
            continue;
        }
        match fs::rename(&file, &target) {
            Ok(()) => moved.push(Moved::Done(file, target)),
            Err(error) => moved.push(Moved::Failed(file, error.to_string())),
        }
    }
    moved
}

/// Whether `dir` is one the installer may empty completely: an absolute
/// path whose last part is `tsubame`. A guard against an installation
/// directory set to something else on the command line.
pub fn is_own_dir(dir: &Path) -> bool {
    dir.is_absolute()
        && dir.components().count() >= 3
        && dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("tsubame"))
}

/// Deletes `file`, or says why it could not.
pub fn delete(file: &Path) -> io::Result<()> {
    fs::remove_file(file)
}

/// Windows' list of what to rename or delete when it next starts, before
/// any program can hold the files (the registry value
/// `PendingFileRenameOperations`): NUL-terminated pairs of a source and a
/// target in NT form (`\??\C:\...`), where an empty target means "delete",
/// and one more NUL at the end.
///
/// A removal of tsubame while programs have it loaded that deletes in-use
/// files at their own names (as `uninstall.ps1` does) leaves deletions
/// there. When an installation then puts a new file under such a name,
/// Windows would delete the new file at its next start. This returns the
/// list without the deletions of files under `dir` for which `installed`
/// says yes (given the path in Win32 form), and the paths it left out;
/// `None` when it leaves out nothing. Renames, deletions of files set
/// aside by the installer (`*.old-*`) and everything outside `dir` stay.
pub fn without_deletions_of(
    value: &[u16],
    dir: &str,
    installed: impl Fn(&str) -> bool,
) -> Option<(Vec<u16>, Vec<String>)> {
    let prefix = format!("{}\\", dir.trim_end_matches('\\')).to_lowercase();
    let mut parts = value.split(|&c| c == 0);
    let mut kept = Vec::with_capacity(value.len());
    let mut dropped = Vec::new();
    while let Some(source) = parts.next().filter(|source| !source.is_empty()) {
        let target = parts.next().unwrap_or(&[]);
        let path = String::from_utf16_lossy(source);
        let plain = path.strip_prefix(r"\??\").unwrap_or(&path);
        let name = plain.rsplit('\\').next().unwrap_or("");
        if target.is_empty()
            && plain.to_lowercase().starts_with(&prefix)
            && !is_aside(name)
            && installed(plain)
        {
            dropped.push(plain.to_string());
            continue;
        }
        kept.extend_from_slice(source);
        kept.push(0);
        kept.extend_from_slice(target);
        kept.push(0);
    }
    if dropped.is_empty() {
        return None;
    }
    kept.push(0);
    Some((kept, dropped))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tsubame-setup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("x64")).unwrap();
        fs::create_dir_all(dir.join("licenses")).unwrap();
        for file in [
            "tsubame-host.exe",
            "tsubame.dic",
            "x64/tsubame_tsf.dll",
            "licenses/LICENSE-MIT",
            "README.txt",
        ] {
            fs::write(dir.join(file), file).unwrap();
        }
        dir
    }

    #[test]
    fn what_may_be_held() {
        assert!(may_be_held("tsubame_tsf.dll"));
        assert!(may_be_held("TSUBAME-HOST.EXE"));
        assert!(may_be_held("tsubame.dic"));
        assert!(!may_be_held("zenz-v3.2-small.gguf"));
        assert!(!may_be_held("README.txt"));
        assert!(!may_be_held("install.ps1"));
        assert!(!may_be_held("tsubame_tsf.dll.old-20261211"));
    }

    #[test]
    fn set_aside_and_put_back() {
        let dir = scratch("aside");
        let moved = set_aside(&dir, "{ABC-123}");
        assert_eq!(moved.len(), 3, "{moved:?}");
        assert!(moved.iter().all(|m| matches!(m, Moved::Done(..))));
        assert!(!dir.join("x64/tsubame_tsf.dll").exists());
        assert!(dir.join("x64/tsubame_tsf.dll.old-ABC-123").exists());
        assert!(dir.join("README.txt").exists());
        // A new version arrives for one file only, then the installation
        // fails: the others come back, the new file stays.
        fs::write(dir.join("tsubame.dic"), "new").unwrap();
        let back = put_back(&dir, "{ABC-123}");
        assert_eq!(back.len(), 2, "{back:?}");
        assert_eq!(fs::read_to_string(dir.join("tsubame.dic")).unwrap(), "new");
        assert_eq!(
            fs::read_to_string(dir.join("x64/tsubame_tsf.dll")).unwrap(),
            "x64/tsubame_tsf.dll"
        );
        assert!(dir.join("tsubame.dic.old-ABC-123").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_upgrade_before_a_restart() {
        let dir = scratch("twice");
        set_aside(&dir, "one");
        for file in ["tsubame-host.exe", "tsubame.dic", "x64/tsubame_tsf.dll"] {
            fs::write(dir.join(file), "second").unwrap();
        }
        // The same stamp again (the same version installed twice) does not
        // overwrite what is still aside.
        let moved = set_aside(&dir, "one");
        assert!(moved.iter().all(|m| matches!(m, Moved::Done(..))));
        assert!(dir.join("tsubame.dic.old-one").exists());
        assert!(dir.join("tsubame.dic.old-one-2").exists());
        let aside = files_under(&dir)
            .into_iter()
            .filter(|f| is_aside(f.file_name().unwrap().to_str().unwrap()))
            .count();
        assert_eq!(aside, 6);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn deepest_first() {
        let dir = scratch("order");
        let files = files_under(&dir);
        assert!(
            files[0].ends_with("x64/tsubame_tsf.dll") || files[0].ends_with("licenses/LICENSE-MIT")
        );
        let dirs = dirs_under(&dir);
        assert_eq!(dirs.last().unwrap(), &dir);
        assert_eq!(dirs.len(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn own_dir_only() {
        #[cfg(windows)]
        let (good, bad) = (r"C:\Program Files\tsubame", r"C:\Program Files");
        #[cfg(not(windows))]
        let (good, bad) = ("/opt/programs/tsubame", "/opt/programs");
        assert!(is_own_dir(Path::new(good)));
        assert!(!is_own_dir(Path::new(bad)));
        assert!(!is_own_dir(Path::new("tsubame")));
    }

    #[test]
    fn stamps_are_plain() {
        assert_eq!(clean_stamp("{5D2A4971-57DA}"), "5D2A4971-57DA");
        assert_eq!(clean_stamp("..\\..\\x"), "x");
    }
    fn operations(pairs: &[(&str, &str)]) -> Vec<u16> {
        let mut value = Vec::new();
        for (source, target) in pairs {
            value.extend(source.encode_utf16());
            value.push(0);
            value.extend(target.encode_utf16());
            value.push(0);
        }
        value.push(0);
        value
    }

    #[test]
    fn deletions_of_installed_files_are_taken_back() {
        let value = operations(&[
            (r"\??\C:\Program Files\tsubame\x64\tsubame_tsf.dll", ""),
            (
                r"\??\C:\Program Files\tsubame\x64\tsubame_tsf.dll.old-ABC",
                "",
            ),
            (r"\??\C:\Program Files\tsubame\gone.dll", ""),
            (r"\??\C:\Program Files\tsubame-other\x.dll", ""),
            (
                r"\??\C:\Temp\a.tmp",
                r"!\??\C:\Program Files\tsubame\tsubame.dic",
            ),
            (r"\??\C:\PROGRAM FILES\TSUBAME\tsubame-host.exe", ""),
            (r"\??\C:\Program Files\tsubame", ""),
        ]);
        let installed = |path: &str| {
            let path = path.to_lowercase();
            path.ends_with(r"x64\tsubame_tsf.dll")
                || path.ends_with("tsubame-host.exe")
                || path.ends_with(".old-abc")
        };
        let (kept, dropped) =
            without_deletions_of(&value, r"C:\Program Files\tsubame\", installed).unwrap();
        assert_eq!(
            dropped,
            [
                r"C:\Program Files\tsubame\x64\tsubame_tsf.dll",
                r"C:\PROGRAM FILES\TSUBAME\tsubame-host.exe",
            ]
        );
        assert_eq!(
            kept,
            operations(&[
                (
                    r"\??\C:\Program Files\tsubame\x64\tsubame_tsf.dll.old-ABC",
                    ""
                ),
                (r"\??\C:\Program Files\tsubame\gone.dll", ""),
                (r"\??\C:\Program Files\tsubame-other\x.dll", ""),
                (
                    r"\??\C:\Temp\a.tmp",
                    r"!\??\C:\Program Files\tsubame\tsubame.dic"
                ),
                (r"\??\C:\Program Files\tsubame", ""),
            ])
        );
    }

    #[test]
    fn nothing_to_take_back() {
        let value = operations(&[(r"\??\C:\Temp\a.tmp", "")]);
        assert!(without_deletions_of(&value, r"C:\Program Files\tsubame", |_| true).is_none());
        assert!(without_deletions_of(&[0], r"C:\Program Files\tsubame", |_| true).is_none());
        assert!(without_deletions_of(&[], r"C:\Program Files\tsubame", |_| true).is_none());
    }

    #[test]
    fn everything_taken_back_leaves_an_empty_list() {
        let value = operations(&[(r"\??\C:\Program Files\tsubame\tsubame.dic", "")]);
        let (kept, dropped) =
            without_deletions_of(&value, r"C:\Program Files\tsubame", |_| true).unwrap();
        assert_eq!(kept, [0]);
        assert_eq!(dropped.len(), 1);
    }
}
