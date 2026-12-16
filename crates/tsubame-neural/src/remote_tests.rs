//! The two ends of the pipe against each other, and the host's end against
//! an inference process that misbehaves.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::channel::{Channel, MemoryChannel, memory_pair};
use crate::oracle::OracleScorer;
use crate::remote::{Fault, RemoteOptions, RemoteScorer, StartError};
use crate::scorer::{
    Canceller, CompleteRequest, Completion, Disagreement, Score, ScoreError, ScoreRequest, Scorer,
};
use crate::serve::{self, ServeEnd};
use crate::testutil::dictionary;
use crate::wire::{
    self, ErrorCode, Frames, Ready, Reply, Request, StartFailure, WIRE_VERSION, restriction,
};
use crate::{Status, Verifier, VerifyOptions, VerifyRequest};

const SEND: Duration = Duration::from_secs(5);

fn ready() -> Ready {
    Ready {
        version: WIRE_VERSION,
        threads: 2,
        restrictions: restriction::FILES | restriction::PRIORITY,
        hash_millis: 3,
        load_millis: 4,
        warm_micros: 5,
        model: "test".to_string(),
        runtime: "oracle".to_string(),
    }
}

fn quick() -> RemoteOptions {
    RemoteOptions {
        send: SEND,
        grace: Duration::from_millis(300),
        ceiling: Duration::from_secs(20),
    }
}

/// Runs `scorer` as the inference process would, on a thread.
fn served<S: Scorer + Send + 'static>(
    scorer: S,
) -> (RemoteScorer<MemoryChannel>, thread::JoinHandle<ServeEnd>) {
    let (host, process) = memory_pair();
    let server = thread::spawn(move || {
        let mut scorer = scorer;
        serve::announce(&process, &ready()).unwrap();
        serve::serve(&process, &mut scorer, || {})
    });
    let mut remote = RemoteScorer::new(host, quick());
    assert_eq!(remote.handshake(SEND), Ok(ready()));
    (remote, server)
}

fn score_request(reading: &str, draft: &str) -> ScoreRequest {
    ScoreRequest {
        left_context: String::new(),
        reading: reading.to_string(),
        draft: draft.to_string(),
    }
}

fn verify_request(reading: &str) -> VerifyRequest {
    VerifyRequest {
        revision: 1,
        left_context: String::new(),
        reading: reading.to_string(),
        ..VerifyRequest::default()
    }
}

#[test]
fn verification_through_the_pipe_equals_verification_in_process() {
    let oracle = || {
        OracleScorer::new()
            .with("きょうはいいてんき", "今日は良い転機")
            .with("よんじゅうごねん", "45年")
            .with("よがけ", "夜駆け")
    };
    let mut local = Verifier::new(dictionary(), oracle(), VerifyOptions::default());
    let (remote, server) = served(oracle());
    let mut through = Verifier::new(dictionary(), remote, VerifyOptions::default());
    for reading in [
        "きょうはいいてんき",
        "よんじゅうごねん",
        "よがけ",
        "きょう",
        "おだのぶなり",
    ] {
        let expected = local.verify(&verify_request(reading));
        let got = through.verify(&verify_request(reading));
        assert_eq!(got, expected, "{reading}");
    }
    assert!(through.scorer().fault().is_none());
    drop(through);
    assert!(matches!(server.join().unwrap(), ServeEnd::Closed));
}

#[test]
fn a_start_failure_is_reported_as_what_it_is() {
    let (host, process) = memory_pair();
    serve::refuse(&process, StartFailure::WrongHash).unwrap();
    let mut remote = RemoteScorer::new(host, quick());
    assert_eq!(
        remote.handshake(SEND),
        Err(StartError::Failed(StartFailure::WrongHash))
    );
    // Nothing is asked of a process that did not start.
    assert!(matches!(
        remote.score(&score_request("きょう", "今日")),
        Err(ScoreError::Backend(_))
    ));

    let (host, process) = memory_pair();
    let mut other = ready();
    other.version = WIRE_VERSION + 1;
    serve::announce(&process, &other).unwrap();
    let mut remote = RemoteScorer::new(host, quick());
    assert_eq!(
        remote.handshake(SEND),
        Err(StartError::Version(WIRE_VERSION + 1))
    );

    let (host, _process) = memory_pair();
    let mut remote = RemoteScorer::new(host, quick());
    assert_eq!(
        remote.handshake(Duration::from_millis(50)),
        Err(StartError::TimedOut)
    );

    let (host, process) = memory_pair();
    drop(process);
    let mut remote = RemoteScorer::new(host, quick());
    assert_eq!(
        remote.handshake(SEND),
        Err(StartError::Fault(Fault::Closed))
    );
}

