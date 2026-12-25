use std::path::Path;

use super::builder::{BuildError, compile, compile_with};
use super::source::{
    RawEntry, SourceData, parse_mozc_connection, parse_mozc_id_def, parse_mozc_lexicon,
};
use super::special::{Extras, PostalEntry, SpecialEntry};
use super::{CHECKSUM_AT, DictError, Dictionary, HEADER_LEN, TRIE_ROOT, VerifyPart};
use crate::rewrite::Kind;
use crate::testutil::{self, mini_dict, mini_source};

fn entry(reading: &str, surface: &str, left_id: u16, right_id: u16, cost: i16) -> RawEntry {
    RawEntry {
        reading: reading.to_string(),
        surface: surface.to_string(),
        left_id,
        right_id,
        cost,
    }
}

fn source_with(entries: Vec<RawEntry>) -> SourceData {
    SourceData {
        entries,
        ..mini_source()
    }
}

fn surfaces(dict: &Dictionary, reading: &str) -> Vec<String> {
    dict.lookup(reading)
        .map(|id| dict.surface(id).to_string())
        .collect()
}

#[test]
fn round_trips_every_source_entry() {
    let source = mini_source();
    let dict = mini_dict();
    assert_eq!(dict.num_entries() as usize, source.entries.len());
    for raw in &source.entries {
        let found = dict.lookup(&raw.reading).any(|id| {
            let e = dict.entry(id);
            dict.surface(id) == raw.surface
                && e.left_id == raw.left_id
                && e.right_id == raw.right_id
                && e.cost == raw.cost
        });
        assert!(found, "{} / {} not found", raw.reading, raw.surface);
    }
}

#[test]
fn header_fields() {
    let dict = mini_dict();
    assert_eq!(dict.num_classes(), testutil::NUM_CLASSES);
    assert_eq!(dict.bos_right_id(), testutil::BOS);
    assert_eq!(dict.eos_left_id(), testutil::BOS);
    assert_eq!(dict.unknown_id(), testutil::UNKNOWN);
    // とうきょうと is the longest reading.
    assert_eq!(dict.max_key_units(), 6);
    assert!(dict.metadata().contains("format=1"));
    assert!(dict.metadata().contains("source=test"));
    let total: usize = dict.section_sizes().iter().map(|(_, n)| n).sum();
    assert!(total <= dict.byte_len());
}

#[test]
fn trie_lookups() {
    let dict = mini_dict();
    assert_eq!(surfaces(&dict, "きょう").len(), 4);
    assert_eq!(surfaces(&dict, "きょうは"), ["教派"]);
    // Prefixes of readings that are not readings themselves.
    assert!(dict.find("きょ").is_some());
    assert!(dict.lookup("きょ").is_empty());
    // Not in the trie at all.
    assert!(dict.find("ぬ").is_none());
    assert!(dict.lookup("きょうはは").is_empty());
    assert!(dict.lookup("").is_empty());
    assert!(dict.node_entries(TRIE_ROOT).is_empty());
    // Step by step, as the lattice builder does.
    let node = dict.child_char(TRIE_ROOT, 'は').unwrap();
    assert_eq!(dict.node_entries(node).len(), 3);
    let node = dict.child_char(node, 'し').unwrap();
    assert_eq!(dict.node_entries(node).len(), 3);
    let node = dict.child_char(node, 'る').unwrap();
    assert_eq!(dict.node_entries(node).len(), 1);
    assert!(dict.child_char(node, 'る').is_none());
}

#[test]
fn readings_outside_the_bmp_use_two_trie_edges() {
    let dict = mini_dict();
    assert_eq!(surfaces(&dict, "\u{1b001}"), ["え"]);
    assert_eq!(surfaces(&dict, "\u{1b001}き"), ["駅"]);
    // A lone high surrogate is a trie node but never a reading.
    let high = "\u{1b001}".encode_utf16().next().unwrap();
    let node = dict.child(TRIE_ROOT, high).unwrap();
    assert!(dict.node_entries(node).is_empty());
}

