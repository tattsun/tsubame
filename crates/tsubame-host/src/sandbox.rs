//! What a sandboxed client may do, and how much of the host it may use.
//!
//! A connection that arrives through the sandboxed endpoint
//! ([`tsubame_ipc::transport::Endpoint::sandboxed`]) comes from a process
//! that Windows has put in a sandbox: a Store app, the Start menu's search,
//! Settings, a browser's sandboxed parts. Whatever runs there may be
//! hostile, so such a connection is *untrusted*: it gets the conversions the
//! user would get anywhere else, with their dictionary and what they taught,
//! and nothing else.
//!
//! * **Requests: an allow-list** ([`may`]). Typing, converting, committing
//!   and taking a commit back, reconverting, reading the key table's
//!   settings and the input method, plus the handshake and a reduced
//!   status. Everything else is refused with `NotPermitted`, the connection
//!   staying usable: the user dictionary and the learning data can be
//!   neither read as lists nor changed, learning cannot be switched or
//!   cleared, no setting can be changed and no romaji table set, the neural
//!   lane's status is not told, and there is no live conversion. A request
//!   or a setting added later is refused until it is added here, with a
//!   test.
//! * **No teaching.** A sandboxed connection's commits teach nothing and
//!   renew nothing (see `docs/learning.md`); its left context is kept, for
//!   that connection only.
//! * **No other process.** Nothing of a sandboxed connection reaches the
//!   neural lane's inference process or a source of late updates.
//! * **Replies tell text and position only** ([`neutral`]): no cost, no
//!   "known" flag and no split into words, nothing in the reply's fields
//!   that says whether a candidate is the user's word, a learned choice or
//!   a word of the system dictionary. The text itself can tell
//!   (`docs/ipc-security.md`, "Known limits").
//! * **Limits** ([`MAX_CONNECTIONS`], [`MAX_PER_APPLICATION`],
//!   [`ACCEPTS_PER_SECOND`], [`MAX_READING_BYTES`], [`Budget`], [`SHARE`]),
//!   so that sandboxed processes cannot take what ordinary typing needs:
//!   they have connection slots of their own, cannot open them fast, each
//!   connection gets a bounded share of the host's time, and all of them
//!   together one processor's worth.
//!
//! The reasoning, and what an attacker in a sandbox still gets, are in
//! `docs/ipc-security.md` ("Sandboxed processes").

use std::borrow::Cow;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use tsubame_ipc::proto::{Candidate, Reply, Request, Segment, Setting};
use tsubame_ipc::settings::{INPUT_METHOD, KEYS_PRESET, KEYS_TABLE};

/// Whether a sandboxed connection may make `request`.
///
/// An allow-list: a request this function does not name, including every
/// request added to the protocol after it was written, is refused. (The
/// tests below do not compile until a new request is classified there.)
///
/// `Reconvert` (protocol 4) is allowed: reconversion is part of typing,
/// the text it sends is the application's own document, which it has
/// anyway, and what the reply tells about the user's data (the reading the
/// user dictionary and the lessons give a written text) is the inverse of
/// what a conversion tells, one guessed text at a time, under the same
/// budget. A commit after it teaches nothing, like any commit here, and its
/// reading is held to [`MAX_READING_BYTES`].
///
/// `GetSetting` (protocol 5) is allowed for the settings in
/// [`READABLE_SETTINGS`] only; `SetSetting` never is.
///
/// Suggestions (protocol 6) are refused, all of them, and a sandboxed
/// application shows no list while the user types. `Configure(Suggestions)`
/// would have every composition come back with the input history's and the
/// user dictionary's entries that begin with what was typed: what the user
/// wrote in other applications, readable one prefix at a time. A list of
/// the system dictionary's words alone would tell nothing of the user, but
/// it would be another list than the one the user knows from every other
/// application, so there is none. `SuggestionStatus` tells the history's
/// size; `ForgetSuggestion` and `ClearHistory` change it, and what was
/// taken off the suggestions.
///
/// `PhrasePage` (protocol 8) is allowed: the pages after the first are the
/// rest of the list whose first page `PhraseCandidates` already gives, made
/// from the same dictionaries and lessons for the same reading, in the
/// order one longer reply would have. The text service in the sandboxed
/// application draws the candidate window, so they go to that process
/// whenever the user pages there. It teaches nothing and lists nothing of
/// the user's data; a word of the user's shows only as a candidate of the
/// reading asked for. The list it keeps is bounded
/// ([`tsubame_ipc::proto::MAX_LISTED`] and `conn::MAX_LIST_BYTES`), one per
/// connection, and the search behind it by the phrase's length; its time is
/// charged to the [`Budget`] like any request's.
///
/// The lists of what was learned and committed (protocol 9: `ListLessons`,
/// `ListHistory`) are refused, and so is `ForgetLesson`: they are the
/// user's typing in other applications, word by word, and forgetting
/// changes what every application gets. They are for the user's own eyes,
/// in the settings program.
///
/// Live conversion (protocol 7: `LiveStatus`, `Edit`, `Decide`,
/// `Converting`) is refused: a sandboxed text service types as with live
/// conversion off, converting on Space. Its display policy would run
/// partly on the host's one live thread, which wakes compositions and
/// pushes their displays for every connection: work there is not charged
/// to the connection's [`Budget`], and a push to a client that does not
/// read holds that thread for up to the push deadline. Its key gaps would
/// also adapt the policy of every other connection. `LiveStatus` would
/// tell the measured answer times and key gaps of the user's typing
/// elsewhere, as the connection count would.
pub(crate) fn may(request: &Request) -> bool {
    if let Request::GetSetting { name } = request {
        return READABLE_SETTINGS.contains(&name.as_str());
    }
    matches!(
        request,
        Request::Hello { .. }
            | Request::Status
            | Request::Input { .. }
            | Request::Backspace { .. }
            | Request::SetReading { .. }
            | Request::Candidates { .. }
            | Request::Phrases { .. }
            | Request::PhraseCandidates { .. }
            | Request::PhrasePage { .. }
            | Request::Commit { .. }
            | Request::CommitChosen { .. }
            | Request::Cancel
            | Request::SetLeftContext { .. }
            | Request::UndoCommit
            | Request::Reconvert { .. }
            | Request::Configure(Setting::LateUpdates(_) | Setting::SecureInput(_))
    )
}

