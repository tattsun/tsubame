//! What the scheduled run is doing, for the settings program's 更新 page:
//! `updates\progress.txt` in the installation directory, beside
//! `status.txt` (docs/updater.md, "What a run is doing").
//!
//! ```text
//! started 2026-12-25T01:23:45Z
//! phase downloading
//! version 0.5.4
//! percent 45
//! end
//! ```
//!
//! Users may read the file; only the system account and administrators may
//! write it, and the updater never reads it: nothing it does depends on it.
//! The run holds it open for writing from its start to its end, so a reader
//! can tell a run that goes on from one that was cut off (a crash, a power
//! cut) without a clock or a process number: Windows closes the file with
//! the process, whatever ended it.
//!
//! Everything users may open (this file and `status.txt`) is written by a
//! thread of its own ([`Display`]), which the run never waits for, except
//! for a few seconds at its very end. A program that keeps one of the files
//! open can spoil what the page shows, and nothing else.

#![forbid(unsafe_code)]

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// The file's name in the download directory.
pub const FILE: &str = "progress.txt";

/// How long the file always is: written in place, whole, at every step, so
/// that it is never seen cut short.
pub const LENGTH: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Asking GitHub, and checking what it answered.
    Checking,
    /// Downloading the installer.
    Downloading,
    /// Windows Installer runs.
    Installing,
    /// The run has ended: `status.txt` has what it came to.
    Ended,
}

impl Phase {
    pub fn word(self) -> &'static str {
        match self {
            Phase::Checking => "checking",
            Phase::Downloading => "downloading",
            Phase::Installing => "installing",
            Phase::Ended => "ended",
        }
    }
}

/// One state of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// When the run started (UTC, `YYYY-MM-DDTHH:MM:SSZ`).
    pub started: String,
    pub phase: Phase,
    /// The version it downloads or installs.
    pub version: Option<String>,
    /// How much of the installer is there.
    pub percent: Option<u8>,
}

impl Progress {
    /// The file's bytes: the lines, then empty lines up to [`LENGTH`].
    pub fn render(&self) -> Vec<u8> {
        let mut text = format!("started {}\nphase {}\n", self.started, self.phase.word());
        if let Some(version) = &self.version {
            text.push_str(&format!("version {version}\n"));
        }
        if let Some(percent) = self.percent {
            text.push_str(&format!("percent {percent}\n"));
        }
        text.push_str("end\n");
        let mut bytes = text.into_bytes();
        debug_assert!(bytes.len() <= LENGTH);
        bytes.resize(LENGTH, b'\n');
        bytes
    }
}

/// How much of `size` bytes `done` are, in whole per cent, never above 100.
pub fn percent(done: u64, size: u64) -> u8 {
    if size == 0 {
        return 100;
    }
    (u128::from(done.min(size)) * 100 / u128::from(size)) as u8
}

/// The files users may open, as [`Display`]'s thread writes them.
pub trait Files: Send + 'static {
    /// Makes `progress.txt` anew and holds it open for writing. Fails while
    /// a reader has the old one open in a way that keeps it there.
    fn open(&mut self) -> Result<(), String>;
    /// Writes the whole of `progress.txt`, in place; with `lasting`, so
    /// that it survives a power cut.
    fn write(&mut self, bytes: &[u8], lasting: bool) -> Result<(), String>;
    /// Writes `status.txt`.
    fn status(&mut self, text: &str) -> Result<(), String>;
}

enum Message {
    Now(Progress),
    End { last: Progress, status: String },
}

/// The settings program looks at the files for a moment, every second
/// while a run goes on: what fails is tried again this often...
const AGAIN: Duration = Duration::from_millis(50);
/// ...and for this long, however long an attempt takes: twice this, for
/// the two files, is well within [`PATIENCE`].
const TRYING: Duration = Duration::from_millis(1500);
/// How often a file that could not be opened when the run started is tried
/// again while a phase goes on.
const LATER: Duration = Duration::from_secs(1);

/// How long the run waits, at its very end, for the last words to be
/// written.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// What the settings program sees of a run. Nothing here fails or delays
/// the run: a step that cannot be shown is not shown.
#[derive(Debug)]
pub struct Display {
    started: String,
    sender: Sender<Message>,
    done: Receiver<Result<(), String>>,
    shown: Option<(Phase, Option<u8>)>,
}

impl Display {
    /// Starts showing a run that started at `started`, checking.
    pub fn start(started: String, files: impl Files) -> Display {
        let (sender, messages) = channel();
        let (finished, done) = channel();
        // Without the thread, nothing is shown.
        let _ = std::thread::Builder::new()
            .name("display".into())
            .spawn(move || write(files, &messages, &finished));
        let mut display = Display {
            started,
            sender,
            done,
            shown: None,
        };
        display.show(Phase::Checking, None, None);
        display
    }

    fn progress(&self, phase: Phase, version: Option<String>, percent: Option<u8>) -> Progress {
        Progress {
            started: self.started.clone(),
            phase,
            version,
            percent,
        }
    }

