//! Live conversion in the host: the settings, the timer, and what the
//! connections share.
//!
//! The display policy itself is the core's [`Live`]: one per composition,
//! kept in the connection's state and fed by its requests
//! ([`tsubame_ipc::proto::Request::Edit`] and the others of protocol 7), by
//! the neural lane's results and by the timer here. What this module adds:
//!
//! * **The settings** (`Chosen`): the user's settings `live`,
//!   `live.preset` and `live.policy` (`tsubame_ipc::settings`), read from
//!   the user's data when a composition starts. Live conversion is on
//!   unless the user switched it off; a host that keeps no user data has
//!   it off (`Spec::without_user_data`), and the other two at their
//!   defaults.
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

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ops::Range;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use tsubame_core::live::{Config, Live, Tuner};
use tsubame_ipc::proto::{Display, LiveStatus, MAX_POLICY_BYTES, Suggestion};
use tsubame_ipc::settings::{self, LIVE, LIVE_POLICY, LIVE_PRESET, LIVE_UNSURE};

use crate::conn::Conn;

/// How long after a push the display it replaced may still be on the
/// frontend's screen. The Windows frontend looks for pushes every 25 ms;
/// this leaves room for a busy one.
pub(crate) const LATE_PUSH: Duration = Duration::from_millis(500);
use crate::settings::Settings;
use crate::{Shared, lock};

/// How many verifications a composition may have outstanding before the
/// oldest is forgotten (it was replaced in the lane's queue).
const MAX_OUTSTANDING: usize = 8;

/// An order older than this is taken to have been dropped by the lane.
const FORGET_ORDER_AFTER: Duration = Duration::from_secs(2);

/// Which marks a live composition's display carries, as far as the user's
/// settings and the frontend's protocol version allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Marks {
    /// What the model was unsure of (protocol 10, `live.unsure`).
    pub(crate) unsure: bool,
    /// What the model changed (protocol 11).
    pub(crate) model_changed: bool,
}

/// What the user's settings say about live conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chosen {
    /// The setting `live`.
    pub(crate) enabled: bool,
    /// The display policy: `live.policy` if it is set and parses, else
    /// `live.preset`.
    pub(crate) policy: String,
    /// The setting `live.unsure`: mark what the model was unsure of.
    pub(crate) unsure: bool,
}

impl Chosen {
    /// From the user's settings; `None`: a host without user data, where
    /// live conversion is off.
    pub(crate) fn of(settings: Option<&Settings>) -> Chosen {
        let get = |name: &str| match settings.and_then(|settings| settings.get(name)) {
            Some((value, _, _)) => value,
            None => settings::spec(name)
                .map_or("", |spec| spec.without_user_data())
                .to_string(),
        };
        let policy = get(LIVE_POLICY);
        Chosen {
            enabled: get(LIVE) == "on",
            policy: if !policy.is_empty() && parse_policy(&policy).is_some() {
                policy
            } else {
                get(LIVE_PRESET)
            },
            unsure: get(LIVE_UNSURE) == "on",
        }
    }
}

/// What every connection's live conversion shares. See the
/// [module](self).
pub(crate) struct LiveHub {
    /// The policy last parsed, and what it parsed to.
    parsed: Mutex<Option<(String, Config)>>,
    tuner: Mutex<Tuner>,
    timer: Mutex<Timer>,
    wake: Condvar,
    /// The policy's clock starts here.
    epoch: Instant,
}

#[derive(Default)]
struct Timer {
    /// Wake-ups, by time; the number tells apart two at the same instant.
    due: BTreeMap<(Instant, u64), (u64, Weak<Conn>)>,
    /// Where in `due` a connection's wake-up is, by the connection's id. It
    /// has one at most, the earliest that was asked for.
    of: HashMap<u64, (Instant, u64)>,
    next: u64,
}

