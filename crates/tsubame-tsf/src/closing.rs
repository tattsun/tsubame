//! What a key does about the decision for the focused place: whether it
//! may be read and composed in. Plain computation, tested everywhere; the
//! text service (`service.rs`) acts on the answer.
//!
//! A place can close to input and open again without the focus moving: an
//! application makes a field read-only or disables the keyboard there for
//! a moment (a chat box while a message is sent, a form that locks a field
//! during a request), or turns a field into a password edit control in
//! place. The cheap signs of that (`edit::is_closed_to_input`) are checked
//! at every key. A place disabled for another reason (secure mode, a
//! password or PIN input scope, an application that kept refusing edits
//! or compositions, `refusals.rs`) stays disabled until the focus moves.

/// What to do at a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtKey {
    /// Nothing is decided yet: look at the place.
    Inspect,
    /// The place has closed since it was decided: disable it, and remember
    /// that it was for that reason.
    Close,
    /// The place was disabled because it was closed, and is open again:
    /// forget the decision and look at the place again the whole way, so
    /// that secure mode and the input scopes still decide.
    Reopen,
    /// The decision holds.
    Keep,
}

/// What to do at a key, from what is decided for the focused place:
/// `known`, whether anything is; `disabled`, whether that is "disabled";
/// `because_closed`, whether it was disabled because the place was closed
/// to input; and `closed_now`, asked only when the answer depends on it.
pub fn at_key(
    known: bool,
    disabled: bool,
    because_closed: bool,
    closed_now: impl FnOnce() -> bool,
) -> AtKey {
    if !known {
        return AtKey::Inspect;
    }
    if disabled && !because_closed {
        return AtKey::Keep;
    }
    match (disabled, closed_now()) {
        (false, true) => AtKey::Close,
        (true, false) => AtKey::Reopen,
        _ => AtKey::Keep,
    }
}

#[cfg(test)]
mod tests {
    use super::{AtKey, at_key};

    /// `closed_now` for a test, which must not be asked.
    fn unasked() -> bool {
        panic!("asked whether the place is closed")
    }

    #[test]
    fn an_undecided_place_is_looked_at() {
        assert_eq!(at_key(false, true, false, unasked), AtKey::Inspect);
        assert_eq!(at_key(false, true, true, unasked), AtKey::Inspect);
    }

    #[test]
    fn an_open_place_that_closes_is_disabled() {
        // Normal or private alike.
        assert_eq!(at_key(true, false, false, || true), AtKey::Close);
        assert_eq!(at_key(true, false, false, || false), AtKey::Keep);
    }

    #[test]
    fn a_place_closed_for_a_while_is_looked_at_again_when_it_opens() {
        assert_eq!(at_key(true, true, true, || false), AtKey::Reopen);
        assert_eq!(at_key(true, true, true, || true), AtKey::Keep);
    }

    #[test]
    fn a_place_disabled_for_another_reason_stays_disabled() {
        // Secure mode, a password scope, refused edit sessions: whether it
        // is closed to input is not even asked.
        assert_eq!(at_key(true, true, false, unasked), AtKey::Keep);
    }
}