#[test]
fn entries_of_a_reading_are_grouped_by_left_id() {
    let dict = mini_dict();
    for reading in ["は", "に", "とり", "わ", "いいてんき"] {
        let ids: Vec<u16> = dict
            .lookup(reading)
            .map(|id| dict.entry(id).left_id)
            .collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(ids, sorted, "{reading}");
    }
    // Within a left id, cheapest first.
    assert_eq!(surfaces(&dict, "きょう"), ["今日", "京", "強", "教"]);
}

#[test]
fn connection_matrix_is_directional() {
    let dict = mini_dict();
    for left in 0..testutil::NUM_CLASSES as u16 {
        for right in 0..testutil::NUM_CLASSES as u16 {
            assert_eq!(
                dict.connection_cost(left, right),
                i32::from(testutil::connection(left, right)),
                "{left} -> {right}"
            );
        }
    }
    assert_ne!(
        dict.connection_cost(testutil::NOUN, testutil::PARTICLE),
        dict.connection_cost(testutil::PARTICLE, testutil::NOUN)
    );
}

#[test]
fn duplicate_entries_keep_the_cheapest() {
    let (bytes, stats) = compile(source_with(vec![
        entry("あ", "亜", 1, 1, 500),
        entry("あ", "亜", 1, 1, 300),
        entry("あ", "亜", 1, 1, 400),
        // Same surface, different class: kept.
        entry("あ", "亜", 2, 2, 900),
    ]))
    .unwrap();
    assert_eq!(stats.source_entries, 4);
    assert_eq!(stats.entries, 2);
    assert_eq!(stats.surfaces, 1);
    let dict = Dictionary::from_bytes(bytes).unwrap();
    dict.verify().unwrap();
    let costs: Vec<i16> = dict.lookup("あ").map(|id| dict.entry(id).cost).collect();
    assert_eq!(costs, [300, 900]);
}

#[test]
fn long_surfaces_use_the_extended_length_prefix() {
    let long = "長".repeat(200); // 600 bytes
    let edge = "a".repeat(255);
    let (bytes, _) = compile(source_with(vec![
        entry("なが", &long, 1, 1, 100),
        entry("なが", &edge, 1, 1, 200),
        entry("なが", "短", 1, 1, 300),
    ]))
    .unwrap();
    let dict = Dictionary::from_bytes(bytes).unwrap();
    dict.verify().unwrap();
    assert_eq!(
        surfaces(&dict, "なが"),
        [long.as_str(), edge.as_str(), "短"]
    );
}

#[test]
fn an_empty_lexicon_still_builds() {
    let (bytes, stats) = compile(source_with(Vec::new())).unwrap();
    assert_eq!(stats.entries, 0);
    assert_eq!(stats.nodes, 1);
    let dict = Dictionary::from_bytes(bytes).unwrap();
    dict.verify().unwrap();
    assert!(dict.lookup("あ").is_empty());
}

#[test]
fn builder_rejects_bad_sources() {
    let bad_class = compile(source_with(vec![entry("あ", "亜", 99, 1, 0)]));
    assert!(matches!(bad_class, Err(BuildError::Parse(_))));
    let empty_reading = compile(source_with(vec![entry("", "亜", 1, 1, 0)]));
    assert!(matches!(empty_reading, Err(BuildError::Parse(_))));
    let mut short_matrix = mini_source();
    short_matrix.connection.pop();
    assert!(matches!(compile(short_matrix), Err(BuildError::Parse(_))));
    let mut bad_unknown = mini_source();
    bad_unknown.unknown_id = 200;
    assert!(matches!(compile(bad_unknown), Err(BuildError::Parse(_))));
}

#[test]
fn builds_are_deterministic() {
    let mut reversed = mini_source();
    reversed.entries.reverse();
    let (a, _) = compile(mini_source()).unwrap();
    let (b, _) = compile(reversed).unwrap();
    assert_eq!(a, b);
}

