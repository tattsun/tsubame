//! Every text the settings program shows, in one place.
//!
//! The interface is in Japanese. Engineering terms (tsubame-host, UTF-8,
//! Shift_JIS, …) are left as they are. To add a language, add a variant to
//! [`Lang`] and a column to [`T::get`] and to the functions below; the
//! compiler then lists every text that is missing.
//!
//! `&` in a label marks the access key (Alt + the letter), as in Win32;
//! a window layer for a toolkit that marks it differently converts it.

use tsubame_core::user::dictionary::MAX_ENTRIES;
use tsubame_core::user::import::{ImportFile, OtherFormat, ReadError, Source};

use crate::dictionary::{Column, EditError};
use crate::host::HostError;
use crate::host::Neural;
use crate::import::{OpenError, Outcome};
use crate::settings::{Action, Choice, Count, Item, LaneSummary, Toggle};
use crate::word::FormError;
use tsubame_ipc::proto::NeuralState;

/// The language of the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Ja,
}

/// A fixed text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum T {
    // Window titles.
    SettingsTitle,
    WordTitle,
    DictionaryTitle,
    ImportTitle,
    // The settings window.
    PageGeneral,
    PageInput,
    PageDictionary,
    PageNeural,
    /// The accessible name of the row of tabs.
    Pages,
    GroupDictionary,
    GroupLearning,
    GroupNeural,
    GroupPrivateMode,
    PrivateModeToggle,
    PrivateModeHelp,
    GroupKeys,
    KeyPresetLabel,
    KeyPresetHelp,
    GroupLive,
    LiveToggle,
    LiveHelp,
    LivePresetLabel,
    LivePresetHelp,
    LiveEnterLabel,
    LiveEnterHelp,
    NeuralHelp,
    NeuralHowToGet,
    LearningToggle,
    LearningHelp,
    ClearLearning,
    ClearLearningConfirm,
    ClearLearningDone,
    AddWord,
    OpenDictionary,
    ImportDictionary,
    // Buttons and labels used in several windows.
    Close,
    Cancel,
    Yes,
    No,
    // The word registration window.
    WordLabel,
    ReadingLabel,
    PosLabel,
    CommentLabel,
    Register,
    Registered,
    ChangeButton,
    Changed,
    AlreadyRegistered,
    PosUnknownNote,
    ReadingHint,
    // The dictionary tool.
    SearchLabel,
    ListLabel,
    Add,
    Edit,
    Delete,
    Import,
    Export,
    EditTitle,
    DictionaryEmpty,
    ExportFilter,
    ExportFormatNote,
    ExportDefaultName,
    ExportFileTitle,
    AllFiles,
    // The import window.
    ImportIntro,
    ImportHowMicrosoft,
    ImportHowGoogle,
    ImportChooseFile,
    ImportFileTitle,
    ImportContents,
    ImportProgress,
    ImportNoFile,
    ImportStart,
    ImportStop,
    ImportFilter,
    ImportNothing,
    FirstRunTitle,
    FirstRunText,
    FirstRunLater,
}

