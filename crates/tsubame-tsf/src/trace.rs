//! Diagnostics that cannot contain what the user types.
//!
//! Everything recorded here is a count, a duration or one of a few fixed
//! states. No function in this module accepts text from a document, a key
//! code or a character, so there is nothing typed to leak however the
//! diagnostics are used:
//!
//! * the counters, states and timings are kept per process and can be read
//!   with the DLL's exported `TsubameDiagnostics` function (the test probe
//!   does) as a few lines of ASCII;
//! * if the administrator sets the `Trace` value under
//!   `HKEY_LOCAL_MACHINE\SOFTWARE\tsubame` to 1, fixed messages with a
//!   number are also written with `OutputDebugStringW`, where a debugger or
//!   a debug-output viewer can show them. Only an administrator can write
//!   that key, so an unprivileged program cannot switch this on for others.

use std::fmt::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use tsubame_frontend::{Failure, InputMode, Phase, Policy};
use tsubame_ipc::client::LinkState;
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};

use crate::com::wide;

/// Things that are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Counter {
    /// The text service was activated on a thread.
    Activations,
    /// The text service was deactivated on a thread.
    Deactivations,
    /// The place that has the focus changed.
    FocusChanges,
    /// A key press was looked at.
    Keys,
    /// A key press was consumed.
    KeysEaten,
    /// A key press was consumed only because that had been promised when
    /// the key was tested; it did nothing.
    KeysSwallowed,
    /// An edit session ran.
    EditSessions,
    /// The application refused an edit session.
    EditsRefused,
    /// A step of an edit failed.
    EditFailures,
    /// A composition was started in a document.
    CompositionsStarted,
    /// The application ended a composition.
    CompositionsTerminated,
    /// Text was committed to a document.
    Commits,
    /// A panic was caught.
    Panics,
    /// The engine host was started.
    HostStarts,
    /// Starting the engine host failed.
    HostStartFailures,
    /// A call arrived while the service was busy and was turned away.
    Reentered,
    /// A call arrived on a thread that does not own the service.
    WrongThread,
    /// The focus went to a place where nothing may be composed.
    PolicyDisabled,
    /// The focus went to a private field.
    PolicyPrivate,
    /// The focus went to an ordinary field.
    PolicyNormal,
    /// The candidate window was shown or moved.
    WindowShown,
    /// The application could not say where the text is.
    NoLayout,
    /// A key arrived before it was known what may be done where the focus
    /// is, and the application would not let the document be read at once:
    /// the key passed as direct input.
    KeysBeforePolicy,
    /// A conversion on screen was replaced by a better one the host pushed.
    UpdatesApplied,
    /// A commit was taken back on the host because the user took it back.
    CommitsUndone,
    /// Japanese or direct input was switched (by a key, the mode button,
    /// the system or an application).
    ModeSwitches,
    /// The mode button was clicked.
    ModeClicks,
    /// A timer tick looked for a pushed update.
    Ticks,
    /// A phrase of a conversion was made shorter or longer.
    Resizes,
    /// The last commit was made a composition again (Ctrl+Backspace).
    Retractions,
    /// It was asked for, and its text was not in front of the cursor any
    /// more, or the application would not have it: the text stayed.
    RetractionsFailed,
    /// A reconversion was asked for: by the conversion key with nothing
    /// composed, or by an application.
    ReconversionsAsked,
    /// Text of a document was made a composition again.
    Reconversions,
    /// A reconversion found nothing to take, or the document could not be
    /// read: nothing changed.
    ReconversionsEmpty,
    /// The host made a conversion of the text and the application would
    /// not have a composition over it: the text stayed as it was.
    ReconversionsFailed,
    /// The key table and input method the user set were taken from the
    /// host (once per connection, and again when they changed).
    KeyTables,
    /// The user's switch between kana and romaji input was kept by the
    /// host as their setting.
    SettingsWritten,
    /// A key typed a kana (kana input).
    KanaKeys,
    /// The list of suggestions was drawn: shown, moved, or repainted with
    /// other entries. Asking to show what is already on screen, where it
    /// is, does not count.
    SuggestionsShown,
    /// A suggestion was committed.
    SuggestionsCommitted,
    /// A suggestion was removed from the input history (Ctrl+Delete).
    SuggestionsForgotten,
    /// A display of a live composition pushed by the host was taken (a
    /// pause converted, the model answered).
    LiveDisplays,
    /// A live composition went on as an ordinary one (a function key, a
    /// mode switch, the host gone).
    LeftLive,
    /// A key's edit session left the list of suggestions for the timer to
    /// draw ([`Timer::ListWait`]).
    ListsDeferred,
    /// The timer that draws the list of suggestions went off.
    ListTimers,
    /// The list of suggestions was drawn again where it was, at the size it
    /// had: its window was repainted, not moved.
    ListsRepainted,
    /// The list of suggestions had waited for its timer too long (the
    /// application's message loop does not deliver it, or keys kept
    /// coming): a key drew it itself.
    ListsLate,
    /// A page of a candidate list after its first brought candidates: the
    /// user moved past the last there was (protocol 8).
    CandidatePages,
    /// A click in the candidate window (or a turn of the wheel over it)
    /// chose a candidate or a suggestion, or turned the page.
    WindowPicks,
    /// The candidate window was made again before it was shown: the
    /// application's thread had changed its DPI awareness since it was
    /// made, or Windows had destroyed it with the window that owned it.
    WindowsReplaced,
    /// Windows told the candidate window that its DPI changed while it
    /// was open (`WM_DPICHANGED`).
    DpiChanges,
    /// A UI Automation client asked the candidate window for its list
    /// (`WM_GETOBJECT`), and was given it.
    AccessAnswers,
    /// The candidate window told UI Automation's clients that it opened or
    /// closed or that another entry is selected (only while a client
    /// listens).
    AccessEvents,
    /// A UI Automation client invoked an entry of the candidate window,
    /// which chose it.
    Invoked,
    /// A list on screen was announced to the application as a UI element
    /// (`ITfUIElementMgr::BeginUIElement`).
    ElementsBegun,
    /// The application said it draws such a list itself: the candidate
    /// window stayed hidden (UI-less mode).
    ElementsDrawnByApp,
    /// The application was told that a list it draws changed
    /// (`UpdateUIElement`).
    ElementUpdates,
    /// The application selected, chose or left an entry of a list it
    /// draws (`ITfCandidateListUIElementBehavior`).
    ElementActs,
    // Why a reconversion took nothing: each one counted in
    // `ReconversionsEmpty` is also counted in exactly one of these, when
    // the state machine said why (it always should).
    /// A reconversion took nothing: it was asked for in a document that
    /// does not have the focus.
    ReconversionsEmptyNotFocus,
    /// A reconversion took nothing: the document still has a composition
    /// of ours.
    ReconversionsEmptyComposition,
    /// A reconversion took nothing: something is being composed, or
    /// nothing may be composed there.
    ReconversionsEmptyNotIdle,
    /// A reconversion took nothing: a program behind the compatibility
    /// layer, whose document holds what is composed, not its text.
    ReconversionsEmptyTransitory,
    /// A reconversion took nothing: the selection or the text around it
    /// could not be read, or what was read cannot be taken.
    ReconversionsEmptyUnread,
    /// A reconversion took nothing: only a selection may be taken, and
    /// nothing is selected.
    ReconversionsEmptyUnselected,
    /// A reconversion took nothing: there is nothing to convert on the
    /// line of the selection.
    ReconversionsEmptyNoText,
    /// A reconversion took nothing: the host could not be asked, or the
    /// request failed for want of an engine.
    ReconversionsEmptyHostAway,
    /// A reconversion took nothing: the host does not reconvert, or it
    /// refused the text.
    ReconversionsEmptyHostRefused,
    /// A reconversion took nothing: the host found nothing to convert
    /// there.
    ReconversionsEmptyNotFound,
    /// A reconversion took nothing: the host's phrases do not spell the
    /// text.
    ReconversionsEmptyMismatch,
    // A request to the engine host failed, on any thread of this process:
    // why.
    /// A request to the engine host failed: there was no connection to
    /// send it on.
    HostFailuresNotConnected,
    /// A request to the engine host failed: the host did not answer in
    /// time.
    HostFailuresTimedOut,
    /// A request to the engine host failed: the connection was gone or
    /// broke, or the host broke the protocol.
    HostFailuresDisconnected,
    /// A request to the engine host failed: its engine cannot convert now.
    HostFailuresNotReady,
    /// A request to the engine host failed: the host does not serve it.
    HostFailuresUnsupported,
    /// A request to the engine host failed: the host refused it, or it was
    /// not sent for breaking a limit.
    HostFailuresRefused,
    /// An edit session was granted for later (`TF_S_ASYNC`): the
    /// application's document was locked when it was asked for.
    EditsQueued,
    /// An edit session granted for later ran. Fewer than
    /// [`Counter::EditsQueued`] means some are still waiting, or never ran.
    EditsQueuedRan,
    /// The key that goes to a phrase the model was unsure of opened its
    /// candidates (protocol 10).
    UnsureJumps,
    /// An edit session drew part of a live composition with the attribute
    /// of what the model was unsure of.
    UnsureDrawn,
    /// An edit session drew part of a composition with an attribute of
    /// what the model changed (protocol 11).
    ModelDrawn,
    /// The candidate window showed a page with the mark of the model's
    /// candidate.
    ModelListed,
    /// A list got the note that this application runs an older version
    /// than the engine host (`notice`): at most once per process.
    NotesShown,
    /// That note, or that private mode has ended, was announced to UI
    /// Automation's clients.
    NotesAnnounced,
    /// The candidate window showed a page with entries of the block of
    /// forms at the end of the list (all hiragana, all katakana, ...).
    FormsListed,
    /// A list got the note that private mode has ended (`notice`).
    EndedNotesShown,
    /// The user switched private mode on or off with the key or the menu
    /// of the mode button, and the host took it.
    PrivateSwitches,
}

