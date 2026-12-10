//! Live conversion in the host: the settings, the timer, and what the
//! connections share.
//!
//! The display policy itself is the core's [`Live`]: one per composition,
//! kept in the connection's state and fed by its requests
//! ([`tsubame_ipc::proto::Request::Edit`] and the others of protocol 4), by
//! the neural lane's results and by the timer here. What this module adds:
//!
//! * **The settings** ([`LiveSettings`]): host-wide, read when a
//!   composition starts, kept in the user's data directory as
//!   [`LIVE_FILE`] when the host keeps user data (in memory only when it
//!   does not).
//! * **The timer.** The policy asks to be woken ("show the held word if no
//!   key comes within 350 ms"); one thread, `tsubame-live`, wakes the
//!   compositions that asked, and pushes their display to the frontend when
//!   it changed. It is also the only thread that pushes displays, so two
//!   pushes for one connection never overtake each other.
//! * **The tuner** ([`Tuner`]): how fast the model answers and the user
//!   types, measured across every connection, applied to the policy's time
//!   constants when a composition starts.
//!
//! Nothing here is on the keystroke path except a lock or two and a call to
//! the policy, which costs tens of microseconds.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use tsubame_core::live::{Config, Live, Tuner};
use tsubame_ipc::proto::{Display, EnterMode, LiveSettings, LiveStatus, MAX_POLICY_BYTES};

use crate::conn::Conn;
use crate::{Shared, lock};

/// The file the settings are kept in, in the user's data directory.
pub const LIVE_FILE: &str = "live-conversion.txt";

/// Largest settings file read; anything longer is not ours.
const MAX_FILE_BYTES: usize = 4096;

/// How many verifications a composition may have outstanding before the
/// oldest is forgotten (it was replaced in the lane's queue).
const MAX_OUTSTANDING: usize = 8;

/// An order older than this is taken to have been dropped by the lane.
const FORGET_ORDER_AFTER: Duration = Duration::from_secs(2);

/// The settings as the host holds them.
struct Settings {
    current: LiveSettings,
    /// `current.policy`, parsed.
    config: Config,
    /// Counts changes, for the saving thread.
    revision: u64,
}

/// What every connection's live conversion shares. See the
/// [module](self).
pub(crate) struct LiveHub {
    settings: Mutex<Settings>,
    tuner: Mutex<Tuner>,
    timer: Mutex<Timer>,
    wake: Condvar,
    /// The policy's clock starts here.
    epoch: Instant,
}

#[derive(Default)]
struct Timer {
    /// Wake-ups, by time; the number tells apart two at the same instant.
    due: BTreeMap<(Instant, u64), Weak<Conn>>,
    next: u64,
}

/// Why new settings were refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BadPolicy;

impl LiveHub {
    pub(crate) fn new() -> LiveHub {
        LiveHub {
            settings: Mutex::new(Settings {
                current: LiveSettings::default(),
                config: Config::default(),
                revision: 0,
            }),
            tuner: Mutex::new(Tuner::new()),
            timer: Mutex::new(Timer::default()),
            wake: Condvar::new(),
            epoch: Instant::now(),
        }
    }

    /// The time on the policy's clock.
    pub(crate) fn now(&self) -> Duration {
        self.epoch.elapsed()
    }

    /// A time on the policy's clock as an instant.
    pub(crate) fn instant(&self, at: Duration) -> Instant {
        self.epoch + at
    }

    /// The settings, and the time constants a composition that starts now
    /// would get.
    pub(crate) fn status(&self) -> LiveStatus {
        let settings = lock(&self.settings).current.clone();
        let tuning = lock(&self.tuner).tuning();
        let config = self.config_for_new_composition();
        let millis = |time: Duration| u32::try_from(time.as_millis()).unwrap_or(u32::MAX);
        LiveStatus {
            settings,
            patience_millis: config
                .as_ref()
                .and_then(|config| config.patience)
                .map_or(0, millis),
            pause_millis: config.as_ref().map_or(0, |config| millis(config.pause)),
            answers: u16::try_from(tuning.answers).unwrap_or(u16::MAX),
            gaps: u16::try_from(tuning.gaps).unwrap_or(u16::MAX),
        }
    }

    #[cfg(test)]
    fn settings(&self) -> LiveSettings {
        lock(&self.settings).current.clone()
    }

    /// The configuration a composition that starts now gets, or `None` if
    /// live conversion is off.
    pub(crate) fn config_for_new_composition(&self) -> Option<Config> {
        let base = {
            let settings = lock(&self.settings);
            if !settings.current.enabled {
                return None;
            }
            settings.config.clone()
        };
        Some(lock(&self.tuner).tuned(&base))
    }