#[test]
fn a_deadline_ends_the_call_and_the_process_lets_go() {
    let (mut remote, server) = served(OracleScorer::new().with_delay(Duration::from_secs(30)));
    let started = Instant::now();
    remote.set_deadline(Some(started + Duration::from_millis(100)));
    assert_eq!(
        remote.score(&score_request("きょう", "今日")),
        Err(ScoreError::TimedOut)
    );
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(100), "{took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
    // The process acknowledged the cancellation: it is slow, not broken,
    // and it answers the next question.
    assert_eq!(remote.fault(), None);
    assert_eq!(
        remote.score(&score_request("きょう", "今日")),
        Err(ScoreError::TimedOut),
        "the deadline is still in the past"
    );
    remote.set_deadline(None);
    drop(remote);
    assert!(matches!(server.join().unwrap(), ServeEnd::Closed));
}

/// [`OracleScorer`], with a first call that takes `first` and every later
/// one `then`, noticing cancellation as the oracle does.
struct Paced {
    oracle: OracleScorer,
    first: Option<Duration>,
    then: Duration,
}

impl Paced {
    fn wait(&mut self) -> Result<(), ScoreError> {
        let until = Instant::now() + self.first.take().unwrap_or(self.then);
        let canceller = self.oracle.canceller();
        while Instant::now() < until {
            if canceller.is_cancelled() {
                return Err(ScoreError::Cancelled);
            }
            thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
}

impl Scorer for Paced {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        self.wait()?;
        self.oracle.score(request)
    }

    fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError> {
        self.wait()?;
        self.oracle.complete(request)
    }

    fn canceller(&self) -> Canceller {
        self.oracle.canceller()
    }
}

#[test]
fn the_time_of_the_last_pass_is_what_the_next_is_expected_to_take() {
    // The pass that runs out of time would take 30 s, so that it does
    // however late this thread is woken. One of 60 ms against a deadline of
    // 20 ms did not always: a test thread that was not woken within those
    // 40 ms found the answer there before it looked at the deadline (twice
    // in five nights on the macOS runners).
    let (mut remote, server) = served(Paced {
        oracle: OracleScorer::new(),
        first: Some(Duration::from_millis(60)),
        then: Duration::from_secs(30),
    });
    assert_eq!(remote.expected_pass(), None, "nothing measured yet");
    remote.score(&score_request("きょう", "今日")).unwrap();
    let expected = remote.expected_pass().unwrap();
    assert!(expected >= Duration::from_millis(60), "{expected:?}");
    // A pass that ran out of time took at least as long as it ran.
    remote.set_deadline(Some(Instant::now() + Duration::from_millis(20)));
    assert_eq!(
        remote.score(&score_request("きょう", "今日")),
        Err(ScoreError::TimedOut)
    );
    assert!(remote.expected_pass().unwrap() >= expected);
    remote.set_deadline(None);
    drop(remote);
    assert!(matches!(server.join().unwrap(), ServeEnd::Closed));
}

#[test]
fn an_interrupt_from_another_thread_is_prompt() {
    let (mut remote, _server) = served(OracleScorer::new().with_delay(Duration::from_secs(30)));
    let interrupter = remote.interrupter();
    let other = interrupter.clone();
    let started = Instant::now();
    let waker = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        other.interrupt();
    });
    assert_eq!(
        remote.score(&score_request("きょう", "今日")),
        Err(ScoreError::Cancelled)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    waker.join().unwrap();
    // Still interrupted until the owner says otherwise...
    assert_eq!(
        remote.score(&score_request("きょう", "今日")),
        Err(ScoreError::Cancelled)
    );
    assert_eq!(remote.fault(), None);
    // ...and then the next question is asked and, being about a reading
    // the oracle agrees on at once, would be answered: cut it short too.
    interrupter.reset();
    remote.set_deadline(Some(Instant::now() + Duration::from_millis(50)));
    assert_eq!(
        remote.score(&score_request("きょう", "今日")),
        Err(ScoreError::TimedOut)
    );
}