const COUNTERS: usize = Counter::PrivateSwitches as usize + 1;

const COUNTER_NAMES: [&str; COUNTERS] = [
    "activations",
    "deactivations",
    "focus_changes",
    "keys",
    "keys_eaten",
    "keys_swallowed",
    "edit_sessions",
    "edits_refused",
    "edit_failures",
    "compositions_started",
    "compositions_terminated",
    "commits",
    "panics",
    "host_starts",
    "host_start_failures",
    "reentered",
    "wrong_thread",
    "policy_disabled",
    "policy_private",
    "policy_normal",
    "window_shown",
    "no_layout",
    "keys_before_policy",
    "updates_applied",
    "commits_undone",
    "mode_switches",
    "mode_clicks",
    "ticks",
    "resizes",
    "retractions",
    "retractions_failed",
    "reconversions_asked",
    "reconversions",
    "reconversions_empty",
    "reconversions_failed",
    "key_tables",
    "settings_written",
    "kana_keys",
    "suggestions_shown",
    "suggestions_committed",
    "suggestions_forgotten",
    "live_displays",
    "left_live",
    "lists_deferred",
    "list_timers",
    "lists_repainted",
    "lists_late",
    "candidate_pages",
    "window_picks",
    "windows_replaced",
    "dpi_changes",
    "access_answers",
    "access_events",
    "entries_invoked",
    "elements_begun",
    "elements_drawn_by_app",
    "element_updates",
    "element_acts",
    "reconversions_empty_not_focus",
    "reconversions_empty_composition",
    "reconversions_empty_not_idle",
    "reconversions_empty_transitory",
    "reconversions_empty_unread",
    "reconversions_empty_unselected",
    "reconversions_empty_no_text",
    "reconversions_empty_host_away",
    "reconversions_empty_host_refused",
    "reconversions_empty_not_found",
    "reconversions_empty_mismatch",
    "host_failures_not_connected",
    "host_failures_timed_out",
    "host_failures_disconnected",
    "host_failures_not_ready",
    "host_failures_unsupported",
    "host_failures_refused",
    "edits_queued",
    "edits_queued_ran",
    "unsure_jumps",
    "unsure_drawn",
    "model_drawn",
    "model_listed",
    "notes_shown",
    "notes_announced",
    "forms_listed",
    "ended_notes_shown",
    "private_switches",
];

