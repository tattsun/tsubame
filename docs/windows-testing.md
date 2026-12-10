# Trying tsubame on Windows

This is for someone who wants to try a CI build of the Windows frontend on a
real Windows 11 machine. Until somebody does, **no person has typed through
tsubame on Windows**: the build was made and tested by automation on a GitHub
runner (two edit controls in a test program), and the code was written by an
AI model that could not run Windows. Real applications are untested. Expect
problems and please report them.

## Before you start

**Use a virtual machine or a spare machine**, and take a snapshot (or create a
restore point) first. An input method is a DLL that Windows loads into every
program you type in. A bug in it can crash or freeze those programs, including
the Windows shell. tsubame is built to fail towards "keys pass through as if
tsubame were not there", but that has not been proven on real applications.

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
  & browser control), Windows will not load an unsigned DLL and tsubame will
  simply not work; registration may fail. Do not turn Smart App Control off on
  a machine you care about just for this: it cannot be turned back on without
  reinstalling Windows. Use a VM.
* **Antivirus.** An unsigned program nobody has seen before, which is loaded
  into other programs and reads the keyboard, is what antivirus heuristics
  look for. A warning from Microsoft Defender or another product is possible.
  tsubame makes no network connections and writes no files.
* **Applications that only load signed code.** Some programs refuse unsigned
  DLLs on their own. In those, tsubame will not appear or will not work.

## Install

1. Open the pull request or commit on GitHub → *Checks* → *Windows frontend* →
   *Summary* → *Artifacts* → download **tsubame-windows**. With the GitHub
   CLI: `gh run download <run id> -n tsubame-windows -D tsubame-windows`.
2. Unblock and extract the zip (see above).
3. Open **Windows PowerShell as administrator**, go to the extracted
   directory, and run:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\install.ps1
   ```

   It copies the files to `C:\Program Files\tsubame`, registers the text
   service for 64-bit and 32-bit programs, and makes the engine host
   (`tsubame-host.exe`, a background program without a window) start when you
   sign in. `-NoAutostart` skips the last part; the text service then starts
   the host when it is first needed.
4. Add the keyboard: *Settings → Time & language → Language & region →
   Japanese → ⋯ → Language options → Keyboards → Add a keyboard → tsubame*.
   If Japanese is not in your language list, add it first. (Running
   `install.ps1 -AddToLanguageList` does this step for the account that runs
   the script; only use it if that is the account you will test with.)
5. Sign out and in again, or at least restart the programs you want to test
   in. Programs that were already running may not see a new keyboard.
6. Select tsubame with **Win+Space**. It starts in Japanese input in every
   program, and nothing on screen shows the mode yet: if plain letters come
   out, press 半角/全角 (or Alt+\`) once.

## What to try

Keys in this milestone:

| Key | While typing | While converting |
|---|---|---|
| letters, digits, punctuation | romaji → kana | commits the conversion and starts typing again (digits 1–9 pick a candidate when the list is open) |
| Space, 変換 | convert | next candidate; the second press opens the list |
| Enter | commit as kana | commit |
| Esc | discard | back to kana |
| Backspace | delete one | back to kana |
| ↑ ↓, PageUp, PageDown | | move in the candidate list |
| ← →, Home, End | | move between segments |
| F6, F7, 無変換 | hiragana, katakana | hiragana, katakana |
| 半角/全角, or Alt+\` | switch between Japanese and direct input | |

There is no mode indicator in the taskbar yet: you find out which mode you
are in by typing.

Please try, and note what happens in each:

1. **Notepad**: `nihongo` Space Enter → 日本語. A long sentence. Esc and
   Backspace in the middle. Moving between segments with ← →.
2. **A browser** (Edge, Chrome, Firefox): a text field on a page, the address
   bar, a rich editor (webmail, a document editor).
3. **Windows Terminal** and the classic console window (`conhost`).
4. **A password field** (a web login form, the Windows credential prompt):
   typing must go in as plain letters, with no composition.
5. **A private/InPrivate browser window**: should work normally.
6. **An elevated program** (an administrator PowerShell, Registry Editor's
   Find box). The first key may go in unconverted while a separate host for
   elevated programs starts.
7. **Office**, an Electron application (VS Code, Slack), a chat program.
8. **The candidate window**: is it next to the text? On a second monitor
   with a different scaling? In a program that is not DPI-aware (it will look
   blurry there; is it in the right place)?
9. **A game or a full-screen program**: can you still type? (The candidate
   window may not show; that is a known gap.)
10. **The Start menu's search box and a Store app**: these are sandboxed, and
    tsubame is not offered there in this milestone. What does Windows do
    instead: fall back to its own Japanese input, or something worse?
11. **Killing the host**: with a composition on screen, end
    `tsubame-host.exe` in Task Manager and keep typing. Nothing should freeze;
    what you typed should not be lost; conversion should come back within a
    few seconds.
12. **Switching away** with Win+Space in the middle of a composition, clicking
    elsewhere in the middle of a composition, Alt+Tab while the candidate
    window is open.
13. Sign out and in: is `tsubame-host.exe` running (Task Manager → Details)?

## Diagnostics

tsubame keeps no log of what is typed, and neither of the following can
contain any: they are states, counts and timings.

* `powershell -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\diagnose.ps1"`
  prints the state of the installation: Windows version, the installed files
  and their hashes, registration, your keyboard list, whether the host runs
  and what it answers. No elevation needed. Read the output before posting
  it: it contains the language tags of your language list.