impl T {
    pub fn get(self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ja => self.ja(),
        }
    }

    fn ja(self) -> &'static str {
        match self {
            T::SettingsTitle => "tsubame の設定",
            T::WordTitle => "単語の登録 - tsubame",
            T::DictionaryTitle => "辞書ツール - tsubame",
            T::ImportTitle => "辞書の取り込み - tsubame",

            T::PageGeneral => "全般",
            T::PageInput => "入力",
            T::PageDictionary => "辞書と学習",
            T::PageNeural => "言語モデル",
            T::Pages => "設定のページ",
            T::GroupDictionary => "ユーザー辞書",
            T::GroupLearning => "学習",
            T::GroupNeural => "言語モデルによる確認",
            T::GroupPrivateMode => "プライベート モード",
            T::PrivateModeToggle => "プライベート モードにする(&P)",
            T::PrivateModeHelp => {
                "オンの間は、どのアプリで入力した内容も学習せず、エンジンに残しません(パスワード欄と\
                 同じ扱いです)。これまでに学習した内容とユーザー辞書は使います。エンジンが起動し直すと\
                 オフに戻ります。"
            }
            T::GroupKeys => "キー操作",
            T::KeyPresetLabel => "キー設定(&K):",
            T::KeyPresetHelp => {
                "変換や確定などに使うキーを、どの IME に合わせるかを選びます。自分で決めたキー設定\
                 (Google 日本語入力のキー設定の形式)は、コマンド tsubame keys import で、ここで選んだものの\
                 上に重ねられます。開いているアプリには、次にそのアプリに切り替えたときから使われます。"
            }
            T::GroupLive => "ライブ変換",
            T::LiveToggle => "入力しながら変換する(&V)",
            T::LiveHelp => {
                "入力している間に、かなを漢字かな混じりに変えて表示します。Space を押すと、表示している\
                 ものを文節ごとに変換し直して候補から選べます。自分で選んだものが書き換えられることは\
                 ありません。既定ではオンです。オフにすると、Space を押したときだけ変換します。ストア \
                 アプリなど保護された環境で動くアプリと、管理者として実行中のアプリでは使えません。"
            }
            T::LivePresetLabel => "変換する時機(&S):",
            T::LivePresetHelp => {
                "標準では、入力している語は、次の語を入力し始めるか手を止めると変換されます。\
                 コマンド tsubame live policy で細かく決めた設定は、ここで選び直すと消えます。"
            }
            T::LiveEnterLabel => "Enter キー(&E):",
            T::LiveEnterHelp => "かなのままの部分が残っているときに Enter を押したときの動きです。",
            T::NeuralHelp => {
                "辞書による変換の結果を、小さな言語モデルが確かめて直します。モデルはこのコンピューターの中で\
                 動き、入力した内容が外に出ることはありません。モデルがないときや遅すぎるときは、辞書だけで\
                 変換します。"
            }
            T::NeuralHowToGet => {
                "言語モデルはこのパッケージに入っていません。入れるには、管理者として開いた Windows PowerShell で\
                 次のコマンドを実行します。インターネットからモデルのファイルを 1 つダウンロードし、\
                 models.lock に書かれた SHA-256 と照合します。tsubame のプログラムが自分でダウンロードする\
                 ことはありません。"
            }
            T::LearningToggle => "入力を学習する(&L)",
            T::LearningHelp => {
                "変換で選んだ候補を覚えて、次から先に出します。オフにすると、新しく覚えることも、\
                 覚えた内容を使うこともしません(覚えた内容は消えません)。"
            }
            T::ClearLearning => "学習した内容を消去(&C)...",
            T::ClearLearningConfirm => {
                "学習した内容をすべて消去します。元に戻すことはできません。よろしいですか?"
            }
            T::ClearLearningDone => "学習した内容を消去しました。",
            T::AddWord => "単語の登録(&W)...",
            T::OpenDictionary => "辞書ツール(&D)...",
            T::ImportDictionary => "ほかの IME の辞書を取り込む(&I)...",

            T::Close => "閉じる",
            T::Cancel => "キャンセル",
            T::Yes => "はい",
            T::No => "いいえ",

            T::WordLabel => "単語(&W):",
            T::ReadingLabel => "読み(&R):",
            T::PosLabel => "品詞(&P):",
            T::CommentLabel => "コメント(&M):",
            T::Register => "登録(&S)",
            T::Registered => "登録しました。次の変換から使えます。",
            T::ChangeButton => "変更(&E)",
            T::Changed => "変更しました。",
            T::AlreadyRegistered => {
                "同じ単語・読み・品詞がすでに登録されています。コメントを更新しました。"
            }
            T::PosUnknownNote => "tsubame が知らない品詞です。名詞として変換します。",
            T::ReadingHint => "読みはひらがなで入力します(カタカナはひらがなとして登録されます)。",

            T::SearchLabel => "検索(&S):",
            T::ListLabel => "単語の一覧(&L):",
            T::Add => "追加(&A)...",
            T::Edit => "変更(&E)...",
            T::Delete => "削除(&R)",
            T::Import => "取り込み(&I)...",
            T::Export => "書き出し(&X)...",
            T::EditTitle => "単語の変更 - tsubame",
            T::DictionaryEmpty => {
                "まだ単語が登録されていません。「取り込み」で、Microsoft IME や Google 日本語入力に\
                 登録した単語を取り込めます。"
            }
            T::ExportFilter => "テキスト ファイル (*.txt)",
            T::ExportFormatNote => {
                "Google 日本語入力と同じ形式(タブ区切り、UTF-8)で書き出します。tsubame と \
                 Google 日本語入力で取り込めます。"
            }
            T::ExportDefaultName => "tsubame-辞書.txt",
            T::ExportFileTitle => "書き出す場所を選ぶ",
            T::AllFiles => "すべてのファイル (*.*)",

            T::ImportIntro => {
                "Microsoft IME や Google 日本語入力に登録した単語を、tsubame のユーザー辞書に\
                 取り込みます。まず、その IME の辞書ツールで単語をテキスト ファイルに書き出してください。"
            }
            T::ImportHowMicrosoft => {
                "Microsoft IME: ユーザー辞書ツール(IME の設定 → 学習と辞書 → ユーザー辞書ツールを開く)で、\
                 [ツール] → [一覧の出力] を選びます。"
            }
            T::ImportHowGoogle => {
                "Google 日本語入力: 辞書ツールで [管理] → [選択した辞書をエクスポート] を選びます。"
            }
            T::ImportChooseFile => "ファイルを選ぶ(&F)...",
            T::ImportFileTitle => "取り込むファイルを選ぶ",
            T::ImportContents => "ファイルの内容(&C):",
            T::ImportProgress => "進行状況:",
            T::ImportNoFile => "ファイルがまだ選ばれていません。",
            T::ImportStart => "取り込む(&I)",
            T::ImportStop => "中止(&T)",
            T::ImportFilter => "テキスト ファイル (*.txt)",
            T::ImportNothing => "このファイルには取り込める単語がありません。",
            T::FirstRunTitle => "tsubame へようこそ",
            T::FirstRunText => {
                "これまで使っていた IME(Microsoft IME、Google 日本語入力)に登録した単語を、\
                 tsubame に取り込みますか?あとから、設定や辞書ツールの「取り込み」でもできます。"
            }
            T::FirstRunLater => "今はしない(&N)",
        }
    }
}

