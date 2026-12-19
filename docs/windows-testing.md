# Trying tsubame on Windows

This is for someone who wants to try a CI build of the Windows frontend on a
real Windows 11 machine. **Almost nothing is known from real machines**: the
build was made and tested by automation on a GitHub runner (edit controls in
a test program), and the code was written by an AI model that could not run
Windows. One person has installed it on one freshly installed x64 Windows
and reports that typing works; nothing in the list under
[What to try](#what-to-try) has been reported on. Expect problems and please
report them.

The first attempt by a person ended at the install script, on a freshly
installed Windows: `regsvr32 failed ... (exit code 3)`. That build needed the
Visual C++ runtime, which the build machine had and a new Windows does not.
Builds from the fix on need nothing but Windows, and the first of them
installed on that same machine. If you see that message, or
any other failure of the install script, go to
[If the installation fails](#if-the-installation-fails).

## Before you start

**Use a virtual machine or a spare machine**, and take a snapshot (or create a
restore point) first. An input method is a DLL that Windows loads into every
program you type in. A bug in it can crash or freeze those programs, including
the Windows shell. tsubame is built to fail towards "keys pass through as if
tsubame were not there", but that has not been proven on real applications.

What you need: Windows 11 on a 64-bit Intel or AMD machine (ARM64 is not
supported yet), and an account that can run PowerShell as administrator.
**Nothing else has to be installed first**: no Visual C++ redistributable,
no other runtime. A freshly installed Windows is the case the package is
built for, and the one worth testing.

What limits the damage, by design:

* tsubame is only loaded for user accounts that add it to their keyboards.
  Other accounts on the machine never load it.
* It is not loaded on the sign-in screen or other secure desktops, so it
  cannot stand between you and signing in. (It is loaded into the shell after
  you sign in, if tsubame is the selected input method at that moment.)
* Registry entries that point to a missing file are harmless: if the DLL is
  renamed or deleted, Windows skips it.

## What you will be warned about

The build is **not signed**. Code signing is a later decision.

* **The download.** Windows marks the downloaded zip as coming from the
  internet. Before extracting it, open its Properties and tick *Unblock* (or
  run `Unblock-File tsubame-windows.zip`). Otherwise PowerShell refuses to run
  the scripts, or asks about each one.
* **PowerShell.** The scripts are unsigned, so they are run with
  `-ExecutionPolicy Bypass` as shown below. That applies to that one command
  only.
* **Smart App Control.** If Smart App Control is *on* (Windows Security → App
  & browser control), Windows will not load an unsigned DLL and tsubame
  cannot work. The install script looks before it copies anything, says so
  and stops; `diagnose.ps1` prints the state too (*on*, *evaluation* or
  *off*). A freshly installed Windows 11 can start in *evaluation*, which blocks
  nothing yet but can switch itself to *on* later, and from then on tsubame
  is not loaded any more. Do not turn Smart App Control off on a machine you
  care about just for this: it cannot be turned back on without reinstalling
  Windows. Use a VM. (Nobody has run tsubame on a machine with Smart App
  Control on; what the scripts print there was only tried by switching
  PowerShell's restricted mode on by hand, on a machine without it.)
* **Antivirus.** An unsigned program nobody has seen before, which is loaded
  into other programs and reads the keyboard, is what antivirus heuristics
  look for. A warning from Microsoft Defender or another product is possible.
  tsubame's programs make no network connections. The only files they
  write are your user dictionary and what was learned from your corrections,
  in `%LOCALAPPDATA%\tsubame` (see [Your own words](#your-own-words)). The
  one script that downloads something does so only when you run it (see
  [The language model](#the-language-model-optional)).
* **Applications that only load signed code.** Some programs refuse unsigned
  DLLs on their own. In those, tsubame will not appear or will not work.

## Install

**On a machine you use every day, install with the MSI**
([With the installer instead](#with-the-installer-instead)), not with
`install.ps1`: the scripts run elevated with your environment and your
PowerShell settings, which every program you run can change (the second
security review, N2). The scripts are for development and testing; where
this guide shows one run elevated, it is written with `-NoProfile` and the
installation's literal path, which keep the most obvious of those out.

1. Open the pull request or commit on GitHub → *Checks* → *Windows frontend* →
   *Summary* → *Artifacts* → download **tsubame-windows**. With the GitHub
   CLI: `gh run download <run id> -n tsubame-windows -D tsubame-windows`.
1. Unblock and extract the zip (see above).
1. Open **Windows PowerShell as administrator**, go to the extracted
   directory, and run:

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
   ```

   It first checks that this Windows can load tsubame's DLLs and start its
   host, prints the state of Smart App Control, and changes nothing if the
   check fails (see [If the installation fails](#if-the-installation-fails)).
   Then it copies
   the files to `C:\Program Files\tsubame`, registers the text
   service for 64-bit and 32-bit programs, and makes the engine host
   (`tsubame-host.exe`, a background program without a window) start when you
   sign in. `-NoAutostart` skips the last part; the text service then starts
   the host when it is first needed.
1. Add the keyboard: *Settings → Time & language → Language & region →
   Japanese → ⋯ → Language options → Keyboards → Add a keyboard → tsubame*.
   If Japanese is not in your language list, add it first. (Running
   `install.ps1 -AddToLanguageList` does this step for the account that runs
   the script; only use it if that is the account you will test with.)
1. Sign out and in again, or at least restart the programs you want to test
   in. Programs that were already running may not see a new keyboard.
1. Select tsubame with **Win+Space**. The taskbar's input indicator shows
   **A** (direct input) or **あ** (Japanese input) next to the clock. A
   program you have not typed Japanese in starts with A, as with the input
   methods you know: press 半角/全角 (or Alt+\`), or click the A.

### With the installer instead

The same run has the artifact **tsubame-windows-installer**: `tsubame.msi`,
built from the same files. Unblock it (see above) and double-click it, or
run `msiexec /i tsubame.msi /l*v install.log` from an elevated prompt. It
installs what `install.ps1 -AddToLanguageList` installs, for the account
that runs it, but for the test probes ([Diagnostics](#diagnostics) says
how to run them from the package), excludes tsubame's programs from
Windows' crash reports ([user-data.md](user-data.md#crash-reports)), and
puts tsubame in *Settings → Apps* for uninstalling.
Running it over an installation made by `install.ps1` replaces that
installation. It does not run `install.ps1`'s checks first; if anything
fails, it takes everything back, and `install.log` says where (search for
`Return value 3`). [installer.md](installer.md) has the details.

Double-clicked, it shows its pages: the terms of use with a box to accept
them and a box *Check for updates automatically* (ticked: once a day the
updater asks GitHub for a newer release; [updater.md](updater.md) has what
it checks), progress, and a last page saying what happened. In
Japanese when Windows' display language is Japanese, English otherwise.
CI presses through them in both languages and keeps pictures of each page
in the **windows-probe-evidence-installer** artifact (`installer/page-*.png`). What
only a person can judge:

- **How the Japanese reads**: no boxes or question marks, nothing cut off
  at an edge or hidden behind another line, on every page and in the
  licence text. And the same in English with another display language.
- **Without a mouse**: Tab goes through the licence text, the two boxes
  and the buttons; Space ticks a box; Enter presses *Install* once the
  terms are accepted; Esc asks whether to cancel. With Narrator
  (Ctrl+Win+Enter): the headings, the boxes and the buttons are read out.
- **Over an older build, with programs open you typed in** (Notepad, a
  browser): whether a page *Programs are using tsubame* comes, and whether
  *Continue* goes on without closing them; the last page says they use
  the new version after a restart. Is that true when you type in them
  again, and after you restart them? While they still run the older
  version, the settings window's 更新 page should name them under the
  installed version, and each should leave that list once you restart it.
  If the older build is one after v0.3.0, the first candidate or
  suggestion list you open in such a program should have two lines under
  it saying it runs the previous version, read out by Narrator, gone once
  the list closes and not back in that program. Are they easy to
  understand, and are they in the way? If you cleared *Check for updates
  automatically* when you installed the older build, the box is cleared
  this time too (as a standard user approving with an administrator's
  password, too: CI's account is an administrator).
- **Run it again**: *Repair*, then *Remove*. After *Remove*, install again:
  your own words and settings are still there.
- **Updates**: the settings window's 更新 page shows the version, your
  answer and the last check. Press 今すぐ確認する (also as a standard
  user): within a minute the last check should change. Releases offer
  updates since v0.1.0 (2026-12-14, with a signed update manifest): with
  an older build installed it should download the newer one, install it
  with no window, and say so. (Before that release it said
  更新を配布しているリリースはまだありません.) Is what it says clear? Switch it
  off: 今すぐ確認する is greyed out and nothing is asked for. Task
  Scheduler has the task `tsubame-update`, and, for an administrator,
  `C:\Program Files\tsubame\updates\update.log` says what each check did
  (a standard user cannot open that folder's files, but for the
  `status.txt` the settings window reads).

## If the installation fails

The install script says why, in words, and leaves the machine as it was: if
the failure comes after it has started copying, it runs `uninstall.ps1`
itself and then lists what is still there, if anything ("Nothing of tsubame
is left on this machine" is the normal ending). What the messages mean and
what to do:

| The script says | It means | What to do |
|---|---|---|
| `regsvr32 failed for ...\tsubame_tsf.dll (exit code 3)` and nothing else | The package is from before the fix (built from a commit older than the one that added `check-load.ps1`): its files need the Visual C++ runtime. | Download a newer build. To use that old package anyway, install Microsoft's *Visual C++ Redistributable*, both x64 and x86. |
| `It needs VCRUNTIME140.dll` (or `MSVCP140.dll`, `api-ms-win-crt-...`), `which this Windows does not have` | The same, in a newer package: it was built wrongly. CI is meant to make this impossible. | Report it with the output of `diagnose.ps1`. |
| `It needs <another>.dll, which this Windows does not have` | tsubame uses a part of Windows that this edition or version lacks. | Report it, with the Windows version (`diagnose.ps1` prints it). |
| `Windows error 4551` or `1260` (or another), `a policy of this machine refusing the file`; or `Smart App Control: ON`; or `PowerShell language mode: ConstrainedLanguage` | Smart App Control, App Control for Business or AppLocker does not let unsigned code run. | Nothing to fix in tsubame until it is signed. Use a machine or VM without that policy; do not switch Smart App Control off on a machine you care about. |
| `Wrong architecture` | A file is in the place of the one for the other kind of program, or the machine is not x64. | Extract the zip again, keeping `x64` and `x86` as they are. |
| `Windows error 225`, `the antivirus program refusing the file` | The antivirus removed or blocked a file. | Its history says which; a VM without that product, or an exclusion for the package directory, if you accept that. |
| `exit code 5 ... DllRegisterServer reported an error` | The DLL was loaded and could not write its registration. | Report it with the output of `diagnose.ps1`. |

After a failure, run **`diagnose.ps1` from the extracted package** (the
installed copy is gone) and include its output in the report:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\diagnose.ps1
```

Its section *Can Windows load it* has the state of Smart App Control,
whether PowerShell is restricted, whether the Visual C++ runtime DLLs are
present (tsubame does not need them; on a fresh Windows they are absent),
and for each of tsubame's DLLs whether Windows loads it here, with the
Windows error and the name of a missing DLL if not. `check-load.ps1` is the
script that finds this out; it can be run on its own (its first lines say
how). If Windows blocked a file by policy, Event Viewer has the details
under *Applications and Services Logs → Microsoft → Windows → CodeIntegrity
→ Operational*.

Should the script stop in a way that leaves something behind (it says what),
`uninstall.ps1` from the same package removes it; it is safe to run on a
partial installation and more than once.

## The language model (optional)

Without it tsubame converts with its dictionary alone, as it did before.
With it, a small language model reads each conversion after the dictionary
has answered and says where it would have written something else; the
engine host then offers the conversion the model does not object to. The
model is not in the package (74 MB, and its own license: see
`licenses\THIRD_PARTY_NOTICES`). To get it, in an elevated PowerShell:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\fetch-model.ps1"
```

The script downloads one file from the address in `models.lock` (a model
hub, at a pinned revision), checks its size and SHA-256 against the same
file, and puts it into `C:\Program Files\tsubame\models`. `-List` shows what
it would fetch without fetching. Nothing else in tsubame ever downloads
anything, and the programs check the hash again every time they load the
file.

Then ask the host, twice, a few seconds apart, in an ordinary PowerShell:

```powershell
& "C:\Program Files\tsubame\tsubame-host.exe" status
```

(The first question is what makes the host look for the file; no restart is
needed.) The line `neural lane` says `ready`, or why not: `no model
installed`, a file that is not the pinned model, a processor too old for
the inference program (it needs AVX2), a machine on which the model is too
slow to be of use. None of those is an error: tsubame then converts with
the dictionary alone.

**What you should see.** In this build the model's result shows in one
place: after **Space**, as the conversion (if you have not touched it yet:
the first press only), sometimes a moment after the dictionary's
conversion appeared. Nothing changes while you type, and nothing changes
once you have chosen a candidate or moved between phrases. Whether it is
*better* is what we would like to hear: sentences where the conversion
changed for the worse after Space, or flickered, are worth reporting with
the reading you typed.

**What runs.** A second background program, `tsubame-infer.exe`, started
by the host, at below-normal priority, in an AppContainer of its own (the
sandbox of Store applications) with none of their capabilities: it cannot
read your files, write anything, start programs or use the network. Those
are precautions for a large body of third-party code that sees what is
being typed, not signs of anything it does: it has no network code. What
the sandbox does **not** cover is written down in `docs\ipc-security.md`.
Earlier versions had `install.ps1` add two Windows Firewall rules for it
instead; installing this version removes them.

Please try, and note:

* Task Manager → Details: `tsubame-infer.exe` should use CPU only in short
  bursts while you type, and none otherwise. On a laptop: does the fan
  notice?
* **End `tsubame-infer.exe`** in Task Manager while typing. Typing and
  conversion must go on without a pause; a new one appears within a few
  seconds of your typing again. `tsubame-host.exe status` counts it under
  `processes`.
* **Something heavy beside it** (a build, a video export on all cores):
  typing must stay as fast as without the model, and the heavy work must
  not get noticeably slower than with the model's lane switched off. The
  model's results arrive later and fewer of them, rather than suddenly
  none; with every core busy they may stop (status: `out of time` counts
  up, then `resting: verifications did not fit their time`, a few seconds
  at a time). Within a few seconds of the heavy work ending and your
  typing again, they must be back.
* **A password field and a private browser window**: `verified` in the
  status output must not grow while you type there. Nothing typed in such
  a place is given to the inference program.
* **An elevated program** gets its own host and with it its own
  `tsubame-infer.exe`, in a sandbox just like the other one.
* **Its sandbox.** `tsubame-host.exe status` (in an ordinary PowerShell)
  ends the line of the inference process with `taken away: no files, no
  sockets, no child processes, low priority`. If you have Process Explorer
  (Sysinternals), its *Integrity* column says `AppContainer` for
  `tsubame-infer.exe`. If the line `neural lane` says `the inference
  process could not be confined` instead, Windows refused to make the
  sandbox; the host then does not start the program without it, the
  language model stays off (typing and conversion go on with the
  dictionary alone) until the host restarts or the model file changes, and
  `diagnose.ps1` shows the same line. Please report that with the output of
  `diagnose.ps1`. If it says `restarting the inference process` for more
  than a minute, with `processes` counting failed starts, or `the inference
  process cannot be started`, the program failed to start for another
  reason; that is worth reporting too. The host registers a sandbox
  profile each time it starts the program and deletes it before the program
  runs, so `%LOCALAPPDATA%\Packages` should never hold a
  `tsubame.inference.*` folder for long; one that stays (other than after
  you ended the host in Task Manager) is worth reporting. The uninstaller
  removes them.
* **On Windows 10**, if you have such a machine (version 1709 or later,
  which the sandbox needs). The automated tests run on Windows Server only,
  and nobody has started the language model on Windows 10: does the status
  show the line above, and do conversions get checked?
* **With antivirus or other security software that is not Microsoft's.**
  Many such products put DLLs of their own into every program. The sandbox
  lets only DLLs signed by Microsoft load into `tsubame-infer.exe`, so such
  a DLL is refused there. What happens then has not been seen by anyone:
  the program may start without it (the status shows the line above), or
  fail to start (the status says one of the failures above). Either way,
  please report it with the product's name, and whether the product
  reported anything about `tsubame-infer.exe`.
* **Without the model again**: end `tsubame-host.exe` in Task Manager
  (the inference program ends with it), delete
  `C:\Program Files\tsubame\models` (elevated), and type something: the
  host that is started then says `no model installed`.

## What to try

Keys in this milestone, with the default key table (Microsoft IME's; see
[Other key tables](#other-key-tables) for ATOK's and your own). "Typing" is
while kana are being typed (dotted underline), "converting" after Space
(solid underline, the focused phrase bold).

**Live conversion is on by default**: the text converts while you type,
one word behind the cursor ([Live conversion](#live-conversion), which has
its own keys and checks). The table and the items below describe typing
with it off, as Microsoft IME and Google Japanese Input type by default.
Switch it off for them (`tools\tsubame.exe live off`, or the settings
window's 入力 page), and back on afterwards (`tools\tsubame.exe live on`);
most of them are worth trying both ways.

| Key | Nothing being typed | Typing | Converting |
|---|---|---|---|
| small letters | start typing | romaji → kana | commit the conversion and start typing again |
| digits | start typing | the digit, shown full-width (`１`); in the suggestion list, 1–9 commit that suggestion | 1–9 pick from the list when it is open; otherwise as letters do |
| symbols (`?` `!` `(` …) | start typing | the full-width symbol (`？`); `-` `,` `.` `[` `]` `/` `~` give `ー` `、` `。` `「` `」` `・` `〜` | as letters do |
| a capital letter (Shift) | start a Latin word | start a Latin word: from here on keys are typed as they are (`Windows11`), until the text is committed or the cursor moves; after two capitals or more (`PC`) a small letter is kana again | as letters do |
| Space | a full-width space (Shift+Space: an ordinary one) | convert; in the suggestion list, the next suggestion | next candidate (Shift+Space: previous); the second press opens the list |
| 変換 | reconvert (再変換): the selection, or with nothing selected the phrase at the cursor, becomes a conversion again | convert | next candidate |
| Tab, Shift+Tab | | enter the suggestion list at the first, the last suggestion; in it, next, previous | next, previous candidate |
| ↑ ↓, PageUp, PageDown | | ↓ and ↑ as Tab and Shift+Tab | move in the candidate list, a page at a time; ↑ from the first candidate goes to the end of the list, the forms with labels ([candidate-list.md](candidate-list.md)) |
| ← →, Home, End | | move the cursor inside what was typed | move to another phrase |
| Delete | | delete what is behind the cursor | |
| Shift+←, Shift+→ | | | make the focused phrase shorter, longer |
| Enter (Ctrl+M) | | commit what is shown (in the suggestion list: the selected suggestion) | commit what is shown |
| Esc | | discard; in the suggestion list, leave it | close the list; again: back to kana; again: discard (after a reconversion: the original text is back) |
| Backspace (Ctrl+H) | | delete what is in front of the cursor; in the suggestion list, leave it | back to kana |
| Ctrl+Delete | | in the suggestion list: forget the selected suggestion, if it came from what you typed before | |
| Ctrl+Backspace, right after Enter | what was just committed is back as it was before Enter, to choose again | | |
| F6, F7, F8 (Ctrl+U, I, O) | | hiragana, katakana, half-width katakana | the same, for the focused phrase |
| F9, F10 (Ctrl+P, T) | | the keys you typed as full-width letters, as letters | the same, for the focused phrase |
| 無変換 | katakana mode, then half-width katakana, then hiragana | katakana, then half-width katakana, then hiragana | the same, for the focused phrase |
| 半角/全角, Alt+\` | switch between Japanese and direct input | | |
| 変換, in direct input | switch Japanese input on; a selection is reconverted as well | | |
| ひらがな (カタカナ/ひらがな key) | hiragana mode | the same; what was typed is shown in hiragana | the same |
| Shift+ひらがな | katakana mode | the same; what was typed is shown in katakana | the same |
| 英数 | hiragana ↔ direct input | | |
| Shift+無変換 | full-width ↔ half-width alphanumeric (direct input) | | |
| Ctrl+Caps Lock | hiragana mode | | |
| あ (the ImeOn key, newer Japanese keyboards only) | hiragana mode, also from direct input | the same | the same |
| Shift+あ | katakana mode, also from direct input | the same | the same |
| Ctrl+あ | reconvert, as 変換 does; also from direct input | nothing | nothing |
| Alt+あ | switch between kana input and romaji input ([Kana input](#kana-input)) | the same | the same |
| A (the ImeOff key) | direct input | commit, and direct input | the same |
| Ctrl+A | katakana mode, then half-width katakana, then hiragana (as 無変換) | katakana, then half-width katakana, then hiragana | the same, for the focused phrase |
| Shift+A | | full-width letters: small, capitals, capitalised in turn (as F9) | the same, for the focused phrase |
| Ctrl+F7, in Japanese input | word registration, with the selected text as the word (in direct input, and while typing, the key is the program's) | | |
| Ctrl+Z, or Backspace over all of it, right after a commit | the application undoes or deletes it, and tsubame unlearns what the commit taught | | |

Please try, and note what happens in each. The first group is new in this
milestone; nobody has seen any of it on a real machine.

<!-- Every item is written "1." and Markdown numbers them: add a new item at
the end of its group, and refer to items by their bold title, never by
number (CONTRIBUTING.md, "Shared files"). -->

**The mode**

1. **The indicator.** Is there an あ / A next to the clock when tsubame is
   selected? Is it readable on a light and a dark taskbar, and at 150%
   scaling? Does a click switch the mode? Does the list of input methods
   (Win+Space) show tsubame with its icon, the swallow? Is it readable
   there at 100% and at 150%?
1. **The mode keys.** 半角/全角 on a Japanese keyboard; Alt+\` on any
   keyboard (does the window's menu bar light up afterwards? it must not);
   変換 from direct input. In Notepad, a browser, a terminal.
1. **The starting mode.** A newly started program should show A. Switch one
   window to あ, go to another program and come back: is the mode what you
   left? What does a second window of the same program do? Does anything
   switch it back by itself? Tell us if "starts with A" is what you want.
1. **A field that asks for letters** (a web form's email or number field, a
   password manager's field): some applications switch the input method off
   for these. Does the indicator follow?

1. **The five input modes** (a Japanese keyboard helps; on another
   keyboard only Ctrl+Caps Lock and the mode button reach them). Shift+
   カタカナ/ひらがな: the indicator shows カ and `neko` Enter gives ネコ.
   無変換 with nothing typed: カ, then ｶ, then あ. Shift+無変換: Ａ, and
   `ok` gives ｏｋ; again: A, plain letters. 英数: あ and back to A.
   Ctrl+Caps Lock: あ; **does Caps Lock also switch on** (the letters you
   type afterwards in direct input in capitals)? Switch the mode in the
   middle of typing `kyou`: is what tsubame shows what Microsoft IME shows?
   Does the indicator's tooltip name the mode? Which of these keys does
   something different in Microsoft IME on your machine?
1. **Other key tables** ([below](#other-key-tables)): if you use ATOK's
   keys in Microsoft IME, or Google Japanese Input with its ATOK, MS-IME or
   Kotoeri keymap, choose that preset and type as you always do. Which key
   does something else, or nothing? If you have a keymap exported from
   Google Japanese Input, read it in (the settings window: キー操作 →
   自分のキー設定, or `keys import`): which lines does it leave out, and do
   you miss them?

1. <a id="kana-input"></a>**Kana input**, if you type with the kana printed on a Japanese
   keyboard (or want to try): in the settings window, 全般 →
   ローマ字入力・かな入力 → かな入力; or in PowerShell,
   `& "$env:ProgramFiles\tsubame\tools\tsubame.exe" settings set input.method kana`;
   or Alt+あ on a keyboard that has the あ key. Within about a second, in
   the program you are typing in, the keys type their kana. Please try:
   か then ゛ (the @ key) gives が; は then ゜ (the [ key) ぱ; う ゛ ゔ; the
   ろ key (next to the right Shift) ろ and the ¥ key ー (they must differ);
   Shift with 3, 0, Z: ぁ, を, っ; Shift with , . /: 、 。 ・; Shift with
   [ and ]: 「 」. ねこ (the , and B keys) Space: 猫. Is anything different
   from Microsoft IME on your machine? In particular: Backspace right
   after が (tsubame deletes all of it); F10 after ちか (tsubame writes the
   keys you pressed, `at`); the digit keys while the candidate list is
   open (tsubame picks a candidate); Shift with the keys that have no
   small kana. **On a 101/102-key (US) keyboard** with Windows set to an
   English keyboard for Japanese, tsubame follows Windows' layout: ろ is
   the `` ` `` key, ー is Shift+`-`, 「 」 are Shift+`[` and Shift+`]`. Is that
   what Microsoft IME does on your keyboard? With a keyboard layout that
   has no kana at all, tsubame places them the same way. Alt+あ switches back to
   romaji in every program; nothing on screen shows which one is on (the
   settings window shows it the next time it is opened, or within two
   seconds if it is open). To go back: ローマ字入力 in the window, or
   `... tsubame.exe settings reset input.method`.
1. **The あ and A keys** (ImeOn and ImeOff, on newer Japanese keyboards
   only), with Shift, Ctrl and Alt, as in the table above: do they do what
   they do in Microsoft IME, with nothing typed, while typing and while
   converting?
1. <a id="romaji-table"></a>**Your own romaji table**, if you changed yours in Google Japanese
   Input (or want to try): export it from its romaji table editor
   (プロパティ → 一般 → ローマ字テーブル の 編集... → 編集 → エクスポート...),
   then in the settings window 全般 → ローマ字テーブル... →
   読み込むファイルを選ぶ. Before anything changes, the window says what is
   in the file: how many rules, which lines it leaves out, and, for a table
   it refuses, which lines and why. Is that clear, and right? Then
   このテーブルを使う: in the program you type in, the next word should
   follow your rules, the symbol keys in them (`;`, `'`) included.
   書き出し... writes the table in use to a file (try reading it into Google
   Japanese Input), 標準に戻す... goes back to the built-in table. The same
   on the command line: `& "$env:ProgramFiles\tsubame\tools\tsubame.exe" romaji import <the file>`
   (`--dry-run` first only reports), `romaji export`, `romaji reset`.

**Typing**

1. **Symbols and digits.** `?`, `!`, `(`, `)`, `"`, `1` in Japanese input:
   full-width (`？！（）”１`). Convert `2024nen`: the digits should come out
   half-width (`2024年`), with the full-width form further down the list. Do
   `1,000` and `3.14` come out the way you want? (Today: `１、０００` and
   `３。１４`; say what Microsoft IME gives you.)
1. **A Latin word in a sentence.** `Windows` with a capital W, in the middle
   of Japanese text: it should stay `Windows`, and convert with the rest
   (`Windows11wotukau` Space). `PCwokau` should give `PCを買う`. Is this what
   Microsoft IME and Google Japanese Input do for you? Where it differs,
   which do you want?
1. **Laughter.** `kusawww` should show `くさｗｗｗ` as you type and give
   `草ｗｗｗ`, never `っっw`; so should `ww` alone (`ｗｗ`), and `ww.` gives
   `ｗｗ。`. The letters are full-width; F10 gives `www`, F9 `ｗｗｗ`. A
   doubled consonant is as before: `wwa` gives `っわ`, `kitte` `きって`,
   `sugggoi` `すっっごい`; `kkk` and `zzz` at the end are letters, as typed
   ([romaji.md](romaji.md)). Does laughter come out as you expect in
   every program, live conversion on and off?
1. **The cursor inside what you type.** Type `nekosakana`, press ← three
   times, type `ga`: ねこがさかな, and the cursor should be visible where
   you type. Delete, Backspace, Home, End. Does every program show the
   cursor in the right place?
1. **Taking a commit back.** Convert something, press Enter, then
   Ctrl+Backspace at once: the conversion should be back, with the phrases
   and choices it had. Choose something else, Enter. In which programs does
   it work? (It needs the program to let tsubame read its text; Notepad and
   browsers should, old-style text boxes do not, and there the key does
   nothing.)
1. **A slow or busy program**: type fast into something that is busy (a
   large document, a web page that is loading). Does anything arrive out of
   order, or twice?
1. **A read-only field**: nothing should be composed, and shortcuts should
    work as in direct input.

**Converting**

1. **Phrases.** `kyouhaharedesu` Space: two phrases. → and ← move between
   them; Space on each shows its own candidates. Shift+← makes the first one
   shorter (今日 | は | …) and Shift+→ longer again. Enter commits all of it.
1. **F6 to F10, 無変換**, while typing and on one phrase of a conversion.
   Does F10 open the program's menu instead? (It must not while something is
   being typed.)
1. **Esc, three times** from an open candidate list: list closes, back to
   kana, gone.
1. **A long list.** `kou` Space Space, then hold ↓ (or press PageDown) past
   the 64th candidate: the list should go on without a pause you notice,
   with the single kanji (`交`, `構`, `硬`, …) after the words, and the
   footer should end in `+` while there is more. Go back with ↑ and
   PageUp, and forward again: nothing should move or appear twice. Pick a
   kanji far down with its digit and press Enter: what you saw is what is
   typed. Try `shou`, `kan` and `ki` too.
1. **The forms at the end of the list.** `neko` Space, then ↑: the list
   should open at its end, on `neko` labelled すべて小文字, with
   先頭だけ大文字, 半角英字, 全角英字, すべてカタカナ and すべてひらがな
   above it. Is each label easy to read, in light, dark and high contrast,
   and on the selected row? Enter commits what is selected; ↓ from the end
   goes back to the first candidate. `kusawww`: 半角英字 should be
   `kusawww`. Does Narrator read the label after the entry? With kana
   input (Alt+あ) only the two kana forms should be there.
1. **The space bar with nothing typed**: a full-width space. Shift+Space: an
   ordinary one. Tell us if you want the ordinary one by default.
1. **Learning.** Convert something, pick the second or third candidate,
   commit. Type it again: your choice should come first, in every program.
   Then commit a wrong choice and press Ctrl+Z at once (or delete it with
   Backspace): the next time, the old first candidate should be back.
   `tools\tsubame.exe learning status` shows how much was learned.

**Reconversion (再変換)**

1. **A selection.** Commit something (`kyouhaharedesu` Space Enter), select
    it with the mouse or Shift+←, and press 変換. It should become a
    conversion that reads exactly the same, with the candidate list open.
    Choose another candidate, Enter: only what was selected changes.
1. **Escape, three times**, instead: the list closes, the reading shows in
    kana, and the text is back as it was. Is anything lost, doubled, or
    moved? In a rich editor (WordPad, Word, a webmail editor) select
    **bold or coloured** text: does it keep its formatting when you Escape
    or commit it unchanged? For a comparison with Microsoft IME and Google
    Japanese Input, step by step, see
    [Formatting after a reconversion](#formatting-after-a-reconversion).
1. **Only the cursor.** Put the cursor inside a word and press 変換: that
    phrase alone should be taken. Then put it between two phrases: tsubame
    takes the one before. Which does Microsoft IME take? And Windows key +
    / (Microsoft IME's other reconversion key): what does it do with
    tsubame?
1. **Where it should not do anything**: a password field (the key must
    change nothing), a selection over two lines, a selection that includes
    a picture, an old-style text box (the Run dialog's, for example; there
    the key does nothing yet). If a program offers reconversion in a menu
    of its own, try that too.
1. **Nothing learned by looking.** `tools\tsubame.exe learning status`,
    then reconvert something and press Escape three times, and reconvert
    something and press Enter without changing it: the number of things
    learned must not change. Change a phrase and commit: then it may grow.
    In a private browser window it must not change at all.

**Places**

1. **Notepad**: `nihongo` Space Enter → 日本語. A long sentence.
1. **A browser** (Edge, Chrome, Firefox): a text field on a page, the address
    bar, a rich editor (webmail, a document editor).
1. **Windows Terminal** and the classic console window (`conhost`).
1. **A password field** (a web login form, the Windows credential prompt):
    typing must go in as plain letters, with no composition.
1. **A private/InPrivate browser window**: should work normally, and
    nothing you choose there should be learned (check with `learning
    status` before and after).
1. **The first key in a new place**: click into a text field (or Alt+Tab to
    another program) and type at once, in Japanese input. The first letter
    must not come out as a plain letter. This was a defect; if you see it,
    say in which program.
1. **An elevated program** (an administrator PowerShell, Registry Editor's
    Find box). The first key may go in unconverted while a separate host for
    elevated programs starts. Nothing is learned there, and your user
    dictionary is not used.
1. **Office**, an Electron application (VS Code, Slack), a chat program.
1. **The candidate window**: is it next to the text? In a program that is
    not DPI-aware (it will look blurry there; is it in the right place)?
    With the text at the bottom of the screen (it should go above the
    text) and at the right edge (it should stay on screen), also with the
    taskbar at the top or on a side.
1. <a id="several-monitors"></a>**Several monitors.** With two monitors at different scales (Settings >
    System > Display, for example 100% and 150%): type in Notepad on each
    and press Space twice: the window should be sharp, of the same size
    to the eye as Notepad's text, and next to the text on that monitor.
    Drag Notepad across to the other monitor while the window is open, then
    press Space again: the window should follow at the other monitor's
    size. Change a monitor's scale while the window is open on it: it
    should take the new size. With the other monitor left of or above the
    main one, try the text at its edges. Then the same in a program that is
    not DPI-aware (older installers, `C:\Windows\SysWOW64` programs): the
    window may be blurry, but should be next to the text.
1. **Pop-ups that close by themselves.** Type in the address bar of Edge
    or in the search box of the Start menu, and press Space twice: the
    suggestions under the box should not close because the candidate
    window came up (Windows tells them it is an input method's window).
1. <a id="dark-mode-and-high-contrast"></a>**Dark mode and high contrast.** In Settings > Personalization >
    Colors, set "Choose your mode" to Dark (or Custom with the app mode
    Dark), then type in Notepad and press Space twice: the candidate window
    and the list of suggestions should be dark, with white text and a light
    blue mark beside the selected entry; Light gives the light ones. Look at
    them over a dark program too (Windows Terminal, an editor in a dark
    theme): is the window's edge visible? In Settings > Accessibility >
    Contrast themes, try each theme (Aquatic, Desert, Dusk, Night sky): the
    window should use only the theme's colours, the selected entry in the
    theme's highlight colours, and every text should be easy to read. CI
    checks that an open window changes when the mode is switched, and that
    a window opened after high contrast went on uses it; on the runner,
    switching high contrast ended the composition. It also checks that the
    helper Windows runs for the switch (`sethc.exe`, which loads tsubame)
    starts no engine host (`theme-starts-no-host`): that host would be
    ended with the helper's job about five minutes later
    ([why](windows-frontend.md#starting-and-finding-the-host)). To see what happens on
    your machine, open the window and press Left Alt + Left Shift + Print
    Screen (high contrast on or off; if Windows asks first, the window
    closes, which is expected), and say whether the window stayed open and
    changed, or closed. The mode icon's right-click
    menu is Windows' own: it stays light in most programs in dark mode
    ([why](windows-frontend.md#candidate-window)). On Windows 10, say
    whether the window has a visible edge (it has no rounded corners
    there).
1. <a id="mouse-in-the-candidate-window"></a>**The mouse in the candidate window.** In Notepad, type
    `kou` and press Space twice: under the candidates are two buttons, an
    up and a down chevron (the up one greyed on the first page). Click
    down and up, and turn the wheel over the window:
    the page should turn each time, and the text cursor in Notepad should
    keep blinking (Notepad keeps the keyboard). Click a candidate: it
    should replace the phrase, as its number would, and the window close.
    Type `arigatou` and click a suggestion in the list under it: it should
    be committed. Move the pointer over the entries: the one under it is
    shaded. Do the same in a Store app (the Settings app's search box, the
    Start menu's search) and in a program run as administrator. With
    "Scroll inactive windows when I hover over them" off (Settings >
    Bluetooth & devices > Mouse), the wheel goes to the program instead;
    say what it did.
1. <a id="narrator"></a>**Narrator.** Start it (Ctrl+Win+Enter), open Notepad, type `neko`
    and press Space twice: Narrator should say the selected candidate
    (ねこ or 猫) when the window opens, and each one as Space, the arrow
    keys and PageDown move the selection, with its place ("2 of 64") if
    your verbosity setting reads positions. Say what it read, word for
    word if you can, and whether it read anything twice or not at all.
    Press Enter: it should say nothing more of the list. Type `arigatou`
    and press Tab: does it read the suggestion selected? With Narrator's
    scan mode (Caps Lock+Space) in the window, can you move through the
    candidates? Do the same in a Store app (the Settings app's search
    box) and in a program run as administrator. CI checks with a UI
    Automation client of its own that the window says what Microsoft asks
    of an input method's list; how Narrator puts it into words is only
    heard here.
1. <a id="game"></a>**A game that draws the candidates itself.** Many full-screen games with a
    text chat (and programs built on some game libraries) draw the input
    method's candidates in their own style; tsubame offers them its lists
    for that (UI-less mode). In such a game, type `neko` and press Space
    twice: the game should show the candidates, and tsubame's own window
    should not appear over it. Press Space, the arrow keys and PageDown:
    the selection in the game's list should move as it would in
    tsubame's window, and the game's pages should hold nine candidates.
    Press a digit, or click a candidate if the game lets you: the phrase
    should take it. Type `arigatou`: does the game show the suggestions?
    Press Alt+Tab and come back in the middle of a conversion: is
    anything left on screen? Say which game, whether it was full screen
    or in a window, and what you saw. In a game that does not draw them,
    tsubame's window should appear as anywhere else; say whether it did.
    CI checks with a sink of its own that does what such a game does.
1. <a id="sandboxed-applications"></a>**Sandboxed applications.** These run in a sandbox, and tsubame reaches
    its host from there through a way in of its own, where it may only type
    ([why and how](ipc-security.md#sandboxed-processes)). CI has typed in a
    sandbox of its own making, never in these. In each, check that tsubame
    is offered at all (the indicator shows あ / A, Win+Space lists it), type
    `nihongo` Space Enter (→ 日本語), convert a word you added to your user
    dictionary, and look at **where the candidate window appears** (Space
    twice), whether it is above the application, and whether the mode icon
    next to the clock follows Alt+\` there. No list of suggestions should
    appear while you type there, even for a phrase that an ordinary
    application suggests ([why](suggestions.md#sandboxed-applications)).
    If tsubame is not offered or
    nothing converts, run `diagnose.ps1` from an ordinary PowerShell and
    look for `immersive support: declared`, `readable by sandboxed
    applications: yes` and `pipe: present (for sandboxed programs)`.
    * **The Start menu's search box** (press the Windows key and type). Windows
      draws its own candidate list there for input methods that offer
      their lists for that, which tsubame does since TSU-22: either that
      list or tsubame's own window should appear. Say which, and whether
      the candidates in it are tsubame's (the ones Notepad shows).
    * **Settings** (Win+I): its search field.
    * **A Store application**: Calculator's or Photos' search, the Microsoft
      Store's search box, or Sticky Notes.
    * **Browsers**: tsubame should simply work in Edge, Chrome and Firefox
      (they take text input outside their sandbox). If you know a program
      that runs at low integrity (Process Explorer's *Integrity* column
      says *Low*) and has a text field, try that too.
    * **Corrections are not learned there, by design**: pick the second
      candidate in the search box, then convert the same word in Notepad.
      Notepad should *not* have learned it. A word you taught in Notepad
      should come first in the search box.
    * **Reconversion there**: in the search box, select a word you typed and
      press 変換 (or Windows key + /). The candidates should open as in
      Notepad; pick another one and Enter. Notepad should not have learned
      that either.
    * **Your key table there**: choose another preset (`keys preset atok`,
      see [Other key tables](#other-key-tables)), click into the search box,
      type `nihongo` and press Ctrl+Space: with ATOK's keys it converts, as
      in Notepad (with Microsoft IME's it does nothing). Then `keys reset`.
    * **Kana input there**, with a Japanese keyboard: `settings set
      input.method kana`, then type ねこ on the kana keys in the search box. Then
      Alt+あ (or Alt+ImeOn): it switches to romaji there, but in Notepad kana
      input stays, because a sandboxed application may not change a setting.
      `settings reset input.method` afterwards.
    * **Your romaji table there**: with a table of your own imported
      ([Your own romaji table](#romaji-table)), type a rule of yours in the search box: it
      should give what it gives in Notepad.
    * **Without a host running**: end `tsubame-host.exe` in Task Manager and
      type in the search box. Keys should go through as plain letters, with
      no delay, and no host should start; type in Notepad (which starts
      one), and the search box converts again within a few seconds.

**When things go wrong**

1. **Killing the host**: with a composition on screen, end
    `tsubame-host.exe` in Task Manager and keep typing. Nothing should freeze;
    what you typed should not be lost; conversion should come back within a
    few seconds.
1. **A host that hangs** (if you want to go that far: suspend
    `tsubame-host.exe` with Process Explorer or Resource Monitor, then type).
    One key may take a tenth of a second; after that keys must go through as
    plain letters without delay, and conversion must come back within about
    a minute of resuming the host (sooner if it was suspended only briefly).
1. **Switching away** with Win+Space in the middle of a composition, clicking
    elsewhere in the middle of a composition, Alt+Tab while the candidate
    window is open. What was on screen should stay where it was typed.
1. **Sign out and in**: is `tsubame-host.exe` running (Task Manager → Details)?
1. **What the host gave up.** In a command prompt, after typing somewhere:
    `"%ProgramFiles%\tsubame\tsubame-host.exe" status | more`. The line
    `protections` lists what the host took away from itself as it started
    (its privileges, and Windows' mitigation policies); there should be no
    `did not take` line, and `privileges left` should be 1. In a command
    prompt run as administrator the same command asks the host of elevated
    programs, once you have typed in one. If something did not take, say
    what the lines said and which antivirus or security program you use.

**Settings, word registration, the dictionary tool** (new; only automation
has opened these windows)

1. **The welcome.** The first time you type in a program after installing,
    a window 「tsubame へようこそ」 should appear without taking the
    keyboard from you (it flashes in the taskbar), and only if your user
    dictionary is empty. It should never appear again, whatever you choose.
1. **The menu.** Right-click the あ / A next to the clock: 単語の登録,
    辞書ツール, 設定. Does the menu appear at all, next to the icon? In an
    elevated program (an administrator PowerShell) the three should be
    greyed with a line saying why.
1. **Ctrl+F7.** Select a word in Notepad or a browser, Japanese input on,
    Ctrl+F7: word registration should open with the word filled in (and the
    reading, if what you selected was kana). Does the window come to the
    front, or only flash in the taskbar? In direct input Ctrl+F7 should do
    what the program does with it.
1. **Registering a word.** Fill in a reading, register, close, and type the
    reading in Notepad: the word should be a candidate at once.
1. **The settings window.** Its nine pages (with the mouse in the list on
    the left, with Ctrl+Tab and Ctrl+Shift+Tab, and with Tab to the list
    then the arrow keys); a page taller than the window scrolls with the
    wheel and the scroll bar, and Tab scrolls to the control it reaches.
    Does it look at home beside Windows' own Settings, light and dark, and
    with a high-contrast theme? Are the switches, drop-down lists and
    buttons clear to use with the keyboard (a focus ring once Tab is
    pressed)? With Narrator, is each switch read with its setting's name? Learning on/off and clearing; private mode (type
    and convert while it is on: nothing should be learned; restart the host
    and it is off again); romaji or kana input on 全般 (see
    [Kana input](#kana-input)) and its ローマ字テーブル... window (see
    [Your own romaji table](#romaji-table)); the key preset on キー操作
    (choose ATOK, then try ATOK's keys in a program you switch to) and its
    自分のキー設定... window (read a keymap exported from Google Japanese
    Input; try キー設定に重ねず、このファイルだけを使う, and 標準に戻す...);
    live conversion on the 入力 page (on for a new installation; switch it
    off, then type in a program you switch to: see
    [Live conversion](#live-conversion)); suggestions on
    the サジェスト page (switch them off, change how many and from which
    character, then type in a program you switch to; 入力履歴を消去...); the
    language model's line, and the command shown when there is no model;
    the 更新 page (installed with the installer: see
    [With the installer instead](#with-the-installer-instead)).
    Change something with `tools\tsubame.exe` while the window is open: the
    window should follow within two seconds.
1. **The dictionary tool.** Search, sort by clicking a column, change a word
    (double-click or Enter), delete several, export, import the exported file
    again ("already registered").
1. **What was learned.** Convert a few words in Notepad, choosing a
    candidate other than the first, then open 覚えたこと in the settings
    window. The counts should have grown; nothing of what you typed should
    show before you press a button. Open each of the three lists: are the
    words you chose at the top, marked よく使う, and what you passed over
    marked 使わない? Search for one of them, delete it (the confirmation
    should say how many and that it cannot be undone), and convert its
    reading again: the conversion should be as before you chose it. Does
    安全のしくみ say what is true on your machine (private mode on or off,
    the last update check)? 保存場所のフォルダーを開く should open the
    folder in Explorer.
1. **Importing your Microsoft IME or Google Japanese Input dictionary**
    with the import window (see [Your own words](#your-own-words) for how to
    export it). What does the window say about the file before you start?
1. **How they look and work**: at 150% and 200% scaling, on a second monitor
    with a different scaling (drag a window across), in dark mode (Settings →
    Personalization → Colors → Choose your mode: Dark) and with a contrast
    theme. Is any text cut off or overlapping? With the keyboard only: Tab
    through every window, use the underlined letters (Alt+letter). With
    Narrator (Ctrl+Win+Enter): does it say what each field is?

To see a window in the other colour scheme without changing Windows, start
it with `--theme dark` or `--theme light`, e.g.
`& "$env:ProgramFiles\tsubame\tsubame-settings.exe" dictionary --theme dark`.
The Start menu has the settings, the dictionary tool and word registration
under *tsubame*.

<a id="suggestions-while-typing"></a>**Suggestions while typing** (new; [suggestions.md](suggestions.md) says how
they work and how they differ from Microsoft IME's)

1. **The list.** In Notepad, type `arigatou` without pressing Space. A
    list should appear under the text. Is it in the right place, readable,
    and out of the way of what you type? Microsoft IME shows its list from
    the first character, with five entries: does tsubame's feel the same?
1. **Taking a suggestion.** Tab or ↓, then Enter. A digit. Tab, then type
    on: the suggestion should be committed and the new letter start the
    next word. Shift+Tab or ↑ to start from the bottom. Space inside the
    list. Esc and Backspace inside the list: you should be back to what you
    typed. Which of these differ from what your hands expect?
1. **Your own phrases.** Commit a phrase you often type, say
    お世話になっております. Then type `osewa`: it should be the first
    suggestion, in every program. Ctrl+Delete on it in the list should remove it until
    you type it again.
1. **Switching them off.** In the settings window's サジェスト page, or
    with `tools\tsubame.exe suggest off`: from the next key there should be
    no list, in every program. Switching it on brings it back. Also try
    表示する件数 3 and 表示するまでの文字数 2 (`settings set suggest.count
    3`, `settings set suggest.min-chars 2`), and `suggest status`.
1. **Private places.** In an InPrivate window, nothing should be suggested
    at all. What you commit there should not be suggested anywhere else
    later. A password field should show no list. With private mode on (the
    settings window, or `settings set private on`) no list should appear in
    any program, and nothing you commit then should be suggested after you
    switch it off.
1. **Learning off and cleared.** After `learning off`, your own phrases
    should no longer be suggested, though dictionary words still are.
    After `learning clear`, `suggest status` should show an empty history.
1. **Speed.** Type fast with suggestions on, then with `suggest off`. Do
    you feel any difference?
1. **Other key tables and the list.** With `keys preset atok`: ↓ or Tab
    enters the list, ↓ and ↑ walk it, Shift+Enter or Ctrl+Enter commits the
    first suggestion without entering the list, Ctrl+Delete removes an
    entry. With `keys preset kotoeri`: ↓, Tab or Ctrl+N enters it, and
    Shift+Enter commits the first suggestion. Is that what ATOK, Kotoeri or
    Google Japanese Input with that keymap does for you?
1. **The list after the text.** The list is drawn just after the key, not
    with it ([why](suggestions.md#drawn-after-the-key)): the text should
    come first and the list about a hundredth of a second later. Does the
    list flicker, trail behind, or jump while you type at your normal pace?
    Type a long word as fast as you can: the list may wait until you
    pause, and should then be in the right place. Type `arigatou` and
    press Tab and Enter at once, before the list shows: the suggestion
    should be committed all the same. Scroll the page or resize the window
    while the list is up (Notepad, Word, a browser): it should follow the
    text. Type a word and at once click into another window or press Esc:
    no list should appear afterwards. In an old program (the 32-bit ones in
    `C:\Windows\SysWOW64`, an installer, a program with its own toolkit),
    the list should appear at the latest with the next key.

Not in the build yet, so not worth reporting: thumb-shift input, modes and
private mode in the indicator's menu, a key for private mode, an ×
button on a suggestion,
the suggestion list growing past its setting when entered. Live
conversion is [below](#live-conversion).

### Other key tables

tsubame starts with Microsoft IME's keys. ATOK's and Kotoeri's (the macOS
input method's) can be chosen instead, in the settings window (キー操作 →
キー設定) or on the command line, and you can lay keys of your own over any
of them: in the settings window (キー操作 → 自分のキー設定..., which says
which lines it leaves out before it uses the file) or on the command line.
With tsubame installed, in a PowerShell window:

```powershell
& "$env:ProgramFiles\tsubame\tools\tsubame.exe" keys preset atok    # or kotoeri, ms-ime
& "$env:ProgramFiles\tsubame\tools\tsubame.exe" keys show           # the keys in use, as a table
& "$env:ProgramFiles\tsubame\tools\tsubame.exe" keys import keymap.txt --dry-run
& "$env:ProgramFiles\tsubame\tools\tsubame.exe" keys import keymap.txt
& "$env:ProgramFiles\tsubame\tools\tsubame.exe" keys reset          # back to Microsoft IME's keys
```

`keymap.txt` is a keymap exported from Google Japanese Input (プロパティ →
一般 → キー設定の選択 の 編集... → 編集 → エクスポート..., as Mozc's
source names them), or lines you write yourself, one per key, separated by tabs: the stage (`DirectInput`,
`Precomposition`, `Composition`, `Conversion`, and for the list of
suggestions `Suggestion` and `Prediction`), the key (`Ctrl Shift Henkan`)
and the command (`ConvertToHiragana`; `None` takes a key away).
An exported keymap says every key: import it with `--complete` (in the
window: キー設定に重ねず、このファイルだけを使う) so that nothing of
tsubame's preset is left under it. A program you are typing in
takes the new keys within about a second; one that is open in the
background when you switch to it.

## Formatting after a reconversion

What a reconversion does to bold or italic text is measured by CI for
tsubame only, in a test program's rich edit control
([reconversion.md](reconversion.md#on-windows)). What Microsoft IME and
Google Japanese Input do in the same case has to be seen by a person. This
takes about ten minutes for each input method.

You need:

* an editor: **WordPad** (Windows 10, and Windows 11 before version 24H2,
  which removed it) or **Microsoft Word**. Both are worth doing if you
  have them; say which one (and which version) you used;
* the input methods to compare: tsubame, Microsoft IME (part of Windows),
  and Google Japanese Input if it is installed. Win+Space switches between
  them;
* a keyboard with the 変換 key (a Japanese 106/109 layout). Microsoft IME
  also reconverts with Windows key + /; the other two need 変換. tsubame
  takes 変換 with its first key table (Microsoft IME's); with the ATOK
  table it is Shift+変換, with Kotoeri's Ctrl+Shift+R
  ([Other key tables](#other-key-tables)).

**Prepare the text** (again before each of the four cases below):

1. In a new document, type `日本語を話す` with any input method and commit
   it. Switch to direct input (半角/全角) and type `x` right after it. The
   line is now `日本語を話すx`.
1. Select `本` alone (click before it, Shift+→ once) and press Ctrl+B.
   Select `語` alone and press Ctrl+I. Now `本` is bold, `語` italic, and
   everything else plain.
1. Select `日本語を話す` without the `x`: click before `日`, then Shift+→
   six times.
1. Switch to the input method under test and to Japanese input (the
   indicator shows あ).
1. Press 変換 once. A conversion with a candidate list should appear.

**Case 1, unchanged.** Press Enter at once. Look at the six characters:
is `本` still bold, `語` still italic, and nothing else bold or italic? Then
press Ctrl+Z once and note what it changes. (If the reconversion left
nothing in the editor's undo history, Ctrl+Z removes the `x`, and nothing
else.)

**Case 2, cancelled.** Prepare again, press 変換, then press Escape once at
a time until the underlined text is gone, and note what each press showed
(the list closing, the reading in kana, the original text). Look at the
formatting of the six characters again, then press Ctrl+Z once and note
what it changes.

**Case 3, changed.** Prepare again, press 変換, press → so that `話す` is the
phrase being converted, press Space or ↓ until another word is chosen
(`離す`, `放す`), and press Enter. Is `日本語を` formatted as before, and the
`x`? What formatting does the new word have? Press Ctrl+Z once and note
what comes back (the text, and its formatting); then once more.

**Case 4, changed to something longer.** Prepare again, press 変換, press →,
press F7 (`話す` becomes `ハナス`), and press Enter. Press Ctrl+Z once and
note the text and its formatting, then once more. (In the CI probe's rich
edit control with tsubame, the first Ctrl+Z removed the `ス` alone, and the
second did nothing.)

**What to report**, for each input method and editor: in each case the
formatting of the characters afterwards (for example "`本` bold, `語`
italic, the rest plain", or "all six plain"), how many Escapes the cancel
took and what each one showed, and what each Ctrl+Z did. A screenshot of
each result helps.

## Live conversion

The text converts while you type, without Space, as the engine host decides
([live-conversion.md](live-conversion.md)). It is **on** unless you switch
it off; off, everything above is unchanged. It is never on in sandboxed
applications or in elevated (administrator) programs. Nobody has typed with
it on a real machine yet: everything below is new.

Builds before this one had it off by default and did not keep an "off"
anywhere: if you switched it off with one of those, it is on again after
updating. Switch it off once more; from now on that is kept.

**Switching it off and on.** In a PowerShell window (not elevated):

```powershell
& "C:\Program Files\tsubame\tools\tsubame.exe" live status    # "on (the default)" for a new installation
& "C:\Program Files\tsubame\tools\tsubame.exe" live off
& "C:\Program Files\tsubame\tools\tsubame.exe" live on
```

Then click back into the program you type in (the setting is read when the
focus comes to a text field; in a program you go on typing in, such as the
terminal you typed the command in, from the next thing you start typing a
second or so later). `live status` shows whether it is on, the preset,
what Enter does, and the waiting times the host has adapted to your typing
and to the model. These are settings like the key table's (`tsubame
settings` lists them all: `live`, `live.preset`, `live.policy`,
`live.enter`, `live.unsure`); the settings window has the switch, the
preset, Enter and the marks on its 入力 page (設定 in the input indicator's menu). Others, each taking
effect the same way:

```powershell
& "C:\Program Files\tsubame\tools\tsubame.exe" live preset calm      # steady (default), eager, calm
& "C:\Program Files\tsubame\tools\tsubame.exe" live enter shown      # twice (default), shown, convert
& "C:\Program Files\tsubame\tools\tsubame.exe" settings reset live   # back to the default: on
```

Live conversion works in hiragana mode; in the katakana and full-width
modes the keys type as they do without it, and switching to one of those
in the middle of a sentence goes on with it as without live conversion.
The keys are those of your key table ([above](#other-key-tables)); with
Microsoft IME's, the default:

| Key | Typing (live) | After Space |
|---|---|---|
| letters, digits, symbols | typed at the cursor; what is before it converts as the preset decides | commit the conversion, start typing again |
| a capital letter | a Latin word, as without live conversion, converted with the rest | as letters do |
| ← →, Home, End, Delete, Backspace | move and delete at the cursor; the word the cursor is in shows as kana | as without live conversion |
| Space, 変換 | convert what is shown, phrase by phrase, with candidates | next candidate, as without live conversion |
| Enter | as the setting `live.enter` says: `twice` (the default) converts what is still kana and shows it, a second Enter commits (with nothing left in kana, the first commits); `shown` commits what is shown; `convert` converts what is still kana and commits | commit |
| Esc | discard | close the list; again: back to live typing |
| Ctrl+. | go to the next phrase with a dashed underline (the model was unsure of it), candidates open | the same, from the focused phrase |
| F6–F10, 無変換 | as without live conversion; the text goes on as an ordinary composition (shown as kana) | the same, for the focused phrase |

Please try, in Notepad and in a browser at least:

1. **Typing a sentence** (`kyouhaiitenkidesune`): does the text convert
    while you type, one word behind the cursor (`steady`)? Does the last
    word convert when you stop for a moment? Does anything flicker, or
    change after you have read it? Try `eager` and `calm` too, and say which
    you would keep.
1. **Space in the middle of it**: the phrases should be what was on screen,
    with the words that were still kana converted. Choose another candidate
    for a phrase, **wait a few seconds**, then type on or press Enter:
    **what you chose must stay exactly as you chose it**. If anything you
    chose by hand ever changes by itself, that is the most important thing
    to report.
1. **Enter at its default (`twice`)**: type a sentence and press Enter at
    once, while the last word is still kana. The first Enter should
    convert it and show it, and only the second commit; after a pause
    (everything converted already) one Enter should commit. Does the first
    Enter ever feel like a swallowed key: did you press Enter, see nothing
    happen and press it again, or commit text you had not looked at
    because the second Enter came too fast? Try it in Notepad, in a
    browser's address bar and in a chat box that sends on Enter (where a
    second Enter that came too early would also send the message).
1. **Enter**, with each of `shown`, `convert` and `twice`, while the last
    word is still kana. Would you keep `twice` as the default?
1. **Corrections**: Backspace over a converted word, move the cursor into
    the middle and type, Delete. Does the text around the cursor behave?
1. **Typing fast, and pasting-speed bursts** (hold a key, or type a long
    word quickly): the host waits for the burst to end before converting.
    Does the display lag behind your typing?
1. **The keystroke**: does typing feel any slower than with live conversion
    off? (It should not: each key is still one request to the host.)
1. **Without the model** (no language model installed) and with it: the
    first converts from the dictionary only.
1. **Killing the host** in the middle of a live composition: nothing typed
    may be lost; the composition goes on as an ordinary one (kana), keeps
    what you type while the host comes back (Enter waits for it), and
    converts with Space. The next sentence should be live again.
1. **Reconversion with live conversion on**: select a word you wrote
    earlier and press 変換, choose another candidate, **wait a few
    seconds**: nothing may change by itself. Esc goes back to the reading
    as an ordinary composition (kana until Space), and once more puts the
    text back.
1. **Suggestions while typing live** (with `live on`; the items under
    [Suggestions while typing](#suggestions-while-typing) are the same
    list without it): type `arigatou` slowly. The list should
    appear under the text while it converts, and work as it does with live
    conversion off: Tab or ↓ enters it, Enter or a digit commits an entry,
    Esc goes back to what you typed with its conversion as it was, a letter
    commits the entry and starts the next sentence, which converts again.
    Does the list ever jump or close while you only wait?
1. **Kana input with live conversion on** (Alt+あ or the setting
    `input.method`; [Kana input](#kana-input)): type a sentence with the kana
    keys, with ゛ and ゜ (が, ぱ). Does it convert as you type, as with
    romaji?
1. **In a sandboxed application** (the Start menu's search box, a Store
    application; [Sandboxed applications](#sandboxed-applications)):
    there is no live conversion there, by design.
    The text should stay kana until Space, and Enter commit it as typed,
    while Notepad next to it goes on converting as you type.
1. **Switching it without leaving the program**: in PowerShell, type
    `& "C:\Program Files\tsubame\tools\tsubame.exe" live off` with
    Japanese input off, run it, then switch Japanese input on and type a
    word there: it should stay kana until Space (as live conversion off),
    without clicking anywhere. Then `live on` the same way: the next word
    you type should convert as you type. The settings window's switch (入力
    page) should do the same for the program you go back to.
1. **The first sentence after installing**, before anything else: on a
    machine where tsubame was never installed (or for a Windows user who
    never used it), without opening the settings, type
    `kyouhaiitenkidesune` in Notepad at your own speed and press Enter at
    once; then type it again and stop for a moment before Enter. What did
    you see while typing, what was committed, and was it what you
    expected? Would you have known how to switch it off? (CI types the same
    sentence at 120 ms a key and prints what was on screen as the probe's
    `live-default/first-sentence-*` notes; the model is not installed
    there, as on your machine until you fetch it.)
1. **In an elevated program** (an administrator PowerShell): no live
    conversion there, whatever the setting says, because the user's
    settings cannot be read there. The text should stay kana until Space.
1. **Marks under unsure phrases** (with the model installed; [The language
    model](#the-language-model-optional)): type a few ordinary sentences.
    Now and then a phrase should get a dashed underline instead of the
    solid one: the model hesitated over it. Is the mark easy to see, and
    easy to ignore? Did a sentence have more marks than you would want?
    Press Ctrl+.: the candidates of the marked phrase open with what is
    shown selected; is the model's choice, right after it, the one you
    wanted? In which programs do you see a dashed line, and in which one
    like the rest (some programs draw every underline the same: a rich
    edit control draws the dashed line like the dotted one)?
    The setting `live.unsure` (the settings window's 入力 page) switches
    the marks off. There are none without the model, in password fields,
    in private mode or in sandboxed applications.
1. **The blue line under what the model changed** (with the model
    installed): type `totemokireinajidesune`. The dictionary writes 地;
    the model writes 字, which should get a blue underline (dashed if the
    model also hesitated over it). Press Space, move to the phrase with 字
    with →, and press Space again to open its list: the model's candidate
    should have a small ✦ at the right end of its row. Does the line tell you anything, or is it in the
    way? Is the ✦ clear in light mode, dark mode and high contrast? In
    which programs is the line blue, and in which an ordinary black line?
    It should go away when you choose another candidate for the phrase and
    when you commit. There is none in high contrast (the line has the
    ordinary colour there), without the model, in password fields, in
    private mode or in sandboxed applications.

Afterwards `settings reset live` puts the default back (on).

## Your own words

**Bringing your dictionary over from Microsoft IME or Google Japanese
Input.** Write it to a text file first. In Microsoft IME's user dictionary
tool (IME settings → 学習と辞書 → ユーザー辞書ツールを開く) choose *ツール →
一覧の出力*; with or without the *Unicode* box ticked, both are read. In
Google Japanese Input's Dictionary Tool choose *管理 → 選択した辞書をエクスポート*.
Then, in an ordinary (not elevated) PowerShell, with tsubame installed:

```powershell
cd "$env:ProgramFiles\tsubame\tools"
.\tsubame.exe userdict import "$env:USERPROFILE\Documents\exported.txt" --dry-run   # what is in the file; changes nothing
.\tsubame.exe userdict import "$env:USERPROFILE\Documents\exported.txt"
.\tsubame.exe userdict list                                                        # everything, in the same format
```

The same can be done with windows: *設定 → ほかの IME の辞書を取り込む*, or
*取り込み* in the dictionary tool (both from the indicator's right-click
menu or the Start menu). The command line is below.

The words work from the next key on, in every program, without a restart.
`import` says which encoding and program it found, how many entries it
added, which lines it could not read, which of Microsoft IME's
part-of-speech names it renamed, and what it did with names it does not
know (they become nouns). Importing the same file twice changes nothing.
The details are in [`user-data.md`](user-data.md).

**Please try this with a real Microsoft IME export**: nobody working on
tsubame has seen one. Export once with *Unicode* ticked and once without,
run `import --dry-run` on each, and report what it prints (it shows counts
and part-of-speech names, not your words): the encoding it found, and
whether any line or part of speech was not read.

Why not elevated: an elevated PowerShell talks to the separate host that
serves elevated programs, and that one keeps no user data.

**Where it is kept, and deleting it.** `%LOCALAPPDATA%\tsubame`, readable by
your account only:

| File | |
|---|---|
| `user-dictionary.tsv` | your words, as text |
| `learning.tsv` | which conversions you corrected (reading and spelling, with a weight); not what you wrote |
| `learning.off` | present while learning is switched off |

* `tsubame.exe learning off` / `on`: stop and resume learning (off also stops
  using what was learned). `tsubame.exe learning clear`: forget what was
  learned, in memory and on disk. The settings window does the same.
* `tsubame.exe settings set private on` / `off` (`settings get private`
  says which): private mode, for every program at once, until it is
  switched off or the host restarts; nothing is learned and nothing of what
  is typed is kept while it is on. Also in the settings window.
* To delete everything: end `tsubame-host.exe` in Task Manager and delete
  the directory. tsubame starts again without it.
* `uninstall.ps1` does **not** delete this directory.

Nothing typed into a password field reaches the host, and nothing chosen in
a private browser window is learned or kept.

## Diagnostics

tsubame keeps no log of what is typed, and neither of the following can
contain any: they are states, counts and timings.

* `powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\diagnose.ps1"`
  prints the state of the installation: Windows version, the installed files
  and their hashes, whether Windows can load them (and Smart App Control's
  state), registration, your keyboard list, whether the host runs
  and what it answers (the state of the neural lane included: counts and
  times), whether a model is installed and which, how large your user
  dictionary, the learning data and the input history are (sizes and
  numbers of entries, never the entries), and whether suggestions are on. No elevation
  needed, and run it without: an elevated PowerShell sees the host of
  elevated programs. Read the output before posting it: it contains the
  language tags of your language list. It also runs from the extracted
  package when nothing is installed, or after an installation that failed.
* Debug output from inside applications: in an elevated PowerShell run
  `diagnose.ps1 -Trace On`, restart the program you are looking at, and watch
  with a debug-output viewer such as Sysinternals DebugView (Capture → Capture
  Win32). The lines start with `tsubame:` and consist of a fixed message and a
  number (an error code, usually). `-Trace Off` switches it off again.
* The test probe, `tools\tsubame-tsf-probe.exe`, repeats CI's tests on
  your machine. `install.ps1` installs it to `C:\Program Files\tsubame\tools`;
  the installer (`tsubame.msi`) does not, since it is a test tool: take it
  from the package **tsubame-windows** of the same run. Its `sandboxed --as
  appcontainer` run needs it where AppContainers may run it: from an
  elevated PowerShell in the extracted package, `Copy-Item .\tools
  "C:\Program Files\tsubame-probe" -Recurse`, run it from there, and delete
  that folder afterwards. `C:\Program Files\tsubame-probe` stands for
  wherever it is in the commands below (with `install.ps1`, `C:\Program
  Files\tsubame\tools`).
* `C:\Program Files\tsubame-probe\tsubame-tsf-probe.exe run --host
  "C:\Program Files\tsubame\tsubame-host.exe"` repeats the test that CI
  runs, on your machine: it opens a small window, types into it by itself
  for a few minutes (do not touch the keyboard or the mouse meanwhile), and
  prints what worked. The line of a check that failed ends with the text
  service's counters that changed since the line before (`[counted since
  the line before: …]`); among them, `reconversions_empty_*` say why a
  reconversion took nothing, `host_failures_*` why a request to the host
  failed, and `edits_queued` and `edits_queued_ran` how many edit sessions
  the application granted only for later, and how many of those ran. Its output is safe to post: the only text in it is the
  probe's own test words, as code points. It restarts the host several times.
  So that its typing teaches your tsubame nothing, it switches learning off
  while it runs and puts it back at the end, and it removes the two made-up
  words it adds to your user dictionary. If you interrupt it, check with
  `tsubame.exe learning status` (and `learning on`) and `tsubame.exe
  userdict list`.
* `C:\Program Files\tsubame-probe\tsubame-tsf-probe.exe sandboxed --as
  appcontainer` (or `--as low`), from an ordinary PowerShell, repeats CI's
  test of sandboxed applications: it starts itself in an AppContainer (or at
  low integrity), checks there what a sandboxed application may and may not
  ask the host, and types into a small window (do not touch the keyboard or
  the mouse meanwhile). It needs a running host. It adds one made-up word
  to your user dictionary and teaches one conversion of かんじ, with
  learning switched on for the moment, switches live conversion on (the
  sandboxed process must type without it), and takes all of it back at
  the end; if you interrupt it, check as above and with `tsubame.exe live
  status`. From an elevated PowerShell add
  `--integrity medium`.
* `C:\Program Files\tsubame-probe\tsubame-tsf-probe.exe strict`, from an
  ordinary PowerShell, repeats CI's test of a program in strict mode: it
  starts itself with strict Control Flow Guard and, if your machine can
  give a process shadow stacks (newer Intel and AMD processors, Windows 10
  2004 or later), strict shadow stacks; it says which. First without a
  window, where it also refuses DLLs not marked compatible with shadow
  stacks, to load tsubame's DLL; then it types into a small window (do
  not touch the keyboard or the mouse meanwhile). Learning and live
  conversion are off while it types and put back after. CI also gives it
  two control DLLs that must be refused (`--controls`); the package has
  none, so on your machine it says that this part is not checked. From an
  elevated PowerShell add `--integrity medium`.

When reporting a problem, the most useful things are: the application and its
version, what you pressed, what you expected, what happened, and the output of
`diagnose.ps1`.

## If input stops working

In order of escalation:

1. **Switch to another input method: Win+Space.** (Also Alt+Shift or
   Ctrl+Shift if those are configured.) The other input method takes over at
   once, in every program.
1. **If one program is frozen**, end it in Task Manager (Ctrl+Shift+Esc).
   Ending `tsubame-host.exe` there is also safe at any time: the text service
   then lets keys through unconverted, and starts a new host later.
1. **Uninstall.** In an elevated PowerShell:

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\uninstall.ps1"
   ```

   If you cannot type into PowerShell: switch input methods first
   (**Switch to another input method** above), or
   start it from Task Manager → *Run new task*, ticking *Create this task
   with administrative privileges*; the command can be pasted.
1. **If the shell itself is unusable after signing in** (nobody has seen
   this; it is the case to plan for): sign in with a different account. An
   account that has not added tsubame to its keyboards does not load it. From
   there, run `uninstall.ps1` elevated.
1. **If there is no other account, or signing in fails**: start the Windows
   Recovery Environment (hold Shift while choosing *Restart* on the sign-in
   screen; or interrupt the boot three times), choose *Troubleshoot → Advanced
   options → Command Prompt*, and rename the installation directory, for
   example:

   ```bat
   ren "C:\Program Files\tsubame" tsubame.off
   ```

   (In the recovery environment the Windows drive may have another letter;
   `dir C:\`, `dir D:\` to find it.) With the files gone Windows skips the
   text service. Sign in normally, then remove the keyboard in Settings and
   run `uninstall.ps1` from the renamed directory.
1. A VM snapshot or a restore point taken before installing undoes
   everything.

## Uninstall

If you installed with the installer: *Settings → Apps → tsubame →
Uninstall*. It does what `uninstall.ps1` does, below.

Otherwise `uninstall.ps1` (**Uninstall** under
[If input stops working](#if-input-stops-working)) unregisters the text
service, removes the
sign-in entry, stops the host, removes tsubame from the keyboards of the
account that runs it, and deletes `C:\Program Files\tsubame`. Programs that
are running keep the DLL loaded until they are restarted; files they hold are
deleted at the next restart of Windows. Other accounts that had added the
keyboard keep a dead entry in their keyboard list, which Windows ignores; it
can be removed in Settings. If `-AddToLanguageList` had to add Japanese as a
language, the language stays, with Microsoft's input method. A downloaded
model is deleted with the rest of `C:\Program Files\tsubame`, and the two
firewall rules that earlier versions added are removed if they are still
there. Your user
dictionary and learning data in `%LOCALAPPDATA%\tsubame` stay too; delete
that directory if you want them gone.