* Debug output from inside applications: in an elevated PowerShell run
  `diagnose.ps1 -Trace On`, restart the program you are looking at, and watch
  with a debug-output viewer such as Sysinternals DebugView (Capture → Capture
  Win32). The lines start with `tsubame:` and consist of a fixed message and a
  number (an error code, usually). `-Trace Off` switches it off again.
* `C:\Program Files\tsubame\tools\tsubame-tsf-probe.exe run` repeats the test
  that CI runs, on your machine: it opens a small window, types into it by
  itself for about a minute (do not touch the keyboard meanwhile), and prints
  what worked. Its output is safe to post.

When reporting a problem, the most useful things are: the application and its
version, what you pressed, what you expected, what happened, and the output of
`diagnose.ps1`.

## If input stops working

In order of escalation:

1. **Switch to another input method: Win+Space.** (Also Alt+Shift or
   Ctrl+Shift if those are configured.) The other input method takes over at
   once, in every program.
2. **If one program is frozen**, end it in Task Manager (Ctrl+Shift+Esc).
   Ending `tsubame-host.exe` there is also safe at any time: the text service
   then lets keys through unconverted, and starts a new host later.
3. **Uninstall.** In an elevated PowerShell:

   ```powershell
   powershell -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\uninstall.ps1"
   ```

   If you cannot type into PowerShell: switch input methods first (step 1), or
   start it from Task Manager → *Run new task*, ticking *Create this task
   with administrative privileges*; the command can be pasted.
4. **If the shell itself is unusable after signing in** (nobody has seen
   this; it is the case to plan for): sign in with a different account. An
   account that has not added tsubame to its keyboards does not load it. From
   there, run `uninstall.ps1` elevated.
5. **If there is no other account, or signing in fails**: start the Windows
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
6. A VM snapshot or a restore point taken before installing undoes
   everything.

## Uninstall

`uninstall.ps1` (step 3 above) unregisters the text service, removes the
sign-in entry, stops the host, removes tsubame from the keyboards of the
account that runs it, and deletes `C:\Program Files\tsubame`. Programs that
are running keep the DLL loaded until they are restarted; files they hold are
deleted at the next restart of Windows. Other accounts that had added the
keyboard keep a dead entry in their keyboard list, which Windows ignores; it
can be removed in Settings. If `-AddToLanguageList` had to add Japanese as a
language, the language stays, with Microsoft's input method.