static COUNTS: [AtomicU32; COUNTERS] = [const { AtomicU32::new(0) }; COUNTERS];

/// Adds one to a counter.
pub fn count(counter: Counter) {
    COUNTS[counter as usize].fetch_add(1, Ordering::Relaxed);
}

/// Counts a request to the engine host that failed, by why
/// ([`tsubame_frontend::HostEngine::on_failure`]).
pub fn host_failure(failure: Failure) {
    count(match failure {
        Failure::NotConnected => Counter::HostFailuresNotConnected,
        Failure::TimedOut => Counter::HostFailuresTimedOut,
        Failure::Disconnected => Counter::HostFailuresDisconnected,
        Failure::NotReady => Counter::HostFailuresNotReady,
        Failure::Unsupported => Counter::HostFailuresUnsupported,
        Failure::Refused => Counter::HostFailuresRefused,
    });
}

/// Things that are timed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Timer {
    /// Answering whether a key would be consumed.
    KeyTest,
    /// Handling a consumed key press from start to finish: the request to
    /// the engine host, and, when the application grants the edit at once,
    /// updating the document and the candidate window of a conversion. The
    /// list of suggestions is drawn later ([`Timer::ListTimer`]).
    KeyDown,
    /// One edit session.
    Edit,
    /// Reacting to a change of focus.
    Focus,
    /// The state machine's part of a consumed key press: deciding what the
    /// key does, including every request to the engine host it makes.
    Machine,
    /// Showing or moving the candidate window, including creating it and
    /// measuring its text the first time.
    Window,
    /// Drawing the mode icon.
    Icon,
    /// Preparing the candidate window while nothing waits for it.
    Warm,
    /// The part of showing the candidate window that measures its text.
    WindowMeasure,
    /// The part of showing the candidate window that puts it on screen.
    WindowPlace,
    /// Asking the engine host whether the user's keys changed, after a
    /// key is released or when the focus moves (at most once a second).
    Settings,
    /// What the timer that draws the list of suggestions does when it goes
    /// off: when the application grants the read-only edit session at
    /// once, reading where the composition is and measuring, placing and
    /// showing the list.
    ListTimer,
    /// How late the list of suggestions is drawn: from the first key that
    /// left it to the timer until it is on screen.
    ListWait,
    /// Reading the user's theme (light, dark, high contrast), each time
    /// the candidate window comes on screen.
    Theme,
}