    /// Replaces the settings. Refused if the policy does not parse.
    pub(crate) fn set(&self, new: LiveSettings) -> Result<(), BadPolicy> {
        let config = parse_policy(&new.policy).ok_or(BadPolicy)?;
        let mut settings = lock(&self.settings);
        if settings.current != new {
            settings.current = new;
            settings.config = config;
            settings.revision += 1;
        }
        Ok(())
    }

    /// Takes the settings from the file's contents, as far as they make
    /// sense: a line that does not is passed over and its setting keeps its
    /// default. Does not count as a change to save.
    pub(crate) fn load(&self, text: &str) {
        let loaded = decode(text);
        let config = parse_policy(&loaded.policy).unwrap_or_default();
        let mut settings = lock(&self.settings);
        settings.current = loaded;
        settings.config = config;
    }

    /// What the file should hold, and the revision of that: `None` for the
    /// defaults, which need no file.
    pub(crate) fn file(&self) -> (u64, Option<String>) {
        let settings = lock(&self.settings);
        let text = (settings.current != LiveSettings::default()).then(|| encode(&settings.current));
        (settings.revision, text)
    }

    /// Two keys of a composition came `gap` apart.
    pub(crate) fn key_gap(&self, gap: Duration) {
        lock(&self.tuner).key_gap(gap);
    }

    /// A verification was answered `took` after it was ordered.
    pub(crate) fn answered(&self, took: Duration) {
        lock(&self.tuner).answered(took);
    }

    /// Asks the timer thread to wake `conn` at `at` (at once if that has
    /// passed).
    pub(crate) fn schedule(&self, conn: &Arc<Conn>, at: Instant) {
        let mut timer = lock(&self.timer);
        let number = timer.next;
        timer.next += 1;
        timer.due.insert((at, number), Arc::downgrade(conn));
        let first = timer.due.keys().next() == Some(&(at, number));
        drop(timer);
        if first {
            self.wake.notify_all();
        }
    }

    /// Ends the timer thread.
    pub(crate) fn stop(&self) {
        lock(&self.timer).due.clear();
        self.wake.notify_all();
    }
}

/// Body of the `tsubame-live` thread: wakes compositions when their policy
/// asked to be woken, and pushes what changed.
pub(crate) fn run(shared: &Shared) {
    let hub = &shared.live;
    let mut timer = lock(&hub.timer);
    loop {
        if shared.is_stopping() {
            return;
        }
        let now = Instant::now();
        let first = timer.due.keys().next().copied();
        match first {
            Some(key) if key.0 <= now => {
                let conn = timer.due.remove(&key).and_then(|conn| conn.upgrade());
                drop(timer);
                if let Some(conn) = conn {
                    conn.live_wake(shared);
                }
                timer = lock(&hub.timer);
            }
            Some((at, _)) => {
                timer = hub
                    .wake
                    .wait_timeout(timer, at - now)
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .0;
            }
            None => {
                timer = hub
                    .wake
                    .wait(timer)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
    }
}

/// The policy text as a configuration, if it is one the host accepts:
/// printable ASCII within the protocol's limit, and parsed by the core.
pub(crate) fn parse_policy(policy: &str) -> Option<Config> {
    if policy.len() > MAX_POLICY_BYTES || !policy.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return None;
    }
    Config::parse(policy).ok()
}

/// The settings file: `key=value` lines, `#` comments.
pub(crate) fn encode(settings: &LiveSettings) -> String {
    format!(
        "# Live conversion. Change it with `tsubame live`; docs/live-conversion.md explains it.\n\
         enabled={}\nenter={}\npolicy={}\n",
        if settings.enabled { "on" } else { "off" },
        settings.enter.name(),
        settings.policy,
    )
}

/// Reads the settings file. What is missing or does not make sense keeps
/// its default.
pub(crate) fn decode(text: &str) -> LiveSettings {
    let mut settings = LiveSettings::default();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "enabled" => match value {
                "on" => settings.enabled = true,
                "off" => settings.enabled = false,
                _ => {}
            },
            "enter" => {
                if let Some(mode) = EnterMode::from_name(value) {
                    settings.enter = mode;
                }
            }
            "policy" => {
                if parse_policy(value).is_some() {
                    settings.policy = value.to_string();
                }
            }
            _ => {}
        }
    }
    settings
}

/// Reads the settings from the user's data directory into `hub`. A file
/// that cannot be read leaves the defaults.
pub(crate) fn load_from(hub: &LiveHub, dir: &tsubame_ipc::store::PrivateDir) {
    if let Ok(Some(bytes)) = dir.read(LIVE_FILE, MAX_FILE_BYTES)
        && let Ok(text) = std::str::from_utf8(&bytes)
    {
        hub.load(text);
    }
}

