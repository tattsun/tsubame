//! The verification loop, admission and the lane, driven by the oracle.

use std::time::{Duration, Instant};

use crate::admit::Admission;
use crate::oracle::OracleScorer;
use crate::scorer::{
    Canceller, CompleteRequest, Completion, Score, ScoreError, ScoreRequest, Scorer,
};
use crate::testutil::dictionary;
use crate::{Lane, MoreTime, Status, Verified, Verifier, VerifyOptions, VerifyRequest};

fn request(revision: u64, reading: &str) -> VerifyRequest {
    VerifyRequest {
        revision,
        left_context: String::new(),
        reading: reading.to_string(),
        ..VerifyRequest::default()
    }
}

fn verifier(oracle: OracleScorer) -> Verifier<OracleScorer> {
    Verifier::new(dictionary(), oracle, VerifyOptions::default())
}

fn verify(oracle: OracleScorer, reading: &str) -> Verified {
    verifier(oracle).verify(&request(1, reading))
}

#[test]
fn a_draft_the_model_agrees_with_is_kept() {
    let result = verify(
        OracleScorer::new().with("きょうはいいてんき", "今日はいい天気"),
        "きょうはいいてんき",
    );
    assert_eq!(result.text(), "今日はいい天気");
    assert_eq!(result.draft, "今日はいい天気");
    assert_eq!(result.status, Status::Agreed);
    assert_eq!(result.passes, 1);
    assert_eq!(result.confirmed, result.text().len());
    assert!(!result.changed());
    assert!(result.is_current(1) && !result.is_current(2));
}

#[test]
fn disagreements_become_constraints_until_the_model_agrees() {
    let oracle = OracleScorer::new().with("きょうはいいてんき", "今日は良い転機");
    let mut verifier = verifier(oracle);
    let result = verifier.verify(&request(7, "きょうはいいてんき"));
    assert_eq!(result.text(), "今日は良い転機");
    assert_eq!(result.draft, "今日はいい天気");
    assert_eq!(result.status, Status::Agreed);
    assert!(result.changed());
    assert_eq!(result.revision, 7);
    // One pass per correction, and one to confirm.
    assert_eq!(result.passes, 3);
    let drafts: Vec<&str> = verifier
        .scorer()
        .seen
        .iter()
        .map(|r| r.draft.as_str())
        .collect();
    assert_eq!(
        drafts,
        ["今日はいい天気", "今日は良い天気", "今日は良い転機"]
    );
    // Every result is made of dictionary words.
    let candidate = result.candidate.unwrap();
    assert!(candidate.segments.iter().all(|s| s.known));
    assert!(result.admitted.is_empty());
}

#[test]
fn the_inference_limit_stops_the_loop_with_a_partly_confirmed_result() {
    let oracle = OracleScorer::new().with("きょうはいいてんき", "今日は良い転機");
    let mut verifier = Verifier::new(
        dictionary(),
        oracle,
        VerifyOptions {
            inference_limit: 1,
            ..VerifyOptions::default()
        },
    );
    let result = verifier.verify(&request(1, "きょうはいいてんき"));
    assert_eq!(result.status, Status::LimitReached);
    assert_eq!(result.passes, 1);
    // The first correction was applied; the rest of the text is the
    // lattice's best under it and has not been read by the model.
    assert_eq!(result.text(), "今日は良い天気");
    assert_eq!(result.confirmed, "今日は良".len());

    // The next request for the same reading carries on from there.
    let result = verifier.verify(&request(2, "きょうはいいてんき"));
    assert_eq!(result.text(), "今日は良い転機");
}

#[test]
fn a_time_budget_stops_the_loop_too() {
    // Three passes are needed; each takes 50 ms.
    let oracle = || {
        OracleScorer::new()
            .with("きょうはいいてんき", "今日は良い転機")
            .with_delay(Duration::from_millis(50))
    };
    let budgeted = |budget: Duration| {
        let mut verifier = Verifier::new(
            dictionary(),
            oracle(),
            VerifyOptions {
                time_budget: Some(budget),
                ..VerifyOptions::default()
            },
        );
        verifier.verify(&request(1, "きょうはいいてんき"))
    };
    // The first pass always runs.
    let result = budgeted(Duration::ZERO);
    assert_eq!(result.passes, 1);
    assert_eq!(result.status, Status::LimitReached);
    assert_eq!(result.text(), "今日は良い天気");
    // No pass starts after the budget is spent.
    let result = budgeted(Duration::from_millis(75));
    assert!(result.passes < 3, "{}", result.passes);
    assert_eq!(result.status, Status::LimitReached);
    // With time to spare the loop finishes.
    let result = budgeted(Duration::from_secs(60));
    assert_eq!((result.passes, result.status), (3, Status::Agreed));
}

#[test]
fn weak_disagreements_can_be_left_alone() {
    let oracle = OracleScorer::new().with("きょうはいいてんき", "今日は良い転機");
    let mut verifier = Verifier::new(
        dictionary(),
        oracle,
        VerifyOptions {
            // The oracle reports a margin of 10.
            min_margin: 20.0,
            ..VerifyOptions::default()
        },
    );
    let result = verifier.verify(&request(1, "きょうはいいてんき"));
    assert_eq!(result.text(), "今日はいい天気");
    assert_eq!(result.status, Status::Agreed);
}

#[test]
fn a_word_that_does_not_fit_the_reading_is_refused() {
    // The model drifts from what was typed to a more famous name. No path
    // through the lattice spells it and nothing derives 長 from なる.
    let result = verify(
        OracleScorer::new().with("おだのぶなる", "織田信長"),
        "おだのぶなる",
    );
    assert_eq!(result.text(), "織田信鳴");
    assert_eq!(result.status, Status::Unresolved);
    assert!(result.admitted.is_empty());
    assert_eq!(result.passes, 1);
}

#[test]
fn a_dead_end_takes_back_the_constraints_that_led_to_it() {
    // The model wants `45`. The lattice has `4` for よん, so the first
    // character can be granted, but then nothing can follow as `5`: with
    // numbers off, every result is made of dictionary words.
    let oracle = OracleScorer::new().with("よんじゅうごねん", "45年");
    let mut verifier = Verifier::new(
        dictionary(),
        oracle,
        VerifyOptions {
            admission: Admission::OFF,
            ..VerifyOptions::default()
        },
    );
    let result = verifier.verify(&request(1, "よんじゅうごねん"));
    // Not `4十五年`: following the model for one character and then being
    // unable to continue is worse than not following it.
    assert_eq!(result.text(), "四十五年");
    assert_eq!(result.status, Status::Unresolved);
    let drafts: Vec<&str> = verifier
        .scorer()
        .seen
        .iter()
        .map(|r| r.draft.as_str())
        .collect();
    assert_eq!(drafts, ["四十五年", "4十五年"]);

    // The same with numbers on, for a number the reading does not spell:
    // `4` is the start of `45`, and `46` leads nowhere.
    let oracle = OracleScorer::new().with("よんじゅうごねん", "46年");
    let mut verifier = Verifier::new(dictionary(), oracle, VerifyOptions::default());
    let result = verifier.verify(&request(1, "よんじゅうごねん"));
    assert_eq!(result.text(), "四十五年");
    assert_eq!(result.status, Status::Unresolved);
    assert!(result.admitted.is_empty());
}

#[test]
fn a_numeral_the_reading_spells_is_found_without_admission() {
    let oracle = OracleScorer::new().with("よんじゅうごねん", "45年");
    let mut verifier = Verifier::new(dictionary(), oracle, VerifyOptions::default());
    let result = verifier.verify(&request(1, "よんじゅうごねん"));
    assert_eq!(result.text(), "45年");
    assert_eq!(result.status, Status::Agreed);
    // The engine core offers the number to a search for digits: no word is
    // admitted.
    assert!(result.admitted.is_empty());
    let candidate = result.candidate.unwrap();
    let words: Vec<(&str, &str, bool)> = candidate
        .segments
        .iter()
        .map(|s| (s.reading.as_str(), s.surface.as_str(), s.known))
        .collect();
    assert_eq!(words[0], ("よんじゅうご", "45", true));
    // The draft the model saw on the way is a number, not `4十五年`.
    let drafts: Vec<&str> = verifier
        .scorer()
        .seen
        .iter()
        .map(|r| r.draft.as_str())
        .collect();
    assert_eq!(drafts, ["四十五年", "45年"]);

    // Full-width digits are written as the model writes them.
    let wide = verify(
        OracleScorer::new().with("よんじゅうごねん", "４５年"),
        "よんじゅうごねん",
    );
    assert_eq!(wide.text(), "４５年");

    // The dictionary lane's own draft is not that number: it is only found
    // by a search that asks for digits.
    assert_eq!(result.draft, "四十五年");
}

#[test]
fn a_numeral_the_reading_does_not_spell_is_refused() {
    // 54 is not what よんじゅうご says.
    let result = verify(
        OracleScorer::new().with("よんじゅうごねん", "54年"),
        "よんじゅうごねん",
    );
    assert!(result.admitted.is_empty());
    assert_eq!(result.status, Status::Unresolved);
    assert_eq!(result.text(), "四十五年");
}

#[test]
fn a_voiced_dictionary_word_is_admitted() {
    // 駆け is かけ in the dictionary; after 夜 it is read がけ.
    let result = verify(OracleScorer::new().with("よがけ", "夜駆け"), "よがけ");
    assert_eq!(result.draft, "夜崖");
    assert_eq!(result.text(), "夜駆け");
    assert_eq!(result.status, Status::Agreed);
    let word = &result.admitted[0];
    assert_eq!((word.start, word.end), (1, 3));
    assert_eq!(
        (word.reading.as_str(), word.surface.as_str()),
        ("がけ", "駆け")
    );

    // With admission off the result stays in the dictionary.
    let mut strict = Verifier::new(
        dictionary(),
        OracleScorer::new().with("よがけ", "夜駆け"),
        VerifyOptions {
            admission: Admission::OFF,
            ..VerifyOptions::default()
        },
    );
    let result = strict.verify(&request(1, "よがけ"));
    assert_eq!(result.text(), "夜崖");
    assert_eq!(result.status, Status::Unresolved);
}

