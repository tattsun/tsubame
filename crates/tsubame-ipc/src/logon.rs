//! Which sign-in of the user's a process runs in.
//!
//! Private mode lasts until the user signs out (`docs/user-data.md`), also
//! when the engine host is replaced meanwhile. A host that starts has to
//! tell whether what the host before it wrote down belongs to the same
//! sign-in; that is all a [`Logon`] is for. It says nothing about the user:
//! two numbers that Windows makes up, for the sign-in and for the start of
//! the machine.
//!
//! This is here because the engine host allows no `unsafe` code of its own.

/// How far apart, in seconds, two readings of [`Logon::started`] may be for
/// the same start of the machine. The time of the start is worked out from
/// the clock, which is set now and then, and from a counter that runs a
/// little fast or slow; ten minutes is more than both make in months.
const STARTED_TOLERANCE: u64 = 10 * 60;

/// A sign-in: from the user's signing in to their signing out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Logon {
    /// The number Windows gave the sign-in (the locally unique identifier
    /// of the logon session). No two sign-ins between two starts of the
    /// machine have the same.
    pub id: u64,
    /// When the machine was started, in seconds since 1970: after a restart
    /// Windows may give the same number again.
    pub started: u64,
}

impl Logon {
    /// The sign-in this process runs in, on Windows. `None` elsewhere: the
    /// host keeps private mode in memory only there.
    pub fn current() -> Option<Logon> {
        #[cfg(windows)]
        return Some(windows::current());
        #[cfg(not(windows))]
        None
    }

    /// Whether both are the same sign-in.
    pub fn is_same(&self, other: &Logon) -> bool {
        self.id == other.id && self.started.abs_diff(other.started) <= STARTED_TOLERANCE
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use std::time::{SystemTime, UNIX_EPOCH};

    use windows_sys::Win32::System::SystemInformation::GetTickCount64;

    use super::Logon;

    pub(super) fn current() -> Logon {
        // SAFETY: no preconditions.
        let up = unsafe { GetTickCount64() } / 1000;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        Logon {
            // A process can always read its own token. Should it fail, all
            // sign-ins since the machine started count as one: private mode
            // then lasts longer than it should, not shorter.
            id: crate::confine::logon_id().unwrap_or(0),
            started: now.saturating_sub(up),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_is_its_number_and_the_start_of_the_machine() {
        let logon = Logon {
            id: 0x5_1c3f,
            started: 1_766_600_000,
        };
        assert!(logon.is_same(&logon));
        // The clock was set, or the counter drifted.
        for started in [logon.started - 600, logon.started + 600] {
            assert!(logon.is_same(&Logon { started, ..logon }));
        }
        // Signed out and in again.
        assert!(!logon.is_same(&Logon {
            id: logon.id + 1,
            ..logon
        }));
        // Restarted, and by chance the same number.
        for started in [logon.started - 601, logon.started + 601] {
            assert!(!logon.is_same(&Logon { started, ..logon }));
        }
    }

    #[test]
    fn this_process_has_one_on_windows_only() {
        let first = Logon::current();
        assert_eq!(first.is_some(), cfg!(windows));
        if let Some(first) = first {
            assert_ne!(first.id, 0, "the token could not be read");
            assert!(first.is_same(&Logon::current().unwrap()));
        }
    }
}
