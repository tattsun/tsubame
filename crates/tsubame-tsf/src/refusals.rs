//! When tsubame stops composing in a place whose application refuses what
//! it does there. Plain counting, tested everywhere; the text service
//! (`service.rs`) acts on the answers.
//!
//! An application can refuse in two ways. It turns down the edit session,
//! and nothing reaches the document; or it grants the session and does not
//! let a composition start or be written, and only final text gets in. The
//! two are counted apart, because a session that runs says nothing about
//! compositions: it is granted at every key in an application that never
//! shows one. Only refusals in a row count, so that an application that
//! refuses now and then is composed in as any other.

/// How many refusals of one kind in a row it takes.
pub const MOST: u32 = 3;

/// What the application of the focused place has refused in a row.
#[derive(Debug, Default)]
pub struct Refusals {
    sessions: u32,
    compositions: u32,
}

impl Refusals {
    /// An edit session was refused.
    pub fn session_refused(&mut self) {
        self.sessions = self.sessions.saturating_add(1);
    }

    /// An edit session ran.
    pub fn session_ran(&mut self) {
        self.sessions = 0;
    }

    /// Whether edit sessions have been refused so often that the next one
    /// decides.
    pub fn sessions_refused(&self) -> bool {
        self.sessions >= MOST
    }

    /// A session ran, and the application did not show the composition.
    /// Whether it has now happened so often that tsubame stops composing.
    pub fn composition_refused(&mut self) -> bool {
        self.compositions = self.compositions.saturating_add(1);
        self.compositions >= MOST
    }

    /// The application shows the composition.
    pub fn composition_shown(&mut self) {
        self.compositions = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::Refusals;

    #[test]
    fn compositions_refused_in_granted_sessions_add_up() {
        // An application that grants every session and shows no
        // composition.
        let mut refusals = Refusals::default();
        for stops in [false, false, true] {
            refusals.session_ran();
            assert_eq!(refusals.composition_refused(), stops);
        }
        assert!(!refusals.sessions_refused());
    }

    #[test]
    fn final_text_between_them_does_not_start_the_count_again() {
        // One key and Enter, three times: the sessions that insert the
        // text say nothing about compositions.
        let mut refusals = Refusals::default();
        for stops in [false, false, true] {
            refusals.session_ran();
            assert_eq!(refusals.composition_refused(), stops);
            refusals.session_ran();
        }
    }

    #[test]
    fn a_composition_that_is_shown_starts_the_count_again() {
        let mut refusals = Refusals::default();
        for _ in 0..5 {
            assert!(!refusals.composition_refused());
            assert!(!refusals.composition_refused());
            refusals.composition_shown();
        }
    }

    #[test]
    fn a_session_that_runs_starts_the_count_of_sessions_again() {
        let mut refusals = Refusals::default();
        for _ in 0..5 {
            refusals.session_refused();
            refusals.session_refused();
            assert!(!refusals.sessions_refused());
            refusals.session_ran();
        }
        refusals.session_refused();
        refusals.session_refused();
        refusals.session_refused();
        assert!(refusals.sessions_refused());
    }
}