#[test]
fn a_voiced_word_may_follow_a_word_the_draft_does_not_have() {
    // The draft has アサガ over あさが; the model wants 朝 and then 駆け, which
    // is かけ in the dictionary.
    let result = verify(OracleScorer::new().with("あさがけ", "朝駆け"), "あさがけ");
    assert_eq!(result.draft, "アサガ毛");
    assert_eq!(result.text(), "朝駆け");
    assert_eq!(result.status, Status::Agreed);
    let word = &result.admitted[0];
    assert_eq!((word.start, word.end), (2, 4));
    assert_eq!(
        (word.reading.as_str(), word.surface.as_str()),
        ("がけ", "駆け")
    );
}

#[test]
fn a_voiced_word_reads_as_much_as_it_can() {
    // 隣 is とな and となり: the word takes どなり, so that は can follow.
    let result = verify(
        OracleScorer::new().with("みなみどなりは", "南隣は"),
        "みなみどなりは",
    );
    assert_eq!(result.draft, "南怒鳴りは");
    assert_eq!(result.text(), "南隣は");
    assert_eq!(result.status, Status::Agreed);
    let word = &result.admitted[0];
    assert_eq!((word.start, word.end, word.surface.as_str()), (3, 6, "隣"));
}

#[test]
fn a_kanji_said_twice_is_admitted_with_the_iteration_mark() {
    let oracle = || OracleScorer::new().with("あかあか", "赤々");
    let result = verify(oracle(), "あかあか");
    assert_eq!(result.draft, "あかあか");
    assert_eq!(result.text(), "赤々");
    assert_eq!(result.status, Status::Agreed);
    let word = &result.admitted[0];
    assert_eq!(
        (word.start, word.end, word.surface.as_str()),
        (0, 4, "赤々")
    );

    // Not without the rule, and not for a reading that is not said twice.
    let mut strict = Verifier::new(
        dictionary(),
        oracle(),
        VerifyOptions {
            admission: Admission {
                repeats: false,
                ..Admission::default()
            },
            ..VerifyOptions::default()
        },
    );
    let result = strict.verify(&request(1, "あかあか"));
    assert!(result.admitted.is_empty());
    assert_eq!(result.status, Status::Unresolved);
    let result = verify(OracleScorer::new().with("あかあさ", "赤々"), "あかあさ");
    assert!(result.admitted.is_empty());
    assert_eq!(result.status, Status::Unresolved);
}

#[test]
fn typing_on_starts_from_what_was_confirmed() {
    let oracle = || {
        let mut oracle = OracleScorer::new();
        oracle.prefer("きょうはいい", ["教派良い"]);
        oracle.prefer("きょうはいいてんき", ["教派良い転機"]);
        oracle
    };
    let mut verifier = verifier(oracle());
    assert_eq!(verifier.carried_prefix("", "きょうはいい"), "");
    let first = verifier.verify(&request(1, "きょうはいい"));
    assert_eq!(first.text(), "教派良い");
    let passes = verifier.scorer().seen.len();

    // The confirmed word before the point of change is kept as the start of
    // the next draft, so the display does not fall back to 今日は and the
    // model does not have to object to it again.
    assert_eq!(verifier.carried_prefix("", "きょうはいいてんき"), "教派");
    let second = verifier.verify(&request(2, "きょうはいいてんき"));
    assert_eq!(second.draft, "今日はいい天気");
    assert_eq!(verifier.scorer().seen[passes].draft, "教派いい天気");
    assert_eq!(second.text(), "教派良い転機");

    // A different context, or a new composition, starts afresh.
    assert_eq!(verifier.carried_prefix("左", "きょうはいいてんきが"), "");
    verifier.reset();
    assert_eq!(verifier.carried_prefix("", "きょうはいいてんきが"), "");

    // With carrying off, every request starts from the dictionary's draft.
    let mut plain = Verifier::new(
        dictionary(),
        oracle(),
        VerifyOptions {
            carry: false,
            ..VerifyOptions::default()
        },
    );
    plain.verify(&request(1, "きょうはいい"));
    let passes = plain.scorer().seen.len();
    assert_eq!(plain.carried_prefix("", "きょうはいいてんき"), "");
    let second = plain.verify(&request(2, "きょうはいいてんき"));
    assert_eq!(plain.scorer().seen[passes].draft, "今日はいい天気");
    assert_eq!(second.text(), "教派良い転機");
}

#[test]
fn the_word_being_typed_is_not_carried() {
    let mut verifier = verifier(OracleScorer::new());
    verifier.verify(&request(1, "きょうはいい"));
    // いい touches the end of the old reading and may still grow.
    assert_eq!(verifier.carried_prefix("", "きょうはいいて"), "今日は");
    // After a backspace into a word, that word is free again too.
    assert_eq!(verifier.carried_prefix("", "きょうは"), "今日");
    assert_eq!(verifier.carried_prefix("", "きょ"), "");
}

/// `てん` can only be `て` and `ん` here, and the model agrees. Carried to the
/// next key, that `て` would keep `天気` out: the model would be asked about
/// `てんき` in kana and agree with that as well, and no waiting would help.
#[test]
fn what_is_carried_gives_way_to_a_word_that_was_not_read_yet() {
    let oracle = || OracleScorer::new().with("きょうはて", "教派て");
    // One key at a time, and with an answer missed in between.
    for readings in [
        &["て", "てん", "てんき"][..],
        &["て", "てんき"],
        &["てん", "てんきは"],
    ] {
        let mut verifier = verifier(oracle());
        let last = readings
            .iter()
            .map(|reading| verifier.verify(&request(1, reading)))
            .last()
            .unwrap();
        let text = last.reading.replace("てんき", "天気");
        assert_eq!((last.text(), last.passes), (&*text, 1), "{readings:?}");
    }

    // What comes before that word is still carried: the model wrote 教派
    // for the dictionary's 今日 and は, and is not asked again.
    let mut verifier = verifier(oracle());
    let mut read = 0;
    for (reading, first_draft, text) in [
        ("きょうはて", "今日はて", "教派て"),
        ("きょうはてん", "教派てん", "教派てん"),
        ("きょうはてんき", "教派天気", "教派天気"),
    ] {
        let result = verifier.verify(&request(1, reading));
        assert_eq!(result.text(), text);
        assert_eq!(verifier.scorer().seen[read].draft, first_draft);
        read = verifier.scorer().seen.len();
    }

    // Locked text is the user's, and nothing makes it give way.
    let mut verifier = self::verifier(oracle());
    verifier.verify(&request(1, "てん"));
    let result = verifier.verify(&VerifyRequest {
        locked: "て".to_string(),
        ..request(1, "てんき")
    });
    assert_eq!(result.text(), "てんき");
}

#[test]
fn an_empty_reading_is_skipped() {
    let result = verify(OracleScorer::new(), "");
    assert_eq!(result.status, Status::Skipped);
    assert!(result.candidate.is_none());
    assert_eq!(result.text(), "");
    assert!(!result.changed());
}

/// A scorer that always fails the same way.
struct Broken(ScoreError);

impl Scorer for Broken {
    fn score(&mut self, _: &ScoreRequest) -> Result<Score, ScoreError> {
        Err(self.0.clone())
    }

    fn complete(&mut self, _: &CompleteRequest) -> Result<Completion, ScoreError> {
        Err(self.0.clone())
    }

    fn canceller(&self) -> Canceller {
        Canceller::new()
    }
}

#[test]
fn a_failing_model_leaves_the_draft() {
    for (error, status) in [
        (ScoreError::TooLong, Status::Skipped),
        (ScoreError::Cancelled, Status::Cancelled),
        (ScoreError::TimedOut, Status::TimedOut),
        (
            ScoreError::Backend("boom".to_string()),
            Status::Failed("boom".to_string()),
        ),
    ] {
        let mut verifier = Verifier::new(dictionary(), Broken(error), VerifyOptions::default());
        let result = verifier.verify(&request(1, "きょうは"));
        assert_eq!(result.status, status);
        assert_eq!(result.text(), "今日は");
        assert_eq!(result.confirmed, 0);
        assert_eq!(result.passes, 0);
    }
}

fn wait_for(lane: &Lane, revision: u64) -> Verified {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let result = lane.recv_timeout(left).expect("a result arrives in time");
        if result.is_current(revision) {
            return result;
        }
    }
}

#[test]
fn the_lane_answers_with_the_revision_it_was_asked() {
    let oracle = OracleScorer::new().with("きょうは", "教派");
    let lane = Lane::spawn(verifier(oracle)).unwrap();
    assert!(lane.try_recv().is_none());
    lane.submit(request(41, "きょうは"));
    let result = wait_for(&lane, 41);
    assert_eq!(result.text(), "教派");
    assert_eq!(result.reading, "きょうは");
    lane.submit(request(42, "きょう"));
    assert_eq!(wait_for(&lane, 42).text(), "今日");
}

#[test]
fn a_newer_request_interrupts_the_lane() {
    // Each forward pass "takes" a second unless it is cancelled. The first
    // request needs three of them, the last one a single pass.
    let oracle = OracleScorer::new()
        .with("きょうはいいてんき", "今日は良い転機")
        .with_delay(Duration::from_secs(1));
    let lane = Lane::spawn(verifier(oracle)).unwrap();
    let started = Instant::now();
    lane.submit(request(1, "きょうはいいてんき"));
    // Let the worker start on it, then supersede it twice.
    std::thread::sleep(Duration::from_millis(100));
    let submitting = Instant::now();
    lane.submit(request(2, "きょうh"));
    lane.submit(request(3, "きょう"));
    // Handing a request over never waits for the model.
    assert!(submitting.elapsed() < Duration::from_millis(500));

    // Only the newest request is answered, and the first was cut short
    // rather than finished: finishing it would take three seconds more.
    let result = lane.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(result.revision, 3);
    assert_eq!(result.text(), "今日");
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(lane.try_recv().is_none());
}

