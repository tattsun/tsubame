//! Reconversion (再変換, protocol 4) through the host: text of the document
//! made a composition again, what a commit of it teaches, what a cancel
//! does, what is context afterwards, and what secure input, private mode
//! and older frontends get. Runs on every platform.

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Fixture, wait_for};
use tsubame_host::HostOptions;
use tsubame_host::late::{LateJob, LateSource};
use tsubame_host::userdata::LEARNING_FILE;
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::inline::{InlineClient, InlineOptions};
use tsubame_ipc::proto::{ErrorCode, FixedPhrase, Reconversion, Setting, UpdateSource, Want};
use tsubame_ipc::settings::PRIVATE;

const WAIT: Duration = Duration::from_secs(20);

fn user_dir(fixture: &Fixture) -> PathBuf {
    fixture.dir.join("user")
}

/// A host that keeps user data in the fixture's directory and saves it
/// almost at once.
fn options(fixture: &Fixture) -> HostOptions {
    let mut options = fixture.options();
    options.user_data.dir = Some(user_dir(fixture));
    options.user_data.save_interval = Duration::from_millis(20);
    options
}

fn best(client: &Client, reading: &str) -> String {
    let composition = client.set_reading(reading, Want::BEST).unwrap();
    composition.candidates[0].text.clone()
}

fn phrases(found: &Reconversion) -> Vec<(&str, &str)> {
    found
        .phrases
        .iter()
        .map(|p| (p.reading.as_str(), p.text.as_str()))
        .collect()
}

fn text(found: &Reconversion) -> String {
    found.phrases.iter().map(|p| p.text.as_str()).collect()
}

/// A source of late updates that publishes nothing and notes what it is
/// given: each reading, with the text before the cursor.
#[derive(Default)]
struct Contexts(Mutex<Vec<(String, String)>>);

impl LateSource for Contexts {
    fn kind(&self) -> UpdateSource {
        UpdateSource::Stub
    }

    fn refine(&self, job: &mut LateJob<'_>) {
        let seen = (job.reading().to_string(), job.left_context().to_string());
        self.0.lock().unwrap().push(seen);
    }
}

impl Contexts {
    /// The left context `client`'s next conversion has. Takes the place of
    /// what is being composed, and leaves nothing composed.
    fn next(&self, client: &Client) -> String {
        self.0.lock().unwrap().clear();
        client.set_reading("ねこ", Want::BEST).unwrap();
        let mut found = None;
        assert!(
            wait_for(WAIT, || {
                found = self.0.lock().unwrap().pop();
                found.is_some()
            }),
            "the conversion never reached the source"
        );
        client.cancel().unwrap();
        let (reading, context) = found.unwrap();
        assert_eq!(reading, "ねこ");
        context
    }
}

/// The two ways to have the host keep nothing, which are to be the same
/// for the connection that types.
#[derive(Debug, Clone, Copy)]
enum KeepNothing {
    /// Its frontend says that it is in such a place.
    SecureInput,
    /// The user switches private mode on, from another program.
    PrivateMode,
}

impl KeepNothing {
    fn switch(self, typing: &Client, settings: &Client, on: bool) {
        match self {
            KeepNothing::SecureInput => typing.set_secure_input(on).unwrap(),
            KeepNothing::PrivateMode => settings
                .set_setting(PRIVATE, if on { "on" } else { "off" })
                .unwrap(),
        }
    }
}

#[test]
fn a_selection_becomes_a_composition_in_phrases() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();
    assert!(client.protocol_version() >= 4);

    let line = "猫が肴を食べる";
    let found = client.reconvert(line, 0, 7).unwrap();
    assert!(found.found);
    assert_eq!((found.start, found.end), (0, 7));
    assert_eq!(
        phrases(&found),
        [
            ("ねこが", "猫が"),
            ("さかなを", "肴を"),
            ("たべる", "食べる")
        ]
    );

    // From here it is a conversion like any other, with the text as it
    // was pinned: another spelling of the second phrase.
    let fixed = [
        FixedPhrase {
            chars: 3,
            text: Some("猫が".to_string()),
        },
        FixedPhrase {
            chars: 3,
            text: None,
        },
    ];
    let candidates = client.phrase_candidates(&fixed, 8).unwrap();
    assert_eq!(candidates.revision, found.revision);
    assert!(candidates.texts.contains(&"魚".to_string()));
    assert!(candidates.texts.contains(&"肴".to_string()));

    // A part of the line: the text before it is context, the rest is left
    // alone.
    let found = client.reconvert(line, 2, 3).unwrap();
    assert_eq!(phrases(&found), [("さかな", "肴")]);
    assert_eq!(client.candidates(Want::top(9), "").unwrap().revision, {
        found.revision
    });

    drop(client);
    host.shutdown();
}