const TIMERS: usize = Timer::Theme as usize + 1;
const TIMER_NAMES: [&str; TIMERS] = [
    "key_test",
    "key_down",
    "edit",
    "focus",
    "machine",
    "window",
    "icon",
    "warm",
    "window_measure",
    "window_place",
    "settings",
    "list_timer",
    "list_wait",
    "theme",
];

/// Upper bounds of the histogram buckets, in microseconds. The last bucket
/// has none.
const BOUNDS_US: [u64; 14] = [
    25, 50, 100, 200, 400, 800, 1_600, 3_200, 6_400, 12_800, 25_600, 51_200, 102_400, 204_800,
];
const BUCKETS: usize = BOUNDS_US.len() + 1;

struct Histogram {
    buckets: [AtomicU32; BUCKETS],
    total_us: AtomicU64,
    max_us: AtomicU64,
}

static TIMES: [Histogram; TIMERS] = [const {
    Histogram {
        buckets: [const { AtomicU32::new(0) }; BUCKETS],
        total_us: AtomicU64::new(0),
        max_us: AtomicU64::new(0),
    }
}; TIMERS];

/// Records how long something took.
pub fn time(timer: Timer, took: Duration) {
    let micros = u64::try_from(took.as_micros()).unwrap_or(u64::MAX);
    let histogram = &TIMES[timer as usize];
    let bucket = BOUNDS_US
        .iter()
        .position(|bound| micros <= *bound)
        .unwrap_or(BUCKETS - 1);
    histogram.buckets[bucket].fetch_add(1, Ordering::Relaxed);
    histogram.total_us.fetch_add(micros, Ordering::Relaxed);
    histogram.max_us.fetch_max(micros, Ordering::Relaxed);
}

static LINK: AtomicU8 = AtomicU8::new(0);
static ENGINE: AtomicU8 = AtomicU8::new(0);
static OPEN: AtomicU8 = AtomicU8::new(0);
static INPUT_MODE: AtomicU8 = AtomicU8::new(0);
static PHASE: AtomicU8 = AtomicU8::new(0);
static POLICY: AtomicU8 = AtomicU8::new(0);
static INDICATOR: AtomicU8 = AtomicU8::new(0);
static STALLS: AtomicU64 = AtomicU64::new(0);
static THEME: AtomicU8 = AtomicU8::new(0);
static THEME_CHOICE: AtomicU8 = AtomicU8::new(0);
static STAR: AtomicU8 = AtomicU8::new(0);

/// Records beside which entry of its page the candidate window last drew
/// the language model's star (`None`: beside none).
pub fn star(entry: Option<usize>) {
    let value = entry.map_or(0, |entry| u8::try_from(entry + 1).unwrap_or(u8::MAX));
    STAR.store(value, Ordering::Relaxed);
}

static LABELS: AtomicU16 = AtomicU16::new(0);

/// Records beside which entries of its page the candidate window last drew
/// a label of the block of forms (none: beside none). A page has at most
/// nine entries; later ones are not recorded.
pub fn labels(entries: &[usize]) {
    let bits = entries
        .iter()
        .filter(|&&entry| entry < 16)
        .fold(0u16, |bits, &entry| bits | 1 << entry);
    LABELS.store(bits, Ordering::Relaxed);
}