    /// Shows a step, if it is not shown already.
    pub fn show(&mut self, phase: Phase, version: Option<&str>, percent: Option<u8>) {
        if self.shown == Some((phase, percent)) {
            return;
        }
        self.shown = Some((phase, percent));
        let now = self.progress(phase, version.map(str::to_string), percent);
        let _ = self.sender.send(Message::Now(now));
    }

    /// The run has ended: `status`, the whole of `status.txt`, then
    /// `progress.txt` for the last time. Waits for that, at most
    /// `patience`.
    pub fn end(self, status: String, patience: Duration) -> Result<(), String> {
        let last = self.progress(Phase::Ended, None, None);
        let _ = self.sender.send(Message::End { last, status });
        self.done
            .recv_timeout(patience)
            .unwrap_or_else(|_| Err("it was not written in time".into()))
    }
}

/// Runs `attempt` until it succeeds, for [`TRYING`] at most.
fn again(mut attempt: impl FnMut() -> Result<(), String>) -> Result<(), String> {
    let start = Instant::now();
    loop {
        match attempt() {
            Err(_) if start.elapsed() < TRYING => std::thread::sleep(AGAIN),
            result => return result,
        }
    }
}

/// The thread.
fn write(
    mut files: impl Files,
    messages: &Receiver<Message>,
    finished: &Sender<Result<(), String>>,
) {
    let mut open = again(|| files.open()).is_ok();
    let mut tried = Instant::now();
    let mut phase = None;
    for message in messages {
        let (now, status) = match message {
            Message::Now(now) => (now, None),
            Message::End { last, status } => (last, Some(status)),
        };
        // First what the run came to, then that it has ended: whoever sees
        // the end finds the result.
        let result = status.map(|status| again(|| files.status(&status)));
        let mut lasting = phase != Some(now.phase);
        phase = Some(now.phase);
        // A file that was in use when the run started may be free by now.
        if !open && (lasting || tried.elapsed() >= LATER) {
            open = files.open().is_ok();
            tried = Instant::now();
            lasting = open;
        }
        if open {
            let _ = files.write(&now.render(), lasting);
        }
        if let Some(result) = result {
            // Closes `progress.txt` before the run hears of the end.
            drop(files);
            let _ = finished.send(result);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn progress(phase: Phase, version: Option<&str>, percent: Option<u8>) -> Progress {
        Progress {
            started: "2026-12-25T01:23:45Z".into(),
            phase,
            version: version.map(str::to_string),
            percent,
        }
    }

    /// The text the settings program's tests read
    /// (crates/tsubame-settings/src/updating.rs), of one length always.
    #[test]
    fn writes_what_the_settings_program_reads() {
        for (progress, text) in [
            (
                progress(Phase::Checking, None, None),
                "started 2026-12-25T01:23:45Z\nphase checking\nend\n",
            ),
            (
                progress(Phase::Downloading, Some("0.5.4"), Some(45)),
                "started 2026-12-25T01:23:45Z\nphase downloading\nversion 0.5.4\npercent 45\nend\n",
            ),
            (
                progress(Phase::Installing, Some("0.5.4"), None),
                "started 2026-12-25T01:23:45Z\nphase installing\nversion 0.5.4\nend\n",
            ),
            (
                progress(Phase::Ended, None, None),
                "started 2026-12-25T01:23:45Z\nphase ended\nend\n",
            ),
        ] {
            let bytes = progress.render();
            assert_eq!(bytes.len(), LENGTH);
            let written = String::from_utf8(bytes).unwrap();
            assert_eq!(written.trim_end_matches('\n'), text.trim_end_matches('\n'));
        }
        // The longest there is still fits.
        let longest = progress(Phase::Downloading, Some("255.255.65535"), Some(100));
        assert_eq!(longest.render().len(), LENGTH);
    }

    #[test]
    fn per_cent_never_passes_a_hundred() {
        assert_eq!(percent(0, 90), 0);
        assert_eq!(percent(44, 100), 44);
        assert_eq!(percent(89, 90), 98);
        assert_eq!(percent(90, 90), 100);
        assert_eq!(percent(91, 90), 100);
        assert_eq!(percent(0, 0), 100);
        assert_eq!(percent(1 << 30, 1 << 30), 100);
    }

    /// What a [`Files`] of the tests was asked for.
    #[derive(Default)]
    struct Said {
        lines: Vec<String>,
    }

    /// Files that a reader keeps in use for the first `refused` attempts,
    /// or whose writer is `stuck`. With `slow`, every attempt takes that
    /// long, and `status.txt` is in use too.
    struct Fake {
        said: Arc<Mutex<Said>>,
        refused: u32,
        stuck: bool,
        slow: Option<Duration>,
    }

    impl Files for Fake {
        fn open(&mut self) -> Result<(), String> {
            if self.stuck {
                std::thread::sleep(Duration::from_secs(3600));
            }
            if let Some(slow) = self.slow {
                std::thread::sleep(slow);
            }
            if self.refused > 0 {
                self.refused -= 1;
                return Err("in use".into());
            }
            self.said.lock().unwrap().lines.push("open".into());
            Ok(())
        }

        fn write(&mut self, bytes: &[u8], lasting: bool) -> Result<(), String> {
            let text = String::from_utf8(bytes.to_vec()).unwrap();
            let line = text
                .lines()
                .filter(|line| !line.is_empty() && !line.starts_with("started") && *line != "end")
                .collect::<Vec<_>>()
                .join(", ");
            let lasting = if lasting { " (lasting)" } else { "" };
            self.said
                .lock()
                .unwrap()
                .lines
                .push(format!("{line}{lasting}"));
            Ok(())
        }

        fn status(&mut self, text: &str) -> Result<(), String> {
            if let Some(slow) = self.slow {
                std::thread::sleep(slow);
                return Err("in use".into());
            }
            self.said
                .lock()
                .unwrap()
                .lines
                .push(format!("status {text}"));
            Ok(())
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.said.lock().unwrap().lines.push("closed".into());
        }
    }

    fn fake(refused: u32, stuck: bool) -> (Arc<Mutex<Said>>, Fake) {
        let said = Arc::new(Mutex::new(Said::default()));
        let files = Fake {
            said: Arc::clone(&said),
            refused,
            stuck,
            slow: None,
        };
        (said, files)
    }

    fn a_run(display: &mut Display) {
        for percent in [0, 0, 1, 1, 1, 100] {
            display.show(Phase::Downloading, Some("0.5.4"), Some(percent));
        }
        display.show(Phase::Installing, Some("0.5.4"), None);
    }

    /// Every step once, the result before the end, and the file closed by
    /// the time the run goes on.
    #[test]
    fn a_run_is_shown_step_by_step_and_the_result_before_the_end() {
        let (said, files) = fake(0, false);
        let mut display = Display::start("2026-12-25T01:23:45Z".into(), files);
        a_run(&mut display);
        assert_eq!(display.end("updated".into(), PATIENCE), Ok(()));
        assert_eq!(
            said.lock().unwrap().lines,
            [
                "open",
                "phase checking (lasting)",
                "phase downloading, version 0.5.4, percent 0 (lasting)",
                "phase downloading, version 0.5.4, percent 1",
                "phase downloading, version 0.5.4, percent 100",
                "phase installing, version 0.5.4 (lasting)",
                "status updated",
                "phase ended (lasting)",
                "closed",
            ]
        );
    }

    /// The settings program had the old file open for a moment: tried
    /// again, and nothing is missing.
    #[test]
    fn a_file_in_use_for_a_moment_is_opened_again() {
        let (said, files) = fake(3, false);
        let mut display = Display::start("2026-12-25T01:23:45Z".into(), files);
        a_run(&mut display);
        assert_eq!(display.end("updated".into(), PATIENCE), Ok(()));
        let said = said.lock().unwrap();
        assert_eq!(said.lines[..2], ["open", "phase checking (lasting)"]);
        assert_eq!(said.lines.len(), 9);
    }

    /// A program keeps the file open throughout: no step is shown, the
    /// result is.
    #[test]
    fn a_file_in_use_throughout_leaves_the_result() {
        let (said, files) = fake(u32::MAX, false);
        let mut display = Display::start("2026-12-25T01:23:45Z".into(), files);
        a_run(&mut display);
        assert_eq!(display.end("updated".into(), PATIENCE), Ok(()));
        assert_eq!(said.lock().unwrap().lines, ["status updated", "closed"]);
    }

    /// The same on a computer where every attempt takes long, with the
    /// result's file in use as well: the run hears of it, in time.
    #[test]
    fn files_in_use_throughout_on_a_slow_computer() {
        let (said, mut files) = fake(u32::MAX, false);
        files.slow = Some(Duration::from_millis(150));
        let started = Instant::now();
        let mut display = Display::start("2026-12-25T01:23:45Z".into(), files);
        for percent in 0..=100 {
            display.show(Phase::Downloading, Some("0.5.4"), Some(percent));
        }
        let ended = display.end("updated".into(), PATIENCE);
        assert_eq!(ended, Err("in use".into()), "{:?}", started.elapsed());
        assert_eq!(said.lock().unwrap().lines, ["closed"]);
    }

    /// Even a writer that never comes back does not keep the run waiting.
    #[test]
    fn a_writer_that_is_stuck_does_not_stop_the_run() {
        let (_, files) = fake(0, true);
        let started = Instant::now();
        let mut display = Display::start("2026-12-25T01:23:45Z".into(), files);
        a_run(&mut display);
        let shown = started.elapsed();
        let patience = Duration::from_millis(200);
        assert!(display.end("updated".into(), patience).is_err());
        assert!(shown < Duration::from_secs(1), "{shown:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