#[test]
fn at_a_caret_the_host_chooses_the_phrase() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();

    let line = "猫が肴を食べる";
    // Inside 食べる.
    let found = client.reconvert(line, 5, 5).unwrap();
    assert_eq!((found.start, found.end), (4, 7));
    assert_eq!(text(&found), "食べる");
    // Between 肴を and 食べる: the one before the caret.
    let found = client.reconvert(line, 4, 4).unwrap();
    assert_eq!((found.start, found.end), (2, 4));
    assert_eq!(text(&found), "肴を");
    // At the start of the line.
    let found = client.reconvert(line, 0, 0).unwrap();
    assert_eq!((found.start, found.end), (0, 2));
    assert_eq!(text(&found), "猫が");

    drop(client);
    host.shutdown();
}

#[test]
fn a_reconversion_teaches_only_what_the_user_changed() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();

    // 肴 is not what the host puts first for さかな: committing a typed 肴
    // would teach it. Committing it unchanged after reconverting does not.
    let line = "猫が肴を食べる";
    let found = client.reconvert(line, 0, 7).unwrap();
    client.commit(&text(&found)).unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    assert_eq!(best(&client, "さかな"), "魚");
    client.cancel().unwrap();

    // Nor does a cancelled one, whatever was chosen in between.
    client.reconvert(line, 0, 7).unwrap();
    client
        .phrases(&[FixedPhrase {
            chars: 3,
            text: Some("ネコが".to_string()),
        }])
        .unwrap();
    client.cancel().unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);

    // A change teaches the change, and nothing about the rest.
    client.reconvert(line, 0, 7).unwrap();
    client.commit("ネコが肴を食べる").unwrap();
    assert!(client.user_data().unwrap().lessons > 0);
    assert_eq!(best(&client, "ねこ"), "ネコ");
    assert_eq!(best(&client, "さかな"), "魚");
    client.cancel().unwrap();
    assert!(wait_for(WAIT, || user_dir(&fixture)
        .join(LEARNING_FILE)
        .exists()));
    let learned = std::fs::read_to_string(user_dir(&fixture).join(LEARNING_FILE)).unwrap();
    assert!(learned.contains("ネコ"), "{learned}");
    assert!(
        !learned.contains('肴') && !learned.contains("食べる"),
        "{learned}"
    );

    // Taken back like any commit.
    client.reconvert("ネコ", 0, 2).unwrap();
    client.commit("猫").unwrap();
    assert_eq!(best(&client, "ねこ"), "猫");
    client.cancel().unwrap();
    client.undo_commit().unwrap();
    assert_eq!(best(&client, "ねこ"), "ネコ");
    client.cancel().unwrap();

    // Once the user types into it, it is their composition: a commit
    // teaches as any commit does.
    client.reconvert("魚", 0, 1).unwrap();
    client.set_reading("さかな", Want::BEST).unwrap();
    client.commit("肴").unwrap();
    assert_eq!(best(&client, "さかな"), "肴");

    drop(client);
    host.shutdown();
}

#[test]
fn in_secure_input_a_reconversion_keeps_nothing() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();
    client.set_secure_input(true).unwrap();
    // A private window: the text can be converted again, as it can be
    // typed there, but nothing of it is learned or kept.
    let found = client.reconvert("猫が肴を食べる", 0, 7).unwrap();
    assert!(found.found);
    client.commit("ネコが魚を食べる").unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    client.reconvert("猫が肴を食べる", 2, 3).unwrap();
    client.cancel().unwrap();
    client.set_reading("ねこ", Want::BEST).unwrap();
    client.commit("ネコ").unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    // Taking back a commit that taught nothing is not an error.
    client.undo_commit().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(!user_dir(&fixture).join(LEARNING_FILE).exists());

    drop(client);
    host.shutdown();
}

/// What the conversions after a reconversion have as left context: the text
/// around it, unless nothing is kept. Then none of it is, not even once
/// the switch is off again, when the language model is asked as before.
#[test]
fn text_reconverted_where_nothing_is_kept_is_no_context_afterwards() {
    const LINE: &str = "猫が肴を食べる";
    let fixture = Fixture::new();
    let contexts = Arc::new(Contexts::default());
    let mut options = options(&fixture);
    options.late_source = Some(Arc::clone(&contexts) as Arc<dyn LateSource>);
    let host = fixture.host_with(options);
    let settings = fixture.client();
    let client = fixture.client();
    client.configure(Setting::LateUpdates(Want::BEST)).unwrap();
    // Takes 肴, whose text before is 猫が.
    let reconvert = || assert!(client.reconvert(LINE, 2, 3).unwrap().found);

    // As a rule the text before is context, and so is the text itself once
    // it is back in the document, committed or cancelled.
    let kept = || {
        reconvert();
        assert_eq!(contexts.next(&client), "猫が");
        reconvert();
        client.cancel().unwrap();
        assert_eq!(contexts.next(&client), "猫が肴");
        reconvert();
        client.commit("肴").unwrap();
        assert_eq!(contexts.next(&client), "猫が肴");
    };
    kept();

    for how in [KeepNothing::SecureInput, KeepNothing::PrivateMode] {
        let switch = |on| how.switch(&client, &settings, on);

        // Cancelled, while it is on.
        client.set_left_context("").unwrap();
        switch(true);
        reconvert();
        client.cancel().unwrap();
        assert_eq!(contexts.next(&client), "", "{how:?}");
        switch(false);
        assert_eq!(contexts.next(&client), "", "{how:?}");

        // Typed over, and committed.
        switch(true);
        reconvert();
        assert_eq!(contexts.next(&client), "", "{how:?}");
        reconvert();
        client.commit("魚").unwrap();
        switch(false);
        assert_eq!(contexts.next(&client), "", "{how:?}");

        // Switched off before the reconversion ends.
        switch(true);
        reconvert();
        switch(false);
        client.cancel().unwrap();
        assert_eq!(contexts.next(&client), "", "{how:?}");
        switch(true);
        reconvert();
        switch(false);
        assert_eq!(contexts.next(&client), "", "{how:?}");

        // Committed only then, it is a commit like any other: the text the
        // frontend says it inserted, and not what was read around it.
        switch(true);
        reconvert();
        switch(false);
        client.commit("肴").unwrap();
        assert_eq!(contexts.next(&client), "肴", "{how:?}");

        // Switched on before the reconversion ends: the text before was
        // context already, and the cancel adds nothing to it.
        reconvert();
        switch(true);
        client.cancel().unwrap();
        switch(false);
        assert_eq!(contexts.next(&client), "猫が", "{how:?}");

        // Afterwards everything is as it was.
        kept();
    }
    assert_eq!(client.user_data().unwrap().lessons, 0);

    drop((client, settings));
    host.shutdown();
}

