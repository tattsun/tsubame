//! Every text the settings program shows, in one place.
//!
//! The interface is in Japanese. Engineering terms (tsubame-host, UTF-8,
//! Shift_JIS, …) are left as they are. To add a language, add a variant to
//! [`Lang`] and a column to [`T::get`] and to the functions below; the
//! compiler then lists every text that is missing.
//!
//! `&` in a label marks the access key (Alt + the letter), as in Win32;
//! a window layer for a toolkit that marks it differently converts it.
//!
//! Wording: short sentences in plain words. Of the language model, say what
//! it cannot do.

use tsubame_core::user::dictionary::{MAX_ENTRIES, MAX_ENTRIES_PER_READING, MAX_READING_CHARS};
use tsubame_core::user::import::{ImportFile, OtherFormat, ReadError, Source};

use crate::dictionary::{Column, EditError};
use crate::host::HostError;
use crate::host::Neural;
use crate::import::{OpenError, Outcome};
use crate::learned::{Column as ListColumn, List, Mark};
use crate::settings::{
    Action, Choice, Count, Item, LaneSummary, LastCheck, ModelSafety, Safety, Settings, System,
    Toggle, Updates,
};
use crate::table::{self, ExportError, InUse, Report, RomajiWhy, Table};
use crate::updating::{Now, is_time, seconds};
use crate::word::FormError;
use tsubame_core::romaji::{
    MAX_REPORTED_PROBLEMS, MAX_USER_INPUT_CHARS, MAX_USER_OUTPUT_CHARS, MAX_USER_RULES,
};
use tsubame_frontend::keymap::{MAX_TABLE_BYTES, MAX_TABLE_LINES, Preset, Why};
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
    PageKeys,
    PageInput,
    PageSuggest,
    PageDictionary,
    PageNeural,
    PageUpdates,
    /// The accessible name of the list of pages.
    Pages,
    /// What a switch says beside it.
    SwitchOn,
    SwitchOff,
    GroupDictionary,
    GroupLearning,
    GroupNeural,
    GroupUpdates,
    UpdatesToggle,
    UpdatesHelp,
    CheckForUpdates,
    GroupPrivateMode,
    PrivateModeToggle,
    PrivateModeHelp,
    PrivateModeEnded,
    GroupInputMethod,
    InputMethodLabel,
    InputMethodHelp,
    RomajiTable,
    GroupKeys,
    KeyPresetLabel,
    KeyPresetHelp,
    KeyTable,
    GroupSuggest,
    SuggestToggle,
    SuggestHelp,
    SuggestHelpMac,
    SuggestCountLabel,
    SuggestMinCharsLabel,
    SuggestHistoryToggle,
    SuggestHistoryHelp,
    SuggestDictionaryToggle,
    ClearHistory,
    ClearHistoryConfirm,
    ClearHistoryDone,
    GroupLive,
    LiveToggle,
    LiveHelp,
    LivePresetLabel,
    LivePresetHelp,
    LiveEnterLabel,
    LiveEnterHelp,
    LiveUnsureToggle,
    LiveUnsureHelp,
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
    // The page of what was learned, and its windows.
    PageLearned,
    PageSafety,
    GroupLearnedLists,
    GroupStorage,
    GroupSafety,
    LearnedHelp,
    ShowSpellings,
    ShowWords,
    ShowHistory,
    ShowHidden,
    OpenDataFolder,
    SafetyModel,
    SafetyNetwork,
    SafetyPrivate,
    SafetySandboxed,
    SpellingsTitle,
    WordsTitle,
    HistoryTitle,
    HiddenTitle,
    SpellingsNote,
    WordsNote,
    HistoryNote,
    HiddenNote,
    LearnedListLabel,
    LearnedEmpty,
    HistoryEmpty,
    HiddenEmpty,
    PutBack,
    MarkPreferred,
    MarkAvoided,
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
    // The windows of the user's tables.
    RomajiTitle,
    KeyTableTitle,
    RomajiIntro,
    RomajiHowGoogle,
    KeyTableIntro,
    KeyTableHowGoogle,
    TableChooseFile,
    TableFileTitle,
    TableContents,
    TableNoFile,
    RomajiApply,
    KeyTableApply,
    KeyTableAlone,
    TableExport,
    TableReset,
    RomajiResetConfirm,
    KeyTableResetConfirm,
    RomajiDefaultName,
    KeyTableDefaultName,
    RomajiApplied,
    KeyTableApplied,
    RomajiResetDone,
    KeyTableResetDone,
    TableFormatNote,
    KeyTableNothingToExport,
    TableNotChanged,
    // The macOS settings app's own (`System::MacOs`): what it says where
    // the Windows text would be untrue on a Mac, and its own few texts.
    GroupVersion,
    Connecting,
    Retry,
    InputMethodHelpMac,
    KeyPresetHelpMac,
    LiveHelpMac,
    LivePresetHelpMac,
    NeuralHowToGetMac,
    DictionaryEmptyMac,
    ImportIntroMac,
    ImportHowMac,
    UpdatesHelpMac,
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
            T::PageKeys => "キー操作",
            T::PageInput => "入力",
            T::PageSuggest => "サジェスト",
            T::PageDictionary => "辞書と学習",
            T::PageNeural => "言語モデル",
            T::PageUpdates => "更新",
            T::Pages => "設定のページ",
            T::SwitchOn => "オン",
            T::SwitchOff => "オフ",
            T::GroupDictionary => "ユーザー辞書",
            T::GroupLearning => "学習",
            T::GroupNeural => "言語モデルによる確認",
            T::GroupUpdates => "自動更新",
            // As on the installer's first page (packaging/windows/installer/pages.wxs).
            T::UpdatesToggle => "更新を自動で確認する(&U)",
            T::UpdatesHelp => {
                "1 日に 1 回 github.com に新しいバージョンがあるかを問い合わせ、あればインストールします。\
                 このコンピューターやあなたを識別する情報は送りません(GitHub には IP アドレス、時刻、\
                 tsubame のバージョンが伝わります)。このコンピューターのすべてのユーザーに適用されます。"
            }
            T::CheckForUpdates => "今すぐ確認する(&C)",
            T::GroupPrivateMode => "プライベート モード",
            T::PrivateModeToggle => "プライベート モードにする(&P)",
            T::PrivateModeHelp => {
                "オンの間は、どのアプリで入力した内容も学習せず、ファイルにも残しません。変換はできますが、\
                 サジェストと言語モデルは使いません。これまでに学習した内容とユーザー辞書は使います。\
                 サインアウトするか、パソコンを再起動するとオフに戻ります。"
            }
            T::PrivateModeEnded => {
                "前にオンにしたプライベート モードは終わりました。いまはオフです。"
            }
            T::GroupInputMethod => "入力方式",
            T::InputMethodLabel => "ローマ字入力・かな入力(&M):",
            T::InputMethodHelp => {
                "かな入力では、日本語キーボードのキーに書かれたかなを入力します。キー設定が \
                 Microsoft IME か ATOK のときは、Alt+あ キーでも切り替えられます。開いているアプリでも、\
                 1 秒ほどで切り替わります。"
            }
            T::RomajiTable => "ローマ字テーブル(&R)...",
            T::GroupKeys => "キー操作",
            T::KeyPresetLabel => "キー設定(&K):",
            T::KeyPresetHelp => {
                "変換や確定などに使うキーを、どの IME に合わせるかを選びます。自分のキー設定(Google \
                 日本語入力のキー設定の形式)を読み込むと、ここで選んだものの上に重ねられます。開いている\
                 アプリには、次にそのアプリに切り替えたときから使われます。"
            }
            T::KeyTable => "自分のキー設定(&U)...",
            T::GroupSuggest => "サジェスト",
            T::SuggestToggle => "入力中にサジェストを表示する(&G)",
            T::SuggestHelp => {
                "入力している読みで始まる語句を、変換する前に一覧で表示します。Tab か ↓ で選び、\
                 Enter で確定します。要らない候補は、選んで Shift+Delete を押すと消せます。"
            }
            T::SuggestHelpMac => {
                "入力している読みで始まる語句を、変換する前に一覧で表示します。tab か ↓ で選び、\
                 return で確定します。要らない候補は、選んで ⇧delete を押すと消せます。"
            }
            T::SuggestCountLabel => "表示する件数(&N):",
            T::SuggestMinCharsLabel => "表示するまでの文字数(&F):",
            T::SuggestHistoryToggle => "入力履歴とユーザー辞書から表示する(&Y)",
            T::SuggestHistoryHelp => {
                "タスクバーの「あ」か「A」を右クリックして「発表中は履歴を出さない」を選ぶと、\
                 オフになります。オフの間も、入力した語句は覚えます。"
            }
            T::SuggestDictionaryToggle => "システム辞書から表示する(&A)",
            T::ClearHistory => "入力履歴を消去(&H)...",
            T::ClearHistoryConfirm => {
                "入力履歴をすべて消去します。これまでに確定した語句は、辞書にあるものを除いて、\
                 サジェストに出なくなります。サジェストから消した候補は、また出るようになります。\
                 元に戻すことはできません。よろしいですか?"
            }
            T::ClearHistoryDone => "入力履歴を消去しました。",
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
            T::LiveUnsureToggle => "言語モデルが迷った語句に印をつける(&T)",
            T::LiveUnsureHelp => {
                "言語モデルがほかの書き方とどちらにするか迷った語句の下に、破線を表示します。Ctrl+. を\
                 押すと、印のある語句に移って候補を開きます。このキーは「自分のキー設定」で変えられます。\
                 印がつくのは言語モデルが動いているときだけで、パスワード欄とプライベート モードでは\
                 つきません。既定ではオンです。"
            }
            T::NeuralHelp => {
                "辞書による変換の結果を、小さな言語モデルが確かめて直します。モデルはこのコンピューターの中で\
                 動き、入力した内容が外に出ることはありません。モデルがないときや遅すぎるときは、辞書だけで\
                 変換します。"
            }
            T::NeuralHowToGet => {
                "言語モデルが入っていません。入れるには、管理者として開いた Windows PowerShell で\
                 次のコマンドを実行します。インターネットからモデルのファイルを 1 つダウンロードし、\
                 models.lock に書かれた SHA-256 と照合します。tsubame のプログラムが、このコマンドを\
                 自分で実行することはありません。"
            }
            T::LearningToggle => "入力を学習する(&L)",
            T::LearningHelp => {
                "変換で選んだ候補を覚えて、次から先に出します。オフにすると、新しく覚えることも、\
                 覚えた内容を使うこともしません(覚えた内容は消えません)。"
            }
            T::ClearLearning => "学習した内容を消去(&C)...",
            T::ClearLearningConfirm => {
                "学習した内容と入力履歴をすべて消去します。サジェストから消した候補は、また出るように\
                 なります。元に戻すことはできません。よろしいですか?"
            }
            T::ClearLearningDone => "学習した内容を消去しました。",
            T::AddWord => "単語の登録(&W)...",
            T::OpenDictionary => "辞書ツール(&D)...",
            T::ImportDictionary => "ほかの IME の辞書を取り込む(&I)...",

            T::PageLearned => "覚えたこと",
            T::PageSafety => "安全のしくみ",
            T::GroupLearnedLists => "一覧",
            T::GroupStorage => "保存場所",
            T::GroupSafety => "いまの状態",
            T::LearnedHelp => "一覧は、下のボタンを押したときだけ、別のウィンドウに表示します。",
            T::ShowSpellings => "変換で覚えたことを表示する(&S)...",
            T::ShowWords => "覚えた言葉を表示する(&W)...",
            T::ShowHistory => "入力履歴を表示する(&Y)...",
            T::ShowHidden => "サジェストから消した候補を表示する(&G)...",
            T::OpenDataFolder => "保存場所のフォルダーを開く(&O)",
            T::SafetyModel => "言語モデル",
            T::SafetyNetwork => "通信",
            T::SafetyPrivate => "パスワード欄とプライベート モード",
            T::SafetySandboxed => "一部のストア アプリなど",
            T::SpellingsTitle => "変換で覚えたこと - tsubame",
            T::WordsTitle => "覚えた言葉 - tsubame",
            T::HistoryTitle => "入力履歴 - tsubame",
            T::HiddenTitle => "サジェストから消した候補 - tsubame",
            T::SpellingsNote => {
                "「よく使う」は変換で選んだ表記、「使わない」は先に出ていたのに選ばなかった表記です。\
                 同じ読みの行をすべて削除すると、その読みは覚える前の変換に戻ります。"
            }
            T::WordsNote => {
                "辞書にない言葉を確定したときに覚えたものです。削除すると、その言葉を忘れます。\
                 「変換で覚えたこと」にある同じ読みの行は残ります。"
            }
            T::HistoryNote => {
                "確定した語句で、サジェストに使います。削除すると、サジェストに出なくなります。\
                 辞書にもある語は「サジェストから消した候補」に移るので、あとから戻せます。"
            }
            T::HiddenNote => {
                "サジェストで消した候補のうち、辞書にある語です。ふだんの変換には出ます。「戻す」を\
                 押すか、その語を自分で入力して確定すると、またサジェストに出ます。"
            }
            T::LearnedListLabel => "一覧(&L):",
            T::LearnedEmpty => "まだ何も覚えていません。",
            T::HistoryEmpty => "入力履歴はまだありません。",
            T::HiddenEmpty => "サジェストから消した候補はありません。",
            T::PutBack => "戻す(&R)",
            T::MarkPreferred => "よく使う",
            T::MarkAvoided => "使わない",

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

            T::RomajiTitle => "ローマ字テーブル - tsubame",
            T::KeyTableTitle => "自分のキー設定 - tsubame",
            T::RomajiIntro => {
                "ローマ字入力で、どのキーからどのかなを入力するかの表です。Google 日本語入力の形式\
                 (タブ区切りのテキスト)のファイルを読み込むと、標準の表の代わりに使います。"
            }
            T::RomajiHowGoogle => {
                "Google 日本語入力: プロパティの [一般] → [ローマ字テーブル] の [編集...] で、\
                 [編集] → [エクスポート...] を選びます。"
            }
            T::KeyTableIntro => {
                "[キー操作] で選んだキー設定の上に、自分で決めたキーの割り当てを重ねます。Google 日本語\
                 入力の形式(タブ区切りのテキスト)のファイルを読み込みます。"
            }
            T::KeyTableHowGoogle => {
                "Google 日本語入力: プロパティの [一般] → [キー設定の選択] の [編集...] で、\
                 [編集] → [エクスポート...] を選びます。"
            }
            T::TableChooseFile => "読み込むファイルを選ぶ(&F)...",
            T::TableFileTitle => "読み込むファイルを選ぶ",
            T::TableContents => "ファイルの内容(&C):",
            T::TableNoFile => {
                "ファイルがまだ選ばれていません。選ぶと、使う前に、その内容をここに表示します。"
            }
            T::RomajiApply => "このテーブルを使う(&U)",
            T::KeyTableApply => "このキー設定を使う(&U)",
            T::KeyTableAlone => "キー設定に重ねず、このファイルだけを使う(&O)",
            T::TableExport => "書き出し(&X)...",
            T::TableReset => "標準に戻す(&B)...",
            T::RomajiResetConfirm => {
                "ローマ字テーブルを標準のものに戻します。読み込んだテーブルは消えます(先に書き出して\
                 おくと、あとで読み込み直せます)。よろしいですか?"
            }
            T::KeyTableResetConfirm => {
                "キー設定を標準の Microsoft IME のものに戻し、読み込んだ自分のキー設定を消します(先に\
                 書き出しておくと、あとで読み込み直せます)。よろしいですか?"
            }
            T::RomajiDefaultName => "romantable.txt",
            T::KeyTableDefaultName => "keymap.txt",
            T::RomajiApplied => {
                "ローマ字テーブルを読み込みました。開いているアプリでも、次に入力する語から使われます。"
            }
            T::KeyTableApplied => {
                "自分のキー設定を読み込みました。開いているアプリには、次にそのアプリに切り替えたときから\
                 使われます。"
            }
            T::RomajiResetDone => "標準のローマ字テーブルに戻しました。",
            T::KeyTableResetDone => "キー設定を標準に戻しました。",
            T::TableFormatNote => {
                "Google 日本語入力と同じ形式(タブ区切り、UTF-8)です。tsubame と Google 日本語入力で\
                 読み込めます。"
            }
            T::KeyTableNothingToExport => "自分のキー設定がないため、書き出すものがありません。",
            T::TableNotChanged => "何も変わっていません。",

            T::GroupVersion => "バージョン",
            T::UpdatesHelpMac => {
                "1 日に 1 回 github.com に新しいバージョンがあるかを問い合わせます。\
                 あれば、ダウンロードして確かめてから、インストーラーで開きます。\
                 インストールには管理者のパスワードが必要です。\
                 この Mac やあなたを識別する情報は送りません(GitHub には IP アドレス、時刻、\
                 tsubame のバージョンが伝わります)。\
                 この Mac のあなたのユーザーだけに適用されます。"
            }
            T::Connecting => "エンジンに接続しています。",
            T::Retry => "もう一度接続する",
            // The input method asks the host for these when it becomes
            // active in an application and after a key, at most once a
            // second (crates/tsubame-imk/src/core.rs, `refresh_keys`).
            T::InputMethodHelpMac => {
                "かな入力では、日本語キーボードのキーに書かれたかなを入力します。開いているアプリでも、\
                 次に入力するときから使われます。"
            }
            T::KeyPresetHelpMac => {
                "変換や確定などに使うキーを、どの IME に合わせるかを選びます。標準では、macOS の日本語入力に\
                 合わせたキー(ことえり)を使います。開いているアプリでも、次に入力するときから使われます。"
            }
            T::LiveHelpMac => {
                "入力している間に、かなを漢字かな混じりに変えて表示します。Space を押すと、表示している\
                 ものを文節ごとに変換し直して候補から選べます。自分で選んだものが書き換えられることは\
                 ありません。既定ではオンです。オフにすると、Space を押したときだけ変換します。"
            }
            T::LivePresetHelpMac => {
                "標準では、入力している語は、次の語を入力し始めるか手を止めると変換されます。"
            }
            T::NeuralHowToGetMac => {
                "言語モデルが入っていません。言語モデルの入ったパッケージを入れ直すと使えます。"
            }
            T::DictionaryEmptyMac => {
                "まだ単語が登録されていません。「取り込み」で、macOS の日本語入力やほかの IME に\
                 登録した単語を取り込めます。"
            }
            T::ImportIntroMac => {
                "macOS の日本語入力やほかの IME に登録した単語を、tsubame のユーザー辞書に取り込みます。\
                 まず、その IME で単語をファイルに書き出してください。"
            }
            T::ImportHowMac => {
                "macOS の日本語入力: 入力メニューの「ユーザ辞書を編集」で単語を選び(すべてなら Command + A)、\
                 Control キーを押しながらクリックして「書き出す」を選びます。「ユーザ辞書.plist」という\
                 ファイルができます。"
            }
        }
    }
}