#[test]
fn open_rejects_damaged_files() {
    let (good, _) = compile(mini_source()).unwrap();

    assert!(matches!(
        Dictionary::from_bytes(Vec::new()),
        Err(DictError::Invalid(_))
    ));
    assert!(Dictionary::from_bytes(good[..HEADER_LEN - 1].to_vec()).is_err());

    let mut bad_magic = good.clone();
    bad_magic[0] = b'X';
    assert!(Dictionary::from_bytes(bad_magic).is_err());

    let mut bad_version = good.clone();
    bad_version[8] = 99;
    let message = Dictionary::from_bytes(bad_version).unwrap_err().to_string();
    assert!(message.contains("version"), "{message}");

    // Truncated or extended files no longer match the recorded length.
    assert!(Dictionary::from_bytes(good[..good.len() - 8].to_vec()).is_err());
    let mut longer = good.clone();
    longer.extend_from_slice(&[0; 8]);
    assert!(Dictionary::from_bytes(longer).is_err());

    // A section pointing outside the file.
    let mut bad_offset = good.clone();
    bad_offset[HEADER_LEN + 8..HEADER_LEN + 16].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(Dictionary::from_bytes(bad_offset).is_err());

    // An out-of-range special id.
    let mut bad_bos = good.clone();
    bad_bos[48..50].copy_from_slice(&500u16.to_le_bytes());
    assert!(Dictionary::from_bytes(bad_bos).is_err());

    // An absurd section count must not overflow or read out of bounds.
    let mut bad_count = good.clone();
    bad_count[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Dictionary::from_bytes(bad_count).is_err());
}

#[test]
fn verify_detects_flipped_bits() {
    let (good, _) = compile(mini_source()).unwrap();
    Dictionary::from_bytes(good.clone())
        .unwrap()
        .verify()
        .unwrap();
    // Flip one bit in the section table, and in two places of the body:
    // opening refuses the file, or verification does.
    for at in [HEADER_LEN + 40, good.len() / 2, good.len() - 20] {
        let mut damaged = good.clone();
        damaged[at] ^= 0x10;
        if let Ok(dict) = Dictionary::from_bytes(damaged) {
            assert!(dict.verify().is_err(), "flip at {at} went unnoticed");
        }
    }
}

/// Whether `file` is refused, on opening or by the checksum alone.
fn refused(file: Vec<u8>) -> bool {
    match Dictionary::from_bytes(file) {
        Ok(dict) => dict.verify_part(VerifyPart::Checksum).is_err(),
        Err(_) => true,
    }
}

/// `file` without its new checksum.
fn with_the_old_checksum_only(mut file: Vec<u8>) -> Vec<u8> {
    file[CHECKSUM_AT..HEADER_LEN].fill(0);
    file
}

#[test]
fn a_new_file_passes_the_check_of_older_readers() {
    let (file, _) = compile(mini_source()).unwrap();
    // A reader that knows only the old checksum checks this, and does not
    // look at the last ten bytes of the header.
    let old = u64::from_le_bytes(file[24..32].try_into().unwrap());
    assert_eq!(old, super::fnv1a64(&file[HEADER_LEN..]));
    assert_eq!(file[8..12], 1u32.to_le_bytes());
    let dict = Dictionary::from_bytes(file).unwrap();
    assert!(!dict.has_old_checksum_only());
    assert_ne!(dict.checksum(), old);
}

#[test]
fn a_file_with_the_old_checksum_only_is_checked_with_it() {
    let (file, _) = compile(mini_source()).unwrap();
    let file = with_the_old_checksum_only(file);
    let dict = Dictionary::from_bytes(file.clone()).unwrap();
    assert!(dict.has_old_checksum_only());
    assert_eq!(dict.checksum(), super::fnv1a64(&file[HEADER_LEN..]));
    dict.verify().unwrap();
    for bit in HEADER_LEN * 8..file.len() * 8 {
        let mut damaged = file.clone();
        damaged[bit / 8] ^= 1 << (bit % 8);
        assert!(refused(damaged), "bit {bit}");
    }
    // One that got something where the new checksum would be, or that lost
    // the old one.
    for at in [24, CHECKSUM_AT, HEADER_LEN - 1] {
        let mut damaged = file.clone();
        damaged[at] ^= 0x10;
        assert!(refused(damaged), "byte {at}");
    }
}