/// The live conversion of one composition, as a connection keeps it.
pub(crate) struct Composing {
    /// The policy; `None` if live conversion was off when the composition
    /// started: the reading is then shown as typed.
    pub(crate) policy: Option<Live>,
    /// The policy's revision of the reading: counts changes of it.
    pub(crate) seq: u64,
    /// When the last key of the composition came.
    pub(crate) last_key: Option<Instant>,
    /// Verifications ordered and not answered yet: revision, when.
    pub(crate) ordered: VecDeque<(u64, Instant)>,
    /// When the policy asked to be woken next, on its clock.
    pub(crate) wake: Option<Duration>,
    /// A push was held back because the reply it would overtake was not
    /// written yet.
    pub(crate) deferred: bool,
    /// The display the frontend was last given.
    pub(crate) shown: Option<Display>,
}

impl Composing {
    pub(crate) fn new(config: Option<Config>, verification: bool) -> Composing {
        Composing {
            policy: config.map(|config| Live::new(config, verification)),
            seq: 0,
            last_key: None,
            ordered: VecDeque::new(),
            wake: None,
            deferred: false,
            shown: None,
        }
    }

    /// An order went out at `at`.
    pub(crate) fn ordered(&mut self, revision: u64, at: Instant) {
        self.ordered
            .retain(|(_, when)| at.saturating_duration_since(*when) < FORGET_ORDER_AFTER);
        if self.ordered.len() == MAX_OUTSTANDING {
            self.ordered.pop_front();
        }
        self.ordered.push_back((revision, at));
    }

    /// The answer to the order for `revision` arrived: how long it took, if
    /// that order is known. Older orders are forgotten: the lane answers in
    /// order, so they were dropped.
    pub(crate) fn answered(&mut self, revision: u64, now: Instant) -> Option<Duration> {
        let took = self
            .ordered
            .iter()
            .find(|(ordered, _)| *ordered == revision)
            .map(|(_, at)| now.saturating_duration_since(*at));
        self.ordered.retain(|(ordered, _)| *ordered > revision);
        took
    }

    /// Whether the display may still change without a key.
    pub(crate) fn expects_more(&self) -> bool {
        self.policy.is_some() && (self.wake.is_some() || !self.ordered.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_file_survives_a_round_trip() {
        for settings in [
            LiveSettings::default(),
            LiveSettings {
                enabled: true,
                enter: EnterMode::Twice,
                policy: "calm,pause=500".to_string(),
            },
        ] {
            assert_eq!(decode(&encode(&settings)), settings);
        }
    }

    #[test]
    fn a_damaged_settings_file_keeps_the_defaults_where_it_is_damaged() {
        let settings = decode("enabled=on\nenter=sometimes\npolicy=steady,speed=9\nnonsense\n");
        assert!(settings.enabled);
        assert_eq!(settings.enter, EnterMode::Shown);
        assert_eq!(settings.policy, "steady");
        assert_eq!(decode(""), LiveSettings::default());
    }

    #[test]
    fn settings_are_checked_before_they_are_taken() {
        let hub = LiveHub::new();
        assert_eq!(hub.config_for_new_composition(), None);
        let (revision, file) = hub.file();
        assert!(file.is_none());
        let bad = LiveSettings {
            enabled: true,
            policy: "fast".to_string(),
            ..LiveSettings::default()
        };
        assert_eq!(hub.set(bad), Err(BadPolicy));
        assert_eq!(hub.settings(), LiveSettings::default());
        let good = LiveSettings {
            enabled: true,
            policy: "eager".to_string(),
            ..LiveSettings::default()
        };
        hub.set(good.clone()).unwrap();
        assert_eq!(hub.settings(), good);
        assert_eq!(hub.config_for_new_composition(), Some(Config::eager()));
        let (after, file) = hub.file();
        assert!(after > revision);
        assert_eq!(decode(&file.unwrap()), good);
        // The same again is not a change.
        hub.set(good).unwrap();
        assert_eq!(hub.file().0, after);
    }

    #[test]
    fn answers_are_matched_to_their_orders() {
        let mut composing = Composing::new(Some(Config::steady()), true);
        let start = Instant::now();
        composing.ordered(1, start);
        composing.ordered(2, start + Duration::from_millis(10));
        composing.ordered(3, start + Duration::from_millis(20));
        assert!(composing.expects_more());
        // 1 was dropped by the lane; 2 is answered.
        assert_eq!(
            composing.answered(2, start + Duration::from_millis(70)),
            Some(Duration::from_millis(60))
        );
        assert_eq!(composing.ordered.len(), 1);
        assert_eq!(composing.answered(1, start), None);
        assert_eq!(composing.answered(3, start + Duration::from_millis(80)), Some(Duration::from_millis(60)));
        assert!(!composing.expects_more());
    }
}