/// Whether a connection on the socket of a host that answers it only with
/// its status ([`crate::HostOptions::socket_status_only`], macOS) may make
/// `request`: the handshake and `STATUS`, nothing else.
///
/// Any program of the user can connect to that socket. tsubame's own
/// programs come through the Mach service instead, where the host checks
/// their code signatures, so nobody who needs more is here. Everything
/// that tells or changes the user's data is refused: the input history
/// (suggestions, its count and its list), the lessons, the user
/// dictionary, learning on or off and clearing, the settings. So is
/// typing: a conversion is ranked with the user's dictionary and lessons,
/// so its order tells what the user taught, and a commit teaches. A
/// sandboxed connection may type all the same, because the user types in
/// those applications; its commits teach nothing. `STATUS` is answered as
/// to a sandboxed connection, without the number of connections or what
/// the host took away from itself.
///
/// An allow-list, like [`may`]: a request added to the protocol later is
/// refused here until somebody adds it, with a test.
pub(crate) fn may_from_outside(request: &Request) -> bool {
    matches!(request, Request::Hello { .. } | Request::Status)
}

/// The user's settings a sandboxed connection may read: the key table's
/// and the input method (romaji or kana), which a text service needs to
/// treat keys as it does in every other application. What they tell is
/// which keys do what for this user. A setting added later is not readable
/// from a sandbox until it is named here, with a test. No setting can be
/// changed from a sandbox: a change holds for every application. Live
/// conversion's settings are not readable: there is no live conversion in
/// a sandbox, and a sandboxed text service does not ask.
pub(crate) const READABLE_SETTINGS: &[&str] = &[KEYS_PRESET, KEYS_TABLE, INPUT_METHOD];

/// What a sandboxed connection is sent in place of `reply`: the same
/// reply, with no field in it that says where a candidate came from.
///
/// Sandboxed applications convert with the user dictionary and what was
/// learned, so that typing there gives what it gives everywhere else. What
/// the user registered or taught therefore shows in the candidates
/// themselves, and this does not protect against an application that looks
/// for it there. What the application is not told is which candidates those
/// are. An ordinary reply tells it: the cost of each candidate tells a word
/// of the user's (which has a cost of its own) and a learned choice (whose
/// cost a lesson lowered) from a word of the system dictionary; the "known"
/// flag of a word tells a word the user registered or taught (known) from
/// the same text made up for a reading no dictionary has (not known); and
/// the split into words tells a registered word, which is one word, from
/// the same text made of several. So here [`neutral_candidates`] makes each
/// candidate's cost its place in the list and its words one word, the whole
/// of it; the protocol's form is unchanged. No text service uses either: it
/// shows the candidates' texts in their order, and phrases from
/// [`Reply::Phrases`].
///
/// Every reply is classified here, without a catch-all: a reply added to
/// the protocol does not compile until somebody has decided what it may
/// carry to a sandbox.
pub(crate) fn neutral(reply: &Reply) -> Cow<'_, Reply> {
    match reply {
        Reply::Composition(composition) => {
            let mut composition = composition.clone();
            neutral_candidates(&mut composition.candidates);
            // A sandboxed connection is refused suggestions (`may`), whose
            // source says where each comes from; none is ever sent.
            composition.suggestions.clear();
            Cow::Owned(Reply::Composition(composition))
        }
        Reply::Candidates(list) => {
            let mut list = list.clone();
            neutral_candidates(&mut list.candidates);
            Cow::Owned(Reply::Candidates(list))
        }
        // Not sent to a sandboxed connection (no late updates reach one);
        // made neutral all the same.
        Reply::Update(update) => {
            let mut update = update.clone();
            neutral_candidates(&mut update.candidates);
            Cow::Owned(Reply::Update(update))
        }
        // Texts, readings and where they are, and nothing about where a
        // text comes from: the phrases of a conversion or a reconversion,
        // the ways to write a phrase and their pages.
        Reply::Phrases(_) | Reply::Texts(_) | Reply::Reconversion(_) | Reply::TextPage(_) => {
            Cow::Borrowed(reply)
        }
        // Nothing about candidates.
        Reply::HelloAck { .. }
        | Reply::Status(_)
        | Reply::Ack { .. }
        | Reply::Setting(_)
        | Reply::Error(_) => Cow::Borrowed(reply),
        // Replies to requests a sandboxed connection is refused (`may`),
        // and live conversion's displays, which only its refused requests
        // start: never sent to one.
        Reply::Count { .. }
        | Reply::Entries(_)
        | Reply::UserData(_)
        | Reply::NeuralStatus(_)
        | Reply::LiveStatus(_)
        | Reply::Display(_)
        | Reply::Suggestions(_)
        | Reply::Lessons(_)
        | Reply::History(_) => Cow::Borrowed(reply),
    }
}

