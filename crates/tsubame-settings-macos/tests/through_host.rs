//! The settings app's core through a real engine host running in the test
//! process: what the Swift layer is shown and what its calls change, on
//! every platform. (On a Mac the app reaches the host through the Mach
//! service instead of the socket; CI's macOS job does that with the
//! installed bundle, `packaging/macos/ci-settings.sh`.)

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use tsubame_core::{DictionarySource, MozcSource, build_to_file};
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientOptions};
use tsubame_ipc::proto::EngineState;
use tsubame_ipc::settings::{INPUT_METHOD, KEYS_PRESET, LIVE};
use tsubame_ipc::transport::Endpoint;
use tsubame_settings_macos::app::App;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// Where the test's socket directory goes: a socket's path must be shorter
/// than 104 bytes on macOS, and its per-user temporary directory takes
/// half of that.
fn socket_base() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    }
}

struct Rig {
    dir: PathBuf,
    endpoint: Endpoint,
    _host: Host,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    fn new() -> Rig {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let dir = socket_base().join(format!("tsm{pid}x{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        let endpoint = Endpoint::new()
            .with_instance(&format!("m{pid}x{n}"))
            .unwrap()
            .with_base_dir(&dir);
        let dictionary = dir.join("mini.dic");
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini");
        let data = MozcSource::new(fixture).load().expect("the fixture loads");
        build_to_file(data, &dictionary).expect("the fixture compiles");
        let mut options = HostOptions::new(endpoint.clone(), &dictionary);
        options.user_data.dir = Some(dir.join("user"));
        options.user_data.save_interval = Duration::from_millis(20);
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

    /// Another client of the same host, as the command-line tool would be,
    /// but one that waits as long as a busy machine needs: the default
    /// deadlines are for a user who is typing.
    fn client(&self) -> Client {
        let options = ClientOptions {
            call_timeout: Duration::from_secs(20),
            connect_timeout: Duration::from_secs(20),
            ..ClientOptions::default()
        };
        Client::connect(&self.endpoint, options).expect("a client connects")
    }

    fn setting(&self, name: &str) -> String {
        self.client().setting(name).unwrap().value
    }
}

/// The item `id` of a window, as its JSON text, from `"id"` to the next
/// item.
fn item<'a>(view: &'a str, id: &str) -> &'a str {
    let start = view
        .find(&format!("{{\"id\":\"{id}\""))
        .unwrap_or_else(|| panic!("no {id} in {view}"));
    let rest = &view[start + 1..];
    let end = rest.find("{\"id\":").unwrap_or(rest.len());
    &view[start..start + 1 + end]
}

#[test]
fn the_window_shows_what_the_host_has_and_changes_it() {
    let rig = Rig::new();
    rig.client()
        .add_entry(&tsubame_ipc::proto::UserEntry {
            reading: "つばめ".into(),
            word: "燕".into(),
            pos: "名詞".into(),
            comment: String::new(),
        })
        .unwrap();
    let data = "/Users/someone/Library/Application Support/tsubame";
    let mut app = App::new(Some(rig.endpoint.clone()), Some(data.to_string()));
    assert!(app.view().contains("\"connecting\":true"));

    app.refresh();
    let view = app.view();
    assert!(
        view.contains("\"connecting\":false,\"error\":null,\"message\":null"),
        "{view}"
    );
    let live = item(&view, "toggle:live");
    assert!(
        live.contains("\"kind\":\"toggle\"") && live.contains("\"on\":true"),
        "{live}"
    );
    assert!(
        live.contains("\"enabled\":true") && live.contains("\"label\":\"入力しながら変換する\"")
    );
    assert!(!live.contains("ストア"), "{live}");
    let preset = item(&view, "choice:keys.preset");
    assert!(
        preset.contains("\"choices\":[\"Microsoft IME\",\"ATOK\",\"ことえり (macOS)\""),
        "{preset}"
    );
    assert!(item(&view, "count:entries").contains("登録されている単語: 1 語"));
    assert!(item(&view, "safety:storage").contains(data));
    assert!(item(&view, "update-status").contains(tsubame_settings_macos::app::VERSION));
    assert!(!view.contains("toggle:private"), "it is in the input menu");

    app.toggle("toggle:live", false);
    assert_eq!(rig.setting(LIVE), "off");
    assert!(item(&app.view(), "toggle:live").contains("\"on\":false"));
    app.toggle("toggle:live", true);
    assert_eq!(rig.setting(LIVE), "on");

    // ことえり is the third value; kana input the second.
    app.choose("choice:keys.preset", 2);
    assert_eq!(rig.setting(KEYS_PRESET), "kotoeri");
    assert!(item(&app.view(), "choice:keys.preset").contains("\"selected\":2"));
    app.choose("choice:input.method", 1);
    assert_eq!(rig.setting(INPUT_METHOD), "kana");

    // A value the setting does not have changes nothing, and says so.
    app.choose("choice:input.method", 9);
    assert_eq!(rig.setting(INPUT_METHOD), "kana");
    assert!(
        app.view().contains("\"message\":\"エンジンが"),
        "{}",
        app.view()
    );
    app.refresh();
    assert!(app.view().contains("\"message\":null"));

    // Learning, which has a request of its own.
    app.toggle("toggle:learning", false);
    assert!(!rig.client().user_data().unwrap().learning);
    app.toggle("toggle:learning", true);
    assert!(rig.client().user_data().unwrap().learning);
}

#[test]
fn a_host_that_is_gone_is_said_to_be_and_found_again() {
    let rig = Rig::new();
    let mut app = App::new(Some(rig.endpoint.clone()), None);
    app.refresh();
    assert!(app.view().contains("\"error\":null"));
    drop(rig);
    app.refresh();
    let view = app.view();
    assert!(view.contains("\"error\":\"tsubame のエンジン"), "{view}");
    for id in ["toggle:live", "choice:keys.preset", "toggle:learning"] {
        assert!(item(&view, id).contains("\"enabled\":false"), "{id}");
    }
    // Nothing to connect to: a change says why.
    app.toggle("toggle:live", false);
    assert!(app.view().contains("\"message\":\"tsubame のエンジン"));
}

/// The dictionary tool and the lists of what was learned, as the windows
/// the pages open show and change them.
#[test]
fn the_dictionary_and_the_lists_go_through_the_host() {
    use tsubame_ipc::proto::Want;
    use tsubame_settings::learned::List;
    use tsubame_settings::word::WordForm;

    let rig = Rig::new();
    let typist = rig.client();
    typist
        .add_entry(&tsubame_ipc::proto::UserEntry {
            reading: "つばめ".into(),
            word: "燕".into(),
            pos: "名詞".into(),
            comment: String::new(),
        })
        .unwrap();
    let mut app = App::new(Some(rig.endpoint.clone()), None);
    app.refresh();

    let view = app.dictionary(None, true);
    assert!(
        view.contains("\"word\":\"燕\"") && view.contains("\"count\":\"1 語\""),
        "{view}"
    );
    assert!(
        view.contains("\"empty\":\"\",\"message\":null,\"failed\":false"),
        "{view}"
    );

    // Added: in the list, and counted on the page.
    let sparrow = WordForm {
        word: "雀".into(),
        reading: "スズメ".into(),
        ..WordForm::default()
    };
    let view = app.add_word(&sparrow);
    assert!(view.contains("\"message\":\"登録しました。"), "{view}");
    assert!(
        view.contains("\"reading\":\"すずめ\",\"word\":\"雀\""),
        "{view}"
    );
    assert!(
        item(&app.view(), "count:entries").contains("2 語"),
        "{}",
        app.view()
    );
    let view = app.add_word(&sparrow);
    assert!(view.contains("すでに登録されています"), "{view}");
    // Not filled in: refused, nothing sent.
    let view = app.add_word(&WordForm {
        reading: "からす".into(),
        ..WordForm::default()
    });
    assert!(
        view.contains("\"message\":\"単語を入力してください。\",\"failed\":true"),
        "{view}"
    );

    // Searched, by reading.
    let view = app.dictionary(Some("すず"), false);
    assert!(
        view.contains("\"count\":\"1 / 2 語\"") && !view.contains("燕"),
        "{view}"
    );
    let view = app.dictionary(Some(""), false);
    assert!(view.contains("\"count\":\"2 語\""), "{view}");

    // Changed (すずめ comes first, by reading), then deleted.
    let commented = WordForm {
        comment: "鳥".into(),
        ..sparrow.clone()
    };
    let view = app.edit_word(0, &commented);
    assert!(view.contains("\"message\":\"変更しました。\""), "{view}");
    assert!(view.contains("\"comment\":\"鳥\""), "{view}");
    let view = app.delete_words(&[0]);
    assert!(
        view.contains("\"message\":\"1 語を削除しました。\""),
        "{view}"
    );
    assert!(!view.contains("雀") && view.contains("燕"), "{view}");
    assert_eq!(typist.entries().unwrap().len(), 1);

    // What was committed is in the input history, and forgotten from it.
    let composition = typist.set_reading("かんじ", Want::top(8)).unwrap();
    let committed = composition.candidates[0].text.clone();
    typist.commit(&committed).unwrap();
    let view = app.learned(List::History, None, true);
    assert!(
        view.contains(&format!("\"text\":\"{committed}\"")),
        "{view}"
    );
    assert!(view.contains("\"title\":\"入力履歴\""), "{view}");
    let view = app.forget(List::History, &[0]);
    assert!(view.contains("件を忘れました。"), "{view}");
    assert!(
        !view.contains(&format!("\"text\":\"{committed}\"")),
        "{view}"
    );
    assert!(
        view.contains("\"empty\":\"入力履歴はまだありません。\""),
        "{view}"
    );
    app.close_learned();
    // What was taken off the suggestions is put back, and nothing is asked.
    assert_eq!(typist.forget_suggestion("さかな", "魚").unwrap(), 1);
    let view = app.learned(List::Hidden, None, true);
    assert!(
        view.contains("\"reading\":\"さかな\",\"text\":\"魚\""),
        "{view}"
    );
    assert!(
        view.contains("\"delete\":\"戻す\",\"asks\":false"),
        "{view}"
    );
    let view = app.forget(List::Hidden, &[0]);
    assert!(view.contains("1 件を戻しました。"), "{view}");
    assert!(view.contains("\"count\":\"0 件\""), "{view}");
    app.close_learned();
    // Another list is read afresh.
    let view = app.learned(List::Spellings, None, false);
    assert!(view.contains("\"title\":\"変換で覚えたこと\""), "{view}");
}

#[test]
fn an_export_of_the_macs_user_dictionary_is_imported_through_the_host() {
    let rig = Rig::new();
    let typist = rig.client();
    let mut app = App::new(Some(rig.endpoint.clone()), None);
    app.refresh();

    // An exported user dictionary, in the format tsubame_core::user::plist
    // describes: one word, one English replacement, which is not taken, and
    // one item without a reading.
    let file = rig.dir.join("ユーザ辞書.plist");
    std::fs::write(
        &file,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<array>\n\
         \t<dict>\n\t\t<key>phrase</key>\n\t\t<string>雀</string>\n\
         \t\t<key>shortcut</key>\n\t\t<string>すずめ</string>\n\t</dict>\n\
         \t<dict>\n\t\t<key>phrase</key>\n\t\t<string>On my way!</string>\n\
         \t\t<key>shortcut</key>\n\t\t<string>omw</string>\n\t</dict>\n\
         \t<dict>\n\t\t<key>phrase</key>\n\t\t<string>読みのない語</string>\n\t</dict>\n\
         </array>\n</plist>\n",
    )
    .unwrap();
    let view = app.import_open(&file, "ユーザ辞書.plist");
    assert!(
        view.contains("取り込める単語: 1 語(UTF-8、macOS のユーザ辞書の形式)"),
        "{view}"
    );
    assert!(view.contains("単語として読めない項目が 1 件"), "{view}");
    assert!(
        view.contains("読みが半角の英数字や記号だけの項目が 1 件"),
        "{view}"
    );
    assert!(view.contains("\"canStart\":true"), "{view}");

    app.import_start();
    let mut view = app.import_step();
    for _ in 0..10 {
        if view.contains("\"running\":false") {
            break;
        }
        view = app.import_step();
    }
    assert!(
        view.contains("1 語を追加しました。0 語はすでに登録されていました。"),
        "{view}"
    );
    assert!(view.contains("\"failed\":false"), "{view}");
    let entries = typist.entries().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        (
            entries[0].reading.as_str(),
            entries[0].word.as_str(),
            entries[0].pos.as_str()
        ),
        ("すずめ", "雀", "名詞")
    );
    // The page counts it.
    assert!(app.view().contains("1 語"), "{}", app.view());

    // Again: already there.
    app.import_open(&file, "ユーザ辞書.plist");
    app.import_start();
    let view = app.import_step();
    assert!(
        view.contains("0 語を追加しました。1 語はすでに登録されていました。"),
        "{view}"
    );

    app.close_import();
    assert!(app.import_view().contains("\"file\":null"));
}
