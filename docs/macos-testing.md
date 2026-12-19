# Trying tsubame on a Mac

This is for someone who wants to try a CI build of the macOS input method
on their own Mac. **Nothing is known from real machines**: the build was
made and tested by automation on GitHub's macOS runners, and the code was
written by an AI model that could not run macOS. Expect problems and
please report them. What the input method is and how it is built:
[macos-frontend.md](macos-frontend.md).

To use tsubame, install the signed package of a release instead, as the
[README](../README.en.md#mac) says. This page is for trying a change
before it is released.

## Before you start

What you need: a Mac with Apple silicon (M1 or later) and **macOS 15
(Sequoia) or later**. Intel Macs are not supported by this build.

The input method is a program that macOS starts for the applications you
type in. A bug in it can make typing stop working until you switch to
another input source. tsubame is built so that keys pass through
unconverted when something goes wrong, but that has not been proven on a
real Mac. Before you install it:

* Know how to switch input sources from the keyboard: **Control+Space**,
  or the 🌐 (Globe) key, depending on your settings in *System Settings →
  Keyboard → Keyboard Shortcuts → Input Sources*. The input menu in the
  menu bar works too.
* Optionally, turn on *System Settings → General → Sharing → Remote
  Login*, so that you can log in over SSH from another machine and run
  the commands under [If input stops working](#if-input-stops-working).

tsubame is installed for the whole Mac, in `/Library`, which needs an
administrator's password. There, programs you run cannot change it; in
your own Library folder, any program of yours could replace tsubame's
engine host and read what you type. Other accounts on the Mac get the
engine host at their next login too; they type through tsubame only if
they add it as an input source.

## Get the build

1. Find the run of the *macOS* workflow on GitHub (Actions → macOS →
   the run; its number is in the address), and download its artifact
   **tsubame-macos** with the GitHub CLI:
   `gh run download <run id> -R tattsun/tsubame -n tsubame-macos -D
   tsubame-download` (it puts the file in the folder `tsubame-download`).
   Do not download it with a browser: a browser's download carries a
   quarantine mark, macOS does not start a build signed ad hoc with it,
   and `install.sh` refuses such a copy. The GitHub CLI adds no mark.
2. In Terminal, go to the folder that holds `tsubame-macos.tar.gz` and
   unpack it:

   ```sh
   tar -xzf tsubame-macos.tar.gz
   cd tsubame-macos
   ```

   The folder holds `tsubame.app` (with the dictionary, the language model
   and the program that runs it), `install.sh`, `uninstall.sh`,
   `agent.sh`, the licenses, these documents and `BUILD-INFO.txt` (the
   commit and the run it was built from).

3. **Check that GitHub built it**, before you unpack it if you can. The
   package is signed ad hoc, which anyone can do for any program, so
   macOS cannot tell who made it. The nightly runs record where each
   package came from (an attestation), which the GitHub CLI checks:

   ```sh
   gh attestation verify tsubame-macos.tar.gz --repo tattsun/tsubame \
     --signer-workflow tattsun/tsubame/.github/workflows/macos.yml \
     --source-ref refs/heads/main
   ```

   It must say that the verification succeeded. A run started by hand
   records one only when asked to; its *Summary* page shows the file's
   SHA-256 instead, which must equal what `shasum -a 256
   tsubame-macos.tar.gz` prints. Do not install a package that passes
   neither check, and do not install one that someone sends you: it is
   whatever they made, and an input method sees everything you type.

## Install

1. In the `tsubame-macos` folder, as yourself (not with `sudo`; it asks
   for your password when it needs it):

   ```sh
   ./install.sh
   ```

   It copies `tsubame.app` into `/Library/Input Methods`, owned by the
   system, and starts the engine host (`tsubame-host`, a background
   program without a window) as a launch agent, whose description it
   writes into `/Library/LaunchAgents`; macOS also starts it at every
   login. A copy with the quarantine mark of a browser's download is
   refused (above); `install.sh` does not remove the mark. A tsubame that
   an earlier version installed in your own Library is removed.

   By hand, it is the same as:

   ```sh
   sudo cp -R tsubame.app "/Library/Input Methods/"
   sudo chown -R root:wheel "/Library/Input Methods/tsubame.app"
   ./agent.sh install
   ```

2. **Log out and in.** macOS looks for new input methods at login. (The
   test machines cannot log out, and there macOS would not enable the copy
   in `/Library` before it: please say if tsubame is missing from the
   list in step 3 after you have logged in again.)
3. *System Settings → Keyboard → Text Input → Input Sources → Edit…* →
   **+** → *Japanese* → **tsubame** (or its modes) → *Add*.
4. macOS then asks whether to allow the input source, saying that it
   could collect what you type, such as a credit card number or your home
   address. macOS asks this before it enables an input method that does
   not come with it (seen on GitHub's macOS 15 and 26 runners). Click
   **Allow**.
5. Choose **Hiragana (tsubame)** (ひらがな (tsubame) if your Mac is set to
   Japanese) in the input menu in the menu bar.

## What to try

In TextEdit, Safari (a search field and a text area on a web page),
Terminal, and an application built on Electron if you use one (Visual
Studio Code, Slack, Discord, ...):

* Right after you first choose tsubame: if what you type comes out as
  plain letters, click into another window and back, and please report
  it. On the test machines, macOS started tsubame only when another
  application became active.

* Type `nihongo`: it is underlined as you type (にほんご). Press **Space**:
  it becomes 日本語. Press **Return**: it is committed.
* Press Space again after converting: the candidate window opens below
  the text. The arrow keys and Space move in it, Return chooses, and a
  click on an entry chooses it.
* The end of the list is the same six forms each time, with a label at
  the right: すべてひらがな, すべてカタカナ, 全角英字, 半角英字, 先頭だけ大文字
  and すべて小文字. `neko` Space and then ↑ goes straight to the last of
  them; are the labels easy to read, in light and dark mode, and does
  VoiceOver read them? ([candidate-list.md](candidate-list.md))
* The 英数 and かな keys of a JIS keyboard switch Japanese input off and
  on; the input menu in the menu bar switches between the five modes.
* F6 to F10 convert what is typed to hiragana, katakana, half-width
  katakana, full-width and half-width letters.
* Laughter: `kusawww` shows `くさｗｗｗ` and gives `草ｗｗｗ`, never `っっw`;
  `ww.` gives `ｗｗ。`, `wwa` is still `っわ`, and F10 writes `www`
  ([romaji.md](romaji.md)).
* The keys are those of ことえり, the Japanese input method that comes
  with macOS: Control+J, K, L and ; also convert what is typed to
  hiragana, katakana, full-width and half-width letters. Microsoft IME's
  or ATOK's keys can be chosen in the settings app (below).
* TextEdit, Safari and applications from the App Store run in App
  Sandbox, and tsubame learns and suggests there as anywhere else: a
  phrase committed in Terminal should be offered in TextEdit when you
  type its beginning, and the other way round.
* A password field in Safari: what you type should go in as it is,
  never converted, and nothing typed there should be learned. The same
  in Terminal with Secure Keyboard Entry on (in the Terminal menu): while
  it is on, tsubame converts nothing. Please note whether that is only in
  Terminal or in every application while Terminal is open. If tsubame
  ever stops converting everywhere, an application may have left secure
  input on; `ioreg -l -w 0 | grep SecureInput` may name its process. When secure
  input comes on, macOS switches to a Latin input source by itself, and
  on CI it did not switch back to tsubame when secure input went off.
  Please note whether you have to choose tsubame again in the input menu
  after a password field, and whether tsubame converts again in that
  application's other windows (on CI it did not, until another
  application was used).
* The candidate window with dark mode on, on a second display, near the
  bottom and the right edge of the screen, and with VoiceOver on
  (Command+F5): whether it is easy to read, appears next to the text, and
  is read out.
* Typing quickly in Terminal and in Safari. On the test machines,
  Terminal once lost letters typed quickly (`nihongo` gave 「にh」); the
  cause found was changed, and CI has not seen it since. If letters go
  missing, please report it, with the application.
* Caps Lock on and off while typing.
* After the Mac has slept and woken, and after logging out and in:
  typing works again without anything else to do.
* The language model: in the `tsubame-macos` folder, `./agent.sh status`
  should show `neural lane ready` and a line `inference process <number>;
  taken away: no files, no sockets, no child processes, low priority, no
  core dump`. With it, conversions of whole sentences should come out
  better a moment after you stop typing. In Activity Monitor,
  `tsubame-infer` used about 170 MB on the test machines.
* How quickly the text appears as you type, with and without the
  language model (stop the host with the command under
  [If input stops working](#if-input-stops-working), move the model away
  with `sudo mv "/Library/Input Methods/tsubame.app/Contents/Resources/models"
  /tmp/`, and start the host again with `./agent.sh install`; run
  `./install.sh` again afterwards to put it back).
* After a day of use, in Activity Monitor: the memory of `tsubame`,
  `tsubame-host` and `tsubame-infer`.
* The settings app, 「tsubame の設定」. Open it with 設定を開く… in the
  input menu while tsubame is selected (nobody has chosen it there by
  hand yet; CI does it through the Accessibility API), or with
  `open "/Library/Input Methods/tsubame.app/Contents/Helpers/tsubame Settings.app"`.
  Each page should show tsubame's current settings, and a change should
  apply the next time you type (in an application that is already open
  too). On 辞書と学習, add a word with 単語の登録 and find it in the
  辞書ツール; on 覚えたこと, the lists should show what you typed, and
  a row you delete there should not come back in conversions. If you
  have words in macOS's own user dictionary, export them (input menu →
  ユーザ辞書を編集, select the words, Control-click, 書き出す) and import
  the file with ほかの IME の辞書を取り込む…: nobody has tried this with a
  real export yet. Please note anything that reads wrong, looks wrong in dark mode,
  or cannot be reached with the keyboard or VoiceOver, and whether you
  would look for it somewhere else.

When you report a problem, please say: the macOS version, the Mac, the
application, what you typed, and what you saw (a screenshot helps).

## If input stops working

In order of escalation:

1. **Switch to another input source**: Control+Space, the 🌐 key, or the
   input menu in the menu bar.
2. **If one application is frozen**, quit it (Command+Option+Esc).
3. **End the input method**: in Terminal,
   `pkill -f "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame"`.
   macOS starts it again when it is needed.
4. **Stop the engine host**:

   ```sh
   launchctl bootout gui/$(id -u)/io.github.tattsun.tsubame.host
   ```

   With the host stopped, tsubame lets keys through unconverted. `./install.sh`
   or `./agent.sh install` starts it again.
5. **Remove tsubame**: `./uninstall.sh` in the `tsubame-macos` folder (see
   [Uninstall](#uninstall)). If you no longer have the folder:

   ```sh
   launchctl bootout gui/$(id -u)/io.github.tattsun.tsubame.host
   sudo rm -f /Library/LaunchAgents/io.github.tattsun.tsubame.host.plist
   sudo rm -rf "/Library/Input Methods/tsubame.app"
   pkill -f "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame"
   ```

6. **If you cannot type in Terminal at all**, run those commands from
   another machine over SSH (with Remote Login on), logged in as your own
   account. If `launchctl bootout` says it is not permitted there, run it
   with `sudo`. Then log out and in on the Mac.
7. **If logging in itself does not work** (nobody has seen this; it is the
   case to plan for): log in as another user of the Mac, or over SSH.
   Other accounts load the engine host too, but type through tsubame only
   if they added it. From there, an administrator can remove it:

   ```sh
   sudo rm -rf "/Library/Input Methods/tsubame.app"
   sudo rm -f /Library/LaunchAgents/io.github.tattsun.tsubame.host.plist
   ```

## Uninstall

`./uninstall.sh` in the `tsubame-macos` folder (as yourself; it asks for
your password) stops the engine host and removes its launch agent,
deletes `/Library/Input Methods/tsubame.app`, and ends the input method.
Other accounts that are logged in keep the engine host until they log
out. Then remove tsubame's modes in *System Settings
→ Keyboard → Text Input → Input Sources* if they are still listed, and log
out and in.

Your own words and what tsubame has learned stay in `~/Library/Application
Support/tsubame`; delete that folder to remove them too. macOS also keeps
a folder for the input method's sandbox in `~/Library/Containers`;
tsubame keeps nothing in it.

## For the owner: what needs a Mac

Checks that CI cannot make, written down for the project's owner (and
anyone with a Mac who wants to help). Each says what to expect.

### Another program in tsubame's place

The security review of 2026-12-16 (M1) found that a program of the user
could unload tsubame's agent and load its own under the same name. The
input method now accepts only tsubame's engine host, by its code
signature. With a development build installed and working:

1. Make an impostor: a copy of the host signed under its identifier, with
   other code (no hardened runtime, so another hash):

   ```sh
   cp "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" /tmp/impostor
   codesign --force --sign - --identifier io.github.tattsun.tsubame.host /tmp/impostor
   launchctl bootout gui/$(id -u)/io.github.tattsun.tsubame.host
   sed 's|/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host|/tmp/impostor|' \
     /Library/LaunchAgents/io.github.tattsun.tsubame.host.plist > /tmp/impostor.plist
   launchctl bootstrap gui/$(id -u) /tmp/impostor.plist
   ```

2. Type in TextEdit with tsubame selected: what you type must go in
   unconverted. Note whether macOS showed a notice ("Background Items
   Added", or any other) when the job was loaded.
3. Put tsubame's agent back:

   ```sh
   launchctl bootout gui/$(id -u)/io.github.tattsun.tsubame.host
   launchctl bootstrap gui/$(id -u) /Library/LaunchAgents/io.github.tattsun.tsubame.host.plist
   rm /tmp/impostor /tmp/impostor.plist
   ```

   Conversion must work again within a few seconds.

Also: whether macOS asks for anything (App Management, an administrator)
when a file inside `/Library/Input Methods/tsubame.app` is changed with
`sudo`, and whether a tsubame that a program registered under tsubame's
InputMethodKit name before tsubame started (`io.github.tattsun.inputmethod.tsubame_Connection`)
would get the keys (the review's N4; probably not something to try
without a way to do it safely).

### Terminal's Secure Keyboard Entry

While secure input is on, tsubame composes nothing and sends nothing to
the host ([macos-frontend.md](macos-frontend.md#the-input-method)). CI
tried it only with test windows. Terminal's Secure Keyboard Entry keeps
secure input on for as long as Terminal is in front, so with it on,
this rule may mean that no Japanese can be typed in Terminal at all.
With tsubame installed in `/Library` (`./install.sh`) and working:

1. In Terminal, with tsubame selected: `nihongo`, Space, Return gives
   日本語.
2. Turn on Secure Keyboard Entry (in the Terminal menu).
3. Note the input source in the menu bar: whether tsubame stays
   selected, or macOS switches to another one by itself. If it switched,
   choose tsubame again in the input menu, and note whether it can be
   chosen.
4. Type `nihongo`, Space, Return. Note whether any Japanese can be typed
   in Terminal now. Under the rule above, the keys go in as typed
   (`nihongo`), nothing is underlined, and nothing is learned.
5. Turn Secure Keyboard Entry off. Note whether tsubame converts again
   in Terminal without being chosen again.

If no Japanese can be typed while it is on, whether that stays so is
decided after trying it.

### A release signed with the Developer ID

The release workflow signs, notarizes and staples a release
(`macos-sign`), and `macos-try` installs the signed package with a
download's quarantine mark, types through it in TextEdit, Terminal,
Safari and Chrome and its own windows, and removes it, on macOS 15 and 26
([release.md](release.md#macos)). What it cannot check, on a Mac of the
owner's, with the signed package from the release:

1. Downloaded with a browser (so that it has the quarantine mark), the
   package opens in Installer with no warning about its developer, and no
   step around the quarantine mark is needed. Its pages are in the Mac's
   language (Japanese or English).
2. After installing, logging out and in, and adding tsubame in System
   Settings: conversion works in TextEdit, Safari and Terminal. That shows
   that the requirements naming the team are met by the team's own
   signatures; CI can only try those of a development build.
3. In Terminal:

   ```sh
   "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" signing
   "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" status --mach-service io.github.tattsun.tsubame.host
   spctl --assess --type execute --verbose=2 "/Library/Input Methods/tsubame.app"
   pkgutil --pkg-info io.github.tattsun.tsubame.pkg
   ```

   The first says the team; the second gets the host's answer; the third
   says `accepted` and `source=Notarized Developer ID`; the fourth shows
   the version.
4. The same package installed again over itself: after logging out and
   in, conversion still works, and what was learned is still there.
5. `tsubame-uninstall.pkg`, downloaded the same way: it opens with no
   warning, removes tsubame (`/Library/Input Methods/tsubame.app` and
   `/Library/LaunchAgents/io.github.tattsun.tsubame.host.plist` are gone,
   and `pkgutil --pkg-info io.github.tattsun.tsubame.pkg` finds nothing),
   and keeps `~/Library/Application Support/tsubame`. Note whether
   tsubame is still listed in System Settings before logging out.
