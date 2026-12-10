//! The clock the host hands to the converter, for conversions such as
//! `きょう` to today's date.

use tsubame_core::{Clock, DateTime};

/// The local date and time of this machine.
///
/// The converter itself never asks the operating system for the time (its
/// results must be reproducible); the host's `main` installs this clock with
/// [`tsubame_core::rewrite::set_default_clock`]. A host started inside a
/// test has no clock and offers no dates.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalClock;

impl Clock for LocalClock {
    fn now(&self) -> Option<DateTime> {
        let now = tsubame_ipc::clock::local_now()?;
        DateTime::new(
            now.year, now.month, now.day, now.hour, now.minute, now.second,
        )
    }
}