/// An inference process that reads requests and answers with whatever
/// `answer` makes of them. `None`: no answer at all.
fn hostile(
    answer: impl Fn(u32, &Request) -> Option<Vec<u8>> + Send + 'static,
) -> RemoteScorer<MemoryChannel> {
    let (host, process) = memory_pair();
    thread::spawn(move || {
        serve::announce(&process, &ready()).unwrap();
        let mut frames = Frames::new();
        let mut buffer = [0u8; 4096];
        loop {
            match process.recv(&mut buffer, None) {
                Ok(0) | Err(_) => return,
                Ok(n) => frames.extend(&buffer[..n]),
            }
            while let Ok(Some(body)) = frames.next() {
                let (id, request) = wire::decode_request(body).unwrap();
                if let Some(bytes) = answer(id, &request) {
                    let _ = process.send(&bytes, SEND);
                }
            }
        }
    });
    let mut remote = RemoteScorer::new(host, quick());
    remote.handshake(SEND).unwrap();
    remote
}

fn frame(id: u32, reply: &Reply) -> Vec<u8> {
    let mut bytes = Vec::new();
    wire::encode_reply(id, reply, &mut bytes).unwrap();
    bytes
}

fn scored(at: usize, proposal: &str, margin: f32) -> Reply {
    Reply::Scored(Score {
        disagreements: vec![Disagreement {
            at,
            proposal: proposal.to_string(),
            margin,
        }],
        ..Score::default()
    })
}

#[test]
fn answers_that_do_not_fit_the_question_are_a_fault() {
    type Answer = Box<dyn Fn(u32, &Request) -> Option<Vec<u8>> + Send>;
    let two = Reply::Scored(Score {
        disagreements: vec![
            Disagreement {
                at: 3,
                proposal: "x".to_string(),
                margin: 1.0,
            },
            Disagreement {
                at: 3,
                proposal: "y".to_string(),
                margin: 1.0,
            },
        ],
        ..Score::default()
    });
    let cases: Vec<(&str, Answer)> = vec![
        (
            "an offset past the end of the draft",
            Box::new(|id, _| Some(frame(id, &scored(7, "x", 1.0)))),
        ),
        (
            "an offset inside a character",
            Box::new(|id, _| Some(frame(id, &scored(1, "x", 1.0)))),
        ),
        (
            "a margin that is not positive",
            Box::new(|id, _| Some(frame(id, &scored(0, "x", -1.0)))),
        ),
        (
            "two disagreements at one place",
            Box::new(move |id, _| Some(frame(id, &two))),
        ),
        (
            "the answer to another question",
            Box::new(|id, _| Some(frame(id + 1, &scored(0, "x", 1.0)))),
        ),
        (
            "the wrong kind of answer",
            Box::new(|id, _| Some(frame(id, &Reply::Completed(Default::default())))),
        ),
        (
            "a second READY",
            Box::new(|_, _| Some(frame(0, &Reply::Ready(ready())))),
        ),
        (
            "bytes that are no message",
            Box::new(|_, _| Some(vec![9, 0, 0, 0, 0xee, 1, 0, 0, 0, 1, 2, 3, 4])),
        ),
        (
            "a frame longer than any message",
            Box::new(|_, _| Some(vec![0xff, 0xff, 0xff, 0x7f])),
        ),
    ];
    for (what, answer) in cases {
        let mut remote = hostile(answer);
        let result = remote.score(&score_request("きょう", "今日"));
        assert!(matches!(result, Err(ScoreError::Backend(_))), "{what}");
        assert_eq!(remote.fault(), Some(Fault::Protocol), "{what}");
        // Whatever it says afterwards is not listened to.
        assert!(matches!(
            remote.score(&score_request("きょう", "今日")),
            Err(ScoreError::Backend(_))
        ));
    }

    // A completion longer than was asked for.
    let mut remote = hostile(|id, _| {
        Some(frame(
            id,
            &Reply::Completed(crate::scorer::Completion {
                text: "123456789".to_string(),
                finished: true,
                usage: Default::default(),
            }),
        ))
    });
    let request = CompleteRequest {
        left_context: String::new(),
        reading: "よん".to_string(),
        prefix: String::new(),
        max_chars: 8,
    };
    assert!(remote.complete(&request).is_err());
    assert_eq!(remote.fault(), Some(Fault::Protocol));

    // An error code, on the other hand, is an answer.
    let mut remote = hostile(|id, _| Some(frame(id, &Reply::Error(ErrorCode::TooLong))));
    assert_eq!(
        remote.score(&score_request("きょう", "今日")),
        Err(ScoreError::TooLong)
    );
    assert_eq!(remote.fault(), None);
}

