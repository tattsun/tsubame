//! macOS: the engine host's own sandbox.
//!
//! The host applies a sandbox profile of its own ([`PROFILE`]) to itself
//! with `sandbox_init`, as the inference program applies the system's
//! pure-computation one. It refuses IP networking, as the system's
//! built-in profile for that does, and besides: the system's resolver of
//! names, starting or forking any program, sending Apple events, opening
//! anything through Launch Services, submitting a job to launchd, and
//! looking up the services that would do one of those for the host or
//! fetch something for it. Everything the host needs stays allowed: its
//! files, its Unix sockets, the Mach services it serves and the ones it
//! looks up, its bundle's inference service. Every other system service
//! stays allowed too (`allow default`). App Sandbox would refuse those, but
//! a host in it could neither watch nor end the inference service.
//!
//! A sandbox is for the rest of the process's life and is inherited by
//! every process it starts, inside which a second one cannot be applied;
//! so the host applies it only when it starts no program of its own (in a
//! bundle, launchd starts the inference program for it).
//!
//! The `unsafe` here is the calls into the system's sandbox library; each
//! says why it is sound.
use std::ffi::{c_char, c_int};

use super::{Protections, protection};

/// The host's sandbox, in the system's sandbox profile language. Each rule
/// refuses one way out of the process that the host does not use; the
/// from-inside test (`tests/confine_macos.rs`) tries each. The services of
/// URL downloads go by the prefix of their names (`com.apple.nsurl`), so
/// that the host's bytes name none of them: the import check refuses a
/// program that does (`scripts/check-macho-imports.py`).
pub(super) const PROFILE: &std::ffi::CStr = c"(version 1)
(allow default)
(deny network* (local ip) (remote ip))
(deny network-outbound (literal \"/private/var/run/mDNSResponder\"))
(deny process-exec* process-fork)
(deny appleevent-send lsopen job-creation)
(deny mach-lookup
  (global-name \"com.apple.dnssd.service\")
  (global-name \"com.apple.coreservices.launchservicesd\")
  (global-name-regex #\"^com\\.apple\\.lsd\\.\")
  (global-name-regex #\"^com\\.apple\\.nsurl\"))
";

unsafe extern "C" {
    /// With `flags` 0, `profile` is the text of a profile.
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(error: *mut c_char);
    /// In libSystem (libsystem_sandbox), not in the SDK's headers: 1 if
    /// process `pid` is sandboxed (or, with an operation, if that operation
    /// is denied to it).
    fn sandbox_check(pid: libc::pid_t, operation: *const c_char, filter: c_int, ...) -> c_int;
}

/// `SANDBOX_FILTER_NONE`: no argument follows.
const SANDBOX_FILTER_NONE: c_int = 0;

/// Applies the host's sandbox ([`PROFILE`]), unless the host will start
/// programs of its own (`children`), and says what holds.
pub(super) fn confine(children: bool) -> Protections {
    if children {
        return Protections::default();
    }
    let applied = apply();
    Protections {
        wanted: protection::NO_IP_NETWORK,
        // Only a sandbox of this profile counts: one that something else
        // applied before (a test under `sandbox-exec`, say) makes the call
        // fail, and may allow anything.
        held: if applied && sandboxed() {
            protection::NO_IP_NETWORK
        } else {
            0
        },
        privileges: 0,
    }
}

/// Whether `sandbox_init` applied the profile. If it did not, what it said
/// goes to standard error (a profile the system no longer understands
/// would say which rule).
fn apply() -> bool {
    let mut error: *mut c_char = std::ptr::null_mut();
    // SAFETY: the profile is a NUL-terminated constant; `error` is a valid
    // place for the message pointer, which is read and then freed below
    // with the function the API prescribes.
    let rc = unsafe { sandbox_init(PROFILE.as_ptr(), 0, &raw mut error) };
    if !error.is_null() {
        // SAFETY: a non-null `error` is a NUL-terminated message allocated
        // by sandbox_init, freed right after it is copied.
        let message = unsafe { std::ffi::CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: as above.
        unsafe { sandbox_free_error(error) };
        eprintln!("tsubame: the sandbox was not applied: {message}");
    }
    rc == 0
}

/// Whether the kernel says this process is in a sandbox.
fn sandboxed() -> bool {
    // SAFETY: with a null operation the call asks only whether the process
    // is sandboxed, and takes no further argument.
    unsafe { sandbox_check(libc::getpid(), std::ptr::null(), SANDBOX_FILTER_NONE) == 1 }
}