#[test]
fn dropping_the_lane_stops_a_running_request() {
    let oracle = OracleScorer::new().with_delay(Duration::from_secs(30));
    let lane = Lane::spawn(verifier(oracle)).unwrap();
    lane.submit(request(1, "きょう"));
    std::thread::sleep(Duration::from_millis(50));
    let started = Instant::now();
    drop(lane);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn resetting_the_lane_forgets_the_composition() {
    let mut oracle = OracleScorer::new();
    oracle.prefer("きょうは", ["教派"]);
    let lane = Lane::spawn(verifier(oracle)).unwrap();
    lane.submit(request(1, "きょうは"));
    assert_eq!(wait_for(&lane, 1).text(), "教派");
    // The next request starts from nothing that was confirmed.
    lane.reset();
    lane.submit(request(2, "きょうはいい"));
    assert_eq!(wait_for(&lane, 2).text(), "今日はいい");
}

/// A model that answers once and then runs out of time: what a scorer
/// does whose owner has set a deadline ([`Scorer::set_deadline`]).
struct OnceThenLate {
    inner: OracleScorer,
    calls: usize,
}

impl Scorer for OnceThenLate {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        self.calls += 1;
        if self.calls > 1 {
            return Err(ScoreError::TimedOut);
        }
        self.inner.score(request)
    }

    fn complete(&mut self, _: &CompleteRequest) -> Result<Completion, ScoreError> {
        Err(ScoreError::TimedOut)
    }

    fn canceller(&self) -> Canceller {
        Canceller::new()
    }
}

#[test]
fn a_pass_that_runs_out_of_time_keeps_what_the_earlier_ones_found() {
    let scorer = OnceThenLate {
        inner: OracleScorer::new().with("きょうはいいてんき", "今日は良い転機"),
        calls: 0,
    };
    let mut verifier = Verifier::new(dictionary(), scorer, VerifyOptions::default());
    let result = verifier.verify(&request(1, "きょうはいいてんき"));
    // The first pass asked for 良; the second never came back.
    assert_eq!(result.status, Status::LimitReached);
    assert_eq!(result.passes, 1);
    assert_eq!(result.text(), "今日は良い天気");
    assert_eq!(result.confirmed, "今日は良".len());
}

mod taught {
    //! The model against what the user taught.

    use std::sync::Arc;

    use tsubame_core::{Session, UserData, UserEntry};

    use super::*;

    fn learner() -> (Arc<UserData>, Session) {
        let user = UserData::new(dictionary());
        let session = Session::with_user_data(Arc::clone(&user));
        (user, session)
    }

    fn verify_on(session: &mut Session, options: VerifyOptions, reading: &str) -> Verified {
        let oracle = OracleScorer::new()
            .with("てんき", "天気")
            .with("きょうはいいてんき", "今日は良い天気");
        let mut verifier = Verifier::new(dictionary(), oracle, options);
        session.set_reading(reading);
        verifier.verify_on(session, &request(1, reading))
    }

    /// Without the rules: the model's word for it.
    fn unguarded() -> VerifyOptions {
        VerifyOptions {
            taught_margin: VerifyOptions::default().min_margin,
            refuse_corrected: false,
            ..VerifyOptions::default()
        }
    }

    #[test]
    fn the_loop_runs_on_a_lattice_with_the_users_data() {
        let (user, mut session) = learner();
        user.add_entry(UserEntry::new("てんき", "典気", "名詞").unwrap())
            .unwrap();
        // The verifier's own session does not have the word; the caller's
        // lattice does, and the loop can reach it there.
        let oracle = OracleScorer::new().with("てんき", "典気");
        let mut verifier = Verifier::new(dictionary(), oracle.clone(), unguarded());
        assert_eq!(verifier.verify(&request(1, "てんき")).text(), "天気");
        session.set_reading("てんき");
        let result = verifier.verify_on(&mut session, &request(2, "てんき"));
        assert_eq!(result.text(), "典気");
        assert_eq!(result.status, Status::Agreed);
    }

    /// The user chooses `text` for `reading` from the list twice: once
    /// over the dictionary lane's first choice, then over `model`'s word.
    fn choose_twice(
        user: &UserData,
        session: &mut Session,
        reading: &str,
        text: &str,
        model: &str,
    ) {
        session.set_reading(reading);
        session.commit_chosen(text, None);
        session.clear();
        assert_eq!(user.taught(reading, text), 0, "chosen once, it is not held");
        session.set_reading(reading);
        session.commit_chosen(text, Some(model));
        session.clear();
        assert!(user.taught(reading, text) < 0);
    }

    #[test]
    fn a_spelling_the_user_replaced_once_is_not_brought_back() {
        let (user, mut session) = learner();
        session.set_reading("てんき");
        session.commit_chosen("転機", None);
        session.clear();
        // Chosen once over 天気: the model may not bring 天気 back. 転機
        // itself holds against the model's other objections only once it
        // is chosen twice.
        assert!(user.taught("てんき", "天気") > 0);
        assert_eq!(user.taught("てんき", "転機"), 0);
        let result = verify_on(&mut session, VerifyOptions::default(), "てんき");
        assert_eq!((result.draft.as_str(), result.text()), ("転機", "転機"));
        assert_eq!(result.kept, 1);
        // A plain commit of it (accepted as shown) does not count.
        session.set_reading("てんき");
        session.commit_shown("転機", Some("転機"));
        session.clear();
        assert_eq!(user.taught("てんき", "転機"), 0);
    }

    #[test]
    fn a_spelling_the_user_chose_is_not_changed_back() {
        let (user, mut session) = learner();
        session.set_reading("てんき");
        assert_eq!(session.best().unwrap().text, "天気");
        choose_twice(&user, &mut session, "てんき", "転機", "天気");

        // The dictionary lane now writes 転機, and the model still wants
        // 天気. The user's choice stands.
        let result = verify_on(&mut session, VerifyOptions::default(), "てんき");
        assert_eq!(result.draft, "転機");
        assert_eq!(result.text(), "転機");
        assert_eq!(result.status, Status::Unresolved);
        assert_eq!(result.kept, 1);
        assert!(!result.changed());
        // Elsewhere in the same sentence the model is still followed.
        let result = verify_on(&mut session, VerifyOptions::default(), "きょうはいいてんき");
        assert_eq!(result.text(), "今日は良い転機");
        assert_eq!(result.kept, 1);

        // Each rule alone is enough here, and without both the model wins.
        let only_refuse = VerifyOptions {
            taught_margin: 1.0,
            ..VerifyOptions::default()
        };
        let result = verify_on(&mut session, only_refuse, "てんき");
        assert_eq!((result.text(), result.kept), ("転機", 1));
        let only_keep = VerifyOptions {
            refuse_corrected: false,
            ..VerifyOptions::default()
        };
        assert_eq!(verify_on(&mut session, only_keep, "てんき").text(), "転機");
        let result = verify_on(&mut session, unguarded(), "てんき");
        assert_eq!((result.text(), result.kept), ("天気", 0));

        // With learning switched off nothing learned is applied, by either
        // lane.
        user.set_learning(false);
        let result = verify_on(&mut session, VerifyOptions::default(), "てんき");
        assert_eq!((result.draft.as_str(), result.text()), ("天気", "天気"));
    }

    #[test]
    fn a_spelling_the_user_chose_is_not_doubted() {
        let (user, mut session) = learner();
        choose_twice(&user, &mut session, "てんき", "転機", "天気");
        // The model hesitates over the user's word: no mark on it.
        let scorer = Hesitant(vec![("転機", 0, "天", 0.9)]);
        let mut verifier = Verifier::new(dictionary(), scorer, VerifyOptions::default());
        session.set_reading("てんき");
        let result = verifier.verify_on(&mut session, &doubting("てんき"));
        assert_eq!(result.text(), "転機");
        assert!(result.doubts.is_empty(), "{:?}", result.doubts);
        // A word nobody taught is.
        let scorer = Hesitant(vec![("天気", 0, "転", 0.9)]);
        let mut verifier = Verifier::new(dictionary(), scorer, VerifyOptions::default());
        let result = verifier.verify(&doubting("てんき"));
        assert_eq!(result.text(), "天気");
        assert_eq!(result.doubts.len(), 1);
        assert_eq!(result.doubts[0].mark.alternative.as_deref(), Some("転機"));
        assert!(!result.doubts[0].spelling);
    }

    #[test]
    fn a_word_the_user_registered_is_not_changed() {
        let (user, mut session) = learner();
        user.add_entry(UserEntry::new("てんき", "典気", "名詞").unwrap())
            .unwrap();
        session.set_reading("てんき");
        // Whether the dictionary lane puts the user's word first is its
        // business; when it does, the model does not undo it.
        if session.best().unwrap().text == "典気" {
            let result = verify_on(&mut session, VerifyOptions::default(), "てんき");
            assert_eq!(result.text(), "典気");
            assert_eq!(result.kept, 1);
        }
    }

    #[test]
    fn a_word_kept_from_the_model_is_not_carried_to_the_next_key() {
        // The user's word for じ is 字. Typed as far as じし, the draft
        // reads it so, the model objects and is passed over. Once しょ is
        // typed, the dictionary writes the whole as one word: the
        // keystroke before must not hold it to 字.
        let (user, mut session) = learner();
        for (reading, word) in [("じ", "字"), ("じしょ", "辞書")] {
            user.add_entry(UserEntry::new(reading, word, "名詞").unwrap())
                .unwrap();
        }
        let mut oracle = OracleScorer::new();
        oracle.prefer("じし", ["辞し"]);
        oracle.prefer("じしょ", ["辞書"]);
        let typed = |options: VerifyOptions, session: &mut Session| {
            let mut verifier = Verifier::new(dictionary(), oracle.clone(), options);
            session.set_reading("じし");
            let first = verifier.verify_on(session, &request(1, "じし"));
            assert_eq!((first.text(), first.kept), ("字し", 1));
            let carried = verifier.carried_prefix("", "じしょ");
            session.set_reading("じしょ");
            let next = verifier.verify_on(session, &request(2, "じしょ"));
            (carried, next.text().to_string())
        };
        assert_eq!(
            typed(VerifyOptions::default(), &mut session),
            (String::new(), "辞書".to_string())
        );
        // Even when it is carried, it gives way to a word that ends in
        // what was not read yet.
        let carry_all = VerifyOptions {
            carry_stop: f32::INFINITY,
            ..VerifyOptions::default()
        };
        assert_eq!(
            typed(carry_all, &mut session),
            ("字".to_string(), "辞書".to_string())
        );
    }