#[test]
fn every_flipped_bit_of_a_file_is_found() {
    // The header's too, which the old checksum does not cover.
    let (file, _) = compile(mini_source()).unwrap();
    for bit in 0..file.len() * 8 {
        let mut damaged = file.clone();
        damaged[bit / 8] ^= 1 << (bit % 8);
        assert!(refused(damaged), "bit {bit}");
    }
}

#[test]
fn damage_in_blocks_is_found() {
    let (file, _) = compile(mini_source()).unwrap();
    for block in [8, 32, 64, 512] {
        for a in 0..file.len() / block {
            let range = a * block..(a + 1) * block;
            for b in a + 1..file.len() / block {
                let mut damaged = file.clone();
                for i in 0..block {
                    damaged.swap(a * block + i, b * block + i);
                }
                assert!(
                    damaged == file || refused(damaged),
                    "blocks {a} and {b} of {block} bytes"
                );
            }
            let mut damaged = file.clone();
            damaged[range.clone()].fill(0);
            // Without its checksum the file is checked with the old one,
            // and nothing is wrong with the rest of it.
            let only_checksum = block == 8 && range.start == CHECKSUM_AT;
            assert!(
                damaged == file || only_checksum || refused(damaged),
                "block {a} of {block} bytes lost"
            );
        }
    }
}

#[test]
fn other_lengths_are_found_even_if_the_header_agrees() {
    let (file, _) = compile(mini_source()).unwrap();
    for file in [file.clone(), with_the_old_checksum_only(file)] {
        let with_length = |mut other: Vec<u8>| {
            let len = other.len() as u64;
            other[16..24].copy_from_slice(&len.to_le_bytes());
            other
        };
        for cut in 1..file.len() - HEADER_LEN {
            let shorter = file[..file.len() - cut].to_vec();
            assert!(refused(shorter.clone()), "{cut} bytes missing");
            assert!(refused(with_length(shorter)), "{cut} bytes missing");
        }
        for more in 1..=64 {
            for byte in [0, 0xff] {
                let mut longer = file.clone();
                longer.resize(file.len() + more, byte);
                assert!(refused(longer.clone()), "{more} bytes too many");
                assert!(refused(with_length(longer)), "{more} bytes too many");
            }
        }
    }
}

#[test]
fn verification_reports_every_part_in_order_and_stops_at_the_first_failure() {
    let (good, _) = compile(mini_source()).unwrap();
    let mut parts = Vec::new();
    Dictionary::from_bytes(good.clone())
        .unwrap()
        .verify_by_part(|part| parts.push(part))
        .unwrap();
    assert_eq!(parts, VerifyPart::ALL);

    let mut damaged = good;
    let last = damaged.len() - 1;
    damaged[last] ^= 0x10;
    let mut parts = Vec::new();
    let result = Dictionary::from_bytes(damaged)
        .unwrap()
        .verify_by_part(|part| parts.push(part));
    assert!(result.is_err());
    assert!(parts.is_empty(), "{parts:?}");
}

#[test]
fn every_part_of_verification_survives_damage_anywhere() {
    // The host runs the parts at the same time, so the checks of structure
    // see a file whose checksum has not been confirmed. Each must return,
    // not panic, whatever byte is damaged.
    let mut extras = Extras::default();
    for (reading, kind, text) in [
        ("ねこ", Kind::Emoji, "🐱"),
        ("ねこ", Kind::Emoticon, "(=^・^=)"),
        ("ほし", Kind::Symbol, "☆"),
    ] {
        extras.special.push(SpecialEntry {
            reading: reading.to_string(),
            kind,
            text: text.to_string(),
        });
    }
    for (code, town) in [(1_000_001, "千代田"), (1_000_002, "皇居外苑")] {
        extras.postal.push(PostalEntry {
            code,
            municipality: "東京都千代田区".to_string(),
            town: town.to_string(),
        });
    }
    let (good, _) = compile_with(mini_source(), &extras).unwrap();
    let dict = Dictionary::from_bytes(good.clone()).unwrap();
    assert!(dict.special_reading_count() > 0 && dict.postal_row_count() > 0);
    assert!(!dict.reverse_index().is_empty());
    dict.verify().unwrap();
    let mut failed = 0;
    for at in HEADER_LEN..good.len() {
        for flip in [0x01, 0x80, 0xff] {
            let mut damaged = good.clone();
            damaged[at] ^= flip;
            let Ok(dict) = Dictionary::from_bytes(damaged) else {
                continue;
            };
            for part in VerifyPart::ALL {
                if part != VerifyPart::Checksum && dict.verify_part(part).is_err() {
                    failed += 1;
                }
            }
        }
    }
    // Damage is seen by the structure checks too, not only by the checksum.
    assert!(failed > 0);
}