/// Numbers as Japanese text writes them: digits in groups of three.
pub fn number(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The label of a settings item.
pub fn item_label(lang: Lang, item: Item) -> &'static str {
    let t = match item {
        Item::Toggle(Toggle::Learning) => T::LearningToggle,
        Item::Toggle(Toggle::PrivateMode) => T::PrivateModeToggle,
        Item::Toggle(Toggle::LiveConversion) => T::LiveToggle,
        Item::Action(Action::ClearLearning) => T::ClearLearning,
        Item::Action(Action::AddWord) => T::AddWord,
        Item::Action(Action::OpenDictionary) => T::OpenDictionary,
        Item::Action(Action::ImportDictionary) => T::ImportDictionary,
        Item::Choice(Choice::KeyPreset) => T::KeyPresetLabel,
        Item::Choice(Choice::LivePreset) => T::LivePresetLabel,
        Item::Choice(Choice::LiveEnter) => T::LiveEnterLabel,
        Item::Count(Count::Entries) | Item::Count(Count::Lessons) | Item::NeuralLane => return "",
    };
    t.get(lang)
}

/// How a value of a choice is shown. A value this program has no name for
/// (from a newer host) is shown as it is.
pub fn choice_value(lang: Lang, choice: Choice, value: &'static str) -> &'static str {
    match (lang, choice, value) {
        (Lang::Ja, Choice::KeyPreset, "ms-ime") => "Microsoft IME",
        (Lang::Ja, Choice::KeyPreset, "atok") => "ATOK",
        (Lang::Ja, Choice::KeyPreset, "kotoeri") => "ことえり (macOS)",
        (Lang::Ja, Choice::KeyPreset, "none") => "なし (自分のキー設定だけ)",
        (Lang::Ja, Choice::LivePreset, "steady") => "標準 (入力中の語の手前まで)",
        (Lang::Ja, Choice::LivePreset, "eager") => "すぐ (入力中の語も)",
        (Lang::Ja, Choice::LivePreset, "calm") => "ゆっくり (2 語手前まで)",
        (Lang::Ja, Choice::LivePreset, "held") => "比較用: 確かめた語だけ",
        (Lang::Ja, Choice::LivePreset, "raw") => "比較用: 届いたまま",
        (Lang::Ja, Choice::LiveEnter, "shown") => "表示どおりに確定",
        (Lang::Ja, Choice::LiveEnter, "convert") => "残りも変換して確定",
        (Lang::Ja, Choice::LiveEnter, "twice") => "残りを変換、もう一度で確定",
        _ => value,
    }
}

/// The explanation under a settings item, if it has one.
pub fn item_help(lang: Lang, item: Item) -> Option<&'static str> {
    match item {
        Item::Toggle(Toggle::Learning) => Some(T::LearningHelp.get(lang)),
        Item::Toggle(Toggle::PrivateMode) => Some(T::PrivateModeHelp.get(lang)),
        Item::Choice(Choice::KeyPreset) => Some(T::KeyPresetHelp.get(lang)),
        Item::Toggle(Toggle::LiveConversion) => Some(T::LiveHelp.get(lang)),
        Item::Choice(Choice::LivePreset) => Some(T::LivePresetHelp.get(lang)),
        Item::Choice(Choice::LiveEnter) => Some(T::LiveEnterHelp.get(lang)),
        Item::NeuralLane => Some(T::NeuralHelp.get(lang)),
        _ => None,
    }
}