#[test]
fn a_process_that_does_not_answer_is_declared_hung() {
    // It ignores the request and the CANCEL that follows the deadline.
    let mut remote = hostile(|_, _| None);
    let started = Instant::now();
    remote.set_deadline(Some(started + Duration::from_millis(50)));
    let result = remote.score(&score_request("きょう", "今日"));
    assert!(matches!(result, Err(ScoreError::Backend(_))));
    assert_eq!(remote.fault(), Some(Fault::Hung));
    // Deadline plus grace, not the ceiling.
    assert!(started.elapsed() < Duration::from_secs(5));

    // Without a deadline the ceiling applies.
    let (host, process) = memory_pair();
    serve::announce(&process, &ready()).unwrap();
    let mut remote = RemoteScorer::new(
        host,
        RemoteOptions {
            ceiling: Duration::from_millis(100),
            ..quick()
        },
    );
    remote.handshake(SEND).unwrap();
    assert!(remote.score(&score_request("きょう", "今日")).is_err());
    assert_eq!(remote.fault(), Some(Fault::Hung));
    drop(process);
}

#[test]
fn a_process_that_dies_is_noticed_at_once() {
    let (host, process) = memory_pair();
    let process = Arc::new(process);
    let killer = Arc::clone(&process);
    serve::announce(&*process, &ready()).unwrap();
    let mut remote = RemoteScorer::new(host, quick());
    remote.handshake(SEND).unwrap();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        killer.close();
    });
    let started = Instant::now();
    assert!(remote.score(&score_request("きょう", "今日")).is_err());
    assert_eq!(remote.fault(), Some(Fault::Closed));
    assert!(started.elapsed() < Duration::from_secs(5));

    // Through the loop this is a failed verification that leaves the
    // draft, never a panic and never a change.
    let (host, process) = memory_pair();
    serve::announce(&process, &ready()).unwrap();
    drop(process);
    let mut remote = RemoteScorer::new(host, quick());
    remote.handshake(SEND).unwrap();
    let mut verifier = Verifier::new(dictionary(), remote, VerifyOptions::default());
    let result = verifier.verify(&verify_request("きょうは"));
    assert!(matches!(result.status, Status::Failed(_)));
    assert_eq!(result.text(), "今日は");
}

#[test]
fn the_serving_end_refuses_what_is_not_a_request() {
    let (host, process) = memory_pair();
    let server = thread::spawn(move || {
        let mut scorer = OracleScorer::new();
        serve::serve(&process, &mut scorer, || {})
    });
    host.send(&[5, 0, 0, 0, 0x7e, 1, 0, 0, 0], SEND).unwrap();
    assert!(matches!(server.join().unwrap(), ServeEnd::Violation(_)));
    // The pipe is closed after a violation.
    let mut buffer = [0u8; 16];
    assert_eq!(host.recv(&mut buffer, Some(SEND)).unwrap(), 0);
}

#[test]
fn a_cancel_for_an_earlier_request_does_not_hit_a_later_one() {
    let (host, process) = memory_pair();
    let server = thread::spawn(move || {
        let mut scorer = OracleScorer::new().with_delay(Duration::from_millis(30));
        serve::serve(&process, &mut scorer, || {})
    });
    let mut bytes = Vec::new();
    let request = Request::Score(score_request("きょう", "今日"));
    wire::encode_request(1, &request, &mut bytes).unwrap();
    wire::encode_request(1, &Request::Cancel, &mut bytes).unwrap();
    wire::encode_request(2, &request, &mut bytes).unwrap();
    host.send(&bytes, SEND).unwrap();
    let mut frames = Frames::new();
    let mut buffer = [0u8; 4096];
    let mut replies = Vec::new();
    while replies.len() < 2 {
        let n = host.recv(&mut buffer, Some(SEND)).unwrap();
        assert!(n > 0);
        frames.extend(&buffer[..n]);
        while let Some(body) = frames.next().unwrap() {
            replies.push(wire::decode_reply(body).unwrap());
        }
    }
    assert!(matches!(
        replies[0],
        (1, Reply::Error(ErrorCode::Cancelled))
    ));
    assert!(matches!(replies[1], (2, Reply::Scored(_))));
    drop(host);
    assert!(matches!(server.join().unwrap(), ServeEnd::Closed));
}
