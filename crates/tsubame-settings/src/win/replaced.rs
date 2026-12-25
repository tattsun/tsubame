//! What an update does to this program while it runs (docs/updater.md,
//! "The settings stay open").
//!
//! The installer renames the files of an installation that programs hold,
//! this one among them, and puts the new ones in their places; if it fails
//! it gives them their names back. The windows of the version before go on,
//! with what was written in them. Here is how they know: another file has
//! this program's name, of a newer version.

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use tsubame_settings::updating::is_newer;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_READ_ATTRIBUTES, GetFileInformationByHandle,
};

/// The files the engine host is started from.
pub const HOST: &str = "tsubame-host.exe";
pub const DICTIONARY: &str = "tsubame.dic";
/// What the installer adds to a file's name when it renames it
/// (packaging/windows/setup/src/files.rs).
const ASIDE: &str = ".old-";

/// The version this program says it is: the package's, except in the build
/// CI makes to test an update of it, which says it is an earlier one
/// (`TSUBAME_SETTINGS_TEST_VERSION`, read nowhere else).
pub const VERSION: &str = match option_env!("TSUBAME_SETTINGS_TEST_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// A file, whatever its name: the volume, and its number there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileId(u32, u64);

impl FileId {
    pub fn of(path: &Path) -> Option<FileId> {
        // Attributes only, so that whoever has it open is not disturbed.
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .open(path)
            .ok()?;
        let mut told = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: a live handle and a structure valid for writes.
        let known = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut told) } != 0;
        known.then(|| {
            FileId(
                told.dwVolumeSerialNumber,
                u64::from(told.nFileIndexHigh) << 32 | u64::from(told.nFileIndexLow),
            )
        })
    }
}

/// This program's file, as it was when the program started.
#[derive(Debug)]
pub struct Own {
    pub path: PathBuf,
    id: Option<FileId>,
    version: &'static str,
}

impl Own {
    pub fn now() -> Option<Own> {
        let path = std::env::current_exe().ok()?;
        let id = FileId::of(&path);
        Some(Own {
            path,
            id,
            version: VERSION,
        })
    }

    /// The version of the file an update has put in this one's place, if
    /// it has. Not before the installer is done: it still has the engine
    /// host's file under its other name until then, for the case that it
    /// fails. And only a newer version: a window of the new one, opened
    /// while the installer still ran, is not told that it was updated when
    /// the installer fails after that and the one before comes back.
    pub fn replaced(&self) -> Option<String> {
        let dir = self.path.parent()?;
        if FileId::of(&self.path)? == self.id? || set_aside(dir, HOST) {
            return None;
        }
        super::older::version(&self.path).filter(|version| is_newer(version, self.version))
    }
}

/// Whether `dir` has a file that was `name` and was set aside.
fn set_aside(dir: &Path, name: &str) -> bool {
    let start = format!("{name}{ASIDE}");
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with(&start))
    })
}

/// Whether tsubame is installed in `dir`, also while it is being replaced.
pub fn is_installation(dir: &Path) -> bool {
    dir.join(HOST).is_file() || set_aside(dir, HOST)
}

/// Whether the installation in `dir` is being replaced, so that its engine
/// host is not to be started: the updater says that it installs, or the
/// files are not all there.
pub fn installing(dir: &Path) -> bool {
    !dir.join(HOST).is_file() || !dir.join(DICTIONARY).is_file() || super::updates::installing(dir)
}

/// Whether `path` is the program `own`, under its name or under the one an
/// update gave it.
pub fn is_same_program(path: &str, own: &Path) -> bool {
    let own = own.to_string_lossy().to_lowercase();
    path.to_lowercase()
        .strip_prefix(&own)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(ASIDE))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tsubame-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["tsubame-settings.exe", HOST, DICTIONARY] {
            std::fs::write(dir.join(file), file).unwrap();
        }
        dir
    }

    /// A program file with version information: one of Windows' own.
    fn a_program() -> PathBuf {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32\\kernel32.dll")
    }

    /// As the installer does it: every file renamed, new ones written, the
    /// old ones deleted at the end; or, when it fails, the names given back.
    #[test]
    fn a_replaced_program_is_known_once_the_installer_is_done() {
        let new = super::super::older::version(&a_program()).expect("a version");
        assert!(is_newer(&new, VERSION), "{new}");
        for fails in [false, true] {
            let dir = directory(&format!("replaced-{fails}"));
            let path = dir.join("tsubame-settings.exe");
            let own = Own {
                id: FileId::of(&path),
                path: path.clone(),
                version: VERSION,
            };
            assert!(own.id.is_some());
            assert_eq!(own.replaced(), None);
            assert!(!installing(&dir) && is_installation(&dir));
            let aside = |file: &str| dir.join(format!("{file}{ASIDE}abc"));
            for file in ["tsubame-settings.exe", HOST, DICTIONARY] {
                std::fs::rename(dir.join(file), aside(file)).unwrap();
            }
            assert_eq!(own.replaced(), None);
            assert!(installing(&dir) && is_installation(&dir));
            std::fs::copy(a_program(), &path).unwrap();
            std::fs::write(dir.join(HOST), "new").unwrap();
            assert_eq!(own.replaced(), None, "not done yet");
            assert!(installing(&dir), "the dictionary is still missing");
            // A window of the new version, opened meanwhile.
            let early = Own {
                id: FileId::of(&path),
                path: path.clone(),
                version: "99999.0.0",
            };
            if fails {
                std::fs::remove_file(&path).unwrap();
                std::fs::remove_file(dir.join(HOST)).unwrap();
                for file in ["tsubame-settings.exe", HOST, DICTIONARY] {
                    std::fs::rename(aside(file), dir.join(file)).unwrap();
                }
                assert_eq!(own.replaced(), None, "the same file again");
                assert_ne!(FileId::of(&path), early.id);
                assert_eq!(early.replaced(), None, "the one before came back");
            } else {
                std::fs::write(dir.join(DICTIONARY), "new").unwrap();
                assert_eq!(own.replaced(), None, "not done yet");
                std::fs::remove_file(aside(HOST)).unwrap();
                std::fs::remove_file(aside(DICTIONARY)).unwrap();
                assert_eq!(own.replaced(), Some(new.clone()));
                assert_eq!(early.replaced(), None);
            }
            assert!(!installing(&dir) && is_installation(&dir));
            std::fs::remove_dir_all(&dir).unwrap();
        }
        assert!(!is_installation(&std::env::temp_dir()));
    }

    #[test]
    fn the_package_build_says_the_package_s_version() {
        if option_env!("TSUBAME_SETTINGS_TEST_VERSION").is_none() {
            assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
        }
    }

    #[test]
    fn a_program_is_the_same_under_the_name_an_update_gave_it() {
        let own = Path::new(r"C:\Program Files\tsubame\tsubame-settings.exe");
        for path in [
            r"C:\Program Files\tsubame\tsubame-settings.exe",
            r"c:\program files\TSUBAME\tsubame-settings.exe",
            r"C:\Program Files\tsubame\tsubame-settings.exe.old-ABC-1",
        ] {
            assert!(is_same_program(path, own), "{path}");
        }
        for path in [
            r"C:\Users\someone\tsubame-settings.exe",
            r"C:\Program Files\tsubame\tsubame-settings.exe.bak",
            r"C:\Program Files\tsubame\tsubame-host.exe",
            "",
        ] {
            assert!(!is_same_program(path, own), "{path}");
        }
    }
}
