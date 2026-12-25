//! A run of the Windows updater, as the 更新 page follows it
//! (docs/updater.md, "What a run is doing").
//!
//! The updater writes what it is doing to `progress.txt`
//! (`crates/tsubame-update/src/progress.rs`, which this program does not
//! link) and holds the file open for as long as it runs; the window reads
//! it every second or two and hands it to [`Watch`], which says what the
//! page shows ([`Now`]). Only the words and forms below are taken from the
//! file, never a sentence, and nothing here tells the updater anything.

use std::time::{Duration, Instant};

use crate::settings::LastCheck;
use crate::text::release_version;

/// What the updater is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Checking,
    Downloading,
    Installing,
    /// The run is over: `status.txt` has what it came to.
    Ended,
}

/// The content of `progress.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// When the run started, UTC, as `YYYY-MM-DDTHH:MM:SSZ`.
    pub started: String,
    pub phase: Phase,
    /// The version it downloads or installs.
    pub version: Option<String>,
    /// How much of the installer is there.
    pub percent: Option<u8>,
}

impl Progress {
    /// Reads `progress.txt`. `None` for a file that is not whole, or that
    /// has a value not in its form; a line of another name is passed over
    /// (the updater may be newer than this program).
    pub fn parse(text: &str) -> Option<Progress> {
        let mut started = None;
        let mut phase = None;
        let mut version = None;
        let mut percent = None;
        let mut whole = false;
        for line in text.lines() {
            let (name, value) = line.split_once(' ').unwrap_or((line, ""));
            match name {
                "started" => started = Some(is_time(value).then(|| value.to_string())?),
                "phase" => {
                    phase = Some(match value {
                        "checking" => Phase::Checking,
                        "downloading" => Phase::Downloading,
                        "installing" => Phase::Installing,
                        "ended" => Phase::Ended,
                        _ => return None,
                    });
                }
                "version" => {
                    release_version(value)?;
                    version = Some(value.to_string());
                }
                "percent" => percent = Some(value.parse().ok().filter(|&n: &u8| n <= 100)?),
                "end" => {
                    whole = true;
                    break;
                }
                _ => {}
            }
        }
        whole.then_some(Progress {
            started: started?,
            phase: phase?,
            version,
            percent,
        })
    }
}

/// Whether `text` is `YYYY-MM-DDTHH:MM:SSZ`, as the updater writes times.
pub fn is_time(text: &str) -> bool {
    let form = b"0000-00-00T00:00:00Z";
    text.len() == form.len()
        && text.bytes().zip(form).all(|(b, &f)| {
            if f == b'0' {
                b.is_ascii_digit()
            } else {
                b == f
            }
        })
}

/// A time in the updater's form ([`is_time`]) in seconds since 1970;
/// `None` for anything else.
pub fn seconds(time: &str) -> Option<u64> {
    if !is_time(time) {
        return None;
    }
    let number = |at: std::ops::Range<usize>| time[at].parse::<u64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant's days from civil, the year beginning in March.
    let (year, month) = match month {
        1 | 2 => (year - 1, month + 9),
        _ => (year, month - 3),
    };
    let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day - 1;
    Some((days - 719_468) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// `progress.txt` as the window found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub progress: Progress,
    /// Whether the updater still holds the file open.
    pub running: bool,
}

/// What the page shows of a run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Now {
    /// No run goes on: the result of the last one stands.
    #[default]
    Quiet,
    /// `slow`: nothing has moved for [`SLOW`].
    Checking {
        slow: bool,
    },
    Downloading {
        version: Option<String>,
        percent: Option<u8>,
        slow: bool,
    },
    Installing {
        version: Option<String>,
    },
    /// *Check now* was pressed and no run began.
    NotStarted,
    /// The last run was cut off before it had a result.
    CutOff,
    /// The last run was cut off while it installed the version that is
    /// installed now.
    Installed {
        version: String,
    },
}

/// How long nothing may move before the page says that it takes time.
pub const SLOW: Duration = Duration::from_secs(30);
/// How long after *Check now* a run may take to begin.
pub const START: Duration = Duration::from_secs(20);

/// *Check now*, until something is seen of its run.
#[derive(Debug, Clone)]
struct Pressed {
    at: Instant,
    /// Windows refused to start it.
    refused: bool,
    /// When the check before it ended, and when the run before it began.
    checked: Option<String>,
    started: Option<String>,
}

/// Follows the updater from one look at its files to the next.
#[derive(Debug, Default)]
pub struct Watch {
    seen: Option<Seen>,
    /// When the last check ended.
    checked: Option<String>,
    /// Since when `seen` is as it is.
    since: Option<Instant>,
    pressed: Option<Pressed>,
    now: Now,
}

