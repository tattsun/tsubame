//! Versions of tsubame, as a frontend compares its own with the engine
//! host's.
//!
//! An application that was running when tsubame was updated keeps the text
//! service it loaded (Windows cannot replace a DLL in use), and that older
//! text service talks to the newer host the update started. The host's
//! `STATUS` names its version ([`crate::HostEngine::host_version`]), so the
//! text service can tell, and say so once (`docs/windows-frontend.md`,
//! "An application that runs an older version").

/// Whether `host` is a later version than `own`. Both are versions as
/// Cargo writes them, three numbers (`0.4.0`); what follows a `-` or a `+`
/// (a pre-release, build information) is not compared, so `0.4.0-beta`
/// counts as `0.4.0`. A version that does not read as three numbers is
/// never later, and nothing is later than one.
pub fn is_later(host: &str, own: &str) -> bool {
    match (numbers(host), numbers(own)) {
        (Some(host), Some(own)) => host > own,
        _ => false,
    }
}

/// The three numbers of a version.
fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| {
        // `u64::from_str` would take a leading `+`; nothing but digits
        // counts here.
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            None
        } else {
            part.parse::<u64>().ok()
        }
    });
    let major = parts.next()??;
    let minor = parts.next()??;
    let patch = parts.next()??;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::is_later;

    #[test]
    fn a_later_version_is_later_by_any_of_its_numbers() {
        assert!(is_later("0.4.0", "0.3.0"));
        assert!(is_later("0.3.1", "0.3.0"));
        assert!(is_later("1.0.0", "0.9.9"));
        assert!(is_later("0.10.0", "0.9.0"));
    }

    #[test]
    fn the_same_or_an_earlier_version_is_not_later() {
        assert!(!is_later("0.3.0", "0.3.0"));
        assert!(!is_later("0.2.0", "0.3.0"));
        assert!(!is_later("0.9.0", "0.10.0"));
    }

    #[test]
    fn a_pre_release_or_build_counts_as_its_numbers() {
        assert!(!is_later("0.4.0-beta.1", "0.4.0"));
        assert!(!is_later("0.4.0", "0.4.0-beta.1"));
        assert!(is_later("0.4.0+ci.7", "0.3.0"));
    }

    #[test]
    fn what_does_not_read_as_a_version_is_never_later_nor_earlier() {
        for odd in [
            "", "test", "0.4", "0.4.0.1", "+1.0.0", "0.+4.0", "0..0", "v0.4.0",
        ] {
            assert!(!is_later(odd, "0.3.0"), "{odd:?}");
            assert!(!is_later("0.4.0", odd), "{odd:?}");
        }
    }
}
