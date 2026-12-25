//! The notes that a list can have under it, two lines each ([`Note`]).
//!
//! # Private mode has ended
//!
//! The user signed out, or private mode was lost (`docs/user-data.md`): the
//! first list after that says so, in whichever application it is. The host
//! keeps whether it was shown (`tsubame_frontend::private`), not this
//! module.
//!
//! # An older version
//!
//! The note an application shows when it still runs an older version of
//! the text service than the engine host: after an update, until the
//! application is restarted.
//!
//! Windows cannot replace a DLL that a program has loaded, so an update
//! sets the old file aside (`docs/installer.md`) and every program that
//! was open keeps the text service it had. That text service talks to the
//! new engine host, which still speaks its protocol, and looks as it
//! looked then. The text service asks the host for its version on each
//! connection (`HostEngine::host_version`, from the host's `STATUS`, which
//! every protocol version has); when the host's is later than this DLL's
//! own, the first list the application shows, of candidates or of
//! suggestions, has two lines under it ([`Note::Older`]). They stay on that list
//! until it goes off screen, and never come back in that process, from any
//! of its threads.
//!
//! * Nothing comes up where a password is typed: tsubame composes nothing
//!   in a password field or on a secure desktop, so no list does.
//! * Nothing takes the focus: the list never does.
//! * A screen reader hears the note once, after the list's own
//!   announcements, as a UI Automation notification, and finds it as the
//!   list's help text while it is shown (`access`).
//! * An application that draws its lists itself (UI-less mode) shows
//!   nothing; the settings program's 更新 page names the applications
//!   that run an older version.

use std::sync::atomic::{AtomicU8, Ordering};

/// A note under a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    /// Private mode has ended without the user switching it off.
    PrivateEnded,
    /// This application runs an older version than the engine host.
    Older,
}

impl Note {
    /// What the note says, one string per line.
    pub fn lines(self) -> [&'static str; 2] {
        match self {
            Note::PrivateEnded => [
                "プライベート モードは終わりました。",
                "続けるときは、「あ / A」を右クリックして選んでください。",
            ],
            Note::Older => [
                "このアプリでは前のバージョンの tsubame が動いています。",
                "アプリを開き直すと新しいバージョンになります。",
            ],
        }
    }

    /// The note as one text, for screen readers.
    pub fn text(self) -> String {
        self.lines().concat()
    }

    /// The activity the note's notification belongs to (screen readers may
    /// let users choose by it).
    pub fn activity(self) -> &'static str {
        match self {
            Note::PrivateEnded => "tsubame.private-mode-ended",
            Note::Older => "tsubame.older-version",
        }
    }

    /// Whether a list that is about to be shown gets the note: private
    /// mode's whenever it is asked for, that of an older version once in a
    /// process ([`take`]).
    pub fn taken(self) -> bool {
        match self {
            Note::PrivateEnded => true,
            Note::Older => take(),
        }
    }

    /// The list that had the note has gone off screen, or its window was
    /// destroyed.
    pub fn gone(self) {
        if self == Note::Older {
            done();
        }
    }
}

/// The version this text service says it is: the package's, except in
/// the build CI makes to test this note, which says it is an earlier one
/// (`TSUBAME_TSF_TEST_VERSION`, read nowhere else).
pub const OWN_VERSION: &str = match option_env!("TSUBAME_TSF_TEST_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// Not shown in this process yet.
const UNSEEN: u8 = 0;
/// On a list on screen now.
const SHOWN: u8 = 1;
/// Shown, and that list has gone.
const DONE: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(UNSEEN);

/// Whether the note of an older version may still be shown in this process.
pub fn unseen() -> bool {
    STATE.load(Ordering::Acquire) == UNSEEN
}

/// Takes the note of an older version for a list that is about to be shown:
/// `true` for the first list of the process that asks, `false` ever after.
pub fn take() -> bool {
    STATE
        .compare_exchange(UNSEEN, SHOWN, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

/// The list that had the note of an older version has gone off screen (or
/// its window was destroyed): the note is not shown again in this process.
pub fn done() {
    STATE.store(DONE, Ordering::Release);
}

/// Where the note of an older version is, for the diagnostics.
pub fn state() -> &'static str {
    match STATE.load(Ordering::Acquire) {
        UNSEEN => "unseen",
        SHOWN => "shown",
        _ => "done",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_is_taken_once_and_never_again_after_its_list_has_gone() {
        // The only test that touches the process's state.
        assert!(unseen());
        assert_eq!(state(), "unseen");
        assert!(take());
        assert!(!unseen());
        assert_eq!(state(), "shown");
        assert!(!take());
        done();
        assert_eq!(state(), "done");
        assert!(!take());
        assert!(!unseen());
    }

    #[test]
    fn the_lines_are_plain_sentences_and_read_as_one() {
        for note in [Note::PrivateEnded, Note::Older] {
            let lines = note.lines();
            for line in lines {
                assert!(line.ends_with('。'), "{line}");
                assert!(!line.contains('\n'));
            }
            assert_eq!(note.text(), format!("{}{}", lines[0], lines[1]));
        }
    }

    #[test]
    fn the_package_build_says_the_package_s_version() {
        if option_env!("TSUBAME_TSF_TEST_VERSION").is_none() {
            assert_eq!(OWN_VERSION, env!("CARGO_PKG_VERSION"));
        }
    }
}