/// The text of a count, with its value (`None`: not known).
pub fn count(lang: Lang, count: Count, value: Option<u32>) -> String {
    let value = value.map_or_else(|| "—".to_string(), |v| number(v as usize));
    match (lang, count) {
        (Lang::Ja, Count::Entries) => format!("登録されている単語: {value} 語"),
        (Lang::Ja, Count::Lessons) => format!("学習した読みと表記の組: {value} 組"),
    }
}

/// The neural lane's state in one line (`None`: the host did not say).
pub fn neural_state(lang: Lang, neural: Option<&Neural>) -> String {
    let Lang::Ja = lang;
    let Some(neural) = neural else {
        return "状態: 不明(動いているエンジンが状態を報告しません)".to_string();
    };
    let state = match neural.state {
        NeuralState::Ready => "動作中: 変換を確かめています",
        NeuralState::Starting => "起動中: モデルを読み込んでいます",
        NeuralState::Restarting => "休止中: 推論プロセスを起動し直しています",
        NeuralState::Paused => "休止中: 時間切れが続いたため、しばらく休んでいます",
        NeuralState::NoModel => "停止中: 言語モデルが入っていません",
        NeuralState::Off => "停止中: エンジンが言語モデルなしで起動されています",
        NeuralState::WrongModel => {
            "停止中: モデルのファイルが指定のものと違います(SHA-256 が一致しません)"
        }
        NeuralState::NoRuntime => "停止中: 推論プログラム(tsubame-infer.exe)がありません",
        NeuralState::NoSandbox => "停止中: 推論プロセスの権限を制限できませんでした",
        NeuralState::TooSlow => "停止中: このコンピューターでは遅すぎます",
        NeuralState::Failed => "停止中: 推論プロセスを起動できません",
        NeuralState::OldProcessor => "停止中: このプロセッサーでは推論プログラムが動きません",
    };
    let model =
        if neural.model.is_empty() || LaneSummary::of(Some(neural.state)) != LaneSummary::Active {
            String::new()
        } else {
            format!("(モデル: {})", neural.model)
        };
    format!("状態: {state}{model}")
}

/// The command that fetches the model, for a package installed in
/// `install_dir`. Shown for the user to run; never run by the program.
pub fn fetch_model_command(install_dir: &str) -> String {
    format!(
        "powershell -ExecutionPolicy Bypass -File \"{}\\fetch-model.ps1\"",
        install_dir.trim_end_matches('\\')
    )
}

pub fn column(lang: Lang, column: Column) -> &'static str {
    match (lang, column) {
        (Lang::Ja, Column::Reading) => "読み",
        (Lang::Ja, Column::Word) => "単語",
        (Lang::Ja, Column::Pos) => "品詞",
        (Lang::Ja, Column::Comment) => "コメント",
    }
}