#[test]
fn opens_a_memory_mapped_file() {
    let path = std::env::temp_dir().join(format!(
        "tsubame-dict-test-{}-{:?}.dic",
        std::process::id(),
        std::thread::current().id()
    ));
    let stats = super::builder::build_to_file(mini_source(), &path).unwrap();
    {
        let dict = Dictionary::open(&path).unwrap();
        dict.verify().unwrap();
        assert_eq!(dict.byte_len(), stats.bytes);
        assert_eq!(surfaces(&dict, "きょうは"), ["教派"]);
    }
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(Dictionary::open(&path), Err(DictError::Io(_))));
}

#[test]
fn parses_mozc_lexicon_lines() {
    let text = "きょう\t10\t11\t3000\t今日\n\
                あばんしあ\t1\t1\t9281\tアヴァンシア\tSPELLING_CORRECTION\n\
                \n\
                は\t2\t2\t500\tは\n";
    let mut entries = Vec::new();
    parse_mozc_lexicon(text, Path::new("d.txt"), &mut entries).unwrap();
    assert_eq!(
        entries,
        [
            entry("きょう", "今日", 10, 11, 3000),
            entry("は", "は", 2, 2, 500)
        ]
    );
    for bad in [
        "きょう\t10\t11\t3000\n",
        "きょう\tx\t11\t3000\t今日\n",
        "きょう\t1\t1\t99999\t今日\n",
    ] {
        let error = parse_mozc_lexicon(bad, Path::new("d.txt"), &mut entries).unwrap_err();
        assert!(error.to_string().contains("d.txt:1"), "{error}");
    }
}

#[test]
fn parses_mozc_connection_matrix() {
    // Row = left word's right id, column = right word's left id.
    let (count, matrix) = parse_mozc_connection("2\n0\n10\n20\n30\n", Path::new("c.txt")).unwrap();
    assert_eq!(count, 2);
    assert_eq!(matrix, [0, 10, 20, 30]);
    assert!(parse_mozc_connection("2\n0\n10\n20\n", Path::new("c.txt")).is_err());
    assert!(parse_mozc_connection("x\n", Path::new("c.txt")).is_err());
    assert!(parse_mozc_connection("1\nabc\n", Path::new("c.txt")).is_err());
    assert!(parse_mozc_connection("", Path::new("c.txt")).is_err());
}

#[test]
fn finds_special_classes_in_mozc_id_def() {
    let text = "0 BOS/EOS,*,*,*,*,*,*\n\
                1 その他,間投,*,*,*,*,*\n\
                2 名詞,サ変接続,*,*,*,*,*\n\
                3 名詞,サ変接続,*,*,*,*,話\n";
    assert_eq!(
        parse_mozc_id_def(text, Path::new("id.def")).unwrap(),
        (0, 2)
    );
    assert!(parse_mozc_id_def("0 BOS/EOS,*\n", Path::new("id.def")).is_err());
    assert!(parse_mozc_id_def("nonsense\n", Path::new("id.def")).is_err());
}