impl Watch {
    pub fn now(&self) -> &Now {
        &self.now
    }

    /// Whether a run goes on, or is about to: *Check now* waits.
    pub fn busy(&self) -> bool {
        matches!(
            self.now,
            Now::Checking { .. } | Now::Downloading { .. } | Now::Installing { .. }
        )
    }

    /// *Check now* was pressed: the page says at once that it checks.
    pub fn pressed(&mut self, at: Instant) {
        self.pressed = Some(Pressed {
            at,
            refused: false,
            checked: self.checked.clone(),
            started: self.seen.as_ref().map(|seen| seen.progress.started.clone()),
        });
        self.now = Now::Checking { slow: false };
    }

    /// Windows did not start the run that was asked for.
    pub fn refused(&mut self) {
        if let Some(pressed) = &mut self.pressed {
            pressed.refused = true;
        }
    }

    /// Takes another look: `progress.txt`, then the last check of
    /// `status.txt` (read after it, as the updater writes that first), at
    /// `at`, by a window of the version `installed`.
    pub fn look(
        &mut self,
        seen: Option<Seen>,
        last: Option<&LastCheck>,
        installed: &str,
        at: Instant,
    ) {
        if self.seen != seen || self.since.is_none() {
            self.since = Some(at);
            self.seen = seen;
        }
        self.checked = last.map(|last| last.checked.clone());
        if let Some(pressed) = &self.pressed {
            let started = self.seen.as_ref().map(|seen| &seen.progress.started);
            // Its run is there, or came and went between two looks.
            if self.seen.as_ref().is_some_and(|seen| seen.running)
                || started.is_some() && started != pressed.started.as_ref()
                || self.checked != pressed.checked
            {
                self.pressed = None;
            }
        }
        self.now = self.judge(installed, at);
    }

