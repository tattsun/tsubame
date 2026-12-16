# Trying tsubame on a Mac

This is for someone who wants to try a CI build of the macOS input method
on their own Mac. **Nothing is known from real machines**: the build was
made and tested by automation on GitHub's macOS runners, and the code was
written by an AI model that could not run macOS. Expect problems and
please report them. What the input method is and how it is built:
[macos-frontend.md](macos-frontend.md).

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

Everything is installed in your own Library folder. Nothing needs
administrator rights, and other accounts on the Mac are not affected.

## Get the build

1. Open the run of the *macOS* workflow on GitHub (Actions → macOS →
   the run) → *Summary* → *Artifacts* → download **tsubame-macos**. With
   the GitHub CLI: `gh run download <run id> -R tattsun/tsubame -n
   tsubame-macos -D tsubame-download` (it puts the file in the folder
   `tsubame-download`).
2. Unzip the download if your browser has not. In Terminal, go to the
   folder that holds `tsubame-macos.tar.gz` and unpack it:

   ```sh
   tar -xzf tsubame-macos.tar.gz
   cd tsubame-macos
   ```

   The folder holds `tsubame.app` (with the dictionary, the language model
   and the program that runs it), `install.sh`, `uninstall.sh`,
   `agent.sh`, the licenses, these documents and `BUILD-INFO.txt` (the
   commit and the run it was built from).

## Install

1. In the `tsubame-macos` folder:

   ```sh
   ./install.sh
   ```

   It copies `tsubame.app` into `~/Library/Input Methods`, removes the
   quarantine mark that a download carries, and starts the engine host
   (`tsubame-host`, a background program without a window) as a launch
   agent of your account, which macOS also starts at every login. The
   build is signed ad hoc, not with a Developer ID, so macOS would refuse
   to start it with the quarantine mark.

   By hand, it is the same as:

   ```sh
   mkdir -p ~/Library/Input\ Methods
   cp -R tsubame.app ~/Library/Input\ Methods/
   xattr -dr com.apple.quarantine ~/Library/Input\ Methods/tsubame.app
   ./agent.sh install
   ```

2. **Log out and in.** macOS looks for new input methods at login.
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
* The 英数 and かな keys of a JIS keyboard switch Japanese input off and
  on; the input menu in the menu bar switches between the five modes.
* F6 to F10 convert what is typed to hiragana, katakana, half-width
  katakana, full-width and half-width letters.
* The keys are those of ことえり, the Japanese input method that comes
  with macOS: Control+J, K, L and ; also convert what is typed to
  hiragana, katakana, full-width and half-width letters. This package has
  no way to choose other keys (Microsoft IME's or ATOK's) yet.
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
  [If input stops working](#if-input-stops-working), remove
  `tsubame.app/Contents/Resources/models` from the installed copy, and
  start the host again with `./agent.sh install`).
* After a day of use, in Activity Monitor: the memory of `tsubame`,
  `tsubame-host` and `tsubame-infer`.

When you report a problem, please say: the macOS version, the Mac, the
application, what you typed, and what you saw (a screenshot helps).

## If input stops working

In order of escalation:

1. **Switch to another input source**: Control+Space, the 🌐 key, or the
   input menu in the menu bar.
2. **If one application is frozen**, quit it (Command+Option+Esc).
3. **End the input method**: in Terminal, `pkill -x tsubame`. macOS starts
   it again when it is needed.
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
   rm -f ~/Library/LaunchAgents/io.github.tattsun.tsubame.host.plist
   rm -rf ~/Library/Input\ Methods/tsubame.app
   pkill -x tsubame
   ```

6. **If you cannot type in Terminal at all**, run those commands from
   another machine over SSH (with Remote Login on), logged in as your own
   account. If `launchctl bootout` says it is not permitted there, run it
   with `sudo`. Then log out and in on the Mac.
7. **If logging in itself does not work** (nobody has seen this; it is the
   case to plan for): log in as another user of the Mac. tsubame is only
   in your account's Library, so other accounts do not load it. From
   there, an administrator can remove it:

   ```sh
   sudo rm -rf "/Users/<your account>/Library/Input Methods/tsubame.app"
   sudo rm -f "/Users/<your account>/Library/LaunchAgents/io.github.tattsun.tsubame.host.plist"
   ```

## Uninstall

`./uninstall.sh` in the `tsubame-macos` folder stops the engine host and
removes its launch agent, deletes `~/Library/Input Methods/tsubame.app`,
and ends the input method. Then remove tsubame's modes in *System Settings
→ Keyboard → Text Input → Input Sources* if they are still listed, and log
out and in.

Your own words and what tsubame has learned stay in `~/Library/Application
Support/tsubame`; delete that folder to remove them too. macOS also keeps
a folder for the input method's sandbox in `~/Library/Containers`;
tsubame keeps nothing in it.
