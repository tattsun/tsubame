# tsubame

[日本語](README.md)

tsubame is a Japanese input method (IME) for Windows. It is open source,
and all conversion happens on your computer: a small language model,
running locally, reads what the dictionary converted and corrects it.
A macOS version is planned.

## Why use it

- **A language model checks each conversion.** The dictionary answers every
  key at once; then the model (zenz-v3.2-small) reads the result in context
  and fixes it. Typing never waits for the model. Sentences converted
  exactly right: 54.0% with the dictionary alone and 86.5% with the model on
  AJIMEE-Bench (200 sentences), 46.5% and 57.4% on 2,167 sentences from
  blogs (measured in CI, December 2026; not compared with other input
  methods under the same conditions; [details](docs/benchmarks.md)).
- **Live conversion:** text converts as you type, without Space, when you
  begin the next word or pause. It can be switched off.
- **Bring your words:** imports the user dictionary exported from Microsoft
  IME, Google Japanese Input or Mozc.
- **Microsoft IME's keys** by default (ATOK and Kotoeri layouts too); kana
  input, suggestions, reconversion, dates and numbers.
- **Built for Store apps and the Start menu's search box** as well (tested
  by automation; no reports from real use yet).
- **Nothing you type leaves your computer** ([Privacy](#privacy)).

## Status

- **Beta.** Few people have used it yet; expect problems. Keep another IME
  installed so that you can switch back (Windows key + Space).
- **Windows 11, 64-bit (x64).** Windows 10 is untested; ARM64 Windows is not
  supported yet. The language model needs a processor with AVX2; on others
  tsubame converts with the dictionary alone.
- Not there yet: macOS, ARM64, code signing.
  [docs/parity.md](docs/parity.md) compares tsubame with other input methods.

## Install

1. Download `tsubame-<version>-x64.msi` (about 120 MB) from the
   [latest release](https://github.com/tattsun/tsubame/releases/latest) and
   open it.
2. It is not code-signed yet, so Windows shows "**Windows protected your
   PC**": choose "**More info**", then "**Run anyway**". The administrator
   prompt shows an unknown publisher.
3. Accept the terms, choose whether to check for updates automatically,
   and install.
4. Select tsubame with **Windows key + Space**. The taskbar shows **あ** or
   **A**; 半角/全角 switches between them. Programs that were open may need a
   restart.

> **Not installable while Smart App Control is on.** Windows 11 blocks
> unsigned programs then (Windows Security > App & browser control shows
> its state). In *evaluation* tsubame installs, but stops working if Windows
> later switches it on. Please do not turn it off for tsubame; wait for
> signed releases.

If tsubame is not in the list: Settings > Time & language > Language &
region > Japanese > Language options > Add a keyboard. The settings open
from a right click on あ / A in the taskbar, or from the Start menu's
*tsubame* folder; Ctrl+F7 adds a word.

## Privacy

- **What you type and its conversions never leave your computer**, and
  are not logged.
- **The only network access is the automatic update check**: when it is
  on (asked at installation, changeable on the settings' 更新 page), once a
  day it asks this project's GitHub Releases for a newer version and
  installs it after checking its signature. Nothing that identifies the
  computer or you is sent; GitHub sees the IP address and the time. No
  other program of tsubame goes on the network.
- **Your user dictionary and what tsubame learned** are stored only in
  `%LOCALAPPDATA%\tsubame`, readable by you alone. Nothing is learned in
  password fields or in private mode.
- tsubame's programs are **excluded from Windows Error Reporting**, so that
  a crash does not send their memory, with what was being typed, to
  Microsoft.
- In sandboxed apps (Store apps and the like) nothing is learned and your
  dictionary cannot be listed.

Details: [your data and how to delete it](docs/user-data.md),
[updates](docs/updater.md), [the engine's security](docs/ipc-security.md).

## Updates and uninstalling

- **Updates** install without a window when automatic checks are on;
  programs use the new version after a restart. To update by hand, open
  the newer MSI.
- **Uninstall** from Settings > Apps > Installed apps > tsubame > Uninstall.
  Your dictionary and settings (`%LOCALAPPDATA%\tsubame`) stay; delete that
  folder if you no longer want them.

## Problems and feedback

Open an issue on [GitHub](https://github.com/tattsun/tsubame/issues) with
the tsubame version (Settings > Apps), the Windows version, and what you
did in which program and what happened. If you can, add the output of the
command below, run in an ordinary (not elevated) PowerShell. It contains
nothing you typed; read it before posting.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\diagnose.ps1"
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
Framework text service. [docs/README.md](docs/README.md) lists the
documents: design, measurements, building from source, CI and releases.
Please read [CONTRIBUTING.md](CONTRIBUTING.md) before a pull request.
