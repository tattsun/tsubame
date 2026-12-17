# The user's data: user dictionary, learning, input history and settings

tsubame keeps three things for a user, all of them made from the user's
typing:

* the words they added themselves: the *user dictionary*;
* what their commits have taught the converter: the *learning data*
  ([learning.md](learning.md));
* the phrases they committed, offered back as they type them again: the
  *input history* ([suggestions.md](suggestions.md)).

Next to them it keeps the user's *settings* ([Settings](#settings)), which
are not their typing. This document says where all of this is, who can
read it, how to delete it, and what happens when a file is damaged.

In short:

* The data never leaves the machine. The engine, the engine host, the
  text service and the settings program have no network code. The one
  program that connects is the updater, which asks this project's GitHub
  Releases for a newer version and sends nothing of this data
  ([updater.md](updater.md#what-it-contacts-and-what-it-sends)). The
  installer excludes tsubame's programs from Windows' crash reports
  ([Crash reports](#crash-reports); those of the applications typed in are
  the applications' own).
* It is in one directory that only the user can read, kept by the engine
  host (`tsubame-host`) and by nothing else.
* Nothing typed or learned is ever written to a log.
* Learning can be switched off, and cleared, at any time. The input
  history follows the same switch and is cleared with it.
* In a secure-input context (a password field) nothing is learned and
  nothing is stored. Nothing is suggested there either.

## Where it is

| System | Directory |
| --- | --- |
| macOS | `~/Library/Application Support/tsubame` |
| Linux | `$XDG_DATA_HOME/tsubame`, or `~/.local/share/tsubame` if that variable is not set |
| Windows | `%LOCALAPPDATA%\tsubame` |

`tsubame-host serve --user-data-dir <DIR>` uses another directory, and
`--no-user-data` none: the host then converts with the system dictionary
alone and reads and writes no other file. Two cases keep no user data
without being asked:

* a host started with `--instance` (a test or development host), unless it
  is given a directory: it must not touch the real one by accident;
* an elevated host on Windows (the one that serves applications running as
  administrator), unless it is given a directory: what is typed into those
  is not mixed into the user's everyday data, and that data is not handed
  to them.

The directory holds:

| File | Contents |
| --- | --- |
| `user-dictionary.tsv` | The user dictionary, as text (format below). |
| `learning.tsv` | The learning data, as text: one line per reading and spelling with a weight and how often the user chose it, and for a learned word its word class (as ids of the dictionary's classes, [learning.md](learning.md)). **It shows which words the user has corrected**, though not what they wrote with them. |
| `learning.off` | Empty. Present while learning is switched off. |
| `input-history.tsv` | The input history, as text: one line per reading and text with a weight, ending in a checksum. **This is what the user wrote**: whole commits and their phrases, up to 10,000 pairs. Never dates, calculated answers, addresses, or numbers of more than eight digits ([suggestions.md](suggestions.md#the-input-history)). Not there while it is empty. |
| `settings.tsv` | The settings that are a choice or a line (live conversion's among them), one `name<TAB>value` line each, for those the user changed ([Settings](#settings)). Nothing typed. |
| `keys.tsv` | The user's own key table, if they have one ([Settings](#settings)). |
| `romaji.tsv` | The user's own romaji table, if they have one ([Settings](#settings)). |
| `learning.tsv.damaged`, `user-dictionary.tsv.damaged`, `user-dictionary.tsv.before-repair`, `input-history.tsv.damaged` | A file that could not be used, set aside (see [Damaged files](#damaged-files)). They are the user's data too; delete them when they are no longer wanted. Clearing learning deletes `learning.tsv.damaged` and `input-history.tsv.damaged`, clearing the history `input-history.tsv.damaged`: they hold what was typed. |

There is no cache and no copy anywhere else. The only record of sentences
is the input history, which is limited in size and can be cleared.

## Who can read it

The host checks the directory every time it starts, the same way the IPC
code checks its socket directory ([ipc-security.md](ipc-security.md)):

* **macOS and Linux.** The directory must be a real directory (a symbolic
  link in its place is refused) owned by the user. It is created with mode
  `0700`; one found with wider permissions is narrowed to that before use.
  Files are created with mode `0600`. A file that is a symbolic link, is
  not a regular file, or belongs to someone else is not read, and a file
  found readable by others is narrowed.
* **Windows.** The directory must be owned by the user (or by the
  Administrators group, which is what Windows records for anything an
  elevated process of the user creates) and is given a *protected*
  access-control list with one entry: full control for the user, inherited
  by the files in it. Protected means nothing is inherited from the folder
  above, so a permissive parent does not open it. It also gets a medium
  integrity label that forbids reading and writing from below, inherited
  by the files: a low-integrity process (a browser's sandbox, say) runs as
  the user, and without the label could read the files although the host
  refuses to tell it anything. A directory made by an earlier version is
  labelled the next time the host opens it.

If a check fails the host says so in its log (a fixed phrase naming the
reason) and runs **without** user data rather than with data somebody
else may have written; conversions with the system dictionary are
unaffected.

What this does not protect against: the administrator (root) of the
machine, other programs running as the same user, backups, and anyone with
the disk in their hands if it is not encrypted. The files are not
encrypted by tsubame.

## Switching learning off, and deleting

With the host running:

```sh
tsubame learning status   # on or off, and how much is remembered
tsubame learning off      # learn nothing and apply nothing learned; keeps the data
tsubame learning on
tsubame learning clear    # forget everything that was learned, in memory and on disk
```

Off survives a restart (that is what `learning.off` is for). Frontends use
the same switches through the protocol (`SET_LEARNING`, `CLEAR_LEARNING`).

**The input history follows the learning switch.** While learning is off:

* nothing is added to the history;
* nothing from the history or the user dictionary is suggested;
* the system dictionary still suggests.

`tsubame learning clear` also clears the history, and says how many
entries went. Clearing also deletes the set-aside copies of a damaged
learning or history file ([Damaged files](#damaged-files)), which hold
what was typed as much as the files did; clearing the history alone
deletes the history's. To clear the history alone, or remove one entry:

```sh
tsubame suggest clear                    # forget the whole input history
tsubame suggest forget きょうと 京都     # one entry, as Ctrl+Delete on it in the list
tsubame suggest off                      # show no suggestions; the history is kept
```

To delete everything, stop the host and delete the directory. To delete
only what was learned, `tsubame learning clear`, or stop the host and
delete `learning.tsv` and `input-history.tsv` (and their `.damaged`
copies, if there are any). The host does not need any
of the files to exist.

If the user deletes or retypes what they have just committed, the frontend
tells the host (`UNDO_COMMIT`) and what that commit taught is taken back.

## Seeing what was learned

On Windows the settings program has a page for this, 「覚えたこと」, next
to 「辞書と学習」 (which keeps the counts and the buttons that clear
everything). The page shows how many pairs each list holds and nothing of
what they are. The lists themselves open only when the user presses one
of its three buttons, each in a window of its own, and are read from the
host each time; the settings program keeps no copy:

* 「変換で覚えたこと」: the spellings the user chose in a conversion,
  marked 「よく使う」, and those they passed over for another, marked
  「使わない」. Only a commit that differs from what was on screen adds to
  it: one of exactly what was shown, an Enter on live conversion
  included, adds nothing (since TSU-94, [learning.md](learning.md#the-model)).
  Such a commit also takes off the list a row that said the opposite (the
  spelling just chosen marked 「使わない」, or the one replaced 「よく使う」),
  before it adds its own. A commit of what the language model wrote
  takes off such rows too, where it differs from the dictionary's first
  choice, unless the user chose the row twice or more, it holds
  against the model, or the word is one they registered (since TSU-94,
  [learning.md](learning.md#the-model));
* 「覚えた言葉」: the words learned from commits that are in no
  dictionary;
* 「入力履歴」: the input history.

Each is in the order of the last used first, and a search box narrows it
by reading or by spelling. No date is shown, because none is kept. Rows
selected and deleted (after a confirmation: there is no undo) are
forgotten at once, in memory and, at the next save a moment later, on
disk. Deleting one spelling leaves the other lessons of its reading; with
all of them deleted, the reading converts as before it was learned.
Deleting a word of the input history is `tsubame suggest forget`. The
set-aside copy of a damaged file is not touched: clearing deletes it
([Damaged files](#damaged-files)).

The page also says where the directory is, with a button that opens it,
and one line for each file in it. A second page, 「安全のしくみ」, says
in plain words what this document and [ipc-security.md](ipc-security.md)
say: that the language model runs with no network, no writing to files
and no starting of programs (shown only while the host reports it so),
that the only communication is the update check (with when it last ran
and whether it runs by itself), that nothing is learned in a password
field or in private mode (and whether private mode is on now), and that
sandboxed applications teach nothing on Windows ([Sandboxed
applications](#sandboxed-applications)).

Only the ordinary endpoint lists what was learned, to a process of the
user that could read the files anyway; the sandboxed endpoint refuses
([ipc-protocol.md](ipc-protocol.md), version 9).

## Live conversion

Whether text converts while it is typed, and how
([live-conversion.md](live-conversion.md)), is five of the user's
[settings](#settings) (`live`, `live.preset`, `live.policy`,
`live.enter`, `live.unsure`), kept by the host for every application. `tsubame live` is a
shorter way to change them, and says what the host does with them:

```sh
tsubame live status             # on or off (and whether that is the default), the policy, and what the host measured
tsubame live off                # on by default
tsubame live preset calm        # steady (the default), eager, calm; or held, raw
tsubame live enter shown        # what Enter does while part of the text is still kana: twice (the default), shown, convert
tsubame live policy calm,pause=500   # a preset with settings changed
tsubame live on
```

`tsubame settings set live off` and the others do the same. A change applies
from the next composition.

Live conversion is on unless the user switches it off: for a new
installation and for a user who never chose. Until TSU-51 it was off by
default, and the host keeps no value that equals the default, so a user who
switched it off with an earlier build left nothing in `settings.tsv` and
cannot be told apart from one who never chose: after updating they have it
on, once, until they switch it off again. An off is now a value of its own,
written as `live<TAB>off`, and every later version reads it. A host that
keeps no user data (the one that serves elevated programs on Windows) has
it off, since it cannot read what the user chose.

Enter's default (`live.enter`) is `twice` since TSU-60, `shown` before: the
first Enter converts what is still kana and shows it, the second commits;
with nothing left in kana, one Enter commits. A choice of `convert` or
`twice` made before stays, since it is in `settings.tsv`; a choice of
`shown` made while it was the default left nothing there, so such a user
has `twice` after updating and chooses `shown` once more (no release had
been made then). What the host measures to adapt the policy (how
long the model takes to answer, the gaps between keys) is kept in memory
only and is lost when the host stops; it contains no text.

The marks under the phrases the language model was unsure of
([live-conversion.md](live-conversion.md#unsure-phrases); TSU-77) are on
unless the user switches them off (`tsubame settings set live.unsure off`,
or the settings window). Where they are and what the model would have
written there is computed in memory for the display of the composition and
sent only to the frontend over the local pipe; it is never stored or
logged, and nothing about it is in any file. Choosing the model's
alternative is an ordinary commit, learned as any other.

The same holds for the blue line under the phrases the model changed and
the ✦ beside its candidate ([live-conversion.md](live-conversion.md#changed-phrases);
TSU-86), which have no setting: where they are is worked out in memory for
the display, sent only to the frontend, and never stored or logged. The
text service counts how often it drew them, nothing more.

## Secure input

A frontend that knows the user is in a place whose text must not be kept (a
password field; the operating system's secure input mode; a private browser
window, if the frontend can tell) switches *secure input* on for its
connection (`CONFIGURE` setting 3 in [the protocol](ipc-protocol.md)). While
it is on:

* commits on that connection teach nothing and cannot be taken back,
  because there is nothing to take back;
* the committed text is not kept as context for the next conversion;
* nothing is added to the input history, and nothing is suggested, not
  even from the system dictionary: the list would show over a password
  field, and older history must not appear in a private window;
* nothing typed on that connection is written anywhere.

Conversion still works, with the user dictionary and what was learned
before. The setting belongs to one connection: the user's other
applications are not affected.

The Windows frontend switches it on in fields that declare the private
input scope (a private browser window); in password fields it composes
nothing at all and sends the host nothing
([windows-frontend.md](windows-frontend.md#password-and-private-fields)).
The macOS input method, work in progress, switches it on when it becomes
active in an application while macOS has secure input on (a password field
has the keyboard, or an application such as Terminal has turned on secure
keyboard entry) ([macos-frontend.md](macos-frontend.md#the-input-method)).

**Reconversion** (version 4) works in secure input too: the selected text
is read back and converted, nothing is learned from it whatever the user
does, and the text before the selection is not used as context.

## Reconversion

Reconverting text ([reconversion.md](reconversion.md)) sends the host text
that is already in the user's document: the selection and up to 64
characters around it, within the line. That text is treated like typed
text, and more strictly:

* it is not logged, and not written to disk by itself;
* the host holds the original text only while the reconversion lasts, to
  tell what the user changed;
* committing it unchanged teaches nothing, and cancelling it teaches
  nothing;
* where the user changed it, only the changed stretches teach, as a
  correction would ([learning.md](learning.md#the-model));
* the input history records nothing of it either, unless the user changed
  it, and then only the phrases they changed
  ([suggestions.md](suggestions.md#the-input-history)).

## Private mode

When the user, rather than the field, decides that nothing should be kept
(typing something they would rather not have learned, lending the
computer), they switch *private mode* on: in the settings window
(「プライベート モード」), or with `tsubame settings set private on`
(`off`; `tsubame settings get private` says which). It is one of the
user's [settings](#settings), `private`, for the whole host, and the one
that is not saved: it is never written to `settings.tsv`, and a line for
it there is ignored. While it is on, every
connection is served as if it had secure input on: nothing is learned,
no context is kept, nothing typed reaches the disk, and the neural lane
is not asked (live conversion goes on, from the dictionary alone). No
suggestions are shown and nothing is recorded in the input history
([suggestions.md](suggestions.md#what-tsubame-does)); the history kept
before is offered again once private mode is off. Conversions still use
the user dictionary and what was learned before, and the user dictionary
can still be edited.

It is kept in the host's memory only and is off when the host starts: a
restart of the host, or signing out, ends it. That is deliberate (a switch
that survives forgotten would quietly stop learning for good) and it is a
weakness too: the host can be restarted behind the user's back (it is
restarted when it fails), and then private mode is off without the user
having said so. The settings window shows the state the host reports
whenever it is opened.

## Sandboxed applications

On Windows, applications in a sandbox (Store applications, the Start
menu's search box, Settings, low-integrity processes) reach the user's host
through an endpoint of their own. They get conversions with the user
dictionary and what was learned, and nothing else: they cannot list,
add or remove words, read how much was learned, switch learning off or
clear it, and their commits teach nothing ([learning.md](learning.md)).
They are shown no suggestions, cannot read or change the input history,
and nothing committed there is recorded in it
([suggestions.md](suggestions.md#sandboxed-applications)).
Of the settings they read the key table's and the input method; there is no live conversion
in them, whatever `live` says, and the text converts on Space.
Details are in [ipc-security.md](ipc-security.md#sandboxed-processes).

On macOS, applications in App Sandbox (Safari, Mail, Notes, TextEdit,
applications from the App Store) are treated like any other: what is
committed there is learned and recorded in the input history, and they
get suggestions. There the host is reached only by tsubame's input
method, which runs in a process of its own and not inside the
application. Why this differs from Windows, and the CI test it rests on,
is in [macos-frontend.md](macos-frontend.md#applications-in-app-sandbox).

## Never logged

The host's log is a list of events, and the type that carries an event has
no field that can hold text: it records that the user data was loaded, how
many entries and learned pairs there are, that a file was damaged, that a
save failed and why (a fixed phrase). Not a word, a reading or a path.
Debug output of the types that hold text prints sizes only. A test types
through the real host process, adds a dictionary entry, and searches its
whole log for any of it.

## Crash reports

tsubame sends nothing, but Windows can: when a program crashes, Windows
Error Reporting may send a report to Microsoft, and a report can carry
part or all of the crashed program's memory. In tsubame's programs that
memory can hold the text being typed and the user's words. The installer
therefore excludes, for all users, the programs that hold them: the engine
host, the inference process, the settings program and the command-line
tool ([installer.md](installer.md#no-crash-reports-of-tsubames-programs),
owner's decision on O5 of the
[security review](security-review-2026-12-12.md)). Uninstalling removes
these exclusions and no others. An installation by `install.ps1`, the
development path, does not make them.

What no input method can cover: the text service runs inside every
application the user types in, so the text being composed is in that
application's memory too, as is the text the application shows. When such
an application crashes, the report is the application's own: whether it is
sent, and with what, is decided by Windows' diagnostic data settings, the
machine's policies and the application (browsers, for instance, have
crash reporters of their own), not by tsubame. Excluding other vendors'
programs is not an input method's to do.

Checked in CI: the exclusions are written as Windows' own
`WerAddExcludedApplication` writes them, and removed on uninstallation.
Not checked: that Windows then sends nothing when one of these programs
crashes, since CI crashes no program.

## Saving

Keystrokes and commits change the data in memory only. A thread of its own
looks every two seconds for changes and writes the file that changed:

* to a temporary file in the same directory, flushed to disk, then renamed
  over the old file. A crash, a kill or a full disk leaves the old file or
  the new one, never half of one. A temporary file a killed host left
  behind (`.learning.tsv.<number>.tmp` and the like) holds the same kind
  of data as the file it was for; the host deletes such files when it
  opens the directory and after each write, once they are a minute old;
* never on the thread that answers a keystroke, so a slow disk cannot delay
  typing;
* the files are read whole into memory and never memory-mapped: Windows
  cannot replace a file that is mapped, and these files are small.

A host that is killed loses at most the last two seconds of learning.
(Clearing, and the learning switch, are written without waiting for the
two seconds.)

## Damaged files

None of the files can stop the host or change how it converts with the
system dictionary.

* `learning.tsv` ends in a line with a count and a checksum. A file that is
  cut short, altered or not a learning file is moved aside to
  `learning.tsv.damaged` and learning starts empty. Nothing is half-used.
  A file that keeps the class of a learned word is version 2 of the
  format. A build from before classes were kept does not read it and sets
  it aside the same way, so going back to such a build loses what was
  learned (the set-aside file still has it, until learning is cleared).
  A file with nothing to keep a
  class for stays version 1. Since TSU-94 a file also counts, for each
  pair, how often the user chose it ([learning.md](learning.md#how-sure-a-lesson-is)):
  that is version 3, which builds from before set aside in the same way.
  A file of version 1 or 2 is read as it is, each of its pairs counted as
  never chosen (as a plain commit's), and stays in its version until
  something learned after it needs the count.
* `input-history.tsv` is handled the same way: it is moved aside to
  `input-history.tsv.damaged` and the history starts empty.
* `user-dictionary.tsv` is read line by line, and lines that are not an
  entry are skipped, so that a hand-edited file loses only its bad lines.
  Before the host writes the file again without them, it keeps the original
  as `user-dictionary.tsv.before-repair`. A file that is not text at all is
  moved aside to `user-dictionary.tsv.damaged`.

The learning and dictionary cases are tested with truncated files and
with garbage, through the running host. The history is tested two ways:

* through the running host, with a file that has no checksum, and with a
  settings file that has a bad line;
* in the core's tests, cut at every byte and with every byte altered.

## Settings

The settings are kept by the host with the rest of the user's data, read
by the text service over the protocol (`GET_SETTING`, version 5 of
[the protocol](ipc-protocol.md)) and changed with the command-line tool or,
on Windows, in the settings window: all of them but `live.policy`, the
tables read from and written to files (the settings window's ローマ字テーブル
and 自分のキー設定 windows describe a file before it is used, as `--dry-run`
does below).

| Name | Values | Default | What it does |
| --- | --- | --- | --- |
| `keys.preset` | `ms-ime`, `atok`, `kotoeri`, `none` | `kotoeri` on macOS, `ms-ime` elsewhere | The key table that ships with tsubame and that the user's own lines are laid over: Microsoft IME's keys, ATOK's, Kotoeri's (macOS), or none at all ([windows-frontend.md](windows-frontend.md#key-tables)). |
| `keys.table` | a key table: text in the format Google Japanese Input exports its keymap in, at most 32 KB and 1024 lines | empty | The user's own bindings. Each line replaces the preset's binding of the same key at the same stage, or adds one; the command `None` removes one. `Hiragana`, `Katakana` and `Eisu` are keys without modifiers: `Ctrl Hiragana` means `Hiragana` ([why](windows-frontend.md#key-tables)). Kept in `keys.tsv`. |
| `input.method` | `romaji`, `kana` | `romaji` | How keys type kana: spelled in romaji, or the kana printed on the keys of a Japanese keyboard ([kana input](windows-frontend.md#kana-input)). Alt+ImeOn (the あ key of newer keyboards) switches it in the Microsoft IME and ATOK presets, and the text service writes the new value here (not from a sandboxed application, which may read it but change no setting). |
| `romaji.table` | a romaji table: text in the format Google Japanese Input's romaji table editor exports, at most 48 KB (49,152 bytes) and 10,000 rules | empty: the built-in table | The table romaji is typed with, in the place of the built-in one ([below](#the-romaji-table)). Kept in `romaji.tsv`. |
| `private` | `off`, `on` | `off` | Private mode: while it is on, nothing typed in any application is learned or kept, as in a password field ([Private mode](#private-mode)). Kept in the host's memory only, never in a file: back to `off` whenever the host starts. |
| `suggest.show` | `on`, `off` | `on` | Whether suggestions are shown under what is typed ([suggestions.md](suggestions.md#settings)). `tsubame suggest on` and `off` change it too. |
| `suggest.count` | `1` to `9` | `5` | How many suggestions are shown at most. |
| `suggest.min-chars` | `1` to `9` | `1` | How many kana are typed before suggestions appear. |
| `suggest.history` | `on`, `off` | `on` | Suggest what the user typed before, and their own words. Off, the input history is still kept (`tsubame suggest clear` forgets it). |
| `suggest.dictionary` | `on`, `off` | `on` | Suggest words of the system dictionary. |
| `live` | `off`, `on` | `on` (`off` in a host that keeps no user data) | Live conversion ([Live conversion](#live-conversion)): the text converts while it is typed. Off, it converts on Space as before. |
| `live.preset` | `steady`, `eager`, `calm`, `held`, `raw` | `steady` | How live conversion shows what it converts: the display policy, by name ([live-conversion.md](live-conversion.md#settings-and-presets)). |
| `live.policy` | one line of printable ASCII, at most 512 bytes | empty | A display policy in full, a preset with settings changed (`calm,pause=500`); used instead of `live.preset` while it is set. The host refuses one that does not parse. |
| `live.enter` | `twice`, `shown`, `convert` | `twice` (`shown` before TSU-60) | Enter while part of a live conversion is still kana: convert it and show it, and commit on a second Enter (with nothing left in kana, the first commits); commit what is shown; convert what is left and commit. |
| `live.unsure` | `off`, `on` | `on` | Marks under the phrases of a live conversion that the language model was unsure of, for frontends of protocol 10 ([Live conversion](#live-conversion)). |

```sh
tsubame settings                      # every setting, its value and what it takes
tsubame settings set keys.preset atok
tsubame settings reset keys.preset
tsubame settings set input.method kana
tsubame keys show                     # the key table in use, preset and the user's lines together
tsubame keys import keymap.txt        # a keymap exported from Google Japanese Input, over the preset
tsubame keys import keymap.txt --complete   # ... that says everything: over no preset
tsubame keys import keymap.txt --dry-run    # only report what the file does
tsubame keys export                   # the user's own lines
tsubame keys reset                    # back to Microsoft IME's keys
tsubame romaji show                   # which romaji table is in use
tsubame romaji import romaji.txt      # a table exported from Google Japanese Input
tsubame romaji import romaji.txt --dry-run  # only report what the file does
tsubame romaji export                 # the table in use (the built-in one if the user has none)
tsubame romaji reset                  # back to the built-in table
```

`keys import` (and the settings window, in Japanese) lists the lines it leaves out and why (a command tsubame does
not have, such as `ConvertWithoutHistory`; a stage it does not have,
`ZeroQuerySuggestion`), and warns when the result has no key that switches Japanese
input on or none that commits. A change reaches an application that is
being typed in within about a second (the text service asks the host after
a key is released, at most once a second), and one that is not when it
next gets the focus.

### The romaji table

The `romaji.table` setting is a whole table, as in Google Japanese Input,
whose romaji table editor exports and imports the same format: one rule per
line, `input<TAB>output[<TAB>next input]`, UTF-8 (or UTF-16 with a byte
order mark, which `tsubame romaji import` and the settings window turn into
UTF-8), no header and no comments. `ka<TAB>か` is a rule; `kk<TAB>っ<TAB>k`
types っ and puts `k` back to be typed again. `tsubame romaji export` prints
the table in use in the same format, the built-in one if the user has none,
to start from; the settings window's 書き出し writes the same to a file.

As Google Japanese Input does (its source,
`gui/config_dialog/roman_table_editor.cc`), an empty line, a line without
a tab, a field after the third, and a rule with no input or with neither an
output nor a next input are left out, and an empty table is refused; `import`
says how many lines it left out. A line that starts with `#` is a rule for
the `#` key, not a comment (a comment without a tab is left out anyway).
Unlike there, a table is refused, with the line and the reason, if a rule's
input is longer than 16 characters, its output longer than 64, or its next
input not shorter than its input (a key could go round for ever); or if it
has more than 10,000 rules (Google's limit too) or more than 48 KB.

Symbol keys are written as they are pressed (`;`, `t'i`, as in Google
Japanese Input's tables), and they work: the text service sends most symbol
keys in their full-width forms (`；`, `’`), and the host reads the table
through the same rule. A rule whose input has a capital letter is never
used, because a capital starts a Latin word in tsubame before the table is
asked; `import` warns about such rules. (Google Japanese Input gives up its
own Shift switching for a table with capitals.) Kana typed with kana input
pass through the table unless it has rules for kana, and the sound marks
join the kana before them whatever it says. A run of one key that the
table doubles (`kk<TAB>っ<TAB>k`) and that no kana follows is letters, as
with the built-in table (`www` is laughter, `ｗｗｗ`, not `っっw`); a key the table
does not double that way is left to its rules
([romaji.md](romaji.md#a-users-own-table)).

A program takes a new table at the next word typed in it: the host gives
each connection the new table at its next key with nothing composed, never
in the middle of a word. The host refuses a table it could not type with
when it is set, and reads `romaji.tsv` with the same rules when it loads
the user's data: one that cannot be used (edited by hand, say) leaves the
built-in table in use, and the host's log names the file, not what is in
it. The elevated host has the built-in table.

### Checking

The values are checked where they arrive (the host refuses a value the
setting does not take, a table that is too long, and control characters)
and again where they are used: the text service reads a key table with
bounds of its own, and a line it cannot use is skipped, never the table.
The table is untrusted input to the text service, which runs inside every
application; nothing in it can make a key press slower or fail.

The files can be edited with the host stopped. A line of `settings.tsv`
that is not a setting with a value it takes is skipped, and a `keys.tsv` or
`romaji.tsv` that is too long, not UTF-8 or has control characters in it
is not used:
the setting has its default, and the host's log says which file (not what
is in it). A `live.policy` written there that does not parse is kept but
not used: live conversion runs `live.preset`. Changes are written by the same thread, at the same moments, as
the rest of the user's data ([Saving](#saving)).

A host that keeps no user data (the elevated one on Windows, a host started
with `--no-user-data`) has every setting at its default, except live
conversion, which is off there, and refuses to change them: elevated
applications get Microsoft IME's keys, the default suggestion settings and
no live conversion whatever the user chose.

## The user dictionary

### Format

Tab-separated text, UTF-8, one entry per line, the format that Google
Japanese Input and Mozc export and import:

```text
reading <TAB> word <TAB> part of speech <TAB> comment
```

Lines starting with `#` (and with `!`, as Microsoft's exports use) and
empty lines are skipped. The part of speech and the comment may be missing.
Readings in katakana are folded to hiragana. A file in UTF-16 with a byte
order mark is read too. Limits: 300 bytes for a reading, a word or a
comment (Mozc's limit), 100,000 entries, 1,024 words under one reading,
and 1,000,000 characters of readings over all entries (a word under a
reading counts its reading once more), so that a file cannot make the
in-memory index grow without bound; an entry beyond them is refused as a
full dictionary is (`DictionaryFull`, and a message that names the
limits). An import (the dictionary tool's, `tsubame userdict import`, or
the benchmarks' loader) counts such an entry and goes on with the next,
so a file with more words under one reading than it may hold, an
emoticon collection under かお say, still brings in every word under
the others; at the end it says how many were left out at the limits,
beside how many were added and already there. When the whole dictionary
is full, each entry left is counted the same way. A reading may not start
with `#` or `!` (half-width): the line would read back as a comment and
the entry would be lost, so the host refuses such an entry
(`InvalidSetting`).
Typing never produces such a reading; Japanese input gives `＃` and `！`.

### Bringing a dictionary over

First write the old input method's dictionary to a text file:

* **Microsoft IME**: in its user dictionary tool (IME settings → 学習と辞書
  → ユーザー辞書ツールを開く), ツール → 一覧の出力. It writes UTF-16 when
  the dialog's "Unicode" box is ticked and Shift_JIS otherwise; both are
  read.
* **Google Japanese Input**: in its Dictionary Tool, 管理 → 選択した辞書を
  エクスポート.

Then, with the host running:

```sh
tsubame userdict import exported.txt --dry-run   # what is in the file, nothing changed
tsubame userdict import exported.txt
tsubame userdict list > backup.txt               # the same format, to take back
tsubame userdict add つばめ 燕 --pos 名詞
tsubame userdict remove つばめ 燕
```

`import` reports the encoding and the program the file came from, how
many entries were added and how many were already there, the numbers of
the lines it could not read, and what it did with parts of speech that
need saying (below). Importing the same file twice changes nothing.

How a file is read (`tsubame_core::user::import`, shared by the
command-line tool and the dictionary tool):

* **Encoding**: a byte order mark decides between UTF-8, UTF-16LE and
  UTF-16BE; a file with zero bytes and no mark is UTF-16 in the byte order
  the zeros point to; a file that starts with Microsoft IME's header
  (`!Microsoft IME`) is tried as Shift_JIS first; anything else as UTF-8,
  then Shift_JIS. Shift_JIS means Windows' code page 932, decoded from a
  table (`scripts/gen-cp932-table.py`) that a test on the Windows runner
  compares with Windows' own conversion for every two-byte sequence. Each
  decoder is strict: a file that is none of these is refused as "not
  text", never read as garbage.
* **Format**: Microsoft IME's export is recognised by its first line, and
  its `!` lines are skipped. ATOK's and Kotoeri's formats are recognised
  and refused with their names; reading them is not built.
* **Bounds**: at most 64 MB is read; at most 100,000 entries are kept
  (the rest are counted, as no user dictionary can hold them), and the
  numbers of the first 1,000 bad lines. Nothing in a file can make the
  tool panic or allocate beyond that; a fuzz target (`fuzz/`,
  `import_file`) checks it.

**What is not known.** That Microsoft IME writes what is described above
comes from secondary sources (a technical press article and a personal
blog, cited in [parity.md](parity.md)) and from the importer in Mozc's
source. Nobody working on tsubame has seen a real export: the tests use
files made to match that description.

Words are used from the next keystroke on, in every application, without a
restart.

### Parts of speech

Each name is mapped to a word class of the Mozc dictionary data tsubame
converts with, which decides how the word connects to its neighbours. The
classes are found by name when the dictionary is compiled
(`MOZC_POS_CLASSES` in `crates/tsubame-core/src/dict/source.rs`) and
recorded in it, so they follow the data and are not numbers written into
the code.

Microsoft IME names some parts of speech differently. Those names are
given Google Japanese Input's name at import (the import lists each
renaming and how many entries it concerns), and the entry is stored under
the new name; the list is Microsoft IME's section of Mozc's
`third_party_pos_map.def` (`msime_pos` in
`crates/tsubame-core/src/user/import.rs`), except for two verb types that
Mozc folds into their rows and tsubame keeps (below). The common ones:

| Microsoft IME | Stored as |
| --- | --- |
| `さ変名詞`, `ざ変名詞` | `名詞サ変` |
| `形容動詞`, `形動名詞`, `さ変形動名詞` | `名詞形動` |
| `地名その他` and the place classes (`国`, `県`, `市`, `駅`, …) | `地名` |
| `か行五段` … `ら行五段`, `あわ行五段` | `動詞カ行五段` … `動詞ラ行五段`, `動詞ワ行五段` |
| `か行促音便` (`行く`), `あわ行う音便` (`問う`) | `動詞カ行促音便`, `動詞ワ行ウ音便` (Mozc: `動詞カ行五段`, `動詞ワ行五段`) |
| `ハ行四段` | `動詞ハ行四段` |
| `一段動詞` | `動詞一段` |
| `接尾語`; `姓名接尾語`, `地名接尾語` | `接尾一般`; `接尾人名`, `接尾地名` |
| `姓名接頭語`, `地名接頭語` | `接頭語` |
| `慣用句` | `独立語` |
| `副詞的名詞`, `その他自立語`, `代名詞` | `名詞` |

Names that are the same in both (`名詞`, `人名`, `姓`, `名`, `地名`,
`固有名詞`, `顔文字`, `短縮よみ`, `記号`, `形容詞`, `副詞`, …) are kept.
Microsoft IME's `短縮よみ` converts only when its reading is typed on its
own; in tsubame it is an ordinary noun, as in Google Japanese Input.

| Name in the export | What tsubame does |
| --- | --- |
| `名詞`, `短縮よみ`, or no name | Noun (`名詞,一般`) |
| `品詞なし`, `名詞サ変` | Noun that takes する (`名詞,サ変接続`), as in Mozc |
| `固有名詞`, `人名`, `姓`, `名`, `組織`, `地名` | The matching proper-noun class |
| `名詞形動` | `名詞,形容動詞語幹` |
| `数`, `アルファベット`, `記号`, `顔文字`, `独立語` | Number, alphabet, and general symbol (the last three, as in Mozc) |
| `副詞`, `連体詞`, `接続詞`, `感動詞`, `接頭語`, `終助詞`, `句読点` | The class of that name |
| `助数詞`, `接尾一般`, `接尾人名`, `接尾地名` | The matching suffix class |
| `動詞ワ行五段`, the other `動詞…五段`, `動詞ハ行四段`, `動詞一段`, `動詞カ変`, `動詞サ変`, `動詞ザ変`, `動詞ラ変`, `形容詞`; tsubame's `動詞カ行促音便` and `動詞ワ行ウ音便` | **Conjugated**: every form, each with its class ([below](#verbs-and-adjectives)) |
| `抑制単語` | Not a word to add but one to take away: the system dictionary's words with this reading and this spelling are no longer offered |
| `サジェストのみ` | Offered only as a suggestion while typing its reading, never as a conversion ([suggestions.md](suggestions.md)) |
| Anything else | Kept under its name, **converted as a noun**; `import` lists these names and how many entries have each |

Every name of Mozc's list is in the table (a test checks the list), so
"anything else" means a name from another program or a typing mistake.
Nothing is dropped: an entry tsubame does not use or does not understand
is still kept, listed and exported under the name it came with. The only
names an export changes are tsubame's two verb types that Google Japanese
Input lacks ([below](#verbs-and-adjectives)).

### Verbs and adjectives

A verb or adjective is entered in its dictionary form (`ジワる`, `チルい`,
neither of them in the system dictionary), and every form of it converts:
`じわった` gives `ジワった`, `じわらない` `ジワらない`, `ちるかった`
`チルかった` (before, `じわっ他`, `時笑ない` and `散る買った`). Each form is
a word of its own for the converter, with the class the system dictionary
gives that form (`連用タ接続` for `ジワっ`), so it connects to what follows
as the system dictionary's verbs do; reconversion reads the forms back too.

The forms come from Mozc's table of conjugation endings
(`src/data/rules/cforms.def`, fetched by `scripts/fetch-data.sh` at the
same commit as the dictionary) and their classes from its `id.def`; the
dictionary build records them (`conj.<type>=` lines in the dictionary's
metadata, `MOZC_CONJUGATIONS` in `crates/tsubame-core/src/dict/source.rs`).
The types and classes are those Mozc uses for a user's words, with three
differences:

* `動詞カ変` forms have the class of each form; Mozc gives every form of a
  user's `カ変` verb the class of `仮定形`. A verb written with `くる`
  (`もってくる`) conjugates in kana (`もってきた`), one written with `来る`
  in kanji.
* An adjective whose stem ends in an `い`-row kana (`美しい`, `大きい`) gets
  the `イ段` table, as the system dictionary's do (`美しゅう`, not
  `美しう`); Mozc gives every user adjective the other one.
* `動詞カ行促音便` (`行く`: `行った`) and `動詞ワ行ウ音便` (`問う`:
  `問うた`) are types of their own. Microsoft IME has them; Google Japanese
  Input does not, and conjugates those verbs as `動詞カ行五段` (`行いた`)
  and `動詞ワ行五段` (`問った`). They are tsubame's names, and Mozc's
  importer skips an entry under a name it does not know. So an export
  (`tsubame userdict list` and the dictionary tool's) writes such an entry
  under Google's name, after a comment line that gives tsubame's name back
  to the line after it:

  ```text
  #tsubame-pos<TAB>動詞カ行促音便
  いく<TAB>行く<TAB>動詞カ行五段<TAB>
  ```

  Imported back into tsubame, the entry keeps its type (tested). A note
  whose next line is not an entry with that name is ignored. The host's
  own file (`user-dictionary.tsv`) keeps tsubame's names, without notes.
  tsubame has no export in Microsoft IME's format; one would write
  Microsoft's names, `か行促音便` and `あわ行う音便`.

  What Google Japanese Input does with such a file is known only from
  Mozc's importer source (`src/client/user_dictionary/user_dictionary_importer.cc`):
  it skips lines that start with `#` in this format, as it does tsubame's
  header line, and drops an entry whose part of speech is not in its list.
  **Nobody has imported a tsubame export into Google Japanese Input.**

An entry whose word or reading does not end as the dictionary form of its
type does (`ジワり` entered as `動詞ラ行五段`), or is nothing but that
ending, is converted in the form written only, as before; `import` counts
such entries. A dictionary built without `cforms.def` (or before tsubame
read it) has no tables: verbs and adjectives are then converted in the form
written only.

A form competes with the system dictionary's words for its reading; where
it stands is the next section.

The forms are entries of the in-memory index, about six readings per verb:
on the development machine, 10,000 entries take about 22 MiB as nouns and
61 MiB as `五段` verbs, 100,000 about 142 MiB and 490 MiB, and loading
100,000 verbs takes about a second (0.25 s for nouns). Those are readings
of ordinary length; the index costs about 48 KB per entry with a reading
of the longest kind (about 480 bytes a character), which the limit on
characters of readings (above) bounds to about 0.5 GB, what 100,000
ordinary verbs take. Adding one entry
takes about 20 µs.

What does not carry over:

* **The cost of a word** is one of two for every user entry (below), not
  derived from its part of speech as in Mozc.

### Where a user's word stands

A user's word competes with the system dictionary's words for the same
reading, and two things put it ahead:

* **Its cost.** An entry costs 5,000 (a fairly common word); a verb's or
  adjective's forms, and the entry itself, cost 4,500. Forms are mostly
  short readings that the system dictionary splits into short words
  (`ばえない` was `ば得ない`, 155 cheaper than `映えない`), and 4,500 makes
  `映えない` first. Lowering every user word would make a noun take over
  readings it was not meant for: at 4,000 the made-up `天機` replaces `天気`
  in two KNB sentences (`てんきはくもり。`). Lowering only verbs and
  adjectives changed no first candidate of AJIMEE-Bench or KNB dev with the
  made-up dictionary even at 3,500.
* **Its place in the list.** A candidate that is a registered word, or one
  of its forms, over the start of the reading and followed only by particles
  and auxiliaries written as typed (`映え|ない`, `乞う|た`, `翼沙|に`), comes
  directly after the first candidate (rule 10 in
  [special-conversions.md](special-conversions.md)). When the search's best
  few have no such candidate, the session searches for one, for up to four
  registered words that start the reading. `こうた` gives `康太` and then
  `乞うた`, which was not among the first ten; `いった` gives `逝った`
  second, not fifth; `つばさに` gives `翼沙に` second, not seventh. The
  first candidate stays the search's, and a registered word inside a longer
  reading moves nothing: `えきにいった` stays `駅に行った`, with `逝っ` nowhere
  near the top.

If it is still not first, committing it once teaches the converter.

Mozc, at the commit tsubame's data comes from, does the same with the list:
its `UserDictionaryRewriter` (`src/rewriter/user_dictionary_rewriter.cc`)
moves every user-dictionary candidate from the third place on to directly
after the first, keeping their order, and never changes the first. Its
costs come from the part of speech (`src/data/rules/user_pos.def`,
`src/dictionary/user_pos.cc`): verbs and adjectives get a flat 5,000, the
cost tsubame gave them before, which put `ば得ない` first; other parts of
speech start lower (名詞 2,500, 人名 1,500) and rise with the number of
entries N by 500·ln(N+1), past 5,000 from about 150 entries. This was read
in the source, not tried; what Google Japanese Input does beyond Mozc's
source is not known.
The difference: tsubame moves a registered word up only when it is the
whole of what was typed apart from particles and auxiliaries, and searches
for it when it is not among the best few, where Mozc moves only what its
list already holds.

This is measured with a made-up user dictionary
(`crates/tsubame-cli/benchdata/user-words.tsv`: 24 words, nine verbs, four
adjectives and eleven nouns and names, several of them over common
readings such as `きた`, `そら` and `てんき`) and 33 readings
(`crates/tsubame-cli/benchdata/user-words.json`): 13 where a registered
word is meant, and 20 ordinary sentences where it is not (`がっこうにいく`,
`こうしてみる`, `かれがきた`, `てんきがいい`). On a development machine
(`tsubame bench accuracy --user-dict`), against `main` before the change:

| | before | after |
| --- | --- | --- |
| Registered word meant: first | 7 of 13 | 8 of 13 (`映えない`) |
| Registered word meant: first or second | 9 of 13 | 13 of 13 |
| Registered word meant: among the first ten | 12 of 13 | 13 of 13 |
| Ordinary sentences: first | 17 of 20 | 17 of 20 (the same three wrong, as without the dictionary) |
| Ordinary sentences whose list changed | | 0 of 20 |
| KNB corpus dev with the dictionary loaded: first candidates that changed | 0 of 2,167 | 0 of 2,167 |
| KNB corpus dev with the dictionary loaded: lists that changed | | 5 of 2,167 (`善く`, `画く`, `視れ`, `疾い` higher among the alternatives) |

Without a user dictionary nothing changes: AJIMEE-Bench, KNB corpus dev
and learning from commits give the same results, item by item, as before.
CI runs the made-up set on every pull request ([ci.md](ci.md), "Limits").
The extra searches are made only when a list is asked for (a single
candidate is the search's best and needs none), only for a reading that
starts with a registered word, and for at most four words; without
registered words nothing is searched.

The candidate window asks for another list: the list of the phrase it
shows (`PHRASE_PAGE`, a first page of 64), which comes from a search for
at least 64 ways to write that phrase rather than the ten or so the
whole-reading list above starts from. That search finds the registered
word's forms without the extra searches, and rule 10 puts them second in
the phrase's list the same way. Asked through a host the way the window
asks (`tsubame bench accuracy --window`: the phrases, then each phrase's
list), all 13 registered words of the set stand where they stand above,
and so do the 20 ordinary sentences' first candidates. In a sentence the
window does more than the whole-reading list: a registered word that
starts a later phrase comes second in that phrase's list
(`かれにこうた` is `彼に|小唄`, and the list of `こうた` has `乞うた`
second; the list of `いった` in `えきにいった` has `逝った` second), while the
first candidate stays the search's. CI runs the set both ways.

## What is verified, and what is not

* The checks of the directory and the files, the atomic replacement, the
  narrowing of permissions and the refusal of symbolic links are tested on
  Linux and macOS in CI (macOS in the nightly run, not on pull requests).
  The Windows access-control list is tested in CI on
  Windows (the directory's list is read back and must hold exactly one
  entry, the user's), and so is the integrity label (read back on the
  directory and its files, and a low-integrity process is refused when it
  tries to read a file).
* The Windows and macOS code was written without access to either system:
  what is known about it is what those CI jobs show.
* The checks are made on paths. Between a check and the use that follows
  it, a program running as the same user could swap a file; such a program
  can read the data anyway. With the default directory nobody else can
  write there. With `--user-data-dir` pointing somewhere others can write
  (a shared folder), a parent directory could be swapped by them: do not
  point it there.
* Nobody outside the project has reviewed this.
