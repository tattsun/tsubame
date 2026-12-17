//! Tests of the store itself: importing a dictionary, the files, their
//! limits. Conversion with a user's data is tested next to the converter
//! (`convert/tests_user.rs`).

use std::fmt::Write;
use std::sync::Arc;

use super::UserData;
use super::dictionary::{EntryError, MAX_ENTRIES_PER_READING, MAX_READING_CHARS, UserEntry};
use super::learning::{LearningFileError, MAX_LESSONS};
use crate::Session;
use crate::testutil::mini_dict;

const EXPORT: &str = "\
つばめ\t燕\t名詞\t鳥
つばめ\t燕\t名詞\t同じ項目
すずき\t鈴木\t姓\t
とうきょうたわー\t東京タワー\t固有名詞
ハシル\t奔る\t動詞ラ行五段\tカタカナの読み
きょう\t今日\t抑制単語\t
よろ\tよろしくお願いします\tサジェストのみ\t
めーる\tfoo@example.com\t短縮よみ\t
なぞ\t謎\tなぞの品詞\t
なぞ2\t謎2\tなぞの品詞\t

# comment
読みだけ
\t語\t名詞\t
";

#[test]
fn imports_an_exported_dictionary() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let report = user.import_entries(EXPORT);
    assert_eq!(report.added, 9);
    assert_eq!(report.duplicates, 1);
    assert_eq!(report.invalid_lines, 2);
    assert_eq!(report.over_limit, 0);
    assert_eq!(report.unused, 1);
    assert_eq!(report.suppressions, 1);
    assert_eq!(report.unknown_pos, [("なぞの品詞".to_string(), 2)]);
    assert_eq!(user.entry_count(), 9);
    // The comment of the later duplicate replaced the first one's.
    assert_eq!(user.entries()[0].comment, "同じ項目");
    assert_eq!(user.entries()[3].reading, "はしる");

    let mut session = Session::with_user_data(Arc::clone(&user));
    let mut best = |reading: &str| {
        session.set_reading(reading);
        session.best().unwrap().text
    };
    assert_eq!(best("すずき"), "鈴木");
    assert_eq!(best("とうきょうたわー"), "東京タワー");
    assert_eq!(best("めーる"), "foo@example.com");
    assert_eq!(best("なぞ"), "謎");
    assert_eq!(best("きょう"), "京");
    assert_eq!(best("よろ"), "よろ");

    // Importing the same file again adds nothing.
    let again = user.import_entries(EXPORT);
    assert_eq!(again.added, 0);
    assert_eq!(again.duplicates, 10);
    assert_eq!(user.entry_count(), 9);
}

#[test]
fn the_dictionary_file_round_trips() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    user.import_entries(EXPORT);
    let file = user.dictionary_file();
    let other = UserData::new(Arc::clone(&dict));
    let report = other.load_entries(&file);
    assert_eq!(report.added, 9);
    assert_eq!(report.invalid_lines, 0);
    assert_eq!(other.entries(), user.entries());
    assert_eq!(other.dictionary_file(), file);
    // Loading replaces; importing adds.
    let report = other.load_entries("あ\t亜\t名詞\t\n");
    assert_eq!(report.added, 1);
    assert_eq!(other.entry_count(), 1);
    let mut session = Session::with_user_data(Arc::clone(&other));
    session.set_reading("すずき");
    assert_ne!(session.best().unwrap().text, "鈴木");

    // An export, written with Google Japanese Input's names for two types,
    // is imported with tsubame's.
    let verbs = "いく\t行く\t動詞カ行促音便\t\nとう\t問う\t動詞ワ行ウ音便\t\n";
    other.load_entries(verbs);
    let export = super::dictionary::export_entries(other.entries().iter());
    assert!(!export.contains("促音便\t") && !export.contains("ウ音便\t"));
    let third = UserData::new(Arc::clone(&dict));
    assert_eq!(third.import_entries(&export).added, 2);
    assert_eq!(third.entries(), other.entries());
    assert!(third.dictionary_file().ends_with(verbs));
}

#[test]
fn a_damaged_dictionary_file_loses_only_its_bad_lines() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let damaged = "つばめ\t燕\t名詞\t\n\u{0}\u{1}garbage\nすずき\t鈴木\t姓\nはんぶ";
    let report = user.load_entries(damaged);
    assert_eq!(report.added, 2);
    assert_eq!(report.invalid_lines, 2);
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("きょうは");
    assert_eq!(session.best().unwrap().text, "今日は");
}

