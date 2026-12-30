# Trying tsubame on Windows

How to install tsubame, what its keys do, what to try and what should
happen, how to report a problem, and what to do if input stops working.
This guide is installed with tsubame; the other documents it names are in
the [repository](https://github.com/tattsun/tsubame/tree/main/docs).

The automated tests type into tsubame on a Windows Server machine. They
cannot judge how things look and sound, and they know few applications.
Trying by hand adds that.

## Before you start

You need **Windows 11 on a 64-bit Intel or AMD machine** (ARM64 is not
supported) and an administrator's approval. The language model needs a
processor with AVX2; on others tsubame converts with the dictionary alone.
Nothing else has to be installed first.

tsubame is beta software, and an input method is a DLL that Windows loads
into every program you type in: a bug in it can crash or freeze those
programs, the Windows shell included. Keep another input method installed.
To take no risk, use a virtual machine with a snapshot.

What limits the damage:

* Only accounts that have tsubame among their keyboards load it, and the
  sign-in screen and other secure desktops never do.
* If its files are missing, Windows skips it. If its engine does not
  answer, keys go through as plain letters.

## What you will be warned about

The installer and the programs are **not signed**.

* **SmartScreen** says "Windows protected your PC" when you open the
  downloaded installer. Choose *More info* (詳細情報), then *Run anyway*
  (実行). The administrator prompt then shows an unknown publisher.
* **Smart App Control.** While it is *on* (Windows Security > App & browser
  control), tsubame cannot be installed. In *evaluation* it installs, but
  Windows can switch itself to *on* later, and from then on tsubame is not
  loaded. Do not switch Smart App Control off for tsubame.
* **Antivirus programs** look for programs that are loaded into others and
  read the keyboard, so a warning is possible.
* **Applications that only load signed code** refuse tsubame's DLL; it does
  not work in them.

One program of tsubame uses the network: the updater, which asks
github.com for a newer version and downloads it ([updater.md](updater.md)).
The others make no connections. A test build has a script that downloads
[the language model](#the-language-model), if you run it.

## Install

1. Download `tsubame-<version>-x64.msi` (about 90 MB) from the
   [latest release](https://github.com/tattsun/tsubame/releases/latest).
   Its checksum is in the release's `SHA256SUMS` (`Get-FileHash` prints the
   file's).
1. Open it, accept the terms, and choose whether to *Check for updates
   automatically* (ticked: once a day the updater asks for a newer version
   and installs it). The settings window's 更新 page has the same switch.
1. Approve the administrator prompt. tsubame is added to the keyboards of
   the account that approves. If that is **another account** than yours,
   add it to yours by hand: *Settings > Time & language > Language &
   region > Japanese > ⋯ > Language options > Add a keyboard > tsubame*.
1. Restart the programs you want to type in.
1. Select tsubame with **Win+Space**. The taskbar shows **A** (direct
   input) or **あ** (Japanese input) next to the clock. A program you have
   not typed Japanese in starts with A: press 半角/全角 (or Alt+\`), or
   click the A.

Everything goes into `C:\Program Files\tsubame`. The engine host
(`tsubame-host.exe`, a background program without a window) starts when you
sign in, and the Start menu has the settings, the dictionary tool and word
registration. Every step, and installing silently:
[installer.md](installer.md).

**The welcome.** When you first use tsubame, a window
「tsubame へようこそ」 offers to import your old input method's dictionary.
It comes once, only if your user dictionary is empty, and does not take the
keyboard.

**Updates** are installed without a window and without closing your
programs. Programs that are open keep the previous version until you
restart them; the 更新 page names them, and has a button to check now
(今すぐ確認する). To update by hand, open the newer installer.

## If the installation fails

Windows Installer takes everything back, and the last page says so. To see
why, run it with a log, from a prompt opened as administrator, and search
the log for `Return value 3`:

```powershell
msiexec /i tsubame-<version>-x64.msi /l*v install.log
```

The log has your account's and your computer's name in it; read it before
you post it. An older version does not replace a newer one: `A newer
version of tsubame is already installed. Nothing was changed.`

If tsubame is installed and Windows does not load it, run
[`diagnose.ps1`](#diagnostics). Its section *Can Windows load it* tries the
files; `install.ps1` ([below](#installing-with-the-scripts)) says the same
before it copies anything:

| The script says | It means | What to do |
|---|---|---|
| `Smart App Control: ON`, `Windows error 4551` or `1260`, or `PowerShell language mode: ConstrainedLanguage` | Smart App Control, App Control for Business or AppLocker does not let unsigned code run | Use a machine without that policy |
| `Windows error 225` | The antivirus program removed or blocked a file | Its history says which |
| `It needs <name>.dll, which this Windows does not have` | This Windows lacks a part tsubame uses, or the package was built wrongly | Report it |
| `Wrong architecture` | The machine is not x64, or a file is in the wrong place | Install again |
| `its DllRegisterServer reported an error` | The DLL could not write its registration | Report it |

Event Viewer names the files that Smart App Control or App Control blocked,
under *Applications and Services Logs > Microsoft > Windows >
CodeIntegrity > Operational*.

## The language model

The installer of a release brings the language model (74 MB). It reads each
conversion after the dictionary has answered, and corrects it; typing never
waits for it. It runs in a second background program, `tsubame-infer.exe`,
in a sandbox (an AppContainer without capabilities) where it cannot use the
network, read your files or start programs.

The host tells its state, in an ordinary PowerShell window (not one run as
administrator):

```powershell
& "C:\Program Files\tsubame\tsubame-host.exe" status | Out-String
```

| `neural lane` says | It means |
|---|---|
| `ready` | The model checks conversions |
| `starting`, `restarting the inference process` | It is on its way. Report it if this stays for more than a minute |
| `no model installed`, `the model file is not the pinned one` | The model of this version is not there, as in a test build |
| `this processor is too old for the inference program` | The processor has no AVX2 |
| `this machine is too slow for the model` | Checking would take too long to be of use |
| `resting: verifications did not fit their time` | The machine is busy; the model comes back when the load ends |
| `the inference process could not be confined` | Without its sandbox the model does not run. Please report it |
| `the inference process cannot be started`, `no inference program` | Please report it |

In every state but `ready` tsubame converts with the dictionary alone.
Before you post the whole answer, look at its line `data folder`: the path
usually contains your account's name.

`tsubame-infer.exe` works in short bursts while you type. If it ends,
typing goes on and the corrections come back later. Its sandbox takes only
DLLs signed by Microsoft, and some security products load one of their own
into every program: if the model does not start on such a machine, report
the product's name with the status.

A test build of CI has no model. This script, run as administrator,
downloads it from the address in `models.lock` and checks its SHA-256:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\fetch-model.ps1"
```

## The keys

This is the default key table, Microsoft IME's. *Nothing typed*: Japanese
input is on and there is no unfinished text. *Typing*: kana are being typed
(dotted underline). *Converting*: after Space (solid underline, bold under
the phrase in focus). An empty cell means that the key is the application's
with nothing typed, and does nothing otherwise.

With unfinished text on screen, Enter, Esc, Backspace, Delete, F6 to F10,
変換 and 無変換 do the same with Shift or Ctrl, unless a row says otherwise;
while converting, so do Tab, the arrows, PageUp, PageDown, Home and End.
Ctrl with Space, a letter or a digit that is not listed does nothing then.
Keys that are not in the table (F1 to F5, F11, F12, Insert) and
combinations with Alt are always the application's.

[Live conversion](#live-conversion) is on by default and changes some of
the *typing* column; its section has the differences.

| Key | Nothing typed | Typing | Converting |
|---|---|---|---|
| small letters | start typing | romaji becomes kana | commit, and start typing again |
| digits | start typing | the digit, shown full-width (`１`) | 1–9 choose from the list if it is open; otherwise as letters |
| symbols (`?` `!` `(` …) | start typing | the full-width symbol (`？`); `-` `,` `.` `[` `]` `/` `~` give `ー` `、` `。` `「` `」` `・` `〜` | as letters |
| a capital letter | start a Latin word | start a Latin word: keys are typed as they are (`Windows11`) until the text is committed or the cursor moves; after two capitals or more (`PC`) a small letter is kana again | as letters |
| Space | a full-width space | convert | the next candidate; opens the list |
| Shift+Space | (the application's: an ordinary space) | convert | the previous candidate |
| 変換 | reconvert the selection, or without one the phrase at the cursor | convert | the next candidate; with Shift the previous |
| Tab, ↓ | | enter the [list of suggestions](#the-list-of-suggestions) | the next candidate |
| Shift+Tab, ↑ | | enter that list at its end | the previous candidate; from the first, the end of the list |
| PageDown, PageUp | | | the next, the previous page |
| ←, → | | move the cursor in the text | the previous, the next phrase |
| Home, End | | the start, the end of the text | the first, the last phrase |
| Shift+←, Shift+→ | | | make the phrase shorter, longer |
| Backspace, Ctrl+H | | delete in front of the cursor | back to kana |
| Delete | | delete behind the cursor | |
| Ctrl+Backspace | right after Enter: take the commit back, to choose again | as Backspace | as Backspace |
| Enter, Ctrl+M | | commit what is shown | commit what is shown |
| Esc | | discard | close the list; again: back to kana; again: discard (after a reconversion: the original text is back) |
| F6, Ctrl+U | | hiragana | hiragana, for the phrase in focus |
| F7, Ctrl+I | | katakana | the same |
| F8, Ctrl+O | | half-width katakana | the same |
| F9, Ctrl+P | | the keys typed, as full-width letters: as typed, in capitals, capitalised in turn | the same |
| F10, Ctrl+T | | the keys typed, as ordinary letters, in the same turns | the same |
| 無変換 | the next kana mode ([below](#the-mode-keys)) | katakana, half-width katakana, hiragana in turn | hiragana, katakana, half-width katakana in turn |
| Ctrl+. | | in live conversion: the next phrase the model was unsure of | the same |
| Ctrl+F7 | word registration, with the selected text as the word | as F7 | as F7 |
| Ctrl+Shift+F10 | private mode on or off, for every program | as F10 | as F10 |

Ctrl+Z, or Backspace over all of it, right after a commit: the application
undoes or deletes the text, and tsubame forgets what the commit taught it.

A page of the candidate list has nine entries. The last entries of the list
are the forms of the phrase, each with a label
([candidate-list.md](candidate-list.md)).

### The list of suggestions

While you type, a list under the text offers phrases that begin with it.

| Key | The list is shown | An entry is selected |
|---|---|---|
| Tab, ↓ | select the first entry | the next entry |
| Shift+Tab, ↑ | select the last entry | the previous entry |
| Space, 変換 | convert what was typed | the next entry; with Shift the previous |
| Enter | commit what was typed | commit the entry |
| 1–9 | type the digit | commit the entry with that number |
| other characters | go on typing | commit the entry and start the next word |
| Esc, Backspace | as while typing | leave the list, back to what was typed |
| Shift+Delete, Ctrl+Delete | as while typing | take the entry off: it is no longer suggested |
| other keys | as while typing | leave the list, then as while typing |

### The mode keys

The indicator shows the mode: あ hiragana, カ katakana, ｶ half-width
katakana, Ａ full-width letters, A direct input. ImeOn and ImeOff are the あ
and A keys of newer Japanese keyboards.

| Key | In direct input | Nothing typed | Typing or converting |
|---|---|---|---|
| 半角/全角, Alt+\` | Japanese input, in its last mode | direct input | commit, and direct input |
| 変換 | Japanese input; a selection is reconverted | (above) | (above) |
| ひらがな, Ctrl+Caps Lock, ImeOn | hiragana | hiragana | hiragana, for what was typed too |
| Shift+ひらがな, Shift+ImeOn | katakana | katakana | katakana, for what was typed too |
| 無変換, Ctrl+ImeOff | | hiragana, katakana, half-width katakana in turn | as 無変換 above |
| Shift+無変換 | full-width letters | full-width letters; from there direct input | as 無変換 above |
| 英数 | hiragana | direct input; from full-width letters hiragana | commit, and direct input; from full-width letters hiragana |
| Ctrl+ImeOn | Japanese input, and reconvert | reconvert, as 変換 | |
| Alt+ImeOn | kana input or romaji input | the same | the same |
| ImeOff | | direct input | commit, and direct input |
| Shift+ImeOff | | | as F9 |

While converting, the keys for hiragana and katakana leave the conversion on
screen as it is.

### Other key tables

ATOK's and Kotoeri's keys can be chosen instead, and you can lay keys of
your own over any of them: in the settings window (キー操作 > キー設定, and
自分のキー設定...) or on the command line ([how](#what-to-try)):

```powershell
tsubame keys preset atok                    # or kotoeri, ms-ime
tsubame keys show                           # the keys in use, as a table
tsubame keys import keymap.txt --dry-run    # what is in the file; changes nothing
tsubame keys import keymap.txt
tsubame keys reset                          # back to Microsoft IME's keys
```

`keymap.txt` is a keymap exported from Google Japanese Input (プロパティ >
一般 > キー設定の選択 の 編集... > 編集 > エクスポート...), or lines of your
own ([the format](windows-frontend.md#key-tables)). Import an exported one
with `--complete` (in the window:
キー設定に重ねず、このファイルだけを使う): it says every key, and nothing of
the preset should be left under it. Lines that tsubame cannot use are
listed and left out.

A program you are typing in takes the new keys within about a second,
another one when you switch to it. In the other presets, reconversion is
Shift+変換 (ATOK) or Ctrl+Shift+R (Kotoeri), and Shift+Enter commits the
first suggestion without entering the list.

## What to try

Every item says what should happen. If something else does, please open an
[issue](https://github.com/tattsun/tsubame/issues) with the application and
its version, what you pressed, what happened, and the output of
[`diagnose.ps1`](#diagnostics).

The commands are for an ordinary PowerShell window, not one run as
administrator: that one talks to a separate host which keeps no user data.
Type this first in each new window:

```powershell
Set-Alias tsubame "C:\Program Files\tsubame\tools\tsubame.exe"
```

The items describe typing with live conversion off, unless they say
otherwise: `tsubame live off` (or the settings window's 入力 page), and
`tsubame live on` afterwards.

<!-- Every item is written "1." and Markdown numbers them: add a new item at
the end of its group, and refer to items by their bold title, never by
number. -->

### The mode

1. **The indicator** is readable on a light and a dark taskbar and at 150%
   scaling. A click switches the mode; the tooltip names it. The list of
   Win+Space shows tsubame with its icon, a swallow.
1. **The starting mode.** A newly started program shows A. A window you
   switched to あ still has it when you come back from another program.
1. **The five modes.** In カ, `neko` Enter gives ネコ; in Ａ, `ok` gives ｏｋ.
   Switching to カ in the middle of `kyou` shows キョウ.
1. <a id="kana-input"></a>**Kana input**, switched on in the settings
   window (全般 > ローマ字入力・かな入力), with
   `tsubame settings set input.method kana` or with Alt+ImeOn. The keys
   type the kana printed on a Japanese keyboard
   ([which key types what](windows-frontend.md#kana-input)): か then ゛
   gives が, and ろ and ー (¥) are two keys. The indicator does not show
   that it is on.
1. <a id="romaji-table"></a>**Your own romaji table.** Export yours from
   Google Japanese Input (プロパティ > 一般 > ローマ字テーブル の 編集... >
   編集 > エクスポート...) and read it in: 全般 > ローマ字テーブル... >
   読み込むファイルを選ぶ. After このテーブルを使う the next word you type
   follows it; 標準に戻す... goes back to the built-in one. On the command
   line: `tsubame romaji import <file>`, `romaji export`, `romaji reset`.

### Typing

1. **Symbols and digits.** `?!()"1` gives `？！（）”１`. `2024nen` Space
   gives `2024年`; with live conversion on it stays `２０２４年`, and the
   half-width form is the next candidate. A comma or a full stop between
   digits is `、` or `。`.
1. **A Latin word in a sentence.** `Windows11wotukau` Space keeps
   `Windows11` and converts the rest. `PCwokau` gives `PCを買う`.
1. **Laughter.** `kusawww` shows `くさｗｗｗ` and gives `草ｗｗｗ`; F10 writes
   `kusawww`. `wwa` is `っわ`, `kitte` `きって` ([romaji.md](romaji.md)).
1. **The cursor in the text.** Type `nekosakana`, press ← three times, type
   `ga`: ねこがさかな, with the cursor visible where you type.
1. **Taking a commit back.** Convert something, Enter, then Ctrl+Backspace
   at once: the conversion is back with its phrases and choices. In
   programs that do not let tsubame read their text (old-style text boxes)
   the key does nothing.

### Converting

1. **Phrases.** `kyouhaharedesu` Space gives two phrases. ← and → move
   between them, Space on each shows its own candidates, Shift+← and
   Shift+→ move the boundary. Enter commits all of it.
1. **F6 to F10**, while typing and on one phrase of a conversion. F10 does
   not open the program's menu then.
1. **A long list.** `kou` Space Space, then hold ↓ past the 64th candidate:
   the list goes on without a noticeable pause, and its footer ends in `+`
   while there is more.
1. **The forms at the end of the list.** `neko` Space, then ↑: the list
   opens on `neko` labelled すべて小文字, with 先頭だけ大文字, 半角英字,
   全角英字, すべてカタカナ and すべてひらがな above it. With kana input only
   the two kana forms are there.
1. **Learning.** Choose the second or third candidate and commit. Type it
   again: your choice comes first, in every program. Commit a wrong choice
   and press Ctrl+Z at once: next time the earlier first candidate is back.
   `tsubame learning status` shows how much was learned.

### Reconversion

1. **A selection.** Commit `kyouhaharedesu`, select it and press 変換. It
   becomes a conversion that reads the same, with the list open. With
   another candidate and Enter only what was selected changes.
1. **Esc three times** instead: the list closes, the reading shows in kana,
   the text is back as it was. For bold or coloured text see
   [Formatting after a reconversion](#formatting-after-a-reconversion).
1. **Only the cursor.** With the cursor inside a word, 変換 takes that
   phrase alone; between two phrases, the one before.
1. **Where nothing happens**: in a password field, for a selection over two
   lines or with a picture in it, and in an old-style text box such as the
   Run dialog's.
1. **Nothing learned by looking.** A reconversion that you cancel, or
   commit unchanged, teaches nothing.

### Places

1. **Ordinary programs**: Notepad, a browser (a text field, the address
   bar, a rich editor), Windows Terminal and the classic console, Office, a
   chat program. `nihongo` Space Enter gives 日本語, and the candidate
   window is next to the text, above it at the bottom of the screen. On a
   touch screen the touch keyboard can cover the window.
1. **A password field**: letters go in as they are, with no composition.
1. **A private browser window**: typing works, nothing is suggested, and
   nothing you choose there is learned.
1. **The first key in a new place.** Click into a text field and type at
   once in Japanese input: the first letter starts a composition. If a
   program gets it as a plain letter, say which one it was.
1. **A program run as administrator** has a host of its own, which starts
   when you first type there. Your user dictionary and settings are not
   used there, nothing is learned, and there is no live conversion.
1. <a id="several-monitors"></a>**Several monitors.** With two monitors at
   different scales, type in Notepad on each and press Space twice: the
   window is sharp and in proportion to the text on both, also after you
   drag Notepad across or change a scale. In a program that is not
   DPI-aware the window may be blurry, but it is next to the text.
1. **Dark mode and high contrast.** The windows follow *Settings >
   Personalization > Colors*, also while they are open, and in a contrast
   theme use only the theme's colours. The indicator's right-click menu
   stays light in most programs.
1. **The mouse in the candidate window.** `kou` Space Space: the two
   buttons under the candidates and the wheel turn the pages, and a click
   takes a candidate.
1. <a id="narrator"></a>**Narrator.** Start it with Ctrl+Win+Enter and type
   `neko` Space Space in Notepad. It says the selected candidate when the
   window opens, and each one the keys move to, with its place in the list
   if your verbosity setting reads positions. After Enter it says nothing
   more of the list. The suggestions are read the same way once Tab enters
   their list. Report what it says twice, wrongly or not at all.
1. <a id="game"></a>**A game that draws the candidates itself**, as many
   full-screen games with a text chat do. The candidates and suggestions
   appear in the game's list, the keys move the game's selection, and
   tsubame's own window stays away.
1. <a id="sandboxed-applications"></a>**Sandboxed applications.** The Start
   menu's search box, the search field of Settings (Win+I) and Store
   applications run in a sandbox and reach the host through a way in of its
   own, where they may only type
   ([why and how](ipc-security.md#sandboxed-processes)). There:
   * `nihongo` Space Enter gives 日本語. The candidates are the ones Notepad
     shows, your own words included, in tsubame's window or in a list
     Windows draws. The indicator follows Alt+\`.
   * Reconversion, your key table, your romaji table and kana input work as
     elsewhere.
   * **By design** nothing chosen there is learned, no suggestions appear,
     there is no live conversion, and the language model does not check
     conversions.
   * If no host is running, keys go through as plain letters until you type
     in an ordinary program, which starts it.
   * If tsubame does not work there, look in the output of `diagnose.ps1`
     for `(immersive support): declared`, `readable by sandboxed
     applications: yes` and `pipe: present (for sandboxed programs)`.

   Edge, Chrome and Firefox take text input outside their sandbox and are
   ordinary programs here.

### Settings, words and the dictionary tool

1. **The menu.** Right-click the あ / A next to the clock: プライベート モード,
   発表中は履歴を出さない, 単語の登録, 辞書ツール, 設定. In a program run as
   administrator and in a sandboxed one all five are greyed, with a line
   saying why.
1. **Ctrl+F7.** Select a word and press Ctrl+F7 in Japanese input: word
   registration opens with the word filled in. Once registered, it is a
   candidate at once.
1. **The settings window** works with the keyboard alone (Ctrl+Tab for the
   pages, Tab, Alt with the underlined letters).
1. **Private mode**: from the menu of あ / A, with Ctrl+Shift+F10 in Japanese
   input with nothing typed, on the settings' 全般 page, or `tsubame settings
   set private on`. While it is on, nothing typed in any program is learned
   or suggested, and あ / A is a white box with a dark letter in every
   program, light and dark taskbar alike.
   * End `tsubame-host.exe` in Task Manager and type on: it is still on.
     Commit something first thing after that, then switch it off: that word is
     not among the suggestions.
   * Sign out and in again (then once more with a restart of the PC, and once
     with fast startup's *Shut down*): it is off, and the first list of
     candidates or suggestions says so in two lines, once. The settings' 全般
     page says it until you have opened it once. あ / A has no mark.
   * Switch it on, end the host, delete `private.session` in
     `%LOCALAPPDATA%\tsubame`, and type: あ / A gets a small mark ("!"), and
     the first list says that private mode ended. Opening the menu of あ / A
     takes the mark away.
1. **発表中は履歴を出さない** in the menu of あ / A: what you typed before and
   the words you registered do not come up as suggestions, in any program,
   while other words still do. The menu shows a check mark, and on the
   settings' サジェスト page 「入力履歴とユーザー辞書から表示する」 is off.
   Choose it again: they are back.
1. **What was learned** (覚えたこと). The page shows counts, and a list only
   after you press its button. Delete all rows of a reading and convert it
   again: the conversion is as before you chose.
1. **Looks.** The windows are complete and readable at 150% and 200%, in
   dark mode and with a contrast theme. Narrator names each field and
   switch.

`--theme dark` or `--theme light` shows a window in that colour scheme
without changing Windows:

```powershell
& "C:\Program Files\tsubame\tsubame-settings.exe" dictionary --theme dark
```

### Suggestions while typing

How they work: [suggestions.md](suggestions.md).

1. **The list.** Type `arigatou` without Space: a list appears under the
   text just after the key, and does not flicker or jump.
1. **Taking an entry.** Tab, then Enter; Tab, then a digit; Tab, then go on
   typing. Tab and Enter pressed before the list is drawn commit the first
   entry all the same.
1. **Your own phrases.** Commit お世話になっております, then type `osewa`:
   it is among the first suggestions, in every program.
1. **Switching them off**: the サジェスト page, or `tsubame suggest off`.
   `tsubame settings set suggest.count 3` and `suggest.min-chars 2` change
   how many there are and from which kana on.
1. **Taking one off.** The line under the list says `Tab 選択`, and once an
   entry is selected `Shift+Delete 削除`; the list keeps its size and the
   entries stay in place. Shift+Delete takes the selected entry off and
   selects the next. It is not suggested again, wherever it came from; Space
   still converts to it. 設定 > 覚えたこと > サジェストから消した候補 has the
   words of the dictionary taken off this way, and 戻す puts them back. So
   does committing the word yourself.

### When things go wrong

1. **End `tsubame-host.exe`** in Task Manager with text on screen and go on
   typing. Nothing freezes, what you typed is not lost, and conversion is
   back within a few seconds; live conversion with the next sentence.
1. **A host that hangs** (suspend it with Resource Monitor). One key may
   take a tenth of a second; after that keys go through as plain letters.
   Conversion is back within about a minute of resuming the host.
1. **Switching away** with Win+Space, a click elsewhere or Alt+Tab in the
   middle of a composition: the text stays where it was typed.
1. **What the host gave up** when it started is under `protections` in the
   output of the `status` command ([above](#the-language-model)). If there
   is a line `did not take`, or `privileges left` is not 1, report it with
   the security software you use.

## Formatting after a reconversion

A text service cannot write formatting; the application decides what the
text it writes looks like. So tsubame writes only the characters that
change ([reconversion.md](reconversion.md)).

To try it in Word or another rich editor: commit `日本語を話す`, make `本`
bold and `語` italic, select the six characters and press 変換. Then:

| Do | What should happen |
|---|---|
| Enter at once | Every character has the formatting it had. Ctrl+Z undoes your last edit before the reconversion, nothing else |
| Esc until the original text is back | The same |
| →, choose another word for `話す` (`離す`), Enter | `日本語を` keeps its formatting. The new characters have the formatting the application gives them, usually that of the characters they replace |

After a **changed** reconversion, Ctrl+Z may bring back only a part of the
original text or nothing of it: whether the change becomes an undo step is
the application's decision.

If formatting is lost, report the editor and its version, and the
formatting before and after.

## Live conversion

The text converts while you type, without Space
([live-conversion.md](live-conversion.md)). It is on by default. It does
not run in sandboxed applications, in programs run as administrator or in
the katakana and full-width modes; there the keys work as in the tables
above.

```powershell
tsubame live status          # on or off, the preset, what Enter does
tsubame live off             # or on
tsubame live preset calm     # steady (the default), eager, calm
tsubame live enter shown     # twice (the default), shown, convert
tsubame settings reset live  # back to the default: on
```

The 入力 page of the settings window has the same. A program takes the
change when you switch to it, or with the next text you start about a
second later.

* The preset says when a word converts: with `steady` when you begin the
  next word or pause, with `eager` at once, with `calm` one word later than
  with `steady`.
* `live enter` says what Enter does while a part is still kana: `twice`
  converts and shows it, and a second Enter commits (with nothing left in
  kana, the first one commits); `shown` commits what is on screen;
  `convert` converts and commits.

What is different from [the keys](#the-keys) above:

| Key | Typing, live | After Space |
|---|---|---|
| Space, 変換 | convert what is shown, phrase by phrase, with candidates | the next candidate |
| Enter | as `live enter` says | commit |
| Esc | discard | close the list; again: back to live typing |
| Ctrl+. | go to the next phrase the model was unsure of, with its candidates open | the same, from the phrase in focus |
| F6 to F10, 無変換 | write the text in that form; it goes on without live conversion | the same, for the phrase in focus |

The word the cursor is moved into shows as kana.

What to try:

1. **A sentence.** `kyouhaiitenkidesune`: the text converts one word behind
   the cursor, and the last word when you stop for a moment, without
   flicker and without lagging behind fast typing.
1. **A last ん typed with one `n`.** `konosyasin`, then Enter: この写真. Type
   it again and wait a moment without Enter: it becomes この写真 by itself,
   and Backspace then takes back only the `n`.
1. **Your choice stays.** Press Space, choose another candidate for a
   phrase, wait a few seconds, then type on or press Enter. If what you
   chose ever changes by itself, please report it: that is the most
   important thing here.
1. **Corrections.** Backspace over a converted word, or type in the middle:
   the text around the cursor stays.
1. **Reconversion** is never live: nothing changes by itself after 変換.
1. **Marks under unsure phrases.** Now and then a phrase has a dashed
   underline: the model nearly wrote something else. Ctrl+. opens its
   candidates with the model's alternative right after what is shown.
   `tsubame settings set live.unsure off` switches the marks off.
1. **The blue line under what the model changed.** Type
   `totemokireinajidesune`: the dictionary writes 地, the model 字, with a
   blue underline. In the list of that phrase the model's entry has a ✦ at
   its right end. The line goes away when you choose something else or
   commit.

Both marks need the language model, and there are none in private mode.
Some programs draw every underline alike, and in high contrast the line has
the ordinary colour.

## Your own words

**Bringing your dictionary over.** First write it to a text file:

* **Microsoft IME**: IME settings > 学習と辞書 > ユーザー辞書ツールを開く,
  then ツール > 一覧の出力, with or without the *Unicode* box.
* **Google Japanese Input**: in its Dictionary Tool, 管理 >
  選択した辞書をエクスポート.

Then read it in: 辞書と学習 > ほかの IME の辞書を取り込む... in the settings
window, 取り込み... in the dictionary tool, or on the command line
([how](#what-to-try)):

```powershell
tsubame userdict import exported.txt --dry-run   # what is in the file; changes nothing
tsubame userdict import exported.txt
tsubame userdict list                            # everything, in the same format
```

The words work from the next key on, in every program. `import` says how
many entries it added, which lines it could not read, and which parts of
speech it did not know (those become nouns). If something of an export is
not read, please report what `--dry-run` prints: counts and names of parts
of speech, not your words. More in [user-data.md](user-data.md).

**What tsubame keeps, and deleting it.** Everything is in
`%LOCALAPPDATA%\tsubame`. Other accounts without administrator's rights
cannot read it; the programs you run can. Only the input history and the
words you took off the suggestions are encrypted
([what that protects from](user-data.md#encryption)):

| File | Contents |
|---|---|
| `user-dictionary.tsv` | your words |
| `learning.tsv` | the conversions you corrected, and words you committed that no dictionary has: readings and spellings, not your sentences |
| `input-history.tsv` | the phrases you committed, for the suggestions. **This is what you wrote**. Encrypted: only your Windows account can open it |
| `hidden-suggestions.tsv` | the words of the dictionaries you took off the suggestions. Encrypted too |
| `learning.off` | present while learning is switched off |
| `settings.tsv`, `keys.tsv`, `romaji.tsv` | your settings, key table and romaji table |

`tsubame learning off` stops learning, the input history and the use of
both (`on` resumes them). `tsubame learning clear` forgets what was learned
and the input history, `tsubame suggest clear` the history alone. The
settings window does the same. To delete everything, end `tsubame-host.exe`
in Task Manager and delete the folder; uninstalling does not delete it.

Nothing typed into a password field reaches the host. In a private browser
window and in private mode nothing is learned or stored. tsubame knows a
password field or a private one only if the application marks it; any other
field is ordinary text.

## Diagnostics

tsubame keeps no log of what is typed. What follows prints states, counts
and times, never text you typed.

**`diagnose.ps1`** prints the state of the installation. Run it in an
ordinary PowerShell window; one run as administrator sees the host of
programs run as administrator.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\diagnose.ps1"
```

It shows the Windows version, the installed files and whether Windows can
load them, the registration, your keyboard list, the host's answer, the
model, and how many entries your user data has. Read it before you post
it: it has the languages of your keyboard list and the path of your data
folder, which usually contains your account's name.

**Debug output.** In PowerShell as administrator, run the same command with
`-Trace On`, restart the program you are looking at, and watch with a
debug-output viewer such as Sysinternals DebugView. The lines start with
`tsubame:` and have a fixed message and a number. `-Trace Off` ends it, and
so does an update.

**Crashes.** The installer excludes from Windows' crash reports those of
tsubame's programs whose memory can hold what you type. The reports of your
applications are their own, and can hold the text you were typing
([user-data.md](user-data.md#crash-reports)).

### The test probe

`tsubame-tsf-probe.exe` repeats CI's tests on your machine. It is not
in the installer: take it from the CI artifact **tsubame-windows** of the
same build ([below](#installing-with-the-scripts)).
Sandboxed programs can run it only from Program Files, so copy it there as
administrator, run it in an ordinary PowerShell window, and delete the
folder afterwards:

```powershell
Copy-Item .\tools "C:\Program Files\tsubame-probe" -Recurse    # as administrator
cd "C:\Program Files\tsubame-probe"
.\tsubame-tsf-probe.exe run --host "C:\Program Files\tsubame\tsubame-host.exe"
.\tsubame-tsf-probe.exe sandboxed --as appcontainer     # or --as low
.\tsubame-tsf-probe.exe strict
```

`run` types into a window of its own for some minutes, `sandboxed` from
inside a sandbox (a host has to be running), `strict` in a program with
strict Control Flow Guard and, where the processor has them, shadow stacks.
Leave the keyboard and the mouse alone meanwhile. The output has only the
probe's own test words. The probe restarts the host, changes learning, live
conversion and your user dictionary, and puts everything back at the end;
if you interrupt it, check `tsubame learning status`, `tsubame live status`
and `tsubame userdict list`.

## If input stops working

In this order:

1. **Switch to another input method with Win+Space.** It takes over at
   once, in every program.
1. **If one program is frozen**, end it in Task Manager (Ctrl+Shift+Esc).
   Ending `tsubame-host.exe` there is safe at any time: a new host starts
   later.
1. **Uninstall**: *Settings > Apps > Installed apps > tsubame > ⋯ >
   Uninstall*. This works with the mouse alone.
1. **If the desktop is unusable after signing in**, sign in with another
   account and uninstall from there. An account that has not added tsubame
   to its keyboards does not load it.
1. **If there is no other account**, start the Windows Recovery Environment
   (hold Shift while choosing *Restart* on the sign-in screen, or interrupt
   the start three times), choose *Troubleshoot > Advanced options >
   Command Prompt*, and rename the installation directory:

   ```bat
   ren "C:\Program Files\tsubame" tsubame.off
   ```

   The Windows drive may have another letter there; `dir C:\`, `dir D:\`
   find it. Without the files Windows skips tsubame. Sign in, remove the
   keyboard in Settings, uninstall tsubame and delete the folder
   `tsubame.off`.

## Uninstall

*Settings > Apps > Installed apps > tsubame > ⋯ > Uninstall*. This removes
the programs, the language model, the Start menu entries and the update
task, and takes tsubame out of the keyboards of the account that
uninstalls. Files that open programs still use are deleted when Windows
next starts.

What stays:

* your words, what was learned, the input history and your settings, in
  `%LOCALAPPDATA%\tsubame`. Delete the folder if you do not want them;
* in other accounts that added the keyboard, an entry in their keyboard
  list, which they can remove in Settings;
* Japanese in your language list, if the installer had to add it;
* in your account's registry, `HKCU\Software\tsubame`: a mark that the
  welcome was shown.

## Installing with the scripts

For someone who builds tsubame or tests a build of CI.

**On a machine you use every day, install with the MSI only.** The scripts
run as administrator with your environment and your PowerShell settings,
which every program you run can change. Give the commands as written here,
with `-NoProfile` and the literal path; that keeps out the most obvious of
those settings, not all of them.

The workflow *Windows frontend* has two artifacts:
**tsubame-windows-installer**, an MSI without the language model, and
**tsubame-windows**, the same files with the scripts and the test probes.
For the second:

1. Open the zip's Properties and tick *Unblock* before you extract it.
   Otherwise PowerShell refuses the scripts.
1. In **Windows PowerShell as administrator**, in the extracted directory:

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
   ```

   The script first checks that Windows can load the files, and changes
   nothing if it cannot ([messages](#if-the-installation-fails)).
   `-AddToLanguageList` adds tsubame to the keyboards of the account
   that runs it; without it, add the keyboard in Settings. `-NoAutostart`
   leaves the host to be started by the first key.
1. Restart the programs you want to test in, or sign out and in.

Such an installation has no updater, no entry in *Settings > Apps* and no
exclusion from Windows' crash reports. The MSI installs over it and
replaces it. To remove it:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\uninstall.ps1"
```

It deletes what it can and names the files it leaves: those that running
programs have loaded, which Windows deletes when it restarts, and any that a
program has open in a way that lets nobody rename them. Close that program
and run the script again. The extracted package has the same script and
`diagnose.ps1`, for an installation that failed half-way.