    #[test]
    fn a_correction_of_the_models_change_is_remembered() {
        let (user, mut session) = learner();
        // The dictionary lane and the user agree on いい; the model shows
        // 良い, and the user chooses いい over it. Only a commit that says
        // what was shown can learn from that. Chosen once, the model may
        // not bring 良い back.
        let oracle = OracleScorer::new().with("いい", "良い");
        let mut verifier = Verifier::new(dictionary(), oracle, VerifyOptions::default());
        session.set_reading("いい");
        let shown = verifier.verify_on(&mut session, &request(1, "いい"));
        assert_eq!((shown.draft.as_str(), shown.text()), ("いい", "良い"));
        session.commit_chosen("いい", Some(shown.text()));
        session.clear();
        assert!(user.taught("いい", "良い") > 0);

        verifier.reset();
        session.set_reading("いい");
        let again = verifier.verify_on(&mut session, &request(2, "いい"));
        assert_eq!(again.text(), "いい");
        assert_eq!(again.kept, 1);
    }

    /// A lattice whose reading changes under the loop.
    struct Moving {
        session: Session,
        searches: usize,
    }

    impl crate::Lattice for Moving {
        fn dictionary(&self) -> Arc<tsubame_core::Dictionary> {
            crate::Lattice::dictionary(&self.session)
        }

        fn best(&mut self) -> Option<tsubame_core::Candidate> {
            self.session.best()
        }

        fn constrained(&mut self, prefix: &str) -> Option<tsubame_core::Candidate> {
            self.searches += 1;
            if self.is_stale() {
                return None;
            }
            self.session.constrained(prefix)
        }

        fn add_word(&mut self, _: usize, _: usize, _: &str, _: tsubame_core::Entry) -> bool {
            false
        }

        fn is_stale(&mut self) -> bool {
            self.searches >= 2
        }
    }

    #[test]
    fn a_lattice_that_has_moved_on_ends_the_request_and_keeps_nothing() {
        let oracle = OracleScorer::new().with("きょうはいいてんき", "今日は良い転機");
        let mut verifier = Verifier::new(dictionary(), oracle, VerifyOptions::default());
        let mut session = Session::new(dictionary());
        session.set_reading("きょうはいいてんき");
        let mut lattice = Moving {
            session,
            searches: 0,
        };
        let result = verifier.verify_on(&mut lattice, &request(1, "きょうはいいてんき"));
        assert_eq!(result.status, Status::Cancelled);
        // Nothing of the abandoned request is carried to the next.
        assert_eq!(verifier.carried_prefix("", "きょうはいいてんきが"), "");
    }
}

/// A model that objects to two places of one draft at once, as a real one
/// does (the oracle only ever names the first).
struct TwoObjections;

impl Scorer for TwoObjections {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        let mut score = Score::default();
        if request.draft == "今日はいい天気" {
            for (at, proposal) in [(0, "教"), ("今日は".len(), "良")] {
                score.disagreements.push(crate::scorer::Disagreement {
                    at,
                    proposal: proposal.to_string(),
                    margin: 10.0,
                });
            }
        }
        Ok(score)
    }

    fn complete(&mut self, _: &CompleteRequest) -> Result<Completion, ScoreError> {
        Ok(Completion::default())
    }

    fn canceller(&self) -> Canceller {
        Canceller::default()
    }
}

#[test]
fn locked_text_is_not_argued_with() {
    let verifier = || Verifier::new(dictionary(), TwoObjections, VerifyOptions::default());
    // Free to follow the model, the first objection is granted.
    let free = verifier().verify(&request(1, "きょうはいいてんき"));
    assert!(free.text().starts_with("教"), "{}", free.text());
    // The display has frozen 今日: the objection to it is passed over and
    // the one after it is followed.
    let result = verifier().verify(&VerifyRequest {
        locked: "今日".to_string(),
        ..request(1, "きょうはいいてんき")
    });
    assert_eq!(result.text(), "今日は良い天気");

    // Locked text no conversion starts with is ignored rather than failing
    // the request.
    let result = verifier().verify(&VerifyRequest {
        locked: "KYO".to_string(),
        ..request(2, "きょうはいいてんき")
    });
    assert!(result.text().starts_with("教"), "{}", result.text());
}

#[test]
fn locked_text_wins_over_what_was_carried() {
    let mut oracle = OracleScorer::new();
    oracle.prefer("きょうはいい", ["教派良い"]);
    oracle.prefer("きょうはいいてんき", ["教派良い転機"]);
    let mut verifier = verifier(oracle);
    verifier.verify(&request(1, "きょうはいい"));
    assert_eq!(verifier.carried_prefix("", "きょうはいいてんき"), "教派");
    // The user has decided 今日 meanwhile.
    let result = verifier.verify(&VerifyRequest {
        locked: "今日".to_string(),
        ..request(2, "きょうはいいてんき")
    });
    assert!(result.text().starts_with("今日"), "{}", result.text());
}

#[test]
fn no_further_pass_starts_that_is_expected_to_end_after_the_budget() {
    /// The oracle, with what the host's scorer would say from the passes
    /// before: each takes `expected`.
    struct Expecting(OracleScorer, Option<Duration>);
    impl Scorer for Expecting {
        fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
            self.0.score(request)
        }
        fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError> {
            self.0.complete(request)
        }
        fn canceller(&self) -> Canceller {
            self.0.canceller()
        }
        fn expected_pass(&self) -> Option<Duration> {
            self.1
        }
    }
    // Three passes are needed; they take no time at all here.
    let run = |expected: Option<Duration>| {
        let oracle = OracleScorer::new().with("きょうはいいてんき", "今日は良い転機");
        let mut verifier = Verifier::new(
            dictionary(),
            Expecting(oracle, expected),
            VerifyOptions {
                time_budget: Some(Duration::from_millis(300)),
                ..VerifyOptions::default()
            },
        );
        verifier.verify(&request(1, "きょうはいいてんき"))
    };
    assert_eq!(run(None).status, Status::Agreed);
    assert_eq!(run(Some(Duration::from_millis(100))).status, Status::Agreed);
    // A pass that would take longer than the budget is not started after
    // the first, which always runs: what it found is the result.
    let result = run(Some(Duration::from_millis(400)));
    assert_eq!(result.text(), "今日は良い天気");
    assert_eq!((result.passes, result.status), (1, Status::LimitReached));
}

#[test]
fn a_request_can_bring_its_own_time_budget_on_the_verifiers_clock() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    // A clock that moves 50 ms every time it is read: no real time passes.
    let ticks = Arc::new(AtomicU64::new(0));
    let clock = {
        let ticks = Arc::clone(&ticks);
        crate::Clock::new(move || Duration::from_millis(50 * ticks.fetch_add(1, Ordering::Relaxed)))
    };
    let oracle = OracleScorer::new().with("きょうはいいてんき", "今日は良い転機");
    let mut verifier = verifier(oracle).with_clock(clock);
    // Three passes are needed; 75 ms allow the first and no third.
    let result = verifier.verify(&VerifyRequest {
        time_budget: Some(Duration::from_millis(75)),
        ..request(1, "きょうはいいてんき")
    });
    assert_eq!(result.status, Status::LimitReached);
    assert!(result.passes < 3, "{}", result.passes);
    // Without a budget the same verifier finishes.
    verifier.reset();
    let result = verifier.verify(&request(2, "きょうはいいてんき"));
    assert_eq!(result.status, Status::Agreed);
}

/// The oracle, whose calls after the first `in_time` run into the deadline,
/// until it is given a later one.
struct Hurried {
    oracle: OracleScorer,
    in_time: usize,
    extended: bool,
}

impl Hurried {
    fn call(&mut self) -> Result<(), ScoreError> {
        if self.extended {
            return Ok(());
        }
        self.in_time = self.in_time.checked_sub(1).ok_or(ScoreError::TimedOut)?;
        Ok(())
    }
}

impl Scorer for Hurried {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        self.call()?;
        self.oracle.score(request)
    }
    fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError> {
        self.call()?;
        self.oracle.complete(request)
    }
    fn canceller(&self) -> Canceller {
        self.oracle.canceller()
    }
    fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.extended = deadline.is_some();
    }
}

#[test]
fn a_verification_given_more_time_ends_as_if_it_had_had_it_from_the_start() {
    // Corrections, a word that is admitted (the model is asked how it goes
    // on), and a dead end that takes a step back.
    let cases = [
        ("きょうはいいてんき", "今日は良い転機"),
        ("よがけ", "夜駆け"),
        ("よんじゅうごねん", "45年"),
    ];
    for (reading, wanted) in cases {
        let whole = verify(OracleScorer::new().with(reading, wanted), reading);
        // The deadline ends every one of its calls in turn.
        for in_time in 0.. {
            let hurried = || Hurried {
                oracle: OracleScorer::new().with(reading, wanted),
                in_time,
                extended: false,
            };
            let run = |more: Option<MoreTime>| {
                let mut verifier = Verifier::new(dictionary(), hurried(), VerifyOptions::default());
                let mut session = tsubame_core::Session::new(dictionary());
                session.set_reading(reading);
                let mut asked = Vec::new();
                let request = request(1, reading);
                let result =
                    verifier.verify_on_or_ask(&mut session, &request, |_, so_far: &Verified| {
                        asked.push(so_far.clone());
                        more
                    });
                (result, asked)
            };
            let what = format!("{reading}, {in_time} calls in time");
            let (refused, asked) = run(None);
            if asked.is_empty() {
                assert_eq!(refused, whole, "{what}");
                assert!(in_time > 1, "{what}");
                break;
            }
            // Without more time: the result as it was then.
            assert_eq!(asked, std::slice::from_ref(&refused), "{what}");
            let status = match in_time {
                0 => Status::TimedOut,
                _ => Status::LimitReached,
            };
            assert_eq!(refused.status, status, "{what}");
            // With it: what it would have been.
            let (result, asked) = run(Some(MoreTime {
                budget: Duration::from_secs(60),
                deadline: Some(Instant::now() + Duration::from_secs(60)),
            }));
            assert_eq!(result, whole, "{what}");
            assert_eq!(asked, [refused], "{what}");
        }
    }
}