impl LiveHub {
    pub(crate) fn new() -> LiveHub {
        LiveHub {
            parsed: Mutex::new(None),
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

    /// What a composition that starts now with the user's settings
    /// `chosen` would get.
    pub(crate) fn status(&self, chosen: &Chosen) -> LiveStatus {
        let tuning = lock(&self.tuner).tuning();
        let config = self.config_for_new_composition(chosen);
        let millis = |time: Duration| u32::try_from(time.as_millis()).unwrap_or(u32::MAX);
        LiveStatus {
            enabled: chosen.enabled,
            policy: chosen.policy.clone(),
            patience_millis: config
                .as_ref()
                .and_then(|config| config.patience)
                .map_or(0, millis),
            pause_millis: config.as_ref().map_or(0, |config| millis(config.pause)),
            answers: u16::try_from(tuning.answers).unwrap_or(u16::MAX),
            gaps: u16::try_from(tuning.gaps).unwrap_or(u16::MAX),
        }
    }

    /// The configuration a composition that starts now with the user's
    /// settings `chosen` gets, or `None` if live conversion is off.
    pub(crate) fn config_for_new_composition(&self, chosen: &Chosen) -> Option<Config> {
        if !chosen.enabled {
            return None;
        }
        let base = {
            let mut parsed = lock(&self.parsed);
            match &*parsed {
                Some((text, config)) if *text == chosen.policy => config.clone(),
                _ => {
                    // `Chosen` holds a policy that parses, or a preset.
                    let config = parse_policy(&chosen.policy).unwrap_or_default();
                    *parsed = Some((chosen.policy.clone(), config.clone()));
                    config
                }
            }
        };
        Some(lock(&self.tuner).tuned(&base))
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
    /// passed). If it is to be woken before that already, nothing changes:
    /// it asks again then for what is due later ([`Conn::live_wake`]).
    pub(crate) fn schedule(&self, conn: &Arc<Conn>, at: Instant) {
        let mut timer = lock(&self.timer);
        if let Some(&waiting) = timer.of.get(&conn.id) {
            if waiting.0 <= at {
                return;
            }
            timer.due.remove(&waiting);
        }
        let number = timer.next;
        timer.next += 1;
        timer
            .due
            .insert((at, number), (conn.id, Arc::downgrade(conn)));
        timer.of.insert(conn.id, (at, number));
        let first = timer.due.keys().next() == Some(&(at, number));
        drop(timer);
        if first {
            self.wake.notify_all();
        }
    }

    /// Ends the timer thread.
    pub(crate) fn stop(&self) {
        let mut timer = lock(&self.timer);
        timer.due.clear();
        timer.of.clear();
        drop(timer);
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
                let conn = timer.due.remove(&key).and_then(|(id, conn)| {
                    timer.of.remove(&id);
                    conn.upgrade()
                });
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
    /// The display that a push replaced, and when: for a moment the
    /// frontend may still show it ([`Composing::displayed_as`]). Cleared by
    /// a reply, which the frontend shows at once.
    pub(crate) replaced: Option<(Display, Instant)>,
    /// The suggestions of the last edit, which every display of the
    /// composition carries until the next one.
    pub(crate) suggestions: Vec<Suggestion>,
    /// Whether the display marks what the model was unsure of: the user
    /// has `live.unsure` on and the frontend speaks protocol 10, which has
    /// the mark. Set when the composition starts.
    pub(crate) unsure: bool,
    /// Whether the display marks what the model changed: the frontend
    /// speaks protocol 11, which has the mark. Set when the composition
    /// starts.
    pub(crate) model_changed: bool,
}

impl Composing {
    pub(crate) fn new(config: Option<Config>, verification: bool, marks: Marks) -> Composing {
        Composing {
            unsure: marks.unsure && config.is_some(),
            model_changed: marks.model_changed && config.is_some(),
            policy: config.map(|config| Live::new(config, verification)),
            seq: 0,
            last_key: None,
            ordered: VecDeque::new(),
            wake: None,
            deferred: false,
            shown: None,
            replaced: None,
            suggestions: Vec::new(),
        }
    }

    /// The displays the frontend may have on screen: the one it was last
    /// given, and, for [`LATE_PUSH`] after a push replaced it, the one before
    /// (a frontend looks for pushes every so often, and a commit may leave
    /// before it has drawn the last one).
    fn on_screen(&self, now: Instant) -> impl Iterator<Item = &Display> {
        let replaced = self
            .replaced
            .as_ref()
            .filter(|(_, at)| now.saturating_duration_since(*at) < LATE_PUSH)
            .map(|(old, _)| old);
        self.shown.iter().chain(replaced)
    }

    /// The text of a display that may be on screen and that `is` accepts, if
    /// there is one.
    pub(crate) fn displayed_as(&self, is: impl Fn(&str) -> bool, now: Instant) -> Option<String> {
        self.on_screen(now).map(Display::text).find(|text| is(text))
    }

    /// If `text` is what the frontend shows and keys are still pending in
    /// it: the reading and the text of that, with those keys
    /// ([`with_pending`]).
    pub(crate) fn unfinished_as(&self, text: &str, now: Instant) -> Option<(String, String)> {
        self.on_screen(now)
            .filter(|display| !display.pending.is_empty())
            .map(with_pending)
            .find(|(reading, shown)| in_our_width(reading, text, shown) == *shown)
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

/// The digit `c` is, in either width.
fn digit(c: char) -> Option<char> {
    match c {
        '0'..='9' => Some(c),
        '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32),
        _ => None,
    }
}

/// The runs of digits in `chars`, in either width.
fn digit_runs(chars: &[char]) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (at, _) in chars
        .iter()
        .enumerate()
        .filter(|(_, c)| digit(**c).is_some())
    {
        match runs.last_mut() {
            Some(run) if run.end == at => run.end += 1,
            _ => runs.push(at..at + 1),
        }
    }
    runs
}

/// Where `text`, a way to write `reading`, has the numbers that were typed
/// in digits: for each run of digits in the reading, in order, the
/// characters of `text` that are the same digits in either width. `None`
/// for a number written another way (`百`).
fn typed_digits(reading: &[char], text: &[char]) -> Vec<Option<Range<usize>>> {
    let digits =
        |chars: &[char]| -> Vec<Option<char>> { chars.iter().map(|&c| digit(c)).collect() };
    let mut runs = digit_runs(text).into_iter();
    digit_runs(reading)
        .into_iter()
        .map(|typed| {
            let wanted = digits(&reading[typed]);
            let mut ahead = runs.clone();
            let found = ahead.find(|run| digits(&text[run.clone()]) == wanted)?;
            runs = ahead;
            Some(found)
        })
        .collect()
}

/// The reading and the text of `display` with its pending keys at the caret,
/// as a frontend shows them and commits them on Enter: a trailing `n` is
/// `ん`, which every romaji table agrees on, and other keys stay as typed.
/// (The reading of a display, and of the session, is without them.)
fn with_pending(display: &Display) -> (String, String) {
    let pending = match display.pending.as_str() {
        "n" => "ん",
        pending => pending,
    };
    let (before, after) = display.split_reading();
    let reading = format!("{before}{pending}{after}");
    let caret = usize::from(display.caret);
    let mut text = String::new();
    let mut at = 0;
    let mut placed = false;
    for piece in &display.pieces {
        let end = at + usize::from(piece.chars);
        if !placed && caret < end {
            // Inside a piece only where that is kana, a character for a
            // character.
            let split = piece.text.char_indices().nth(caret - at);
            let split = split.map_or(piece.text.len(), |(at, _)| at);
            text.push_str(&piece.text[..split]);
            text.push_str(pending);
            text.push_str(&piece.text[split..]);
            placed = true;
        } else {
            text.push_str(&piece.text);
        }
        at = end;
    }
    if !placed {
        text.push_str(pending);
    }
    (reading, text)
}

/// `text`, which a frontend committed for `reading`, with the digits that
/// were typed in the width that `ours`, this host's text for the reading,
/// has them in.
///
/// A frontend shows the digits of the reading full-width (`１００円`) where
/// the host's text has them as typed (`100円`), and commits what it shows.
/// Compared as it is, every such commit would look like a correction. A
/// number that was not typed in digits (`ひゃく`) is left alone: its width is
/// the user's choice.
pub(crate) fn in_our_width(reading: &str, text: &str, ours: &str) -> String {
    let reading: Vec<char> = reading.chars().collect();
    let mut text: Vec<char> = text.chars().collect();
    let ours: Vec<char> = ours.chars().collect();
    let pairs = typed_digits(&reading, &text)
        .into_iter()
        .zip(typed_digits(&reading, &ours));
    for (theirs, ours_at) in pairs {
        if let (Some(theirs), Some(ours_at)) = (theirs, ours_at) {
            text[theirs].copy_from_slice(&ours[ours_at]);
        }
    }
    text.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use tsubame_ipc::proto::{DisplayPiece, PieceState};

    use super::*;

    #[test]
    fn pending_keys_are_put_where_they_are_shown() {
        let piece = |chars, state, text: &str| DisplayPiece {
            chars,
            state,
            settled: false,
            unsure: false,
            model_changed: false,
            text: text.to_string(),
        };
        let display = |caret, pending: &str| Display {
            revision: 1,
            live: true,
            changed: true,
            more: false,
            caret,
            reading: "ねこがみかを".to_string(),
            pending: pending.to_string(),
            pieces: vec![
                piece(3, PieceState::Draft, "猫が"),
                piece(3, PieceState::Kana, "みかを"),
            ],
            suggestions: Vec::new(),
        };
        for (caret, pending, reading, text) in [
            (0, "n", "んねこがみかを", "ん猫がみかを"),
            (3, "n", "ねこがんみかを", "猫がんみかを"),
            (5, "n", "ねこがみかんを", "猫がみかんを"),
            (6, "n", "ねこがみかをん", "猫がみかをん"),
            // Other keys are committed as typed.
            (6, "ky", "ねこがみかをky", "猫がみかをky"),
            (5, "", "ねこがみかを", "猫がみかを"),
        ] {
            assert_eq!(
                with_pending(&display(caret, pending)),
                (reading.to_string(), text.to_string()),
                "{pending} at {caret}"
            );
        }
        let empty = Display {
            reading: String::new(),
            pieces: Vec::new(),
            ..display(0, "n")
        };
        assert_eq!(with_pending(&empty), ("ん".to_string(), "ん".to_string()));
    }

    #[test]
    fn typed_digits_are_compared_in_our_width() {
        for (reading, text, ours, written) in [
            // Typed digits, shown full-width by the frontend.
            ("100えん", "１００円", "100円", "100円"),
            ("1きん100えん", "１金１００円", "1斤100円", "1金100円"),
            ("1、234えん", "１、２３４円", "1、234円", "1、234円"),
            // Ours are full-width where the user has taught that.
            ("1きん100えん", "１斤１００円", "１斤100円", "１斤100円"),
            ("100えん", "100円", "１００円", "１００円"),
            // A number that was not typed in digits: the width is a choice.
            ("ひゃくえん", "１００円", "100円", "１００円"),
            ("1きんひゃくえん", "１斤１００円", "1斤100円", "1斤１００円"),
            // Written another way by either: nothing to compare.
            ("100えん", "百円", "100円", "百円"),
            ("1きん100えん", "一斤１００円", "1斤100円", "一斤100円"),
            ("1にち1かい", "一日１回", "一日1回", "一日1回"),
            // No digits, and digits that are not the ones typed.
            ("ねこ", "猫", "ネコ", "猫"),
            ("10かい", "１１回", "10回", "１１回"),
            ("", "", "", ""),
        ] {
            assert_eq!(
                in_our_width(reading, text, ours),
                written,
                "{text} for {reading}, ours {ours}"
            );
        }
    }

    #[test]
    fn a_user_who_never_chose_has_live_conversion_with_steady() {
        let temp = std::env::temp_dir().join(format!("tsubame-live-chosen-{}", std::process::id()));
        std::fs::create_dir_all(&temp).unwrap();
        let dir = tsubame_ipc::store::PrivateDir::open(temp.join("data")).unwrap();
        let settings = Settings::load(&dir, |_| panic!("nothing to ignore"));
        let chosen = Chosen::of(Some(&settings));
        assert_eq!(
            chosen,
            Chosen {
                enabled: true,
                policy: "steady".to_string(),
                unsure: true,
            }
        );
        let hub = LiveHub::new();
        assert_eq!(
            hub.config_for_new_composition(&chosen),
            Some(Config::steady())
        );
        // Switched off, it is off.
        settings.set(LIVE, "off").unwrap();
        assert!(!Chosen::of(Some(&settings)).enabled);
        // The marks too.
        settings.set(LIVE_UNSURE, "off").unwrap();
        assert!(!Chosen::of(Some(&settings)).unsure);
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn without_user_data_live_conversion_is_off() {
        let chosen = Chosen::of(None);
        assert_eq!(
            chosen,
            Chosen {
                enabled: false,
                policy: "steady".to_string(),
                unsure: true,
            }
        );
        let hub = LiveHub::new();
        assert_eq!(hub.config_for_new_composition(&chosen), None);
        let on = Chosen {
            enabled: true,
            policy: "eager".to_string(),
            unsure: true,
        };
        assert_eq!(hub.config_for_new_composition(&on), Some(Config::eager()));
        // Parsed once, and again when the policy changes.
        assert_eq!(hub.config_for_new_composition(&on), Some(Config::eager()));
        let calm = Chosen {
            enabled: true,
            policy: "calm".to_string(),
            unsure: false,
        };
        assert_eq!(hub.config_for_new_composition(&calm), Some(Config::calm()));
        let status = hub.status(&calm);
        assert!(status.enabled);
        assert_eq!(status.policy, "calm");
    }

    #[test]
    fn answers_are_matched_to_their_orders() {
        let mut composing = Composing::new(
            Some(Config::steady()),
            true,
            Marks {
                unsure: true,
                model_changed: true,
            },
        );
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
        assert_eq!(
            composing.answered(3, start + Duration::from_millis(80)),
            Some(Duration::from_millis(60))
        );
        assert!(!composing.expects_more());
    }
}
