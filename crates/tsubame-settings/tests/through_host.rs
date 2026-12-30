//! The model through a real engine host running in the test process: what
//! the windows do, without the windows. Runs on every platform.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use tsubame_core::RomajiTable;
use tsubame_core::{DictionarySource, MozcSource, UserEntry, build_to_file};
use tsubame_frontend::keymap::Preset;
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientOptions};
use tsubame_ipc::logon::Logon;
use tsubame_ipc::proto::{EngineState, Want};
use tsubame_ipc::settings::{
    DEFAULT_KEYS_PRESET, INPUT_METHOD, KEYS_PRESET, KEYS_TABLE, LIVE, LIVE_ENTER, LIVE_POLICY,
    LIVE_PRESET, PRIVATE, PRIVATE_ENDED, ROMAJI_TABLE, SUGGEST_COUNT, SUGGEST_HIDDEN,
    SUGGEST_HISTORY, SUGGEST_SHOW,
};
use tsubame_ipc::transport::Endpoint;
use tsubame_settings::dictionary::{Column, DictionaryTool, EditError};
use tsubame_settings::host::{HostError, UserDataHost, connect};
use tsubame_settings::import::Import;
use tsubame_settings::learned::{Column as ListColumn, LearnedList, List, Mark};
use tsubame_settings::settings::{Action, Choice, Count, Item, ModelSafety, Settings, Toggle};
use tsubame_settings::table::{self, ExportError, InUse, Preview, Report, Table};
use tsubame_settings::word::{Registered, WordForm};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A host with its own endpoint, dictionary and user data directory, all in
/// a scratch directory that is removed at the end.
struct Rig {
    dir: PathBuf,
    endpoint: Endpoint,
    _host: Host,
}

impl Rig {
    fn new() -> Rig {
        Rig::with_user_data(true)
    }

    fn with_user_data(user_data: bool) -> Rig {
        Rig::with(user_data, None)
    }