pub fn host_error(lang: Lang, error: HostError) -> &'static str {
    match (lang, error) {
        (Lang::Ja, HostError::NotRunning) => {
            "tsubame のエンジン(tsubame-host)に接続できません。エンジンが動いていないか、\
             起動中です。少し待ってからもう一度開いてください。"
        }
        (Lang::Ja, HostError::NoUserData) => {
            "接続したエンジンは利用者のデータ(ユーザー辞書と学習)を扱っていません。\
             管理者として実行しているアプリから開いた場合は、通常のアプリから開いてください。"
        }
        (Lang::Ja, HostError::Starting) => {
            "エンジンが辞書を読み込んでいます。少し待ってからもう一度お試しください。"
        }
        (Lang::Ja, HostError::TooOld) => {
            "動いているエンジン(tsubame-host)が古く、この操作に対応していません。\
             サインインし直すと新しいエンジンが起動します。"
        }
        (Lang::Ja, HostError::Full) => "ユーザー辞書がいっぱいです(100,000 語まで)。",
        (Lang::Ja, HostError::Refused) => "エンジンがこの単語を受け付けませんでした。",
        (Lang::Ja, HostError::Lost) => "エンジンとの接続が切れました。もう一度お試しください。",
        (Lang::Ja, HostError::Other) => "エンジンでエラーが起きました。もう一度お試しください。",
    }
}

pub fn form_error(lang: Lang, error: FormError) -> &'static str {
    match (lang, error) {
        (Lang::Ja, FormError::NoWord) => "単語を入力してください。",
        (Lang::Ja, FormError::NoReading) => "読みを入力してください。",
        (Lang::Ja, FormError::TooLong) => {
            "長すぎます。単語・読み・コメントは、それぞれ UTF-8 で 300 バイト(かな漢字でおよそ 100 文字)までです。"
        }
        (Lang::Ja, FormError::ControlCharacter) => "タブや改行は使えません。",
        (Lang::Ja, FormError::ReadingNotTypable) => {
            "読みに漢字は使えません。ひらがなで入力してください。"
        }
        (Lang::Ja, FormError::ReadingCommentMarker) => {
            "読みを半角の # や ! で始めることはできません(全角の ＃ や ！ は使えます)。"
        }
    }
}

pub fn edit_error(lang: Lang, error: EditError) -> String {
    match (lang, error) {
        (Lang::Ja, EditError::Gone) => {
            "この単語はもう辞書にありません(ほかのプログラムが削除しました)。".to_string()
        }
        (Lang::Ja, EditError::Host(error)) => {
            format!(
                "変更できませんでした。辞書は元のままです。{}",
                host_error(lang, error)
            )
        }
        (Lang::Ja, EditError::Lost(error)) => format!(
            "変更の途中で失敗し、元の単語を戻せませんでした。一覧を確かめてください。{}",
            host_error(lang, error)
        ),
    }
}

pub fn open_error(lang: Lang, error: OpenError) -> &'static str {
    match (lang, error) {
        (Lang::Ja, OpenError::Io(_)) => "ファイルを開けませんでした。",
        (Lang::Ja, OpenError::Read(ReadError::TooLarge)) => {
            "ファイルが大きすぎます(64 MB まで)。ユーザー辞書の書き出しではないようです。"
        }
        (Lang::Ja, OpenError::Read(ReadError::NotText)) => {
            "テキスト ファイルとして読めません(UTF-8、UTF-16、Shift_JIS のどれでもありません)。"
        }
        (Lang::Ja, OpenError::Read(ReadError::Unsupported(OtherFormat::Atok))) => {
            "ATOK の辞書の形式です。まだ取り込めません。"
        }
        (Lang::Ja, OpenError::Read(ReadError::Unsupported(OtherFormat::Kotoeri))) => {
            "ことえりの辞書の形式です。まだ取り込めません。"
        }
    }
}