#[test]
fn more_time_is_asked_for_when_the_budget_is_spent_and_only_once() {
    let run = |more: Duration| {
        let oracle = OracleScorer::new().with("きょうはいいてんき", "今日は良い転機");
        let mut verifier = verifier(oracle);
        verifier.options_mut().time_budget = Some(Duration::ZERO);
        let mut session = tsubame_core::Session::new(dictionary());
        session.set_reading("きょうはいいてんき");
        let mut asked = Vec::new();
        let result = verifier.verify_on_or_ask(
            &mut session,
            &request(1, "きょうはいいてんき"),
            |_, so_far: &Verified| {
                asked.push((so_far.text().to_string(), so_far.status.clone()));
                Some(MoreTime {
                    budget: more,
                    deadline: None,
                })
            },
        );
        assert_eq!(
            asked,
            [("今日は良い天気".to_string(), Status::LimitReached)]
        );
        (result.text().to_string(), result.passes, result.status)
    };
    let whole = ("今日は良い転機".to_string(), 3, Status::Agreed);
    assert_eq!(run(Duration::from_secs(60)), whole);
    // Spent as well: no pass is started, and nobody is asked again.
    let first = ("今日は良い天気".to_string(), 1, Status::LimitReached);
    assert_eq!(run(Duration::ZERO), first);
}

/// Verifies `requests` one after the other, as a composition that is typed
/// on, and then the last one again, afresh.
fn typed_on(
    verifier: &mut Verifier<OracleScorer>,
    requests: &[VerifyRequest],
    afresh: &VerifyRequest,
) -> (Verified, Verified) {
    let mut session = tsubame_core::Session::new(dictionary());
    let mut last = None;
    for request in requests {
        session.set_reading(&request.reading);
        last = Some(verifier.verify_on(&mut session, request));
    }
    let mut session = tsubame_core::Session::new(dictionary());
    session.set_reading(&afresh.reading);
    let again = verifier.verify_afresh_on(&mut session, afresh);
    (last.expect("a request"), again)
}

#[test]
fn a_reading_verified_afresh_comes_out_as_it_would_alone() {
    let whole = "きょうはいいてんき";
    let cases = [
        // No opinion about the whole: what the beginning led to stays.
        ("きょうはいい", "教派いい", None, true),
        // One about it, too: the two ways there meet.
        ("きょうはいい", "教派いい", Some("今日は良い転機"), true),
        // The beginning is as the dictionary has it: nothing to undo.
        ("きょうはいい", "今日はいい", Some("今日は良い転機"), false),
    ];
    for (beginning, text, wanted, carried) in cases {
        let oracle = || {
            let oracle = OracleScorer::new().with(beginning, text);
            match wanted {
                Some(wanted) => oracle.with(whole, wanted),
                None => oracle,
            }
        };
        let alone = verify(oracle(), whole);
        assert!(!alone.carried);
        let mut verifier = verifier(oracle());
        let requests = [request(1, beginning), request(1, whole)];
        let (typed, mut afresh) = typed_on(&mut verifier, &requests, &requests[1]);
        let what = format!("{text}, {wanted:?}");
        assert_eq!(typed.carried, carried, "{what}");
        assert_eq!(typed.text() != alone.text(), wanted.is_none(), "{what}");
        afresh.usage = alone.usage;
        assert_eq!(afresh, alone, "{what}");
        // The model read every draft once.
        let seen = &verifier.scorer().seen;
        let mut drafts: Vec<_> = seen.iter().map(|r| (&r.reading, &r.draft)).collect();
        drafts.sort();
        drafts.dedup();
        assert_eq!(drafts.len(), seen.len(), "{what}: {seen:?}");
        // The next key starts from the result.
        assert_eq!(
            verifier.carried_prefix("", "きょうはいいてんきが"),
            verifier_after(oracle(), whole).carried_prefix("", "きょうはいいてんきが"),
            "{what}"
        );
    }
}

fn verifier_after(oracle: OracleScorer, reading: &str) -> Verifier<OracleScorer> {
    let mut verifier = verifier(oracle);
    verifier.verify(&request(1, reading));
    verifier
}

/// The next key interrupts a verification that was given more time: it
/// starts from what there was when the time was used up, as if there had
/// been no more.
#[test]
fn more_time_that_is_interrupted_loses_nothing() {
    let wanted = "教派良い転機";
    let next = "きょうはいいてんきが";
    let carried = |more: Option<MoreTime>| {
        let hurried = Hurried {
            oracle: OracleScorer::new().with("きょうはいいてんき", wanted),
            in_time: 2,
            extended: false,
        };
        let mut verifier = Verifier::new(dictionary(), hurried, VerifyOptions::default());
        let mut session = tsubame_core::Session::new(dictionary());
        session.set_reading("きょうはいいてんき");
        let request = request(1, "きょうはいいてんき");
        let canceller = verifier.scorer().canceller();
        let result = verifier.verify_on_or_ask(&mut session, &request, |_, _| {
            if more.is_some() {
                canceller.cancel();
            }
            more
        });
        (result.status, verifier.carried_prefix("", next))
    };
    let (status, without) = carried(None);
    assert_eq!(status, Status::LimitReached);
    assert_eq!(without, "教派");
    let (status, with) = carried(Some(MoreTime {
        budget: Duration::from_secs(60),
        deadline: Some(Instant::now() + Duration::from_secs(60)),
    }));
    assert_eq!(status, Status::Cancelled);
    assert_eq!(with, without);
}

#[test]
fn a_verification_afresh_that_is_not_done_leaves_what_is_carried() {
    let oracle = OracleScorer::new()
        .with("きょうはいい", "教派いい")
        .with("きょうはいいてんき", "教派いい転機");
    let mut verifier = verifier(oracle);
    let requests = [request(1, "きょうはいい"), request(1, "きょうはいいてんき")];
    // Time for one pass, where the dictionary's draft needs three.
    let hurried = VerifyRequest {
        time_budget: Some(Duration::ZERO),
        ..requests[1].clone()
    };
    let (typed, afresh) = typed_on(&mut verifier, &requests, &hurried);
    assert_eq!(typed.text(), "教派いい転機");
    assert_eq!(typed.status, Status::Agreed);
    assert_eq!(afresh.status, Status::LimitReached);
    assert_eq!(
        verifier.carried_prefix("", "きょうはいいてんきが"),
        "教派いい"
    );
}

#[test]
fn the_dead_end_rule_can_be_switched_off() {
    let oracle = OracleScorer::new().with("よんじゅうごねん", "45年");
    let mut verifier = Verifier::new(
        dictionary(),
        oracle,
        VerifyOptions {
            admission: Admission::OFF,
            rollback: false,
            ..VerifyOptions::default()
        },
    );
    // What the rule exists to prevent: the model is followed for one
    // character and cannot be followed further.
    assert_eq!(
        verifier.verify(&request(1, "よんじゅうごねん")).text(),
        "4十五年"
    );
}

#[test]
fn a_result_is_handed_to_the_display_policy_as_it_is() {
    let agreed = verify(
        OracleScorer::new().with("きょうはいいてんき", "今日は良い転機"),
        "きょうはいいてんき",
    );
    let verification = agreed.verification().unwrap();
    assert_eq!(verification.revision, 1);
    assert_eq!(verification.reading, "きょうはいいてんき");
    assert!(verification.complete);
    assert_eq!(verification.confirmed, "今日は良い転機".len());
    let text: String = verification
        .words
        .iter()
        .map(|w| w.surface.as_str())
        .collect();
    assert_eq!(text, "今日は良い転機");

    // Out of passes: not complete, confirmed as far as the model read.
    let mut limited = Verifier::new(
        dictionary(),
        OracleScorer::new().with("きょうはいいてんき", "今日は良い転機"),
        VerifyOptions {
            inference_limit: 1,
            ..VerifyOptions::default()
        },
    );
    let partial = limited.verify(&request(1, "きょうはいいてんき"));
    let verification = partial.verification().unwrap();
    assert!(!verification.complete);
    assert_eq!(verification.confirmed, "今日は良".len());

    // A model that failed has nothing to say to the display.
    let mut broken = Verifier::new(
        dictionary(),
        Broken(ScoreError::Backend("no".to_string())),
        VerifyOptions::default(),
    );
    assert!(
        broken
            .verify(&request(1, "きょうは"))
            .verification()
            .is_none()
    );
}

#[test]
fn admitted_words_can_be_given_to_the_session_that_displays_them() {
    let result = verify(OracleScorer::new().with("よがけ", "夜駆け"), "よがけ");
    assert_eq!(result.text(), "夜駆け");
    assert!(!result.admitted.is_empty());
    let mut session = tsubame_core::Session::new(dictionary());
    session.set_reading("よがけ");
    assert!(session.candidates_with_prefix("夜駆", 1).is_empty());
    assert_eq!(result.admit_into(&mut session), result.admitted.len());
    // The display policy can now ask for drafts that keep to the result.
    let best = session.candidates_with_prefix("夜駆", 1);
    assert_eq!(best.first().map(|c| c.text.as_str()), Some("夜駆け"));

    // A number needs none of this: the core's own search finds the digits
    // that a reading spells, in the verifier's session and in any other.
    let result = verify(
        OracleScorer::new().with("よんじゅうごねん", "45年"),
        "よんじゅうごねん",
    );
    assert_eq!(result.text(), "45年");
    assert!(result.admitted.is_empty());
    let mut session = tsubame_core::Session::new(dictionary());
    session.set_reading("よんじゅうごねん");
    let best = session.candidates_with_prefix("45", 1);
    assert_eq!(best.first().map(|c| c.text.as_str()), Some("45年"));
}