/// Records the theme the candidate window last drew with.
pub fn theme(theme: &crate::theme::Theme) {
    use crate::theme::{Choice, Kind};
    let kind = match theme.kind {
        Kind::Light => 1,
        Kind::Dark => 2,
        Kind::HighContrast => 3,
    };
    let choice = match theme.choice {
        Choice::Read => 1,
        Choice::Unset => 2,
        Choice::Unreadable => 3,
    };
    THEME.store(kind, Ordering::Relaxed);
    THEME_CHOICE.store(choice, Ordering::Relaxed);
}

/// The state of the text service that last handled an event in this
/// process.
#[derive(Debug, Clone, Copy)]
pub struct Gauges {
    /// The connection to the engine host.
    pub link: LinkState,
    /// Whether the engine could convert when last asked.
    pub engine: bool,
    /// Japanese input (true) or direct input.
    pub open: bool,
    /// What typing produces while Japanese input is on.
    pub input_mode: InputMode,
    /// What the state machine is doing.
    pub phase: Phase,
    /// What may be done where the focus is.
    pub policy: Policy,
    /// Whether the mode button is registered with the system.
    pub indicator: bool,
    /// How often the engine host did not answer in time on this
    /// connection's link.
    pub stalls: u64,
}

/// Records the current state.
pub fn gauges(now: Gauges) {
    let link = match now.link {
        LinkState::Connecting => 1,
        LinkState::Connected => 2,
        LinkState::Blocked => 3,
    };
    let phase = match now.phase {
        Phase::Idle => 1,
        Phase::Composing => 2,
        Phase::Converting => 3,
    };
    let policy = match now.policy {
        Policy::Normal => 1,
        Policy::Private => 2,
        Policy::Disabled => 3,
    };
    LINK.store(link, Ordering::Relaxed);
    ENGINE.store(1 + u8::from(now.engine), Ordering::Relaxed);
    OPEN.store(1 + u8::from(now.open), Ordering::Relaxed);
    let input_mode = match now.input_mode {
        InputMode::Hiragana => 1,
        InputMode::FullKatakana => 2,
        InputMode::HalfKatakana => 3,
        InputMode::FullAlphanumeric => 4,
        InputMode::HalfAlphanumeric => 5,
    };
    INPUT_MODE.store(input_mode, Ordering::Relaxed);
    PHASE.store(phase, Ordering::Relaxed);
    POLICY.store(policy, Ordering::Relaxed);
    INDICATOR.store(1 + u8::from(now.indicator), Ordering::Relaxed);
    STALLS.store(now.stalls, Ordering::Relaxed);
}

