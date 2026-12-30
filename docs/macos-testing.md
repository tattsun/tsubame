# Trying tsubame on a Mac

A guide for trying tsubame on a Mac and reporting what goes wrong: a
release, or a build of a change before it is released. What the input
method is and how it is built: [macos-frontend.md](macos-frontend.md).

## Before you start

You need a Mac with Apple silicon (M1 or later) and **macOS 15 (Sequoia)
or later**.

An input method runs in the way of everything you type. When something
goes wrong, tsubame lets keys through unconverted, but be ready to leave
it:

* Know how to switch input sources from the keyboard: **Control+Space**,
  or the 🌐 (Globe) key, depending on *System Settings → Keyboard →
  Keyboard Shortcuts → Input Sources*. The input menu in the menu bar
  works too.
* Optionally, turn on *System Settings → General → Sharing → Remote
  Login*, so that you can log in over SSH from another machine and run the
  commands under [If input stops working](#if-input-stops-working).

## Install

**A release** (this is the way to use tsubame): the signed package
`tsubame-<version>-macos-arm64.pkg`, as the [README](../README.en.md#mac)
says. What the installer does: [macos-installer.md](macos-installer.md).

**A build of a change**: a development build from CI, as below. It is
signed ad hoc, so macOS cannot tell who made it, and it keeps your words
and history where any program of yours can read them
([macos-frontend.md](macos-frontend.md#signing)). Try the change with it,
then install a release again. It has no automatic updates.

### Get the build

1. Find the run of the *macOS* workflow on GitHub (its number is in the
   address) and download its artifact with the GitHub CLI:

   ```sh
   gh run download <run id> -R tattsun/tsubame -n tsubame-macos -D tsubame-download
   cd tsubame-download
   ```

   Do not use a browser: its downloads carry a quarantine mark, with
   which macOS does not start a build signed ad hoc, and `install.sh`
   refuses such a copy.
2. **Check that GitHub built it.** The nightly runs record where each
   package came from:

   ```sh
   gh attestation verify tsubame-macos.tar.gz --repo tattsun/tsubame \
     --signer-workflow tattsun/tsubame/.github/workflows/macos.yml \
     --source-ref refs/heads/main
   ```

   A run started by hand records this only when asked to. Its *Summary*
   page shows the file's SHA-256 instead, which must equal what
   `shasum -a 256 tsubame-macos.tar.gz` prints. Do not install a package
   that passes neither check, and do not install one that someone sends
   you: an input method sees everything you type.
3. Unpack and install it, as yourself and not with `sudo` (the script asks
   for your password when it needs it):

   ```sh
   tar -xzf tsubame-macos.tar.gz
   cd tsubame-macos
   ./install.sh
   ```

   It puts `tsubame.app` into `/Library/Input Methods` and the engine
   host's launch agent into `/Library/LaunchAgents`, owned by the system,
   where programs you run cannot change them.

### Add the input source

1. **Log out and in.** macOS looks for new input methods at login.
2. *System Settings → Keyboard → Text Input → Input Sources → Edit…* →
   **+** → *Japanese* → **tsubame** → *Add*.
3. macOS warns that an input source could collect what you type, as it
   does for every input method that does not come with it. Click **Allow**.
4. Choose **ひらがな (tsubame)** (Hiragana (tsubame) if your Mac is set to
   English) in the input menu in the menu bar. If what you type stays plain
   letters right after that, click into a window of another application and
   back.

## What to try

In TextEdit, Safari (a search field and a text area), Terminal, and an
application built on Electron if you use one (Visual Studio Code, Slack,
Discord, ...):

* **Converting.** Type `nihongo`: it is underlined as you type. Press
  **Space**: it becomes 日本語. Press **Return**: it is committed. Space
  again opens the candidate window below the text; the arrow keys and
  Space move in it, Return or a click chooses.
* **A last ん typed with one `n`.** `konosyasin`, then Return: この写真. Type
  it again and wait a moment without Return: it becomes この写真 by itself.
* **The forms at the end of the list**
  ([candidate-list.md](candidate-list.md)): `neko`, Space, then ↑ goes to
  the last of them. Are the labels at the right easy to read?
* **Keys.** 英数 and かな switch Japanese input off and on; F6 to F10
  convert to hiragana, katakana, half-width katakana, full-width and
  half-width letters. The other keys are those of ことえり: Control+J, K,
  L and ; do the same as F6, F7, F9 and F10. Microsoft IME's or ATOK's
  keys can be chosen in the settings app. Caps Lock on and off while
  typing.
* **Laughter**: `kusawww` gives `草ｗｗｗ`, never `っっw`
  ([romaji.md](romaji.md)).
* **Suggestions**: a phrase committed in Terminal should be offered in
  TextEdit when you type its beginning, and the other way round.
* **Taking a suggestion off**: the small line under the list says `tab 選択`,
  and once an entry is selected `⇧delete 削除`; the list should not change its
  size or move. ⇧delete (Shift+delete), fn+⇧delete and fn+⌃delete take the
  selected entry off, and it is not offered again. With nothing selected,
  ⇧delete takes nothing off. The words of the dictionary taken off are in the
  settings app, 覚えたこと > サジェストから消した候補を表示する…, where 戻す puts
  them back.
* **The candidate window** in dark mode, on a second display, near the
  bottom and the right edge of the screen, and with VoiceOver
  (Command+F5): is it easy to read, next to the text, and read out?
* **Typing quickly**, and typing as soon as an application opens
  ([below](#keys-typed-right-after-an-application-opens)). If letters go
  missing, say in which application.
* **Password fields.** What you type goes in as it is, and nothing is
  learned. macOS switches to a Latin input source by itself there: choose
  tsubame again afterwards if it does not come back.
* **Terminal's Secure Keyboard Entry** (in the Terminal menu): while it is
  on, tsubame converts nothing, on purpose
  ([macos-frontend.md](macos-frontend.md#the-input-method)). If tsubame
  stops converting everywhere, an application may have left secure input
  on; `ioreg -l -w 0 | grep SecureInput` may name its process.
* **The input menu's items**:
  * プライベート モード: with its check mark, typing converts as usual,
    and what you typed does not come up as a suggestion later. It is off
    again after logging out and in.
  * 発表中は履歴を出さない: what you typed before does not come up as
    suggestions, and the settings app shows the same switch as off.
  * このアプリでは直接入力: in the application in front, keys go in as
    typed; other applications convert as usual.
  * 入力履歴を消去… and 学習した内容を消去…: a small window asks first, and
    「キャンセル」 changes nothing. Is it easy to find, over a full-screen
    application too? (It does not take the keyboard: click its buttons.)
* **The settings app**: 設定を開く… in the input menu. A change applies the
  next time you type, in open applications too. On 辞書と学習, add a word
  and find it in the 辞書ツール. If you have words in macOS's own user
  dictionary, export them (input menu → ユーザ辞書を編集, select the words,
  Control-click, 書き出す) and import the file with
  ほかの IME の辞書を取り込む…. On 覚えたこと, a row you delete should not
  come back in conversions. Does anything read wrong, look wrong in dark
  mode, or stay out of reach of the keyboard or VoiceOver?
* **The language model**: the status (below) shows `neural lane ready`.
  Whole sentences should come out better a moment after you stop typing.
* **After sleep and waking, and after logging out and in**: typing works
  again without anything else to do.

When you report a problem, please give the macOS version, the Mac, the
application, what you typed and what you saw (a screenshot helps), and
the output of this command, which contains nothing you typed:

```sh
"/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" status --mach-service io.github.tattsun.tsubame.host
```

### Keys typed right after an application opens

On macOS 15, an application that has just opened can take the keys typed
in its first moments itself, before macOS connects it to the input method.
They then go in unconverted, and tsubame never gets them
([macos-frontend.md](macos-frontend.md#keys-typed-right-after-an-application-opens)).

After a word whose first letters were not converted, run this in Terminal
within two minutes:

```sh
log show --last 2m --style compact --predicate 'process == "tsubame"' | grep 'first key'
```

Each line is about the first key tsubame got after it was activated in a
window; which key it was is not written. `composed` means that tsubame
converted everything it got, and the letters before were typed too early.
`went to the application` is followed by the reason why tsubame let the
key through. No line for that moment means that tsubame was not activated
at all. Please report the last two.

## If input stops working

In order of escalation:

1. **Switch to another input source**: Control+Space, the 🌐 key, or the
   input menu in the menu bar.
2. **If one application is frozen**, quit it (Command+Option+Esc).
3. **End the input method**; macOS starts it again when it is needed:

   ```sh
   pkill -f '^/Library/Input Methods/tsubame\.app/Contents/MacOS/tsubame( |$)'
   ```

4. **Stop the engine host**:

   ```sh
   launchctl bootout gui/$(id -u)/io.github.tattsun.tsubame.host
   ```

   tsubame then lets keys through unconverted. The host starts again at
   the next login.
5. **Remove tsubame** ([Uninstall](#uninstall)), or by hand:

   ```sh
   launchctl bootout gui/$(id -u)/io.github.tattsun.tsubame.host
   launchctl bootout gui/$(id -u)/io.github.tattsun.tsubame.updater
   sudo rm -f /Library/LaunchAgents/io.github.tattsun.tsubame.host.plist
   sudo rm -f /Library/LaunchAgents/io.github.tattsun.tsubame.updater.plist
   sudo rm -rf "/Library/Input Methods/tsubame.app"
   pkill -f "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame"
   ```

6. **If you cannot type in Terminal at all**, run those commands over SSH
   from another machine, logged in as your own account (with Remote Login
   on). If `launchctl bootout` says it is not permitted there, run it with
   `sudo`. Then log out and in on the Mac.
7. **If logging in itself does not work**, log in as another user of the
   Mac or over SSH, and have an administrator run the `sudo` lines above.
   Other accounts type through tsubame only if they added it.

## Uninstall

A release: open `tsubame-uninstall.pkg` from the same release. A
development build: `./uninstall.sh` in the `tsubame-macos` folder, as
yourself. Both stop the engine host, remove the agents and the bundle, and
end the input method. Remove tsubame in *System Settings → Keyboard → Text
Input → Input Sources* if it is still listed, and log out and in.

Your own words and what tsubame has learned stay, in the folder
[user-data.md](user-data.md#where-it-is) names; delete it to remove them
too.

## Checks for a release

What CI cannot see, for a maintainer or anyone with a Mac who wants to
help. Each says what to expect.

### A release signed with the Developer ID

CI installs the signed package, types through it and removes it
([release.md](release.md#macos)). By hand, with the package downloaded
from the release with a browser:

1. It opens in Installer with no warning about its developer. Its pages
   are in the Mac's language (Japanese or English).
2. After logging out and in and adding tsubame, conversion works in
   TextEdit, Safari and Terminal.
3. In Terminal:

   ```sh
   "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" signing
   "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" status --mach-service io.github.tattsun.tsubame.host
   spctl --assess --type execute --verbose=2 "/Library/Input Methods/tsubame.app"
   pkgutil --pkg-info io.github.tattsun.tsubame.pkg
   ```

   The first names the team. The second shows `neural lane ready`, an
   `inference process` line, and `protections no IP networking` with no
   `did not take` line under it. The third says `accepted` and
   `source=Notarized Developer ID`. The fourth shows the version.

   If the second gets no answer, start the host by hand to see why: a
   release's host serves only from its bundle in `/Library/Input Methods`,
   owned by root, and only in its own sandbox. Stop it with Control-C.

   ```sh
   "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" serve --runtime-dir "$(mktemp -d)" --no-neural --no-user-data
   ```

4. The package of a newer version installed over it, or the same one again:
   without logging out, conversion works in the applications that were
   open, and what was learned is still there.
5. `tsubame-uninstall.pkg` opens with no warning and removes tsubame: the
   bundle and both agents are gone, `pkgutil --pkg-info
   io.github.tattsun.tsubame.pkg` finds nothing, and the user's data is
   still there.

### The user's data in the app group's container

A release keeps the user's data in
`~/Library/Group Containers/<Team ID>.io.github.tattsun.tsubame`, and
macOS asks before a program of another team opens it
([user-data.md](user-data.md#where-it-is)). Data found in
`~/Library/Application Support/tsubame`, a development build's for
example, is moved there once.

1. The status names that folder as the `data folder`, and the settings
   app's 覚えたこと page names the same one.
2. With Terminal **not** under Full Disk Access (System Settings,
   プライバシーとセキュリティ):

   ```sh
   head -c 40 ~/Library/Group\ Containers/*.io.github.tattsun.tsubame/input-history.tsv
   ```

   macOS asks whether Terminal may access data from other apps before
   anything is shown. If you do not allow it, the command says
   `Operation not permitted`.
3. `tsubame-host status` without `--mach-service` goes over the socket,
   which any program of yours can reach. It answers with no `user data`
   line.

### The inference program

1. In Activity Monitor (View, All Processes, Hierarchically),
   `tsubame-infer` is under `launchd`, not under `tsubame-host`
   ([macos-frontend.md](macos-frontend.md#the-inference-process)).
2. Force it to quit there. Within a few seconds the status shows another
   process number, and typing goes on without a pause you notice.
3. After a day of use, look at the memory of `tsubame`, `tsubame-host` and
   `tsubame-infer`. The host ends the last one past a gigabyte; it uses far
   less.

### The updater

With a release installed ([updater.md](updater.md#macos)):

1. In Terminal:

   ```sh
   updater="/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-update"
   data=~/Library/Containers/io.github.tattsun.tsubame.updater/Data/Library
   launchctl print "gui/$(id -u)/io.github.tattsun.tsubame.updater" | grep -E 'state|program|run interval'
   "$updater" check
   cat "$data/Application Support/io.github.tattsun.tsubame.updater/update.log"
   ```

   The agent starts the installed updater every 1,200 seconds, not at
   login. `check` says the version is up to date, or which newer one there
   is; the log has a line per step. macOS may ask before Terminal reads
   the log.
2. When a newer release is out (`"$updater" scheduled --now` does not wait
   a day): the package is downloaded, and Installer opens with it
   **behind** the window in use while typing goes on there. The settings
   app's 更新 page says that the version waits to be installed, and when it
   was checked by the clock in the menu bar. The next day's check does not
   open Installer again.
3. Installing from there asks for an administrator's password, on a
   standard account for an administrator's name too. Then, without logging
   out, the new version works in the applications that were open, tsubame
   is still selected, and what was learned is still there.
4. Switched off (the 更新 page, or `defaults write
   io.github.tattsun.tsubame.update AutomaticChecks -bool false`),
   `"$updater" scheduled --now` says `automatic updates are off`. A
   configuration profile that sets the same key for that domain decides
   over the user's value.
5. With Terminal **not** under Full Disk Access, `cp /dev/null
   "$data/Caches/io.github.tattsun.tsubame.updater/x"` is refused, or macOS
   asks first.
6. After `tsubame-uninstall.pkg`, the updater's agent and its preferences
   are gone.