#[test]
fn records_the_kind_of_each_class_and_the_parts_of_speech() {
    use super::class::{DEPENDENT, FUNCTION, NUMBER, PERSON, PREFIX, PROPER};
    use super::source::parse_mozc_class_info;

    // Lines as Mozc's id.def has them.
    let id_def = "\
0 BOS/EOS,*,*,*,*,*,*
1 名詞,一般,*,*,*,*,*
2 助詞,格助詞,一般,*,*,*,が
3 助動詞,*,*,*,特殊・デス,基本形,です
4 動詞,自立,*,*,五段動詞,基本形,*
5 動詞,自立,*,*,五段動詞,連用形,*
6 動詞,非自立,*,*,一段,基本形,*
7 名詞,数,アラビア数字,*,*,*,*
8 接頭詞,名詞接続,*,*,*,*,*
9 名詞,接尾,助数詞,*,*,*,*
10 記号,句点,*,*,*,*,*
11 名詞,サ変接続,*,*,*,*,*
12 名詞,一般,*,*,*,*,二つ目
13 名詞,固有名詞,地域,一般,*,*,*
14 名詞,固有名詞,人名,姓,*,*,*
";
    let (flags, lines) = parse_mozc_class_info(id_def, Path::new("id.def"), 16).unwrap();
    assert_eq!(
        flags,
        [
            0,
            0,
            DEPENDENT | FUNCTION,
            DEPENDENT | FUNCTION,
            0,
            0,
            DEPENDENT,
            NUMBER,
            PREFIX,
            DEPENDENT,
            DEPENDENT,
            0,
            0,
            PROPER,
            PROPER | PERSON,
            // Not listed: an ordinary word.
            0,
        ]
    );
    // The first class whose name starts as the part of speech does; verbs
    // map to the dictionary form, not to the first form listed.
    assert_eq!(
        lines,
        "pos.noun=1\npos.family-name=14\npos.place=13\npos.suru-noun=11\npos.number=7\n\
         pos.prefix=8\npos.counter=9\npos.verb-godan=4\n"
    );
    for bad in ["x 名詞", "70000 名詞", "16 名詞,一般", "名詞"] {
        assert!(
            matches!(
                parse_mozc_class_info(bad, Path::new("id.def"), 16),
                Err(BuildError::Parse { .. })
            ),
            "{bad}"
        );
    }

    // Through a compiled dictionary.
    let dict = mini_dict();
    assert!(dict.has_class_flags());
    assert_eq!(dict.class_flags(testutil::PARTICLE), DEPENDENT | FUNCTION);
    assert_eq!(dict.class_flags(testutil::NOUN), 0);
    assert_eq!(dict.class_flags(u16::MAX), 0);
    assert_eq!(dict.pos_class("noun"), Some(testutil::NOUN));
    assert_eq!(dict.pos_class("verb-godan"), Some(testutil::VERB));
    assert_eq!(dict.pos_class("person"), None);
    assert_eq!(dict.pos_class(""), None);

    // A dictionary that says nothing about its classes opens, and every
    // class is an ordinary word.
    let mut plain = mini_source();
    plain.class_flags = Vec::new();
    plain.description = "source=test\npos.noun=9999\npos.person=x\n".to_string();
    let (bytes, _) = compile(plain).unwrap();
    let dict = Dictionary::from_bytes(bytes).unwrap();
    dict.verify().unwrap();
    assert!(!dict.has_class_flags());
    assert_eq!(dict.class_flags(testutil::PARTICLE), 0);
    // A class id that is not one of the dictionary's is not a mapping.
    assert_eq!(dict.pos_class("noun"), None);
    assert_eq!(dict.pos_class("person"), None);

    // One flag per class, or none at all.
    let mut short = mini_source();
    short.class_flags.pop();
    assert!(compile(short).is_err());
}

#[test]
fn the_classes_are_named_by_a_hash_of_id_def() {
    use super::source::class_table_id;
    let id_def = "0 BOS/EOS,*,*,*,*,*,*\n1 名詞,一般,*,*,*,*,*\n";
    let same = class_table_id(id_def);
    assert_eq!(same.len(), 16);
    // Line endings and blank lines do not change what the ids mean.
    assert_eq!(
        class_table_id("0 BOS/EOS,*,*,*,*,*,*\r\n\r\n1 名詞,一般,*,*,*,*,*\r\n"),
        same
    );
    // A class renamed or renumbered does.
    assert_ne!(
        class_table_id("0 BOS/EOS,*,*,*,*,*,*\n1 名詞,固有名詞,*,*,*,*,*\n"),
        same
    );
    assert_ne!(
        class_table_id("0 BOS/EOS,*,*,*,*,*,*\n2 名詞,一般,*,*,*,*,*\n"),
        same
    );

    assert_eq!(mini_dict().class_table(), Some("test-classes"));
    let mut plain = mini_source();
    plain.description = "source=test\n".to_string();
    let (bytes, _) = compile(plain).unwrap();
    assert_eq!(Dictionary::from_bytes(bytes).unwrap().class_table(), None);
}