/// A model that wants a number to begin with `4` and, shown `45`, would
/// have written another digit after it, by a margin too small to act on
/// anywhere else.
struct AnotherNumber {
    second_thoughts: bool,
}

impl Scorer for AnotherNumber {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        let mut score = Score::default();
        let objection = if !request.draft.starts_with('4') {
            Some((0, "4", 10.0))
        } else if self.second_thoughts && request.draft.starts_with("45") {
            Some((1, "6", 0.1))
        } else {
            None
        };
        if let Some((at, proposal, margin)) = objection {
            score.disagreements.push(crate::scorer::Disagreement {
                at,
                proposal: proposal.to_string(),
                margin,
            });
        }
        Ok(score)
    }

    fn complete(&mut self, _: &CompleteRequest) -> Result<Completion, ScoreError> {
        Ok(Completion::default())
    }

    fn canceller(&self) -> Canceller {
        Canceller::default()
    }
}

#[test]
fn a_number_the_model_only_began_is_kept_only_if_it_agrees_with_all_of_it() {
    let verify = |second_thoughts| {
        Verifier::new(
            dictionary(),
            AnotherNumber { second_thoughts },
            VerifyOptions::default(),
        )
        .verify(&request(1, "よんじゅうごねん"))
    };
    // The model asked for `4`; the reading spells 45, and the model reads
    // the `5` without objection.
    let agreed = verify(false);
    assert_eq!(agreed.text(), "45年");
    assert_eq!(agreed.status, Status::Agreed);
    // The model asked for `4` and had another number in mind (`46`). The
    // reading does not spell that one, so the draft it started from stays:
    // `45` was the search's guess at what the model meant, not the model's.
    let refused = verify(true);
    assert_eq!(refused.text(), refused.draft);
    assert!(!refused.text().contains('4'), "{}", refused.text());
    assert_eq!(refused.status, Status::Unresolved);
}

/// A model that wants a digit in the middle of a word of the draft.
struct DigitInAWord;

impl Scorer for DigitInAWord {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        let mut score = Score::default();
        for (draft, at) in [("夜市", "夜".len()), ("税込み1", "税込".len())] {
            if request.draft == draft {
                score.disagreements.push(crate::scorer::Disagreement {
                    at,
                    proposal: "1".to_string(),
                    margin: 10.0,
                });
            }
        }
        Ok(score)
    }

    fn complete(&mut self, _: &CompleteRequest) -> Result<Completion, ScoreError> {
        Ok(Completion::default())
    }

    fn canceller(&self) -> Canceller {
        Canceller::default()
    }
}

/// The engine host verifies on a lattice of its own making
/// ([`Verifier::verify_on`]). The digits come from that session's search and
/// the guards are the loop's, so nothing about numbers depends on whose
/// lattice it is.
#[test]
fn numbers_and_their_guards_are_the_same_on_a_callers_lattice() {
    fn on_a_session<S: Scorer>(scorer: S, reading: &str) -> Verified {
        let user = tsubame_core::UserData::new(dictionary());
        let mut session = tsubame_core::Session::with_user_data(user);
        session.set_reading(reading);
        Verifier::new(dictionary(), scorer, VerifyOptions::default())
            .verify_on(&mut session, &request(1, reading))
    }
    let second_thoughts = false;
    let agreed = on_a_session(AnotherNumber { second_thoughts }, "よんじゅうごねん");
    assert_eq!((agreed.text(), &agreed.status), ("45年", &Status::Agreed));
    assert!(agreed.admitted.is_empty());
    let second_thoughts = true;
    let refused = on_a_session(AnotherNumber { second_thoughts }, "よんじゅうごねん");
    assert_eq!(refused.text(), refused.draft);
    assert_eq!(refused.status, Status::Unresolved);

    let cut = on_a_session(DigitInAWord, "よいち");
    assert_eq!((cut.text(), &cut.status), ("夜市", &Status::Unresolved));
    let typed = on_a_session(DigitInAWord, "ぜいこみ1");
    assert_eq!((typed.text(), &typed.status), ("税込1", &Status::Agreed));
}

#[test]
fn a_number_is_not_cut_out_of_a_word_of_the_draft() {
    // `いち` inside `よいち` spells one, and the search could write `夜1`
    // if asked to. A number the reading spells is accepted only where a
    // word of the draft begins.
    let mut session = tsubame_core::Session::new(dictionary());
    session.set_reading("よいち");
    let forced = session.candidates_with_prefix("夜1", 1);
    assert_eq!(forced.first().map(|c| c.text.as_str()), Some("夜1"));

    let mut verifier = Verifier::new(dictionary(), DigitInAWord, VerifyOptions::default());
    let result = verifier.verify(&request(1, "よいち"));
    assert_eq!(result.draft, "夜市");
    assert_eq!(result.text(), "夜市");
    assert_eq!(result.status, Status::Unresolved);

    // A digit that was typed is not such a number: the model's `1` after
    // `税込` chooses between two dictionary words for `ぜいこみ`.
    let result = verifier.verify(&request(2, "ぜいこみ1"));
    assert_eq!(result.draft, "税込み1");
    assert_eq!(result.text(), "税込1");
    assert_eq!(result.status, Status::Agreed);
}

#[test]
fn a_queued_request_waits_for_the_one_that_is_running() {
    // Each pass takes 300 ms. With `queue` the first request is finished
    // and answered; of the two that came meanwhile only the newer is run.
    let oracle = OracleScorer::new().with_delay(Duration::from_millis(300));
    let lane = Lane::spawn(verifier(oracle)).unwrap();
    lane.queue(request(1, "きょうは"));
    std::thread::sleep(Duration::from_millis(100));
    lane.queue(request(2, "きょうはい"));
    lane.queue(request(3, "きょうはいい"));
    let first = lane.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!((first.revision, first.status), (1, Status::Agreed));
    let second = lane.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(second.revision, 3);
    assert!(lane.try_recv().is_none());
}

/// A model that hesitates: for the drafts it knows it would have written
/// something else at some places, each by the margin given, and agrees
/// otherwise.
#[derive(Default)]
struct Hesitant(Vec<(&'static str, usize, &'static str, f32)>);

impl Scorer for Hesitant {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        let mut score = Score::default();
        for &(draft, at, proposal, margin) in &self.0 {
            if request.draft == draft {
                score.disagreements.push(crate::scorer::Disagreement {
                    at,
                    proposal: proposal.to_string(),
                    margin,
                });
            }
        }
        Ok(score)
    }

    fn complete(&mut self, _: &CompleteRequest) -> Result<Completion, ScoreError> {
        Ok(Completion::default())
    }

    fn canceller(&self) -> Canceller {
        Canceller::default()
    }
}

fn doubting(reading: &str) -> VerifyRequest {
    VerifyRequest {
        doubts: true,
        ..request(1, reading)
    }
}

#[test]
fn a_near_tie_is_reported_as_a_doubt_and_changes_nothing() {
    const DRAFT: &str = "今日はいい天気";
    let at = "今日は".len();
    let verify = |margin: f32, request: &VerifyRequest| {
        let scorer = Hesitant(vec![(DRAFT, at, "良", margin)]);
        Verifier::new(dictionary(), scorer, VerifyOptions::default()).verify(request)
    };
    let result = verify(0.8, &doubting("きょうはいいてんき"));
    assert_eq!(result.text(), DRAFT);
    assert_eq!(result.status, Status::Agreed);
    let [doubt] = &result.doubts[..] else {
        panic!("{:?}", result.doubts);
    };
    assert_eq!((doubt.at, doubt.proposal.as_str()), (at, "良"));
    assert_eq!(doubt.kind, crate::DoubtKind::NearTie);
    // いい against 良い: the same word, once in kana.
    assert!(doubt.spelling);
    assert_eq!(doubt.mark.words, 2..3);
    assert_eq!(doubt.mark.alternative.as_deref(), Some("良い"));
    let verification = result.verification().unwrap();
    assert_eq!(verification.doubts, std::slice::from_ref(&doubt.mark));

    // Weaker than the threshold, or not asked for: nothing.
    assert!(
        verify(0.3, &doubting("きょうはいいてんき"))
            .doubts
            .is_empty()
    );
    let result = verify(0.8, &request(1, "きょうはいいてんき"));
    assert!(result.doubts.is_empty());
    assert!(result.verification().unwrap().doubts.is_empty());

    // Spellings can be left out.
    let scorer = Hesitant(vec![(DRAFT, at, "良", 0.8)]);
    let options = VerifyOptions {
        doubts: crate::DoubtOptions {
            spelling: false,
            ..crate::DoubtOptions::default()
        },
        ..VerifyOptions::default()
    };
    let result =
        Verifier::new(dictionary(), scorer, options).verify(&doubting("きょうはいいてんき"));
    assert!(result.doubts.is_empty(), "{:?}", result.doubts);
}

#[test]
fn what_is_locked_or_followed_is_not_doubted() {
    const DRAFT: &str = "今日はいい天気";
    let at = "今日は".len();
    // A near-tie inside the locked text is passed over; one after it is
    // reported.
    let scorer = Hesitant(vec![(DRAFT, 0, "教", 0.9), (DRAFT, at, "良", 0.8)]);
    let mut verifier = Verifier::new(dictionary(), scorer, VerifyOptions::default());
    let result = verifier.verify(&VerifyRequest {
        locked: "今日".to_string(),
        ..doubting("きょうはいいてんき")
    });
    let places: Vec<usize> = result.doubts.iter().map(|doubt| doubt.at).collect();
    assert_eq!(places, [at]);

    // An objection the loop followed is no doubt: the result already says
    // what the model wanted.
    let oracle = OracleScorer::new().with("きょうはいいてんき", "今日は良い天気");
    let mut verifier = Verifier::new(dictionary(), oracle, VerifyOptions::default());
    let result = verifier.verify(&doubting("きょうはいいてんき"));
    assert_eq!(result.text(), "今日は良い天気");
    assert!(result.doubts.is_empty(), "{:?}", result.doubts);
}