/// What a file contains, line by line, for the import window before
/// anything is added. Counts and part-of-speech names only.
pub fn import_summary(lang: Lang, file: &ImportFile) -> Vec<String> {
    let Lang::Ja = lang;
    let mut lines = Vec::new();
    let encoding = file.encoding.map(|e| e.name()).unwrap_or("?");
    let from = match file.source {
        Some(Source::MicrosoftIme) => "、Microsoft IME の形式",
        _ => "",
    };
    lines.push(format!(
        "取り込める単語: {} 語({encoding}{from})",
        number(file.entries.len())
    ));
    if file.beyond_limit > 0 {
        lines.push(format!(
            "ユーザー辞書は {} 語までのため、残りの {} 語は取り込みません。",
            number(MAX_ENTRIES),
            number(file.beyond_limit)
        ));
    }
    if file.invalid_lines > 0 {
        let shown: Vec<String> = file
            .invalid_line_numbers
            .iter()
            .take(10)
            .map(|n| n.to_string())
            .collect();
        let more = if file.invalid_lines > shown.len() {
            " ほか"
        } else {
            ""
        };
        lines.push(format!(
            "単語として読めない行が {} 行あり、取り込みません({} 行目{more})。",
            number(file.invalid_lines),
            shown.join("、")
        ));
    }
    for (from, to, n) in &file.renamed {
        lines.push(format!(
            "品詞「{from}」は tsubame の「{to}」として登録します({} 語)。",
            number(*n)
        ));
    }
    for (name, n) in &file.unmapped {
        lines.push(format!(
            "品詞「{name}」は tsubame にないため、名詞として変換します({} 語)。",
            number(*n)
        ));
    }
    if file.unconjugated > 0 {
        lines.push(format!(
            "動詞・形容詞のうち {} 語は、終わりが品詞の基本形と合わないため、書かれた形のまま登録します(活用した形は作りません)。",
            number(file.unconjugated)
        ));
    }
    if file.suppressions > 0 {
        lines.push(format!(
            "抑制単語が {} 語あります。その読みと表記の候補を出さなくなります。",
            number(file.suppressions)
        ));
    }
    if file.suggestion_only > 0 {
        lines.push(format!(
            "サジェストのみの単語が {} 語あります。保存しますが、今は使いません。",
            number(file.suggestion_only)
        ));
    }
    lines
}

pub fn import_progress(lang: Lang, done: usize, total: usize) -> String {
    let Lang::Ja = lang;
    format!(
        "取り込んでいます... {} / {} 語",
        number(done),
        number(total)
    )
}

/// What an import came to.
pub fn import_outcome(lang: Lang, outcome: &Outcome, left: usize) -> Vec<String> {
    let Lang::Ja = lang;
    let mut lines = vec![format!(
        "{} 語を追加しました。{} 語はすでに登録されていました。",
        number(outcome.added),
        number(outcome.already_there)
    )];
    if outcome.refused > 0 {
        lines.push(format!(
            "{} 語はエンジンが受け付けませんでした。",
            number(outcome.refused)
        ));
    }
    if outcome.full {
        lines.push(format!(
            "ユーザー辞書がいっぱいになったため、残りの {} 語は追加していません。",
            number(left)
        ));
    }
    if let Some(error) = outcome.failed {
        lines.push(format!(
            "途中で止まりました。残りの {} 語は追加していません。{}",
            number(left),
            host_error(lang, error)
        ));
    }
    if outcome.stopped {
        lines.push(format!(
            "中止しました。残りの {} 語は追加していません。",
            number(left)
        ));
    }
    lines
}

/// "12 語" or, while searching, "3 / 12 語".
pub fn rows_shown(lang: Lang, shown: usize, total: usize) -> String {
    let Lang::Ja = lang;
    if shown == total {
        format!("{} 語", number(total))
    } else {
        format!("{} / {} 語", number(shown), number(total))
    }
}

pub fn delete_confirm(lang: Lang, n: usize) -> String {
    let Lang::Ja = lang;
    if n == 1 {
        "選んだ単語を削除します。よろしいですか?".to_string()
    } else {
        format!("選んだ {} 語を削除します。よろしいですか?", number(n))
    }
}

pub fn deleted(lang: Lang, n: usize) -> String {
    let Lang::Ja = lang;
    format!("{} 語を削除しました。", number(n))
}

pub fn exported(lang: Lang, n: usize) -> String {
    let Lang::Ja = lang;
    format!("{} 語を書き出しました。", number(n))
}