#[test]
fn conjugation_tables_come_from_cforms_and_id_def() {
    use super::Ending;
    use super::source::parse_mozc_conjugations;
    // Lines as Mozc writes them; the ids are made up.
    let id_def = "\
        1 動詞,自立,*,*,五段動詞,基本形,*\n\
        2 動詞,自立,*,*,五段動詞,未然形,*\n\
        3 動詞,自立,*,*,五段動詞,連用タ接続,*\n\
        4 動詞,自立,*,*,五段・カ行促音便,基本形,行く\n\
        5 動詞,自立,*,*,五段・カ行促音便,連用タ接続,行く\n\
        6 動詞,自立,*,*,一段,基本形,*\n\
        7 動詞,自立,*,*,一段,未然形,*\n\
        0 動詞,自立,*,*,カ変・来ル,連用形,*\n";
    let cforms = "# a comment\n\
        五段・ラ行\t基本形\tる\tる\tる\n\
        五段・ラ行\t未然形\tら\tら\tら\n\
        五段・ラ行\t未然特殊\tん\tん\tん\n\
        五段・ラ行\t連用タ接続\tっ\tっ\tっ\n\
        五段・カ行促音便\t基本形\tく\tく\tく\n\
        五段・カ行促音便\t連用タ接続\tっ\tっ\tっ\n\
        一段\t基本形\tる\tる\tる\n\
        一段\t未然形\t*\t*\t*\n\
        カ変・来ル\t基本形\t来る\tくる\tくる\n\
        カ変・来ル\t連用形\t来\tき\tき\n";
    let lines = parse_mozc_conjugations(cforms, Path::new("cforms.def"), id_def).unwrap();
    // A form without a class (未然特殊) is left out, and so is a type whose
    // dictionary form has none (カ変). The 促音便 classes are `行く`'s.
    assert_eq!(
        lines,
        "conj.godan-ka-tsu=く,く,4 っ,っ,5\n\
         conj.godan-ra=る,る,1 ら,ら,2 っ,っ,3\n\
         conj.ichidan=る,る,6 ,,7\n"
    );
    // A dictionary form that does not end as tsubame expects is an error.
    let wrong = "五段・ラ行\t基本形\tれ\tれ\tれ\n";
    assert!(matches!(
        parse_mozc_conjugations(wrong, Path::new("cforms.def"), id_def),
        Err(BuildError::Parse { .. })
    ));
    assert!(parse_mozc_conjugations("五段・ラ行\t基本形\n", Path::new("c"), id_def).is_err());

    // Through a compiled dictionary.
    let mut source = mini_source();
    source.description.push_str(&lines);
    source
        .description
        .push_str("conj.godan-sa=す,す,99\nconj.godan-ta=つ,つ\n");
    let (bytes, _) = compile(source).unwrap();
    let dict = Dictionary::from_bytes(bytes).unwrap();
    let ending = |value: &str, key: &str, class| Ending {
        value: value.into(),
        key: key.into(),
        class,
    };
    assert_eq!(
        dict.conjugation("ichidan"),
        Some(vec![ending("る", "る", 6), ending("", "", 7)])
    );
    assert_eq!(dict.conjugation("godan-ra").unwrap().len(), 3);
    assert_eq!(dict.conjugation("kahen"), None);
    // A class the dictionary does not have, a field missing.
    assert_eq!(dict.conjugation("godan-sa"), None);
    assert_eq!(dict.conjugation("godan-ta"), None);
}