#[test]
fn entries_are_refused_not_truncated() {
    let dict = mini_dict();
    let user = UserData::new(dict);
    assert_eq!(UserEntry::new("", "語", "名詞"), Err(EntryError::Empty));
    assert_eq!(
        UserEntry::new("よ\tみ", "語", "名詞"),
        Err(EntryError::ControlCharacter)
    );
    let long = "あ".repeat(200);
    assert_eq!(
        UserEntry::new(&long, "語", "名詞"),
        Err(EntryError::TooLong)
    );
    assert_eq!(user.entry_count(), 0);
    assert_eq!(user.dictionary_revision(), 0);
}

#[test]
fn revisions_follow_changes() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let (g, d, l) = (
        user.generation(),
        user.dictionary_revision(),
        user.learning_revision(),
    );
    user.add_entry(UserEntry::new("つばめ", "燕", "名詞").unwrap())
        .unwrap();
    assert_ne!(user.generation(), g);
    assert_ne!(user.dictionary_revision(), d);
    assert_eq!(user.learning_revision(), l);
    let d = user.dictionary_revision();
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("はし");
    session.commit("箸");
    assert_ne!(user.learning_revision(), l);
    assert_eq!(user.dictionary_revision(), d);
    // A commit that teaches nothing does not ask for the file to be written.
    let l = user.learning_revision();
    session.set_reading("はし");
    session.commit("箸");
    assert_eq!(user.learning_revision(), l);
}

#[test]
fn the_learning_file_round_trips() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    for (reading, text) in [("はし", "箸"), ("てんき", "転機"), ("つばめ", "ツバメ")]
    {
        session.set_reading(reading);
        session.commit(text);
    }
    let file = user.learning_file();
    let other = UserData::new(Arc::clone(&dict));
    assert_eq!(other.load_learning(&file), Ok(user.lesson_count()));
    assert_eq!(other.learning_file(), file);
    let mut session = Session::with_user_data(Arc::clone(&other));
    for (reading, text) in [("はし", "箸"), ("てんき", "転機"), ("つばめ", "ツバメ")]
    {
        session.set_reading(reading);
        assert_eq!(session.best().unwrap().text, text);
    }
}

#[test]
fn a_damaged_learning_file_is_not_used() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("はし");
    session.commit("箸");
    session.set_reading("てんき");
    session.commit("転機");
    let file = user.learning_file();
    let kept = user.learning_file();

    let cut = (0..=file.len() / 2)
        .rev()
        .find(|&at| file.is_char_boundary(at))
        .unwrap();
    let flipped = file.replacen("箸", "橋", 1);
    let damaged: Vec<String> = vec![
        String::new(),
        "not a learning file".to_string(),
        file[..cut].to_string(),
        flipped,
        format!("{file}extra\n"),
        format!("#tsubame-learning\t4{}", &file[file.find('\n').unwrap()..]),
    ];
    for text in &damaged {
        let result = user.load_learning(text);
        assert!(result.is_err(), "{text:?}");
        assert_eq!(user.learning_file(), kept, "unchanged after a refusal");
    }
    assert_eq!(
        user.load_learning("not a learning file"),
        Err(LearningFileError::NotALearningFile)
    );
    // The system dictionary's behaviour, and what was learned, are intact.
    session.clear();
    session.set_reading("きょうは");
    assert_eq!(session.best().unwrap().text, "今日は");
    session.set_reading("はし");
    assert_eq!(session.best().unwrap().text, "箸");
}

#[test]
fn the_store_is_bounded() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    // More lessons than are kept, the later ones weaker.
    let mut file = String::from("#tsubame-learning\t1\n#clock\t0\n");
    let total = MAX_LESSONS + 500;
    for index in 0..total {
        let weight = -(8000 - (index as i32 % 7000));
        writeln!(file, "よみ{index}\t語{index}\t{weight}\t0\t-").unwrap();
    }
    let checksum = crate::dict::fnv1a64(file.as_bytes());
    writeln!(file, "#end\t{total}\t{checksum:016x}").unwrap();
    assert_eq!(user.load_learning(&file), Ok(MAX_LESSONS));
    assert_eq!(user.lesson_count(), MAX_LESSONS);
    // The weakest went: the weights below 1500 each occur twice, so the
    // 500 dropped are those up to 1250.
    let weakest = user
        .learning_file()
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            line.split('\t')
                .nth(2)
                .unwrap()
                .parse::<i32>()
                .unwrap()
                .abs()
        })
        .min()
        .unwrap();
    assert_eq!(weakest, 1251);
    user.clear_learning();
    assert_eq!(user.lesson_count(), 0);
}