pub fn export_failed(lang: Lang) -> &'static str {
    let Lang::Ja = lang;
    "書き出せませんでした。保存する場所を変えてお試しください。"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lane_is_described_without_downloading_anything() {
        let neural = |state| Neural {
            state,
            model: "zenz-v3.2-small".to_string(),
        };
        assert_eq!(
            neural_state(Lang::Ja, Some(&neural(NeuralState::Ready))),
            "状態: 動作中: 変換を確かめています(モデル: zenz-v3.2-small)"
        );
        assert!(
            neural_state(Lang::Ja, Some(&neural(NeuralState::NoModel))).contains("入っていません")
        );
        assert!(neural_state(Lang::Ja, None).contains("不明"));
        assert_eq!(
            fetch_model_command("C:\\Program Files\\tsubame\\"),
            "powershell -ExecutionPolicy Bypass -File \"C:\\Program Files\\tsubame\\fetch-model.ps1\""
        );
    }

    #[test]
    fn every_value_of_a_choice_has_a_name() {
        let values = Choice::KeyPreset.values();
        assert!(values.contains(&"ms-ime") && values.len() >= 4);
        assert_eq!(Choice::LivePreset.values().len(), 5);
        assert_eq!(Choice::LiveEnter.values().len(), 3);
        for choice in [Choice::KeyPreset, Choice::LivePreset, Choice::LiveEnter] {
            for value in choice.values() {
                assert_ne!(choice_value(Lang::Ja, choice, value), *value);
            }
        }
    }

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(number(0), "0");
        assert_eq!(number(999), "999");
        assert_eq!(number(1000), "1,000");
        assert_eq!(number(100_000), "100,000");
        assert_eq!(number(1_234_567), "1,234,567");
    }

    #[test]
    fn every_label_with_an_access_key_has_one_letter() {
        let all = [
            T::LearningToggle,
            T::PrivateModeToggle,
            T::KeyPresetLabel,
            T::LiveToggle,
            T::LivePresetLabel,
            T::LiveEnterLabel,
            T::ClearLearning,
            T::AddWord,
            T::OpenDictionary,
            T::ImportDictionary,
            T::WordLabel,
            T::ReadingLabel,
            T::PosLabel,
            T::CommentLabel,
            T::Register,
            T::SearchLabel,
            T::ListLabel,
            T::Add,
            T::Edit,
            T::Delete,
            T::Import,
            T::Export,
            T::ChangeButton,
            T::ImportChooseFile,
            T::ImportContents,
            T::ImportStart,
            T::ImportStop,
            T::FirstRunLater,
        ];
        let mut keys = Vec::new();
        for t in all {
            let text = t.get(Lang::Ja);
            let marks: Vec<usize> = text.match_indices('&').map(|(i, _)| i).collect();
            assert_eq!(marks.len(), 1, "{text}");
            let key = text[marks[0] + 1..].chars().next().unwrap();
            assert!(key.is_ascii_uppercase(), "{text}");
            keys.push((t, key));
        }
        // Within one window no two controls share a key.
        let windows: [&[T]; 6] = [
            &[
                T::LearningToggle,
                T::PrivateModeToggle,
                T::KeyPresetLabel,
                T::LiveToggle,
                T::LivePresetLabel,
                T::LiveEnterLabel,
                T::ClearLearning,
                T::AddWord,
                T::OpenDictionary,
                T::ImportDictionary,
            ],
            &[
                T::WordLabel,
                T::ReadingLabel,
                T::PosLabel,
                T::CommentLabel,
                T::Register,
                T::OpenDictionary,
            ],
            &[
                T::WordLabel,
                T::ReadingLabel,
                T::PosLabel,
                T::CommentLabel,
                T::ChangeButton,
            ],
            &[
                T::SearchLabel,
                T::ListLabel,
                T::Add,
                T::Edit,
                T::Delete,
                T::Import,
                T::Export,
            ],
            &[
                T::ImportChooseFile,
                T::ImportContents,
                T::ImportStart,
                T::ImportStop,
            ],
            &[T::ImportStart, T::FirstRunLater],
        ];
        for window in windows {
            let mut used: Vec<char> = window
                .iter()
                .map(|t| keys.iter().find(|(k, _)| k == t).unwrap().1)
                .collect();
            used.sort_unstable();
            let before = used.len();
            used.dedup();
            assert_eq!(used.len(), before, "{window:?}");
        }
    }
}