/// The left context there is when private mode is switched on is from
/// before it. It is treated as in secure input: conversions go on from it
/// until something takes its place, and what does is not kept.
#[test]
fn context_from_before_stays_until_the_first_commit_where_nothing_is_kept() {
    let fixture = Fixture::new();
    let contexts = Arc::new(Contexts::default());
    let mut options = options(&fixture);
    options.late_source = Some(Arc::clone(&contexts) as Arc<dyn LateSource>);
    let host = fixture.host_with(options);
    let settings = fixture.client();
    let client = fixture.client();
    client.configure(Setting::LateUpdates(Want::BEST)).unwrap();

    for how in [KeepNothing::SecureInput, KeepNothing::PrivateMode] {
        let switch = |on| how.switch(&client, &settings, on);
        let before = || {
            client.set_left_context("").unwrap();
            client.set_reading("ねこ", Want::BEST).unwrap();
            client.commit("猫").unwrap();
        };

        // Nothing committed while it is on.
        before();
        switch(true);
        assert_eq!(contexts.next(&client), "猫", "{how:?}");
        switch(false);
        assert_eq!(contexts.next(&client), "猫", "{how:?}");

        // A commit empties it, and so does a reconversion.
        switch(true);
        client.set_reading("さかな", Want::BEST).unwrap();
        client.commit("魚").unwrap();
        assert_eq!(contexts.next(&client), "", "{how:?}");
        switch(false);
        assert_eq!(contexts.next(&client), "", "{how:?}");
        before();
        switch(true);
        client.reconvert("猫が肴を食べる", 2, 3).unwrap();
        client.cancel().unwrap();
        switch(false);
        assert_eq!(contexts.next(&client), "", "{how:?}");
    }

    drop((client, settings));
    host.shutdown();
}

#[test]
fn what_cannot_be_reconverted_is_said_so() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();

    // Longer than the host reads back at once.
    let long = "猫".repeat(300);
    let found = client.reconvert(&long, 0, 300).unwrap();
    assert!(!found.found);
    // The composition there was is given up either way.
    client.set_reading("ねこ", Want::BEST).unwrap();
    let found = client.reconvert(&long, 0, 300).unwrap();
    let list = client.candidates(Want::top(5), "").unwrap();
    assert_eq!(list.revision, found.revision);
    assert!(list.candidates.is_empty());
    // The connection is fine.
    assert!(client.reconvert(&long, 10, 11).unwrap().found);

    // What the protocol does not allow is refused by the encoder already.
    assert!(matches!(
        client.reconvert("猫\n魚", 0, 1),
        Err(ClientError::InvalidRequest(_))
    ));
    assert!(matches!(
        client.reconvert("猫", 0, 2),
        Err(ClientError::InvalidRequest(_))
    ));

    drop(client);
    host.shutdown();
}

#[test]
fn an_older_frontend_is_refused_and_keeps_its_connection() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let options = InlineOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(10),
    };
    let mut frontend = InlineClient::connect_up_to(&fixture.endpoint, options, 3).unwrap();
    assert_eq!(frontend.protocol_version(), 3);
    assert!(matches!(
        frontend.reconvert("猫", 0, 1),
        Err(ClientError::Host(ErrorCode::Unsupported))
    ));
    let composition = frontend.set_reading("ねこ", Want::BEST).unwrap();
    assert_eq!(composition.candidates[0].text, "猫");

    let mut current = InlineClient::connect(&fixture.endpoint, options).unwrap();
    assert!(current.protocol_version() >= 4);
    assert!(current.reconvert("猫", 0, 1).unwrap().found);

    drop(frontend);
    drop(current);
    host.shutdown();
}
