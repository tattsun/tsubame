# Parity with existing Japanese input methods

tsubame is meant to be a superset of the input methods people already use:
what Microsoft IME or Google Japanese Input can do, tsubame should be able to
do. This document compares them feature by feature, so that the gaps are
found here and not by the first person who switches.

> **How this was made, and what it is worth.** The research was done on
> 2026-12-10 by an AI model reading official documentation, help pages, press
> articles and the Mozc source code. **Nobody used any of these input methods
> to check an entry, and no person has verified the tables.** The model
> re-fetched a sample of the cited pages and source files to check the
> quotations it relies on most; the rest was read once. Where a fact could
> not be found in a source, the cell says ❓ rather than what the model
> remembers. Treat a ✅ as "a source says so", not as "it was seen working".
> Corrections from people who use these products every day are the most
> useful contribution this document can get.

## How to read the tables

**Columns.**

* **Microsoft IME**: the Japanese IME built into Windows 11 (the version
  introduced with Windows 10 2004). Windows also keeps a *previous version*
  behind a compatibility switch; it is mentioned where it differs.
* **Google / Mozc**: Google Japanese Input (the product) and Mozc (its
  open-source base). They share code but not all data and services; cells
  say which is meant when it matters. Source facts are from Mozc at commit
  [`2b9916d`](https://github.com/google/mozc/tree/2b9916deb8204f121a91e6ddad7bf88f0567d706)
  (2026-12-07). Google's help pages carry no dates and are visibly old in
  places; where they disagree with the source, the cell says so.
* **macOS**: the Japanese input source built into macOS, from Apple's
  *Japanese Input Source User Guide* as published for macOS 15, 26 and 27.
* **tsubame today**: what the code in this repository does, not what the
  roadmap intends. *Engine* means the core, the engine host and the
  command-line tool; *Win* means the Windows text service, which is a test
  build that **no person has used yet** ([windows-frontend.md](windows-frontend.md)).
  **The macOS input method is work in progress** that no person has used
  ([macos-frontend.md](macos-frontend.md)): on macOS a feature is there
  only where [section 8](#8-environments-on-macos) says so, whatever this
  column says about the engine. Where this column needs more
  than a few words, the cell holds the mark and links to a note under its
  table.

**Marks.** ✅ a source confirms it · ◐ partly · ❌ a source says it is
absent, or it was looked for in the source code and not found · ❓ could not
be confirmed either way · — not applicable. *sec.* means the only source is
a secondary one (press, a PC maker's FAQ). *old IME* means the only source
describes Microsoft's IME before 2020.

**Priority** is how much the gap blocks somebody from switching to tsubame:

* **P1**: used daily by most people. Without it a switcher goes back.
* **P2**: essential for some people (kana typists, screen-reader users,
  administrators, ARM laptops, ...), or needed sooner or later by most.
* **P3**: nice to have.
* **—**: no gap, or deliberately not done.

**Sources** are keys into the [list at the end](#sources). `Z` followed by
a path is a file in the Mozc source; `R` keys are files in this repository.

## The short version

What a person switching from Microsoft IME or Google Japanese Input would
miss on the first day, in the order they would notice (details and sources
in the tables):

1. Nothing shows whether tsubame is in Japanese or direct input, and every
   program starts in Japanese input.

1. `?`, `!`, digits and the space bar give half-width characters where the
   others give full-width ones, and there is no F8/F9/F10. A Latin word
   typed in the middle of a sentence is turned into kana (`Windows` becomes
   `Wいんどws`).

1. A typing mistake in the middle of a composition cannot be fixed without
   deleting back to it, and a wrongly split phrase cannot be resized.

1. Suggestions appear while typing, but only automation has seen them.
   The list stays at five where Microsoft IME reportedly grows to nine,
   there is no × button on an entry, and dates are not suggested.

1. Committed text cannot be converted again. (Now built for Windows, as
   far as automation can tell: [reconversion.md](reconversion.md).)

1. ~~`きょう` does not offer the date, `やじるし` does not offer `→`, a spelled
   number does not offer digits, and there are no emoji.~~ The engine now
   offers these ([special-conversions.md](special-conversions.md)); nobody
   has used them in an application yet. The addresses are one month's
   edition that nothing updates, and candidates carry no notes.

1. The conversion is the dictionary lane's until the model is fetched by
   hand: the neural lane, which is where tsubame's measured accuracy comes
   from, is in the engine host, but the 74 MB model is only in the release
   package ([release.md](release.md); none published yet), not in builds
   from `main`, and its result shows only after Space, on a conversion the
   user has not touched.

1. Settings, word registration and the dictionary tool are plain Windows
   dialogs that only automation has opened. Nearly every setting tsubame
   has is in the window (romaji or kana input, the key preset, live
   conversion, suggestions, learning, private mode, the user dictionary,
   automatic updates),
   but there is less to set than in the others, and the romaji table and
   the user's own key table are files read in, not edited there.

1. ~~tsubame is absent from the Start menu's search box and from Store
   applications.~~ Built for them, as far as automation can tell (in a
   sandbox of its own making); nobody has tried it in a real Store
   application or the Start menu's search box yet
   ([windows-frontend.md](windows-frontend.md#sandboxed-applications)).

1. Its installer is unsigned. Its updater has had a release to offer
   since v0.1.0 (2026-12-14, with a signed update manifest); no
   installation has updated from one release to the next yet, since there
   is only one.

The items on the mode, on widths and Latin words, and on editing inside
the composition describe the first milestone of the Windows frontend. Its
second milestone builds them, as far as automation can tell (nobody has used
it): the rows below say what exists now, and
[windows-frontend.md](windows-frontend.md) what was and was not verified.

On macOS there is nothing to switch to yet: the input method types,
converts, shows its candidate window and commits on CI's runners, and no
person has used it ([section 8](#8-environments-on-macos)).

## 1. Input methods and key bindings

| Feature | Microsoft IME | Google / Mozc | macOS | tsubame today | Pri | Sources |
|---|---|---|---|---|---|---|
| Romaji input | ✅ | ✅ | ✅ its own input source, "Japanese – Romaji" | ✅ engine and Win | — | M-ime-support; Z `protocol/config.proto`; A-input-sources-setup; R-readme |
| Kana input (JIS kana layout) | ✅ Alt+ImeOn switches it, and Alt+カタカナひらがな if enabled in settings; ❓ on a US layout | ✅ `PreeditMethod` `KANA`; the Windows client asks the keyboard layout with the kana lock on | ✅ "Japanese – Kana" | ✅ [note](#row-kana-input) | — | M-ime-support, M-learn-japanese-ime; Z `protocol/config.proto`, `win32/base/keyevent_handler.cc`; A-input-sources-setup; M-layout-samples; R-windows-frontend, R-windows-testing, R-source `tsubame-frontend/src/kana_input.rs`, `tsubame-tsf/src/keys.rs` |
| Thumb shift (NICOLA) | ❓ not looked for | ❌ not built in; the maintainer describes an experimental setup through the romaji table | ❓ not looked for | ❌ | P3 | G-maintainer-blog (2023-05-05) |
| Full-width digits and symbols while composing (`？`, `！`, `（）`, `１２３`) | ❓ no page states the default | ✅ a width rule per character group; every group is full-width in the composition by default | ✅ "Full-width numeral characters" option | ✅ [note](#row-full-width-digits) | **P1** | Z `config/character_form_manager.cc`; A-settings; R-source `tsubame-core/src/romaji_default.tsv`, R-convert-runs |
| Full-width space in Japanese mode; the other width with Shift+Space | ✅ sec.: follows the input mode, or always full, or always half; Shift+Space gives the other width | ✅ `space_character_form`; `InsertAlternateSpace` | ❓ | ✅ Win: full-width with nothing typed; Shift+Space is left to the application | **P1** | m-atmarkit-settings, m-mynavi-series, m-hp-faq; Z `protocol/config.proto`, `data/keymap/ms-ime.tsv`; R-source `tsubame-frontend/src/machine.rs` |
| Latin words inside Japanese text: Shift switches to alphanumeric for the rest of the composition | ❓ | ✅ `shift_key_mode_switch`, default alphanumeric | ✅ "Shift key action": katakana or Romaji mode | ✅ [note](#row-latin-words) | **P1** | Z `protocol/config.proto`; A-settings; R-convert-runs |
| Automatic alphanumeric for `http`, `www.` | ❓ | ✅ `auto_switch_composition_mode` | ✅ `http:`, `www.`, `file:` | ❌ | P3 | Z `composer/mode_switching_handler.cc`; A-roman-strings |
| Input modes: hiragana, full- and half-width katakana, full- and half-width alphanumeric | ✅ five modes | ✅ | ✅ each mode can be enabled or hidden | ✅ [note](#row-input-modes) | — | M-ime-support, M-learn-japanese-ime; Z `docs/configurations.md`; A-settings, A-input-modes; R-windows-frontend, R-source `tsubame-frontend/src/mode.rs`, `tsubame-tsf/src/modes.rs` |
| Switching between Japanese and direct input: 半角/全角, Alt+\` | ✅ | ✅ | — (英数 and かな keys) | ✅ Win, registered with Windows as preserved keys; 変換 switches on from direct input | — | M-ime-support; Z `data/keymap/ms-ime.tsv`; R-windows-frontend, R-windows-testing |
| Mode keys: 英数, カタカナひらがな, 無変換 cycling kana types, Shift+無変換 | ✅ the "Microsoft IME" key template | ✅ | ✅ Control+Shift+J/K/L/; and Option+Shift shortcuts, 英数, かな | ✅ [note](#row-mode-keys) | — | M-ime-support; Z `data/keymap/ms-ime.tsv`; A-input-modes; R-windows-testing, R-source `tsubame-frontend/src/keymap/ms-ime.tsv` |
| 変換/無変換 as "IME on"/"IME off"; ImeOn/ImeOff keys | ✅ four keys can be reassigned (無変換, 変換, Ctrl+Space, Shift+Space); dedicated ImeOn/ImeOff keys | ✅ an overlay keymap for 変換/無変換 | — (英数/かな do this) | ◐ [note](#row-imeon-imeoff-keys) | P3 | M-ime-support, M-keyboard-japan, M-blog-18305; m-hp-faq; Z `data/keymap/overlay_henkan_muhenkan_to_ime_on_off.tsv`; R-windows-frontend, R-user-data, R-source `key.rs`, `keymap/ms-ime.tsv` |
| Key-binding presets | ◐ two templates: Microsoft IME, ATOK | ✅ ATOK, MS-IME, Kotoeri, custom | ◐ one switch, "Windows-like shortcuts" | ✅ [note](#row-key-presets) | — | M-ime-support; Z `data/keymap/`; A-settings, A-shortcuts; R-user-data, R-source, R-suggestions `tsubame-frontend/src/keymap/` |
| Customising individual keys | ◐ the four keys above only | ✅ a keymap editor with import and export | ❌ none documented | ◐ [note](#row-custom-keys) | P2 | M-blog-18305; Z `gui/config_dialog/keymap_editor.cc`; A-settings; R-user-data |
| Customising the romaji table | ❓ no editor found in the current IME; sec.: the previous version has one | ✅ an editor with import and export | ❌ a fixed table | ◐ [note](#row-romaji-table) | P2 | M-supportblog-new-ime, m-mynavi-series; Z `gui/config_dialog/roman_table_editor.cc`, `generic_table_editor.cc`; A-romaji-table; R-user-data, R-source `tsubame-core/src/romaji.rs`, `tsubame-host/src/romaji.rs` |
| Punctuation style (`、。` or `，．`) | ✅ sec.: four combinations | ✅ four combinations | ✅ a choice of pairs | ◐ only with a romaji table of the user's (`tsubame romaji import`) | P2 | m-atmarkit-settings, M-learn-japanese-ime; Z `protocol/config.proto`; A-settings |
| Bracket and middle-dot style, `¥` or `\` | ❓ | ✅ symbol style; yen sign on macOS only | ◐ what the `/` and `¥` keys type | ◐ brackets and middle dot only with a romaji table of the user's; `\` is always `￥` | P3 | Z `protocol/config.proto`; A-settings |
| A mode indicator: an icon in the taskbar or menu bar that shows あ or A, with a menu | ✅ tray icon and right-click menu (modes, IME Pad, add word, settings, private mode); あ カ Ａ ｶ A for the five modes (sec.) | ✅ tray item on Windows; five input modes in the macOS input menu, and 設定を開く… there | ✅ input menu; since macOS 14 an indicator at the insertion point | ◐ [note](#row-mode-indicator) | **P1** | M-ime-support, M-learn-japanese-ime; m-fujitsu-faq; Z `win32/tip/tip_lang_bar.cc`, `win32/tip/tip_lang_bar_menu.cc`, `mac/Info.plist`; A-mac-user-guide, A-developer-docs; R-windows-frontend, R-windows-testing |
| Which mode a program starts in, and remembering it | ◐ a Windows 8.1 document: the mode belongs to each thread and starts off; nothing newer found | ◐ follows the Windows setting for per-thread or global mode | ✅ an option to remember the input source of each document | ◐ [note](#row-starting-mode) | **P1** | M-mode-per-thread; Z `win32/tip/tip_thread_context.cc`; A-mac-user-guide; R-windows-frontend |
| A mode-change notice near the cursor or on screen | ❌ sec.: not in the current IME (the previous version has one) | ✅ Windows only | ✅ the switcher appears near the insertion point | ❌ | P3 | m-hp-faq; Z `renderer/win32/indicator_window.cc`; A-input-modes |
| Touch keyboard (12-key flick, 50-on) and handwriting panel | ✅ | ◐ asks Windows for its Japanese touch layout; Microsoft does not let third parties supply their own | — | ❌ nothing implemented, never tried | P2 | M-touch-keyboard, M-blog-2021-input; Z `win32/tip/tip_preferred_touch_keyboard.cc`; P-imes |
| Conversion when a punctuation mark is typed | ❓ | ✅ off by default | ✅ "Convert with punctuation" | ❌ | P3 | G-help (166767); A-settings |
| Correction of mistyped readings | ❌ sec.: a 2025 comparison found none | ◐ "もしかして" correction, with data that only the product has; a typing-correction switch exists in the source without a setting | ✅ "Correct spelling" | ❌ | P3 | m-mynavi-series; Z `rewriter/correction_rewriter.cc`, `docs/about_branding.md`; A-settings |

<a id="row-kana-input"></a>**Kana input (JIS kana layout)**: Win: the
`input.method` setting (the settings window's 全般 page, or `tsubame
settings set`), or Alt+ImeOn (kept as the setting). The keyboard
layout's kana, so the ろ and ¥ keys type ろ and ー; ゛ ゜ join the kana before
them (か゛ → が); Shift for the small kana and 「」、。・; F9/F10 write the keys
pressed. On a 101/102-key keyboard, Windows' arrangement for it (ろ left of
1, ー on Shift+ほ, 「」 on Shift+゛゜), from Microsoft's layout sources and
compared with the layout by CI; a layout without kana is taken as such a
keyboard. Alt+カタカナひらがな is not bound. Typed by automation through the
101/102-key Japanese layout only; no Japanese keyboard has typed

<a id="row-full-width-digits"></a>**Full-width digits and symbols while
composing (`？`, `！`, `（）`, `１２３`)**: Win: symbols full-width; digits shown
full-width and converted as typed. The rule is in the frontend, not in the
romaji table; `1,000` gives `１、０００`

<a id="row-latin-words"></a>**Latin words inside Japanese text: Shift
switches to alphanumeric for the rest of the composition**: Win: a capital
letter starts a Latin run that lasts until the commit; after two capitals a
small letter is kana again (`PCを`). Not a setting

<a id="row-input-modes"></a>**Input modes: hiragana, full- and half-width
katakana, full- and half-width alphanumeric**: Win: the five modes, kept in
Windows' conversion-mode compartment with Microsoft IME's bits and followed
when an application changes it. Half-width alphanumeric is direct input. A
mode switched while typing applies to the whole composition. Tested by
automation only

<a id="row-mode-keys"></a>**Mode keys: 英数, カタカナひらがな, 無変換 cycling kana types,
Shift+無変換**: Win, Microsoft IME preset: ひらがな, Shift+ひらがな (katakana), 英数
(hiragana or direct input), 無変換 with nothing typed (the three kana modes in
turn), Shift+無変換 (full- or half-width alphanumeric), Ctrl+Caps Lock
(hiragana), as Microsoft documents its template. Caps Lock was not toggled
under Ctrl+Caps Lock with the Japanese keyboard layout of the CI runner; ❓
other layouts

<a id="row-imeon-imeoff-keys"></a>**変換/無変換 as "IME on"/"IME off";
ImeOn/ImeOff keys**: ImeOn/ImeOff virtual keys work with Microsoft's
template's modifiers (Microsoft IME and ATOK presets): ImeOn hiragana, Shift
katakana, Ctrl reconversion, Alt kana/romaji input; ImeOff direct input,
Ctrl the kana types as 無変換, Shift full-width letters as F9. Sent by CI as
virtual keys; nobody has pressed them. 変換 and 無変換 become on/off keys with
two lines of the user's key table (`tsubame keys import`); there is no
switch for it

<a id="row-key-presets"></a>**Key-binding presets**: Win: Microsoft IME (the
default), ATOK and Kotoeri (Google Japanese Input's tables, the ATOK one
with the mode keys of Microsoft's ATOK template), and none; `tsubame keys
preset` or the settings window. Reconversion is in each (変換, ATOK's
Shift+変換, Kotoeri's Ctrl+Shift+R), and so are the keys of the suggestion
list, as Google's tables have them. Lines whose command tsubame lacks
(committing one phrase, conversion without the history, ...) are left out
and listed in each table. Mac: the same presets, with Kotoeri's keys as
the default, since they are the ones people know from macOS (TSU-8). The
default is per system from the start: the store keeps only values that
differ from the default ([user-data.md](user-data.md#settings)), and
there were no macOS users yet whose explicit choice of Microsoft IME's
keys a later change could have dropped

<a id="row-custom-keys"></a>**Customising individual keys**: Win: the user's
own key table, in the format Google Japanese Input exports, laid over the
preset or used alone; read from a file (with the lines it leaves out and
why, before it is used), written to one and reset in the settings window
(キー操作 → 自分のキー設定) or with the command-line tool (`tsubame keys`),
taken by an application within a second while it is typed in, or when it
next gets the focus. No editor for single bindings, as Google's keymap
editor has; the window has been opened by automation only

<a id="row-romaji-table"></a>**Customising the romaji table**: host, every
frontend: the `romaji.table` setting, a whole table in Google Japanese
Input's export format, read from a file, described before it is used (rules,
lines left out, and refused with the line and reason if a rule could hang a
key; at most 48 KB and 10,000 rules), written to a file and reset, in the
settings window (全般 → ローマ字テーブル) or with `tsubame romaji`; symbol
keys in it work as pressed (`;`, `t'i`); taken at the next word. No editor
for single rules, as Google's romaji table editor has; a rule with a capital
letter is never used (a capital starts a Latin word). Tried by automation
only

<a id="row-mode-indicator"></a>**A mode indicator: an icon in the taskbar or
menu bar that shows あ or A, with a menu**: Win: the mode's glyph (あ カ ｶ Ａ, A
for direct input) for the taskbar's input indicator, clickable; a
right-click menu with word registration, the dictionary tool and the
settings (greyed in elevated and sandboxed programs), opened as Mozc opens
its own; no modes or private mode in the menu. tsubame's own icon, the
swallow, is its brand icon in the list of input methods (an icon resource
of the DLL, named at registration); the probe calls the item, nobody has
seen it on a real taskbar. Mac: the five modes in the input menu, and
under them tsubame's item 設定を開く…, which opens the settings app (CI
chooses it through the Accessibility API on its runners); word
registration and the dictionary tool are buttons in the settings app,
not items of the menu

<a id="row-starting-mode"></a>**Which mode a program starts in, and
remembering it**: Win: a thread starts in direct input unless Windows' own
record of the mode says otherwise, and keeps its mode; not a setting

Why the top tier: the mode indicator, the starting mode, character widths
and Latin words are met within the first minute of typing ordinary Japanese
text, by everybody, and each one produces wrong text rather than a missing
convenience.

## 2. Conversion and editing

| Feature | Microsoft IME | Google / Mozc | macOS | tsubame today | Pri | Sources |
|---|---|---|---|---|---|---|
| Convert with Space; candidate list; pick with digits; page through | ✅ | ✅ nine per page | ✅ | ✅ Win, nine per page; a list goes on past its 64th candidate when the user moves past it | — | M-ime-support; Z `protocol/config.proto`; A-candidate-window; R-windows-testing |
| Choosing a candidate with the mouse | ❓ not looked up | ❓ not looked up | ✅ tabs are clickable; candidates ❓ | ✅ Win: a click takes a candidate or commits a suggestion; buttons and the wheel turn pages; the application keeps the keyboard. Automation clicks on the runner | P2 | A-candidate-window; R-windows-frontend, R-windows-testing |
| A larger view of the candidates (Tab) | ✅ a table when there are ten or more | ◐ a cascading second window | ✅ tabs that group candidates | ❌ | P3 | M-ime-support, M-blog-18277; Z `protocol/config.proto`; A-candidate-window |
| Moving between phrases (文節) with ← → | ❓ current IME; ✅ old IME, sec. | ✅ | ✅ | ✅ Win | — | m-pcwatch-keys; Z `data/keymap/ms-ime.tsv`; A-candidate-window; R-windows-testing |
| Resizing a phrase with Shift+← → | ❓ current IME; ✅ old IME, sec. | ✅ also Ctrl+K/L | ✅ | ✅ engine (`PHRASES` with fixed boundaries, protocol version 2) and Win | **P1** | m-pcwatch-keys; Z `data/keymap/ms-ime.tsv`; A-candidate-window, A-shortcuts; R-ipc-protocol, R-windows-frontend |
| Committing only the first phrase (Ctrl+↓) | ❓ | ✅ | ❓ | ❌ | P3 | Z `data/keymap/ms-ime.tsv` |
| Moving the cursor inside the composition, deleting and inserting there | ❓ not on the pages read | ✅ | ❓ | ✅ Win: ← → Home End, Delete, typing and Backspace at the cursor | **P1** | Z `data/keymap/ms-ime.tsv`; R-source `machine.rs` |
| Re-conversion of committed text | ✅ the 変換 key; Windows key + /. What it takes is not documented; sec.: with no selection, the phrase at the cursor | ✅ Windows: 変換 on a selection only (a caret alone just switches the input method on), Escape twice puts the text back, TSF reconversion function, and the older interface's request for IMM32 programs. macOS: Control+Shift+R, かな twice | ✅ Control+Shift+R, かな twice; "in some apps" | ◐ [note](#row-reconversion) | **P1** | M-ime-support, M-shortcuts, m-madonomori-reconversion; Z `win32/tip/tip_reconvert_function.cc`, `win32/tip/tip_edit_session.cc`, `win32/tip/tip_edit_session_impl.cc`, `session/session.cc`, `win32/base/imm_reconvert_string.cc`, `mac/mozc_imk_input_controller.mm`; A-reverse-conversion; P-writing-over-text; R-windows-frontend, R-reconversion |
| Undoing the last commit (Ctrl+Backspace) | ❓ current IME; ✅ old IME, sec. | ✅ up to ten steps, and it takes the learning back | ◐ "Undo conversion" keys exist; what they cover after a commit is not stated | ◐ [note](#row-undoing-a-commit) | P2 | m-pcwatch-keys; Z `session/session.cc`; A-shortcuts; R-ipc-protocol |
| F6 hiragana, F7 katakana | ✅ | ✅ | ✅ also Control+J/K | ✅ Win | — | M-ime-support; Z `data/keymap/ms-ime.tsv`; A-shortcuts; R-windows-testing |
| F8 half-width, F9 full-width alphanumeric, F10 half-width alphanumeric | ✅ | ✅ | ✅ F8–F10, Control+L and Control+; | ✅ Win, with Ctrl+U, I, O, P, T | **P1** | M-ime-support; Z `data/keymap/ms-ime.tsv`; A-shortcuts; R-source `key.rs` |
| Ctrl+U/I/O/P/T for the same | ✅ sec. only | ✅ | ✅ its own Control keys | ✅ Win | — | m-atmarkit-shortcuts, m-mynavi-series; Z `data/keymap/ms-ime.tsv`; R-source `tsubame-frontend/src/keymap/ms-ime.tsv` |
| 無変換 cycles hiragana → katakana → half-width katakana | ✅ | ✅ | — | ✅ Win: while typing and on a phrase of a conversion; with nothing typed it steps through the kana input modes | — | M-ime-support; Z `data/keymap/ms-ime.tsv`; R-windows-testing |
| Hiragana, katakana and width variants always among the candidates | ✅ sec.: which kinds appear is a setting | ✅ | ❓ | ◐ Win and Mac: a fixed block at the end of every list, each with a label: all hiragana, all katakana, full-width and half-width letters of the keys typed, capitalised, lowercase; ↑ from the first candidate goes to it (TSU-123, [candidate-list.md](candidate-list.md)). No half-width katakana in it (F8 writes it); with kana input the kana forms only; no setting | P2 | m-mynavi-series; Z `rewriter/transliteration_rewriter.cc`; R-candidate-list |
| Notes beside candidates that tell homophones apart | ❓ current IME; sec.: fewer than ATOK | ✅ a usage dictionary shown in a side window | ✅ dictionary information beside the list | ❌ | P3 | m-mynavi-series; Z `rewriter/usage_rewriter.cc`; A-candidate-window |
| Single-kanji candidates for a reading | ✅ sec.: a system dictionary, off by default | ✅ | ❓ | ✅ [note](#row-single-kanji) | P2 | m-mynavi-series; Z `rewriter/single_kanji_rewriter.cc`; R-special-conversions |
| Variant forms (異体字, 旧字体) | ◐ sec.: a character-set setting that includes or excludes IVS | ✅ labelled on single-kanji candidates; IVS variants for some names | ◐ sec. only: "関連文字に変換" | ❌ | P3 | m-mynavi-series; Z `data/single_kanji/variant_rule.txt`; a-pcwatch-mac, a-mynavi-kanji |
| Warning label on environment-dependent characters | ❓ | ◐ candidates that cannot be drawn are filtered; IVS is labelled | ❓ | ❌ | P3 | Z `rewriter/environmental_filter_rewriter.cc` |
| Limiting candidates to a character set (JIS X 0208 only, ...) | ✅ by policy | ❓ not looked for | ❓ | ❌ | P3 | M-policy-eaime, M-policy-textinput |
| Character tools: handwriting, character list | ✅ IME Pad | ❌ removed; the maintainer wrote in 2020 that handwriting is no longer supported | ◐ Character Viewer; Trackpad Handwriting is documented for Chinese only | ❌ | P3 | M-learn-japanese-ime, M-east-asian-input; G-mozc-issue-477; A-mac-user-guide, A-trackpad-handwriting |
| Input by Unicode code point | ❓ | ✅ `U+xxxx` | ❓ | ❌ | P3 | Z `rewriter/unicode_rewriter.cc` |
| Live conversion: the text converts as it is typed, without Space | ❓ no official page; sec.: only very long input converts by itself | ◐ the converted sentence appears as a suggestion, not in place | ✅ "Live Conversion" | ◐ [note](#row-live-conversion) | P2 | m-mynavi-series; Z `protocol/config.proto` (`use_realtime_conversion`); A-live-conversion; R-readme, R-windows-frontend, R-live-conversion |
| Using the text before the cursor | ❓ | ✅ reads surrounding text on Windows and macOS | ❓ | ◐ [note](#row-text-before-cursor) | P2 | Z `win32/tip/tip_surrounding_text.cc`; R-windows-frontend, R-reconversion |

<a id="row-reconversion"></a>**Re-conversion of committed text**: engine
(reverse lookup from text to reading, 85% of the dev set's sentences
exactly; protocol version 4) and Win: 変換 (and Ctrl+ImeOn; ATOK preset
Shift+変換, Kotoeri preset Ctrl+Shift+R) on a selection or, with a caret, the
phrase there; Escape puts the text back; the TSF reconversion function
without candidates for the application. Only what the user changes is
written, character over character, so bold and italic survive a cancel and
an unchanged commit; a changed reconversion is not undoable in that control
(one that makes the text longer only partly). Checked by automation in one
control (a rich edit control); not for IMM32 programs; Windows key + / not
tried; **used by nobody**

<a id="row-undoing-a-commit"></a>**Undoing the last commit
(Ctrl+Backspace)**: Win: Ctrl+Backspace restores the conversion and takes
the learning back, one step, where the application shows its text to input
methods (not behind the compatibility layer for older applications); Ctrl+Z
or Backspace right after a commit also take the learning back

<a id="row-single-kanji"></a>**Single-kanji candidates for a reading**:
engine: the kanji of Mozc's table (3,724 readings, 23,682 kanji) come after
the words of the reading, as Google Japanese Input adds them; a chosen one
is remembered for its reading. Win: the candidate window asks for the next
64 when the user moves past the last candidate it has (protocol 8, up to
1,024 per list), so every kanji of every reading in the table can be
reached, those of `こう` and `しょう` after their words included (counted
by automation: no reading of the 3,724 is left without its kanji). No
setting switches them off (Microsoft IME's are off by default). Lists read
by the AI model that built it, paging tested by automation in both kinds
of control the Windows tests drive; **used by nobody**

<a id="row-live-conversion"></a>**Live conversion: the text converts as it
is typed, without Space**: the engine host runs the display policy and tells
the frontend what to show (protocol 7, `EDIT`/`DISPLAY`, with the caret in
the reading); settings of the user (`live`, **on by default** since
TSU-51, off in sandboxed and elevated programs; `tsubame live off` or the
settings window), presets `steady`/`eager`/`calm`, Enter
selectable (by default, since TSU-60, the first Enter converts what is
still kana and shows it and the second commits); its waiting times adapt to the measured model and typist; what
the user chose by hand is kept. A phrase the model nearly wrote another
way gets a dashed underline once the user pauses (`live.unsure`, on by
default since TSU-77; 8.4 marks per 100 sentences of KNB dev, 44% of them
on a wrong phrase), and Ctrl+. opens the candidates of the next one with what
the model would have written first ([live-conversion.md](live-conversion.md#unsure-phrases));
the CI probe's pictures show the dashed line in Edge, Notepad and a plain
edit control, and none in a rich edit control, which draws it like the
dotted one. A phrase the model changed from the dictionary's draft is
underlined in blue (protocol 11, TSU-86; no colour in high contrast), and
in its candidate list the model's candidate has a ✦
([live-conversion.md](live-conversion.md#changed-phrases)); neither is in
the macOS frontend yet.
Measured by simulated typing (with typos,
Backspace, caret moves and candidate choices) and by typing through the
host; **typed with by nobody**. Win: the frontend shows it while typing when
it is on, in hiragana mode, with the keys of the user's key table; Space
converts what is shown phrase by phrase; a choice is committed by typing on,
never replaced; a reconversion is never live; a changed setting is used from
the next composition without a focus change; checked by the frontend's tests
and the CI probe, not by a person

<a id="row-text-before-cursor"></a>**Using the text before the cursor**: a
reconversion uses the text before the selection on its line; otherwise only
what tsubame itself committed, forgotten when the focus moves

Why the top tier: phrase resizing and in-place editing are how a wrong
conversion or a typo is repaired without retyping; re-conversion is what the
変換 key does by default in Microsoft IME; F9 and F10 are the usual rescue
after typing Latin text with Japanese input on. All of them are habits, used
without thinking.

Live conversion is P2 here because Windows users do not have it today. For
somebody coming from macOS, where it is a headline feature, it is P1.

## 3. Prediction and suggestions

| Feature | Microsoft IME | Google / Mozc | macOS | tsubame today | Pri | Sources |
|---|---|---|---|---|---|---|
| Suggestions while typing, before Space | ✅ sec.: from the first character by default; five, up to nine once the list is entered | ✅ three by default | ✅ "Predictive candidates" | ✅ [note](#row-suggestions) | P3 | M-ime-support, m-mynavi-series, m-fujitsu-faq; Z `protocol/config.proto`; A-settings; R-user-data, R-suggestions |
| ... from what the user typed before | ✅ | ✅ the last 10,000 entries | ✅ | ✅ engine and Win: whole commits and their phrases, the last 10,000, ranked by use and recency | — | M-ime-support, M-policy-eaime; Z `prediction/user_history_storage.cc`; A-candidate-window; R-learning, R-suggestions |
| ... from the system dictionary | ✅ | ✅ from the third character | ❓ | ✅ engine and Win, from the second kana | — | M-ime-support; Z `protocol/config.proto`, `prediction/dictionary_decoder.cc`; R-suggestions |
| Picking a suggestion with Tab or ↓ | ✅ | ✅ | ❓ which key | ✅ [note](#row-picking-a-suggestion) | — | M-ime-support; Z `data/keymap/ms-ime.tsv`, `atok.tsv`, `kotoeri.tsv`; R-suggestions |
| Forgetting one suggestion (Ctrl+Delete) | ✅ also an × button | ✅ in the source; the help page says it cannot be done | ❓ | ◐ Win: Ctrl+Delete on an entry from the history, never tried by a person; no × button | P3 | M-ime-support; Z `data/keymap/ms-ime.tsv`; G-help (166771); R-suggestions |
| Settings: how many, after how many characters, which sources | ✅ | ✅ | ◐ on or off | ✅ all of them, on the settings window's サジェスト page and with `tsubame settings` (`suggest.*`); the window opened by automation only | — | m-mynavi-series, m-hp-faq; G-help (166768); A-settings; R-suggestions |
| Suggesting the next word after a commit | ❓ | ❌ on desktop | ❓ | ❌ | P3 | Z `protocol/commands.proto` |
| English words suggested while in Japanese input | ❓ current IME | ✅ | ◐ listed for "Japanese (Romaji)" without a description | ❌ | P3 | Z `rewriter/language_aware_rewriter.cc`; A-feature-availability |
| Candidates from an online service | ✅ off by default; when on, what is typed is sent to Microsoft | ❌ no code for it; old cloud fields are retired | ❓ none documented | ❌ deliberately: the engine has no network code | — | M-ime-support, M-policy-eaime, m-mynavi-series; Z `protocol/config.proto`; R-readme |
| Web search for a suggestion (Ctrl+B) | ✅ | ❌ | ❌ | ❌ deliberately | — | M-ime-support |

<a id="row-suggestions"></a>**Suggestions while typing, before Space**:
engine and Win: from the first kana, five by default (1–9), in a list under
the composition; an imported `サジェストのみ` entry is offered here only. The list
stays at five when entered. Win draws it just after the key rather than
with it (about 16 ms later; after a burst of fast keys, at its end), so
that measuring and placing the list are not part of the key's handling
([suggestions.md](suggestions.md#drawn-after-the-key)); Tab and Enter work
before it is drawn. None in sandboxed applications on Windows (Store
applications, the Start menu's search box), where the list would show a
sandbox what the user typed elsewhere; whether the other two show it there
is not checked. On macOS, applications in App Sandbox get it like any
other ([macos-frontend.md](macos-frontend.md#applications-in-app-sandbox)). Seen by automation only

<a id="row-picking-a-suggestion"></a>**Picking a suggestion with Tab or ↓**:
Win: Tab, ↓, Shift+Tab, ↑; Space, digits and Enter in the list; typing on
commits the selected entry. The keys are in the key table, in Google
Japanese Input's `Suggestion` and `Prediction` stages: the ATOK and Kotoeri
presets bind them as Google's tables do (Shift+Enter commits the first
suggestion there)

All three products show suggestions by default, and for many people Tab
on a suggestion is how most recurring phrases (greetings, names,
addresses) get typed. tsubame now has the list; what keeps the first row
from "—" is that no person has typed with it.
[suggestions.md](suggestions.md) gives the design and its measurements.

## 4. Special conversions

The tsubame column was checked by running the command-line converter with
the Mozc open-source dictionary (`R-convert-runs`). Every trigger and the rules for where
these candidates go in the list are in
[special-conversions.md](special-conversions.md) (`R-special-conversions`); "engine" in this
table means the lists the core and the engine host produce, which the Windows
frontend shows as they are. No person has looked at them there.

| Feature | Microsoft IME | Google / Mozc | macOS | tsubame today | Pri | Sources |
|---|---|---|---|---|---|---|
| Digits with a counter (`3にん` → `3人`) | ❓ not looked up | ❓ not looked up | ❓ | ✅ | — | R-convert-runs |
| Number forms for typed digits: full-width, kanji, 大字, separators, Roman, circled | ❓ | ✅ also hexadecimal, octal, binary, superscript | ✅ full-width, ASCII, `百二十三`, `一二三`, `百弐拾参` | ✅ [note](#row-number-forms) | — | Z `base/number_util.h`; A-numbers; R-convert-runs, R-special-conversions |
| Digits for a spelled-out number (`にせんにじゅうろくねん` → `2026年`) | ❓ | ❓ not checked | ❓ | ◐ [note](#row-spelled-out-numbers) | P3 | R-readme, R-convert-runs, R-special-conversions |
| Today's date and the time from `きょう`, `あした`, `いま` | ✅ sec.: as suggestions, in several formats | ✅ a long list of readings (days, weekdays, months, years, `いま`, `にちじ`) | ❓ a 2018 article only | ✅ [note](#row-date-and-time) | — | m-atmarkit-shortcuts, m-mynavi-series; Z `rewriter/date_rewriter.cc`; a-macfan; R-convert-runs, R-special-conversions |
| Era years ↔ Western years | ❓ | ✅ | ❓ | ✅ engine: both directions, 明治 to 令和 (`へいせい20ねん` → `2008年`, `2019ねん` → `令和元年`, `平成31年`) | — | Z `rewriter/date_rewriter.cc`; R-convert-runs, R-special-conversions |
| Symbols by reading (`やじるし` → `→`, `まる` → `○`, `さんかく` → `△`) | ◐ sec.: one example | ✅ a table of about two thousand entries | ✅ and a "Symbols" tab | ✅ [note](#row-symbols-by-reading) | — | m-mynavi-series; Z `data/symbol/symbol.tsv`; A-symbols; R-convert-runs, R-special-conversions, R-source `romaji_default.tsv` |
| Emoji by reading | ✅ sec.; and the Windows emoji panel (Windows key + .) | ✅ off by default in the source's configuration; `えもじ` lists them | ✅ | ◐ [note](#row-emoji-by-reading) | P3 | m-mynavi-series, M-ime-support; Z `rewriter/emoji_rewriter.cc`; A-welcome; R-convert-runs, R-special-conversions |
| 顔文字 by reading (`かお`) | ✅ sec. | ✅ | ❓ a 2018 article only | ✅ engine: `かお`, `かおもじ`, and the readings of Mozc's table | — | m-mynavi-series; Z `rewriter/emoticon_rewriter.cc`; a-macfan; R-convert-runs, R-special-conversions |
| Postal code → address | ✅ sec.: a system dictionary, on by default | ✅ the build fetches Japan Post's data | ❓ a 2018 article only; not in Apple's guide | ◐ [note](#row-postal-codes) | P2 | m-hp-faq, m-fujitsu-faq; Z `rewriter/zipcode_rewriter.cc`; a-macfan; R-convert-runs, R-special-conversions |
| Katakana word → English spelling (`ぐーぐる` → `Google`) | ❓ | ✅ | ❓ | ❌ | P3 | G-help (166765); R-convert-runs |
| Calculator (`1+1=` → `2`) | ❌ sec.: described as Google's alone | ✅ | ❓ nothing found | ✅ engine: `+ - * / ^`, parentheses, decimals | — | m-mynavi-series; Z `rewriter/calculator_rewriter.cc`; R-convert-runs, R-special-conversions |
| Names of people and places | ❓ | ◐ name and place word classes; a place list | ◐ uses the user's Contacts | ◐ what the Mozc open-source dictionary has | P3 | Z `data/dictionary_manual/places.tsv`; A-private-mode; R-convert-runs |
| Novelties: version string, おみくじ, dice | ❓ | ✅ | ❓ | ❌ | P3 | Z `rewriter/version_rewriter.cc`, `rewriter/fortune_rewriter.cc`, `rewriter/dice_rewriter.cc` |

<a id="row-number-forms"></a>**Number forms for typed digits: full-width,
kanji, 大字, separators, Roman, circled**: engine: full-width, digit grouping,
kanji, `1万2345`, one kanji per digit, 大字, and for a number alone circled (to
50), Roman (to 12), hexadecimal, octal, binary. No superscript. Forms are
offered for a number expression, not inside a sentence's own list

<a id="row-spelled-out-numbers"></a>**Digits for a spelled-out number
(`にせんにじゅうろくねん` → `2026年`)**: engine: `二千二十六年` stays first and `2026年`,
`２０２６年` follow it; choosing one twice makes it first. The neural lane can
put digits first, where a model is installed

<a id="row-date-and-time"></a>**Today's date and the time from `きょう`, `あした`,
`いま`**: engine: days from three ago to three ahead, weekdays, months, years,
`いま`, `じこく`, `にちじ`, after up to three ordinary candidates. Not for typed
digits (`1210`)

<a id="row-symbols-by-reading"></a>**Symbols by reading (`やじるし` → `→`, `まる`
→ `○`, `さんかく` → `△`)**: engine: a built-in table of 192 readings, and Mozc's
table when the dictionary is built with it (the default). No symbol tab or
picker

<a id="row-emoji-by-reading"></a>**Emoji by reading**: engine: by reading
from Mozc's table, up to Emoji 16.0, after six ordinary candidates; no skin
tones, no `えもじ` list. Whether the candidate window draws them has not been
looked at. The Windows panel belongs to Windows; whether it works while
tsubame is selected has not been tried

<a id="row-postal-codes"></a>**Postal code → address**: engine, in the
default dictionary: a code typed with its hyphen (`100-0001`) offers its
address directly after the first candidate; seven digits without a hyphen
(`1000001`, half- or full-width) offer it too, after the number's common
forms, never first. Google Japanese Input converts only the hyphenated code;
for Microsoft IME, ❓ (see R-special-conversions). Seven digits were added by
the project owner's decision. The data is Japan Post's edition of 2026-11-30 and
**nothing updates it**. No codes of large offices; no conversion of three or
five digits; no address → code

Why number forms are in the top tier: numbers are in almost every document,
and choosing between `100`, `１００` and `百` at conversion time is how people
type them. Dates, symbols, emoji and postal codes are each used by fewer
people or less often, but together they are most of what "the IME knows
things" means to a user; they share one mechanism (rewriting candidates
after the search) and were built as one.

## 5. Dictionaries and dictionary tools

| Feature | Microsoft IME | Google / Mozc | macOS | tsubame today | Pri | Sources |
|---|---|---|---|---|---|---|
| Adding a word from the input method's menu | ✅ 単語の追加; sec.: Ctrl+F7 opens it (the IME before 2020) | ✅ a dialog that takes the selected text and guesses the reading | ✅ through Text Replacements | ✅ [note](#row-adding-a-word) | — | M-ime-support, M-learn-japanese-ime, m-pcwatch-keys; Z `gui/word_register_dialog/`, `data/keymap/ms-ime.tsv`; A-user-dictionary; R-windows-frontend, R-user-data |
| A tool to list, edit, delete and search entries | ✅ ユーザー辞書ツール | ✅ | ✅ | ✅ [note](#row-dictionary-tool) | — | M-ime-support; Z `gui/dictionary_tool/`; A-user-dictionary; R-windows-frontend, R-user-data |
| Parts of speech | ✅ old IME source: 名詞, 短縮よみ, 人名, 地名, 顔文字, その他 | ✅ 45 | ◐ none in Text Replacements; a full list in additional dictionaries | ✅ every Mozc name is mapped | — | M-blog-before-2020; Z `protocol/user_dictionary_storage.proto`; A-parts-of-speech; R-user-data |
| Conjugating a user's verbs and adjectives | ❓ | ✅ | ✅ in additional dictionaries | ✅ [note](#row-conjugating) | — | Z `data/rules/user_pos.def`, `data/rules/cforms.def`; A-parts-of-speech; R-user-data |
| Where a registered word stands in the list | ❓ | ✅ directly after the first candidate, which it never replaces; cost from the part of speech | ❓ | ✅ [note](#row-registered-word-place) | — | Z `rewriter/user_dictionary_rewriter.cc`, `dictionary/user_pos.cc`; R-user-data, R-special-conversions |
| Hiding an unwanted word (抑制単語) | ❓ | ✅ | ❌ built-in entries cannot be deleted | ✅ engine | — | Z `protocol/user_dictionary_storage.proto`; A-user-dictionary; R-user-data |
| Import from Google Japanese Input / Mozc | ❓ | ✅ | ❌ not mentioned | ✅ command line | — | Z `client/user_dictionary/user_dictionary_importer.h`; R-user-data |
| Import from Microsoft IME | ✅ its own text format (sec.: tab-separated; UTF-16LE with the export dialog's "Unicode" box ticked, Shift-JIS without; its import takes those two) | ✅ the text format (recognised by its `!Microsoft IME` header; UTF-16, UTF-8 or Shift-JIS), and directly from the installed IME at first run | ❌ not mentioned | ◐ [note](#row-import-microsoft-ime) | **P1** | m-atmarkit-import, m-maywork-blog; Z `client/user_dictionary/user_dictionary_importer.cc`, `data/rules/third_party_pos_map.def`, `gui/base/msime_user_dictionary_importer.cc`; G-help (166752); R-user-data |
| Import from ATOK, Kotoeri, Gboard, macOS's property list | ❓ | ✅ ATOK, Kotoeri, Gboard | ✅ its own property list and text format | ◐ macOS's property list ([note](#row-import-macos)); ATOK's and Kotoeri's files are recognised and refused by name | P2 | Z `client/user_dictionary/user_dictionary_importer.h`; A-user-dictionary, A-words-from-file, a-km-replacements; R-user-data |
| Export | ✅ sec.: 一覧の出力 | ✅ | ✅ | ✅ `tsubame userdict list`, in Mozc's format | — | m-hp-faq; Z `gui/dictionary_tool/dictionary_tool.cc`; A-user-dictionary; R-user-data |
| Several user dictionaries | ❓ | ✅ up to 100 | ◐ the user dictionary plus additional dictionaries | ❌ one | P3 | Z `client/user_dictionary/user_dictionary_storage.cc`; A-settings |
| Switching system dictionaries on and off | ✅ | ✅ a checkbox per kind | ◐ additional dictionaries | ❌ | P3 | M-ime-support; G-help (166765); A-settings |
| New words arriving over time | ◐ fixes come with Windows updates; how often the dictionaries change is ❓ | ✅ product: the dictionary is updated automatically, and is built from the web. ❌ Mozc: that vocabulary is not in the open-source dictionary | ❓ | ❌ the Mozc open-source dictionary at a pinned commit, nothing updates it | P2 | M-supportblog-new-ime; G-product-page; Z `data/dictionary_oss/README.txt`; R-readme |
| The user dictionary on all of a person's devices | ❓ | ❌ sync was removed | ✅ through iCloud | ❌ deliberately; files can be exported and imported | P3 | Z `protocol/config.proto`; A-user-dictionary; R-user-data |

<a id="row-adding-a-word"></a>**Adding a word from the input method's
menu**: Win: a window, from the indicator's menu and with Ctrl+F7 in
Japanese input; the selected text becomes the word, and the reading only if
it is kana (no guess for kanji); not from elevated or sandboxed programs.
Also `tsubame userdict add`. Only automation has used it

<a id="row-dictionary-tool"></a>**A tool to list, edit, delete and search
entries**: Win: a window: list, search, sort, add, change, delete, import,
export (Google's format); from the indicator's menu, the settings and the
Start menu. Also the command line. Only automation has used it

<a id="row-conjugating"></a>**Conjugating a user's verbs and adjectives**:
engine: every form of an entry, each with the system dictionary's class
for that form, from Mozc's tables; three of Mozc's choices done otherwise
(`カ変` forms each with their own class, `イ段` adjectives, and Microsoft
IME's `カ行促音便` and `ワ行ウ音便` kept as types of their own, exported
under Google's names with a comment that tsubame reads back). A form
competes with the system dictionary's words for its reading (next note).
Tested by the test suite and on lists of made-up verbs by the AI model
that built it; **used by nobody**

<a id="row-registered-word-place"></a>**Where a registered word stands in
the list**: engine: a registered word or one of its forms, followed only by
particles and auxiliaries, comes directly after the first candidate, as in
Mozc, and is searched for when the best few do not have it; the first
candidate stays the search's. A verb's or adjective's forms cost a little
less than other entries (`ばえない` gives `映えない` first). Measured on a
made-up user dictionary in CI (registered words first or second in 13 of
13 readings, no ordinary sentence's list changed, no KNB first candidate
changed); the cost is one of two for all entries rather than Mozc's per
part of speech; **used by nobody**

<a id="row-import-microsoft-ime"></a>**Import from Microsoft IME**: command
line: UTF-16 (with or without a byte order mark), Shift-JIS (Windows' code
page 932, checked against Windows in CI) and UTF-8; the header recognised;
Microsoft's part-of-speech names given Google's as Mozc maps them (two verb
types that Mozc folds into their rows are kept), the rest reported and
treated as nouns. Win: also a window that says what the file
holds before importing, with progress and a report, offered once after
installation. Mac: the same window in the settings app (辞書と学習 and the
dictionary tool), with the file chosen in the open panel. **Never tried
with a real export**

<a id="row-import-macos"></a>**Import from macOS's user dictionary**: the
file macOS writes when the user dictionary is exported (`ユーザ辞書.plist`,
or `Text Substitutions.plist` when macOS is in English): an XML property
list whose items hold the reading as `shortcut` and the word as `phrase`.
Every word becomes a noun (the file has no part of speech); items whose
reading is ASCII only (replacements for typing in English, such as `omw`)
are left out and counted; a binary property list is refused by name. In
the macOS settings app's import window, the Windows one and
`tsubame userdict import`. The file's name and how to export it are from
Apple's guide (A-user-dictionary); its shape is from excerpts on a forum
(a-km-replacements). **Nobody on the project has seen a real export**: the
tests use files written to match

Why the top tier: adding a name or a term of one's trade is among the first
things a user does with an input method, and it has to be possible without a
terminal. Microsoft IME is what most switchers come from, so their
dictionary has to come along in one step.

## 6. Learning and privacy

| Feature | Microsoft IME | Google / Mozc | macOS | tsubame today | Pri | Sources |
|---|---|---|---|---|---|---|
| Learning from the user's choices | ✅ | ✅ candidate order and phrase boundaries | ✅ | ✅ engine, per reading and spelling; measured (+3.4 points in a simulation, see [benchmarks.md](benchmarks.md#learning-from-commits)). What was shown and committed unchanged (Enter on a live conversion or on the model's rewrite) teaches nothing; where the model wrote it, it cancels the lessons it contradicts that were not the user's choices ([learning.md](learning.md#the-model)). A spelling the user replaced with a choice (from the candidates, or with F6 to F10) is not brought back by the language model; the one chosen in its place is held against the model after two choices and only comes first after one ([learning.md](learning.md#how-sure-a-lesson-is)). The frontends say which commits were chosen (protocol 12) from the code Windows and macOS share; the macOS frontend needs no change of its own. Boundaries are not learned | — | M-ime-support; Z `rewriter/user_segment_history_rewriter.cc`, `rewriter/user_boundary_history_rewriter.cc`; A-settings; R-readme, R-learning |
| Switching learning off | ✅ | ✅ three levels, one of them "use but do not add" | ❓ only private mode and reset are documented | ✅ engine, command line and the settings window (on, off, clear) | — | M-ime-support; G-help (166765); A-settings; R-windows-frontend, R-user-data |
| Clearing what was learned | ✅ 入力履歴の消去 | ✅ | ✅ "Reset" | ✅ engine, command line and the settings window: what was learned (辞書と学習) and the input history (サジェスト), each with its button | — | M-policy-eaime; G-help (166765); A-settings; R-user-data |
| Removing one learned item | ✅ Ctrl+Delete; sec.: the dictionary tool lists learned words | ✅ Ctrl+Delete on a suggestion | ❓ | ✅ [note](#row-removing-learned-item) | — | M-ime-support, m-mynavi-series; Z `data/keymap/ms-ime.tsv`; R-ipc-protocol, R-suggestions, R-user-data |
| A private mode the user can switch on | ✅ Ctrl+Shift+F10 or the menu | ✅ secret mode; also stops using the user dictionary | ✅ "Private Mode" in the input menu | ◐ [note](#row-private-mode) | P2 | M-ime-support; Z `protocol/config.proto`; G-product-page; A-private-mode; R-windows-frontend, R-user-data, R-ipc-protocol, R-suggestions |
| Private mode by itself in a private browser window | ✅ with Microsoft Edge InPrivate (announced 2020); other browsers ❓ | ❌ a detection helper exists in the source and nothing calls it | ❓ | ✅ [note](#row-private-browser-window) | — | M-insider-19564; Z `win32/tip/tip_input_mode_manager.cc`; R-windows-frontend, R-suggestions |
| Password fields | ❓ no page describes it | ✅ Windows: the password input scope forces direct input. macOS: no handling in the source | ❓ | ✅ Win: nothing is composed and nothing reaches the engine host; tested by automation on two kinds of field | — | Z `win32/tip/tip_input_mode_manager.cc`; R-windows-frontend |
| Hiding suggestions while presenting | ❓ | ✅ presentation mode | ❓ | ❌ only switching them off (the settings window, or `tsubame suggest off`) | P3 | Z `protocol/config.proto`; R-suggestions |
| What leaves the machine | optional: online candidates send what is typed; there are settings for usage and diagnostic data | product: usage statistics and crash reports if the user opts in; typed text is stated not to be sent. Mozc: nothing | ❓ nothing found that is specific to Japanese input | typed text never: the engine, the host and the text service have no network code. The updater, when the machine's answer is yes, asks this project's GitHub Releases once a day for a newer version, sending nothing that identifies the machine or the user ([updater.md](updater.md#what-it-contacts-and-what-it-sends)). The installer excludes tsubame's programs from Windows' crash reports (an application's own crash reports are the application's: [user-data.md](user-data.md#crash-reports)) | — | M-ime-support, M-learn-japanese-ime, M-policy-textinput; G-help (173713), G-product-page; Z `docs/about_branding.md`; R-readme, R-updater |

<a id="row-removing-learned-item"></a>**Removing one learned item**:
Ctrl+Delete removes a phrase from the input history. Win: the settings
window's 覚えたこと page opens three lists (the spellings learned in
conversion, marked as preferred or passed over; the words learned from
commits; the input history), each searchable and in the order of the last
used first, and deletes the selected rows after a confirmation (protocol
version 9). The command line removes a history entry only
(`tsubame suggest forget`)

<a id="row-private-mode"></a>**A private mode the user can switch on**: a
setting of the whole engine host (`private`, protocol version 5), kept in
memory only, in the settings window and on the command line (`tsubame
settings set private on`); off again when the host restarts; while it is on,
no suggestions are shown and nothing is recorded in the input history, as in
secure input; no key and not in the indicator's menu. Per connection,
"secure input" (protocol version 2) for fields that declare themselves
private

<a id="row-private-browser-window"></a>**Private mode by itself in a private
browser window**: Win: a field with the private input scope teaches nothing,
records nothing in the input history and shows no suggestions. Tested by
automation in a test window that declares the scope, never in a browser

## 7. Environments on Windows

| Feature | Microsoft IME | Google / Mozc | tsubame today | Pri | Sources |
|---|---|---|---|---|---|
| Used by a person in real applications (Notepad, browsers, Office, Electron applications, terminals) | ✅ | ✅ | ❌ **nobody has**. Automation typed into two edit controls on a Windows Server 2025 runner | **P1** | R-windows-frontend, R-windows-testing |
| 64-bit and 32-bit applications | ✅ part of Windows | ✅ two DLLs | ✅ both built and tested by automation | — | Z `win32/installer/installer_64bit.wxs`; R-windows-frontend |
| Store/UWP applications, the Start menu's search box, Settings (AppContainer) | ✅ a 2023 note fixes candidates in the taskbar search box | ✅ claims the *immersive support* category; its pipe admits "all application packages" and low-integrity callers; the installer grants those packages read access to its files | ◐ [note](#row-store-applications) | **P1** | M-insider-builds; Z `win32/base/tsf_registrar.cc`, `base/win32/win_sandbox.cc`, `win32/custom_action/custom_action.cc`; R-windows-frontend, R-ipc-security |
| Other low-integrity sandboxes | ❓ | ✅ the same pipe | ◐ [note](#row-low-integrity-sandboxes) | P2 | Z `base/win32/win_sandbox.cc`; R-ipc-security |
| Programs in strict mode: strict Control Flow Guard (no DLL built without it is loaded), strict shadow stacks that refuse DLLs not marked compatible | ❓ | ❓ | ◐ every program and DLL is built with Control Flow Guard, `/CETCOMPAT` (x86, x64) and `/DEPENDENTLOADFLAG:0x800`, checked in every CI run (TSU-100); automation typed in a 64-bit process with strict Control Flow Guard and strict shadow stacks (on the runners that have them; the others say so), and loaded the DLL in one that also refuses DLLs not marked `/CETCOMPAT` (on Windows Server 2025 such a process cannot show a window: `CoreUIComponents.dll` is not marked); no real program in strict mode tried | P2 | P-mitigation-policies; R-windows-frontend |
| Elevated (administrator) applications | ◐ notes about the UAC prompt and administrator protection; nothing general | ✅ with a setting to switch it off there | ◐ a separate elevated engine host; conversion works, the user dictionary, learning and live conversion are not available there | P3 | M-insider-22557, M-blog-2022-03; Z `base/run_level.cc`; R-windows-frontend, R-user-data |
| Lock screen and other secure desktops | ✅ lock screen and UAC dialogs since 2022 | ❌ not registered for it; the help page says it cannot be used at sign-in | ❌ deliberately | — | M-blog-2022-03; Z `win32/base/tsf_registrar.cc`; G-help (2796482); R-windows-frontend |
| Full-screen games and other programs that draw the candidates themselves (UI-less mode) | ◐ Microsoft's own answer: candidates may not appear there with the current IME; the workaround is the previous version | ✅ claims the category and implements the candidate-list interfaces | ◐ claims the category; the candidates and the suggestions are announced as candidate-list UI elements, every candidate on fixed pages, and the window stays hidden while the program draws them; the program can select, choose and leave entries (TSU-22). Checked on the CI runner with a sink that does what a game does; no real game tried yet | P2 | M-qa-uiless; Z `win32/tip/tip_ui_element_delegate.h`; R-windows-frontend |
| Console windows (conhost, Windows Terminal) | ❓ | ❓ | ❓ never tried | P2 | R-windows-testing |
| Older applications that use IMM32 | ◐ known problems; this is why the previous-version switch exists | ◐ a fallback for re-conversion in such controls | ◐ [note](#row-imm32-applications) | P2 | M-supportblog-previous-ime, M-revert-previous-ime; Z `win32/tip/tip_transitory_extension.h`; R-windows-frontend |
| Remote Desktop and RemoteApp | ◐ fixes in 2021 and 2026 | ❓ | ❓ never tried | P2 | M-remoteapp |
| ARM64 Windows | ❓ no official statement; sec.: it is the one that works there | Mozc ✅ a native DLL behind an ARM64X forwarder. Product ❓: a 2024 report says it installed and could not type; nothing newer confirmed | ❌ an ARM64 DLL is compiled and has never been loaded; there is no forwarder | P2 | m-atmarkit-arm; Z `win32/tip/build_tip_forwarder_dll.py`, `docs/build_mozc_in_windows.md`; g-arm-reports; R-windows-frontend |
| Several monitors with different scaling | ❓ | ✅ per-monitor DPI in the renderer; fixes in 2026 | ◐ the candidate window in the application's DPI awareness (made again when the thread changes it), laid out at its monitor's DPI and again when that changes while it is open, kept inside the monitor's work area; checked on the CI runner with one display whose scale is changed (the window shown after the change; Windows tells an open window nothing there); never run on two monitors | P2 | Z `renderer/win32/mozc_renderer.exe.manifest`; G-maintainer-blog (2026-10); R-windows-frontend, R-windows-testing |
| Screen readers | ◐ release notes: Narrator reads candidates | ❌ no accessibility interface found in the Windows renderer | ◐ the candidate window and the list of suggestions follow Microsoft's UI Automation convention (the two automation ids, opened, closed and selection events, the candidate as the name), with each entry's place in the whole list and Invoke to choose it; checked on the CI runner with a UI Automation client; never tried with Narrator | P2 | M-insider-builds; Z `renderer/win32/`; P-ime-requirements; R-windows-frontend, R-windows-testing |
| Dark mode | ✅ since 2021 | ❌ on Windows | ✅ the candidate window and the list of suggestions follow the user's choice for applications, also while open; the mode button's menu is Windows' own and stays light unless the application made its menus dark ([note](#row-dark-mode)) | P3 | M-blog-2021-input, M-insider-22557; Z `renderer/`; R-windows-frontend |
| High-contrast themes | ❓ | ❓ | ✅ the candidate window in the scheme's system colours only; no colours in the composition; the menu is Windows' own. Checked on the CI runner with Windows' default scheme, from the screen's pixels, on a window opened after the switch (switching there ended the composition); the other schemes, and a window that stays open, by a person | P3 | R-windows-frontend, R-windows-testing |

<a id="row-store-applications"></a>**Store/UWP applications, the Start
menu's search box, Settings (AppContainer)**: claims *immersive support*;
the user's host serves sandboxed processes through a second pipe:
conversions with the user dictionary and lessons, reconversion, the user's
key table and kana input, but their commits teach nothing and they cannot
list or edit the user's data or change a setting (Mozc learns from them).
What the host tells them is the candidates' texts in their order, as the
user sees them, without the costs and the word-by-word detail an ordinary
connection gets, which would set the user's words and lessons apart (the
owner's decision of 2026-12-12; an application can still find the user's
words by asking about readings, as with the other two). No
suggestions there: the list would show the input history. **Gap against the
requirement of the same conversions: the language model does not check
conversions there**, as it does everywhere else. Its inference process runs
in an AppContainer of its own since TSU-31; before sandboxed connections may
use it they need one of their own, not shared with ordinary applications
(ipc-security.md, "No other process, yet"). Live conversion is off there
whatever the setting says. Automation typed through it in an AppContainer of
its own on the CI runner; **nobody has tried a real Store application, the
Start menu or Settings**, and where the candidate window appears there is
unknown

<a id="row-low-integrity-sandboxes"></a>**Other low-integrity sandboxes**:
the same second pipe, under the same rules; automation typed through it at
low integrity on the CI runner, nobody in a real sandboxed program

<a id="row-dark-mode"></a>**Dark mode**: the candidate window is drawn
in Windows 11's dark colours (the settings program's, shared) when the
user has chosen dark for applications; it changes while open when the
Settings app switches, which automation checks on the runner from the
screen's pixels. Where a sandbox cannot read that choice the window is
light. Windows has no documented dark look for a program's popup menus,
so the menu of the mode button follows the application

<a id="row-imm32-applications"></a>**Older applications that use IMM32**: a
plain edit control works through the compatibility layer in the automated
test; taking a commit back and re-conversion do nothing there

Why the top tier: the first row is not a feature but the state of the
evidence, and everything else in the Windows column rests on it. The Start
menu's search box is where many people type the first Japanese of the day.

## 8. Environments on macOS

tsubame's macOS input method is work in progress (TSU-8,
[macos-frontend.md](macos-frontend.md)) and no person has used it. On
GitHub's macOS 15 and 26 runners, CI installs it, enables it and types into
TextEdit, Terminal, Safari and Google Chrome through it: typing,
converting with Space and committing with Return work there, and its own
candidate window opens under the phrase. No Electron application has
been tried.
It runs in App Sandbox and reaches the engine host, a launchd agent in
each user's session, through a Mach service, whose two ends check each
other's code signature. The host runs the neural lane there as on
Windows, in an inference process that confines itself with macOS's
pure-computation sandbox. These jobs run every night and on demand,
not on pull requests. This table records what the input method is measured against.

| Feature | macOS built-in | Google / Mozc on macOS | Notes for tsubame | Sources |
|---|---|---|---|---|
| An input method at all | ✅ | ✅ an InputMethodKit application, with the converter and the candidate window as separate processes started by launchd | ◐ typing, converting, choosing in the candidate window and committing work on CI's runners, in TextEdit, Terminal, Safari and Google Chrome (typed by a program, read back through the Accessibility API); no Electron application tried, though Chrome shares their text input; no person has used it. **P1 for anyone on a Mac** | Z `mac/`, `mac/installer/LaunchAgents/`; R-readme, R-macos-frontend |
| Live conversion | ✅ | ❌ | the engine host runs the display policy and the protocol carries it (version 7), on unless a setting switches it off; the Windows frontend uses it; a macOS frontend would too. **Not in Windows' sandboxed applications**: refused to sandboxed connections until its timer and pushes are charged to their time budget ([ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection)) | A-live-conversion; R-readme, R-live-conversion |
| 英数 and かな keys; pressing one twice re-converts what was just typed | ✅ | ✅ | ◐ the keys switch Japanese input off and on (tested in the core); pressing one twice does nothing more | A-character-type; Z `mac/mozc_imk_input_controller.mm` |
| Input modes in the menu bar | ✅ | ✅ five modes | ✅ five modes with Apple's mode ids, names in Japanese and English, icons; switching from the menu and showing a mode changed by a key (the menu's names seen on CI; the rest tested in the core) | A-input-modes; Z `mac/Info.plist` |
| An input source per document | ✅ | ❓ |  | A-mac-user-guide |
| Windows-style keys for people who use both systems | ✅ one switch | ✅ keymap presets | ✅ key presets: ことえり's keys by default, Microsoft IME's or ATOK's on the settings app's キー操作 page or with `tsubame keys preset` | A-settings; Z `data/keymap/` |
| A settings screen | ✅ in System Settings | ✅ the same dialog as on Windows, from the input menu | ◐ [note](#row-mac-settings) | A-settings; Z `gui/config_dialog/`; R-macos-frontend |
| Apple silicon | ❓ not stated | Mozc ✅ universal build. Product: the help page still says it runs under Rosetta; press reports from February 2026 say it is native now | the host builds and runs on Apple silicon in CI; decided: Apple silicon only for the beta ([macos-frontend.md](macos-frontend.md#decisions)) | Z `docs/build_mozc_in_osx.md`; G-help (166752); g-arm-reports |
| Supported versions | — | Mozc: macOS 12 and later. Product help: 11 and later | macOS 26 is the last release for Intel Macs; decided: macOS 15 and later ([macos-frontend.md](macos-frontend.md#decisions)) | Z `docs/build_mozc_in_osx.md`; G-help (166752); Q-macos-26-4 |
| Password fields | ❓ | ❓ no handling in the source | while macOS has secure input on (a password field, or an application's secure keyboard entry, such as a terminal at a password prompt), macOS itself selects an ASCII input source, and does not select tsubame again when it goes off (seen on CI on both macOS versions), so the keys do not reach tsubame. If tsubame is selected again while it is on, it asks for every key, composes nothing and sends nothing to the host: the keys go to the application as typed, as in a Windows password field. Tested on CI with a window that has secure input on when it opens and one that turns it on in the middle of a composition; not tried in a real password field | Z `mac/` |
| Applications in App Sandbox (Safari, Mail, Notes, TextEdit, applications from the App Store) | ❓ | ❓ | learning and suggestions as in any other application. **This differs from Windows**, where a program in an AppContainer gets no suggestions and teaches nothing, because there the text service runs inside the program. On macOS the input method is a process of its own: keys an application makes itself did not reach it on CI in any of the four ways tried (CI fails if they ever do; code that messages the input method's connection in its own process directly cannot be ruled out by such a test), the other known ways to make keys need a permission that already reads every key, and the Windows rule would take learning away from most everyday typing (the owner's decision after the security review of 2026-12-16, M2; [macos-frontend.md](macos-frontend.md#applications-in-app-sandbox)). Seen by automation only | R-macos-frontend |
| VoiceOver, dark mode of the candidate window | ❓ | ❓ none found in the renderer | ◐ tsubame's own window: the system's colours (light and dark), a list labelled for VoiceOver, the selected candidate announced. Not tried with either | Z `renderer/mac/` |
| User dictionary on all devices | ✅ iCloud | ❌ | deliberately not | A-user-dictionary |

<a id="row-mac-settings"></a>**A settings screen on macOS**: the settings
app, 「tsubame の設定」, in App Sandbox inside the input method's bundle
([macos-frontend.md](macos-frontend.md#the-settings-app)), with the Windows
program's pages that apply and their texts: romaji or kana input; the key
preset; live conversion (on and off, the preset, what Enter does);
suggestions (on and off, how many, from which character, the sources) and
the size of the input history; the user dictionary (adding a word, and the
dictionary tool: searching, changing and deleting words) and learning on
and off; importing a dictionary file (macOS's own user dictionary,
Microsoft IME's and Google's export) from the file chosen in the open
panel; how much was learned, the lists of it with forgetting, and where
the data is kept; what keeps the data safe; the language model's state;
the version, and how to install a new one. It opens from 設定を開く…
in the input menu. Seen by automation only: CI opens and photographs
every page and those windows on its runners, and opens the app from the
input menu.
Nobody has chosen a file in the import window's open panel yet: CI tests
the import through the app's core and a host, and only opens the panel.
Not yet: exporting the
dictionary; the romaji table and the user's own key table; private mode, and clearing the input history and
what was learned (TSU-89, after the beta); opening the data folder;
looking for updates (tsubame on macOS makes no connection: a new version
is installed by hand)

### What the macOS beta lacks next to the Windows beta

The epic's contract asks for what the Windows beta offers on macOS as
well. This list compares the macOS package (the input method, its
settings app, the engine host and the inference program,
[macos-installer.md](macos-installer.md)) with the Windows MSI. It was
made on 2026-12-16 by an AI reading the code and the documents (TSU-85);
nobody has checked it on a Mac. On 2026-12-17 TSU-84 (also an AI) took
out what the settings app ([above](#row-mac-settings)) has, and shortened
the rest to what is still missing. The list is kept here only: the README and the
official site say which features only the Windows version has, and list
no gaps (the owner's decision, 2026-12-17).

| Gap on macOS | What the Windows beta has | Where it stands |
|---|---|---|
| No command-line tool in the package | `tools\tsubame.exe` | the package holds the input method, its settings app, the engine host and the inference program |
| No import offer at first use, and no key or menu item that adds a word | the offer, Ctrl+F7 and the indicator's menu | the settings app adds, changes, deletes and imports words (macOS's own user dictionary included); the input menu's only item of its own is 設定を開く…, and F7 converts to katakana ([`keys.rs`](../crates/tsubame-imk/src/keys.rs)) |
| What was learned cannot be cleared all at once | clearing | TSU-89, after the beta; the settings app switches learning off and on, and 覚えたこと's lists forget single entries |
| Unsure phrases have no dashed underline (TSU-77), and phrases the model changed have no mark (TSU-86) | both | the host sends the unsure style; the input method draws it as ordinary converted text ([`Session.swift`](../crates/tsubame-imk/swift/Session.swift)); it does not draw the model's mark either ([section 2](#2-conversion-and-editing)) |
| No macOS test types with live conversion on | on by default, checked by automation | the settings app's 入力 page changes its settings, and the host applies them as on Windows; the input method's tests switch it off |
| The input history cannot be cleared all at once | clearing | TSU-89, after the beta; the settings app's サジェスト page has the suggestions' settings, its 入力履歴 list deletes single entries, and suggestions are shown in the candidate window (checked on CI) |
| No key switches to kana input, and kana input has been tried in unit tests only | Alt+ImeOn | the settings app's 全般 page switches it on; the keys are translated for JIS and US keyboards |
| No private mode | a switch, and the fields a program marks private | macOS has no such field mark that tsubame reads; secure input (password fields) is handled ([above](#8-environments-on-macos)) |
| No automatic updates | the updater | decided: none in the first beta ([updater.md](updater.md#macos)); a newer package installs over the older one and keeps the user's data ([macos-installer.md](macos-installer.md)) |
| No script that collects what a bug report needs | `diagnose.ps1` | `tsubame-host status` shows the host's state |
| Reconversion and the special conversions (dates, symbols, numbers) have not been tried in an application on macOS | built for Windows, checked by automation | wired to Control+Shift+R; the special conversions are the engine's |

## 9. Distribution and operations

| Feature | Microsoft IME | Google / Mozc | macOS built-in | tsubame today | Pri | Sources |
|---|---|---|---|---|---|---|
| An installer an ordinary person can run | part of Windows | Product ✅ an MSI on Windows, a package on macOS. Mozc: source only; installers are short-lived CI artifacts | part of macOS | ◐ an MSI package (per machine, silent if asked), built and tested by automation for every change, with pages in Japanese and English (terms of use with the question about automatic updates, progress, a last page that says what happened); unsigned; the first release, v0.1.0, on 2026-12-14. The zip file and PowerShell scripts remain for development. On macOS, an installer package (per machine, into `/Library`, with pages in Japanese and English that end with logging out and in and adding tsubame in System Settings) and an uninstaller package, both built and installed by automation every night; not released yet. The script for testers remains for development | **P1** | M-ime-support; Z `win32/installer/`, `mac/installer/`, `docs/build_mozc_in_windows.md`; R-installer, R-macos-installer, R-windows-testing |
| Signed code | signed by Microsoft | ❓ not confirmed for Windows; the macOS build has signing and hardened-runtime steps | signed by Apple | ❌ unsigned: not loaded where Smart App Control is on, warnings elsewhere. On macOS, a release's bundle is built by CI for the owner's team and left unsigned; the owner signs it with a Developer ID, packages, notarizes and staples it on their own Mac with a script from the repository, which first checks the files' provenance; not released yet. CI's packages for testers are development builds signed ad hoc, with a provenance attestation from the nightly run | **P1** | Z `mac/tweak_installer_files.py`; P-smart-app-control; R-windows-testing |
| Appears in the user's keyboards after installing; can be made the default | default for Japanese | ✅ enables its profile; a first-run dialog offers to make it the default | — | ◐ the installer enables it for the user who installs it (`InstallLayoutOrTip`); other users add it in Settings; nothing offers to make it the default | P2 | Z `win32/custom_action/custom_action.cc`, `gui/post_install_dialog/`; R-installer, R-windows-frontend, R-windows-testing |
| Brings the previous input method's dictionary along at first run | — | ✅ Microsoft IME's user dictionary | — | ◐ [note](#row-previous-dictionary) | **P1** | G-help (166752); R-windows-frontend, R-user-data |
| Updates | Windows Update | Product ✅ automatic (Google's updater on both systems). Mozc ❌ | ❓ with macOS, not stated | ◐ a program of its own, installed by the MSI: if the machine's answer is yes, once a day (or *Check now* on the settings window's 更新 page) it asks this project's GitHub Releases for a signed update manifest and installs a newer release with no window, dictionary and model included; nothing identifying is sent. Releases offer updates since v0.1.0 (2026-12-14), with a signed update manifest; while the installers are not code-signed it checks the manifest's signature and the installer's size and SHA-256, not an Authenticode signature. Programs that were open keep the earlier text service until they are restarted: the 更新 page names them (asked of Restart Manager, this user's programs in this session only, nothing kept), and in versions after v0.3.0 the first list such a program shows says so in two lines, which Narrator reads (TSU-96); Windows only, since on macOS the input method is a process of its own. No Group Policy template yet (the policy value works). On macOS none in the first beta: a newer package is installed by hand ([updater.md](updater.md#macos)) | P2 | M-supportblog-new-ime; Z `docs/about_branding.md`; R-updater, R-windows-testing |
| Uninstalling | — | ✅ | — | ✅ in Settings > Apps (the MSI), tested by automation; running programs keep the DLL until they exit, and it is deleted when Windows next starts | P2 | Z `win32/installer/installer_64bit.wxs`; R-installer, R-windows-testing |
| A settings screen | ✅ four pages in Windows Settings | ✅ a dialog with six tabs | ✅ in System Settings | ◐ [note](#row-settings-screen) | **P1** | M-ime-support, m-atmarkit-settings; Z `gui/config_dialog/`; A-settings; R-windows-frontend |
| Management by an organisation | ✅ Group Policy (about ten policies that apply to the Japanese IME) and MDM | ❓ no policy templates found; an ordinary MSI | ❓ no documented keys | ❌ | P2 | M-policy-eaime, M-policy-textinput; Z `win32/installer/`; A-developer-docs |
| Stated supported systems | supported versions of Windows | Product help: Windows 10 and later on 64-bit x86; macOS 11 and later. Mozc's installer wants Windows 10 1809 or later | — | ◐ the README and the official site state Windows 11 on 64-bit x86 (x64); Windows 10 is untested and ARM64 not supported (neither is said there since TSU-74); has run on Windows Server 2025 runners and on one person's machine. For the Mac they state Apple silicon and macOS 15 or later, which the package enforces (`hostArchitectures`, `allowed-os-versions`); CI runs the package on macOS 15 and 26, a release's signed one included (`macos-try`, [release.md](release.md#the-jobs)) | P2 | M-ime-support; G-help (166752); Z `win32/installer/installer_64bit.wxs`; R-readme, R-windows-frontend |
| Help and settings in Japanese | ✅ | ✅ | ✅ | ◐ [note](#row-japanese-interface) | P2 | M-ime-support; G-help; A-settings; R-windows-frontend |

<a id="row-previous-dictionary"></a>**Brings the previous input method's
dictionary along at first run**: offers the import window once, when tsubame
is first used in an ordinary program and the user dictionary is empty; the
user exports the old dictionary to a file first (Microsoft IME's dictionary
is not read directly). The offer from the text service is not exercised by
CI

<a id="row-settings-screen"></a>**A settings screen**: a window of its own
(Windows' own controls, drawn in the look of Windows 11's Settings: a list
of pages, cards with switches and drop-down lists; per-monitor DPI, light,
dark and high contrast, accessible names), from the indicator's menu and the
Start menu, with nine pages: romaji
or kana input and the romaji table, private mode; the key preset and the
user's own key table; live conversion (on and off, the preset, what Enter
does); suggestions (on and off, how many, from which character, the
sources, clearing the input history); learning and the user dictionary;
the lists of what was learned, and where the data is kept; what keeps the
data safe, as it stands now; the language model's state and how to get the
model; updates. The tables are read from
and written to files, with a description of a file before it is used; there
is no editor for single rules or keys. A live conversion policy in full
(`live.policy`) stays on the command line. Fewer settings than Google's six
tabs (no punctuation style, no per-mode switches). On macOS: [the
settings app](#row-mac-settings)

<a id="row-japanese-interface"></a>**Help and settings in Japanese**: the
settings program and the indicator's menu are in Japanese (all their text in
one file, ready for a second language); the documentation is in English

Why the top tier: nobody outside the project can try tsubame until there is
an installer that Windows will let run, and every option in the tables above
needs a settings screen to live in.

## Platform rules for third-party input methods

What Microsoft and Apple require or recommend of an input method that is
distributed to the public, with the date of each source. **Both vendors'
documentation for input-method authors is old.** Microsoft's two
requirement pages carry a 2026 date and Windows 8 content (they describe the
Windows 8 search pane and an installer tool of that era); the old Windows 8
guideline addresses now redirect to them, and nothing newer for Windows 10
or 11 was found. Apple's InputMethodKit pages are an API reference without a
guide; the sample code and notes about packaging date from 2005 to 2008.

### Windows

| Rule | Kind | Where tsubame stands | Source (date) |
|---|---|---|---|
| Use the Text Services Framework. Input methods built on IMM32 are blocked. | required | ✅ | P-ime-requirements (2026-10-02) |
| "Must be digitally signed"; an input method that does not meet the requirements "is blocked from running". The TSF documentation says providers "should" sign. | required | ❌ unsigned. The unsigned build does load in ordinary and elevated processes on the CI runner, so the block is not universal; where it applies was not established | P-imes (2026-10-02), P-tip-registration (2025-03-11); R-windows-frontend |
| Windows Defender removes input methods it judges malicious; trying to get around AppContainer rules can get an input method treated as malware. | stated behaviour | tsubame's way out of AppContainers is a pipe whose access list names application packages, as Mozc's is; nothing is circumvented, but whether Defender agrees is not known | P-ime-requirements, P-imes |
| Categories to register: keyboard; display attribute provider (if it supplies attributes); *immersive support* (Store applications); *systray support* (otherwise the taskbar shows the language abbreviation instead of the input method's icon); *UI element enabled* (UI-less mode); *secure mode* (secure desktop); *COM-less*; *input mode compartment*. | each declares a capability | registers all but secure mode: keyboard, display attribute provider, COM-less, input mode compartment, systray support, immersive support, and UI element enabled since TSU-22. Mozc registers all but secure mode; Microsoft's sample registers all eight | P-ime-requirements, P-third-party-imes (2025-03-13), P-category-values (2025-07-02), P-sampleime; Z `win32/base/tsf_registrar.cc`; R-source `tsubame-tsf/src/register.rs` |
| Without *immersive support*, Windows 8 did not run the input method in Store applications. Whether Windows 11 still behaves so, and what the user gets instead, is ❓. | stated for Windows 8 | claimed since TSU-15 | P-third-party-imes |
| Inside an AppContainer the input method has the application's restrictions. Dictionaries belong under Program Files or Windows, which containers can read. For sharing data between applications the page offers only "use a web service". | required | files are under Program Files ✅ (the installer checks the DLLs' access list). The engine host is reached from a container through a pipe that admits application packages, Mozc's shipped practice; Microsoft's page neither describes nor forbids that | P-ime-requirements; Z `base/win32/win_sandbox.cc`; R-ipc-security |
| Show the mode through the input indicator: a mode icon passed with `GUID_LBI_INPUTMODE`, a branding icon; icons black and white, six sizes. | required to have an icon | ◐ both: the mode icon (the mode's glyph, white with a dark outline, drawn at the size asked for) and the branding icon, a resource of the DLL in the six sizes and 64 and 256 pixels; the branding icon is the swallow in colour, not black and white (the owner's choice) | P-ime-requirements, P-langbariteminfo (2024-02-22); R-windows-frontend |
| The candidate window must be an *owned* window (owner from `ITfContextView::GetWnd`), must announce itself with `EVENT_OBJECT_IME_SHOW`/`HIDE`/`CHANGE`, must not sit under the touch keyboard, and must not declare a DPI awareness of its own. | required | ◐ owned by the top-level window of `GetWnd` (else of the window with the keyboard) while on screen, if it is of the same thread; the three events; no DPI awareness of its own (TSU-22). ❌ the touch keyboard is not avoided | P-ime-requirements; R-windows-frontend, R-source `tsubame-tsf/src/window.rs` |
| Candidate lists "must" expose a UI Automation convention (fixed automation ids for conversion and prediction lists, menu-opened and selection events, candidate text as the name). | required | ✅ followed (TSU-22), checked with a UI Automation client on the CI runner; Narrator itself by a person | P-ime-requirements; R-windows-frontend, R-source `tsubame-tsf/src/access.rs` |
| UI-less mode (games, full-screen programs): implement `ITfTextInputProcessorEx` and show UI through `ITfUIElementMgr`. | required to work there | ✅ both: every list goes through `ITfUIElementMgr` before it is shown, and the first update after a "no" carries every flag, as the page asks (TSU-22) | P-uiless (2025-03-11); R-source `tsubame-tsf/src/elements.rs`, `tsubame-tsf/src/service.rs` |
| Register with `ITfInputProcessorProfileMgr::RegisterProfile`, not by writing the registry. To be usable at once, enable it for the user with `InstallLayoutOrTip`. Do not set the default keyboard through the registry. | required / recommended | ✅ registers through the API; the installer enables tsubame for the installing user with `InstallLayoutOrTip` (the development script `install.ps1` still uses a PowerShell command) | P-ime-requirements, P-installlayoutortip (2022-03-18); R-source `register.rs`, `packaging/windows/setup`; R-installer |
| Install both the 64-bit and the 32-bit text service; do not install into `%WINDIR%\IME`. | required | ✅ | P-64-bit (2025-03-11, content from the Vista era); R-windows-frontend |
| Packaging: an MSIX package may not contain modules that are loaded into processes outside the package; the access list of a package's folder keeps its DLLs from loading anywhere else, and packaged COM does not serve components found through the registry. No Microsoft page says so about input methods specifically. The Microsoft Store also accepts EXE and MSI installers. | general rule; for tsubame, verified on the CI runner | ✅ not an MSIX package: the experiment found that no process outside the package could load the text service, and nothing registered it | P-msix (2025-06-10), P-com4 (2026-06-17), P-distribution-path (2026-10-07); R-msix |
| Smart App Control: in enforcement mode, code runs only if Microsoft's service recognises it or it is signed with a certificate from the Trusted Root Program; unknown unsigned code is blocked. | stated behaviour | ❌ tsubame does not load there | P-smart-app-control (2026-10-06) |
| SmartScreen reputation is earned per signing identity and per file; unsigned files start again with every release. An EV certificate no longer gives reputation at once (changed in 2024). | stated behaviour | no identity yet | P-smartscreen (2026-08-17, 2026-08-24) |
| Microsoft's signing service (Artifact Signing, formerly Trusted Signing): public-trust certificates for organisations in a list of countries that includes Japan; "individual developers must be located in the United States or Canada". | eligibility | decided by the owner (2026-12-12): the organisation, through this service; being set up ([release.md](release.md#signing)). An organisation in Japan qualifies, an individual in Japan does not | P-artifact-signing (2026-11-20) |
| Some processes load only Microsoft-signed (optionally Store-signed) code. A third-party text service cannot be loaded there. Which shipped applications do this, and what the user then gets, is ❓. | stated mitigation | not looked at | P-signature-policy (2024-02-22, 2026-12-05) |
| A process can be started with strict Control Flow Guard ("If an attempt is made to load an EXE/DLL that does not enable CFG, the load will fail") and with shadow stacks that block DLLs not marked `/CETCOMPAT`. | stated mitigation | ✅ built for both since TSU-100, checked on the CI runner (R-windows-frontend, "Hardening"); typing with strict shadow stacks, loading where unmarked DLLs are blocked (a window cannot be shown under that block on Windows Server 2025) | P-mitigation-policies (2025-07-01) |
| ARM64: an ARM64 process loads only ARM64 code, and x64 and ARM64 processes share one registry view, so one registered path must serve both: an ARM64X binary or an ARM64X forwarder to two DLLs. | hard constraint | ❌ as described in [windows-frontend.md](windows-frontend.md); Mozc uses the forwarder | P-arm64x (2025-11-07, 2026-03-25); Z `win32/tip/build_tip_forwarder_dll.py`; R-windows-frontend |
| Windows versions receiving updates on 2026-12-09: Windows 11 26H2, 26H1 (new devices only), 25H2; 24H2 for Enterprise and Education only; 23H2 has ended. Windows 10 ended on 2025-10-14, with paid or enrolled extended updates until 2027-10-12 for consumers and up to three years for organisations. | lifecycle | no supported versions stated | P-windows-releases (2026-12-09, 2026-11-12) |
| Consoles and Remote Desktop | — | no guidance for input-method authors was found | — |
| Dark mode and high contrast | — | no stated requirement was found; the only visual rules are about icons and scaling ("designed in a Windows style"). tsubame's candidate window follows both | P-ime-requirements |

### macOS

| Rule | Kind | Source (date) |
|---|---|---|
| An input method is a background application built on InputMethodKit, described by keys in its `Info.plist` (connection name, controller class, icon, character repertoire, input modes). | required by the framework | Q-inputmethodkit (undated reference; framework from Mac OS X 10.5), Q-tn2128 (2005, archived) |
| It is installed in `/Library/Input Methods` (all users) or `~/Library/Input Methods` (one user) and can be registered with `TISRegisterInputSource`. Apple states this only in an SDK header from 2006–2008; no current guide was found. | stated in a header | Q-textinputsources |
| Logging out and in after installing: common practice among third-party input methods (Mozc's installer logs the user out at the end); Apple does not state it. | observed practice | Q-open-source-imes; G-maintainer-blog (2026-10) |
| Software distributed outside the Mac App Store must be signed with a Developer ID, use the hardened runtime and be notarized (since macOS 10.15). Since macOS 15, software that is not cannot be opened with a Control-click; the user has to go through System Settings. | required | Q-notarizing (undated), Q-sequoia-protection (2024-08-06) |
| An installer package is signed with a Developer ID Installer certificate, notarized, and the ticket stapled to it. | required / recommended | Q-notarization-workflow (undated) |
| The Mac App Store is not an option: Apple's developer support has said so for input methods (2020, repeated in April 2026). Its rules require sandboxing and forbid installing into shared locations. The keyboard-extension rules in the App Review Guidelines are for iOS. | Apple's answer | Q-app-review (2026-10-16), Q-forum-134115 |
| Sandboxing is therefore not required. A sandboxed InputMethodKit application is possible with an exception entitlement for registering its connection name; one open-source input method does it that way, another ships unsandboxed. | observed practice | Q-sandbox-exceptions (2017, archived), Q-open-source-imes |
| Build universal binaries. macOS 26 is the last release for Intel Macs; macOS 27 runs on Apple silicon only. The current Xcode builds for macOS 12 and later. Apple publishes no support lifecycle. | recommended; facts | Q-macos-26-4 (undated) |
| Enabling an input method that does not come with macOS asks the user, in System Settings, whether to allow the program that enabled it ("The developer of the input source will be able to access anything you type with this input source"). The input method itself needed no privacy permission (Input Monitoring, Accessibility) to receive keys. What happens to it in password fields is ❓: no Apple page says. | observed on CI's runners (macOS 15 and 26); no Apple page found | R-macos-frontend (2026-12-16) |

For tsubame the consequences are: a signing identity is needed on both
systems before anything can be distributed; on macOS the engine host is a
launchd agent of the user, and the input method, which runs in App
Sandbox, reaches it through the agent's Mach service
([macos-frontend.md](macos-frontend.md)); an installer that enables the
input method makes macOS ask the user first, so the testing guide has the
user add it in System Settings ([macos-testing.md](macos-testing.md));
and the Windows candidate window follows the rules above (TSU-22) except
one: it does not yet keep out from under the touch keyboard.

## What tsubame has that the others do not

Stated only as far as this repository's own measurements go. **None of the
other input methods was measured**, so nothing here is a comparison of
speed or accuracy; it is a list of properties.

* **A conversion path measured in microseconds.** On a GitHub-hosted Linux
  runner the dictionary lane took 51.7 µs at the 95th percentile for a full
  conversion of up to 30 kana and 4.2 µs for one more keystroke; through
  the engine host a keystroke took 36.1 µs. Inside the Windows text service,
  a consumed key took 1.0 to 3.7 ms on average from the call to its return
  on the Windows runner, which is not the time until the screen changes.
  ([benchmarks.md](benchmarks.md#latency), [windows-frontend.md](windows-frontend.md#what-has-been-verified).)
  What the other input methods take per key is not known here.
* **A local neural model that checks the conversion**, with the effect
  measured on text that was not used for tuning: 54.0% → 86.5% on
  AJIMEE-Bench (200 items) and 49.9% → 61.1% on the held-out half of the
  larger set ([benchmarks.md](benchmarks.md#accuracy-with-the-neural-lane)). The
  limits matter as much as the numbers: this runs **in the command-line
  tool only**. The engine host has a stand-in where the model will go, so
  an installed tsubame converts with the dictionary lane alone. No such
  feature was found in Microsoft IME, in Google Japanese Input or in macOS's
  input method; Microsoft offers a separate product, Copilot Keyboard (M-copilot-keyboard),
  which was not examined.
* **Nothing leaves the machine, by construction.** There is no network code
  in any tsubame program but the updater, which only asks this project's
  GitHub Releases for a newer version, and the dependency list is four packages. Microsoft IME can send what is typed to an online service if
  the user switches that on (M-ime-support); Google Japanese Input can send usage
  statistics and crash reports if the user opts in, and states that typed
  text is not sent (G-help, G-product-page). The price of tsubame's position is in the
  tables: no online candidates, no dictionary updates, no sync, and an
  updater would have to be a separate program.
* **Nothing typed is logged, and the user's data is plain text** in one
  directory that only the user can read, in a documented format, with
  commands to switch learning off and to clear it
  ([user-data.md](user-data.md)).
* **An input method that fails towards "not there".** The text service
  creates no thread in other programs, bounds every wait, contains its own
  failures, and keeps the engine in a separate process
  ([windows-frontend.md](windows-frontend.md#being-a-guest-in-every-process)).
  Mozc also keeps its converter in another process, so this is a matter of
  degree, and tsubame's version has only been exercised by automation.
* **Elevated applications do not share an engine with ordinary ones**
  ([ipc-security.md](ipc-security.md)). Mozc works in elevated applications
  by default, with a setting to switch it off; whether they share a
  converter process with ordinary applications was not checked.
* **Learning is taken back when a commit is undone** in the engine
  (`UNDO_COMMIT`); Mozc does the same on Ctrl+Backspace. The Windows
  frontend sends it for Ctrl+Backspace, Ctrl+Z and Backspace right after a
  commit.

## What to build next

Ranked by how much each item stands between a Microsoft IME or Google
Japanese Input user and switching, and by what has to exist first. Items
marked *decision* need a choice by the owner before work can start.
(State on 2026-12-10: [the mode indicator](#next-mode-indicator),
[editing inside the composition](#next-editing-composition) and
[the neural lane](#next-neural-lane) are in progress or scheduled,
[re-conversion](#next-reconversion) is built and waits for review, and
[Store applications](#next-store-applications) is built except the
candidate window and has not been tried on a real machine.)

1. <a id="next-person-tries-windows"></a>**A person uses the Windows build in real applications** and works
   through the list in [windows-testing.md](windows-testing.md). Everything
   known about the frontend comes from automation. *Depends on:* a
   Windows 11 machine or virtual machine.

1. <a id="next-mode-indicator"></a>**Mode indicator and mode memory.** An icon in the taskbar's input
   indicator with a menu; stop forcing Japanese input on activation;
   register the mode keys as preserved keys. *Depends on:* the *systray
   support* category and icons; nothing in the engine.

1. <a id="next-widths-latin"></a>**Character widths and Latin text.** Full-width punctuation, digits and
   space by default, with the other width on Shift+Space; F8, F9, F10 and
   their Ctrl equivalents; Shift to type Latin words inside a composition.
   *Depends on:* the frontend state machine and the kana module.

1. <a id="next-editing-composition"></a>**Editing inside the composition, on protocol version 2.** Cursor
   movement, Delete and insertion; phrase resizing with Shift+← →; real
   phrases and their candidates from the engine instead of the frontend's
   guesses; Ctrl+Backspace; the secure-input flag. *Depends on:* the
   thread-free client learning version 2.

1. <a id="next-neural-lane"></a>**The neural lane in front of the user.** The engine host runs it (the
   model in a process of its own, results pushed as updates), and the
   Windows frontend takes an update for a conversion the user has not
   touched, and shows what the display policy decides while typing when
   live conversion is on (by default since TSU-51;
   [live-conversion.md](live-conversion.md)). What is missing before the
   installed product has the accuracy this project reports: people typing
   with it, and the model on the machine. *Depends on:* the first release, whose package carries the
   74 MB model ([release.md](release.md)); until then a script the user
   runs.

1. <a id="next-suggestions"></a>**Suggestions while typing: what is left.** The list is built: from
   the input history, the user dictionary and the system dictionary,
   picked with Tab, forgotten with Ctrl+Delete. It has been seen by
   automation only ([suggestions.md](suggestions.md)). What remains:
   * a person types with it ([a person uses the Windows build](#next-person-tries-windows));
   * the list grows to nine when it is entered, as Microsoft IME
     reportedly does;
   * an × button on an entry;
   * dates and times as suggestions, from the rewriting stage of
     [candidate rewriting](#next-candidate-rewriting);
   * continuations from the neural model.

   *Depends on:* [a person using the build](#next-person-tries-windows) for the first;
   the rest are small.

1. <a id="next-reconversion"></a>**Re-conversion of committed text** (変換 key, Windows key + /). Built
   in the engine, protocol version 4 and the Windows frontend
   ([reconversion.md](reconversion.md)). What remains: a person trying it
   (Windows key + /, Office, browsers), and comparing what the three input
   methods do to formatting and undo
   ([windows-testing.md](windows-testing.md#formatting-after-a-reconversion));
   programs that use the older
   interface, which need its reconversion request sent to them as Mozc
   does; candidates for applications that draw their own
   (`GetReconversion`); macOS, with the frontend
   ([macOS frontend](#next-macos)).

1. <a id="next-candidate-rewriting"></a>**Candidate rewriting: numbers, dates, symbols, emoji, postal codes.**
   Built in the engine ([special-conversions.md](special-conversions.md)).
   What remains: a person looking at these lists in an application; a way
   for a newer edition of the postal codes to reach an installed tsubame
   (the default dictionary carries them since the owner decided so, and
   Japan Post changes them every month; this is one case of the question of
   how any dictionary or model update reaches users); notes beside
   candidates; the rows of §4 that are still ❌.

1. <a id="next-settings-windows"></a>**Settings screen and dictionary windows.** Built, with Windows' own controls drawn in the look of Windows 11's Settings, and
   so far opened only by automation: the settings (every setting tsubame
   has but a live conversion policy in full: romaji or kana input, the
   romaji table and the user's key table read from files, the key preset,
   live conversion, suggestions, learning, private mode, the user
   dictionary, the language model's state), word registration (the
   indicator's menu, Ctrl+F7), the dictionary tool, the import window,
   offered once after installation. What is left: a person using them; the
   modes and private mode in the indicator's menu and a key for private
   mode; editors for single rules of the tables
   ([kana input and the romaji table](#next-kana-romaji)); the settings
   other work adds, as pages of the same window. The toolkit was decided
   (TSU-53: no new dependency, the controls drawn by the program; the
   options and their figures in
   [windows-frontend.md](windows-frontend.md#choosing-the-look-tsu-53)).

1. <a id="next-installer-signing"></a>**Installer and signing.** A signed installer that registers the text
    service through the documented calls and enables it for the user; then
    an update mechanism as a separate program. TSU-21: the MSI package
    ([installer.md](installer.md)), the release workflow with signing
    designed in and switched off ([release.md](release.md)), the updater
    ([updater.md](updater.md), built in TSU-65). Decided by the owner (2026-12-11
    and 12): signing with Microsoft's service under the organisation's
    name; automatic updates by a program of their own, asked at first
    start (later moved to the installer's first page, TSU-61). *Depends on:* the owner's signing account
    ([release.md](release.md#signing) lists the steps).

1. <a id="next-store-applications"></a>**Store applications and the Start menu.** Done in TSU-15: *immersive
    support* claimed, a second, untrusted way into the user's host for
    sandboxed processes (option B, as Mozc ships it, with the connections
    marked untrusted; see
    [ipc-security.md](ipc-security.md#sandboxed-processes)), tested by
    automation in an AppContainer and at low integrity. **Not the same
    conversions yet:** the language model does not check conversions in
    sandboxed applications. Its inference process runs in an AppContainer
    of its own since TSU-31, without the files, sockets and processes that
    made it a way out of the sandbox;
    what sandboxed connections still need before they may use the model (a
    process of their own, its work counted against their budget, hostile
    tests with the lane) is in
    [ipc-security.md](ipc-security.md#no-other-process-yet). Left: try it in
    real Store applications, the Start menu and Settings
    ([a person using the build](#next-person-tries-windows)), where the
    candidate window is now an owned window that announces itself as the
    light-dismiss rules ask, and the lists are offered to whoever draws
    them (UI-less mode; TSU-22). [Signing](#next-installer-signing) is not required by Microsoft's current page
    for loading there; processes that load only Microsoft-signed code
    refuse tsubame either way.

1. <a id="next-candidate-window"></a>**Candidate window to Microsoft's requirements:** the touch
    keyboard. Dark mode, high contrast, the mouse, the
    owner and events Microsoft asks for, the handling of several monitors,
    the UI Automation convention for screen readers and UI-less mode for
    games are done (TSU-22); two monitors, Narrator and a real game are
    still to be tried by a person. *Depends on:* the window rebuilt for
    [Store applications](#next-store-applications).

1. <a id="next-kana-romaji"></a>**Kana input and the romaji table.** The five input modes, the
    key-binding presets (Microsoft IME, ATOK, Kotoeri), kana-layout input
    and the user's own key table and romaji table (read from files, with a
    description before they are used, in the settings window or with the
    command-line tool) are in the Windows build; left are editors for single
    rules and keys in the settings window, as Google Japanese Input has.
    *Depends on:* [the settings screen](#next-settings-windows) for the
    editors.

1. <a id="next-arm64"></a>**ARM64 Windows:** the forwarder DLL, an install branch, CI on an ARM
    runner. *Depends on:* [installer and signing](#next-installer-signing).

1. <a id="next-macos"></a>**macOS frontend**, with live conversion, the 英数/かな keys, a signed
    and notarized package, and the host under launchd. *Depends on:* a
    Developer ID (*decision*); the protocol work of
    [editing inside the composition](#next-editing-composition) is shared.

1. <a id="next-organisations"></a>**For organisations and for Japan:** policy settings, unattended
    install, a statement of supported Windows versions, documentation and
    interface text in Japanese. *Depends on:* [the settings screen](#next-settings-windows)
    and [installer and signing](#next-installer-signing).

1. <a id="next-dictionary-depth"></a>**Dictionary depth:** a way to deliver new words, usage
    notes; [single-kanji candidates](#row-single-kanji) are in the engine
    and every one can be reached, and a user's verbs and adjectives
    [conjugate](#row-conjugating). *Depends on:* the
    update mechanism of [installer and signing](#next-installer-signing) for the first.

## Not confirmed

Things the research looked for and could not establish from a primary
source. Each is a ❓ in the tables.

**Microsoft IME (current version).** Whether it has a romaji table editor;
its settings for bracket style, `¥`/`\` and the numeric keypad; whether
Shift gives temporary alphanumeric input; an initial-mode setting and
whether Windows 11 keeps the mode per window; phrase movement and resizing,
partial commit, Ctrl+Backspace and Ctrl+F7 for adding a word (documented
only for the IME before 2020); editing inside the composition; code-point input; labels on
environment-dependent characters; number forms and era-year conversion; a
katakana-to-English dictionary and name dictionaries; the full list of
system dictionaries; suppression of a word; several user dictionaries;
import from other input methods; syncing of the user dictionary; how often
its dictionaries are updated; what it does in password fields; private mode
in browsers other than Edge; consoles; mixed-DPI monitors; high contrast;
an official statement about ARM64; which Group Policy settings act on the
current version and which only on the previous one; what kana input does
on a US keyboard layout, and what F9 and F10 write in kana input. That no AI feature
exists inside Microsoft IME is an absence of evidence, not a statement by
Microsoft. For suggestions: how many it shows and whether that can be set;
what Enter, Esc and Shift+Enter do before the list is entered; whether
Ctrl+Delete removes dictionary suggestions; the size and ranking of its
history; what private mode shows (two secondary sources disagree).

**Google Japanese Input.** The release date of the current version and any
official release notes; whether the shipped Windows build runs natively on
ARM64; whether the Windows build is signed and the macOS build notarized;
unattended installation and policy templates; whether Ctrl+Delete works in
the shipped product (the source has it, the help page denies it); whether
emoji conversion is switched on by default on desktop; console behaviour;
what it does in macOS password fields; whether the product ships any model
beyond what the open source shows.

**macOS.** Dates, times, 顔文字 and postal codes on current macOS (a 2018
article only); era years; a calculator; which key picks a predictive
candidate; a partial-commit key; full- or half-width space; single-kanji
lists; deleting one learned item; adding a word from selected text;
behaviour in password fields, full-screen programs and Terminal; VoiceOver
reading of candidates; the candidate window in dark mode; whether typing
data from Japanese input is sent to Apple; management keys for
organisations.

**Platform rules.** Whether Windows 11 still keeps an input method without
*immersive support* out of Store applications and what the user gets
instead; what the *input mode compartment* category changes; whether a text
service can be registered per user without administrator rights (in the
MSIX experiment, one registered only under `HKCU` could not be activated);
which applications load only Microsoft-signed code and how an input method
fails there; any guidance on consoles, Remote Desktop, dark mode or high
contrast; on macOS, whether logging out is required after installation,
whether InputMethodKit input methods need a privacy permission, and how
they are treated in password fields.

**tsubame.** Everything about the Windows frontend that
[windows-frontend.md](windows-frontend.md#what-has-been-verified) lists as
only compiled or never tried. In particular: what Windows does in Store
applications when tsubame is the selected input method, whether the
Windows emoji panel works alongside it, and whether a right click on the
real input indicator opens tsubame's menu.

## Sources

Dates are the page's own date where it shows one; "undated" pages were read
on 2026-12-10. Secondary sources are in lower case.

### Microsoft IME

| Key | Source | Date |
|---|---|---|
| M-blog-18277 | [Windows Blog for Japan: build 18277, Japanese input](https://blogs.windows.com/japan/2018/11/08/windows-10-insider-preview-build-18277-japanese-input/) | 2018-11-08 |
| M-blog-18305 | [Windows Blog for Japan: build 18305, Japanese input](https://blogs.windows.com/japan/2018/12/20/windows-10-insider-preview-build-18305-japanese-input/) | 2018-12-20 |
| M-blog-2021-input | [Windows Blog for Japan: Japanese input improvements](https://blogs.windows.com/japan/2021/05/10/windows-10-japanese-input-improvements/) | 2021-05-10 |
| M-blog-2022-03 | [Windows Blog for Japan: March 2022](https://blogs.windows.com/japan/2022/03/15/windows-11-march-2022-bug-bash/) | 2022-03-15 |
| M-blog-before-2020 | Windows Blog for Japan, about the IME before 2020: [2017-01-10](https://blogs.windows.com/japan/2017/01/10/windows-10-insider-preview-15002-pc-ime/), [2017-02-17](https://blogs.windows.com/japan/2017/02/17/imejptips4/) | 2017 |
| M-copilot-keyboard | [Copilot Keyboard](https://www.microsoft.com/ja-jp/area/atlife/copilotkeyboard) (Microsoft Japan) | undated |
| M-east-asian-input | [Advanced input methods for East Asian languages](https://support.microsoft.com/ja-JP/Windows/Hardware/Input-Devices/advanced-input-methods-for-east-asian-languages) (Microsoft Support) | undated |
| M-ime-support | [Microsoft Japanese IME](https://support.microsoft.com/en-us/windows/microsoft-japanese-ime-da40471d-6b91-4042-ae8b-713a96476916) (Microsoft Support) | undated |
| M-insider-19564 | [Windows Insider Blog: build 19564](https://blogs.windows.com/windows-insider/2020/02/12/announcing-windows-10-insider-preview-build-19564/) | 2020-02-12 |
| M-insider-22557 | [Windows Insider Blog: build 22557](https://blogs.windows.com/windows-insider/2022/02/16/announcing-windows-11-insider-preview-build-22557/) | 2022-02-16 |
| M-insider-builds | Windows Insider Blog: [build 25272](https://blogs.windows.com/windows-insider/2023/01/05/announcing-windows-11-insider-preview-build-25272/), [build 18242](https://blogs.windows.com/windows-insider/2018/09/18/announcing-windows-10-insider-preview-build-18242/) | 2023-01-05; 2018-09-18 |
| M-keyboard-japan | [Keyboard Japan: ImeOn / ImeOff implementation](https://learn.microsoft.com/en-us/windows-hardware/design/component-guidelines/keyboard-japan-ime) | 2020-10-28 |
| M-layout-samples | Windows driver samples: the Japanese keyboard layouts, [`input/layout/fe_kbds/jpn`](https://github.com/microsoft/Windows-driver-samples/tree/main/input/layout/fe_kbds/jpn) (`106/kbd106.c` for a Japanese keyboard, `101/kbd101.c` for a 101/102-key one; the kana columns of their tables) | read 2026-12-10 |
| M-learn-japanese-ime | [Japanese IME](https://learn.microsoft.com/en-us/globalization/input/japanese-ime) (Microsoft Learn, globalization) | 2024-06-20 |
| M-mode-per-thread | [IME mode model changed from per user to per thread](https://learn.microsoft.com/en-us/windows/compatibility/ime-mode-model-changed-from-per-user-to-per-thread) (Windows 8.1) | 2021-11-17 |
| M-policy-eaime | [Policy CSP: ADMX_EAIME](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-admx-eaime) | 2026-10-14 |
| M-policy-textinput | [Policy CSP: TextInput](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-textinput) | 2026-10-14 |
| M-qa-uiless | [Microsoft Q&A: candidates not shown in UI-less mode](https://learn.microsoft.com/en-us/answers/questions/4323379/when-using-the-microsoft-japanese-ime-the-conversi) | 2022-09-13 |
| M-remoteapp | [IME issues in RemoteApp](https://learn.microsoft.com/en-us/troubleshoot/windows-server/remote/input-method-editor-issue-remoteapp); [KB5120998](https://support.microsoft.com/en-us/servicing/os/windows-11/2026/08/kb5120998-windows-11-24h2-25h2-update) | 2026-02-12; 2026-08-27 |
| M-revert-previous-ime | [Revert to a previous version of an IME](https://support.microsoft.com/en-us/windows/hardware/input-devices/revert-to-a-previous-version-of-an-input-method-editor-ime) (Microsoft Support) | undated |
| M-shortcuts | [Keyboard shortcuts in Windows](https://support.microsoft.com/en-us/windows/keyboard-shortcuts-in-windows-dcc61a57-8ff0-cffe-9796-cb9706c75eec) | undated |
| M-supportblog-new-ime | [Microsoft Japan Windows support blog: the new Microsoft IME](https://jpwinsup.github.io/blog/2021/02/26/UserInterfaceAndApps/LanguageSupport_IME/new_microsoft_IME/) | 2021-02-26 |
| M-supportblog-previous-ime | [Microsoft Japan Windows support blog: the previous version of the IME](https://jpwinsup.github.io/blog/2021/10/03/UserInterfaceAndApps/LanguageSupport_IME/previous_ime/) | 2021-10-03 |
| M-touch-keyboard | [Get to know the touch keyboard](https://support.microsoft.com/en-us/windows/hardware/input-devices/get-to-know-the-touch-keyboard) | undated |
| m-atmarkit-arm | @IT: [IME on Windows 11, including ARM](https://atmarkit.itmedia.co.jp/ait/articles/2504/18/news040.html) | 2025-04-18 |
| m-atmarkit-import | @IT: [importing a dictionary from a text file](https://atmarkit.itmedia.co.jp/ait/articles/1911/15/news013.html) | 2019-11-15 |
| m-atmarkit-settings | @IT: [settings of the new IME](https://atmarkit.itmedia.co.jp/ait/articles/2202/17/news021.html) | 2022-02-17 |
| m-atmarkit-shortcuts | @IT: [IME shortcuts and conversions](https://atmarkit.itmedia.co.jp/ait/articles/2608/14/news008.html) | 2026-08-14 |
| m-fujitsu-faq | Fujitsu support FAQ ([postal codes](https://www.fmworld.net/cs/azbyclub/qanavi/jsp/qacontents.jsp?PID=9507-8134), [prediction](https://www.fmworld.net/cs/azbyclub/qanavi/jsp/qacontents.jsp?PID=6811-3704), [the input mode icon](https://www.fmworld.net/cs/azbyclub/qanavi/jsp/qacontents.jsp?PID=4907-4473)) | 2024; the icon page 2022-09-27 |
| m-hp-faq | HP Japan support FAQ, items 93, 94, 95, 115, 116, 123, 163, 177, 178 (`https://jp.ext.hp.com/v-ivr/common/os-howto/faq/<n>/`) | undated |
| m-madonomori-reconversion | 窓の杜: [reconversion with Windows key + /](https://forest.watch.impress.co.jp/docs/shseri/usefulkeys/2074743.html): with nothing selected Microsoft IME reconverts the phrase at the cursor, Google Japanese Input does nothing | read 2026-12-10 |
| m-maywork-blog | maywork.net, a personal blog: [registering words in the Windows 10 IME](https://maywork.net/computer/windows10-ime-add-word/) (the export dialog's "Unicode" box: UTF-16LE when ticked, Shift-JIS when not) | 2023-09-12 |
| m-mynavi-series | Mynavi TECH+ series on Japanese input, parts 3, 5, 6, 7, 8, 12, 13, 16 (`https://news.mynavi.jp/techplus/article/JPInput-Speedup-<n>/`) | 2025-08 to 2025-11 |
| m-pcwatch-keys | PC Watch: [Microsoft IME keys](https://pc.watch.impress.co.jp/docs/column/tukaikonashijuku/1009039.html) (the IME before 2020) | 2016-07-09 |

### Google Japanese Input and Mozc

| Key | Source | Date |
|---|---|---|
| G-help | Google Japanese Input Help, `https://support.google.com/ime/japanese/answer/<id>`: 166752 (requirements), 166759 (basics), 166764–166769 (settings), 166771 (FAQ), 173713 (usage statistics), 2796482 (known issues) | undated; old in places |
| G-maintainer-blog | Articles by Mozc's maintainer on a personal blog, not an official Google channel: [2023-05-05](https://zenn.dev/komatsuh/articles/f3be1b8890fce6), [2023-10-10](https://zenn.dev/komatsuh/articles/9b88d84c0590f6), [2025-10-10](https://zenn.dev/komatsuh/articles/komatsuh_mozc_updates_from_2024_10), [2026-10](https://zenn.dev/komatsuh/articles/komatsuh_mozc_updates_from_2025_10) | 2023 to 2026 |
| G-mozc-issue-477 | [Mozc issue 477](https://github.com/google/mozc/issues/477) | 2020-12-06 |
| G-product-page | [Google Japanese Input product page](https://www.google.co.jp/ime/) | undated |
| Z | Mozc source, paths under [`src/`](https://github.com/google/mozc/tree/2b9916deb8204f121a91e6ddad7bf88f0567d706/src) (`docs/` paths are at the top of the repository) at commit `2b9916d` | 2026-12-07 |
| g-arm-reports | Reports on ARM and Apple silicon: [jetstream.blog](https://jetstream.blog/2024/11/13/windows-google-japanese-input-arm-support-provisional/), [applech2.com](https://applech2.com/archives/20260217-google-japanese-support-apple-silicon-mac.html) | 2024-11-13; 2026-02-17 |

### macOS

Guide pages are `https://support.apple.com/guide/japanese-input-method/<id>/6.3/mac/26`
(also read at `15.0`). The pages show a version selector, not a date.

| Key | Source |
|---|---|
| A-candidate-window | The candidate window (`jpim10262`) |
| A-character-type | Changing character type (`jpim10231`) |
| A-developer-docs | Apple developer documentation: [text cursor indicators](https://developer.apple.com/documentation/appkit/adopting-the-system-text-cursor-in-custom-text-views), [device management restrictions](https://developer.apple.com/documentation/devicemanagement/restrictions) |
| A-feature-availability | [macOS feature availability](https://www.apple.com/macos/feature-availability/) |
| A-input-modes | Switching input modes (`jpimf6ffb247`) |
| A-input-sources-setup | Setting up the input sources (`jpim10267`) |
| A-live-conversion | Entering text, Live Conversion (`jpim10265`) |
| A-mac-user-guide | macOS User Guide: [input sources](https://support.apple.com/guide/mac-help/mchl84525d76/26/mac/26), [emoji and symbols](https://support.apple.com/guide/mac-help/mchlp1560/26/mac/26), [text replacements backup](https://support.apple.com/guide/mac-help/mchl2a7bd795/26/mac/26) |
| A-numbers | Converting numbers (`jpim10245`) |
| A-parts-of-speech | Parts of speech (`jpim10211`) |
| A-private-mode | Private Mode (`jpime16330d9`) |
| A-reverse-conversion | Reverse conversion (`jpim10309`) |
| A-romaji-table | Romaji table (`jpim10277`) |
| A-roman-strings | Roman strings (`jpim10232`) |
| A-settings | Settings (`jpim662a12b9`) |
| A-shortcuts | Keyboard shortcuts (`jpim10263`) |
| A-symbols | Symbols (`jpim10286`) |
| A-trackpad-handwriting | [Trackpad Handwriting (Chinese input guide)](https://support.apple.com/guide/chinese-input-method/scim27935/mac) |
| A-user-dictionary | User dictionary (`jpim10228`) |
| A-welcome | Welcome (`welcome`) |
| A-words-from-file | Adding words from a text file (`jpim10226`) |
| a-km-replacements | Keyboard Maestro forum: [importing Apple's text replacements](https://forum.keyboardmaestro.com/t/is-there-an-automated-way-to-import-apple-keyboard-text-replacement-shortcuts-into-km/19648) (excerpts of the exported file: `phrase` and `shortcut` keys with string values, `&amp;` escaped), 2022-01-20 and 2022-03-20 |
| a-macfan | Mac Fan: [Japanese input on High Sierra](https://macfan.book.mynavi.jp/article/m88495/), 2018-02-16 |
| a-mynavi-kanji | Mynavi: [looking up kanji on a Mac](https://news.mynavi.jp/article/20250205-iphone_mac/), 2025-02-05 |
| a-pcwatch-mac | PC Watch: [macOS Japanese input](https://pc.watch.impress.co.jp/docs/column/macinfo/1412151.html), 2022-05-27 |

### Platform rules

| Key | Source | Date |
|---|---|---|
| P-64-bit | [64-bit platform considerations](https://learn.microsoft.com/en-us/windows/win32/tsf/64-bit-platform-considerations) | 2025-03-11; Vista-era content |
| P-arm64x | [Arm64X PE files](https://learn.microsoft.com/en-us/windows/arm/arm64x-pe), [building Arm64X](https://learn.microsoft.com/en-us/windows/arm/arm64x-build), [x86 emulation](https://learn.microsoft.com/en-us/windows/arm/apps-on-arm-x86-emulation); [Arm64EC](https://learn.microsoft.com/en-us/windows/arm/arm64ec) | 2025-11-07; 2026-03-25 |
| P-artifact-signing | [Artifact Signing quickstart](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart) | 2026-11-20 |
| P-category-values | [Predefined category values](https://learn.microsoft.com/en-us/windows/win32/tsf/predefined-category-values) | 2025-07-02 |
| P-com4 | [com4:Extension](https://learn.microsoft.com/en-us/uwp/schemas/appxpackage/uapmanifestschema/element-com4-extension) | 2026-06-17 |
| P-distribution-path | [Choose a distribution path](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/choose-distribution-path) | 2026-10-07 |
| P-ime-requirements | [Input Method Editor (IME) requirements](https://learn.microsoft.com/en-us/windows/apps/design/input/input-method-editor-requirements) | 2026-10-02; Windows 8-era content |
| P-imes | [Input Method Editors (IME)](https://learn.microsoft.com/en-us/windows/apps/design/input/input-method-editors) | 2026-10-02; Windows 8-era content |
| P-installlayoutortip | [InstallLayoutOrTip](https://learn.microsoft.com/en-us/windows/win32/tsf/installlayoutortip) | 2022-03-18 |
| P-itffnreconversion | [ITfFnReconversion](https://learn.microsoft.com/en-us/windows/win32/api/ctffunc/nn-ctffunc-itffnreconversion) and its [QueryRange](https://learn.microsoft.com/en-us/windows/win32/api/ctffunc/nf-ctffunc-itffnreconversion-queryrange); [ITfFunctionProvider](https://learn.microsoft.com/en-us/windows/win32/api/msctf/nn-msctf-itffunctionprovider); the TSF team's blog on [candidates from an application](https://learn.microsoft.com/en-us/archive/blogs/tsfaware/generating-candidates-from-an-application) | read 2026-12-10 |
| P-langbariteminfo | [TF_LANGBARITEMINFO](https://learn.microsoft.com/en-us/windows/win32/api/ctfutb/ns-ctfutb-tf_langbariteminfo) | 2024-02-22 |
| P-mitigation-policies | [UpdateProcThreadAttribute](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute) (`PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY`); [PROCESS_MITIGATION_USER_SHADOW_STACK_POLICY](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-process_mitigation_user_shadow_stack_policy); [/DEPENDENTLOADFLAG](https://learn.microsoft.com/en-us/cpp/build/reference/dependentloadflag) | 2025-07-01; 2024-02-22; 2021-10-06 |
| P-msix | [Prepare to package a desktop application (MSIX)](https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-prepare) | 2025-06-10 |
| P-sampleime | Microsoft's [SampleIME, `Register.cpp`](https://github.com/microsoft/Windows-classic-samples/blob/main/Samples/IME/cpp/SampleIME/Register.cpp) | undated |
| P-signature-policy | [Binary signature policy](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-process_mitigation_binary_signature_policy); [exploit protection reference](https://learn.microsoft.com/en-us/defender-endpoint/exploit-protection-reference) | 2024-02-22; 2026-12-05 |
| P-smart-app-control | [Smart App Control](https://learn.microsoft.com/en-us/windows/apps/develop/smart-app-control/overview); [code signing for it](https://learn.microsoft.com/en-us/windows/apps/develop/smart-app-control/code-signing-for-smart-app-control) | 2026-10-06; 2026-09-28 |
| P-smartscreen | [SmartScreen reputation](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation); [distribution feature status](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/distribution-feature-status) | 2026-08-17; 2026-08-24 |
| P-third-party-imes | [Third-party input method editors](https://learn.microsoft.com/en-us/windows/win32/w8cookbook/third-party-input-method-editors) (Windows 8 compatibility cookbook) | 2025-03-13 |
| P-tip-registration | [Text service registration](https://learn.microsoft.com/en-us/windows/win32/tsf/text-service-registration) | 2025-03-11 |
| P-uiless | [UILess mode overview](https://learn.microsoft.com/en-us/windows/win32/tsf/uiless-mode-overview) | 2025-03-11; Vista-era content |
| P-windows-releases | [Windows 11 release information](https://learn.microsoft.com/en-us/windows/release-health/windows11-release-information); extended security updates for Windows 10, [for organisations](https://learn.microsoft.com/en-us/windows/whats-new/extended-security-updates) and [for consumers](https://www.microsoft.com/en-us/windows/extended-security-updates) | 2026-12-09; 2026-11-12; undated |
| P-writing-over-text | Writing over existing text: [ITfContextComposition::StartComposition](https://learn.microsoft.com/en-us/windows/win32/api/msctf/nf-msctf-itfcontextcomposition-startcomposition), [ITfRange::SetText](https://learn.microsoft.com/en-us/windows/win32/api/msctf/nf-msctf-itfrange-settext) (`TF_ST_CORRECTION`), [ITfRange::GetFormattedText](https://learn.microsoft.com/en-us/windows/win32/api/msctf/nf-msctf-itfrange-getformattedtext), [ITfRange::InsertEmbedded](https://learn.microsoft.com/en-us/windows/win32/api/msctf/nf-msctf-itfrange-insertembedded), [embedded objects](https://learn.microsoft.com/en-us/windows/win32/tsf/embedded-objects); rich edit controls: [EM_REPLACESEL](https://learn.microsoft.com/en-us/windows/win32/controls/em-replacesel) (replacement text takes the format of the first character replaced), [EM_GETEDITSTYLE](https://learn.microsoft.com/en-us/windows/win32/controls/em-geteditstyle) (`SES_USECTF`, `SES_CTFALLOWEMBED`); Microsoft's SampleIME, [`Composition.cpp`](https://github.com/microsoft/Windows-classic-samples/blob/main/Samples/IME/cpp/SampleIME/Composition.cpp) | read 2026-12-10 |
| Q-app-review | [App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/), 2.4.5 and 4.4.1 | 2026-10-16 |
| Q-forum-134115 | [Apple Developer Forums, thread 134115](https://developer.apple.com/forums/thread/134115) | 2020-06; reply 2026-04 |
| Q-inputmethodkit | [InputMethodKit](https://developer.apple.com/documentation/inputmethodkit), [IMKServer](https://developer.apple.com/documentation/inputmethodkit/imkserver) | undated; Mac OS X 10.5 onwards |
| Q-macos-26-4 | [macOS 26.4 release notes](https://developer.apple.com/documentation/macos-release-notes/macos-26_4-release-notes); [Xcode support](https://developer.apple.com/support/xcode/); [universal binaries](https://developer.apple.com/documentation/apple-silicon/building-a-universal-macos-binary) | undated |
| Q-notarization-workflow | [Customizing the notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow); [Developer ID certificates](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/) | undated |
| Q-notarizing | [Notarizing macOS software before distribution](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) | undated |
| Q-open-source-imes | Entitlements and readme of two open-source input methods ([azooKey-Desktop](https://github.com/azooKey/azooKey-Desktop), [Squirrel](https://github.com/rime/squirrel)), as observed practice | read 2026-12-10 |
| Q-sandbox-exceptions | [App Sandbox temporary exception entitlements](https://developer.apple.com/library/archive/documentation/Miscellaneous/Reference/EntitlementKeyReference/Chapters/AppSandboxTemporaryExceptionEntitlements.html) | 2017-03-27, archived |
| Q-sequoia-protection | [Apple developer news: runtime protection in macOS Sequoia](https://developer.apple.com/news/?id=saqachfa) | 2024-08-06 |
| Q-textinputsources | Apple's `TextInputSources.h` (HIToolbox, copyright 2006–2008), read in a third-party mirror of the macOS 11.3 SDK | 2008 |
| Q-tn2128 | [Technical Note TN2128](https://developer.apple.com/library/archive/technotes/tn2005/tn2128.html) | 2005-06-24, archived |

### This repository

| Key | Source |
|---|---|
| R-candidate-list | [candidate-list.md](candidate-list.md) |
| R-convert-runs | Conversions run with `tsubame convert --romaji` and the Mozc open-source dictionary on 2026-12-10, by the AI model that wrote this document |
| R-installer | [installer.md](installer.md) |
| R-ipc-protocol | [ipc-protocol.md](ipc-protocol.md) |
| R-ipc-security | [ipc-security.md](ipc-security.md) |
| R-learning | [learning.md](learning.md) |
| R-live-conversion | [live-conversion.md](live-conversion.md) |
| R-macos-frontend | [macos-frontend.md](macos-frontend.md#what-ci-checks): what CI's macOS runners showed, read by an AI model from the jobs' logs and screenshots |
| R-macos-installer | [macos-installer.md](macos-installer.md) |
| R-msix | [msix.md](msix.md): an experiment on the CI runner on 2026-12-11, written and read by an AI model |
| R-readme | The top-level README until December 2026, whose sections are now [architecture.md](architecture.md), [development.md](development.md), [benchmarks.md](benchmarks.md), [supply-chain.md](supply-chain.md) and [roadmap.md](roadmap.md); and the README for users since then ([Japanese](../README.md), [English](../README.en.md)) |
| R-reconversion | [reconversion.md](reconversion.md) |
| R-source | Source files under `crates/` and `packaging/`, named in the cell |
| R-special-conversions | [special-conversions.md](special-conversions.md) |
| R-suggestions | [suggestions.md](suggestions.md) |
| R-updater | [updater.md](updater.md) |
| R-user-data | [user-data.md](user-data.md) |
| R-windows-frontend | [windows-frontend.md](windows-frontend.md) |
| R-windows-testing | [windows-testing.md](windows-testing.md) |

## Keeping this document true

When a feature lands, change its row and its priority in the same pull
request. When somebody uses one of these input methods and finds a row
wrong, fix the row and replace the source with what they saw, saying who
looked and on which version. A ❓ that turns into a fact is as valuable as a
new feature.

So that pull requests made at the same time do not edit the same lines:

* A row's *tsubame today* cell holds its mark; once its explanation is
  longer than a short phrase, the explanation goes into a note under the
  table (`<a id="row-...">`), in the order of the rows. A change of status
  edits the cell, a change of wording the note.
* A new source gets a key of its own made of its letter and a name
  (`M-mode-per-thread`), never the next number, and goes into its table in
  key order.
* *The short version* changes only when a row's mark changes, not for
  wording.
* *What to build next* is ranked: a new item goes where it ranks, written
  `1.` with an anchor of its own (`next-...`), with a blank line around it.
  Items refer to each other by link, never by number.