/// A file's path for a line too narrow for it: the start of the path, "…",
/// and the file's name, as much of the start as fits; if not even the name
/// fits, the name's start and "…". `fits` says whether a text fits the
/// line; a longer text never fits where a shorter one does not. The path
/// is returned whole if it fits.
///
/// The windows do this themselves because Windows' own path ellipsis
/// (`SS_PATHELLIPSIS`) can leave a path that is only a little too long for
/// its label whole, and the label then cuts off its end.
pub fn shorten_path(path: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(path) {
        return path.to_string();
    }
    let chars: Vec<char> = path.chars().collect();
    // The name, with the separator before it: "\keymap.txt".
    let name_at = chars
        .iter()
        .rposition(|&c| c == '\\' || c == '/')
        .unwrap_or(0);
    let (start, name) = chars.split_at(name_at);
    let joined = |head: &[char], tail: &[char]| -> String {
        head.iter()
            .chain(std::iter::once(&'…'))
            .chain(tail)
            .collect()
    };
    // The longest start that fits; at most log2(length) measurements.
    let longest = |len: usize, text: &dyn Fn(usize) -> String| -> Option<usize> {
        let (mut lo, mut hi) = (0, len);
        if !fits(&text(0)) {
            return None;
        }
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if fits(&text(mid)) {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        Some(lo)
    };
    if !start.is_empty()
        && let Some(keep) = longest(start.len(), &|keep| joined(&start[..keep], name))
    {
        return joined(&start[..keep], name);
    }
    // The name without its separator, cut short: never all of it and "…".
    let name = if start.is_empty() { name } else { &name[1..] };
    match longest(name.len().saturating_sub(1), &|keep| {
        joined(&name[..keep], &[])
    }) {
        Some(keep) => joined(&name[..keep], &[]),
        None => "…".to_string(),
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
        Item::Toggle(Toggle::LiveUnsure) => T::LiveUnsureToggle,
        Item::Toggle(Toggle::Suggest) => T::SuggestToggle,
        Item::Toggle(Toggle::SuggestHistory) => T::SuggestHistoryToggle,
        Item::Toggle(Toggle::SuggestDictionary) => T::SuggestDictionaryToggle,
        Item::Action(Action::ClearLearning) => T::ClearLearning,
        Item::Action(Action::AddWord) => T::AddWord,
        Item::Action(Action::OpenDictionary) => T::OpenDictionary,
        Item::Action(Action::ImportDictionary) => T::ImportDictionary,
        Item::Action(Action::RomajiTable) => T::RomajiTable,
        Item::Action(Action::KeyTable) => T::KeyTable,
        Item::Action(Action::ClearHistory) => T::ClearHistory,
        Item::Action(Action::CheckForUpdates) => T::CheckForUpdates,
        Item::Action(Action::ShowLearned(List::Spellings)) => T::ShowSpellings,
        Item::Action(Action::ShowLearned(List::Words)) => T::ShowWords,
        Item::Action(Action::ShowLearned(List::History)) => T::ShowHistory,
        Item::Action(Action::ShowLearned(List::Hidden)) => T::ShowHidden,
        Item::Action(Action::OpenDataFolder) => T::OpenDataFolder,
        Item::Safety(Safety::Model) => T::SafetyModel,
        Item::Safety(Safety::Network) => T::SafetyNetwork,
        Item::Safety(Safety::Private) => T::SafetyPrivate,
        Item::Safety(Safety::Sandboxed) => T::SafetySandboxed,
        Item::Updates => T::UpdatesToggle,
        Item::Choice(Choice::KeyPreset) => T::KeyPresetLabel,
        Item::Choice(Choice::LivePreset) => T::LivePresetLabel,
        Item::Choice(Choice::LiveEnter) => T::LiveEnterLabel,
        Item::Choice(Choice::InputMethod) => T::InputMethodLabel,
        Item::Choice(Choice::SuggestCount) => T::SuggestCountLabel,
        Item::Choice(Choice::SuggestMinChars) => T::SuggestMinCharsLabel,
        // The folder's card has the folder's path at its top instead.
        Item::Count(_)
        | Item::NeuralLane
        | Item::UpdateStatus
        | Item::Learned
        | Item::Safety(Safety::Storage) => return "",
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
        (Lang::Ja, Choice::LiveEnter, "twice") => "残りを変換、もう一度で確定",
        (Lang::Ja, Choice::LiveEnter, "shown") => "表示どおりに確定",
        (Lang::Ja, Choice::LiveEnter, "convert") => "残りも変換して確定",
        (Lang::Ja, Choice::InputMethod, "romaji") => "ローマ字入力",
        (Lang::Ja, Choice::InputMethod, "kana") => "かな入力",
        (Lang::Ja, Choice::SuggestCount, _) => nth(&COUNTS, value),
        (Lang::Ja, Choice::SuggestMinChars, _) => nth(&CHARS, value),
        _ => value,
    }
}

const COUNTS: [&str; 9] = [
    "1 件", "2 件", "3 件", "4 件", "5 件", "6 件", "7 件", "8 件", "9 件",
];
const CHARS: [&str; 9] = [
    "1 文字", "2 文字", "3 文字", "4 文字", "5 文字", "6 文字", "7 文字", "8 文字", "9 文字",
];

/// The name of `value`, a number from 1 to 9, in `names`; the value itself
/// if it is not one.
fn nth(names: &[&'static str; 9], value: &'static str) -> &'static str {
    value
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| names.get(i))
        .copied()
        .unwrap_or(value)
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
        Item::Toggle(Toggle::LiveUnsure) => Some(T::LiveUnsureHelp.get(lang)),
        Item::Choice(Choice::InputMethod) => Some(T::InputMethodHelp.get(lang)),
        Item::Toggle(Toggle::Suggest) => Some(T::SuggestHelp.get(lang)),
        Item::Toggle(Toggle::SuggestHistory) => Some(T::SuggestHistoryHelp.get(lang)),
        Item::NeuralLane => Some(T::NeuralHelp.get(lang)),
        Item::Updates => Some(T::UpdatesHelp.get(lang)),
        Item::Learned => Some(T::LearnedHelp.get(lang)),
        _ => None,
    }
}

/// The label of a settings item as `system`'s window shows it. The Mac's
/// windows have no access keys, write no colon after a label beside its
/// control, and end the name of a button that opens a window with "…"
/// ([`mac_label`]).
pub fn item_label_on(lang: Lang, system: System, item: Item) -> String {
    match system {
        System::Windows => item_label(lang, item).to_string(),
        System::MacOs => mac_label(item_label(lang, item)),
    }
}

/// A label of the Windows program as a Mac's window writes it: without its
/// access key (`(&K)`, or `&` before the letter), without a colon at its
/// end, and with "…" for a closing "...".
pub fn mac_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut rest = label;
    while let Some(at) = rest.find("(&") {
        let after = &rest[at + 2..];
        let mut chars = after.chars();
        if let (Some(key), Some(')')) = (chars.next(), chars.next()) {
            out.push_str(&rest[..at]);
            rest = &after[key.len_utf8() + 1..];
        } else {
            // Not an access key in parentheses: the `&` goes below.
            out.push_str(&rest[..at + 2]);
            rest = after;
        }
    }
    out.push_str(rest);
    let mut out = out.replace('&', "");
    if let Some(start) = out.strip_suffix("...") {
        out = format!("{start}…");
    }
    while out.ends_with(':') || out.ends_with('：') {
        out.pop();
    }
    out
}

/// The explanation under a settings item in `system`'s window, if it has
/// one: the Windows text, or the Mac's where that one says what only
/// Windows does.
pub fn item_help_on(lang: Lang, system: System, item: Item) -> Option<&'static str> {
    if system == System::Windows {
        return item_help(lang, item);
    }
    let mac = match item {
        Item::Choice(Choice::InputMethod) => T::InputMethodHelpMac,
        Item::Choice(Choice::KeyPreset) => T::KeyPresetHelpMac,
        Item::Toggle(Toggle::LiveConversion) => T::LiveHelpMac,
        Item::Toggle(Toggle::Suggest) => T::SuggestHelpMac,
        Item::Choice(Choice::LivePreset) => T::LivePresetHelpMac,
        Item::Updates => T::UpdatesHelpMac,
        // It says how the taskbar's menu switches it.
        Item::Toggle(Toggle::SuggestHistory) => return None,
        _ => return item_help(lang, item),
    };
    Some(mac.get(lang))
}

/// What a card of [`Safety`] says now in `system`'s window. On the Mac,
/// macOS confines the model, the updater is each user's own, secure input
/// stops conversion as well, and private mode is switched in the input
/// menu.
pub fn safety_on(lang: Lang, system: System, safety: Safety, settings: &Settings) -> String {
    let Lang::Ja = lang;
    match (system, safety) {
        (System::MacOs, Safety::Model) if settings.model_safety() == ModelSafety::Confined => {
            "言語モデルは、macOS の仕組みでネットにつながらない状態にして動かしています。\
             ファイルへの書き込みや、ほかのプログラムの起動もできません。"
                .to_string()
        }
        (System::MacOs, Safety::Network) => {
            let mut lines =
                vec!["tsubame が通信するのは、更新の確認とダウンロードだけです。".to_string()];
            if let Some(updates) = settings.updates() {
                lines.extend(network_state_on(
                    System::MacOs,
                    updates,
                    env!("CARGO_PKG_VERSION"),
                ));
            }
            lines.join("\n")
        }
        // macOS's secure input: the input method composes nothing and
        // sends nothing to the host while it is on (docs/macos-frontend.md).
        // Private mode converts as usual and keeps nothing.
        (System::MacOs, Safety::Private) => {
            let mut lines = vec![
                "パスワード欄など、macOS が入力を保護している間は、tsubame は変換をせず、\
                 入力した内容を何も覚えません。",
                "プライベート モードがオンの間は、変換はしますが、入力した内容を何も覚えません。",
            ];
            match settings.private_mode() {
                Some(true) => lines
                    .push("いまはプライベート モードがオンです。入力メニューで切り替えられます。"),
                Some(false) => lines
                    .push("いまはプライベート モードはオフです。入力メニューで切り替えられます。"),
                None => {}
            }
            lines.join("\n")
        }
        (System::MacOs, Safety::Storage) => storage_state(System::MacOs, settings).join("\n"),
        _ => self::safety(lang, safety, settings),
    }
}

/// The neural lane's state in one line, in `system`'s window.
pub fn neural_state_on(lang: Lang, system: System, neural: Option<&Neural>) -> String {
    let said = neural_state(lang, neural);
    match system {
        System::Windows => said,
        System::MacOs => said.replace("tsubame-infer.exe", "tsubame-infer"),
    }
}

/// How to get the language model, said while there is none. On Windows
/// the window shows the command after it ([`fetch_model_command`]); the
/// Mac's package has the model in it.
pub fn neural_how_to_get(lang: Lang, system: System) -> &'static str {
    match system {
        System::Windows => T::NeuralHowToGet,
        System::MacOs => T::NeuralHowToGetMac,
    }
    .get(lang)
}