    fn judge(&self, installed: &str, at: Instant) -> Now {
        if let Some(pressed) = &self.pressed {
            return if pressed.refused || at.duration_since(pressed.at) >= START {
                Now::NotStarted
            } else {
                Now::Checking { slow: false }
            };
        }
        let Some(Seen { progress, running }) = &self.seen else {
            return Now::Quiet;
        };
        let version = progress.version.clone();
        if *running {
            let slow = self
                .since
                .is_some_and(|since| at.duration_since(since) >= SLOW);
            return match progress.phase {
                Phase::Checking => Now::Checking { slow },
                Phase::Downloading => Now::Downloading {
                    version,
                    percent: progress.percent,
                    slow,
                },
                Phase::Installing => Now::Installing { version },
                Phase::Ended => Now::Quiet,
            };
        }
        // The file of a run that is over. Without the word that it ended,
        // it was cut off, unless its result is there all the same. (Both
        // times are of one form, so they compare as text.)
        if progress.phase == Phase::Ended
            || self
                .checked
                .as_ref()
                .is_some_and(|checked| *checked >= progress.started)
        {
            return Now::Quiet;
        }
        match version {
            Some(version) if progress.phase == Phase::Installing && version == installed => {
                Now::Installed { version }
            }
            _ => Now::CutOff,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_of_the_updater_in_seconds() {
        assert_eq!(seconds("2026-12-22T10:00:00Z"), Some(1_797_933_600));
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds("2000-02-29T00:00:00Z"), Some(951_782_400));
        for wrong in [
            "2026-13-01T00:00:00Z",
            "2026-00-01T00:00:00Z",
            "1969-12-31T00:00:00Z",
            "2026-12-22 10:00:00Z",
            "",
            "x",
        ] {
            assert_eq!(seconds(wrong), None, "{wrong}");
        }
    }

    /// The texts of the updater's own test (crates/tsubame-update/src/
    /// progress.rs), with the empty lines the file ends with.
    #[test]
    fn reads_what_the_updater_writes() {
        let progress = |phase, version: Option<&str>, percent| Progress {
            started: "2026-12-25T01:23:45Z".into(),
            phase,
            version: version.map(str::to_string),
            percent,
        };
        for (text, read) in [
            (
                "started 2026-12-25T01:23:45Z\nphase checking\nend\n",
                progress(Phase::Checking, None, None),
            ),
            (
                "started 2026-12-25T01:23:45Z\nphase downloading\nversion 0.5.4\npercent 45\nend\n",
                progress(Phase::Downloading, Some("0.5.4"), Some(45)),
            ),
            (
                "started 2026-12-25T01:23:45Z\nphase installing\nversion 0.5.4\nend\n",
                progress(Phase::Installing, Some("0.5.4"), None),
            ),
            (
                "started 2026-12-25T01:23:45Z\nphase ended\nend\n",
                progress(Phase::Ended, None, None),
            ),
        ] {
            let padded = format!("{text}{}", "\n".repeat(256 - text.len()));
            assert_eq!(Progress::parse(&padded), Some(read.clone()), "{text}");
            assert_eq!(Progress::parse(text), Some(read), "{text}");
        }
    }

    #[test]
    fn takes_nothing_that_is_not_in_its_form() {
        for text in [
            "",
            "\n\n\n",
            // Cut short.
            "started 2026-12-25T01:23:45Z\nphase downloading\nversion 0.5.4\nper",
            "started 2026-12-25T01:23:45Z\nphase checking\n",
            // Without the time, or the phase, or with another's.
            "phase checking\nend\n",
            "started 2026-12-25T01:23:45Z\nend\n",
            "started yesterday\nphase checking\nend\n",
            "started 2026-12-25 01:23:45Z\nphase checking\nend\n",
            "started 2026-12-25T01:23:45Z\nphase resting\nend\n",
            // A version and a share that are something else.
            "started 2026-12-25T01:23:45Z\nphase installing\nversion call 0123\nend\n",
            "started 2026-12-25T01:23:45Z\nphase installing\nversion 1.2\nend\n",
            "started 2026-12-25T01:23:45Z\nphase downloading\npercent 101\nend\n",
            "started 2026-12-25T01:23:45Z\nphase downloading\npercent -1\nend\n",
        ] {
            assert_eq!(Progress::parse(text), None, "{text:?}");
        }
        // A later updater may say more: passed over.
        let more = "started 2026-12-25T01:23:45Z\nphase checking\nmirror example\nend\nrest\n";
        assert_eq!(Progress::parse(more).unwrap().phase, Phase::Checking);
    }

    const BEFORE: &str = "2026-12-24T05:05:00Z";
    const STARTED: &str = "2026-12-25T01:23:45Z";
    const DONE: &str = "2026-12-25T01:24:00Z";

    fn seen(started: &str, phase: Phase, percent: Option<u8>, running: bool) -> Option<Seen> {
        let version = matches!(phase, Phase::Downloading | Phase::Installing);
        Some(Seen {
            progress: Progress {
                started: started.into(),
                phase,
                version: version.then(|| "0.5.4".into()),
                percent,
            },
            running,
        })
    }

    fn last(checked: &str) -> LastCheck {
        LastCheck {
            checked: checked.into(),
            outcome: "up-to-date".into(),
            ..LastCheck::default()
        }
    }

    /// A window of 0.5.3 that looks at the files second by second.
    struct Page {
        watch: Watch,
        start: Instant,
    }

    impl Page {
        fn new() -> Page {
            Page {
                watch: Watch::default(),
                start: Instant::now(),
            }
        }

        fn at(&self, second: u64) -> Instant {
            self.start + Duration::from_secs(second)
        }

        fn look(&mut self, second: u64, seen: Option<Seen>, checked: Option<&str>) -> Now {
            let at = self.at(second);
            self.watch
                .look(seen, checked.map(last).as_ref(), "0.5.3", at);
            self.watch.now().clone()
        }

        fn press(&mut self, second: u64) {
            let at = self.at(second);
            self.watch.pressed(at);
        }
    }

    const CHECKING: Now = Now::Checking { slow: false };

    fn downloading(percent: u8, slow: bool) -> Now {
        Now::Downloading {
            version: Some("0.5.4".into()),
            percent: Some(percent),
            slow,
        }
    }

    #[test]
    fn a_check_is_followed_from_the_button_to_its_result() {
        let mut page = Page::new();
        let ended = seen(BEFORE, Phase::Ended, None, false);
        assert_eq!(page.look(0, ended.clone(), Some(BEFORE)), Now::Quiet);
        assert!(!page.watch.busy());
        // At once, before anything is read.
        page.press(5);
        assert_eq!(*page.watch.now(), CHECKING);
        assert!(page.watch.busy());
        // The run before is still what the file says.
        assert_eq!(page.look(6, ended, Some(BEFORE)), CHECKING);
        assert_eq!(
            page.look(7, seen(STARTED, Phase::Checking, None, true), Some(BEFORE)),
            CHECKING
        );
        for percent in [0, 45, 100] {
            assert_eq!(
                page.look(
                    8 + u64::from(percent),
                    seen(STARTED, Phase::Downloading, Some(percent), true),
                    Some(BEFORE)
                ),
                downloading(percent, false)
            );
        }
        assert_eq!(
            page.look(
                110,
                seen(STARTED, Phase::Installing, None, true),
                Some(BEFORE)
            ),
            Now::Installing {
                version: Some("0.5.4".into())
            }
        );
        // The result is there before the word that it ended.
        assert!(page.watch.busy());
        page.look(
            111,
            seen(STARTED, Phase::Installing, None, true),
            Some(DONE),
        );
        assert!(page.watch.busy());
        assert_eq!(
            page.look(112, seen(STARTED, Phase::Ended, None, false), Some(DONE)),
            Now::Quiet
        );
        assert!(!page.watch.busy());
    }

    /// A quick check ends between two looks.
    #[test]
    fn a_check_may_come_and_go_between_two_looks() {
        let mut page = Page::new();
        page.look(0, None, None);
        page.press(1);
        assert_eq!(
            page.look(3, seen(STARTED, Phase::Ended, None, false), Some(DONE)),
            Now::Quiet
        );
        // Someone keeps progress.txt open, so that only the result is new.
        let mut page = Page::new();
        page.look(0, None, Some(BEFORE));
        page.press(1);
        assert_eq!(page.look(2, None, Some(BEFORE)), CHECKING);
        assert_eq!(page.look(3, None, Some(DONE)), Now::Quiet);
    }

    /// The daily check runs when the page is opened: the same words, and
    /// the button waits.
    #[test]
    fn a_run_nobody_here_asked_for_is_shown_too() {
        let mut page = Page::new();
        let now = page.look(
            0,
            seen(STARTED, Phase::Downloading, Some(45), true),
            Some(BEFORE),
        );
        assert_eq!(now, downloading(45, false));
        assert!(page.watch.busy());
    }

    #[test]
    fn a_check_that_does_not_begin_is_given_up_after_twenty_seconds() {
        let mut page = Page::new();
        page.look(0, None, Some(BEFORE));
        page.press(1);
        assert_eq!(page.look(20, None, Some(BEFORE)), CHECKING);
        assert_eq!(page.look(21, None, Some(BEFORE)), Now::NotStarted);
        assert!(!page.watch.busy(), "it can be pressed again");
        assert_eq!(page.look(60, None, Some(BEFORE)), Now::NotStarted);
        // It begins after all.
        let checking = seen(STARTED, Phase::Checking, None, true);
        assert_eq!(page.look(61, checking, Some(BEFORE)), CHECKING);

        // Windows refuses at once.
        let mut page = Page::new();
        page.look(0, None, None);
        page.press(1);
        page.watch.refused();
        assert_eq!(page.look(2, None, None), Now::NotStarted);
        // Pressed again: checking again.
        page.press(3);
        assert_eq!(page.look(4, None, None), CHECKING);
    }

    #[test]
    fn thirty_seconds_without_a_move_are_slow() {
        let mut page = Page::new();
        let checking = seen(STARTED, Phase::Checking, None, true);
        assert_eq!(page.look(0, checking.clone(), None), CHECKING);
        assert_eq!(page.look(29, checking.clone(), None), CHECKING);
        assert_eq!(page.look(30, checking, None), Now::Checking { slow: true });
        let at = |percent| seen(STARTED, Phase::Downloading, Some(percent), true);
        assert_eq!(page.look(31, at(1), None), downloading(1, false));
        assert_eq!(page.look(60, at(1), None), downloading(1, false));
        assert_eq!(page.look(61, at(1), None), downloading(1, true));
        assert_eq!(page.look(62, at(2), None), downloading(2, false));
        // Installing takes its time and says so anyway.
        let installing = seen(STARTED, Phase::Installing, None, true);
        page.look(63, installing.clone(), None);
        assert_eq!(
            page.look(600, installing, None),
            Now::Installing {
                version: Some("0.5.4".into())
            }
        );
    }

    /// Nothing stays 「確認中」 when the updater is gone: Windows has closed
    /// its file.
    #[test]
    fn a_run_that_was_cut_off_is_not_shown_as_going_on() {
        for phase in [Phase::Checking, Phase::Downloading, Phase::Installing] {
            let mut page = Page::new();
            assert_ne!(
                page.look(0, seen(STARTED, phase, None, true), Some(BEFORE)),
                Now::CutOff
            );
            let left = seen(STARTED, phase, None, false);
            assert_eq!(page.look(1, left.clone(), Some(BEFORE)), Now::CutOff);
            assert!(!page.watch.busy(), "it can be tried again");
            // After a restart of Windows, and without any check before.
            assert_eq!(Page::new().look(0, left.clone(), None), Now::CutOff);
            // Pressed: checking, until the next run is there.
            page.press(2);
            assert_eq!(page.look(3, left.clone(), Some(BEFORE)), CHECKING);
            // Its result was written, the word that it ended was not.
            assert_eq!(page.look(4, left, Some(DONE)), Now::Quiet);
        }
        // Cut off while it installed the version this window is of.
        let mut watch = Watch::default();
        let left = seen(STARTED, Phase::Installing, None, false);
        watch.look(left, None, "0.5.4", Instant::now());
        assert_eq!(
            *watch.now(),
            Now::Installed {
                version: "0.5.4".into()
            }
        );
    }
}
