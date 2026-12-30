# tsubame

[日本語](README.md)

tsubame is a Japanese input method (IME) for Windows and the Mac. It is open source,
and all conversion happens on your computer: a small language model,
running locally, reads what the dictionary converted and corrects it.

## Why use it

- **A language model checks each conversion.** The dictionary answers every
  key at once; then the model (zenz-v3.2-small) reads the result in context
  and fixes it. Typing never waits for the model, and the model does not
  change a word you registered or a conversion you corrected. Sentences
  converted exactly right: 54.0% with the dictionary alone and 87.5% with the
  model on AJIMEE-Bench (200 sentences), 46.5% and 57.7% on 2,167 sentences
  from blogs (version 0.5.2, measured in CI; [details](docs/benchmarks.md)).
- **Live conversion:** text converts as you type, without Space, when you
  begin the next word or pause. It can be switched off.
- **On Windows you see what the model changed.** During live conversion a
  blue line is under it, and in the candidate list a ✦ stands beside the
  candidate the model chose. The line goes when you commit the text or choose
  a candidate yourself. The model is not always right: choose another from
  the list when it is not.
- **Names in the dictionary:** 237,915 names of people, VTubers, characters,
  places, companies and works, added from Wikidata and three small lists
  ([details](docs/names.md)).
- **Bring your words:** imports the user dictionary exported from
  Microsoft IME, Google Japanese Input or Mozc, and on the Mac the one
  exported from the Mac's own Japanese input.
- **Microsoft IME's keys** by default (ATOK and Kotoeri layouts too); on
  the Mac, Kotoeri's by default, and the other two as well. Kana input,
  suggestions, reconversion, dates and numbers.
- **A suggestion you do not want goes away for good:** select it and press
  Shift+Delete (on the Mac, shift and delete). The settings' 覚えたこと page
  brings it back if you change your mind.
- **Works in Windows' Store apps and the Start menu's search box** too. In
  the apps that Windows runs in a sandbox (some Store apps, the Start menu's
  search box) it converts with the dictionary alone: no language model, live
  conversion or suggestions there.
- **In Windows programs that run as administrator** the keys are Microsoft
  IME's, and your user dictionary, learning and live conversion are not
  available.