    /// `logon`: the sign-in the host runs in, which it knows on Windows.
    fn with(user_data: bool, logon: Option<Logon>) -> Rig {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let dir = socket_base().join(format!("tss{pid}x{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        let endpoint = Endpoint::new()
            .with_instance(&format!("s{pid}x{n}"))
            .unwrap()
            .with_base_dir(&dir);
        let dictionary = dir.join("mini.dic");
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini");
        let data = MozcSource::new(fixture).load().expect("the fixture loads");
        build_to_file(data, &dictionary).expect("the fixture compiles");
        let mut options = HostOptions::new(endpoint.clone(), &dictionary);
        if user_data {
            options.user_data.dir = Some(dir.join("user"));
            options.user_data.save_interval = Duration::from_millis(20);
        }
        options.logon = logon;
        let host = Host::start(options).expect("the host starts");
        assert_eq!(
            host.wait_until_warm(Duration::from_secs(30)),
            EngineState::Ready
        );
        Rig {
            dir,
            endpoint,
            _host: host,
        }
    }

    fn client(&self) -> Client {
        connect(&self.endpoint).expect("the model connects")
    }

    /// Another client of the same host, as a frontend would be, but one
    /// that waits as long as a busy machine needs: the default deadlines are
    /// for a user who is typing.
    fn typist(&self) -> Client {
        let options = ClientOptions {
            call_timeout: Duration::from_secs(20),
            connect_timeout: Duration::from_secs(20),
            ..ClientOptions::default()
        };
        Client::connect(&self.endpoint, options).expect("a client connects")
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Where the rigs put their directories, which hold the host's
/// sockets. A Unix socket's path must be shorter than 104 bytes on macOS
/// (108 on Linux), and the transport adds a directory and a file name of
/// its own below it. macOS's per-user temporary directory takes about half
/// of that by itself, so they use `/tmp` there.
fn socket_base() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    }
}

fn entry(reading: &str, word: &str, pos: &str) -> UserEntry {
    UserEntry::new(reading, word, pos).unwrap()
}

fn words(host: &Client) -> Vec<(String, String, String, String)> {
    let mut all: Vec<_> = host
        .entries()
        .unwrap()
        .into_iter()
        .map(|e| (e.reading, e.word, e.pos, e.comment))
        .collect();
    all.sort();
    all
}

/// Private mode that ended without the user switching it off is said until
/// the window has said it; what the user does with it says enough itself.
#[test]
fn the_settings_say_once_that_private_mode_ended() {
    let rig = Rig::with(
        true,
        Some(Logon {
            id: 1,
            started: 1_766_406_720,
        }),
    );
    let host = rig.client();
    let typist = rig.typist();
    let mut settings = Settings::new();
    settings.refresh(&host);
    assert!(!settings.private_mode_ended());
    let ended = || typist.setting(PRIVATE_ENDED).unwrap().value;

    // An application that had it on with the host before says so.
    typist.set_setting(PRIVATE_ENDED, "lost").unwrap();
    settings.refresh(&host);
    assert!(settings.private_mode_ended());
    typist.set_setting(PRIVATE_ENDED, "lost-noted").unwrap();
    settings.refresh(&host);
    assert!(settings.private_mode_ended(), "seen in a list, not here");
    settings.private_mode_end_seen(&host);
    assert_eq!(ended(), "no");
    settings.refresh(&host);
    assert!(!settings.private_mode_ended());

    settings.set(&host, Toggle::PrivateMode, true).unwrap();
    assert!(!settings.private_mode_ended());
    settings.unreachable(HostError::NotRunning);
    assert!(!settings.private_mode_ended());
}

#[test]
fn the_settings_show_and_change_what_the_host_has() {
    let rig = Rig::new();
    let host = rig.client();
    let mut settings = Settings::new();
    settings.refresh(&host);
    assert_eq!(settings.error(), None);
    assert_eq!(settings.toggle(Toggle::Learning), Some(true));
    assert_eq!(settings.count(Count::Entries), Some(0));

    // Teach the host something, through an ordinary connection.
    let typist = rig.typist();
    let composition = typist.set_reading("かんじ", Want::top(8)).unwrap();
    let second = composition
        .candidates
        .iter()
        .map(|c| c.text.clone())
        .nth(1)
        .expect("the fixture has two spellings of かんじ");
    typist.commit(&second).unwrap();
    settings.refresh(&host);
    assert!(settings.count(Count::Lessons).unwrap() > 0);

    settings.set(&host, Toggle::Learning, false).unwrap();
    assert_eq!(settings.toggle(Toggle::Learning), Some(false));
    assert!(
        !UserDataHost::status(&host).unwrap().learning,
        "the host has it, not only the window"
    );
    settings.set(&host, Toggle::Learning, true).unwrap();
    assert_eq!(settings.toggle(Toggle::Learning), Some(true));

    // Private mode is the host's setting: another connection sees it.
    let private = |client: &Client| client.setting(PRIVATE).unwrap().value;
    assert_eq!(settings.toggle(Toggle::PrivateMode), Some(false));
    settings.set(&host, Toggle::PrivateMode, true).unwrap();
    assert_eq!(settings.toggle(Toggle::PrivateMode), Some(true));
    assert_eq!(private(&typist), "on");
    settings.set(&host, Toggle::PrivateMode, false).unwrap();
    assert_eq!(private(&typist), "off");

    // So is the key preset, which the window lists by the setting's values.
    let presets = Choice::KeyPreset.values();
    assert_eq!(presets[0], "ms-ime");
    let default = presets.iter().position(|p| *p == DEFAULT_KEYS_PRESET);
    assert_eq!(settings.choice(Choice::KeyPreset), default);
    let atok = presets.iter().position(|p| *p == "atok").unwrap();
    settings.choose(&host, Choice::KeyPreset, atok).unwrap();
    assert_eq!(settings.choice(Choice::KeyPreset), Some(atok));
    assert_eq!(typist.setting(KEYS_PRESET).unwrap().value, "atok");
    assert_eq!(
        settings.choose(&host, Choice::KeyPreset, presets.len()),
        Err(HostError::Refused)
    );
    settings.choose(&host, Choice::KeyPreset, 0).unwrap();
    assert_eq!(typist.setting(KEYS_PRESET).unwrap().value, "ms-ime");

    // This host was started without the neural lane, and says so.
    assert_eq!(
        settings.neural().map(|n| n.state),
        Some(tsubame_ipc::proto::NeuralState::Off)
    );
    assert_eq!(
        settings.lane(),
        tsubame_settings::settings::LaneSummary::Off
    );

    assert!(Settings::confirmation(Action::ClearLearning).is_some());
    settings.run(&host, Action::ClearLearning).unwrap();
    assert_eq!(settings.count(Count::Lessons), Some(0));
}

/// Live conversion's switch and two of its settings, as `tsubame live on`,
/// `tsubame live preset` and `tsubame live enter` change them: another
/// connection sees them, and choosing a preset drops a policy in full that
/// would hide it.
#[test]
fn live_conversion_is_switched_on_and_its_settings_chosen() {
    let rig = Rig::new();
    let host = rig.client();
    let typist = rig.typist();
    let value = |name: &str| typist.setting(name).unwrap().value;
    // This user switched it off (a user who never chose has it on: see
    // `a_user_who_never_chose_sees_live_conversion_on`).
    typist.set_setting(LIVE, "off").unwrap();
    let mut settings = Settings::new();
    settings.refresh(&host);
    let live = Item::Toggle(Toggle::LiveConversion);
    assert!(settings.enabled(live));
    // Off as switched; the default preset and Enter come first.
    assert_eq!(settings.toggle(Toggle::LiveConversion), Some(false));
    assert_eq!(settings.choice(Choice::LivePreset), Some(0));
    assert_eq!(Choice::LivePreset.values()[0], "steady");
    assert_eq!(settings.choice(Choice::LiveEnter), Some(0));
    assert_eq!(Choice::LiveEnter.values()[0], "twice");

    settings.set(&host, Toggle::LiveConversion, true).unwrap();
    assert_eq!(settings.toggle(Toggle::LiveConversion), Some(true));
    assert_eq!(value(LIVE), "on");
    assert!(typist.live_status().unwrap().enabled);

    // A policy in full, set on the command line, goes when a preset is
    // chosen here; the other choices leave it.
    typist.set_setting(LIVE_POLICY, "calm,pause=500").unwrap();
    settings.refresh(&host);
    let convert = Choice::LiveEnter
        .values()
        .iter()
        .position(|v| *v == "convert")
        .unwrap();
    settings.choose(&host, Choice::LiveEnter, convert).unwrap();
    assert_eq!(settings.choice(Choice::LiveEnter), Some(convert));
    assert_eq!(value(LIVE_ENTER), "convert");
    assert_eq!(value(LIVE_POLICY), "calm,pause=500");
    let eager = Choice::LivePreset
        .values()
        .iter()
        .position(|v| *v == "eager")
        .unwrap();
    settings.choose(&host, Choice::LivePreset, eager).unwrap();
    assert_eq!(settings.choice(Choice::LivePreset), Some(eager));
    assert_eq!(value(LIVE_PRESET), "eager");
    assert_eq!(value(LIVE_POLICY), "");
    assert!(typist.live_status().unwrap().policy.starts_with("eager"));

    settings.set(&host, Toggle::LiveConversion, false).unwrap();
    assert_eq!(value(LIVE), "off");
    assert!(!typist.live_status().unwrap().enabled);
}

/// The input method and the suggestion settings, as `tsubame settings set`
/// changes them: another connection sees them. The input history is
/// counted, and forgotten.
#[test]
fn the_input_method_and_the_suggestions_are_chosen_and_the_history_forgotten() {
    let rig = Rig::new();
    let host = rig.client();
    let typist = rig.typist();
    let value = |name: &str| typist.setting(name).unwrap().value;
    let index =
        |choice: Choice, value: &str| choice.values().iter().position(|v| *v == value).unwrap();
    let mut settings = Settings::new();
    settings.refresh(&host);

    // Romaji input first; kana input is the host's setting once chosen.
    assert_eq!(settings.choice(Choice::InputMethod), Some(0));
    assert_eq!(Choice::InputMethod.values()[0], "romaji");
    assert!(settings.enabled(Item::Choice(Choice::InputMethod)));
    let kana = index(Choice::InputMethod, "kana");
    settings.choose(&host, Choice::InputMethod, kana).unwrap();
    assert_eq!(settings.choice(Choice::InputMethod), Some(kana));
    assert_eq!(value(INPUT_METHOD), "kana");
    settings.choose(&host, Choice::InputMethod, 0).unwrap();
    assert_eq!(value(INPUT_METHOD), "romaji");

    // The suggestions' defaults: on, five, from the first kana, from both
    // sources.
    assert_eq!(settings.toggle(Toggle::Suggest), Some(true));
    assert_eq!(
        settings.choice(Choice::SuggestCount),
        Some(index(Choice::SuggestCount, "5"))
    );
    assert_eq!(settings.choice(Choice::SuggestMinChars), Some(0));
    assert_eq!(settings.toggle(Toggle::SuggestHistory), Some(true));
    assert_eq!(settings.toggle(Toggle::SuggestDictionary), Some(true));
    let count = Item::Choice(Choice::SuggestCount);
    let history = Item::Toggle(Toggle::SuggestHistory);
    assert!(settings.enabled(count) && settings.enabled(history));

    // Off, what is suggested cannot be chosen; the history can still be
    // forgotten.
    settings.set(&host, Toggle::Suggest, false).unwrap();
    assert_eq!(value(SUGGEST_SHOW), "off");
    assert!(!settings.enabled(count) && !settings.enabled(history));
    assert!(settings.enabled(Item::Action(Action::ClearHistory)));
    settings.set(&host, Toggle::Suggest, true).unwrap();
    assert_eq!(value(SUGGEST_SHOW), "on");

    let nine = index(Choice::SuggestCount, "9");
    settings.choose(&host, Choice::SuggestCount, nine).unwrap();
    assert_eq!(value(SUGGEST_COUNT), "9");
    settings.set(&host, Toggle::SuggestHistory, false).unwrap();
    assert_eq!(value(SUGGEST_HISTORY), "off");
    settings.set(&host, Toggle::SuggestHistory, true).unwrap();

    // What is committed goes into the history, which is counted, never
    // read; clearing it, after asking, empties it.
    assert_eq!(settings.count(Count::History), Some(0));
    let composition = typist.set_reading("かんじ", Want::top(8)).unwrap();
    typist.commit(&composition.candidates[0].text).unwrap();
    settings.refresh(&host);
    assert!(settings.count(Count::History).unwrap() > 0);
    assert!(Settings::confirmation(Action::ClearHistory).is_some());
    settings.run(&host, Action::ClearHistory).unwrap();
    assert_eq!(settings.count(Count::History), Some(0));
    assert_eq!(typist.suggestion_status().unwrap().history, 0);
}

/// The romaji table: what is in use, a file described before it is used,
/// used, written to a file and read back, refused by the host when it
/// could hang a key, and the built-in table again.
#[test]
fn a_romaji_table_is_described_used_written_and_reset() {
    let rig = Rig::new();
    let host = rig.client();
    let typist = rig.typist();
    let builtin = RomajiTable::default_table();
    assert_eq!(
        table::in_use(&host, Table::Romaji),
        Ok(InUse::BuiltInRomaji {
            rules: builtin.len()
        })
    );
    // With none of the user's, the built-in one is written.
    assert_eq!(
        table::export_text(&host, Table::Romaji),
        Ok(builtin.to_user_tsv())
    );

    let text = "zq\tねこ\nka\tカ\nno tab here\n";
    let preview = Preview::romaji(text.to_string());
    assert!(preview.usable());
    let Report::Romaji(report) = preview.report() else {
        panic!("a romaji report")
    };
    assert_eq!((report.rules, report.skipped), (2, 1));
    // Nothing is changed until it is used.
    assert_eq!(typist.setting(ROMAJI_TABLE).unwrap().value, "");
    preview.apply(&host).unwrap();
    assert_eq!(typist.setting(ROMAJI_TABLE).unwrap().value, text);
    assert_eq!(
        table::in_use(&host, Table::Romaji),
        Ok(InUse::OwnRomaji { rules: 2 })
    );
    assert_eq!(
        typist.input("zqka", Want::top(1)).unwrap().reading,
        "ねこカ"
    );
    typist.cancel().unwrap();

    let file = rig.dir.join("romantable.txt");
    assert_eq!(table::export(&host, Table::Romaji, &file), Ok(3));
    assert_eq!(table::read(&file, Table::Romaji).as_deref(), Ok(text));

    // A table that could hang a key is not sent; and if it were, the host
    // would refuse it. The table in use stays.
    let hanging = "ka\tか\nn\tん\tnn\n";
    let refused = Preview::romaji(hanging.to_string());
    assert!(!refused.usable());
    assert_eq!(refused.apply(&host), Err(HostError::Refused));
    assert_eq!(
        UserDataHost::set_setting(&host, ROMAJI_TABLE, hanging),
        Err(HostError::Refused)
    );
    assert_eq!(typist.setting(ROMAJI_TABLE).unwrap().value, text);

    table::reset(&host, Table::Romaji).unwrap();
    assert_eq!(typist.setting(ROMAJI_TABLE).unwrap().value, "");
    assert_eq!(typist.input("ka", Want::top(1)).unwrap().reading, "か");
}

/// The user's key table: laid over the preset chosen, or used alone (the
/// preset becomes `none`), written to a file, and reset with the preset,
/// as `tsubame keys reset` does.
#[test]
fn a_key_table_is_laid_over_the_preset_or_used_alone() {
    let rig = Rig::new();
    let host = rig.client();
    let typist = rig.typist();
    let value = |name: &str| typist.setting(name).unwrap().value;
    assert_eq!(
        table::in_use(&host, Table::Keys),
        Ok(InUse::Keys {
            preset: Preset::default(),
            lines: 0
        })
    );
    assert_eq!(
        table::export_text(&host, Table::Keys),
        Err(ExportError::Nothing)
    );

    host.set_setting(KEYS_PRESET, "atok").unwrap();
    let text = "status\tkey\tcommand\nComposition\tCtrl k\tCommit\nComposition\tCtrl j\tFlyAway\n";
    let over = Preview::keys(text.to_string(), Preset::Atok, false);
    let Report::Keys(report) = over.report() else {
        panic!("a key report")
    };
    assert_eq!((report.own, report.left_out.len()), (1, 1));
    over.apply(&host).unwrap();
    assert_eq!(value(KEYS_TABLE), text);
    assert_eq!(value(KEYS_PRESET), "atok");
    assert_eq!(
        table::in_use(&host, Table::Keys),
        Ok(InUse::Keys {
            preset: Preset::Atok,
            lines: 3
        })
    );
    assert_eq!(table::export_text(&host, Table::Keys).as_deref(), Ok(text));

    Preview::keys(text.to_string(), Preset::Atok, true)
        .apply(&host)
        .unwrap();
    assert_eq!(value(KEYS_PRESET), "none");

    table::reset(&host, Table::Keys).unwrap();
    assert_eq!(value(KEYS_TABLE), "");
    assert_eq!(value(KEYS_PRESET), DEFAULT_KEYS_PRESET);
}

#[test]
fn a_host_without_user_data_or_no_host_at_all_is_reported() {
    let rig = Rig::with_user_data(false);
    let host = rig.client();
    let mut settings = Settings::new();
    settings.refresh(&host);
    assert_eq!(settings.error(), Some(HostError::NoUserData));
    assert_eq!(settings.toggle(Toggle::Learning), None);
    // The user's settings are the defaults there, and cannot be changed:
    // shown, but not offered.
    assert_eq!(settings.toggle(Toggle::PrivateMode), Some(false));
    assert!(!settings.enabled(tsubame_settings::settings::Item::Toggle(
        Toggle::PrivateMode
    )));
    let default = Choice::KeyPreset
        .values()
        .iter()
        .position(|p| *p == DEFAULT_KEYS_PRESET);
    assert_eq!(settings.choice(Choice::KeyPreset), default);
    assert!(!settings.enabled(tsubame_settings::settings::Item::Choice(Choice::KeyPreset)));
    // Nor are the tables, nor the input history, which it does not keep,
    // nor the lists of what was learned.
    assert!(!settings.enabled(Item::Action(Action::RomajiTable)));
    assert!(!settings.enabled(Item::Action(Action::ClearHistory)));
    assert_eq!(settings.count(Count::History), None);
    assert!(!settings.enabled(Item::Action(Action::ShowLearned(List::Spellings))));
    assert_eq!(settings.learned(List::Spellings), None);
    let mut list = LearnedList::new(List::Spellings);
    assert_eq!(list.load(&host), Err(HostError::NoUserData));
    assert_eq!(
        Preview::romaji("ka\tか\n".to_string()).apply(&host),
        Err(HostError::NoUserData)
    );
    assert_eq!(
        settings.set(&host, Toggle::PrivateMode, true),
        Err(HostError::NoUserData)
    );
    let form = WordForm::from_selection("ツバメ");
    assert!(matches!(
        form.register(&host),
        Err(tsubame_settings::word::RegisterError::Host(
            HostError::NoUserData
        ))
    ));

    let nowhere = Endpoint::new()
        .with_instance("nobody-serves-this")
        .unwrap()
        .with_base_dir(rig.dir.join("empty"));
    assert_eq!(connect(&nowhere).err(), Some(HostError::NotRunning));
}

/// The page 「覚えたこと」 and its lists, through the host: the sizes, the
/// rows the last used first, a search, and forgetting rows (the conversion
/// is the dictionary's again; that it lasts is the host's tests').
#[test]
fn what_was_learned_is_listed_searched_and_forgotten() {
    let rig = Rig::new();
    let host = rig.client();
    let typist = rig.typist();
    let first = |reading: &str| {
        let text = typist.set_reading(reading, Want::BEST).unwrap().candidates[0]
            .text
            .clone();
        typist.cancel().unwrap();
        text
    };
    let dictionarys = first("ねこ");
    // Teach the other spelling of ねこ, and さかな's.
    for reading in ["ねこ", "さかな"] {
        let composition = typist.set_reading(reading, Want::top(2)).unwrap();
        let second = composition.candidates[1].text.clone();
        typist.commit(&second).unwrap();
    }
    assert_ne!(first("ねこ"), dictionarys);

    let mut settings = Settings::new();
    settings.refresh(&host);
    assert_eq!(settings.learned(List::Spellings), Some(4));
    assert_eq!(settings.learned(List::Words), Some(0));
    assert!(settings.learned(List::History).unwrap() >= 2);
    assert!(settings.enabled(Item::Learned));
    // The host of this test runs no language model.
    assert_eq!(settings.model_safety(), ModelSafety::Off);

    let mut spellings = LearnedList::new(List::Spellings);
    spellings.load(&host).unwrap();
    assert_eq!(spellings.total(), 4);
    let readings: Vec<&str> = (0..spellings.len())
        .map(|i| spellings.cell(i, ListColumn::Reading))
        .collect();
    assert_eq!(
        readings,
        ["さかな", "さかな", "ねこ", "ねこ"],
        "the last used first"
    );
    let marks: Vec<Mark> = (0..4).filter_map(|i| spellings.row(i)?.mark).collect();
    assert_eq!(marks.len(), 4);
    assert!(marks.contains(&Mark::Preferred) && marks.contains(&Mark::Avoided));

    spellings.set_search(&host, "ネコ").unwrap();
    assert_eq!((spellings.len(), spellings.total()), (2, 4));
    assert_eq!(spellings.forget(&host, &[0, 1]).unwrap(), 2);
    assert!(spellings.is_empty());
    assert_eq!(first("ねこ"), dictionarys, "the dictionary's again");

    let mut history = LearnedList::new(List::History);
    history.set_search(&host, "さかな").unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history.row(0).unwrap().mark, None);
    assert_eq!(history.forget(&host, &[0]).unwrap(), 1);
    assert!(history.is_empty());
    settings.refresh(&host);
    assert_eq!(settings.learned(List::Spellings), Some(2));
}

/// What the user took off the suggestions is the page's fourth list, and is
/// suggested again once put back.
#[test]
fn what_was_taken_off_the_suggestions_is_listed_and_put_back() {
    let rig = Rig::new();
    let host = rig.client();
    let typist = rig.typist();
    typist.set_suggestions(9).unwrap();
    let suggested = |reading: &str| -> Vec<String> {
        let composition = typist.set_reading(reading, Want::BEST).unwrap();
        typist.cancel().unwrap();
        let suggestions = composition.suggestions.into_iter();
        suggestions.map(|suggestion| suggestion.text).collect()
    };
    let mut settings = Settings::new();
    settings.refresh(&host);
    assert_eq!(settings.learned(List::Hidden), Some(0));
    let mut hidden = LearnedList::new(List::Hidden);
    hidden.load(&host).unwrap();
    assert!(hidden.is_empty());

    // A word of the dictionary that was committed too: its row of the input
    // history, taken off there, goes to this list.
    typist.set_reading("にほん", Want::BEST).unwrap();
    typist.commit("日本").unwrap();
    assert!(suggested("にほ").contains(&"日本".to_string()));
    let mut history = LearnedList::new(List::History);
    history.set_search(&host, "日本").unwrap();
    assert_eq!(history.forget(&host, &[0]).unwrap(), 1);
    assert_eq!(typist.forget_suggestion("さかな", "魚").unwrap(), 1);
    assert!(!suggested("にほ").contains(&"日本".to_string()));
    settings.refresh(&host);
    assert_eq!(settings.learned(List::Hidden), Some(2));

    hidden.set_search(&host, "ニホン").unwrap();
    assert_eq!((hidden.len(), hidden.total()), (1, 2));
    assert_eq!(hidden.cell(0, ListColumn::Reading), "にほん");
    assert_eq!(hidden.cell(0, ListColumn::Text), "日本");
    // Taken off while the window is open: that one stays.
    assert_eq!(typist.forget_suggestion("べんきょう", "勉強").unwrap(), 1);
    assert_eq!(hidden.forget(&host, &[0]).unwrap(), 1);
    assert_eq!((hidden.len(), hidden.total()), (0, 2));
    assert!(suggested("にほ").contains(&"日本".to_string()));
    assert!(!suggested("さか").contains(&"魚".to_string()));
    assert_eq!(
        host.setting(SUGGEST_HIDDEN).unwrap().value,
        "べんきょう\t勉強\nさかな\t魚\n"
    );

    // The input history cleared: everything is suggested again.
    settings.run(&host, Action::ClearHistory).unwrap();
    assert_eq!(settings.learned(List::Hidden), Some(0));
    assert!(suggested("さか").contains(&"魚".to_string()));
}

#[test]
fn a_word_is_registered_once() {
    let rig = Rig::new();
    let host = rig.client();
    let mut form = WordForm::from_selection("燕三条");
    form.reading = "つばめさんじょう".to_string();
    form.pos = "地名".to_string();
    assert_eq!(form.register(&host), Ok(Registered::Added));
    form.comment = "新潟".to_string();
    assert_eq!(form.register(&host), Ok(Registered::AlreadyThere));
    assert_eq!(
        words(&host),
        [(
            "つばめさんじょう".into(),
            "燕三条".into(),
            "地名".into(),
            "新潟".into()
        )]
    );
    // The word converts at once, from any connection.
    let typist = rig.typist();
    let composition = typist
        .set_reading("つばめさんじょう", Want::top(8))
        .unwrap();
    assert!(composition.candidates.iter().any(|c| c.text == "燕三条"));
}

#[test]
fn the_dictionary_tool_lists_searches_sorts_edits_and_deletes() {
    let rig = Rig::new();
    let host = rig.client();
    let mut tool = DictionaryTool::new();
    tool.load(&host).unwrap();
    assert_eq!((tool.total(), tool.len()), (0, 0));

    for e in [
        entry("やまだ", "山田", "姓"),
        entry("やまだ", "山田", "地名"),
        entry("あいう", "ＡＩＵ", "名詞"),
        entry("てすと", "Test", "名詞"),
    ] {
        assert!(tool.add(&host, &e).unwrap());
    }
    assert_eq!(tool.total(), 4);
    // Sorted by reading, then the rest.
    assert_eq!(tool.cell(0, Column::Reading), "あいう");
    assert_eq!(tool.cell(3, Column::Pos), "姓");
    tool.sort_by(Column::Reading);
    assert_eq!(
        tool.cell(0, Column::Reading),
        "やまだ",
        "the second click reverses"
    );
    tool.sort_by(Column::Word);
    assert_eq!(tool.cell(0, Column::Word), "Test");

    // Search: katakana finds hiragana readings, case does not matter.
    tool.set_query("ヤマ");
    assert_eq!(tool.len(), 2);
    tool.set_query("test");
    assert_eq!(tool.len(), 1);
    tool.set_query("");
    assert_eq!(tool.len(), 4);

    // A comment alone.
    let place = entry("やまだ", "山田", "地名");
    let mut with_comment = place.clone();
    with_comment.comment = "町の名前".to_string();
    tool.edit(&host, &place, &with_comment).unwrap();
    assert_eq!(words(&host).len(), 4);
    let row = tool.find(&place).unwrap();
    assert_eq!(tool.cell(row, Column::Comment), "町の名前");

    // A new part of speech for one of two entries with the same reading
    // and word: the other one stays.
    let family = entry("やまだ", "山田", "姓");
    let person = entry("やまだ", "山田", "人名");
    tool.edit(&host, &family, &person).unwrap();
    let all = words(&host);
    assert!(all.iter().any(|w| w.2 == "人名"));
    assert!(all.iter().any(|w| w.2 == "地名" && w.3 == "町の名前"));
    assert!(!all.iter().any(|w| w.2 == "姓"));
    assert_eq!(all.len(), 4);

    // An entry that another program removed meanwhile.
    host.remove("てすと", "Test").unwrap();
    assert_eq!(
        tool.edit(
            &host,
            &entry("てすと", "Test", "名詞"),
            &entry("てすと", "TEST", "名詞")
        ),
        Err(EditError::Gone)
    );
    assert_eq!(tool.total(), 3, "the list was taken again");

    // Deleting one of the two 山田 keeps the other.
    assert_eq!(
        tool.delete(&host, std::slice::from_ref(&person)).unwrap(),
        1
    );
    let all = words(&host);
    assert_eq!(all.len(), 2);
    assert!(all.iter().any(|w| w.2 == "地名" && w.3 == "町の名前"));

    // Export, and the file reads back.
    let path = rig.dir.join("export.txt");
    assert_eq!(tool.export(&path).unwrap(), 2);
    let back = tsubame_core::user::import::read(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(back.entries.len(), 2);
    assert!(back.entries.iter().any(|e| e.comment == "町の名前"));
}

#[test]
fn a_microsoft_ime_export_is_brought_over() {
    let rig = Rig::new();
    let host = rig.client();
    let text = "!Microsoft IME Dictionary Tool\r\n\
                !Version:\r\n\
                !Format:WORDLIST\r\n\
                \r\n\
                つばめ\t燕\t名詞\r\n\
                てすと\tテスト\tさ変名詞\t試すこと\r\n\
                しずか\t静か\t形容動詞\r\n\
                ふるい\t古語\tナ変動詞\r\n";
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let path = rig.dir.join("msime.txt");
    std::fs::write(&path, &bytes).unwrap();

    let mut import = Import::open(&path).unwrap();
    assert_eq!(import.total(), 4);
    assert_eq!(import.file().renamed.len(), 2);
    assert_eq!(import.file().unmapped, [("ナ変動詞".to_string(), 1)]);
    // In steps, as the window does it.
    assert!(!import.step(&host, 3));
    assert_eq!(import.done(), 3);
    assert!(import.step(&host, 3));
    assert_eq!(import.outcome().added, 4);

    let all = words(&host);
    assert!(all.contains(&(
        "てすと".into(),
        "テスト".into(),
        "名詞サ変".into(),
        "試すこと".into()
    )));
    assert!(all.iter().any(|w| w.1 == "静か" && w.2 == "名詞形動"));
    assert!(all.iter().any(|w| w.1 == "古語" && w.2 == "ナ変動詞"));

    // Again: nothing new.
    let mut again = Import::open(&path).unwrap();
    let outcome = *again.run(&host);
    assert_eq!((outcome.added, outcome.already_there), (0, 4));

    // Stopping.
    let mut stopped = Import::open(&path).unwrap();
    stopped.step(&host, 1);
    stopped.stop();
    assert!(stopped.finished());
    assert_eq!(stopped.left(), 3);
    assert!(stopped.outcome().stopped);
}

/// Live conversion is on for a user who never chose (a new installation),
/// and the box shows it; switched off, it is the user's choice. (That the
/// next host has it too is checked by the host's tests.) A host that keeps
/// no user data (the one of elevated programs) has it off.
#[test]
fn a_user_who_never_chose_sees_live_conversion_on() {
    let rig = Rig::new();
    let host = rig.client();
    let typist = rig.typist();
    let mut settings = Settings::new();
    settings.refresh(&host);
    assert_eq!(settings.toggle(Toggle::LiveConversion), Some(true));
    let live = typist.setting(LIVE).unwrap();
    assert_eq!((live.value.as_str(), live.user_set), ("on", false));
    assert!(typist.live_status().unwrap().enabled);

    settings.set(&host, Toggle::LiveConversion, false).unwrap();
    assert_eq!(settings.toggle(Toggle::LiveConversion), Some(false));
    let live = typist.setting(LIVE).unwrap();
    assert_eq!((live.value.as_str(), live.user_set), ("off", true));
    assert!(!typist.live_status().unwrap().enabled);
    let mut fresh = Settings::new();
    fresh.refresh(&host);
    assert_eq!(fresh.toggle(Toggle::LiveConversion), Some(false));
    // Switched on again: the default, which the box shows the same way.
    settings.set(&host, Toggle::LiveConversion, true).unwrap();
    assert_eq!(settings.toggle(Toggle::LiveConversion), Some(true));
    assert!(!typist.setting(LIVE).unwrap().user_set);

    let elevated = Rig::with_user_data(false);
    let host = elevated.client();
    let mut settings = Settings::new();
    settings.refresh(&host);
    assert_eq!(settings.toggle(Toggle::LiveConversion), Some(false));
    assert!(!settings.enabled(Item::Toggle(Toggle::LiveConversion)));
}