fn pick(value: &AtomicU8, names: &[&'static str]) -> &'static str {
    names
        .get(usize::from(value.load(Ordering::Relaxed)))
        .copied()
        .unwrap_or("unknown")
}

/// The diagnostics as lines of `name=value`, in ASCII.
pub fn report() -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "tsubame_tsf={} arch={} poisoned={}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::ARCH,
        u8::from(crate::guard::poisoned())
    );
    let _ = writeln!(
        out,
        "link={}",
        pick(&LINK, &["unknown", "connecting", "connected", "blocked"])
    );
    let _ = writeln!(
        out,
        "engine={}",
        pick(&ENGINE, &["unknown", "away", "ready"])
    );
    let _ = writeln!(
        out,
        "mode={}",
        pick(&OPEN, &["unknown", "direct", "japanese"])
    );
    let _ = writeln!(
        out,
        "input_mode={}",
        pick(
            &INPUT_MODE,
            &[
                "unknown",
                "hiragana",
                "full-katakana",
                "half-katakana",
                "full-alphanumeric",
                "half-alphanumeric"
            ]
        )
    );
    let _ = writeln!(
        out,
        "phase={}",
        pick(&PHASE, &["unknown", "idle", "composing", "converting"])
    );
    let _ = writeln!(
        out,
        "policy={}",
        pick(&POLICY, &["unknown", "normal", "private", "disabled"])
    );
    let _ = writeln!(
        out,
        "indicator={}",
        pick(&INDICATOR, &["unknown", "absent", "registered"])
    );
    let _ = writeln!(out, "host_stalls={}", STALLS.load(Ordering::Relaxed));
    // The version this text service says it is, and where the note of an
    // older version is (`notice`).
    let _ = writeln!(out, "version={}", crate::notice::OWN_VERSION);
    let _ = writeln!(out, "note={}", crate::notice::state());
    let _ = writeln!(
        out,
        "theme={}",
        pick(&THEME, &["unknown", "light", "dark", "high-contrast"])
    );
    let _ = writeln!(
        out,
        "theme_choice={}",
        pick(&THEME_CHOICE, &["unknown", "read", "unset", "unreadable"])
    );
    match STAR.load(Ordering::Relaxed) {
        0 => {
            let _ = writeln!(out, "star=none");
        }
        entry => {
            let _ = writeln!(out, "star={}", entry - 1);
        }
    }
    // `labels=6,7,8`: the entries of the page drawn with a label.
    let labels = LABELS.load(Ordering::Relaxed);
    if labels == 0 {
        let _ = writeln!(out, "labels=none");
    } else {
        let entries: Vec<String> = (0..16)
            .filter(|entry| labels & 1 << entry != 0)
            .map(|entry| entry.to_string())
            .collect();
        let _ = writeln!(out, "labels={}", entries.join(","));
    }
    for (name, value) in COUNTER_NAMES.iter().zip(&COUNTS) {
        let _ = writeln!(out, "count.{name}={}", value.load(Ordering::Relaxed));
    }
    for (name, histogram) in TIMER_NAMES.iter().zip(&TIMES) {
        let buckets: Vec<u64> = histogram
            .buckets
            .iter()
            .map(|bucket| u64::from(bucket.load(Ordering::Relaxed)))
            .collect();
        let samples: u64 = buckets.iter().sum();
        let _ = writeln!(out, "time.{name}.samples={samples}");
        if samples == 0 {
            continue;
        }
        let _ = writeln!(
            out,
            "time.{name}.mean_us={}",
            histogram.total_us.load(Ordering::Relaxed) / samples
        );
        // A percentile is reported as the upper bound of the bucket it
        // falls in; for the last bucket, as the largest value seen.
        let max = histogram.max_us.load(Ordering::Relaxed);
        for (label, per_mille) in [("p50", 500), ("p90", 900), ("p95", 950), ("p99", 990)] {
            let rank = (samples * per_mille).div_ceil(1000).max(1);
            let mut seen = 0;
            let mut bound = max;
            for (index, in_bucket) in buckets.iter().enumerate() {
                seen += in_bucket;
                if seen >= rank {
                    bound = BOUNDS_US.get(index).copied().unwrap_or(max).min(max);
                    break;
                }
            }
            let _ = writeln!(out, "time.{name}.{label}_us_at_most={bound}");
        }
        let _ = writeln!(out, "time.{name}.max_us={max}");
    }
    out
}

fn tracing() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let key = wide("SOFTWARE\\tsubame");
        let name = wide("Trace");
        let mut value: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: the strings are NUL-terminated and outlive the call;
        // `value` is a buffer of `size` bytes for the DWORD that
        // RRF_RT_REG_DWORD restricts the result to.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                // The 64-bit view also for the 32-bit DLL: one switch.
                RRF_RT_REG_DWORD | RRF_SUBKEY_WOW6464KEY,
                core::ptr::null_mut(),
                (&raw mut value).cast(),
                &mut size,
            )
        };
        status == 0 && value == 1
    })
}

/// Writes a fixed message and a number to the debug output, if tracing is
/// switched on. The message is a string literal by construction: this is
/// the only way into the debug output, and it takes no text from anywhere
/// else.
pub fn note(message: &'static str, number: i64) {
    if !tracing() {
        return;
    }
    let line = wide(&format!("tsubame: {message} {number:#x}\n"));
    // SAFETY: `line` is NUL-terminated and outlives the call.
    unsafe { OutputDebugStringW(line.as_ptr()) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_is_ascii_and_has_every_counter() {
        count(Counter::Keys);
        time(Timer::KeyDown, Duration::from_micros(130));
        time(Timer::KeyDown, Duration::from_millis(900));
        let report = report();
        assert!(report.is_ascii());
        for name in COUNTER_NAMES {
            assert!(report.contains(&format!("count.{name}=")));
        }
        assert!(report.contains("time.key_down.samples=2"));
        assert!(report.contains("time.key_down.p50_us_at_most=200"));
        assert!(report.contains("time.key_down.max_us=900000"));
        labels(&[6, 7, 8]);
        assert!(report_has("labels=6,7,8"));
        labels(&[]);
        assert!(report_has("labels=none"));
    }

    fn report_has(line: &str) -> bool {
        report().lines().any(|l| l == line)
    }
}