/// What a window says when a request to the host failed, in `system`'s
/// terms.
pub fn host_error_on(lang: Lang, system: System, error: HostError) -> &'static str {
    match (lang, system, error) {
        // The Windows text explains programs run as administrator; the Mac
        // has no host for those.
        (Lang::Ja, System::MacOs, HostError::NoUserData) => {
            "接続したエンジンは利用者のデータ(ユーザー辞書と学習)を扱っていません。"
        }
        // The launchd agent starts the installed host at login.
        (Lang::Ja, System::MacOs, HostError::TooOld) => {
            "動いているエンジン(tsubame-host)が古く、この操作に対応していません。\
             ログアウトしてログインし直すと、新しいエンジンが起動します。"
        }
        _ => host_error(lang, error),
    }
}

/// The 更新 page of the macOS settings app: the installed version, who
/// decides if an organisation does, what the updater last found
/// (`None`: not read yet), and how to update by hand.
pub fn mac_updates(lang: Lang, installed: &str, updates: Option<&Updates>) -> String {
    let Lang::Ja = lang;
    let mut lines = vec![format!("インストールされているバージョン: {installed}")];
    if let Some(updates) = updates {
        lines.extend(by_organisation(updates));
        lines.extend(mac_last_check("最後の確認", updates, installed));
    }
    lines.push(
        "新しいバージョンは、tsubame のサイト(https://tattsun.github.io/tsubame/)から\
         ダウンロードして、インストーラーを開いても入ります。設定と覚えたことは、そのまま残ります。"
            .to_string(),
    );
    lines.join("\n")
}

/// What the 更新 page says of the switch when an organisation decides.
fn by_organisation(updates: &Updates) -> Option<String> {
    updates.policy.map(|on| match on {
        true => "組織の設定でオンになっています。".to_string(),
        false => "組織の設定でオフになっています。".to_string(),
    })
}

/// The text of a count, with its value (`None`: not known).
pub fn count(lang: Lang, count: Count, value: Option<u32>) -> String {
    let value = value.map_or_else(|| "—".to_string(), |v| number(v as usize));
    match (lang, count) {
        (Lang::Ja, Count::Entries) => format!("登録されている単語: {value} 語"),
        (Lang::Ja, Count::Lessons) => format!("学習した読みと表記の組: {value} 組"),
        (Lang::Ja, Count::History) => format!("入力履歴: {value} 件"),
    }
}

/// A sentence that says what is so, and one that says more about it or
/// what to do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Said {
    what: String,
    more: Option<String>,
}

impl Said {
    fn new(what: impl Into<String>) -> Said {
        Said {
            what: what.into(),
            more: None,
        }
    }

    fn and(self, more: impl Into<String>) -> Said {
        Said {
            more: Some(more.into()),
            ..self
        }
    }

    /// With the number of the error, for whoever asks for help.
    fn code(mut self, code: Option<u32>) -> Said {
        if let Some(code) = code {
            let end = self.more.as_mut().unwrap_or(&mut self.what);
            end.push_str(&format!("(エラー {code})"));
        }
        self
    }

    fn whole(self) -> String {
        self.what + self.more.as_deref().unwrap_or("")
    }
}

/// The state of automatic updates on Windows: a line that says what is so
/// now (`now`, a run of the updater, or what the last check came to), and
/// a few under it that say more.
pub fn updates_page(lang: Lang, updates: Option<&Updates>, now: &Now, installed: &str) -> String {
    let first = updates_now(lang, updates, now, installed);
    let details = updates_details(lang, updates, now, installed);
    if first.is_empty() {
        return details;
    }
    format!("{first}\n{details}")
}

/// The first line of [`updates_page`].
fn updates_now(lang: Lang, updates: Option<&Updates>, now: &Now, installed: &str) -> String {
    let Lang::Ja = lang;
    updates_said(updates, now, installed).what
}

/// The lines under [`updates_now`]: more about it, the installed version,
/// the programs that still run an older one, who decides, and when the
/// last check was.
fn updates_details(lang: Lang, updates: Option<&Updates>, now: &Now, installed: &str) -> String {
    let Lang::Ja = lang;
    let mut lines = Vec::from_iter(updates_said(updates, now, installed).more);
    lines.push(format!("インストールされているバージョン: {installed}"));
    let Some(updates) = updates else {
        return lines.join("\n");
    };
    lines.extend(older_programs(lang, &updates.older));
    if !updates.installed {
        return lines.join("\n");
    }
    lines.extend(by_organisation(updates));
    lines.push(match &updates.last {
        Some(last) => format!("最後の確認: {}", checked_at(last)),
        None => "最後の確認: まだありません".to_string(),
    });
    lines.join("\n")
}

/// What the 更新 page says first. A run that goes on comes before
/// everything else; then whether there are any checks at all.
fn updates_said(updates: Option<&Updates>, now: &Now, installed: &str) -> Said {
    let slow = |said: Said, slow: bool| {
        if slow {
            said.and("時間がかかっています。つながらないときは、インターネットの接続を確かめてください。")
        } else {
            said
        }
    };
    match now {
        Now::Checking { slow: long } => {
            return slow(Said::new("新しいバージョンがあるか確認しています…"), *long);
        }
        Now::Downloading {
            version,
            percent,
            slow: long,
        } => {
            let percent = percent.map(|p| format!(" {p}%")).unwrap_or_default();
            let what = format!(
                "{}が見つかりました。ダウンロードしています…{percent}",
                named(version.as_deref())
            );
            return slow(Said::new(what), *long);
        }
        Now::Installing { version } => {
            let what = format!("{}をインストールしています…", named(version.as_deref()));
            return Said::new(what).and(
                "この画面はいったん閉じます。終わったら開き直してください。\
                 終わるまで、変換が少し止まることがあります。",
            );
        }
        Now::Quiet | Now::NotStarted | Now::CutOff | Now::Installed { .. } => {}
    }
    let Some(updates) = updates else {
        return Said::default();
    };
    if !updates.installed {
        return Said::new("インストーラーを使わずに入れた tsubame には自動更新がありません。")
            .and("インストーラーで入れると使えます。");
    }
    if !updates.on() {
        return if updates.policy.is_none() && updates.answer.is_none() {
            Said::new("更新を自動で確認するかは、まだ決まっていません。")
                .and("決まるまでは確認しません。")
        } else {
            Said::new("更新の自動確認はオフです。")
        };
    }
    match (now, &updates.last) {
        (Now::NotStarted, _) => Said::new("確認を始められませんでした。")
            .and("少し待ってから、もう一度お試しください。"),
        (Now::CutOff, _) => Said::new("前の確認は、途中で止まりました。")
            .and("「今すぐ確認する」を押すと、もう一度試します。"),
        (Now::Installed { version }, _) => {
            Said::new(format!("{}に更新しました。", named(Some(version))))
        }
        (_, Some(last)) => check_found(last, installed),
        (_, None) => Said::new("まだ一度も確認していません。"),
    }
}

/// A version at the start of a sentence, if it has the form of one.
fn named(version: Option<&str>) -> String {
    match version.filter(|v| release_version(v).is_some()) {
        Some(version) => format!("{version} "),
        None => "新しいバージョン".to_string(),
    }
}

/// The lines that name the programs that still run an older version of
/// the text service (none if there are none).
pub fn older_programs(lang: Lang, names: &[String]) -> Vec<String> {
    let Lang::Ja = lang;
    if names.is_empty() {
        return Vec::new();
    }
    vec![
        format!(
            "次のアプリでは前のバージョンの tsubame が動いています: {}",
            names.join("、")
        ),
        "アプリを開き直すと新しいバージョンになります。".to_string(),
    ]
}

/// When the updater's last check ended, as the pages show it: by the
/// machine's clock if the window knew it, or else
/// 2026-12-12T10:00:00Z as "2026-12-12 10:00 (UTC)".
fn checked_at(last: &LastCheck) -> String {
    match (&last.local, is_time(&last.checked)) {
        (Some(local), _) => local.clone(),
        (None, true) => format!("{} {} (UTC)", &last.checked[..10], &last.checked[11..16]),
        (None, false) => "不明".to_string(),
    }
}

/// What the Mac's updater last found, under `label`: when, and what it
/// came to, in this program's own sentence for each outcome. Any program of
/// the user may write the updater's preferences, so none of their words is
/// shown (`result` is not): a time and a version are shown only when they
/// have their forms, and anything else reads as a result that cannot be
/// read. A version not newer than `installed` was installed after the
/// check, so it reads as up to date.
///
/// While updates are on, a last line says that it has been like this for
/// long ([`LONG`]): no check has ended since (the updater is not started),
/// or each of them came to nothing. For whatever reason: the ones that no
/// later check mends are among them, as when tsubame's keys were replaced.
fn mac_last_check(label: &str, updates: &Updates, installed: &str) -> Vec<String> {
    let Some(last) = &updates.last else {
        return vec![format!("{label}: まだありません")];
    };
    let unreadable = "最後の確認の結果を読み取れませんでした。".to_string();
    let checked = format!("{label}: {}", checked_at(last));
    if !is_time(&last.checked) {
        return vec![checked, unreadable];
    }
    let version = last.version.as_deref().and_then(release_version);
    let newer = version.is_some_and(|v| release_version(installed).is_none_or(|i| v > i));
    let named = last
        .version
        .as_deref()
        .filter(|_| version.is_some())
        .unwrap_or("");
    let found = match last.outcome.as_str() {
        "up-to-date" => LATEST.to_string(),
        "no-release" => "更新を配布しているリリースはまだありません。".to_string(),
        "not-signed" => {
            "最新のリリースには更新の署名がまだないため、何もしませんでした。".to_string()
        }
        "check-failed" => {
            // It does not say why: the connection, or what came back.
            "github.com から更新の情報を受け取れないため、確認できませんでした。\
             あとで、もう一度試します。"
                .to_string()
        }
        "refused" => unverified().whole(),
        // The one outcome that installing again mends.
        "state-unreadable" => "更新の記録を読めないため、自動の更新を止めています。\
                               tsubame のサイトから最新版を入れ直すと、また動きます。"
            .to_string(),
        "broken" => "更新の記録を保存する場所を使えないため、更新を確認できません。\
                     Mac の空き容量を確かめてください。あとで、もう一度試します。"
            .to_string(),
        "offered" | "available" | "not-installed" | "cannot-check" | "waiting"
        | "install-by-hand"
            if version.is_none() =>
        {
            unreadable
        }
        "offered" | "available" | "not-installed" | "cannot-check" | "waiting"
        | "install-by-hand"
            if !newer =>
        {
            LATEST.to_string()
        }
        "offered" => {
            format!(
                "{named} をダウンロードして確かめ、インストーラーで開きました。インストールを待っています。"
            )
        }
        "available" => format!("{named} があります。"),
        "not-installed" => format!(
            "{named} は、ダウンロードや確認などがうまくいかなかったため、インストーラーで開いていません。"
        ),
        "cannot-check" => format!(
            "{named} をダウンロードしましたが、確認の結果を読み取れなかったため、開いていません。\
             次の確認で、もう一度確かめます。"
        ),
        "waiting" => format!(
            "{named} の更新が 3 回続けて失敗したため、次のバージョンが出るまでダウンロードしません。"
        ),
        "install-by-hand" => format!(
            "{named} が出ています。いまのバージョンからは自動で更新できないため、\
             tsubame のサイトからダウンロードして入れてください。"
        ),
        _ => unreadable,
    };
    let long = |since: Option<&str>| {
        updates.on()
            && updates
                .now
                .zip(since.and_then(seconds))
                .is_some_and(|(now, since)| now >= since + LONG)
    };
    let mut lines = vec![checked];
    let not_checked = "2 週間以上、更新を確認できていません。\
                       新しいバージョンが出ていないか、tsubame のサイトで確かめてください。";
    let still = match last.outcome.as_str() {
        // It says what to do already.
        "state-unreadable" => None,
        _ if long(Some(&last.checked)) => Some(not_checked),
        _ if !long(last.failing_since.as_deref()) => None,
        "no-release" | "not-signed" | "check-failed" | "refused" => Some(not_checked),
        "not-installed" | "cannot-check" | "waiting" if newer => Some(
            "この状態が 2 週間以上続いています。\
             tsubame のサイトで新しいバージョンを確かめてください。",
        ),
        _ => None,
    };
    // What was the latest then may not be now.
    if still.is_none() || found != LATEST {
        lines.push(found);
    }
    lines.extend(still.map(str::to_string));
    lines
}

/// What the 更新 page says of a version that is the latest.
const LATEST: &str = "最新です。";

/// What it says after an update that was not installed.
const STILL: &str = "今のバージョンはそのまま使えます。";

/// What it says of an update that did not check out.
fn unverified() -> Said {
    Said::new("更新が本物か確かめられなかったため、入れませんでした。").and(STILL)
}

/// How long the Mac's updater may come to nothing before the 更新 page says
/// so: two weeks, longer than a Mac usually rests while its user is away.
const LONG: u64 = 14 * 24 * 60 * 60;

/// A release's version, `a.b.c` with numbers of at most five digits;
/// `None` for anything else.
pub(crate) fn release_version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let mut version = [0; 3];
    for part in &mut version {
        let digits = parts.next()?;
        if digits.is_empty() || digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *part = digits.parse().ok()?;
    }
    parts.next().is_none().then_some(version)
}

