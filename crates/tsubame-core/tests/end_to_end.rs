//! End-to-end test through the public API only: Mozc-format text files →
//! compiled dictionary on disk → memory-mapped dictionary → romaji keystrokes
//! → conversion.

use std::path::PathBuf;
use std::sync::Arc;

use tsubame_core::{
    Composer, Dictionary, DictionarySource, MozcSource, Request, Session, build_to_file, convert,
};

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mozc-mini")
}

/// Builds the fixture dictionary into a unique temporary file and maps it.
fn build(name: &str) -> (PathBuf, Arc<Dictionary>) {
    let mut source = MozcSource::new(fixture_dir());
    source.extra_description = "fixture=mozc-mini\n".to_string();
    let data = source.load().expect("the fixture loads");
    assert_eq!(data.entries.len(), 13, "the misspelled entry is skipped");
    assert_eq!(data.num_classes, 5);
    assert_eq!((data.bos_id, data.eos_id, data.unknown_id), (0, 0, 4));

    let path = std::env::temp_dir().join(format!("tsubame-e2e-{}-{name}.dic", std::process::id()));
    let stats = build_to_file(data, &path).expect("the fixture compiles");
    assert_eq!(stats.entries, 13);
    assert_eq!(stats.readings, 10);
    let dict = Dictionary::open(&path).expect("the compiled dictionary opens");
    dict.verify().expect("the compiled dictionary verifies");
    assert!(dict.metadata().contains("source=mozc-oss"));
    assert!(dict.metadata().contains("fixture=mozc-mini"));
    (path, Arc::new(dict))
}

#[test]
fn romaji_to_kanji_through_a_mapped_dictionary() {
    let (path, dict) = build("convert");

    let mut composer = Composer::new();
    composer.push_str("nekogasakanawotaberu");
    assert_eq!(composer.reading(), "ねこがさかなをたべる");
    let best = convert(&dict, &Request::new(&composer.reading()));
    assert_eq!(best[0].text, "猫が魚を食べる");

    let mut composer = Composer::new();
    composer.push_str("nihongowobenkyousuru");
    let candidates = convert(&dict, &Request::new(&composer.reading()).n_best(3));
    assert_eq!(candidates[0].text, "日本語を勉強する");
    assert_eq!(candidates.len(), 3);
    assert!(candidates.windows(2).all(|w| w[0].cost <= w[1].cost));

    // The neural lane's re-search: insist on a different beginning.
    let request = Request::new("ねこがさかなをたべる").prefix("ネコが肴");
    assert_eq!(convert(&dict, &request)[0].text, "ネコが肴を食べる");

    drop(dict);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn typing_key_by_key_matches_converting_at_once() {
    let (path, dict) = build("typing");
    let mut session = Session::new(Arc::clone(&dict));
    let mut composer = Composer::new();
    let mut shown = Vec::new();
    for key in "nihongowobenkyousuru".chars() {
        composer.push(key);
        let reading = composer.reading();
        let live = session.convert(&Request::new(&reading));
        let fresh = convert(&dict, &Request::new(&reading));
        assert_eq!(live, fresh, "after typing up to {reading}");
        shown.push(live[0].text.clone());
    }
    assert_eq!(shown.last().unwrap(), "日本語を勉強する");
    // Mid-word states show what has been typed so far, pending keys included.
    assert_eq!(shown[0], "ん");
    assert_eq!(shown[1], "に");
    assert_eq!(shown[5], "日本g");
    assert_eq!(shown[6], "日本語");

    // Backspacing walks back through the same states.
    while composer.backspace() {
        let reading = composer.reading();
        let live = session.convert(&Request::new(&reading));
        assert_eq!(live, convert(&dict, &Request::new(&reading)));
    }
    assert!(session.best().is_none());

    drop(session);
    drop(dict);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn missing_source_files_are_reported() {
    let empty = std::env::temp_dir().join(format!("tsubame-e2e-empty-{}", std::process::id()));
    std::fs::create_dir_all(&empty).unwrap();
    let error = MozcSource::new(&empty).load().unwrap_err().to_string();
    assert!(error.contains("dictionary*.txt"), "{error}");
    std::fs::remove_dir(&empty).unwrap();
    assert!(MozcSource::new(&empty).load().is_err());
}
