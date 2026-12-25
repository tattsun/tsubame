//! The C interface the Swift program calls (`include/tsubame_update.h`).
//!
//! `tsubame_update_run` runs the program for its command line, on the
//! caller's thread, calling back into Swift to fetch and to open Installer
//! ([`Callbacks`]); Swift calls [`tsubame_update_allows`] for every
//! address and redirect it is about to follow. A panic is caught here and
//! ends the run with code 70; it never crosses into Swift.

use std::ffi::{CStr, CString, c_char, c_void};
use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use tsubame_update::mac::{self, Apple};
use tsubame_update::macos::{self, Assessment, Config, Ended, Fetched, Machine, Mode, Policy, Ran};
use tsubame_update::sshsig::Crypto;
use tsubame_update::version::Version;

/// What Swift does for the core: fetch an address into a file, and open
/// a package in Installer. Each returns 0 (done), 1 (fetch: not there,
/// 404) or 2 (failed, and writes why into `message`, NUL-terminated,
/// within `message_size` bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Callbacks {
    pub context: *mut c_void,
    pub fetch: Option<
        unsafe extern "C" fn(
            context: *mut c_void,
            address: *const c_char,
            limit: u64,
            into: *const c_char,
            message: *mut c_char,
            message_size: usize,
        ) -> i32,
    >,
    pub open: Option<
        unsafe extern "C" fn(
            context: *mut c_void,
            package: *const c_char,
            message: *mut c_char,
            message_size: usize,
        ) -> i32,
    >,
}

/// The policy of the run in progress, for [`tsubame_update_allows`].
static POLICY: Mutex<Option<Policy>> = Mutex::new(None);

const MESSAGE: usize = 1024;

/// The text Swift wrote into a message buffer.
fn message(buffer: &[u8]) -> String {
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end]).into_owned()
}

fn c_path(path: &Path) -> Result<CString, String> {
    CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| format!("{} holds a NUL", path.display()))
}

/// The machine as Swift and this crate make it.
struct Swift {
    callbacks: Callbacks,
    lock: Option<File>,
    /// A test build told `installer skip`; never the shipped program.
    skip_installer: bool,
}

impl Machine for Swift {
    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    fn crypto(&self) -> &dyn Crypto {
        &Apple
    }

    fn fetch(&mut self, address: &str, limit: u64, into: &Path) -> Result<Fetched, String> {
        let fetch = self.callbacks.fetch.ok_or("no fetch")?;
        let address_c = CString::new(address).map_err(|_| "an address with a NUL".to_string())?;
        let into_c = c_path(into)?;
        let mut buffer = vec![0u8; MESSAGE];
        // SAFETY: Swift's function, with live strings and a buffer of the
        // size given; it returns before they are dropped.
        let code = unsafe {
            fetch(
                self.callbacks.context,
                address_c.as_ptr(),
                limit,
                into_c.as_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            )
        };
        match code {
            0 => {
                let size = std::fs::symlink_metadata(into)
                    .map_err(|error| format!("{}: {error}", into.display()))?
                    .len();
                if size > limit {
                    return Err(format!("{address}: longer than {limit} bytes"));
                }
                Ok(Fetched::Body(size))
            }
            1 => Ok(Fetched::NotFound),
            _ => Err(message(&buffer)),
        }
    }

    fn hash_file(&self, path: &Path) -> Result<([u8; 32], u64), String> {
        mac::hash_file(path)
    }

    fn pkgutil(&self, path: &Path) -> Result<Ran, String> {
        mac::pkgutil(path)
    }

    fn assess(&self, path: &Path) -> Result<Assessment, String> {
        mac::assess(path)
    }

    fn open_in_installer(&mut self, path: &Path) -> Result<(), String> {
        if self.skip_installer {
            println!("test build: Installer not asked to open {}", path.display());
            return Ok(());
        }
        let open = self.callbacks.open.ok_or("no Installer")?;
        let path_c = c_path(path)?;
        let mut buffer = vec![0u8; MESSAGE];
        // SAFETY: as for fetch.
        let code = unsafe {
            open(
                self.callbacks.context,
                path_c.as_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            )
        };
        if code == 0 {
            Ok(())
        } else {
            Err(message(&buffer))
        }
    }