/// Makes candidates tell their text and their place in the list, and
/// nothing else: each one's cost is its place (0 for the first; lower is
/// still better), and its words, if they were asked for, are one word with
/// the whole reading and text, known. A candidate without words keeps none.
pub(crate) fn neutral_candidates(candidates: &mut [Candidate]) {
    for (place, candidate) in candidates.iter_mut().enumerate() {
        candidate.cost = place as i32;
        if !candidate.segments.is_empty() {
            let reading: String = candidate
                .segments
                .iter()
                .map(|segment| segment.reading.as_str())
                .collect();
            candidate.segments = vec![Segment {
                reading,
                surface: candidate.text.clone(),
                known: true,
            }];
        }
    }
}

/// Most sandboxed connections open at once, in addition to the ordinary
/// ones (which they cannot take the place of). Counted once a connection is
/// known to belong to an application (its first read): connections that
/// have said nothing yet must not keep others out, or one application
/// could fill the room with silent ones.
pub(crate) const MAX_CONNECTIONS: usize = 32;

/// Most sandboxed connections open at once, said something or not: a
/// backstop. The accept pace ([`ACCEPTS_PER_SECOND`]) and the handshake
/// time limit already keep the silent ones to a few dozen.
pub(crate) const MAX_OPEN: usize = 4 * MAX_CONNECTIONS;

/// Most sandboxed connections of one application open at once: of one
/// AppContainer package, or else of one process. A text service opens one
/// per thread that has a focused text field, so a handful is plenty.
pub(crate) const MAX_PER_APPLICATION: usize = 4;

/// New sandboxed connections accepted per second, on average. Up to this
/// many may arrive at once; after that the host takes its time accepting
/// the next. Nobody is refused for arriving too fast, only made to wait.
pub(crate) const ACCEPTS_PER_SECOND: u32 = 20;

/// Longest reading of a sandboxed connection, in bytes: 512 kana, a third
/// of what the protocol allows. It bounds the work and the memory of one
/// request, and how long one request holds the user data for reading.
pub(crate) const MAX_READING_BYTES: usize = 1536;

/// A share of the host's time: a bucket that fills at a quarter of a second
/// per second, up to one second, and from which every request takes the
/// time it took to handle (and write the reply), at least a millisecond.
/// While the bucket is in debt the connection's next request is not read.
///
/// One sandboxed connection therefore uses a quarter of one processor at
/// most, after a burst of one second; [`MAX_PER_APPLICATION`] connections,
/// one processor. All sandboxed connections together are held to [`SHARE`]
/// as well, by one more bucket of this kind that every request is charged
/// to ([`Budgets::wait_all`]). Ordinary connections have no budget, and
/// none of their time is counted here.
#[derive(Debug)]
pub(crate) struct Budget {
    /// Seconds of work that may still be done; negative in debt.
    balance: f64,
    last: Instant,
    /// Seconds of work earned per second.
    rate: f64,
    /// Most seconds of work that can be saved up.
    burst: f64,
}

/// Seconds of the host's time per second that all sandboxed connections
/// together may use: one processor's worth, what one application may use
/// with its four connections.
///
/// The limits per connection and per application do not hold several
/// programs together, or a sandbox that starts many processes (low-integrity
/// ones are counted per process): [`MAX_CONNECTIONS`] at a quarter each are
/// eight processors' worth, more than many machines have, and would make
/// the host, and typing everywhere, slow. Windows 11 needs a processor of
/// at least two cores, so one processor's worth leaves ordinary typing at
/// least one. Typing in a sandboxed program takes a few milliseconds of the
/// host's time a key, a few hundredths of this share at a fast typist's
/// pace.
///
/// The price: one program that uses its whole share leaves none for other
/// sandboxed programs, whose requests then wait their turn with its own (a
/// slower reply, as under any time budget). Ordinary connections are not
/// affected.
pub(crate) const SHARE: f64 = 1.0;

