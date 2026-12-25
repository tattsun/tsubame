//! Where the engine host is, and how it gets started.
//!
//! # Layout
//!
//! tsubame is installed into one directory that only administrators can
//! write (`%ProgramFiles%\tsubame`):
//!
//! ```text
//! tsubame\tsubame-host.exe      the engine host (64-bit)
//! tsubame\tsubame-settings.exe  the settings program (64-bit; `crate::tools`)
//! tsubame\tsubame.dic           the dictionary
//! tsubame\x64\tsubame_tsf.dll   this DLL, for 64-bit applications
//! tsubame\x86\tsubame_tsf.dll   this DLL, for 32-bit applications
//! ```
//!
//! The DLL finds the host and the dictionary relative to its own file and
//! nowhere else. In particular it reads no environment variable and no
//! per-user setting for this: the DLL also runs inside elevated programs,
//! and a path that an unprivileged program could influence would let it
//! have an elevated one start a program of its choice.
//!
//! # Starting
//!
//! The installer registers the host to start when the user signs in, so it
//! is normally there before the first key. The DLL also starts it when it
//! finds none (the user ended it, it crashed, or this is an elevated
//! program, which talks to an elevated host of its own that nothing else
//! starts). Creating a process takes milliseconds, which is too long for a
//! key event, so the request is handed to the process's thread pool: the
//! DLL still owns no thread, and the key does not wait. While a host is on
//! its way, keys stay in the composition as typed; with none, they are
//! direct input.
//!
//! The host is started out of the application's job object where the job
//! lets it go (`spawn_host`). Where it does not, the host would live only
//! as long as the job, which may be ended while other applications use the
//! host: Windows runs its accessibility helper `sethc.exe` in a job of
//! `winlogon.exe`'s when high contrast or sticky keys are switched, the
//! helper loads this DLL without anyone typing in it, and the job is ended
//! some time later. In such a process the DLL starts the host only once a
//! key has been typed there (`typed`); until then the link counts a host as
//! on its way, so that the first key is held while it starts.
//!
//! A DLL in a sandboxed process (an AppContainer or low integrity: a Store
//! application, the Start menu's search box) never starts the host. The
//! program would run in the same sandbox, which is not a host anyone should
//! use, and an AppContainer may not start it anyway. Such a DLL waits for
//! the ordinary host, which serves sandboxed processes through its
//! sandboxed endpoint.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use core::ffi::c_void;
use tsubame_frontend::HostEngine;
use tsubame_ipc::inline::{InlineOptions, LinkOptions};
use tsubame_ipc::transport::{
    Endpoint, IntegrityClass, children_stay_in_job, integrity_class, spawn_host,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::Threading::{PTP_CALLBACK_INSTANCE, TrySubmitThreadpoolCallback};

use crate::trace::{self, Counter};
use crate::{dll, guard};

/// Longest a request to the host may take on the application's thread. A
/// conversion takes the host well under a millisecond; this is for the
/// host that is stuck.
const CALL_TIMEOUT: Duration = Duration::from_millis(100);

/// Longest connecting to the host may take.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(50);

/// The files of an installation.
#[derive(Debug)]
pub struct Install {
    /// The engine host.
    pub host: PathBuf,
    /// The dictionary.
    pub dictionary: PathBuf,
    /// The settings program.
    pub settings: PathBuf,
}

/// The file this DLL was loaded from.
pub fn module_path() -> Option<PathBuf> {
    let mut buffer = vec![0u16; 512];
    loop {
        // SAFETY: the buffer is valid for `buffer.len()` units; the module
        // handle is this DLL's, or null (the test probe), which means the
        // program itself.
        let len = unsafe {
            GetModuleFileNameW(dll::instance(), buffer.as_mut_ptr(), buffer.len() as u32)
        } as usize;
        if len == 0 {
            return None;
        }
        if len < buffer.len() {
            return Some(PathBuf::from(OsString::from_wide(&buffer[..len])));
        }
        if buffer.len() >= 32_768 {
            return None;
        }
        buffer.resize(buffer.len() * 2, 0);
    }
}

/// The installation this DLL belongs to, if it is laid out as expected.
pub fn install() -> Option<&'static Install> {
    static INSTALL: OnceLock<Option<Install>> = OnceLock::new();
    INSTALL
        .get_or_init(|| {
            let dll = module_path()?;
            let root = dll.parent()?.parent()?;
            if !root.is_absolute() {
                return None;
            }
            Some(Install {
                host: root.join("tsubame-host.exe"),
                dictionary: root.join("tsubame.dic"),
                settings: root.join("tsubame-settings.exe"),
            })
        })
        .as_ref()
}