/// The test dictionary with tables of conjugation endings, as a build from
/// Mozc's data records them, and the auxiliaries `た` and `ない`. The
/// endings are a few of the real ones; the classes are the test's.
fn conjugating_dict() -> Arc<crate::dict::Dictionary> {
    use crate::dict::source::RawEntry;
    use crate::testutil::{ADJECTIVE, AUXILIARY, VERB, mini_source};
    let mut source = mini_source();
    source.description.push_str(&format!(
        "conj.godan-ra=る,る,{VERB} ら,ら,{VERB} り,り,{VERB} っ,っ,{VERB}\n\
         conj.ichidan=る,る,{VERB} ,,{VERB} れ,れ,{VERB}\n\
         conj.adjective=い,い,{ADJECTIVE} かっ,かっ,{ADJECTIVE} く,く,{ADJECTIVE}\n"
    ));
    for aux in ["た", "ない"] {
        source.entries.push(RawEntry {
            reading: aux.to_string(),
            surface: aux.to_string(),
            left_id: AUXILIARY,
            right_id: AUXILIARY,
            cost: 500,
        });
    }
    let (bytes, _) = crate::dict::builder::compile(source).unwrap();
    Arc::new(crate::dict::Dictionary::from_bytes(bytes).unwrap())
}

#[test]
fn verbs_and_adjectives_conjugate() {
    let dict = conjugating_dict();
    let user = UserData::new(Arc::clone(&dict));
    user.import_entries(
        "ぐぐる\tググる\t動詞ラ行五段\n\
         ばえる\t映える\t動詞一段\n\
         えもい\tエモい\t形容詞\n\
         ぐぐり\tググり\t動詞ラ行五段\n",
    );
    let mut session = Session::with_user_data(Arc::clone(&user));
    let mut best = |reading: &str| {
        session.set_reading(reading);
        session.best().unwrap().text
    };
    assert_eq!(best("ぐぐる"), "ググる");
    assert_eq!(best("ぐぐった"), "ググった");
    assert_eq!(best("ぐぐらない"), "ググらない");
    assert_eq!(best("ばえない"), "映えない");
    assert_eq!(best("ばえれ"), "映えれ");
    assert_eq!(best("えもかった"), "エモかった");
    assert_eq!(best("えもくない"), "エモくない");
    // `ググり` is not a dictionary form: it is converted as written, and
    // makes nothing else.
    assert_eq!(best("ぐぐり"), "ググり");
    assert!(user.read().overlay.find("ぐぐりっ").is_none());
    // Reconversion reads a conjugated form back.
    let read = crate::reverse::reading_of(&dict, Some(&user), "ググった").unwrap();
    assert_eq!(read.reading, "ぐぐった");

    // Removing the entry removes its forms, and only its forms.
    assert_eq!(user.remove_entry("ぐぐる", "ググる"), 1);
    let mut session = Session::with_user_data(Arc::clone(&user));
    let mut best = |reading: &str| {
        session.set_reading(reading);
        session.best().unwrap().text
    };
    assert_ne!(best("ぐぐった"), "ググった");
    assert_eq!(best("ぐぐり"), "ググり");
    assert_eq!(best("えもかった"), "エモかった");
    // Loading a file replaces the forms with the file's.
    user.load_entries("ぐぐる\tググる\t動詞ラ行五段\n");
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("ぐぐった");
    assert_eq!(session.best().unwrap().text, "ググった");
    session.set_reading("えもかった");
    assert_ne!(session.best().unwrap().text, "エモかった");
    user.load_entries("");
    assert_eq!(user.read().overlay.live_nodes(), 0);
}

#[test]
fn without_tables_a_verb_is_converted_as_written() {
    // A dictionary built without Mozc's `cforms.def`.
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    user.add_entry(UserEntry::new("ぐぐる", "ググる", "動詞ラ行五段").unwrap())
        .unwrap();
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("ぐぐる");
    assert_eq!(session.best().unwrap().text, "ググる");
    session.set_reading("ぐぐった");
    assert_ne!(session.best().unwrap().text, "ググった");
}

/// A tiny generator for the mutation test below (xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }
}