#[test]
fn an_objection_the_lattice_cannot_follow_is_a_doubt_only_when_asked() {
    // The model wants ゑ, which the lattice cannot write here.
    const DRAFT: &str = "今日はいい天気";
    let scorer = || Hesitant(vec![(DRAFT, 0, "ゑ", 5.0)]);
    let result = Verifier::new(dictionary(), scorer(), VerifyOptions::default())
        .verify(&doubting("きょうはいいてんき"));
    assert_eq!(result.text(), DRAFT);
    assert_eq!(result.status, Status::Unresolved);
    assert!(result.doubts.is_empty());
    let options = VerifyOptions {
        doubts: crate::DoubtOptions::ALL,
        ..VerifyOptions::default()
    };
    let result =
        Verifier::new(dictionary(), scorer(), options).verify(&doubting("きょうはいいてんき"));
    let [doubt] = &result.doubts[..] else {
        panic!("{:?}", result.doubts);
    };
    assert_eq!(doubt.kind, crate::DoubtKind::Unresolved);
    assert_eq!(doubt.mark.words, 0..1);
    assert_eq!(doubt.mark.alternative, None);
}

#[test]
fn what_the_model_changed_is_reported_word_by_word() {
    let words = |result: &Verified| -> Vec<String> {
        let candidate = result.candidate.as_ref().unwrap();
        result
            .changes
            .iter()
            .map(|range| {
                candidate.segments[range.clone()]
                    .iter()
                    .map(|segment| segment.surface.as_str())
                    .collect()
            })
            .collect()
    };
    // The dictionary writes 今日はいい天気; the model 今日は良い転機.
    let oracle = || OracleScorer::new().with("きょうはいいてんき", "今日は良い転機");
    let result = verify(oracle(), "きょうはいいてんき");
    assert_eq!(result.text(), "今日は良い転機");
    assert_eq!(words(&result), ["良い", "転機"]);
    let verification = result.verification().unwrap();
    assert_eq!(verification.changes, &result.changes[..]);

    // Agreement changes nothing.
    let result = verify(
        OracleScorer::new().with("きょうはいいてんき", "今日はいい天気"),
        "きょうはいいてんき",
    );
    assert!(result.changes.is_empty(), "{:?}", result.changes);

    // Only what the model has read: out of passes after the first
    // correction, 良い is written but not read yet. The next request
    // carries on from there, and 良い, which it started from, is still the
    // model's change; 転機 is not read to its end yet.
    let mut verifier = Verifier::new(
        dictionary(),
        oracle(),
        VerifyOptions {
            inference_limit: 1,
            ..VerifyOptions::default()
        },
    );
    let result = verifier.verify(&request(1, "きょうはいいてんき"));
    assert_eq!(result.text(), "今日は良い天気");
    assert!(result.changes.is_empty(), "{:?}", result.changes);
    let result = verifier.verify(&request(2, "きょうはいいてんき"));
    assert_eq!(result.text(), "今日は良い転機");
    assert_eq!(words(&result), ["良い"]);

    // Locked text is not reported, and what follows it is compared with
    // the dictionary's conversion under it.
    let result = self::verifier(oracle()).verify(&VerifyRequest {
        locked: "今日は良い".to_string(),
        ..request(1, "きょうはいいてんき")
    });
    assert_eq!(result.text(), "今日は良い転機");
    assert_eq!(words(&result), ["転機"]);
}

mod names {
    //! The model against the proper nouns of the dictionary.

    use std::sync::Arc;

    use tsubame_core::{Session, UserData, UserEntry};

    use super::*;
    use crate::verify::{Name, dictionary_name};

    const READING: &str = "ぽんとちょう";
    const NAME: &str = "先斗町";

    /// A model that reads `先斗町` as `ポンと…` by `margin`, and is happy
    /// with `ポンと町`.
    fn doubter(margin: f32) -> Hesitant {
        Hesitant(vec![(NAME, 0, "ポ", margin)])
    }

    fn options(proper_margin: f32) -> VerifyOptions {
        VerifyOptions {
            proper_margin,
            ..VerifyOptions::default()
        }
    }

    #[test]
    fn a_name_of_the_dictionary_needs_a_surer_objection() {
        let verify = |margin: f32, options: VerifyOptions| {
            Verifier::new(dictionary(), doubter(margin), options).verify(&request(1, READING))
        };
        // Below the margin for names: the dictionary's name stands.
        let result = verify(2.0, options(3.0));
        assert_eq!((result.draft.as_str(), result.text()), (NAME, NAME));
        assert_eq!(result.status, Status::Unresolved);
        assert_eq!((result.names_kept, result.kept), (1, 0));
        assert!(!result.changed());
        // Above it, or with no margin of its own, the model is followed.
        let result = verify(4.0, options(3.0));
        assert_eq!((result.text(), result.names_kept), ("ポンと町", 0));
        let off = VerifyOptions::default().min_margin;
        assert_eq!(verify(2.0, options(off)).text(), "ポンと町");
        // A near-tie is a near-tie, name or not.
        let result = verify(0.5, options(3.0));
        assert_eq!((result.text(), result.names_kept), (NAME, 0));
        assert_eq!(result.status, Status::Agreed);
        // Never changed.
        let result = verify(100.0, options(f32::INFINITY));
        assert_eq!((result.text(), result.names_kept), (NAME, 1));
    }

    #[test]
    fn a_spelling_that_is_also_a_common_word_is_not_a_name() {
        // 団 is in the dictionary as a name and as a common noun.
        let scorer = Hesitant(vec![("団", 0, "段", 2.0)]);
        let result = Verifier::new(dictionary(), scorer, options(3.0)).verify(&request(1, "だん"));
        assert_eq!((result.draft.as_str(), result.text()), ("団", "段"));
        assert_eq!(result.names_kept, 0);
    }

    #[test]
    fn a_name_is_not_carried_past_the_objection() {
        // Kept from the model, the name is not carried to the next key
        // either, like a word the user taught.
        let mut verifier = Verifier::new(dictionary(), doubter(2.0), options(3.0));
        assert_eq!(verifier.verify(&request(1, READING)).text(), NAME);
        assert_eq!(verifier.carried_prefix("", "ぽんとちょうだ"), "");
    }

    #[test]
    fn what_the_user_taught_about_a_name_follows_its_own_rules() {
        let user = UserData::new(dictionary());
        let mut session = Session::with_user_data(Arc::clone(&user));
        let verify_on = |session: &mut Session, options: VerifyOptions| {
            let mut verifier = Verifier::new(dictionary(), doubter(2.0), options);
            session.set_reading(READING);
            verifier.verify_on(session, &request(1, READING))
        };
        // Nothing taught: kept as a name.
        let result = verify_on(&mut session, options(3.0));
        assert_eq!((result.text(), result.names_kept), (NAME, 1));

        // Registered by the user: the user's word, kept whatever the
        // margin for names says.
        user.add_entry(UserEntry::new(READING, NAME, "名詞").unwrap())
            .unwrap();
        let off = VerifyOptions::default().min_margin;
        let result = verify_on(&mut session, options(off));
        assert_eq!(
            (result.text(), result.kept, result.names_kept),
            (NAME, 1, 0)
        );
        assert_eq!(user.remove_entry(READING, NAME), 1);

        // Corrected away from: not a name to keep from the model (and the
        // dictionary lane no longer writes it first).
        let word = tsubame_core::Segment {
            reading: READING.to_string(),
            surface: NAME.to_string(),
            known: true,
        };
        assert_eq!(dictionary_name(&mut session, &word), Some(Name::Thing));
        session.set_reading(READING);
        session.commit_chosen("ポンと町", None);
        session.clear();
        assert!(user.taught(READING, NAME) > 0);
        assert_eq!(dictionary_name(&mut session, &word), None);
        let result = verify_on(&mut session, options(f32::INFINITY));
        assert_eq!((result.text(), result.names_kept), ("ポンと町", 0));
    }

    fn word(reading: &str, surface: &str) -> tsubame_core::Segment {
        tsubame_core::Segment {
            reading: reading.to_string(),
            surface: surface.to_string(),
            known: true,
        }
    }

    #[test]
    fn only_a_word_of_the_dictionary_can_be_a_name() {
        let mut session = Session::new(dictionary());
        let mut name = |reading, surface| dictionary_name(&mut session, &word(reading, surface));
        assert_eq!(name(READING, NAME), Some(Name::Thing));
        assert_eq!(name("せんとちょう", NAME), None);
        assert_eq!(name(READING, "ポンと町"), None);
        assert_eq!(name("だん", "団"), None);
        assert_eq!(name("ちょう", "町"), None);
        // A place that is also a family name; a family name that is also
        // a place; a place that is also a number with a counter.
        assert_eq!(name("かもがわ", "鴨川"), Some(Name::Thing));
        assert_eq!(name("ひが", "比嘉"), None);
        assert_eq!(name("ひゃくまんべん", "百万遍"), None);
        // A number, whatever the dictionary says.
        assert_eq!(name("じゅうろく", "十六"), None);
        // A word that is not known is no name, however it is written.
        let unknown = tsubame_core::Segment {
            known: false,
            ..word(READING, NAME)
        };
        assert_eq!(dictionary_name(&mut session, &unknown), None);
    }

