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

/// The installation directory's name in Program Files (`tsubame.wxs`).
pub const DIR_NAME: &str = "tsubame";

/// Whether `given` is the installation directory the package fixes:
/// `tsubame` directly in the system's Program Files (`program_files`, as
/// Windows records it), in any case, with or without a final separator.
/// The elevated actions do nothing to any other directory: one that
/// someone other than an administrator can write to would let them steer
/// what the actions rename, stop or delete (docs/installer.md, "What runs
/// elevated").
pub fn is_installation_dir(given: &str, program_files: &str) -> bool {
    let trim = |path: &str| path.trim_end_matches(['\\', '/']).to_lowercase();
    let base = trim(program_files);
    !base.is_empty() && trim(given) == format!("{base}\\{DIR_NAME}")
}

/// Deletes `file`, or says why it could not.
pub fn delete(file: &Path) -> io::Result<()> {
    fs::remove_file(file)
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
    fn installation_dir_only() {
        let base = r"C:\Program Files";
        assert!(is_installation_dir(r"C:\Program Files\tsubame\", base));
        assert!(is_installation_dir(r"c:\program files\TSUBAME", base));
        assert!(is_installation_dir(
            r"C:\Program Files\tsubame\",
            r"C:\Program Files\"
        ));
        assert!(!is_installation_dir(r"C:\Program Files\", base));
        assert!(!is_installation_dir(r"C:\Program Files\tsubame\x64\", base));
        assert!(!is_installation_dir(r"C:\Users\someone\tsubame\", base));
        assert!(!is_installation_dir(
            r"C:\Program Files\..\Users\someone\tsubame",
            base
        ));
        assert!(!is_installation_dir(r"\\?\C:\Program Files\tsubame", base));
        assert!(!is_installation_dir(r"D:\Program Files\tsubame", base));
        assert!(!is_installation_dir(r"\tsubame", ""));
        assert!(!is_installation_dir("", ""));
    }

    #[test]
    fn stamps_are_plain() {
        assert_eq!(clean_stamp("{5D2A4971-57DA}"), "5D2A4971-57DA");
        assert_eq!(clean_stamp("..\\..\\x"), "x");
    }
}