    fn lock(&mut self, path: &Path) -> Result<bool, String> {
        match mac::lock(path)? {
            Some(file) => {
                self.lock = Some(file);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn random(&mut self) -> u64 {
        mac::random()
    }
}

const USAGE: &str = "usage: tsubame-update scheduled [--now] | check | verify-release <folder>|- <version> [--trial]

  scheduled           the launchd agent's run, every 20 minutes: once a check
                      is due (once a day) and at a random start, when
                      automatic updates are on, checks the latest release,
                      downloads and checks its package, and opens it in
                      Installer once; --now: at once, and opens it again
  check               what the latest release offers, asked of GitHub also
                      when automatic updates are off; nothing is downloaded,
                      remembered or opened
  verify-release      a release's macOS files, as the updater of <version>
                      would take them, offline (the release workflow): in a
                      folder of the program's container, or, with -, sent on
                      standard input (stream.rs)";

/// The configuration: the shipped one, or a test build's. `home` is the
/// program's home folder, its container's in App Sandbox.
fn config(home: &Path) -> Result<Config, String> {
    #[cfg(feature = "test-config")]
    if let Ok(text) = std::env::var(crate::config::TEST_CONFIG) {
        return crate::config::from_test_file(&text, home, &Apple);
    }
    Ok(crate::config::shipped(home))
}

/// Whether a test build's configuration says `installer skip`.
fn installer_skipped() -> bool {
    #[cfg(feature = "test-config")]
    if let Ok(text) = std::env::var(crate::config::TEST_CONFIG) {
        return crate::config::installer_skipped(&text);
    }
    false
}

/// The files of `verify-release -`, read from standard input into a new
/// folder of the program's own.
fn received() -> Result<PathBuf, String> {
    let into = std::env::temp_dir().join(format!("verify-release-{}", std::process::id()));
    let stdin = std::io::stdin();
    crate::stream::read(&mut stdin.lock(), &into)?;
    Ok(into)
}

fn main(args: &[String], home: &Path, callbacks: Callbacks) -> Ended {
    let fail = |code, line: &str| {
        eprintln!("{line}");
        Ended { code, status: None }
    };
    let config = match config(home) {
        Ok(config) => config,
        Err(why) => return fail(1, &why),
    };
    if let Ok(mut policy) = POLICY.lock() {
        *policy = Some(config.policy.clone());
    }
    let mut machine = Swift {
        callbacks,
        lock: None,
        skip_installer: installer_skipped(),
    };
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["scheduled"] => macos::run(&config, Mode::Scheduled { now: false }, &mut machine),
        ["scheduled", "--now"] => macos::run(&config, Mode::Scheduled { now: true }, &mut machine),
        ["check"] => macos::run(&config, Mode::Check, &mut machine),
        ["verify-release", folder, version, rest @ ..]
            if rest.is_empty() || rest == ["--trial"] =>
        {
            let Some(version) = Version::parse(version) else {
                return fail(2, &format!("not a version: {version}"));
            };
            let sent = *folder == "-";
            let folder = if sent {
                match received() {
                    Ok(folder) => folder,
                    Err(why) => return fail(1, &format!("the files on standard input: {why}")),
                }
            } else {
                PathBuf::from(folder)
            };
            let mut lines = Vec::new();
            let verified = macos::verify_release(
                &config,
                &folder,
                &version,
                !rest.is_empty(),
                &machine,
                &mut lines,
            );
            if sent {
                let _ = std::fs::remove_dir_all(&folder);
            }
            for line in lines {
                println!("{line}");
            }
            match verified {
                Ok(()) => {
                    println!("the Mac's updater of {version} would open it");
                    Ended {
                        code: 0,
                        status: None,
                    }
                }
                Err(why) => fail(1, &format!("refused: {why}")),
            }
        }
        #[cfg(feature = "test-config")]
        [command, rest @ ..] if command.starts_with("test-") => {
            crate::config::test_command(&config, command, rest)
        }
        _ => fail(2, USAGE),
    }
}

/// Runs the program for its arguments (`argv[1..]`). Returns its exit
/// code; writes into `*status` (if not null) the lines the settings app
/// shows of the run, to be freed with [`tsubame_update_free`], or null
/// when they are not to change.
///
/// `home` is the program's home folder, which in App Sandbox is its
/// container's (Foundation's `NSHomeDirectory()`).
///
/// # Safety
///
/// `argv` holds `argc` NUL-terminated strings, `home` is one; `callbacks`
/// is a live structure whose functions may be called during the run.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_update_run(
    argc: i32,
    argv: *const *const c_char,
    home: *const c_char,
    callbacks: *const Callbacks,
    status: *mut *mut c_char,
) -> i32 {
    if home.is_null() {
        return 70;
    }
    // SAFETY: the caller promises a NUL-terminated string.
    let home = PathBuf::from(
        unsafe { CStr::from_ptr(home) }
            .to_string_lossy()
            .into_owned(),
    );
    let mut args = Vec::new();
    for i in 1..argc.max(0) as usize {
        // SAFETY: the caller promises `argc` strings.
        let arg = unsafe { CStr::from_ptr(*argv.add(i)) };
        args.push(arg.to_string_lossy().into_owned());
    }
    // SAFETY: the caller promises a live structure.
    let callbacks = unsafe { *callbacks };
    let ended = catch_unwind(AssertUnwindSafe(|| main(&args, &home, callbacks))).unwrap_or(Ended {
        code: 70,
        status: None,
    });
    if !status.is_null() {
        let text = ended
            .status
            .and_then(|text| CString::new(text).ok())
            .map_or(std::ptr::null_mut(), CString::into_raw);
        // SAFETY: the caller gave a place for the pointer.
        unsafe { *status = text };
    }
    ended.code
}

/// Whether the run in progress may fetch `address`, or follow a redirect
/// to it: `https` on GitHub's two hosts (or a test build's server).
///
/// # Safety
///
/// `address` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_update_allows(address: *const c_char) -> bool {
    if address.is_null() {
        return false;
    }
    // SAFETY: the caller promises a NUL-terminated string.
    let Ok(address) = unsafe { CStr::from_ptr(address) }.to_str() else {
        return false;
    };
    catch_unwind(|| {
        POLICY
            .lock()
            .ok()
            .and_then(|policy| policy.as_ref().map(|p| p.allows(address).is_ok()))
            .unwrap_or(false)
    })
    .unwrap_or(false)
}

/// The version of tsubame this updater belongs to, for the User-Agent of
/// its requests (`tsubame-update/<version>`, as on Windows).
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_update_version() -> *const c_char {
    static VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\0");
    VERSION.as_ptr().cast()
}

/// Frees a string `tsubame_update_run` returned.
///
/// # Safety
///
/// `text` is null or a string `tsubame_update_run` returned, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_update_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: made by CString::into_raw above.
        drop(unsafe { CString::from_raw(text) });
    }
}