/// The engine as this DLL reaches it: every request that fails is counted
/// in the diagnostics, by why.
pub fn engine() -> HostEngine {
    let mut engine = HostEngine::new(link_options());
    engine.on_failure(trace::host_failure);
    engine
}

/// How this DLL connects to the host.
fn link_options() -> LinkOptions {
    let mut options = LinkOptions::new(Endpoint::new());
    options.client = InlineOptions {
        call_timeout: CALL_TIMEOUT,
        connect_timeout: CONNECT_TIMEOUT,
    };
    // Better conversions that the host works out after it has answered
    // are pushed to this connection; the state machine decides whether one
    // may still replace what is on screen.
    options.settings = vec![HostEngine::update_setting()];
    let sandboxed = matches!(integrity_class(), Ok(IntegrityClass::Sandboxed));
    if !sandboxed {
        // Suggestions come with each composition, as many as the user's
        // settings in the host allow (none if they are switched off); a
        // host older than suggestions is not asked. A sandboxed process
        // does not ask: the list would show it what the user typed in
        // other applications, and the host refuses it there
        // (`docs/suggestions.md`).
        options.settings.push(HostEngine::suggestion_setting());
    }
    // In a sandboxed process `Endpoint::new()` is the sandboxed endpoint,
    // and the host is not started from here (see the module's notes).
    // Elsewhere, only where there is a host to start: the link counts a
    // host it has asked for as on its way, and the state machine holds on
    // to what is typed meanwhile.
    if !sandboxed && install().is_some_and(|install| install.host.is_file()) {
        options.start_host = Some(Box::new(request_start));
    }
    options
}

/// Set while a request to start the host is waiting in the thread pool, so
/// that several threads that miss the host at once start it once.
static STARTING: AtomicBool = AtomicBool::new(false);

/// Set once a key has been typed in this process: the text service took
/// it (see the module's notes).
static TYPED: AtomicBool = AtomicBool::new(false);

/// Tells that a key has been typed in this process, one the text service
/// takes: from here on a host may be started from this process wherever
/// it would live.
pub fn typed() {
    TYPED.store(true, Ordering::Relaxed);
}

/// Whether a host may be started from this process now: anywhere it would
/// outlive this process's job, and elsewhere once a key has been typed.
fn may_start(stays_in_job: bool, typed: bool) -> bool {
    !stays_in_job || typed
}

/// Asks the thread pool to start the host. Returns at once, with whether a
/// start was asked for (or is under way); `false` while this process may
/// not start one yet.
fn request_start() -> bool {
    if !may_start(children_stay_in_job(), TYPED.load(Ordering::Relaxed)) {
        return false;
    }
    if install().is_none() || STARTING.swap(true, Ordering::AcqRel) {
        return true;
    }
    // SAFETY: the callback is a function of this DLL, which is never
    // unloaded once the text service has been used (see `dll::pin`); it
    // takes no context.
    let queued = unsafe {
        TrySubmitThreadpoolCallback(Some(start), core::ptr::null_mut(), core::ptr::null())
    };
    if queued == 0 {
        STARTING.store(false, Ordering::Release);
        trace::count(Counter::HostStartFailures);
    }
    true
}

/// Runs on a thread of the process's thread pool.
unsafe extern "system" fn start(_instance: PTP_CALLBACK_INSTANCE, _context: *mut c_void) {
    guard::run((), || {
        if let Some(install) = install() {
            let mut args: Vec<OsString> = vec![
                "serve".into(),
                "--dict".into(),
                install.dictionary.clone().into_os_string(),
                "--quiet".into(),
            ];
            args.extend(Endpoint::new().host_args());
            match spawn_host(&install.host, &args) {
                Ok(_) => {
                    trace::count(Counter::HostStarts);
                    trace::note("engine host started", 0);
                }
                Err(error) => {
                    trace::count(Counter::HostStartFailures);
                    trace::note(
                        "engine host could not be started, error",
                        i64::from(error.raw_os_error().unwrap_or(0)),
                    );
                }
            }
        }
    });
    STARTING.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::may_start;

    #[test]
    fn a_host_that_would_end_with_the_job_waits_for_the_first_key() {
        assert!(may_start(false, false));
        assert!(may_start(false, true));
        assert!(!may_start(true, false));
        assert!(may_start(true, true));
    }
}