/// Damages `bytes` in one of the ways a file gets damaged, or is made up.
fn mutate(rng: &mut Rng, bytes: &mut Vec<u8>) {
    const TOKENS: [&[u8]; 12] = [
        b"\t",
        b"\n",
        b"\r\n",
        b"#",
        b"#end\t",
        b"#clock\t",
        b"-",
        b"w",
        b"4294967296",
        b"-2147483649",
        b"\xef\xbb\xbf",
        b"\xff\xfe",
    ];
    if bytes.is_empty() {
        bytes.extend_from_slice(TOKENS[rng.next(TOKENS.len())]);
        return;
    }
    let at = rng.next(bytes.len());
    match rng.next(8) {
        0 => bytes[at] ^= 1 << rng.next(8),
        1 => bytes[at] = rng.next(256) as u8,
        2 => bytes.truncate(at),
        3 => {
            bytes.remove(at);
        }
        4 => {
            let token = TOKENS[rng.next(TOKENS.len())];
            bytes.splice(at..at, token.iter().copied());
        }
        5 => {
            // A stretch repeated.
            let end = (at + 1 + rng.next(40)).min(bytes.len());
            let copy = bytes[at..end].to_vec();
            bytes.splice(at..at, copy);
        }
        6 => {
            // A stretch removed.
            let end = (at + 1 + rng.next(40)).min(bytes.len());
            bytes.drain(at..end);
        }
        _ => {
            // Two bytes swapped.
            let other = rng.next(bytes.len());
            bytes.swap(at, other);
        }
    }
}

#[test]
fn damaged_files_of_any_shape_are_refused_or_read_and_never_panic() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    assert_eq!(user.import_entries(EXPORT).added, 9);
    let mut session = Session::with_user_data(Arc::clone(&user));
    for (reading, text) in [
        ("きょう", "京"),
        ("てんき", "転機"),
        ("らーめん", "らーめん"),
    ] {
        session.set_reading(reading);
        session.commit(text);
    }
    session.set_reading("ぐぐる");
    session.commit("ググる");
    let learning = user.learning_file().into_bytes();
    let dictionary = user.dictionary_file().into_bytes();
    assert!(user.lesson_count() >= 4);

    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut accepted = 0;
    for round in 0..4000 {
        let mut bytes = if round % 2 == 0 {
            learning.clone()
        } else {
            dictionary.clone()
        };
        for _ in 0..=rng.next(4) {
            mutate(&mut rng, &mut bytes);
        }

        // As the host reads them: both parsers on the same bytes.
        let target = UserData::new(Arc::clone(&dict));
        if let Some(text) = super::dictionary::decode_text(&bytes) {
            let report = target.load_entries(&text);
            assert_eq!(report.added, target.entry_count());
            let (entries, invalid) = super::dictionary::parse_entries(&text);
            assert!(entries.len() >= report.added);
            assert_eq!(invalid.len(), report.invalid_lines);
        }
        if let Ok(text) = std::str::from_utf8(&bytes) {
            match target.load_learning(text) {
                Ok(lessons) => {
                    accepted += 1;
                    assert_eq!(lessons, target.lesson_count());
                }
                Err(_) => assert_eq!(target.lesson_count(), 0),
            }
        }
        // Whatever was loaded, the data converts, and writes files that it
        // reads back to the same thing.
        let mut session = Session::with_user_data(Arc::clone(&target));
        session.set_reading("きょうはいいてんきですね");
        assert!(session.best().is_some());
        let again = UserData::new(Arc::clone(&dict));
        again.load_entries(&target.dictionary_file());
        assert_eq!(again.dictionary_file(), target.dictionary_file());
        if target.lesson_count() > 0 {
            again.load_learning(&target.learning_file()).unwrap();
            assert_eq!(again.learning_file(), target.learning_file());
        }
    }
    // The checksum does its work: damage is noticed. (A mutation can undo
    // itself, or touch nothing that counts, so not never.)
    assert!(
        accepted < 200,
        "{accepted} damaged learning files were accepted"
    );
}