/// Most seconds of work that all sandboxed connections together can save
/// up: one second, as one connection can.
pub(crate) const SHARE_BURST: f64 = 1.0;

impl Budget {
    /// Seconds of work one connection earns per second.
    const RATE: f64 = 0.25;
    /// Most seconds of work one connection can save up.
    const BURST: f64 = 1.0;
    /// Least a request costs, in seconds.
    const MIN_CHARGE: f64 = 0.001;

    /// The budget of one connection, full.
    pub(crate) fn new(now: Instant) -> Self {
        Self::filling(now, Self::RATE, Self::BURST)
    }

    /// The budget of all sandboxed connections together, full.
    pub(crate) fn shared(now: Instant) -> Self {
        Self::filling(now, SHARE, SHARE_BURST)
    }

    fn filling(now: Instant, rate: f64, burst: f64) -> Self {
        Budget {
            balance: burst,
            last: now,
            rate,
            burst,
        }
    }

    fn refill(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now.max(self.last);
        self.balance = (self.balance + elapsed * self.rate).min(self.burst);
    }

    /// How long the connection must wait before its next request.
    pub(crate) fn wait(&mut self, now: Instant) -> Duration {
        self.refill(now);
        if self.balance >= 0.0 {
            return Duration::ZERO;
        }
        Duration::from_secs_f64(-self.balance / self.rate)
    }

    /// Takes the cost of one request.
    pub(crate) fn charge(&mut self, now: Instant, cost: Duration) {
        self.refill(now);
        self.balance -= cost.as_secs_f64().max(Self::MIN_CHARGE);
    }

    /// Whether the bucket has filled up again.
    fn is_full(&mut self, now: Instant) -> bool {
        self.refill(now);
        self.balance >= self.burst
    }
}

/// The time budgets of sandboxed connections that are not a connection's
/// own: the one they all share, and what closed connections left.
///
/// What closed connections of sandboxed applications had left of their
/// [`Budget`] is kept until it has filled up again. A new connection of the
/// same application starts with the emptiest of them: closing a connection
/// and opening another must not give an application a full bucket, or
/// [`MAX_PER_APPLICATION`] connections that reconnect would keep as many
/// processors busy instead of one.
#[derive(Debug)]
pub(crate) struct Budgets {
    kept: HashMap<Application, Vec<Budget>>,
    /// Every sandboxed request is charged here too: [`SHARE`].
    all: Budget,
}

impl Budgets {
    pub(crate) fn new(now: Instant) -> Self {
        Budgets {
            kept: HashMap::new(),
            all: Budget::shared(now),
        }
    }

    /// How long any sandboxed connection must wait before its next request,
    /// because all of them together have used their share.
    pub(crate) fn wait_all(&mut self, now: Instant) -> Duration {
        self.all.wait(now)
    }

    /// Takes the cost of one sandboxed request from the share of all.
    pub(crate) fn charge_all(&mut self, now: Instant, cost: Duration) {
        self.all.charge(now, cost);
    }

    /// The budget for a new connection of `application`.
    pub(crate) fn take(&mut self, application: Application, now: Instant) -> Budget {
        self.forget_full(now);
        let Some(kept) = self.kept.get_mut(&application) else {
            return Budget::new(now);
        };
        let emptiest = (0..kept.len())
            .min_by(|&a, &b| kept[a].balance.total_cmp(&kept[b].balance))
            .expect("only budgets that are kept are listed");
        let budget = kept.swap_remove(emptiest);
        if kept.is_empty() {
            self.kept.remove(&application);
        }
        budget
    }

    /// Keeps what a closing connection of `application` had left.
    pub(crate) fn give_back(&mut self, application: Application, mut budget: Budget, now: Instant) {
        if !budget.is_full(now) {
            let kept = self.kept.entry(application).or_default();
            kept.push(budget);
            // An application has at most this many connections at once;
            // the fullest of more can go.
            if kept.len() > MAX_PER_APPLICATION {
                let fullest = (0..kept.len())
                    .max_by(|&a, &b| kept[a].balance.total_cmp(&kept[b].balance))
                    .expect("budgets are kept");
                kept.swap_remove(fullest);
            }
        }
        self.forget_full(now);
    }

    fn forget_full(&mut self, now: Instant) {
        self.kept.retain(|_, kept| {
            kept.retain_mut(|budget| !budget.is_full(now));
            !kept.is_empty()
        });
    }
}

/// Paces accepting: at most [`ACCEPTS_PER_SECOND`] on average, that many
/// at once.
#[derive(Debug)]
pub(crate) struct AcceptPace {
    tokens: f64,
    last: Instant,
}

impl AcceptPace {
    pub(crate) fn new(now: Instant) -> Self {
        AcceptPace {
            tokens: f64::from(ACCEPTS_PER_SECOND),
            last: now,
        }
    }