- **Nothing you type leaves your computer** ([Privacy](#privacy)), and
  tsubame works without a network connection.
- **Free of charge**, without an account.

## Requirements

- **Windows 11, 64-bit (x64).** The language model needs a processor
  with **AVX2**; on others tsubame converts with the dictionary alone.
  ARM64 PCs are not supported.
- **A Mac with Apple silicon (M1 or later), macOS 15 or later.** On macOS 15
  the first few characters typed in an app that has just opened may go in
  unconverted.
- **Beta:** there may be bugs. Installing tsubame leaves your other IMEs as
  they are; keep one, to switch back at any time (Windows key + Space on
  Windows, the input menu in the menu bar on the Mac).
- **Much of the code was written with the help of AI**, and no person has
  audited its security.

## Install

### Windows

1. Download `tsubame-<version>-x64.msi` (about 90 MB) from the
   [latest release](https://github.com/tattsun/tsubame/releases/latest) and
   open it.
2. The installer is not code-signed, so Windows shows "**Windows protected
   your PC**": choose "**More info**", then "**Run anyway**". The administrator
   prompt shows an unknown publisher.
3. Accept the terms, choose whether to check for updates automatically,
   and install.
4. Select tsubame with **Windows key + Space**. The taskbar shows **あ** or
   **A**; 半角/全角 switches between them. Programs that were open may need a
   restart.

> **Not installable while Smart App Control is on.** Windows 11 blocks
> unsigned programs then (Windows Security > App & browser control shows
> its state). In *evaluation* tsubame installs, but stops working if Windows
> later switches it on. Please do not turn it off for tsubame.

If tsubame is not in the list: Settings > Time & language > Language &
region > Japanese > Language options > Add a keyboard. The settings open
from a right click on あ / A in the taskbar, or from the Start menu's
*tsubame* folder; Ctrl+F7 adds a word. The same right-click menu switches
private mode (プライベート モード), as does Ctrl+Shift+F10 in Japanese input
with nothing typed, and 発表中は履歴を出さない (no suggestions from your input
history and the words you registered, for presentations).

### Mac

1. Download `tsubame-<version>-macos-arm64.pkg` (about 100 MB) from
   the [latest release](https://github.com/tattsun/tsubame/releases/latest)
   and open it. The package is signed and has been notarized by Apple, so
   it opens as it is.
2. Follow the installer. It installs for every user of the Mac, so it asks
   for an administrator's password.
3. Log out from the Apple menu and log in again.
4. Open System Settings > Keyboard, and under Text Input choose "Edit…"
   for Input Sources. Press "+" at the bottom left, choose tsubame under
   Japanese, and press "Add".
5. Choose "ひらがな (tsubame)" in the input menu of the menu bar. On a
   Japanese keyboard, the かな key switches to Japanese and the 英数 key to
   Latin letters.

The settings open from "設定を開く…" in the input menu; adding and
importing words is on their 辞書と学習 page. The input menu also has private
mode (プライベート モード), 発表中は履歴を出さない (no suggestions from your
input history, for presentations), このアプリでは直接入力 (no conversion in
the program you are using), and items that clear the input history and
what tsubame learned.

## Privacy

- **What you type and its conversions never leave your computer**, and
  are not logged.
- **The only network access is to check for a new version and download
  it.** Once a day tsubame asks this project's GitHub Releases. Nothing
  that identifies the computer or you is sent; GitHub sees the IP address,
  the time and tsubame's version. Only the updater connects; no other
  program of tsubame goes on the network.
- **You can switch the check off.** On Windows you choose at installation,
  and can change it on the settings' 更新 page. On the Mac it is on from the
  start, and each user can switch it off on the same page.
- **The language model runs where it cannot reach the network**, set up
  with Windows' and macOS's own means. When that cannot be set up, tsubame
  converts with the dictionary alone.
- **Your user dictionary, what tsubame learned and your input history** are
  stored only on your computer, where other users, except an
  administrator, cannot read them: in
  `%LOCALAPPDATA%\tsubame` on Windows, and on the Mac in the folder in
  `~/Library/Group Containers` whose name ends in
  `io.github.tattsun.tsubame`. On Windows the input history and the
  suggestions you took off are also encrypted: they cannot be read from a
  copy of the folder, nor from the disk once it is taken out, unless
  somebody knows your Windows password. Other
  programs that you run can still read all of them, the input history too.
  On the Mac, macOS asks you before another program opens that folder
  (except programs you gave Full Disk Access).
- **In password fields tsubame converts nothing and learns nothing.** A field
  that its program does not mark as one looks like any other, and is treated
  so. On the Mac tsubame also does not convert anywhere else while macOS
  protects what is typed.
- **In private mode it learns nothing either.** You switch it on with a right
  click on あ / A in the taskbar or in the settings on Windows, and in the
  input menu on the Mac. On Windows あ / A is a white box while it is on, and
  it is off again once you sign out or restart the PC; tsubame tells you so
  when you next use it. On the Mac it is off again when the engine restarts
  (when you log in again, for example). A browser's private window is
  recognised on Windows but not on the Mac: switch private mode on there.
- On Windows, tsubame's programs are **excluded from Windows Error
  Reporting**, so that a crash does not send their memory, with what was
  being typed, to Microsoft. The programs you type into are not: a report of
  a crash of theirs may hold what was being typed.
- In the apps that Windows runs in a sandbox (some Store apps and the like)
  nothing is learned and your dictionary cannot be listed.

Details: [your data and how to delete it](docs/user-data.md),
[updates](docs/updater.md), [the engine's security](docs/ipc-security.md).

## Updates and uninstalling

### Windows

- **Updates** install without a window when automatic checks are on;
  programs use the new version after a restart. To update by hand, open
  the newer MSI.
- **Uninstall** from Settings > Apps > Installed apps > tsubame > Uninstall.
  Your dictionary, what tsubame learned, your input history and your settings
  (`%LOCALAPPDATA%\tsubame`) stay; delete that folder if you no longer want
  them.

### Mac

- **Updates**: when automatic checks are on and a new version is out,
  tsubame downloads it, checks it and opens it in Installer, behind the
  window you are using; look for Installer in the Dock. Enter an
  administrator's password to install it, and go on typing with the new
  version; there is no need to log out. If you cannot type with tsubame
  afterwards, log out and in. Your words and what tsubame learned stay.
  Installer opens once for each version. If you closed it, or to update by
  hand, download the package from the
  [latest release](https://github.com/tattsun/tsubame/releases/latest) and
  open it.
- **From v0.5.1**: v0.5.1 has no automatic updates, so install the latest
  release's package by hand. The automatic check finds the versions after it.
- **Uninstall**: download `tsubame-uninstall.pkg` from the latest release
  and open it; it asks for an administrator's password. Text you are in
  the middle of typing with tsubame is lost, so switch to another input
  source first. Your dictionary, what tsubame learned, your input history
  and your settings stay in the folder in `~/Library/Group Containers` whose
  name ends in
  `io.github.tattsun.tsubame` (`~/Library/Application Support/tsubame` with
  v0.5.1). Delete that folder if you no longer want them; macOS may ask you
  to confirm. If tsubame is still in the input menu, select it in
  System Settings > Keyboard > Input Sources > Edit…, press "−", then log
  out and in.

## Problems and feedback

Open an issue on [GitHub](https://github.com/tattsun/tsubame/issues) with
the tsubame version (Settings > Apps), the Windows version, and what you
did in which program and what happened. If you can, add the output of the
command below, run in an ordinary (not elevated) PowerShell. It contains
nothing you typed; read it before posting.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\diagnose.ps1"
```

On the Mac, give the macOS version and add the output of this command,
run in Terminal. It shows tsubame's version too, and nothing you typed.

```sh
"/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" status --mach-service io.github.tattsun.tsubame.host
```

**Security problems:** please do not open a public issue; see
[SECURITY.md](SECURITY.md).

## Licences

- tsubame's code: [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at
  your option.
- The language model bundled with the installer,
  [zenz-v3.2-small](https://huggingface.co/Miwa-Keita/zenz-v3.2-small-gguf)
  by Miwa-Keita: [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
- The dictionary is built from Mozc's open-source dictionary data
  (BSD-3-Clause, with the notices of IPAdic and others), Japan Post's
  postal codes, and names from [Wikidata](https://www.wikidata.org/) (CC0,
  retrieved on 2026-12-23), [buimei-dict](https://github.com/sayuu-fvckyou/buimei-dict)
  (CC0), [otaku-game-ime-dict](https://github.com/kotodamaP/otaku-game-ime-dict)
  (CC0) and [VTuberDictionary](https://github.com/AkioPonkotu/VTuberDictionary)
  (MIT).
- All third-party material and its notices: [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).

## For developers

The engine is written in Rust; on Windows tsubame is a Text Services
Framework text service, on the Mac an InputMethodKit input method.
[docs/README.md](docs/README.md) lists the documents: design, measurements,
building from source, CI and releases. Please read
[CONTRIBUTING.md](CONTRIBUTING.md) before a pull request.