/// A file with as many entries as the dictionary holds, as many under each
/// reading as one may have and each with a part of speech of its own, is
/// imported, loaded, added to and converted with in time: each step
/// searched through the entries of the reading (or the names seen) once
/// per entry, and took minutes under the lock every conversion waits for
/// (security review of 2026-12-12; since the second one, a reading has at
/// most [`MAX_ENTRIES_PER_READING`] entries).
#[test]
fn many_entries_under_one_reading_stay_linear() {
    use super::dictionary::MAX_ENTRIES;
    use std::time::{Duration, Instant};

    let digits: Vec<char> = "あいうえおかきくけこ".chars().collect();
    let mut file = String::new();
    for i in 0..MAX_ENTRIES - 1 {
        let block = i / MAX_ENTRIES_PER_READING;
        let reading = format!("あ{}{}", digits[block / 10 % 10], digits[block % 10]);
        writeln!(file, "{reading}\tw{i}\tp{i}\t").unwrap();
    }
    let dict = mini_dict();
    let user = Arc::new(UserData::new(Arc::clone(&dict)));
    let started = Instant::now();
    let report = user.import_entries(&file);
    assert_eq!(report.added, MAX_ENTRIES - 1);
    assert_eq!(report.unknown_pos.len(), MAX_ENTRIES - 1);
    assert_eq!(user.import_entries(&file).duplicates, MAX_ENTRIES - 1);
    // Duplicates that differ in their comment replace it, all of them.
    let commented = file.replace("\t\n", "\t新しい\n");
    assert_eq!(user.import_entries(&commented).duplicates, MAX_ENTRIES - 1);
    let exported = user.dictionary_file();
    assert_eq!(exported.matches("\t新しい").count(), MAX_ENTRIES - 1);
    let again = UserData::new(Arc::clone(&dict));
    assert_eq!(again.load_entries(&file).added, MAX_ENTRIES - 1);
    assert_eq!(
        user.add_entry(UserEntry::new("あ", "最後", "名詞").unwrap()),
        Ok(true)
    );
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("あい");
    assert!(!session.candidates(10).is_empty());
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(20),
        "importing, loading, adding and converting took {took:?}"
    );
}

/// A file cannot make the store hold more than its limits allow, whether
/// by many words under one reading (each added one was compared with all
/// the others: quadratic time) or by long readings that share nothing
/// (memory, at every start). An entry that is refused leaves nothing
/// behind in the index either.
#[test]
fn many_words_under_one_reading_and_long_readings_have_limits() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut file = String::new();
    for i in 0..MAX_ENTRIES_PER_READING + 5 {
        writeln!(file, "あ\t語{i}\t名詞\t").unwrap();
    }
    // Words under other readings after them still go in.
    file.push_str("い\t井\t名詞\t\nう\t宇\t名詞\t\n");
    let report = user.import_entries(&file);
    assert_eq!(report.added, MAX_ENTRIES_PER_READING + 2);
    assert_eq!(report.over_limit, 5);
    assert_eq!(
        user.add_entry(UserEntry::new("あ", "もう一つ", "名詞").unwrap()),
        Err(EntryError::Full)
    );
    // Another reading is still open.
    assert_eq!(
        user.add_entry(UserEntry::new("い", "語", "名詞").unwrap()),
        Ok(true)
    );

    // Readings of 100 characters each, with a budget of 1,000.
    let user = UserData::new(Arc::clone(&dict));
    user.set_reading_budget(1_000);
    // 96 of one kana, then the number in four kana digits: 100 characters,
    // 300 bytes, the longest reading an entry may have.
    let long = |i: usize| {
        let digits: Vec<char> = "あいうえおかきくけこ".chars().collect();
        let mut reading: String = std::iter::repeat_n('さ', 96).collect();
        for place in [1000, 100, 10, 1] {
            reading.push(digits[i / place % 10]);
        }
        reading
    };
    let mut file = String::new();
    for i in 0..15 {
        writeln!(file, "{}\t語{i}\t名詞\t", long(i)).unwrap();
    }
    let nodes_before = user.read().overlay.nodes.len();
    let report = user.import_entries(&file);
    assert_eq!(report.added + report.over_limit, 15, "{report:?}");
    let total: usize = user
        .entries()
        .iter()
        .map(|e| e.reading.chars().count())
        .sum();
    assert!(total <= 1_000, "{total}");
    assert!(report.over_limit > 0, "{report:?}");
    // The refused ones added no node.
    let after_import = user.read().overlay.nodes.len();
    assert!(
        user.add_entry(UserEntry::new(&long(99), "語", "名詞").unwrap()) == Err(EntryError::Full)
    );
    assert_eq!(user.read().overlay.nodes.len(), after_import);
    assert!(after_import > nodes_before);
    // Removing an entry gives its characters back.
    let first = user.entries()[0].clone();
    assert_eq!(user.remove_entry(&first.reading, &first.word), 1);
    assert_eq!(
        user.add_entry(UserEntry::new(&long(99), "語", "名詞").unwrap()),
        Ok(true)
    );
    // The real budget leaves room for a large ordinary dictionary.
    const { assert!(MAX_READING_CHARS >= 500_000) };
}