    #[test]
    fn a_full_name_is_known_by_its_class_and_length() {
        let mut session = Session::new(dictionary());
        let mut name = |reading, surface| dictionary_name(&mut session, &word(reading, surface));
        // In the class of whole personal names, and in that of family
        // names, where Mozc has most of its full names.
        assert_eq!(name(FULL_READING, FULL_NAME), Some(Name::Person));
        assert_eq!(name("かさざきとばり", "傘崎とばり"), Some(Name::Person));
        // A family name alone, short or long, and a given name alone.
        assert_eq!(name("まめぬま", "豆沼"), None);
        assert_eq!(name("ささくれだに", "笹暮谷"), None);
        assert_eq!(name("なるたろう", "成太郎"), None);
        assert_eq!(name("つむぎのすけ", "つむぎ乃介"), None);
        // Four kana; and a name that is an ordinary word too.
        assert_eq!(name("くつのあ", "沓野亜"), None);
        assert_eq!(name("よながどり", "夜長鳥"), None);
    }

    /// Two people who do not exist: the dictionary has the first with
    /// `鳴太郎`, and the more usual `成太郎` as a given name.
    const FULL_READING: &str = "まめぬまなるたろう";
    const FULL_NAME: &str = "豆沼鳴太郎";
    const REWRITTEN: &str = "豆沼成太郎";

    /// A model that, wherever a draft has the first text, would have
    /// written the second at its start, by the margin.
    struct Rewriting(Vec<(&'static str, &'static str, f32)>);

    impl Scorer for Rewriting {
        fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
            let mut score = Score::default();
            for &(text, proposal, margin) in &self.0 {
                for (at, _) in request.draft.match_indices(text) {
                    score.disagreements.push(crate::scorer::Disagreement {
                        at,
                        proposal: proposal.to_string(),
                        margin,
                    });
                }
            }
            score.disagreements.sort_by_key(|d| d.at);
            Ok(score)
        }

        fn complete(&mut self, _: &CompleteRequest) -> Result<Completion, ScoreError> {
            Ok(Completion::default())
        }

        fn canceller(&self) -> Canceller {
            Canceller::default()
        }
    }

    /// `full_name_margin` as given.
    fn full_name(full_name_margin: f32) -> VerifyOptions {
        VerifyOptions {
            full_name_margin,
            ..VerifyOptions::default()
        }
    }

    #[test]
    fn a_full_name_of_the_dictionary_is_not_rewritten() {
        let verify = |margin: f32, options: VerifyOptions| {
            let scorer = Rewriting(vec![("鳴太郎", "成", margin)]);
            Verifier::new(dictionary(), scorer, options).verify(&request(1, FULL_READING))
        };
        // By default, however sure the model is.
        for margin in [2.0, 100.0] {
            let result = verify(margin, VerifyOptions::default());
            assert_eq!(
                (result.draft.as_str(), result.text()),
                (FULL_NAME, FULL_NAME)
            );
            assert_eq!(result.status, Status::Unresolved);
            assert_eq!((result.names_kept, result.kept), (1, 0));
            assert!(!result.changed());
        }
        // With a margin of its own, and with none. The margin for places
        // has no part in it.
        let result = verify(4.0, full_name(5.0));
        assert_eq!((result.text(), result.names_kept), (FULL_NAME, 1));
        let result = verify(6.0, full_name(5.0));
        assert_eq!((result.text(), result.names_kept), (REWRITTEN, 0));
        let off = VerifyOptions::default().min_margin;
        let places = VerifyOptions {
            proper_margin: f32::INFINITY,
            ..full_name(off)
        };
        let result = verify(2.0, places);
        assert_eq!((result.text(), result.names_kept), (REWRITTEN, 0));
        // Nor has this one in theirs.
        let result = Verifier::new(dictionary(), doubter(4.0), VerifyOptions::default())
            .verify(&request(1, READING));
        assert_eq!((result.text(), result.names_kept), ("ポンと町", 0));
    }

    #[test]
    fn a_name_that_is_not_full_is_the_models_to_change() {
        // 笹暮谷, a family name, where the text is about splinters.
        let mut session = Session::new(dictionary());
        session.set_reading("ささくれだに");
        assert!(session.add_word(0, 6, "ささくれ谷", session.dictionary().entry(0)));
        let scorer = Rewriting(vec![("笹暮谷", "さ", 2.0)]);
        let result = Verifier::new(dictionary(), scorer, VerifyOptions::default())
            .verify_on(&mut session, &request(1, "ささくれだに"));
        assert_eq!(
            (result.text(), result.names_kept),
            ("ささくれ谷", 0),
            "{:?}",
            result.draft
        );
    }

    /// Types `reading` kana by kana, every result arriving before the next
    /// kana; the last one, and the forward passes of all.
    fn typed(verifier: &mut Verifier<Rewriting>, reading: &str) -> (Verified, u32) {
        let mut passes = 0;
        let mut last = None;
        for (at, c) in reading.char_indices() {
            let result = verifier.verify(&request(1, &reading[..at + c.len_utf8()]));
            passes += result.passes;
            last = Some(result);
        }
        (last.expect("a reading"), passes)
    }

    #[test]
    fn a_full_name_typed_kana_by_kana_is_written_once_it_is_complete() {
        let model = || {
            Rewriting(vec![
                ("かさざき", "笠", 5.0),
                ("傘崎", "笠", 5.0),
                ("てんき", "転", 5.0),
                ("天気", "転", 5.0),
            ])
        };
        let mut verifier = Verifier::new(dictionary(), model(), VerifyOptions::default());
        // Its beginning is written as another word, which the model wants
        // and the next kana starts from.
        assert_eq!(typed(&mut verifier, "かさざきとば").0.text(), "笠咲とば");
        assert_eq!(verifier.carried_prefix("", "かさざきとばり"), "笠咲と");
        // The last kana makes it a name, and it stays one as more is typed.
        let result = verifier.verify(&request(1, "かさざきとばり"));
        assert_eq!((result.text(), result.names_kept), ("傘崎とばり", 1));
        for (reading, text) in [
            ("かさざきとばりは", "傘崎とばりは"),
            ("かさざきとばりはいい", "傘崎とばりはいい"),
        ] {
            assert_eq!(verifier.verify(&request(1, reading)).text(), text);
        }
        // What the model settled before the name is still carried.
        verifier.reset();
        let (result, passes) = typed(&mut verifier, "てんきはかさざきとばり");
        assert_eq!(result.text(), "転機は傘崎とばり");
        assert_eq!(result.passes, 1, "{passes} in all");
        // Without the protection the name is not written.
        let off = VerifyOptions::default().min_margin;
        let mut verifier = Verifier::new(dictionary(), model(), full_name(off));
        assert_eq!(
            typed(&mut verifier, "かさざきとばり").0.text(),
            "笠咲とばり"
        );
    }

    #[test]
    fn a_full_name_yields_to_the_one_the_text_before_the_cursor_has() {
        let after = |left_context: &str, reading: &str| VerifyRequest {
            left_context: left_context.to_string(),
            ..request(1, reading)
        };
        let model = || Rewriting(vec![("鳴太郎", "成", 5.0)]);
        let verify = |left_context: &str| {
            Verifier::new(dictionary(), model(), VerifyOptions::default())
                .verify(&after(left_context, FULL_READING))
        };
        // The text is about the other person of that name.
        let other = "昨日、豆沼成太郎さんに会った。";
        let result = verify(other);
        assert_eq!((result.text(), result.names_kept), (REWRITTEN, 0));
        // It says nothing about the given name.
        for context in ["昨日、豆沼さんに会った。", "成功した。", ""] {
            let result = verify(context);
            assert_eq!((result.text(), result.names_kept), (FULL_NAME, 1));
        }
        // Once settled, the next kana starts from it.
        let mut verifier = Verifier::new(dictionary(), model(), VerifyOptions::default());
        for reading in [FULL_READING, "まめぬまなるたろうは"] {
            verifier.verify(&after(other, reading));
        }
        let result = verifier.verify(&after(other, "まめぬまなるたろうはいい"));
        assert_eq!((result.text(), result.passes), ("豆沼成太郎はいい", 1));
    }

    #[test]
    fn a_full_name_does_not_move_locked_text() {
        let model = Rewriting(vec![("かさざき", "笠", 5.0)]);
        let mut verifier = Verifier::new(dictionary(), model, VerifyOptions::default());
        assert_eq!(typed(&mut verifier, "かさざきとば").0.text(), "笠咲とば");
        let locked = VerifyRequest {
            locked: "笠咲".to_string(),
            ..request(1, "かさざきとばり")
        };
        let result = verifier.verify(&locked);
        assert_eq!((result.text(), result.names_kept), ("笠咲とばり", 0));
    }

    #[test]
    fn what_the_user_taught_about_a_full_name_follows_its_own_rules() {
        let user = UserData::new(dictionary());
        let mut session = Session::with_user_data(Arc::clone(&user));
        let verify_on = |session: &mut Session, options: VerifyOptions| {
            let scorer = Rewriting(vec![("鳴太郎", "成", 2.0)]);
            session.set_reading(FULL_READING);
            Verifier::new(dictionary(), scorer, options)
                .verify_on(session, &request(1, FULL_READING))
        };
        let result = verify_on(&mut session, VerifyOptions::default());
        assert_eq!((result.text(), result.names_kept), (FULL_NAME, 1));

        // Registered by the user: theirs, whatever the margin says.
        user.add_entry(UserEntry::new(FULL_READING, FULL_NAME, "人名").unwrap())
            .unwrap();
        let off = VerifyOptions::default().min_margin;
        let result = verify_on(&mut session, full_name(off));
        assert_eq!(
            (result.text(), result.kept, result.names_kept),
            (FULL_NAME, 1, 0)
        );
        assert_eq!(user.remove_entry(FULL_READING, FULL_NAME), 1);

        // Corrected to the other spelling: no name to keep from the model.
        session.set_reading(FULL_READING);
        session.commit_chosen(REWRITTEN, None);
        session.clear();
        assert!(user.taught(FULL_READING, FULL_NAME) > 0);
        assert_eq!(
            dictionary_name(&mut session, &word(FULL_READING, FULL_NAME)),
            None
        );
        let result = verify_on(&mut session, VerifyOptions::default());
        assert_eq!((result.text(), result.names_kept), (REWRITTEN, 0));
    }
}