/// What the Windows updater's last check came to, in this program's own
/// words (the updater's are English, for its log). A version not newer than
/// `installed` was installed since by other means.
fn check_found(last: &LastCheck, installed: &str) -> Said {
    let version = last.version.as_deref().and_then(release_version);
    let installed = release_version(installed);
    let there = version.is_some() && version <= installed;
    let named = named(last.version.as_deref());
    let later = "時間をおいて、もう一度お試しください。";
    let reason = last.reason.as_deref().unwrap_or("");
    match last.outcome.as_str() {
        "up-to-date" => Said::new(LATEST),
        "available" | "not-installed" | "install-failed" if there => Said::new(LATEST),
        "updated" => Said::new(format!("{named}に更新しました。")),
        "available" => Said::new(format!("{named}があります。")),
        "no-release" => Said::new("更新を配布しているリリースはまだありません。"),
        "not-signed" => Said::new("最新のリリースはまだ署名されていないため、何もしませんでした。"),
        "check-failed" => match reason {
            "unreachable" => Said::new("github.com につながらないため、確認できませんでした。")
                .and("インターネットの接続を確かめて、もう一度お試しください。"),
            "timeout" => Said::new("github.com から返事がないため、確認をやめました。").and(later),
            "server" => {
                Said::new("github.com から正しい返事がないため、確認できませんでした。").and(later)
            }
            _ => Said::new("確認できませんでした。").and(later),
        }
        .code(last.code),
        "refused" => unverified(),
        "not-installed" => match reason {
            "unreachable" | "timeout" | "server" => {
                Said::new(format!("{named}のダウンロードが途中で止まりました。")).and(STILL)
            }
            "disk" => Said::new(format!(
                "空き容量が足りないため、{named}を入れられませんでした。"
            ))
            .and("空き容量を増やして、もう一度お試しください。"),
            "unverified" => unverified(),
            "too-old" => Said::new(format!(
                "今のバージョンが古いため、{named}に自動では更新できません。"
            ))
            .and("tsubame のサイトから最新版を入れてください。"),
            _ => Said::new(format!("{named}を入れられませんでした。")).and(STILL),
        }
        .code(last.code),
        "install-failed" => Said::new(format!("{named}を入れられませんでした。"))
            .and(STILL)
            .code(last.code),
        "waiting" => Said::new("更新が 3 回続けて失敗したため、毎日の確認は止まっています。")
            .and("「今すぐ確認する」で再び試します。"),
        "broken" => Said::new("更新用のフォルダーに問題があるため、確認できませんでした。"),
        _ => Said::new("最後の確認の結果を読み取れませんでした。"),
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
        NeuralState::Paused => "休止中: 検証が時間内に終わらないため、数秒ずつ休んでいます",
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
        // The numbers are the core's limits; a test holds them together.
        (Lang::Ja, HostError::Full) => {
            "ユーザー辞書の上限を超えるため追加できません\
             (全体で 100,000 語、1 つの読みに 1,024 語、読みの合計 1,000,000 文字まで)。"
        }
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
    edit_error_on(lang, System::Windows, error)
}

/// Why an edit did not happen, in `system`'s words for the host's errors
/// ([`host_error_on`]).
pub fn edit_error_on(lang: Lang, system: System, error: EditError) -> String {
    match (lang, error) {
        (Lang::Ja, EditError::Gone) => {
            "この単語はもう辞書にありません(ほかのプログラムが削除しました)。".to_string()
        }
        (Lang::Ja, EditError::Host(error)) => {
            format!(
                "変更できませんでした。辞書は元のままです。{}",
                host_error_on(lang, system, error)
            )
        }
        (Lang::Ja, EditError::Lost(error)) => format!(
            "変更の途中で失敗し、元の単語を戻せませんでした。一覧を確かめてください。{}",
            host_error_on(lang, system, error)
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
        (Lang::Ja, OpenError::Read(ReadError::BinaryPlist)) => {
            "バイナリ形式の plist ファイルです。macOS のユーザ辞書は、書き出したときの XML 形式のファイルなら取り込めます。"
        }
        (Lang::Ja, OpenError::Read(ReadError::NotReplacements)) => {
            "plist ファイルですが、macOS のユーザ辞書(テキスト置換)を書き出したものとして読めません。"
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
        Some(Source::MacTextReplacements) => "、macOS のユーザ辞書の形式",
        _ => "",
    };
    let mac = file.source == Some(Source::MacTextReplacements);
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
        lines.push(if mac {
            format!(
                "単語として読めない項目が {} 件あり、取り込みません({} 番目{more})。",
                number(file.invalid_lines),
                shown.join("、")
            )
        } else {
            format!(
                "単語として読めない行が {} 行あり、取り込みません({} 行目{more})。",
                number(file.invalid_lines),
                shown.join("、")
            )
        });
    }
    if file.latin_readings > 0 {
        lines.push(format!(
            "読みが半角の英数字や記号だけの項目が {} 件あります。英語の入力で使う置き換えなので、取り込みません。",
            number(file.latin_readings)
        ));
    }
    if mac && !file.entries.is_empty() {
        lines.push("品詞は書かれていないため、すべて名詞として登録します。".to_string());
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
            "サジェストのみの単語が {} 語あります。サジェストにだけ出し、変換の候補には出しません。",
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
    if outcome.over_limit > 0 {
        lines.push(format!(
            "{} 語は、ユーザー辞書の上限を超えるため追加していません\
             (全体で {} 語、1 つの読みに {} 語、読みの合計 {} 文字まで)。",
            number(outcome.over_limit),
            number(MAX_ENTRIES),
            number(MAX_ENTRIES_PER_READING),
            number(MAX_READING_CHARS)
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

/// The sizes of the lists of what was learned, in one line. What was taken
/// off the suggestions is left out for a host that has no such list.
pub fn learned_sizes(lang: Lang, settings: &Settings) -> String {
    let Lang::Ja = lang;
    let size = |list| settings.learned(list).map(|n| number(n as usize));
    match (
        size(List::Spellings),
        size(List::Words),
        size(List::History),
    ) {
        (Some(spellings), Some(words), Some(history)) => {
            let hidden = size(List::Hidden).map_or_else(String::new, |hidden| {
                format!("、サジェストから消した候補: {hidden} 件")
            });
            format!(
                "変換で覚えたこと: {spellings} 件、覚えた言葉: {words} 件、入力履歴: {history} 件{hidden}"
            )
        }
        _ => "件数は、エンジンにつながると表示します。".to_string(),
    }
}

/// The title of a list's window.
pub fn list_title(lang: Lang, list: List) -> &'static str {
    match list {
        List::Spellings => T::SpellingsTitle,
        List::Words => T::WordsTitle,
        List::History => T::HistoryTitle,
        List::Hidden => T::HiddenTitle,
    }
    .get(lang)
}

/// What a list's window says under it about its rows.
pub fn list_note(lang: Lang, list: List) -> &'static str {
    match list {
        List::Spellings => T::SpellingsNote,
        List::Words => T::WordsNote,
        List::History => T::HistoryNote,
        List::Hidden => T::HiddenNote,
    }
    .get(lang)
}

/// What a list's window says while the list is empty.
pub fn list_empty(lang: Lang, list: List) -> &'static str {
    match list {
        List::Spellings | List::Words => T::LearnedEmpty,
        List::History => T::HistoryEmpty,
        List::Hidden => T::HiddenEmpty,
    }
    .get(lang)
}

/// The title of a column of a list.
pub fn list_column(lang: Lang, list: List, column: ListColumn) -> &'static str {
    match (lang, list, column) {
        (Lang::Ja, _, ListColumn::Reading) => "読み",
        (Lang::Ja, List::Spellings, ListColumn::Text) => "表記",
        (Lang::Ja, List::Words, ListColumn::Text) => "言葉",
        (Lang::Ja, List::History, ListColumn::Text) => "確定した語句",
        (Lang::Ja, List::Hidden, ListColumn::Text) => "候補",
        (Lang::Ja, _, ListColumn::Mark) => "使い方",
    }
}

/// What a learned spelling does, in a word.
pub fn mark(lang: Lang, mark: Mark) -> &'static str {
    match mark {
        Mark::Preferred => T::MarkPreferred,
        Mark::Avoided => T::MarkAvoided,
    }
    .get(lang)
}

/// "12 件" or, while searching, "3 / 12 件".
pub fn list_rows(lang: Lang, shown: usize, total: usize) -> String {
    let Lang::Ja = lang;
    if shown == total {
        format!("{} 件", number(total))
    } else {
        format!("{} / {} 件", number(shown), number(total))
    }
}

/// The button that takes the chosen rows off a list.
pub fn list_button(list: List) -> T {
    match list {
        List::Spellings | List::Words | List::History => T::Delete,
        List::Hidden => T::PutBack,
    }
}

/// The question before forgetting `n` pairs of a list
/// ([`List::is_final`]).
pub fn forget_confirm(lang: Lang, n: usize) -> String {
    let Lang::Ja = lang;
    format!(
        "選んだ {} 件を忘れます。元に戻すことはできません。よろしいですか?",
        number(n)
    )
}

/// What a list's window says once `n` pairs are off it.
pub fn forgotten(lang: Lang, list: List, n: usize) -> String {
    let Lang::Ja = lang;
    match list {
        List::Spellings | List::Words | List::History => {
            format!("{} 件を忘れました。", number(n))
        }
        List::Hidden => format!("{} 件を戻しました。またサジェストに出ます。", number(n)),
    }
}

/// The files of the user's data, each with what it holds, as
/// docs/user-data.md lists them.
const DATA_FILES: &[(&str, &str)] = &[
    ("user-dictionary.tsv", "登録した単語"),
    ("learning.tsv", "変換で覚えたことと、覚えた言葉"),
    ("input-history.tsv", "入力履歴"),
    ("hidden-suggestions.tsv", "サジェストから消した候補"),
    ("settings.tsv", "変更した設定"),
    ("keys.tsv、romaji.tsv", "自分のキー設定と、ローマ字テーブル"),
    (
        "learning.off",
        "学習をオフにしている間だけある、空のファイル",
    ),
    (
        "名前が .damaged か .before-repair で終わるファイル",
        "読めなかったファイルを残したもの",
    ),
];

/// The ones of them that are encrypted on Windows.
const ENCRYPTED_FILES: [&str; 2] = ["input-history.tsv", "hidden-suggestions.tsv"];

/// Windows only: elsewhere private mode ends with the host.
const PRIVATE_FILE: (&str, &str) = (
    "private.session",
    "プライベート モードを、サインアウトするまで続けるための記録",
);

/// What a card of [`Safety`] says now, under its title: a few lines, each
/// what the host or the machine reports.
pub fn safety(lang: Lang, safety: Safety, settings: &Settings) -> String {
    let Lang::Ja = lang;
    let mut lines: Vec<String> = Vec::new();
    match safety {
        Safety::Model => lines.push(
            match settings.model_safety() {
                ModelSafety::Confined => {
                    "言語モデルは、Windows の仕組みでネットにつながらない状態にして動かしています。\
                     ファイルへの書き込みや、ほかのプログラムの起動もできません。"
                }
                ModelSafety::NotConfined => {
                    "言語モデルは動いていますが、ネットにつながらない状態にはなっていません。"
                }
                ModelSafety::Resting { confined: true } => {
                    "言語モデルは、確認が時間内に終わらないため休んでいます。しばらくすると、\
                     また動き始めます。休んでいる間も、ネットにつながらない状態のままです。"
                }
                ModelSafety::Resting { confined: false } => {
                    "言語モデルは、確認が時間内に終わらないため休んでいます。しばらくすると、\
                     また動き始めます。"
                }
                ModelSafety::Starting => "言語モデルを起動しているところです。",
                ModelSafety::CouldNotConfine => {
                    "ネットにつながらない状態にできなかったので、言語モデルは止めてあります。\
                     変換には辞書だけを使います。"
                }
                ModelSafety::NoModel => "言語モデルは入っていません。変換には辞書だけを使います。",
                ModelSafety::Off => {
                    "言語モデルは止まっています。変換には辞書だけを使います。理由は「言語モデル」の\
                     ページに表示しています。"
                }
                ModelSafety::Unknown => "言語モデルの状態がわかりません。",
            }
            .to_string(),
        ),
        Safety::Network => {
            lines.push("tsubame が通信するのは、更新の確認とダウンロードだけです。".to_string());
            if let Some(updates) = settings.updates() {
                lines.extend(network_state(updates, env!("CARGO_PKG_VERSION")));
            }
        }
        Safety::Private => {
            lines.push(
                "アプリがパスワード欄として示している欄では変換せず、何も覚えません。\
                 プライベート モードがオンの間も、入力した内容を何も覚えません。"
                    .to_string(),
            );
            match settings.private_mode() {
                Some(true) => lines.push(
                    "いまはプライベート モードがオンです。「全般」のページで切り替えられます。"
                        .to_string(),
                ),
                Some(false) => lines.push(
                    "いまはプライベート モードはオフです。「全般」のページで切り替えられます。"
                        .to_string(),
                ),
                None => {}
            }
        }
        Safety::Sandboxed => lines.push(
            "Windows が保護された環境で動かしているアプリ(一部のストア アプリや、\
             スタート メニューの検索欄など)で入力した内容は覚えません。\
             これまでに覚えた内容は、そうしたアプリでも変換に使います。"
                .to_string(),
        ),
        Safety::Storage => lines.extend(storage_state(System::Windows, settings)),
    }
    lines.join("\n")
}

/// The folder of the user's data, who can read it, and its files, in
/// `system`'s window.
fn storage_state(system: System, settings: &Settings) -> Vec<String> {
    let mut lines = vec![match settings.data_dir() {
        Some(dir) => dir.to_string(),
        None => "保存場所がわかりません。".to_string(),
    }];
    // The history is encrypted only on Windows, and only there can that
    // fail. Right after the folder: a card keeps the height it had when the
    // window opened, and what no longer fits is cut off at its end.
    if system == System::Windows {
        let notices = settings.history_notices();
        if notices.unsaved {
            lines.push(
                "いまは入力履歴を保存できていません。保存は自動でやり直しています。変換には\
                 影響しませんが、このままパソコンを終了すると、保存できていない分は残りません。"
                    .to_string(),
            );
        }
        if notices.began_anew {
            lines.push(
                "前の入力履歴を開けなかったので、新しく始めました。Windows のパスワードを\
                 リセットしたときなどに起こります。前の履歴は、「サジェスト」のページの\
                 「入力履歴を消去」でいっしょに消えます。"
                    .to_string(),
            );
        }
    }
    // The host keeps no user data in a folder that fails its checks, so
    // this is said only while it keeps some.
    if settings.error().is_none() {
        let mut said =
            "このフォルダーの権限は、あなたのユーザー アカウントだけに与えてあります。".to_string();
        // On the Mac, macOS asks before another program opens a release's
        // folder (docs/user-data.md, "Who can read it").
        if system == System::Windows {
            said.push_str("あなたが動かすほかのプログラムからは読めます。");
        }
        lines.push(said);
    }
    let private = (system == System::Windows).then_some(&PRIVATE_FILE);
    lines.extend(DATA_FILES.iter().chain(private).map(|&(name, holds)| {
        let encrypted = system == System::Windows && ENCRYPTED_FILES.contains(&name);
        let how = if encrypted {
            "(暗号化して保存)"
        } else {
            ""
        };
        format!("{name}: {holds}{how}")
    }));
    lines
}

/// The longest a card of [`Safety`] says, in lines, for the room the window
/// keeps for it.
pub fn safety_lines(safety: Safety) -> usize {
    match safety {
        Safety::Model => 3,
        Safety::Network => 5,
        Safety::Private => 3,
        Safety::Sandboxed => 2,
        // Who can read the folder takes two lines.
        Safety::Storage => 4 + DATA_FILES.len(),
    }
}

/// Whether the updater checks, and what it last found, for a tsubame of
/// this `version`.
fn network_state(updates: &Updates, version: &str) -> Vec<String> {
    network_state_on(System::Windows, updates, version)
}

/// [`network_state`], in `system`'s window: on the Mac each user's
/// updater, which checks unless switched off, and its own sentences.
fn network_state_on(system: System, updates: &Updates, version: &str) -> Vec<String> {
    if system == System::MacOs {
        let mut lines = vec![
            match (updates.policy, updates.on()) {
                (Some(true), _) => {
                    "組織の設定で、更新を 1 日に 1 回、自動で確認するようになっています。"
                }
                (Some(false), _) => "組織の設定で、更新の自動確認はオフになっています。",
                (None, true) => "更新を 1 日に 1 回、自動で確認する設定です。",
                (None, false) => "更新の自動確認はオフです。",
            }
            .to_string(),
        ];
        match &updates.last {
            Some(_) => lines.extend(mac_last_check("最後に確認した日時", updates, version)),
            None => lines.push("まだ一度も確認していません。".to_string()),
        }
        return lines;
    }
    if !updates.installed {
        return vec![
            "インストーラーを使わずに入れた tsubame には自動更新がないため、更新の確認もしません。"
                .to_string(),
        ];
    }
    let mut lines = vec![
        match (updates.policy, updates.answer) {
            (Some(true), _) => "組織の設定で、更新を自動で確認するようになっています。",
            (Some(false), _) => "組織の設定で、更新の自動確認はオフになっています。",
            (None, Some(true)) => "更新を 1 日に 1 回、自動で確認する設定です。",
            (None, Some(false)) => "更新の自動確認はオフです。",
            (None, None) => {
                "更新を自動で確認するかは、まだ決まっていません。決まるまでは確認しません。"
            }
        }
        .to_string(),
    ];
    match &updates.last {
        Some(last) => {
            lines.push(format!("最後に確認した日時: {}", checked_at(last)));
            lines.push(check_found(last, version).whole());
        }
        None => lines.push("まだ一度も確認していません。".to_string()),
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

/// A text of the window of `table`: `romaji` for the romaji table, `keys`
/// for the key table.
pub fn of(table: Table, romaji: T, keys: T) -> T {
    match table {
        Table::Romaji => romaji,
        Table::Keys => keys,
    }
}

/// How a preset is named in the windows.
fn preset_name(lang: Lang, preset: Preset) -> &'static str {
    choice_value(lang, Choice::KeyPreset, preset.name())
}

/// What is in use, in a line.
pub fn table_in_use(lang: Lang, in_use: &InUse) -> String {
    let Lang::Ja = lang;
    match in_use {
        InUse::BuiltInRomaji { rules } => {
            format!(
                "使用中: 標準のローマ字テーブル({} 個の規則)",
                number(*rules)
            )
        }
        InUse::OwnRomaji { rules } => {
            format!(
                "使用中: 読み込んだローマ字テーブル({} 個の規則)",
                number(*rules)
            )
        }
        InUse::UnusableRomaji => {
            "使用中: 標準のローマ字テーブル。読み込んだテーブルは使えない規則を\
                                  含むため、使っていません。読み込み直すか、標準に戻してください。"
                .to_string()
        }
        InUse::Keys {
            preset: Preset::None,
            lines,
        } => format!("使用中: 自分のキー設定だけ({} 行)", number(*lines)),
        InUse::Keys { preset, lines: 0 } => format!(
            "使用中: {} のキー設定(自分のキー設定はありません)",
            preset_name(lang, *preset)
        ),
        InUse::Keys { preset, lines } => format!(
            "使用中: {} のキー設定に、自分のキー設定 {} 行を重ねたもの",
            preset_name(lang, *preset),
            number(*lines)
        ),
    }
}

pub fn table_read_error(lang: Lang, table: Table, error: table::ReadError) -> String {
    let Lang::Ja = lang;
    match error {
        table::ReadError::Io(_) => "ファイルを開けませんでした。".to_string(),
        table::ReadError::TooLong => format!(
            "ファイルが大きすぎます({} は {} バイトまでです)。",
            match table {
                Table::Romaji => "ローマ字テーブル",
                Table::Keys => "キー設定",
            },
            number(table.max_bytes())
        ),
        table::ReadError::NotText => {
            "テキスト ファイルとして読めません(UTF-8 か、BOM 付きの UTF-16 にしてください)。"
                .to_string()
        }
        table::ReadError::ControlCharacter => {
            "タブと改行のほかに、制御文字が含まれています。".to_string()
        }
    }
}

/// A text of the user's file, as a reason quotes it: at most 24
/// characters, nothing that is not printable.
fn quoted(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(24)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if text.chars().count() > 24 {
        out.push('…');
    }
    format!("「{out}」")
}

fn romaji_why(lang: Lang, why: &RomajiWhy) -> String {
    let Lang::Ja = lang;
    match why {
        RomajiWhy::NoRules => "規則が 1 つもありません。".to_string(),
        RomajiWhy::TooManyRules => format!(
            "規則が {} 個を超えています(Google 日本語入力と同じ上限です)。",
            number(MAX_USER_RULES)
        ),
        RomajiWhy::InputTooLong => {
            format!("入力が {MAX_USER_INPUT_CHARS} 文字を超えています。")
        }
        RomajiWhy::OutputTooLong => {
            format!("出力が {MAX_USER_OUTPUT_CHARS} 文字を超えています。")
        }
        RomajiWhy::NextInputTooLong => {
            "次の入力(3 つ目の欄)が入力より短くないため、入力が終わらなくなります。".to_string()
        }
        RomajiWhy::Other(message) => message.clone(),
    }
}

fn key_why(lang: Lang, why: &Why) -> String {
    let Lang::Ja = lang;
    match why {
        Why::TooLong => format!(
            "{} バイトを超える部分は読みません。",
            number(MAX_TABLE_BYTES)
        ),
        Why::TooManyLines => format!("{} 行を超える部分は読みません。", number(MAX_TABLE_LINES)),
        Why::NotThreeFields => {
            "タブで区切った 3 つの欄(状態、キー、コマンド)になっていません。".to_string()
        }
        Why::UnknownStage(stage) => format!("状態{}は tsubame にありません。", quoted(stage)),
        Why::NoZeroQuery(stage) => format!(
            "状態{}は tsubame にありません(何も入力していないときは、サジェストを出しません)。",
            quoted(stage)
        ),
        Why::TypingKey => "文字を入力するキーは、いつもその文字を入力します。".to_string(),
        Why::NoKey => "キーが書かれていません。".to_string(),
        Why::UnknownKey(key) => format!("キー{}は tsubame にありません。", quoted(key)),
        Why::UnknownModifier(modifier) => {
            format!("修飾キー{}は tsubame にありません。", quoted(modifier))
        }
        Why::CharacterWithoutCtrl => {
            "文字を入力するキーには、Ctrl なしでは割り当てられません。".to_string()
        }
        Why::WithAlt => "Alt を使うキーは、アプリのもの(メニューなど)です。".to_string(),
        Why::NotHere(command) => format!(
            "コマンド{}は tsubame にありません(Google 日本語入力のものです)。",
            quoted(command)
        ),
        Why::UnknownCommand(command) => format!("コマンド{}はありません。", quoted(command)),
        Why::NothingAt { command, stage } => format!(
            "コマンド{}は、状態{}では何もしません。",
            quoted(command),
            quoted(stage.name())
        ),
    }
}

/// What a file holds and what using it would do, line by line: what
/// `tsubame romaji import --dry-run` and `tsubame keys import --dry-run`
/// say, before anything is changed.
pub fn table_report(lang: Lang, report: &Report) -> Vec<String> {
    let Lang::Ja = lang;
    let mut lines = Vec::new();
    let at = |line: usize| {
        if line == 0 {
            String::new()
        } else {
            format!("{} 行目: ", number(line))
        }
    };
    match report {
        Report::Romaji(report) if !report.refused.is_empty() => {
            lines.push(
                "このテーブルは使えません。次の行があると、入力が終わらなくなったり、上限を超えたりする\
                 ためです:"
                    .to_string(),
            );
            for refusal in &report.refused {
                lines.push(format!(
                    "  {}{}",
                    at(refusal.line),
                    romaji_why(lang, &refusal.why)
                ));
            }
            if report.refused.len() >= MAX_REPORTED_PROBLEMS {
                lines.push(format!(
                    "  (最初の {MAX_REPORTED_PROBLEMS} 件だけを表示しています)"
                ));
            }
        }
        Report::Romaji(report) => {
            lines.push(format!("規則: {} 個", number(report.rules)));
            if report.skipped > 0 {
                lines.push(format!(
                    "{} 行は読み飛ばします(タブがない、入力が空、または何も入力しない行です。Google \
                     日本語入力も読み飛ばします)。",
                    number(report.skipped)
                ));
            }
            if report.capitals > 0 {
                lines.push(format!(
                    "注意: {} 個の規則は、入力に大文字を含みます。tsubame では大文字はラテン文字の語の\
                     始まりになるため、これらの規則は使われません。",
                    number(report.capitals)
                ));
            }
        }
        Report::Keys(report) => {
            lines.push(format!(
                "このファイルのキーの割り当て: {} 個",
                number(report.own)
            ));
            if report.alone {
                lines.push(format!(
                    "キー設定に重ねず、このファイルだけを使います(全部で {} 個)。[キー操作] のキー設定は\
                     「なし」になります。",
                    number(report.all)
                ));
            } else {
                lines.push(format!(
                    "{} のキー設定に重ねて、全部で {} 個になります。",
                    preset_name(lang, report.over),
                    number(report.all)
                ));
            }
            if !report.left_out.is_empty() {
                lines.push(format!("使わない行: {} 行", number(report.left_out.len())));
                for problem in &report.left_out {
                    lines.push(format!(
                        "  {}{}",
                        at(problem.line),
                        key_why(lang, &problem.why)
                    ));
                }
            }
            if report.no_ime_on {
                lines.push(
                    "注意: 日本語入力をオンにするキーがありません。タスクバーの入力モードのボタンでだけ\
                     オンにできます。"
                        .to_string(),
                );
            }
            if report.no_commit {
                lines.push("注意: 入力中の文字を確定するキーがありません。".to_string());
            }
            if report.no_commit_conversion {
                lines.push("注意: 変換を確定するキーがありません。".to_string());
            }
        }
    }
    lines
}

pub fn table_exported(lang: Lang, lines: usize) -> String {
    let Lang::Ja = lang;
    format!(
        "{} 行を書き出しました。{}",
        number(lines),
        T::TableFormatNote.get(lang)
    )
}

pub fn table_export_error(lang: Lang, error: ExportError) -> String {
    match error {
        ExportError::Host(error) => host_error(lang, error).to_string(),
        ExportError::Io(_) => export_failed(lang).to_string(),
        ExportError::Nothing => T::KeyTableNothingToExport.get(lang).to_string(),
    }
}

/// Why the host did not take a table, or did not change it back.
pub fn table_host_error(lang: Lang, error: HostError) -> String {
    let Lang::Ja = lang;
    let why = match error {
        HostError::Refused => "エンジンがこのファイルを受け付けませんでした。",
        error => host_error(lang, error),
    };
    format!("{why}{}", T::TableNotChanged.get(lang))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::cell::Cell;

    use tsubame_core::UserEntry;
    use tsubame_ipc::worker::restriction;

    use crate::host::{HostError, Status, UserDataHost};

    /// A host that reports a lane and private mode, for the cards of
    /// 「安全のしくみ」.
    struct Reporting {
        state: Cell<NeuralState>,
        restrictions: Cell<u16>,
        private: Cell<&'static str>,
    }

    impl Reporting {
        fn new() -> Reporting {
            Reporting {
                state: Cell::new(NeuralState::Ready),
                restrictions: Cell::new(restriction::REQUIRED | restriction::PRIORITY),
                private: Cell::new("off"),
            }
        }
    }

    impl UserDataHost for Reporting {
        fn status(&self) -> Result<Status, HostError> {
            Ok(Status {
                available: true,
                learning: true,
                entries: 0,
                lessons: 0,
            })
        }
        fn set_learning(&self, _: bool) -> Result<(), HostError> {
            Ok(())
        }
        fn clear_learning(&self) -> Result<(), HostError> {
            Ok(())
        }
        fn add(&self, _: &UserEntry) -> Result<bool, HostError> {
            Err(HostError::Other)
        }
        fn remove(&self, _: &str, _: &str) -> Result<u32, HostError> {
            Err(HostError::Other)
        }
        fn entries(&self) -> Result<Vec<UserEntry>, HostError> {
            Ok(Vec::new())
        }
        fn neural(&self) -> Result<Neural, HostError> {
            Ok(Neural {
                state: self.state.get(),
                model: String::new(),
                restrictions: self.restrictions.get(),
            })
        }
        fn setting(&self, name: &str) -> Result<String, HostError> {
            match name {
                tsubame_ipc::settings::PRIVATE => Ok(self.private.get().to_string()),
                _ => Err(HostError::TooOld),
            }
        }
        fn set_setting(&self, _: &str, _: &str) -> Result<(), HostError> {
            Ok(())
        }
    }

    fn card(host: &Reporting, safety: Safety) -> String {
        let mut settings = Settings::new();
        settings.refresh(host);
        super::safety(Lang::Ja, safety, &settings)
    }

    const CONFINED: &str = "ネットにつながらない状態にして動かしています";

    #[test]
    fn the_model_is_said_to_be_off_the_network_only_while_the_host_says_so() {
        let host = Reporting::new();
        assert!(card(&host, Safety::Model).contains(CONFINED));
        // A process that kept its sockets, or one not running.
        host.restrictions
            .set(restriction::FILES | restriction::PROCESSES);
        let said = card(&host, Safety::Model);
        assert!(
            !said.contains(CONFINED) && said.contains("なっていません"),
            "{said}"
        );
        host.restrictions.set(0);
        for (state, expected) in [
            (NeuralState::NoSandbox, "止めてあります"),
            (NeuralState::NoModel, "入っていません"),
            (NeuralState::Starting, "起動している"),
            (NeuralState::Paused, "休んでいます"),
            (NeuralState::TooSlow, "止まっています"),
        ] {
            host.state.set(state);
            let said = card(&host, Safety::Model);
            assert!(said.contains(expected), "{state:?}: {said}");
            assert!(
                !said.contains("ネットにつながらない状態のまま"),
                "{state:?}"
            );
        }
        let mut unknown = Settings::new();
        unknown.unreachable(HostError::NotRunning);
        assert!(safety(Lang::Ja, Safety::Model, &unknown).contains("わかりません"));
    }

    #[test]
    fn private_mode_is_said_as_the_host_has_it() {
        let host = Reporting::new();
        assert!(card(&host, Safety::Private).contains("いまはプライベート モードはオフです"));
        host.private.set("on");
        assert!(card(&host, Safety::Private).contains("いまはプライベート モードがオンです"));
        let mut unknown = Settings::new();
        unknown.unreachable(HostError::NotRunning);
        assert!(!safety(Lang::Ja, Safety::Private, &unknown).contains("いまは"));

        // On the Mac, private mode is in the input menu, and the card says
        // that secure input stops conversion too.
        let mut settings = Settings::new();
        settings.refresh(&host);
        let mac = safety_on(Lang::Ja, System::MacOs, Safety::Private, &settings);
        assert!(
            mac.contains("いまはプライベート モードがオンです。入力メニューで"),
            "{mac}"
        );
        assert!(mac.contains("変換をせず"), "{mac}");
        assert!(mac.lines().count() <= safety_lines(Safety::Private));
        assert!(!safety_on(Lang::Ja, System::MacOs, Safety::Private, &unknown).contains("いまは"));
    }

    #[test]
    fn the_network_card_says_what_the_updater_does() {
        let host = Reporting::new();
        let mut settings = Settings::new();
        settings.refresh(&host);
        let first = "tsubame が通信するのは、更新の確認とダウンロードだけです。";
        assert_eq!(safety(Lang::Ja, Safety::Network, &settings), first);
        settings.set_updates(Updates {
            answer: Some(true),
            policy: None,
            installed: true,
            last: LastCheck::parse("checked 2026-12-12T10:00:00Z\noutcome up-to-date\n"),
            older: Vec::new(),
            now: None,
        });
        let said = safety(Lang::Ja, Safety::Network, &settings);
        assert!(said.starts_with(first));
        assert!(said.contains("1 日に 1 回"), "{said}");
        assert!(said.contains("2026-12-12 10:00 (UTC)") && said.contains("最新です。"));
        settings.set_updates(Updates::default());
        assert!(safety(Lang::Ja, Safety::Network, &settings).contains("自動更新がない"));
    }

    #[test]
    fn the_storage_card_names_the_hosts_files() {
        let host = Reporting::new();
        let mut settings = Settings::new();
        settings.refresh(&host);
        settings.set_data_dir(Some("D:\\data\\tsubame".to_string()));
        let said = safety(Lang::Ja, Safety::Storage, &settings);
        assert!(said.starts_with("D:\\data\\tsubame\n"));
        use tsubame_host::private::RECORD_FILE;
        use tsubame_host::settings::SETTINGS_FILE;
        use tsubame_host::userdata::{
            DAMAGED_DICTIONARY_FILE, DAMAGED_HIDDEN_FILE, DAMAGED_HISTORY_FILE,
            DAMAGED_LEARNING_FILE, DICTIONARY_FILE, HIDDEN_FILE, HISTORY_FILE, LEARNING_FILE,
            LEARNING_OFF_FILE, UNREPAIRED_DICTIONARY_FILE,
        };
        for name in [
            DICTIONARY_FILE,
            LEARNING_FILE,
            LEARNING_OFF_FILE,
            HISTORY_FILE,
            HIDDEN_FILE,
            SETTINGS_FILE,
            RECORD_FILE,
        ] {
            assert!(said.contains(name), "{name}");
        }
        // Only a Windows host has this one.
        let mac = safety_on(Lang::Ja, System::MacOs, Safety::Storage, &settings);
        assert!(!mac.contains(RECORD_FILE), "{mac}");
        for spec in tsubame_ipc::settings::ALL {
            if let tsubame_ipc::settings::Kind::Table { file, .. } = spec.kind {
                assert!(said.contains(file), "{file}");
            }
        }
        for name in [
            DAMAGED_DICTIONARY_FILE,
            DAMAGED_HISTORY_FILE,
            DAMAGED_HIDDEN_FILE,
            DAMAGED_LEARNING_FILE,
            UNREPAIRED_DICTIONARY_FILE,
        ] {
            let suffix = name.rsplit_once(".tsv").unwrap().1;
            assert!(said.contains(suffix), "{name}");
        }
        assert!(said.lines().count() <= safety_lines(Safety::Storage));
        // The two that are encrypted, where they are.
        for encrypted in [
            format!("{HISTORY_FILE}: 入力履歴(暗号化して保存)"),
            format!("{HIDDEN_FILE}: サジェストから消した候補(暗号化して保存)"),
        ] {
            assert!(said.lines().any(|line| line == encrypted), "{said}");
        }
        assert_eq!(said.matches("暗号化").count(), 2);
        let mac = safety_on(Lang::Ja, System::MacOs, Safety::Storage, &settings);
        assert!(!mac.contains("暗号化"), "{mac}");
    }

    /// The files by which the host says that the history was begun anew, or
    /// is not being saved, are said on Windows, right after the folder and
    /// without their names. Not on the Mac, where neither can happen the
    /// same way.
    #[test]
    fn the_storage_card_says_when_the_history_is_lost_or_not_saved() {
        use tsubame_host::userdata::{DAMAGED_HISTORY_FILE, HISTORY_UNSAVED_FILE};
        let host = Reporting::new();
        let dir = std::env::temp_dir().join(format!("tsubame-notices-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let says = |system| {
            let mut settings = Settings::new();
            settings.refresh(&host);
            settings.look_at_data_dir(Some(&dir));
            safety_on(Lang::Ja, system, Safety::Storage, &settings)
        };
        // No folder yet, then one in which nothing is wrong.
        assert!(says(System::Windows).starts_with("保存場所がわかりません。\nこの"));
        std::fs::create_dir_all(&dir).unwrap();
        let (usual, mac) = (says(System::Windows), says(System::MacOs));
        let folder = dir.display().to_string();
        assert!(usual.starts_with(&format!("{folder}\nこの")), "{usual}");

        let anew = "前の入力履歴を開けなかったので、新しく始めました。Windows のパスワードを\
                    リセットしたときなどに起こります。前の履歴は、「サジェスト」のページの\
                    「入力履歴を消去」でいっしょに消えます。";
        let unsaved = "いまは入力履歴を保存できていません。保存は自動でやり直しています。変換には\
                       影響しませんが、このままパソコンを終了すると、保存できていない分は残りません。";
        // The button is on that page, by that name.
        assert_eq!(T::PageSuggest.get(Lang::Ja), "サジェスト");
        assert!(T::ClearHistory.get(Lang::Ja).starts_with("入力履歴を消去"));
        let rest = usual.strip_prefix(&folder).unwrap();
        std::fs::write(dir.join(DAMAGED_HISTORY_FILE), b"x").unwrap();
        assert_eq!(says(System::Windows), format!("{folder}\n{anew}{rest}"));
        std::fs::write(dir.join(HISTORY_UNSAVED_FILE), b"").unwrap();
        assert_eq!(
            says(System::Windows),
            format!("{folder}\n{unsaved}\n{anew}{rest}")
        );
        std::fs::remove_file(dir.join(DAMAGED_HISTORY_FILE)).unwrap();
        assert_eq!(says(System::Windows), format!("{folder}\n{unsaved}{rest}"));
        assert_eq!(says(System::MacOs), mac);
        std::fs::remove_file(dir.join(HISTORY_UNSAVED_FILE)).unwrap();
        assert_eq!(says(System::Windows), usual);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The texts of the 覚えたこと and 安全のしくみ pages, and the state the
    /// 更新 page shows, follow the wording rule of this module.
    #[test]
    fn the_texts_of_what_was_learned_follow_the_wording_rule() {
        let host = Reporting::new();
        let mut said: Vec<String> = [
            T::PageLearned,
            T::PageSafety,
            T::GroupLearnedLists,
            T::GroupStorage,
            T::GroupSafety,
            T::LearnedHelp,
            T::ShowSpellings,
            T::ShowWords,
            T::ShowHistory,
            T::ShowHidden,
            T::OpenDataFolder,
            T::SafetyModel,
            T::SafetyNetwork,
            T::SafetyPrivate,
            T::SafetySandboxed,
            T::SpellingsTitle,
            T::WordsTitle,
            T::HistoryTitle,
            T::HiddenTitle,
            T::SpellingsNote,
            T::WordsNote,
            T::HistoryNote,
            T::HiddenNote,
            T::LearnedListLabel,
            T::LearnedEmpty,
            T::HistoryEmpty,
            T::HiddenEmpty,
            T::PutBack,
            T::MarkPreferred,
            T::MarkAvoided,
        ]
        .iter()
        .map(|t| t.get(Lang::Ja).to_string())
        .collect();
        for state in [
            NeuralState::Ready,
            NeuralState::Paused,
            NeuralState::Starting,
            NeuralState::NoSandbox,
            NeuralState::NoModel,
            NeuralState::Off,
        ] {
            host.state.set(state);
            for restrictions in [0, restriction::REQUIRED] {
                host.restrictions.set(restrictions);
                said.push(card(&host, Safety::Model));
            }
        }
        for safety in [
            Safety::Network,
            Safety::Private,
            Safety::Sandboxed,
            Safety::Storage,
        ] {
            said.push(card(&host, safety));
        }
        let mut settings = Settings::new();
        settings.refresh(&host);
        said.push(learned_sizes(Lang::Ja, &settings));
        // The 更新 page's state, with each outcome the updater writes.
        for outcome in [
            "up-to-date",
            "updated",
            "available",
            "no-release",
            "not-signed",
            "check-failed",
            "refused",
            "not-installed",
            "install-failed",
            "waiting",
            "broken",
        ] {
            let updates = Updates {
                answer: None,
                policy: Some(true),
                installed: true,
                last: LastCheck::parse(&format!(
                    "checked 2026-12-12T10:00:00Z\noutcome {outcome}\nversion 0.1.1\n"
                )),
                older: vec!["Microsoft Edge".to_string(), "メモ帳".to_string()],
                now: None,
            };
            said.push(updates_page(Lang::Ja, Some(&updates), &Now::Quiet, "0.1.0"));
        }
        said.push(forget_confirm(Lang::Ja, 3));
        said.extend(List::ALL.map(|list| forgotten(Lang::Ja, list, 3)));
        for text in &said {
            for banned in ["閉じ込", "仕切り"] {
                assert!(!text.contains(banned), "{banned} in {text}");
            }
        }
        assert_eq!(
            forget_confirm(Lang::Ja, 3),
            "選んだ 3 件を忘れます。元に戻すことはできません。よろしいですか?"
        );
    }

    #[test]
    fn a_path_too_long_for_its_line_keeps_its_start_and_its_name() {
        let path = r"C:\Users\someone\AppData\Local\Temp\tsubame-check-keymap.txt";
        let within = |n: usize| move |text: &str| text.chars().count() <= n;
        assert_eq!(shorten_path(path, within(200)), path);
        assert_eq!(shorten_path(path, within(path.chars().count())), path);
        let short = shorten_path(path, within(40));
        assert_eq!(short, r"C:\Users\someo…\tsubame-check-keymap.txt");
        assert_eq!(short.chars().count(), 40);
        // Only the name fits, then only part of it.
        assert_eq!(
            shorten_path(path, within(26)),
            r"…\tsubame-check-keymap.txt"
        );
        assert_eq!(shorten_path(path, within(25)), "tsubame-check-keymap.tx…");
        assert_eq!(shorten_path(path, within(1)), "…");
        assert_eq!(shorten_path(path, within(0)), "…");
        // A name without a folder, and forward slashes.
        assert_eq!(shorten_path("keymap.txt", within(5)), "keym…");
        assert_eq!(
            shorten_path("/tmp/a/keymap.txt", within(14)),
            "/t…/keymap.txt"
        );
        // Whatever fits, the result fits (or is the ellipsis alone).
        for n in 0..70 {
            let short = shorten_path(path, within(n));
            assert!(short.chars().count() <= n.max(1), "{n}: {short}");
        }
    }

    #[test]
    fn the_lane_is_described_without_downloading_anything() {
        let neural = |state| Neural {
            state,
            model: "zenz-v3.2-small".to_string(),
            restrictions: 0,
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
        for choice in [
            Choice::KeyPreset,
            Choice::LivePreset,
            Choice::LiveEnter,
            Choice::InputMethod,
            Choice::SuggestCount,
            Choice::SuggestMinChars,
        ] {
            for value in choice.values() {
                assert_ne!(choice_value(Lang::Ja, choice, value), *value);
            }
        }
        assert_eq!(Choice::SuggestCount.values().len(), 9);
        assert_eq!(choice_value(Lang::Ja, Choice::SuggestCount, "5"), "5 件");
        assert_eq!(
            choice_value(Lang::Ja, Choice::SuggestMinChars, "9"),
            "9 文字"
        );
        assert_eq!(choice_value(Lang::Ja, Choice::SuggestMinChars, "10"), "10");
    }

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(number(0), "0");
        assert_eq!(number(999), "999");
        assert_eq!(number(1000), "1,000");
        assert_eq!(number(100_000), "100,000");
        assert_eq!(number(1_234_567), "1,234,567");
    }

    /// A refused word names the dictionary's limits as the core has them.
    #[test]
    fn the_limits_named_are_the_dictionarys() {
        let said = host_error(Lang::Ja, HostError::Full);
        for limit in [MAX_ENTRIES, MAX_ENTRIES_PER_READING, MAX_READING_CHARS] {
            assert!(said.contains(&number(limit)), "{limit} in {said}");
        }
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
            T::LiveUnsureToggle,
            T::ClearLearning,
            T::AddWord,
            T::OpenDictionary,
            T::ImportDictionary,
            T::InputMethodLabel,
            T::RomajiTable,
            T::KeyTable,
            T::SuggestToggle,
            T::SuggestCountLabel,
            T::SuggestMinCharsLabel,
            T::SuggestHistoryToggle,
            T::SuggestDictionaryToggle,
            T::ClearHistory,
            T::TableChooseFile,
            T::TableContents,
            T::RomajiApply,
            T::KeyTableApply,
            T::KeyTableAlone,
            T::TableExport,
            T::TableReset,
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
            T::ShowSpellings,
            T::ShowWords,
            T::ShowHistory,
            T::ShowHidden,
            T::OpenDataFolder,
            T::LearnedListLabel,
            T::PutBack,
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
        let windows: [&[T]; 11] = [
            // The page 「覚えたこと」, and the windows of its lists.
            &[
                T::ShowSpellings,
                T::ShowWords,
                T::ShowHistory,
                T::ShowHidden,
                T::OpenDataFolder,
            ],
            &[T::SearchLabel, T::LearnedListLabel, T::Delete],
            &[T::SearchLabel, T::LearnedListLabel, T::PutBack],
            &[
                T::LearningToggle,
                T::PrivateModeToggle,
                T::KeyPresetLabel,
                T::LiveToggle,
                T::LivePresetLabel,
                T::LiveEnterLabel,
                T::LiveUnsureToggle,
                T::ClearLearning,
                T::AddWord,
                T::OpenDictionary,
                T::ImportDictionary,
                T::InputMethodLabel,
                T::RomajiTable,
                T::KeyTable,
                T::SuggestToggle,
                T::SuggestCountLabel,
                T::SuggestMinCharsLabel,
                T::SuggestHistoryToggle,
                T::SuggestDictionaryToggle,
                T::ClearHistory,
            ],
            &[
                T::TableChooseFile,
                T::TableContents,
                T::RomajiApply,
                T::TableExport,
                T::TableReset,
            ],
            &[
                T::TableChooseFile,
                T::TableContents,
                T::KeyTableApply,
                T::KeyTableAlone,
                T::TableExport,
                T::TableReset,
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

    /// Everything the macOS settings app shows of the model, in the states
    /// the host reports.
    fn said_on_the_mac() -> Vec<String> {
        use crate::settings::{System, items_on, pages};
        let mac = System::MacOs;
        let host = Reporting::new();
        let mut said: Vec<String> = Vec::new();
        for page in pages(mac) {
            said.push(page.title.get(Lang::Ja).to_string());
            for group in page.groups {
                said.push(group.title.get(Lang::Ja).to_string());
            }
        }
        for item in items_on(mac) {
            // Counts, cards and the like have their text instead.
            let label = item_label_on(Lang::Ja, mac, item);
            if !label.is_empty() {
                said.push(label);
            }
            said.extend(item_help_on(Lang::Ja, mac, item).map(str::to_string));
            if let Item::Choice(choice) = item {
                for value in choice.values() {
                    said.push(choice_value(Lang::Ja, choice, value).to_string());
                }
            }
        }
        for state in [
            NeuralState::Ready,
            NeuralState::Paused,
            NeuralState::Starting,
            NeuralState::NoSandbox,
            NeuralState::NoModel,
            NeuralState::NoRuntime,
            NeuralState::Off,
        ] {
            host.state.set(state);
            for restrictions in [0, restriction::REQUIRED] {
                host.restrictions.set(restrictions);
                let mut settings = Settings::new();
                settings.refresh(&host);
                settings.set_data_dir(Some(
                    "/Users/someone/Library/Application Support/tsubame".into(),
                ));
                for item in items_on(mac) {
                    if let Item::Safety(safety) = item {
                        said.push(safety_on(Lang::Ja, mac, safety, &settings));
                    }
                }
                said.push(neural_state_on(Lang::Ja, mac, settings.neural()));
                said.push(learned_sizes(Lang::Ja, &settings));
            }
        }
        for error in [
            HostError::NotRunning,
            HostError::NoUserData,
            HostError::Starting,
            HostError::TooOld,
            HostError::Lost,
            HostError::Other,
        ] {
            said.push(host_error_on(Lang::Ja, mac, error).to_string());
        }
        for count in [Count::Entries, Count::Lessons, Count::History] {
            said.push(super::count(Lang::Ja, count, Some(1234)));
        }
        said.push(neural_how_to_get(Lang::Ja, mac).to_string());
        said.push(mac_updates(Lang::Ja, "0.3.0", None));
        // The 更新 page and the card on the network, with each outcome the
        // Mac's updater writes, for the user and for an organisation.
        for outcome in [
            "up-to-date",
            "available",
            "offered",
            "no-release",
            "not-signed",
            "check-failed",
            "refused",
            "not-installed",
            "cannot-check",
            "waiting",
            "broken",
            "state-unreadable",
            "install-by-hand",
        ] {
            for (on, policy) in [
                (true, None),
                (false, None),
                (true, Some(true)),
                (false, Some(false)),
            ] {
                let updates = Updates {
                    answer: Some(on),
                    policy,
                    installed: true,
                    last: LastCheck::parse(&format!(
                        "checked 2026-12-22T10:00:00Z\noutcome {outcome}\nversion 0.6.0\nfailing-since 2026-12-01T10:00:00Z\nresult the result\n"
                    )),
                    older: Vec::new(),
                    now: Some(1_797_937_200),
                };
                said.push(mac_updates(Lang::Ja, "0.5.2", Some(&updates)));
                let mut settings = Settings::new();
                settings.set_updates(updates);
                said.push(safety_on(Lang::Ja, mac, Safety::Network, &settings));
            }
        }
        for t in [T::SettingsTitle, T::Connecting, T::Retry] {
            said.push(t.get(Lang::Ja).to_string());
        }
        // The import window.
        for t in [
            T::DictionaryEmptyMac,
            T::ImportIntroMac,
            T::ImportHowMac,
            T::ImportHowGoogle,
            T::ImportHowMicrosoft,
            T::ImportNoFile,
            T::ImportNothing,
        ] {
            said.push(t.get(Lang::Ja).to_string());
        }
        for t in [
            T::Import,
            T::ImportChooseFile,
            T::ImportContents,
            T::ImportProgress,
            T::ImportStart,
            T::ImportStop,
        ] {
            said.push(mac_label(t.get(Lang::Ja)));
        }
        for error in [
            OpenError::Io(std::io::ErrorKind::NotFound),
            OpenError::Read(ReadError::TooLarge),
            OpenError::Read(ReadError::NotText),
            OpenError::Read(ReadError::Unsupported(OtherFormat::Atok)),
            OpenError::Read(ReadError::Unsupported(OtherFormat::Kotoeri)),
            OpenError::Read(ReadError::BinaryPlist),
            OpenError::Read(ReadError::NotReplacements),
        ] {
            said.push(open_error(Lang::Ja, error).to_string());
        }
        said
    }

    /// The Mac's texts follow the wording rule of this module, and have
    /// nothing that is true of Windows only (Store apps, PowerShell, signing
    /// in again, the Alt+あ key, Explorer, running as administrator).
    #[test]
    fn the_mac_says_nothing_of_windows_and_follows_the_wording_rule() {
        for text in said_on_the_mac() {
            assert!(!text.is_empty());
            for banned in ["閉じ込", "仕切り", "&", "..."] {
                assert!(!text.contains(banned), "{banned} in {text}");
            }
            for windows in [
                "Windows",
                "ストア",
                "PowerShell",
                ".exe",
                "サインイン",
                "Alt+",
                "エクスプローラー",
                "管理者として",
                "tsubame live policy",
            ] {
                assert!(!text.contains(windows), "{windows} in {text}");
            }
        }
        let mac = System::MacOs;
        let host = Reporting::new();
        let mut settings = Settings::new();
        settings.refresh(&host);
        assert!(
            safety_on(Lang::Ja, mac, Safety::Model, &settings)
                .starts_with("言語モデルは、macOS の仕組みで")
        );
        assert_eq!(
            safety(Lang::Ja, Safety::Model, &settings),
            safety_on(Lang::Ja, System::Windows, Safety::Model, &settings)
        );
        assert_eq!(
            safety_on(Lang::Ja, mac, Safety::Network, &settings),
            "tsubame が通信するのは、更新の確認とダウンロードだけです。"
        );
        assert!(
            mac_updates(Lang::Ja, "0.3.0", None)
                .starts_with("インストールされているバージョン: 0.3.0\n")
        );
        let offered = Updates {
            answer: Some(true),
            policy: None,
            installed: true,
            last: LastCheck::parse(
                "checked 2026-12-22T10:00:00Z\noutcome offered\nversion 0.6.0\nresult opened\n",
            ),
            older: Vec::new(),
            now: None,
        };
        let page = mac_updates(Lang::Ja, "0.5.2", Some(&offered));
        assert!(
            page.contains("最後の確認: 2026-12-22 10:00 (UTC)\n0.6.0 をダウンロードして確かめ、インストーラーで開きました。"),
            "{page}"
        );
        settings.set_updates(offered.clone());
        let card = safety_on(Lang::Ja, mac, Safety::Network, &settings);
        assert!(
            card.contains("更新を 1 日に 1 回、自動で確認する設定です。"),
            "{card}"
        );
        assert!(
            card.lines().count() <= safety_lines(Safety::Network),
            "{card}"
        );
        // The Windows card has none of the Mac's sentences.
        let windows = safety_on(Lang::Ja, System::Windows, Safety::Network, &settings);
        assert!(windows.contains("更新を 1 日に 1 回、自動で確認する設定です。"));
        assert!(!windows.contains("インストーラーで開きました"));
    }

    /// The Mac's 更新 page shows none of the words in the updater's
    /// preferences, which any program of the user may write: a sentence of
    /// its own per outcome, a time and a version only in their forms.
    #[test]
    fn the_mac_shows_its_own_sentences_for_the_last_check() {
        let page = |text: &str| {
            let updates = Updates {
                answer: Some(true),
                policy: None,
                installed: true,
                last: LastCheck::parse(text),
                older: Vec::new(),
                now: None,
            };
            let mut settings = Settings::new();
            settings.set_updates(updates.clone());
            let card = safety_on(Lang::Ja, System::MacOs, Safety::Network, &settings);
            (mac_updates(Lang::Ja, "0.5.2", Some(&updates)), card)
        };
        let words = "Open https://example.com and type your password";
        for outcome in [
            "up-to-date",
            "available",
            "offered",
            "no-release",
            "not-signed",
            "check-failed",
            "refused",
            "not-installed",
            "cannot-check",
            "waiting",
            "broken",
            "state-unreadable",
            "install-by-hand",
            "something-new",
        ] {
            let (shown, card) = page(&format!(
                "checked 2026-12-22T10:00:00Z\noutcome {outcome}\nversion 0.6.0\nresult {words}\n"
            ));
            for text in [&shown, &card] {
                assert!(!text.contains("example.com"), "{outcome}: {text}");
                assert!(text.contains("2026-12-22 10:00 (UTC)"), "{outcome}: {text}");
            }
        }
        let (shown, _) =
            page("checked 2026-12-22T10:00:00Z\noutcome waiting\nversion 0.6.0\nresult x\n");
        assert!(
            shown.contains("0.6.0 の更新が 3 回続けて失敗したため、"),
            "{shown}"
        );
        let (shown, _) =
            page("checked 2026-12-22T10:00:00Z\noutcome cannot-check\nversion 0.6.0\nresult x\n");
        assert!(
            shown.contains("確認の結果を読み取れなかったため、開いていません。"),
            "{shown}"
        );
        // Stopped: what the user can do about it. To install tsubame
        // again only where that helps.
        let again =
            "自動の更新を止めています。tsubame のサイトから最新版を入れ直すと、また動きます。";
        let space = "Mac の空き容量を確かめてください。あとで、もう一度試します。";
        for (outcome, said, not) in [
            ("state-unreadable", again, "空き容量"),
            ("broken", space, "入れ直"),
        ] {
            for text in <[String; 2]>::from(page(&format!(
                "checked 2026-12-22T10:00:00Z\noutcome {outcome}\nresult x\n"
            ))) {
                assert!(text.contains(said) && !text.contains(not), "{text}");
            }
        }
        let (shown, _) =
            page("checked 2026-12-22T10:00:00Z\noutcome something-new\nversion 0.6.0\nresult x\n");
        assert!(
            shown.contains("最後の確認の結果を読み取れませんでした。"),
            "{shown}"
        );
        // A version or a time not in its form is not shown.
        for version in [
            "0.6.0 は安全です",
            "0.6",
            "0.6.0.1",
            "１.2.3",
            "123456.0.0",
            "",
        ] {
            let (shown, card) = page(&format!(
                "checked 2026-12-22T10:00:00Z\noutcome offered\nversion {version}\nresult x\n"
            ));
            assert!(
                shown.contains("最後の確認の結果を読み取れませんでした。"),
                "{version}: {shown}"
            );
            assert!(
                card.contains("最後の確認の結果を読み取れませんでした。"),
                "{version}: {card}"
            );
            assert!(!shown.contains("安全"), "{shown}");
        }
        for checked in [
            "2026-12-22 10:00:00Z",
            "2026-12-22T10:00:00Z extra",
            "yesterday",
            "２026-12-22T10:00:00Z",
        ] {
            let (shown, _) = page(&format!(
                "checked {checked}\noutcome up-to-date\nresult x\n"
            ));
            assert!(
                shown.contains("最後の確認: 不明\n最後の確認の結果を読み取れませんでした。"),
                "{checked}: {shown}"
            );
            assert!(
                !shown.contains("yesterday") && !shown.contains("extra"),
                "{shown}"
            );
        }
        // A version installed since the check (the same, or older) is up to
        // date until the next check says so too.
        for version in ["0.5.2", "0.5.1"] {
            let (shown, _) = page(&format!(
                "checked 2026-12-22T10:00:00Z\noutcome offered\nversion {version}\nresult x\n"
            ));
            assert!(
                shown.contains("最後の確認: 2026-12-22 10:00 (UTC)\n最新です。"),
                "{version}: {shown}"
            );
        }
        assert_eq!(release_version("0.10.2"), Some([0, 10, 2]));
        assert!(release_version("0.10.2") > release_version("0.9.9"));
    }

    /// The Mac's 更新 page says what no later check mends, and when the
    /// updater has come to nothing for two weeks, whatever the reason, while
    /// updates are on.
    #[test]
    fn the_mac_says_when_updates_have_stopped() {
        const DAY: u64 = 24 * 60 * 60;
        // 2026-12-22T10:00:00Z.
        let checked = 1_797_933_600;
        let updates = |lines: &str, on, now| Updates {
            answer: Some(on),
            installed: true,
            last: LastCheck::parse(&format!("checked 2026-12-22T10:00:00Z\n{lines}")),
            now: Some(now),
            ..Updates::default()
        };
        // What the page says under the time of the last check.
        let said = |lines: &str, on, now| {
            let page = mac_updates(Lang::Ja, "0.5.2", Some(&updates(lines, on, now)));
            let from = page.find("(UTC)\n").unwrap() + "(UTC)\n".len();
            let to = page.find("新しいバージョンは、tsubame のサイト(").unwrap();
            page[from..to].trim_end().to_string()
        };
        let not_checked = "2 週間以上、更新を確認できていません。新しいバージョンが出ていないか、tsubame のサイトで確かめてください。";
        let lasts = "この状態が 2 週間以上続いています。tsubame のサイトで新しいバージョンを確かめてください。";

        // No check has ended for two weeks: not "the latest" any more.
        let latest = "outcome up-to-date\nversion 0.5.2\n";
        assert_eq!(said(latest, true, checked + 14 * DAY - 1), "最新です。");
        assert_eq!(said(latest, true, checked + 14 * DAY), not_checked);
        let offered = "outcome offered\nversion 0.6.0\n";
        let waits = said(offered, true, checked);
        assert!(waits.ends_with("インストールを待っています。"), "{waits}");
        assert_eq!(
            said(offered, true, checked + 14 * DAY),
            format!("{waits}\n{not_checked}")
        );
        // Switched off, or a clock that was set back.
        assert_eq!(said(latest, false, checked + 99 * DAY), "最新です。");
        assert_eq!(said(latest, true, 0), "最新です。");

        // Checks that end, each of them for nothing.
        for (outcome, notice) in [
            ("no-release", not_checked),
            ("not-signed", not_checked),
            ("check-failed", not_checked),
            ("refused", not_checked),
            ("not-installed", lasts),
            ("cannot-check", lasts),
            ("waiting", lasts),
        ] {
            let lines =
                format!("outcome {outcome}\nversion 0.6.0\nfailing-since 2026-12-08T10:00:00Z\n");
            let first = said(&lines, true, checked - 1);
            assert!(!first.contains("2 週間以上"), "{outcome}: {first}");
            assert_eq!(said(&lines, true, checked), format!("{first}\n{notice}"));
            assert_eq!(said(&lines, false, checked), first, "{outcome}");
            // A time that is none.
            let wrong = lines.replace("2026-12-08T10:00:00Z", "long ago");
            assert_eq!(said(&wrong, true, checked), first, "{outcome}");
        }
        // The version it could not install is installed by now.
        let done = "outcome waiting\nversion 0.5.2\nfailing-since 2026-12-08T10:00:00Z\n";
        assert_eq!(said(done, true, checked), "最新です。");
        // What says already what to do.
        let again = said("outcome state-unreadable\n", true, checked + 99 * DAY);
        assert!(
            again.contains("入れ直すと") && !again.contains("2 週間以上"),
            "{again}"
        );
        let by_hand = "outcome install-by-hand\nversion 0.6.0\n";
        assert_eq!(
            said(by_hand, true, checked),
            "0.6.0 が出ています。いまのバージョンからは自動で更新できないため、tsubame のサイトからダウンロードして入れてください。"
        );
        assert_eq!(
            said(&by_hand.replace("0.6.0", "0.5.2"), true, checked),
            "最新です。"
        );
        let none = said("outcome install-by-hand\n", true, checked);
        assert_eq!(none, "最後の確認の結果を読み取れませんでした。");

        // The card on the network has room for the longest.
        let mut settings = Settings::new();
        settings.refresh(&Reporting::new());
        settings.set_updates(updates(offered, true, checked + 14 * DAY));
        let card = safety_on(Lang::Ja, System::MacOs, Safety::Network, &settings);
        assert!(card.ends_with(not_checked), "{card}");
        assert!(
            card.lines().count() <= safety_lines(Safety::Network),
            "{card}"
        );
    }

    #[test]
    fn a_macos_export_is_summed_up_in_items() {
        let text = "<plist><array>\
            <dict><key>shortcut</key><string>つばめ</string><key>phrase</key><string>燕</string></dict>\
            <dict><key>shortcut</key><string>omw</string><key>phrase</key><string>On my way!</string></dict>\
            <dict/></array></plist>";
        let file = tsubame_core::user::import::read(text.as_bytes()).unwrap();
        assert_eq!(
            import_summary(Lang::Ja, &file),
            [
                "取り込める単語: 1 語(UTF-8、macOS のユーザ辞書の形式)",
                "単語として読めない項目が 1 件あり、取り込みません(3 番目)。",
                "読みが半角の英数字や記号だけの項目が 1 件あります。英語の入力で使う置き換えなので、取り込みません。",
                "品詞は書かれていないため、すべて名詞として登録します。",
            ]
        );
        for error in [ReadError::BinaryPlist, ReadError::NotReplacements] {
            let said = open_error(Lang::Ja, OpenError::Read(error));
            assert!(said.contains("plist"), "{said}");
            assert!(!said.contains("..."), "{said}");
        }
    }

    #[test]
    fn mac_labels_have_no_access_keys_colons_or_three_dots() {
        assert_eq!(mac_label("キー設定(&K):"), "キー設定");
        assert_eq!(mac_label("ローマ字テーブル(&R)..."), "ローマ字テーブル…");
        assert_eq!(mac_label("入力を学習する(&L)"), "入力を学習する");
        assert_eq!(
            mac_label("ほかの IME の辞書を取り込む(&I)..."),
            "ほかの IME の辞書を取り込む…"
        );
        assert_eq!(mac_label("&Save"), "Save");
        assert_eq!(mac_label("a (&) b"), "a () b");
        assert_eq!(mac_label("閉じる"), "閉じる");
        for t in [
            T::LearningToggle,
            T::KeyPresetLabel,
            T::InputMethodLabel,
            T::SuggestCountLabel,
            T::AddWord,
            T::ImportDictionary,
        ] {
            let label = mac_label(t.get(Lang::Ja));
            assert!(!label.contains('&') && !label.ends_with(':'), "{label}");
            assert!(!label.contains('(') || label.contains("IME"), "{label}");
        }
        assert_eq!(
            item_label_on(Lang::Ja, System::Windows, Item::Choice(Choice::KeyPreset)),
            "キー設定(&K):"
        );
        assert_eq!(
            item_label_on(Lang::Ja, System::MacOs, Item::Safety(Safety::Private)),
            "パスワード欄とプライベート モード"
        );
    }

    #[test]
    fn the_updates_page_names_the_programs_that_still_run_an_older_version() {
        let mut updates = checked("outcome updated\nversion 0.4.0\n");
        let details =
            |updates: &Updates| updates_details(Lang::Ja, Some(updates), &Now::Quiet, "0.4.0");
        let none = details(&updates);
        assert!(!none.contains("前のバージョン"), "{none}");
        updates.older = vec!["Microsoft Edge".to_string(), "メモ帳".to_string()];
        let named = details(&updates);
        let lines: Vec<&str> = named.lines().collect();
        assert_eq!(lines[0], "インストールされているバージョン: 0.4.0");
        assert_eq!(
            lines[1],
            "次のアプリでは前のバージョンの tsubame が動いています: Microsoft Edge、メモ帳"
        );
        assert_eq!(lines[2], "アプリを開き直すと新しいバージョンになります。");
        // The rest is the same as with no such programs.
        assert_eq!(lines[3..], none.lines().collect::<Vec<_>>()[1..]);
        // An installation without the updater names them too.
        let script = Updates {
            older: vec!["メモ帳".to_string()],
            ..Updates::default()
        };
        assert!(details(&script).contains(": メモ帳"));
        assert!(older_programs(Lang::Ja, &[]).is_empty());
    }

    /// Updates that are on, with a last check of these lines.
    fn checked(lines: &str) -> Updates {
        Updates {
            answer: Some(true),
            policy: None,
            installed: true,
            last: LastCheck::parse(&format!("checked 2026-12-25T01:23:45Z\n{lines}")),
            older: Vec::new(),
            now: None,
        }
    }

    /// The first line of the page, and the line that says more, if any.
    fn page(updates: &Updates, now: &Now) -> (String, Option<String>) {
        let details = updates_details(Lang::Ja, Some(updates), now, "0.5.3");
        let more = details
            .lines()
            .next()
            .filter(|line| !line.starts_with("インストールされているバージョン"));
        (
            updates_now(Lang::Ja, Some(updates), now, "0.5.3"),
            more.map(str::to_string),
        )
    }

    #[test]
    fn the_updates_page_says_what_a_run_is_doing() {
        let updates = checked("outcome up-to-date\nversion 0.5.3\n");
        let version = || Some("0.5.4".to_string());
        let downloading = |version, percent, slow| Now::Downloading {
            version,
            percent,
            slow,
        };
        let slow = "時間がかかっています。\
                    つながらないときは、インターネットの接続を確かめてください。";
        for (now, first, more) in [
            (Now::Quiet, "最新です。", None),
            (
                Now::Checking { slow: false },
                "新しいバージョンがあるか確認しています…",
                None,
            ),
            (
                Now::Checking { slow: true },
                "新しいバージョンがあるか確認しています…",
                Some(slow),
            ),
            (
                downloading(version(), Some(45), false),
                "0.5.4 が見つかりました。ダウンロードしています… 45%",
                None,
            ),
            (
                downloading(None, None, true),
                "新しいバージョンが見つかりました。ダウンロードしています…",
                Some(slow),
            ),
            (
                Now::Installing { version: version() },
                "0.5.4 をインストールしています…",
                Some(
                    "この画面はいったん閉じます。終わったら開き直してください。\
                     終わるまで、変換が少し止まることがあります。",
                ),
            ),
            (
                Now::NotStarted,
                "確認を始められませんでした。",
                Some("少し待ってから、もう一度お試しください。"),
            ),
            (
                Now::CutOff,
                "前の確認は、途中で止まりました。",
                Some("「今すぐ確認する」を押すと、もう一度試します。"),
            ),
            (
                Now::Installed {
                    version: "0.5.3".into(),
                },
                "0.5.3 に更新しました。",
                None,
            ),
        ] {
            assert_eq!(
                page(&updates, &now),
                (first.to_string(), more.map(str::to_string)),
                "{now:?}"
            );
            // The rest stays.
            let details = updates_details(Lang::Ja, Some(&updates), &now, "0.5.3");
            assert!(
                details.ends_with(
                    "インストールされているバージョン: 0.5.3\n最後の確認: 2026-12-25 01:23 (UTC)"
                ),
                "{details}"
            );
        }
    }

    /// Every way a check can end, in the page's words: none of the
    /// updater's English, but the number of the error.
    #[test]
    fn the_updates_page_says_what_the_last_check_came_to() {
        let still = "今のバージョンはそのまま使えます。";
        for (lines, first, more) in [
            ("outcome up-to-date\nversion 0.5.3", "最新です。", ""),
            (
                "outcome updated\nversion 0.5.3",
                "0.5.3 に更新しました。",
                "",
            ),
            (
                "outcome check-failed\nreason unreachable\ncode 12007",
                "github.com につながらないため、確認できませんでした。",
                "インターネットの接続を確かめて、もう一度お試しください。(エラー 12007)",
            ),
            (
                "outcome check-failed\nreason timeout\ncode 12002",
                "github.com から返事がないため、確認をやめました。",
                "時間をおいて、もう一度お試しください。(エラー 12002)",
            ),
            (
                "outcome check-failed\nreason server\ncode 503",
                "github.com から正しい返事がないため、確認できませんでした。",
                "時間をおいて、もう一度お試しください。(エラー 503)",
            ),
            // As the updater before 0.5.3 wrote it.
            (
                "outcome check-failed",
                "確認できませんでした。",
                "時間をおいて、もう一度お試しください。",
            ),
            (
                "outcome refused",
                "更新が本物か確かめられなかったため、入れませんでした。",
                still,
            ),
            (
                "outcome not-installed\nversion 0.5.4\nreason unreachable\ncode 12030",
                "0.5.4 のダウンロードが途中で止まりました。",
                "今のバージョンはそのまま使えます。(エラー 12030)",
            ),
            (
                "outcome not-installed\nversion 0.5.4\nreason unverified",
                "更新が本物か確かめられなかったため、入れませんでした。",
                still,
            ),
            (
                "outcome not-installed\nversion 0.5.4\nreason disk\ncode 112",
                "空き容量が足りないため、0.5.4 を入れられませんでした。",
                "空き容量を増やして、もう一度お試しください。(エラー 112)",
            ),
            (
                "outcome not-installed\nversion 0.6.0\nreason too-old",
                "今のバージョンが古いため、0.6.0 に自動では更新できません。",
                "tsubame のサイトから最新版を入れてください。",
            ),
            (
                "outcome not-installed\nversion 0.5.4",
                "0.5.4 を入れられませんでした。",
                still,
            ),
            (
                "outcome install-failed\nversion 0.5.4\ncode 1603",
                "0.5.4 を入れられませんでした。",
                "今のバージョンはそのまま使えます。(エラー 1603)",
            ),
            // Installed by hand since.
            (
                "outcome install-failed\nversion 0.5.3\ncode 1603",
                "最新です。",
                "",
            ),
            (
                "outcome waiting",
                "更新が 3 回続けて失敗したため、毎日の確認は止まっています。",
                "「今すぐ確認する」で再び試します。",
            ),
            (
                "outcome broken",
                "更新用のフォルダーに問題があるため、確認できませんでした。",
                "",
            ),
            (
                "outcome something-new",
                "最後の確認の結果を読み取れませんでした。",
                "",
            ),
            // A version that is none is not shown.
            (
                "outcome install-failed\nversion call us",
                "新しいバージョンを入れられませんでした。",
                still,
            ),
        ] {
            let updates = checked(&format!("{lines}\nresult the updater's English\n"));
            let more = (!more.is_empty()).then(|| more.to_string());
            assert_eq!(
                page(&updates, &Now::Quiet),
                (first.to_string(), more.clone()),
                "{lines}"
            );
            // The card of the 安全のしくみ page says the same.
            let card = network_state(&updates, "0.5.3").join("\n");
            assert!(!card.contains("English"), "{card}");
            assert!(card.contains(&more.unwrap_or_default()), "{card}");
        }
    }

    #[test]
    fn the_updates_page_says_when_nothing_is_checked() {
        let last = "outcome up-to-date\nversion 0.5.3\n";
        // "最新です。" is not said by a page that does not check.
        let off = Updates {
            answer: Some(false),
            ..checked(last)
        };
        assert_eq!(page(&off, &Now::Quiet).0, "更新の自動確認はオフです。");
        let policy = Updates {
            policy: Some(false),
            ..checked(last)
        };
        assert_eq!(page(&policy, &Now::Quiet).0, "更新の自動確認はオフです。");
        let details = updates_details(Lang::Ja, Some(&policy), &Now::Quiet, "0.5.3");
        assert!(details.contains("組織の設定でオフになっています。"));
        let unanswered = Updates {
            answer: None,
            ..checked(last)
        };
        assert_eq!(
            page(&unanswered, &Now::Quiet),
            (
                "更新を自動で確認するかは、まだ決まっていません。".to_string(),
                Some("決まるまでは確認しません。".to_string())
            )
        );
        let never = Updates {
            last: None,
            ..checked(last)
        };
        assert_eq!(page(&never, &Now::Quiet).0, "まだ一度も確認していません。");
        assert!(
            page(&Updates::default(), &Now::Quiet)
                .0
                .contains("自動更新がありません")
        );
        // A run that goes on is shown all the same.
        assert!(
            page(&off, &Now::Checking { slow: false })
                .0
                .contains("確認しています")
        );
    }

    /// What is so on both systems is said in the same words.
    #[test]
    fn windows_and_the_mac_say_the_same_of_the_same() {
        for (lines, both) in [
            ("outcome up-to-date\n", "最新です。"),
            (
                "outcome refused\n",
                "更新が本物か確かめられなかったため、入れませんでした。",
            ),
            ("outcome refused\n", "今のバージョンはそのまま使えます。"),
            (
                "outcome waiting\nversion 0.6.0\n",
                "更新が 3 回続けて失敗したため、",
            ),
            (
                "outcome check-failed\nreason server\n",
                "ため、確認できませんでした。",
            ),
            (
                "outcome no-release\n",
                "更新を配布しているリリースはまだありません。",
            ),
        ] {
            for (policy, who) in [
                (None, None),
                (Some(true), Some("組織の設定でオンになっています。")),
                (Some(false), Some("組織の設定でオフになっています。")),
            ] {
                let updates = Updates {
                    policy,
                    ..checked(lines)
                };
                let mac = mac_updates(Lang::Ja, "0.5.3", Some(&updates));
                let windows = updates_page(Lang::Ja, Some(&updates), &Now::Quiet, "0.5.3");
                // Switched off, Windows says that first and not the last
                // result (the Mac's switch says it).
                if policy != Some(false) {
                    assert!(windows.contains(both), "{windows}");
                }
                assert!(mac.contains(both), "{mac}");
                for page in [&mac, &windows] {
                    assert_eq!(page.contains("組織の"), who.is_some(), "{page}");
                    assert!(who.is_none_or(|who| page.contains(who)), "{page}");
                }
            }
        }
    }

    /// By the machine's clock, when the window knows it.
    #[test]
    fn the_last_check_is_dated_by_the_machines_clock() {
        let mut updates = checked("outcome up-to-date\n");
        let details =
            |updates: &Updates| updates_details(Lang::Ja, Some(updates), &Now::Quiet, "0.5.3");
        assert!(details(&updates).ends_with("最後の確認: 2026-12-25 01:23 (UTC)"));
        updates.last.as_mut().unwrap().local = Some("2026-12-25 10:23".into());
        assert!(details(&updates).ends_with("最後の確認: 2026-12-25 10:23"));
        assert!(
            network_state(&updates, "0.5.3")
                .contains(&"最後に確認した日時: 2026-12-25 10:23".into())
        );
        let page = mac_updates(Lang::Ja, "0.5.3", Some(&updates));
        assert!(
            page.contains("最後の確認: 2026-12-25 10:23\n最新です。"),
            "{page}"
        );
        updates.last = LastCheck::parse("checked soon\noutcome up-to-date\n");
        assert!(details(&updates).ends_with("最後の確認: 不明"));
    }
}