    /// Takes one connection's worth; returns how long to wait before
    /// accepting it.
    pub(crate) fn take(&mut self, now: Instant) -> Duration {
        let rate = f64::from(ACCEPTS_PER_SECOND);
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now.max(self.last);
        self.tokens = (self.tokens + elapsed * rate).min(rate) - 1.0;
        if self.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(-self.tokens / rate)
        }
    }
}

/// Which application a sandboxed connection belongs to, for
/// [`MAX_PER_APPLICATION`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Application {
    /// An AppContainer package (Windows): every process of a Store app.
    Package(u64),
    /// A process that is not in an AppContainer.
    Process(u32),
    /// The platform did not say. All such connections count as one
    /// application.
    Unknown,
}

impl Application {
    pub(crate) fn of(peer: tsubame_ipc::transport::PeerInfo) -> Self {
        match (peer.package, peer.pid) {
            (Some(package), _) => Application::Package(package),
            (None, Some(pid)) => Application::Process(pid),
            (None, None) => Application::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsubame_ipc::proto::{Edit, FixedPhrase, LessonKind, UserEntry, Want};
    use tsubame_ipc::settings::{
        LIVE, LIVE_ENTER, LIVE_POLICY, LIVE_PRESET, LIVE_UNSURE, PRIVATE, SUGGEST_COUNT,
        SUGGEST_DICTIONARY, SUGGEST_HISTORY, SUGGEST_MIN_CHARS, SUGGEST_SHOW,
    };
    use tsubame_ipc::transport::PeerInfo;

    fn every_request() -> Vec<(Request, bool)> {
        let want = Want::NONE;
        let entry = UserEntry {
            reading: "つばめ".into(),
            word: "燕".into(),
            pos: "名詞".into(),
            comment: String::new(),
        };
        vec![
            (
                Request::Hello {
                    min_version: 1,
                    max_version: 3,
                },
                true,
            ),
            (Request::Status, true),
            (
                Request::Input {
                    keys: "a".into(),
                    want,
                },
                true,
            ),
            (Request::Backspace { want }, true),
            (
                Request::SetReading {
                    reading: "あ".into(),
                    want,
                },
                true,
            ),
            (
                Request::Candidates {
                    want,
                    prefix: String::new(),
                },
                true,
            ),
            (
                Request::Phrases {
                    fixed: vec![FixedPhrase {
                        chars: 1,
                        text: None,
                    }],
                },
                true,
            ),
            (
                Request::PhraseCandidates {
                    fixed: Vec::new(),
                    count: 1,
                },
                true,
            ),
            (
                Request::PhrasePage {
                    fixed: vec![FixedPhrase {
                        chars: 2,
                        text: None,
                    }],
                    start: 64,
                    count: 64,
                },
                true,
            ),
            (Request::Commit { text: "亜".into() }, true),
            (
                Request::CommitChosen {
                    text: "亜".into(),
                    how: tsubame_ipc::proto::Chosen::List,
                },
                true,
            ),
            (Request::Cancel, true),
            (Request::SetLeftContext { text: "前".into() }, true),
            (Request::UndoCommit, true),
            (Request::Configure(Setting::LateUpdates(want)), true),
            (Request::Configure(Setting::SecureInput(true)), true),
            (
                Request::Configure(Setting::RomajiTable("a\tあ".into())),
                false,
            ),
            (Request::UserData, false),
            (Request::SetLearning { on: false }, false),
            (Request::ClearLearning, false),
            (Request::AddEntry(entry), false),
            (
                Request::RemoveEntry {
                    reading: "つばめ".into(),
                    word: "燕".into(),
                },
                false,
            ),
            (Request::ListEntries { start: 0 }, false),
            (Request::NeuralStatus, false),
            (
                Request::Reconvert {
                    text: "今日は晴れ".into(),
                    start: 0,
                    end: 2,
                },
                true,
            ),
            (
                Request::GetSetting {
                    name: KEYS_PRESET.into(),
                },
                true,
            ),
            (
                Request::GetSetting {
                    name: KEYS_TABLE.into(),
                },
                true,
            ),
            (
                Request::GetSetting {
                    name: "no.such.setting".into(),
                },
                false,
            ),
            (
                Request::SetSetting {
                    name: KEYS_PRESET.into(),
                    value: "atok".into(),
                },
                false,
            ),
            (
                Request::SetSetting {
                    name: KEYS_TABLE.into(),
                    value: String::new(),
                },
                false,
            ),
            // No suggestions in a sandbox: they show the input history.
            (Request::Configure(Setting::Suggestions(5)), false),
            (Request::Configure(Setting::Suggestions(0)), false),
            (
                Request::ForgetSuggestion {
                    reading: "つばめ".into(),
                    text: "燕".into(),
                },
                false,
            ),
            (Request::SuggestionStatus, false),
            (Request::ClearHistory, false),
            (Request::LiveStatus, false),
            (Request::Edit(Edit::Insert("a".into())), false),
            (
                Request::Decide {
                    fixed: vec![FixedPhrase {
                        chars: 1,
                        text: Some("亜".into()),
                    }],
                },
                false,
            ),
            (Request::Converting { on: true }, false),
            // Nor what was learned, or the input history, listed.
            (
                Request::ListLessons {
                    kind: LessonKind::Spellings,
                    search: String::new(),
                    start: 0,
                    count: 64,
                },
                false,
            ),
            (
                Request::ForgetLesson {
                    reading: "はし".into(),
                    surface: "箸".into(),
                },
                false,
            ),
            (
                Request::ListHistory {
                    search: String::new(),
                    start: 0,
                    count: 0,
                },
                false,
            ),
            (Request::GetSetting { name: LIVE.into() }, false),
            (
                Request::SetSetting {
                    name: LIVE.into(),
                    value: "on".into(),
                },
                false,
            ),
        ]
    }

    /// A number for each kind of request and setting. No wildcard: a kind
    /// added to the protocol does not compile here until it has a number,
    /// and then the test below fails until `every_request` lists it with
    /// the answer `may` must give.
    fn kind(request: &Request) -> usize {
        match request {
            Request::Hello { .. } => 0,
            Request::Status => 1,
            Request::Input { .. } => 2,
            Request::Backspace { .. } => 3,
            Request::SetReading { .. } => 4,
            Request::Candidates { .. } => 5,
            Request::Commit { .. } => 6,
            Request::Cancel => 7,
            Request::SetLeftContext { .. } => 8,
            Request::Configure(setting) => match setting {
                Setting::LateUpdates(_) => 9,
                Setting::RomajiTable(_) => 10,
                Setting::SecureInput(_) => 11,
                Setting::Suggestions(_) => 25,
            },
            Request::UndoCommit => 12,
            Request::Phrases { .. } => 13,
            Request::PhraseCandidates { .. } => 14,
            Request::UserData => 15,
            Request::SetLearning { .. } => 16,
            Request::ClearLearning => 17,
            Request::AddEntry(_) => 18,
            Request::RemoveEntry { .. } => 19,
            Request::ListEntries { .. } => 20,
            Request::NeuralStatus => 21,
            Request::Reconvert { .. } => 22,
            Request::GetSetting { .. } => 23,
            Request::SetSetting { .. } => 24,
            Request::ForgetSuggestion { .. } => 26,
            Request::SuggestionStatus => 27,
            Request::ClearHistory => 28,
            Request::LiveStatus => 29,
            Request::Edit(_) => 30,
            Request::Decide { .. } => 31,
            Request::Converting { .. } => 32,
            Request::PhrasePage { .. } => 33,
            Request::ListLessons { .. } => 34,
            Request::ForgetLesson { .. } => 35,
            Request::ListHistory { .. } => 36,
            Request::CommitChosen { .. } => 37,
        }
    }
    const KINDS: usize = 38;

    #[test]
    fn sandboxed_clients_may_type_and_nothing_else() {
        let mut listed = [false; KINDS];
        for (request, allowed) in every_request() {
            assert_eq!(may(&request), allowed, "{request:?}");
            listed[kind(&request)] = true;
        }
        let missing: Vec<usize> = (0..KINDS).filter(|&k| !listed[k]).collect();
        assert!(missing.is_empty(), "kinds not classified: {missing:?}");
    }

    /// On the socket of a host that answers it only with its status: the
    /// handshake and the status, and of every kind of request nothing else,
    /// whatever a sandboxed connection may do. A kind added to the protocol
    /// is listed in `every_request` before the test above passes, and then
    /// this one refuses it until somebody decides otherwise.
    #[test]
    fn a_client_of_a_status_only_socket_may_ask_for_the_status_and_nothing_else() {
        let mut listed = [false; KINDS];
        for (request, _) in every_request() {
            let expected = matches!(request, Request::Hello { .. } | Request::Status);
            assert_eq!(may_from_outside(&request), expected, "{request:?}");
            listed[kind(&request)] = true;
        }
        assert!(listed.iter().all(|&listed| listed));
        // Every setting, by name: none can be read.
        for spec in tsubame_ipc::settings::ALL {
            let get = Request::GetSetting {
                name: spec.name.into(),
            };
            assert!(!may_from_outside(&get), "{}", spec.name);
        }
    }

    /// Every setting there is, with whether a sandboxed connection may
    /// read it. A setting added to `tsubame_ipc::settings::ALL` fails the
    /// test below until it is listed here.
    ///
    /// `private` is not readable: whether the user has private mode on is
    /// nothing an application needs, and a sandboxed connection keeps
    /// nothing either way. Nor are live conversion's: there is none in a
    /// sandbox.
    ///
    /// The user's romaji table is not readable: the host types with it for
    /// every connection, sandboxed ones included, and no text service
    /// needs it.
    const SETTINGS: &[(&str, bool)] = &[
        (KEYS_PRESET, true),
        (KEYS_TABLE, true),
        (INPUT_METHOD, true),
        (PRIVATE, false),
        (tsubame_ipc::settings::PRIVATE_ENDED, false),
        (tsubame_ipc::settings::ROMAJI_TABLE, false),
        // Suggestions are not shown in a sandbox, so nothing there needs
        // their settings.
        (SUGGEST_SHOW, false),
        (SUGGEST_COUNT, false),
        (SUGGEST_MIN_CHARS, false),
        (SUGGEST_HISTORY, false),
        (SUGGEST_DICTIONARY, false),
        // Words the user took off the suggestions: some they had typed.
        (tsubame_ipc::settings::SUGGEST_HIDDEN, false),
        (LIVE, false),
        (LIVE_PRESET, false),
        (LIVE_POLICY, false),
        (LIVE_ENTER, false),
        // Marks come from the model, which a sandbox never reaches.
        (LIVE_UNSURE, false),
        // The Mac input method's list of applications without conversion:
        // which applications the user keeps from it is nothing another
        // application needs, and a sandboxed connection is no Mac input
        // method's.
        (tsubame_ipc::settings::DIRECT_APPS, false),
    ];

    #[test]
    fn every_setting_is_classified_and_none_can_be_changed() {
        for spec in tsubame_ipc::settings::ALL {
            let Some(&(_, readable)) = SETTINGS.iter().find(|(name, _)| *name == spec.name) else {
                panic!(
                    "setting {} is not classified for sandboxed clients",
                    spec.name
                );
            };
            let name = spec.name.to_string();
            assert_eq!(
                may(&Request::GetSetting { name: name.clone() }),
                readable,
                "{name}"
            );
            let value = spec.default.to_string();
            assert!(!may(&Request::SetSetting { name, value }), "{}", spec.name);
        }
        assert_eq!(SETTINGS.len(), tsubame_ipc::settings::ALL.len());
    }

    #[test]
    fn a_budget_lets_a_burst_through_then_paces() {
        let start = Instant::now();
        let mut budget = Budget::new(start);
        assert_eq!(budget.wait(start), Duration::ZERO);
        // A second of work in one go is the burst.
        budget.charge(start, Duration::from_millis(1000));
        assert_eq!(budget.wait(start), Duration::ZERO);
        // Then 100 ms more is 100 ms in debt: 400 ms at a quarter.
        budget.charge(start, Duration::from_millis(100));
        let wait = budget.wait(start);
        assert!(wait > Duration::from_millis(390) && wait <= Duration::from_millis(400));
        let later = start + wait;
        assert_eq!(budget.wait(later), Duration::ZERO);
        // Saving up stops at the burst.
        let much_later = later + Duration::from_secs(3600);
        budget.charge(much_later, Duration::from_millis(1500));
        assert!(budget.wait(much_later) > Duration::from_millis(1900));
        // Even a request that took no time costs something.
        let mut budget = Budget::new(start);
        for _ in 0..1001 {
            budget.charge(start, Duration::ZERO);
        }
        assert!(budget.wait(start) > Duration::ZERO);
    }

    /// A connection that spent its budget and closed does not hand the
    /// next connection of the same application a full one: reconnecting
    /// must not be a way round the budget.
    #[test]
    fn a_new_connection_of_an_application_inherits_what_the_last_left() {
        let start = Instant::now();
        let mut budgets = Budgets::new(start);
        let app = Application::Package(1);
        let other = Application::Package(2);
        let mut budget = budgets.take(app, start);
        budget.charge(start, Duration::from_millis(1500));
        budgets.give_back(app, budget, start);
        // The same application, at once: still half a second in debt.
        let mut again = budgets.take(app, start);
        assert!(again.wait(start) > Duration::from_millis(1900));
        // Another application gets a full bucket.
        let mut theirs = budgets.take(other, start);
        assert_eq!(theirs.wait(start), Duration::ZERO);
        // Of several closed connections, the emptiest is handed on first.
        let mut light = Budget::new(start);
        light.charge(start, Duration::from_millis(1100));
        budgets.give_back(app, light, start);
        budgets.give_back(app, again, start);
        let mut next = budgets.take(app, start);
        assert!(next.wait(start) > Duration::from_millis(1900));
        // Once a kept budget has filled up again, it is forgotten.
        let later = start + Duration::from_secs(60);
        budgets.give_back(app, next, start);
        assert!(budgets.kept.contains_key(&app));
        let mut fresh = budgets.take(app, later);
        assert_eq!(fresh.wait(later), Duration::ZERO);
        assert!(budgets.kept.is_empty());
        // No more are kept than one application can have open.
        for _ in 0..(2 * MAX_PER_APPLICATION) {
            let mut spent = Budget::new(later);
            spent.charge(later, Duration::from_secs(2));
            budgets.give_back(app, spent, later);
        }
        assert_eq!(budgets.kept[&app].len(), MAX_PER_APPLICATION);
    }

    /// Sandboxed connections as `conn::read_loop` and `conn::pace` serve
    /// them, in simulated time (steps of a millisecond): each waits until
    /// its own budget and, if `shared`, the share of all are out of debt,
    /// then handles a request that takes `cost`, and is charged when it
    /// ends, so that requests that started together all run. `busy`
    /// connections ask again at once; the `quiet` one asks every 100 ms for
    /// a request of a millisecond, as typing does. Returns the seconds of
    /// work each busy connection did, and the longest the quiet one waited.
    fn serve(
        busy: usize,
        quiet: bool,
        cost: Duration,
        seconds: u64,
        shared: bool,
    ) -> (Vec<f64>, Duration) {
        let start = Instant::now();
        let end = start + Duration::from_secs(seconds);
        let mut all = Budgets::new(start);
        let count = busy + usize::from(quiet);
        let mut own: Vec<Budget> = (0..count).map(|_| Budget::new(start)).collect();
        // When each connection's request in progress ends, and what it costs.
        let mut running: Vec<Option<(Instant, Duration)>> = vec![None; count];
        let mut done = vec![0.0; busy];
        let mut asked = start;
        let mut longest = Duration::ZERO;
        let mut now = start;
        while now < end {
            for i in 0..count {
                if let Some((ends, took)) = running[i] {
                    if ends > now {
                        continue;
                    }
                    own[i].charge(now, took);
                    all.charge_all(now, took);
                    running[i] = None;
                }
                let is_quiet = i == busy;
                if is_quiet && asked > now {
                    continue;
                }
                let mut wait = own[i].wait(now);
                if shared {
                    wait = wait.max(all.wait_all(now));
                }
                if !wait.is_zero() {
                    continue;
                }
                if is_quiet {
                    longest = longest.max(now - asked);
                    asked = now + Duration::from_millis(100);
                    running[i] = Some((now + Duration::from_millis(1), Duration::from_millis(1)));
                } else {
                    done[i] += cost.as_secs_f64();
                    running[i] = Some((now + cost, cost));
                }
            }
            now += Duration::from_millis(1);
        }
        (done, longest)
    }

    /// Held only to its own budget each, the most sandboxed connections
    /// there can be would take eight processors' worth of the host's time;
    /// with one share for all of them, they take one.
    #[test]
    fn all_sandboxed_connections_together_get_one_share() {
        let cost = Duration::from_millis(10);
        let seconds = 10;
        let busy = MAX_CONNECTIONS;

        // Without the share: a quarter of a processor each, eight in all,
        // after a second's burst each.
        let (before, _) = serve(busy, false, cost, seconds, false);
        let total: f64 = before.iter().sum();
        assert!(total > 7.0 * seconds as f64, "{total}");

        // With it: one processor's worth, after one second's burst, and
        // what the connections had started when the share ran out.
        let (after, _) = serve(busy, false, cost, seconds, true);
        let total: f64 = after.iter().sum();
        let most = SHARE_BURST + SHARE * seconds as f64 + busy as f64 * cost.as_secs_f64();
        assert!(total <= most, "{total} > {most}");
        assert!(total > SHARE * seconds as f64 * 0.9, "{total}");
        // Each connection is still held to its own budget, and gets a part.
        for (i, &work) in after.iter().enumerate() {
            assert!(work <= 1.0 + 0.25 * seconds as f64 + 0.01, "{i}: {work}");
            assert!(work > 0.0, "connection {i} was never served");
        }
    }

    /// While busy applications use the whole share, a sandboxed program
    /// that types is served in turn with them: slower, never shut out.
    #[test]
    fn a_program_that_types_waits_its_turn_while_others_use_the_share() {
        let cost = Duration::from_millis(10);
        let (_, alone) = serve(0, true, cost, 5, true);
        assert_eq!(alone, Duration::ZERO);
        let (_, crowded) = serve(MAX_CONNECTIONS, true, cost, 10, true);
        // The connections that started together end within their cost of
        // each other: the debt they leave is paid off at the share's rate.
        let bound =
            Duration::from_secs_f64((MAX_CONNECTIONS as f64 * cost.as_secs_f64() + 0.01) / SHARE);
        assert!(crowded <= bound, "{crowded:?} > {bound:?}");
    }

    #[test]
    fn accepting_is_paced_after_a_burst() {
        let start = Instant::now();
        let mut pace = AcceptPace::new(start);
        for _ in 0..ACCEPTS_PER_SECOND {
            assert_eq!(pace.take(start), Duration::ZERO);
        }
        let wait = pace.take(start);
        assert!(wait > Duration::from_millis(45) && wait <= Duration::from_millis(50));
        let later = start + Duration::from_secs(10);
        assert_eq!(pace.take(later), Duration::ZERO);
    }

    #[test]
    fn applications_are_packages_or_processes() {
        let peer = |pid, package| PeerInfo {
            pid,
            package,
            through_service: false,
        };
        assert_eq!(
            Application::of(peer(Some(7), Some(42))),
            Application::Package(42)
        );
        assert_eq!(
            Application::of(peer(Some(7), None)),
            Application::Process(7)
        );
        assert_eq!(Application::of(peer(None, None)), Application::Unknown);
    }
}
