# tsubame

[日本語](README.md)

tsubame is a Japanese input method (IME) for Windows and the Mac. It is open source,
and all conversion happens on your computer: a small language model,
running locally, reads what the dictionary converted and corrects it.

## Why use it

- **A language model checks each conversion.** The dictionary answers every
  key at once; then the model (zenz-v3.2-small) reads the result in context
  and fixes it. Typing never waits for the model. Sentences converted
  exactly right: 54.0% with the dictionary alone and 87.0% with the model on
  AJIMEE-Bench (200 sentences), 46.5% and 57.8% on 2,167 sentences from
  blogs (measured in CI, December 2026; [details](docs/benchmarks.md)).
- **Live conversion:** text converts as you type, without Space, when you
  begin the next word or pause. It can be switched off.
- **Bring your words:** imports the user dictionary exported from
  Microsoft IME, Google Japanese Input or Mozc, and on the Mac the one
  exported from the Mac's own Japanese input.
- **Microsoft IME's keys** by default (ATOK and Kotoeri layouts too); on
  the Mac, Kotoeri's by default, and the other two as well. Kana input,
  suggestions, reconversion, dates and numbers.
- **Built for Windows' Store apps and the Start menu's search box** as well.
- **Nothing you type leaves your computer** ([Privacy](#privacy)).

## Requirements

- **Windows 11, 64-bit (x64).** The language model needs a processor
  with **AVX2**; on others tsubame converts with the dictionary alone.
- **A Mac with Apple silicon (M1 or later), macOS 15 or later.**
- **Beta.** You may like to keep another IME installed, to switch back at
  any time (Windows key + Space on Windows, the input menu in the menu bar
  on the Mac).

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
*tsubame* folder; Ctrl+F7 adds a word.

### Mac

1. Download `tsubame-<version>-macos-arm64.pkg` (about 90 MB) from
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
importing words is on their 辞書と学習 page.

## Privacy

- **What you type and its conversions never leave your computer**, and
  are not logged.
- **On Windows, the only network access is the automatic update check**: when it is
  on (asked at installation, changeable on the settings' 更新 page), once a
  day it asks this project's GitHub Releases for a newer version and
  installs it after checking its signature. Nothing that identifies the
  computer or you is sent; GitHub sees the IP address and the time. No
  other program of tsubame goes on the network.
- **On the Mac, tsubame does not use the network at all.** It does not
  check for updates either: newer versions are installed by hand
  ([Updates and uninstalling](#updates-and-uninstalling)).
- **The language model runs where it cannot reach the network**, set up
  with Windows' and macOS's own means. When that cannot be set up, tsubame
  converts with the dictionary alone.
- **Your user dictionary and what tsubame learned** are stored only on
  your computer (`%LOCALAPPDATA%\tsubame` on Windows,
  `~/Library/Application Support/tsubame` on the Mac), readable by you
  alone. On Windows, nothing is learned in password fields or in private
  mode. On the Mac, while macOS protects what is typed (password fields
  and the like), tsubame converts nothing and learns nothing.
- On Windows, tsubame's programs are **excluded from Windows Error
  Reporting**, so that a crash does not send their memory, with what was
  being typed, to Microsoft.
- In Windows' sandboxed apps (Store apps and the like) nothing is learned
  and your dictionary cannot be listed.

Details: [your data and how to delete it](docs/user-data.md),
[updates](docs/updater.md), [the engine's security](docs/ipc-security.md).

## Updates and uninstalling

### Windows

- **Updates** install without a window when automatic checks are on;
  programs use the new version after a restart. To update by hand, open
  the newer MSI.
- **Uninstall** from Settings > Apps > Installed apps > tsubame > Uninstall.
  Your dictionary and settings (`%LOCALAPPDATA%\tsubame`) stay; delete that
  folder if you no longer want them.

### Mac

- **Updates**: the Mac version does not update itself. When a new version
  is out, download its package from the
  [latest release](https://github.com/tattsun/tsubame/releases/latest),
  open it, then log out and in. Your words and what tsubame learned stay.
  To get a GitHub notification when a new version is out, choose Watch > Custom >
  Releases on [tsubame's GitHub page](https://github.com/tattsun/tsubame)
  (this needs a GitHub account).
- **Uninstall**: download `tsubame-uninstall.pkg` from the latest release
  and open it; it asks for an administrator's password. Text you are in
  the middle of typing with tsubame is lost, so switch to another input
  source first. Your words and what tsubame learned
  (`~/Library/Application Support/tsubame`) stay; delete that folder if you
  no longer want them. If tsubame is still in the input menu, select it in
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
  (BSD-3-Clause, with the notices of IPAdic and others) and Japan Post's
  postal codes.
- All third-party material and its notices: [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).

## For developers

The engine is written in Rust; on Windows tsubame is a Text Services
Framework text service, on the Mac an InputMethodKit input method. [docs/README.md](docs/README.md) lists the
documents: design, measurements, building from source, CI and releases.
Please read [CONTRIBUTING.md](CONTRIBUTING.md) before a pull request.
