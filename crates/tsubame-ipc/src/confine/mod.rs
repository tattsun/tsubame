//! What the engine host takes away from itself as it starts.
//!
//! The host holds everything the user types and the user's data, and on
//! Windows it also serves sandboxed applications through an endpoint of
//! their own (`docs/ipc-security.md`, "One host, two ways in"). What it
//! does not need, it gives up before it serves anyone, so that a flaw in it
//! gives less away. [`confine`] does that once, at start, and then checks
//! from inside what is in force, as the worker checks its own lockdown; the
//! host reports the result in `STATUS` (protocol 13, [`Protections`]).
//!
//! On Windows ([`windows`](self) module, `docs/ipc-security.md`, "The
//! host's own confinement"):
//!
//! * every privilege of its token is removed, except the one to pass
//!   through directories (`SeChangeNotifyPrivilege`), which everyone has
//!   and without which opening a file would depend on the rights to every
//!   folder above it. Removed, not disabled: nothing can enable them again;
//! * mitigation policies: no code made at run time, no legacy extension
//!   points, no images from remote shares or labelled low, images from the
//!   system directory first, invalid handles raise an exception, and only
//!   images Microsoft signed are loaded (the host imports nothing else).
//!
//! The host may still start processes: it starts the inference process,
//! which gets far less again (`worker`). Unlike the worker, the host does
//! not refuse to run if something did not take: it reports it, and the
//! tests fail on it. A host that cannot convert would protect nothing. The
//! exception is a macOS release's host, and any that serves a Mach service:
//! it serves only in its own sandbox, and stops without it.
//!
//! On macOS ([`macos`](self) module) the host applies a sandbox profile to
//! itself that refuses IP networking and starting programs, unless it
//! starts programs of its own: a process started inside a sandbox cannot
//! apply one of its own, which the inference program must. In an
//! application bundle launchd starts the inference program, so the host
//! starts none.
//!
//! On Linux the host takes nothing away: [`confine`] returns empty
//! [`Protections`].

pub use crate::proto::Protections;

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

#[cfg(windows)]
pub(crate) use windows::logon_id;
#[cfg(windows)]
pub use windows::{Inspection, inspect};

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos;

/// Bits of [`Protections::wanted`] and [`Protections::held`].
pub mod protection {
    /// The token has no privilege but the one to pass through directories
    /// (`SeChangeNotifyPrivilege`), if that.
    pub const PRIVILEGES: u16 = 1 << 0;
    /// No memory can be made executable, so no code that was not in an
    /// image file can run (Arbitrary Code Guard).
    pub const NO_DYNAMIC_CODE: u16 = 1 << 1;
    /// No legacy extension points: AppInit DLLs, Winsock layered service
    /// providers, global window hooks, legacy input methods.
    pub const NO_EXTENSION_POINTS: u16 = 1 << 2;
    /// No images from remote shares.
    pub const NO_REMOTE_IMAGES: u16 = 1 << 3;
    /// No images labelled low integrity (written by a sandboxed process).
    pub const NO_LOW_LABEL_IMAGES: u16 = 1 << 4;
    /// DLLs are looked for in the system directory first.
    pub const SYSTEM32_FIRST: u16 = 1 << 5;
    /// Using a handle that is not valid raises an exception, which ends the
    /// process, instead of returning an error; permanently.
    pub const STRICT_HANDLES: u16 = 1 << 6;
    /// Only images signed by Microsoft are loaded.
    pub const MICROSOFT_SIGNED_ONLY: u16 = 1 << 7;
    /// macOS: no IP networking, among the other things that the sandbox
    /// profile the host applies to itself refuses.
    pub const NO_IP_NETWORK: u16 = 1 << 8;

    /// Every bit this build knows.
    pub const ALL: u16 = 0x1ff;

    /// What the Windows host asks for.
    pub const WINDOWS: u16 = 0xff;

    /// What the host asks for on this system (on macOS, when it starts no
    /// program of its own).
    pub const WANTED: u16 = if cfg!(windows) {
        WINDOWS
    } else if cfg!(target_os = "macos") {
        NO_IP_NETWORK
    } else {
        0
    };

    /// Short names of the bits, for people, in the order of the bits.
    pub const NAMES: [(u16, &str); 9] = [
        (PRIVILEGES, "no privileges"),
        (NO_DYNAMIC_CODE, "no dynamic code"),
        (NO_EXTENSION_POINTS, "no extension points"),
        (NO_REMOTE_IMAGES, "no remote images"),
        (NO_LOW_LABEL_IMAGES, "no low-label images"),
        (SYSTEM32_FIRST, "System32 first"),
        (STRICT_HANDLES, "strict handle checks"),
        (MICROSOFT_SIGNED_ONLY, "Microsoft-signed images only"),
        (NO_IP_NETWORK, "no IP networking"),
    ];

    /// The names of `bits`, joined with commas; `none` for none. Bits this
    /// build does not know are counted.
    pub fn describe(bits: u16) -> String {
        let mut names: Vec<String> = NAMES
            .iter()
            .filter(|(bit, _)| bits & bit != 0)
            .map(|(_, name)| (*name).to_string())
            .collect();
        let unknown = (bits & !ALL).count_ones();
        if unknown > 0 {
            names.push(format!("{unknown} more unknown to this build"));
        }
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(", ")
        }
    }
}

/// Takes away from this process what the engine host does not need, then
/// checks from inside what is in force. Call it once, as the host starts,
/// before it serves anyone. Each step that fails is left out and shows in
/// the result; nothing is undone.
///
/// `children`: whether this process is to start programs of its own (the
/// inference program, as its child). On macOS the host's sandbox is then
/// left out, since a program started inside it could not apply its own;
/// elsewhere it changes nothing.
///
/// Permanent for the process: only for the host's own program, never in a
/// process that serves anything else (a test that calls it should do so in
/// a process of its own).
pub fn confine(children: bool) -> Protections {
    #[cfg(windows)]
    {
        let _ = children;
        windows::confine()
    }
    #[cfg(target_os = "macos")]
    {
        macos::confine(children)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = children;
        Protections::default()
    }
}

#[cfg(test)]
mod tests {
    use super::protection::{self, describe};

    #[test]
    fn every_bit_has_a_name_in_order() {
        let mut all = 0;
        for (index, (bit, name)) in protection::NAMES.iter().enumerate() {
            assert_eq!(*bit, 1 << index, "{name}");
            all |= bit;
        }
        assert_eq!(all, protection::ALL);
    }

    #[test]
    fn bits_are_described_for_people() {
        assert_eq!(describe(0), "none");
        assert_eq!(
            describe(protection::PRIVILEGES | protection::STRICT_HANDLES),
            "no privileges, strict handle checks"
        );
        assert_eq!(
            describe(protection::NO_DYNAMIC_CODE | 0x0600),
            "no dynamic code, 2 more unknown to this build"
        );
        assert_eq!(describe(protection::NO_IP_NETWORK), "no IP networking");
    }
}
