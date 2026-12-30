# The user's data: what is stored, and how to delete it

tsubame keeps four things for a user, in one folder on their own machine:

* the **user dictionary**: the words they registered;
* **what was learned**: which spellings they chose or passed over in
  conversions, and words they committed that no dictionary has
  ([learning.md](learning.md));
* the **input history**: the phrases they committed, offered again as
  suggestions ([suggestions.md](suggestions.md)). This is what the user
  wrote;
* the **words taken off the suggestions**: words of the dictionaries that
  are not to be suggested any more
  ([suggestions.md](suggestions.md#taking-a-suggestion-off-the-list));
* their **settings** ([below](#settings)).

None of it leaves the machine. The engine, the engine host, the input
method and the settings program have no network code. The one program that
connects is the updater, which only asks for a newer version and downloads
it, and sends nothing of this data
([updater.md](updater.md#what-it-contacts-and-what-it-sends)).
Nothing typed or learned is written to a log. Nothing typed in a field that
is marked as a password field is learned or stored ([Secure
input](#secure-input)), and in [private mode](#private-mode) nothing typed
in any application is.

## How to delete it

| To delete | Windows | macOS | Command line |
| --- | --- | --- | --- |
| The input history | settings, サジェスト: 「入力履歴を消去」 | input menu: 「入力履歴を消去…」 | `tsubame suggest clear` |
| What was learned, and the input history with it | settings, 辞書と学習: 「学習した内容を消去」 | input menu: 「学習した内容を消去…」 | `tsubame learning clear` |
| One learned spelling, learned word or phrase | settings, [覚えたこと](#seeing-what-was-learned); a phrase also with Shift+Delete on it in the list of suggestions | the same, there with ⇧delete | `tsubame suggest forget きょうと 京都` (a phrase) |
| A registered word | settings, 辞書と学習: 「辞書ツール」 | the same | `tsubame userdict remove つばめ 燕` |
| Everything | delete the folder ([where it is](#where-it-is)) while the engine host is not running | the same | |

Clearing takes effect at once, in memory and on disk, and there is no undo.
Clearing the input history also empties the list of words taken off the
suggestions: they are suggested again. It deletes the set-aside copy of a
[damaged](#damaged-files) learning or history file too, which holds the same
kind of data. A set-aside user
dictionary stays until it is deleted by hand.

A running host holds the data in memory and writes a changed file whole, so
end the host (`tsubame-host`) before deleting the folder. It starts again
when tsubame is next used, and needs none of the files to exist. On the
Mac, macOS may first ask whether Finder or Terminal may open another app's
data. Uninstalling tsubame keeps the folder.

If the user takes back what they have just committed, the frontend tells
the host (`UNDO_COMMIT`), and what that commit taught and recorded is taken
back. That means: deleting all of it with Backspace, or Ctrl+Z, with no
other key in between, or Ctrl+Backspace. Text that is deleted later, only in
part, or on the Mac with ⌘Z, stays learned.

The command-line tool talks to the running host. It does not reach the host
of a macOS release ([why](#who-can-read-it)); the input menu and the
settings app do its work there.

## Where it is

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\tsubame` |
| macOS, a release | `~/Library/Group Containers/<Team ID>.io.github.tattsun.tsubame` |
| macOS, a development build | `~/Library/Application Support/tsubame` |
| Linux | `$XDG_DATA_HOME/tsubame`, or `~/.local/share/tsubame` if that variable is not set |

`<Team ID>` is the ten letters and digits of the Apple developer team that
signs the release; it is built into a release and is in no file of this
repository. The host has the system name and make this *app group
container*; should the system name none, the host uses the development
build's folder and says so on standard error. `tsubame-host status` and the
settings program's 覚えたこと page show the folder.

The folder holds:

| File | Contents |
| --- | --- |
| `user-dictionary.tsv` | The user dictionary ([format](#format)). |
| `learning.tsv` | What was learned: one line per reading and spelling with its weight, and for a learned word its word class. It shows **which words the user corrected**, not what they wrote with them. At most 20,000 pairs. |
| `learning.off` | Empty. It is there while learning is switched off. |
| `input-history.tsv` | The input history: one line per reading and text with its weight. **This is what the user wrote**: whole commits and their phrases, at most 10,000 pairs. No times, and never dates, calculated answers, postal addresses, or numbers of more than eight digits, also in groups ([suggestions.md](suggestions.md#long-numbers)). On Windows it is [encrypted](#encryption). |
| `hidden-suggestions.tsv` | The words the user [took off the suggestions](suggestions.md#taking-a-suggestion-off-the-list), a reading and a spelling a line: only what a dictionary has, the system's or the user's own, never a sentence that was typed. At most 1,000 pairs. On Windows it is [encrypted](#encryption) like the input history. |
| `input-history.unsaved` | Windows. Empty. It is there while the input history cannot be saved ([Encryption](#when-it-cannot-be-opened-or-saved)). |
| `settings.tsv` | The settings the user changed, one `name<TAB>value` line each. |
| `keys.tsv`, `romaji.tsv` | The user's own key table and romaji table, if they have one. |
| `private.session` | Windows: whether [private mode](#private-mode) is on in this sign-in. One word, the number Windows gave the sign-in, and the time the machine was started. Nothing about the user and nothing typed. It is there once private mode was used. |
| `learning.tsv.damaged`, `input-history.tsv.damaged`, `hidden-suggestions.tsv.damaged`, `user-dictionary.tsv.damaged`, `user-dictionary.tsv.before-repair` | A file that could not be used, set aside ([Damaged files](#damaged-files)). |
| `moved-in.tsv`, `moving.lock` | macOS, a release: the record and the lock of the [move from the earlier folder](#moving-from-the-earlier-folder). Nothing typed. |

There is no cache and no other copy.

`tsubame-host serve --user-data-dir <DIR>` uses another folder, and
`--no-user-data` none: the host then converts with the system dictionary
alone. A macOS release's host, and any host that serves a Mach service,
refuse `--user-data-dir`
([ipc-security.md](ipc-security.md#what-a-host-that-keeps-to-its-bundle-takes-from-whoever-starts-it)).
Do not point it at a folder that others can write to: whoever can replace
a folder above it decides what the host reads.

Two kinds of host keep no user data unless they are given a folder: one
started with `--instance` (tests, development), which must not touch the
real data by accident; and on Windows the elevated host, which serves
applications that run as administrator, so that what is typed there is not
mixed into the user's everyday data and that data is not handed to them.

### Moving from the earlier folder

A release's host that finds the data in
`~/Library/Application Support/tsubame`, where any program of the user can
read it, moves it into the container once, before it reads any of it
(`crates/tsubame-host/src/moving.rs`):

1. It writes `moved-in.tsv` in the container, saying `copying`.
2. It copies each of its files and reads the copy back to compare it.
3. It writes `moved-in.tsv` again, saying `moved`, followed by a line
   `name<TAB>length<TAB>checksum` for each file still to be deleted. From
   here on the container holds the data.
4. It deletes from the earlier folder each file that still holds what was
   copied, then the folder if nothing else is in it, and writes the record
   once more.

The rules:

* **Nothing is deleted before its copy has been read back and the move
  committed** (step 3). A move that was cut short, or a step that failed,
  begins again at the next start, and the earlier folder is the data until
  then. Data that was moved is never moved again.
* **One host at a time**: it locks `moving.lock`. A host that does not get
  the lock in 10 seconds runs without the user's data that time.
* **A container that cannot be read may hold the data**: the host then uses
  neither folder and changes nothing.
* Without a readable record, a file of the host's in the container is taken
  for the user's data, and nothing is moved.

What is not moved stays in the earlier folder, where other programs can
read it: a file that something else wrote there meanwhile, one that is too
large or that the host may not read, and whatever is not a file of the
host's. `tsubame-host status` counts the host's files still there
(`earlier folder … still holds 2 of the host's files`); delete them when
they are no longer wanted. They may also be a development build's, which
keeps its data in that folder.

## Who can read it

The host checks the folder every time it starts
(`crates/tsubame-ipc/src/store`):

* **macOS and Linux.** It must be a real directory (not a symbolic link)
  owned by the user. It is created with mode `0700`, its files with `0600`,
  and wider permissions are narrowed before use. A file that is a link, is
  not a regular file or belongs to someone else is not read.
* **Windows.** It must be owned by the user, or by the Administrators
  group, the owner of what an elevated program of the user creates. It gets
  a *protected* access-control list with one entry, full control for the
  user, inherited by its files, so a permissive folder above does not open
  it. A medium integrity label forbids reading and writing from below:
  a low-integrity process, such as a browser's sandbox, runs as the user
  and could otherwise read the files. If Windows refuses to set that label
  on a folder that existed already, the host uses the folder all the same.
* **macOS, a release.** A program that opens a file in the container makes
  macOS ask the user first, unless the team in the container's name signed
  it. The host does not hand on what macOS keeps: its socket, which any
  program of the user can connect to, answers with its status alone, and
  everything else goes through its Mach service to tsubame's own programs
  signed by the team ([ipc-security.md](ipc-security.md#the-users-data)).
  No command-line tool is signed by the team.

If a check fails, the host runs **without** user data rather than with data
somebody else may have written. The settings program then says that the
engine handles no user data; the reason is only in the host's log, which the
installed host does not write ([below](#never-logged)).

This does not protect the data from an administrator, from other programs
running as the same user (on the Mac with a release: from one that the user
lets through macOS's question or gave Full Disk Access), from backups, or
from someone who has the disk, if the disk is not encrypted. For the input
history on Windows, the next section adds to it.

## Encryption

**On Windows the input history is encrypted for the user's Windows
account**: `input-history.tsv`, its temporary copies while it is written, and
the copy that is [set aside](#damaged-files). It is what the user wrote. The
list of words taken off the suggestions (`hidden-suggestions.tsv`) is encrypted
in the same way, and what this section says of the history file holds for it
too: it shows what the user was offered and did not want.

| It keeps the history from | It does not keep it from |
| --- | --- |
| whoever gets a copy of the folder: in a backup, in a cloud service, on another disk | other programs that run as the user: Windows opens the key for them as it does for the host |
| whoever takes the disk out, or starts the PC from another system | a program with administrator's rights while the user is signed in |
| another administrator of the PC who opens the file | whoever has the disk of an account without a Windows password, or with one that can be guessed: the key is only as strong as the password |
| | the administrators of the domain, for a domain's account: Windows lets them recover its keys |

A copy that version 0.5.2 or an earlier one wrote is text. The host deletes
those it finds in the folder, but does not reach what is left in the free
space of the disk or in a backup.

**How.** The whole text of the file ([its format](#damaged-files), with the
count and the checksum) is encrypted with AES-256-GCM, with a new random key
each time it is saved. The key goes into the same file, encrypted by Windows
for the user (DPAPI, for the account and not for the machine). The
cryptography is Windows' own (`bcrypt.dll`, `crypt32.dll`); tsubame adds
none and no library for it. The form of the file, and what is erased from the
host's memory afterwards and what cannot be, are described in
`crates/tsubame-ipc/src/store/sealed.rs`.

**From an earlier version.** A history in plain text is read as before. The
host encrypts it as soon as it has loaded it, whether or not anything was
typed:

1. it encrypts the text in memory, decrypts it again and compares;
2. it writes the encrypted file under a temporary name, flushes it to disk,
   and renames it over the plain one;
3. it deletes what else is there in plain text: a file set aside earlier and
   temporary copies of a host that was killed.

Until the rename the plain file is whole, after it the encrypted one is, so
a power cut at any point loses nothing, and the next start does what is
left. A plain file that is damaged is encrypted as it is, set aside, and
then deleted.

**Back to version 0.5.2 or an earlier one.** That version cannot read the
encrypted file. It sets it aside and starts with an empty history, in plain
text. A later version then takes over what was typed in between. The one set
aside stays encrypted, and is not brought back by itself.

### When it cannot be opened or saved

* **Another PC, or another account.** Windows opens the key only for the
  account that made it. So **when the folder is copied to a new PC, the
  dictionary, what was learned and the settings move, and the input history
  does not**: it starts empty and fills as the user types.
* **A password that was reset.** Changing one's own password changes
  nothing. After a local account's password was *reset* (by an
  administrator, or with a recovery tool), Windows no longer opens the key.
* **A damaged file.**

The host does not tell these cases apart. If Windows does not open the key,
that may also pass: the host leaves the file where it is, starts with an
empty history and tries again four times within two and a half seconds. This
happens on the thread that saves, so neither the start nor a keystroke waits
for it. If the key opens, the history goes under what was typed meanwhile. A
host that stops before that leaves the file for the next start, and what was
typed until then is not in the history.

After the last try, or at once if the file itself is damaged, the host sets
it aside as `input-history.tsv.damaged` and goes on with the new history;
conversion, the dictionary and what was learned are as before. The settings program says so
on its 覚えたこと page, under 保存場所, as long as that file is there.
Clearing the input history deletes it.

**A history that cannot be encrypted or written** is not saved, and never in
plain text instead. Typing goes on, with the suggestions that are in memory.
The host tries again after two seconds, then after twice as long each time,
up to five minutes, and once more when it stops; what could not be saved by
then is lost. From the third failure in a row on, `input-history.unsaved` is
in the folder. The settings program sees it and says so in the same place.
The file goes when the history is saved.

### What is not encrypted

* **`learning.tsv` and `user-dictionary.tsv`, on Windows too.** They hold
  single words and spellings, not what was written with them. Losing them is
  worse: a reset password or a new PC would take away the corrections and
  the words the user made over months, while the history fills again by
  itself. And the dictionary is a text file so that the user can edit and
  copy it, so encrypting only what was learned, where many of the same words
  are, would protect little.
* **The settings** hold nothing typed.
* **macOS and Linux.** The history is a text file there, as before. On the
  Mac the system guards a release's folder ([above](#who-can-read-it)), and
  FileVault encrypts the disk.

## Backups

A backup holds whatever the folder held; the input history of Windows as the
[encrypted](#encryption) file. On the Mac, Time Machine is told what to leave
out:

* **The input history is left out**, and so are the words taken off the
  suggestions and the set-aside copies of both: the history is what the user
  wrote, and it fills again as they type. The files carry the
  mark that `tmutil addexclusion` writes, the extended attribute
  `com.apple.metadata:com_apple_backup_excludeItem`. Each new copy has it
  before it takes the file's name. On a file system without extended
  attributes the history is saved unmarked, and the log says so.
* **The user dictionary, what was learned and the settings are backed
  up.** They take work to make again.

Other backups (a copy of the home folder, a cloud service, a disk image) do
not read the mark, and Windows and Linux have none: those backups hold the
input history. Clearing the history does not reach into a backup. An
encrypted history that is restored opens only for the Windows account that
wrote it.

## Switching learning off

The switch is on the settings program's 辞書と学習 page, or:

```sh
tsubame learning status   # on or off, and how much is remembered
tsubame learning off      # learn nothing, use nothing learned; the data is kept
tsubame learning on
```

Off survives a restart (`learning.off`). The input history follows the same
switch: while learning is off, nothing is added to it, and nothing from it
or from the user dictionary is suggested. The system dictionary still
suggests.

## Seeing what was learned

The settings program's 「覚えたこと」 page shows how many pairs each list
holds. The lists open only when the user presses a button, each in a window
of its own, read from the host each time; the settings program keeps no
copy:

* 「変換で覚えたこと」: the spellings the user chose, marked 「よく使う」,
  and those they passed over, marked 「使わない」. What adds to this list
  and what takes a row off it is in [learning.md](learning.md#the-model);
* 「覚えた言葉」: words learned from commits that are in no dictionary;
* 「入力履歴」: the input history;
* 「サジェストから消した候補」: words of the dictionaries that are no longer
  suggested ([suggestions.md](suggestions.md#taking-a-suggestion-off-the-list)).

Each is in the order of the last use, newest first (the last one in the order
they were taken off), and a search box narrows it by reading or spelling. No
date is shown, because none is kept. Selected rows are deleted after a
question. On the list of words taken off, the button is 「戻す」 instead, and
puts them back at once. An entry deleted from the input history that a
dictionary has too moves to that list. Deleting one spelling leaves
the other lessons of its reading; with all of them deleted, the reading
converts as before it was learned.

A [sandboxed application](#sandboxed-applications) that asks the host for
these lists is refused.

## What is never kept

### Secure input

The host learns nothing from a connection on which a frontend has switched
*secure input* on (`CONFIGURE` setting 3 in
[the protocol](ipc-protocol.md)):

* commits teach nothing, are not recorded, and are not kept as context for
  the next conversion;
* nothing is suggested, not even from the system dictionary, and nothing
  goes on the list of words taken off the suggestions or comes off it by a
  commit;
* nothing is given to the language model or written anywhere.

Conversion still works, with the user dictionary and what was learned
before. The setting belongs to one connection, so other applications are
not affected.

| | Windows | macOS |
| --- | --- | --- |
| A password field | tsubame composes nothing and sends the host nothing | the same, whenever macOS has secure input on (a password field, or an application such as a terminal that asks for it) |
| A field that declares itself private, as a private browser window's do | secure input | not recognised: use [private mode](#private-mode) |

How a field is recognised: [windows-frontend.md](windows-frontend.md#password-and-private-fields),
[macos-frontend.md](macos-frontend.md#the-input-method). A password field
that its application does not mark as one looks like any other text field.

### Private mode

Private mode is the user's own switch, for every application at once: on
Windows in the menu of the input indicator, with Ctrl+Shift+F10
([windows-frontend.md](windows-frontend.md#private-mode)) and in the settings
window (全般), on macOS in the input menu (always 「プライベート モード」), or
`tsubame settings set private on`. While it is on, nothing is learned,
nothing typed reaches the disk, nothing is suggested, and the language model
is not asked. Conversion uses the user dictionary and what was learned
before, and live conversion goes on from the dictionary alone. Windows applications that run as administrator have an
engine host of their own, which the switch does not reach. That host never
learns or stores anything, but it suggests words of the system dictionary
and asks the language model.

What is committed or reconverted while it is on is not kept as context for
the next conversion, as in secure input. So it does not reach the language
model after the switch is off either. The context from before the switch
stays until the first commit or reconversion in private mode. A composition
that is still open when the switch goes off and is committed after that is a
commit like any other.

**How long it lasts.** Private mode never stays on for good, so that a
forgotten switch does not stop learning for good:

* On Windows it lasts **until the user switches it off or signs out**. A
  restart of the machine ends it as signing out does. A host that failed, was
  ended or was replaced by an update does not: the next one has it on.
* On macOS and Linux it is kept in the host's memory only and is off whenever
  the host starts, also after a failure.

**How the next host knows (Windows).** Before the host answers that private
mode is on, it has written `private.session`: that it is on, and in which
sign-in. A sign-in is recognised by the number Windows gives each one (its
logon session's LUID) and the time the machine was started, because the
numbers begin anew then. A host that starts serves everybody as in private
mode, and tells nobody whether it is on, until it has read that file. So
what is typed between two hosts is not learned either.

* **A file that cannot be read or is damaged leaves private mode on.** The
  user sees it on and can switch it off, which writes the file anew.
* **If the file cannot be written**, private mode is on all the same, and the
  host tries again every two seconds. A file from before that says it is off
  is deleted, so that the next host does not believe it.
* **It never ends without a word.** If the user signed out while it was on,
  one note under the first list of candidates or suggestions of the next
  sign-in says that it ended, and the settings window does until it was
  opened once. If it could not go on in the same sign-in (the file is gone, or
  the host cannot keep user data any more), the input indicator shows it too.
  An application in which it was on notices that by itself and tells the new
  host ([windows-frontend.md](windows-frontend.md#private-mode)).

The settings window and the Mac's input menu show the state the host reports
each time they open.

### Reconversion

Reconversion ([reconversion.md](reconversion.md)) sends the host text that
is already in the document: the selection and up to 64 characters on each
side of it, within the line. It is not logged or written to disk. The text
before the selection becomes the context of the next conversion, and so does
the text that was reconverted; like the context of anything typed, it stays
in the host's memory until other text takes its place, and the language
model may read it. Committed unchanged, or cancelled, it teaches nothing and
records nothing. Where the user changes it, only the changed phrases teach
and are recorded.

In secure input and in private mode a reconversion teaches nothing whatever
the user does, the language model is not asked, and neither text is kept as
context.

### Sandboxed applications

On Windows, applications in a sandbox (Store applications, the Start menu's
search box, Settings, low-integrity processes) reach the host through an
endpoint of their own, where they can only type. They get conversions with
the user dictionary and what was learned. They cannot list, add or remove
words, read or change what was learned or the input history, or switch
learning off. What is committed there teaches nothing and is not recorded.
They get no suggestions and no live conversion, and of the settings they
read `keys.preset`, `keys.table` and `input.method` only
([ipc-security.md](ipc-security.md#sandboxed-processes)).

On macOS, applications in App Sandbox (Safari, Mail, Notes, applications
from the App Store) are treated like any other: what is committed there is
learned and recorded. There the host is reached only by tsubame's input
method, which runs in a process of its own and not inside the application
([macos-frontend.md](macos-frontend.md#applications-in-app-sandbox)). tsubame
does not promise to keep the input history from an application the user types
into.

### Never logged

The host's log is a list of events (the user data was loaded, a file was
damaged, a save failed), and the type that carries an event has no field
for typed or converted text. The only free texts in it are the description
of a dictionary file error, the name of the Mach service, and why the
inference service was not used. Debug output of the types that hold text
prints sizes only. The installed host is started with `--quiet` and writes
no log.

What the host works out while the user types, such as which phrases the
language model was unsure of and how long the model takes, stays in memory.

### Crash reports

When a program crashes, Windows may send a report to Microsoft that carries
part or all of the program's memory, which in tsubame's programs can hold
the text being typed and the user's words. The installer therefore excludes
the engine host, the inference process, the settings program and the
command-line tool from Windows Error Reporting, for all users
([installer.md](installer.md#no-crash-reports-of-tsubames-programs)).
`install.ps1`, the development path, does not.

The text being composed is also in the memory of the application the user
types in. When that application crashes, the report is its own: whether it
is sent is up to Windows' settings and the application.

## Saving

Typing changes the data in memory only. A thread of its own looks every two
seconds for changes and writes the files that changed:

* to a temporary file in the same folder, flushed to disk, then renamed
  over the old file. A crash or a full disk leaves the old file or the new
  one, never half of one. A temporary file that a killed host left behind
  (`.learning.tsv.<number>.tmp`) is deleted once it is a minute old;
* never on the thread that answers a keystroke;
* the files are read into memory and never memory-mapped, because Windows
  cannot replace a file that is mapped.

A host that is killed loses at most the last two seconds, and more of the
input history while Windows
[cannot open or encrypt it](#when-it-cannot-be-opened-or-saved).
Clearing and changes of settings are written without waiting for them.
`private.session` is written before the host answers, once without waiting
for the disk and then again by that thread, flushed. A request to switch
private mode never waits for that second write.

## Damaged files

No damaged file stops the host or changes how it converts with the system
dictionary.

* `learning.tsv`, `input-history.tsv` and `hidden-suggestions.tsv` end in a
  line with a count and a checksum. A file that is cut short, altered or of a version the host does
  not know is moved aside (`….damaged`), and the host starts with an empty
  one. Nothing is half-used.
* `user-dictionary.tsv` is read line by line, so that a file edited by hand
  loses only its bad lines. Before the host writes the file without them it
  keeps the original as `user-dictionary.tsv.before-repair`. A file that is
  not text is moved aside to `user-dictionary.tsv.damaged`.
* If one of these files cannot be read at all, or is larger than the host
  reads (64 MB for the dictionary, 16 MB for what was learned, 8 MB for the
  history, 1 MB for the words taken off the suggestions, encrypted or not),
  it is left as it is, and the host runs without user data.
* A line of `settings.tsv` that is not a setting with a value it takes is
  skipped. A `keys.tsv` or `romaji.tsv` that cannot be used leaves the
  setting at its default.

The checked files are UTF-8 text, tab-separated (on Windows this is what is
inside the two encrypted ones):

```text
#tsubame-learning <TAB> 3
#clock <TAB> <commits seen>
#classes <TAB> <what identifies the dictionary's classes>
<reading> <TAB> <spelling> <TAB> <weight> <TAB> <clock at last use> <TAB> <w or -> <TAB> <class or -> <TAB> <choices>
#end <TAB> <number of lines> <TAB> <checksum>

#tsubame-history <TAB> 1
#clock <TAB> <commits recorded>
<reading> <TAB> <text> <TAB> <weight in thousandths> <TAB> <clock at last use>
#end <TAB> <number of lines> <TAB> <checksum>

#tsubame-hidden <TAB> 1
<reading> <TAB> <text>
#end <TAB> <number of lines> <TAB> <checksum>
```

The checksum is FNV-1a 64, in hexadecimal, of everything before the last
line. In `learning.tsv` a negative weight means preferred, `w` marks a
learned word, `<class>` is `<left id>,<right id>` of its word class, and
`<choices>` (0 to 3) counts how often the user chose the pair. The
`#classes` line is there only if a line has a class, and ids that belong to
another dictionary are dropped. Versions 1 (without class and choices) and
2 (without choices) are read as they are, each pair counted as never
chosen, and are still written when a file has nothing more to say. A
version of tsubame that does not know a file's version sets it aside, so
going back to an older tsubame can start with nothing learned.

## Settings

The host keeps the settings for every application. They are changed in the
settings program or with the command-line tool; the frontends read them
over the protocol (`GET_SETTING`). The list in the code is
`tsubame_ipc::settings::ALL`.

| Name | Values | Default | What it does |
| --- | --- | --- | --- |
| `keys.preset` | `ms-ime`, `atok`, `kotoeri`, `none` | `kotoeri` on macOS, `ms-ime` elsewhere | The built-in key table that the user's own lines are laid over; `none` has no keys ([windows-frontend.md](windows-frontend.md#key-tables)). |
| `keys.table` | a [key table](#the-key-table), at most 32 KB and 1,024 lines | empty | The user's own bindings. Kept in `keys.tsv`. |
| `input.method` | `romaji`, `kana` | `romaji` | How keys type kana: spelled in romaji, or the kana printed on a Japanese keyboard ([windows-frontend.md](windows-frontend.md#kana-input)). On Windows, Alt+ImeOn (the あ key) switches it in the Microsoft IME and ATOK presets. |
| `romaji.table` | a [romaji table](#the-romaji-table), at most 48 KB and 10,000 rules | empty: the built-in table | The table romaji is typed with. Kept in `romaji.tsv`. |
| `private` | `off`, `on` | `off` | [Private mode](#private-mode). Never in `settings.tsv`. |
| `private.ended` | `no`, `signed-out`, `signed-out-noted`, `lost`, `lost-noted` | `no` | Windows: whether private mode ended without being switched off, and whether a list has said so. The input method and the settings window set it ([ipc-protocol.md](ipc-protocol.md#the-users-settings)); it is not a choice of the user's. |
| `suggest.show` | `on`, `off` | `on` | Whether suggestions are shown while typing ([suggestions.md](suggestions.md#settings)). |
| `suggest.count` | `1` to `9` | `5` | How many are shown at most. |
| `suggest.min-chars` | `1` to `9` | `1` | How many kana are typed before suggestions appear. |
| `suggest.history` | `on`, `off` | `on` | Suggest from the input history and the user dictionary. Off, the history is still kept. 「発表中は履歴を出さない」 in the menu of the Windows taskbar's あ / A and in the Mac's input menu switches it off. |
| `suggest.dictionary` | `on`, `off` | `on` | Suggest words of the system dictionary, from the second kana on. |
| `suggest.hidden` | lines of a reading, a tab and a text, at most 48 KB | empty | The words [taken off the suggestions](suggestions.md#taking-a-suggestion-off-the-list), the last first. Kept in `hidden-suggestions.tsv`. Setting it only puts words back: those of the list that the value lacks. |
| `live` | `off`, `on` | `on` | [Live conversion](#live-conversion): the text converts while it is typed. Off, it converts on Space. |
| `live.preset` | `steady`, `eager`, `calm`, `held`, `raw` | `steady` | When live conversion shows what it converts ([live-conversion.md](live-conversion.md#settings-and-presets)). |
| `live.policy` | one line of printable ASCII, at most 512 bytes | empty | A display policy in full, a preset with settings changed (`calm,pause=500`), used instead of `live.preset`. The host refuses one that does not parse. |
| `live.enter` | `twice`, `shown`, `convert` | `twice` | Enter while part of a live conversion is still kana. `twice`: convert it, and commit on a second Enter. `shown`: commit what is on screen. `convert`: convert the rest and commit. With nothing left in kana, one Enter commits. |
| `live.unsure` | `on`, `off` | `on` | Mark the phrases of a live conversion that the language model was unsure of. The macOS input method draws no such marks. |
| `direct.apps` | bundle identifiers separated by spaces, at most 2,048 bytes | empty | macOS: applications in which the input method converts nothing and sends the host nothing typed, chosen with the input menu's 「このアプリでは直接入力」. The identifier is only what the application says it is, so nothing may be *granted* because of it. |

```sh
tsubame settings                      # every setting, its value and what it takes
tsubame settings get suggest.count
tsubame settings set keys.preset atok
tsubame settings reset keys.preset
```

A value equal to the default is not written to `settings.tsv`; an empty
value goes back to the default. The frontend in an application asks for
changes when the application gets the focus and after a key is typed in it,
at most once a second.

The Windows settings window has every setting but `live.policy` and
`direct.apps` (`suggest.hidden` is the list 「サジェストから消した候補」 of the
覚えたこと page, on the Mac too). The Mac's settings app and input menu have
every setting but
`live.policy`, `live.unsure`, `keys.table` and `romaji.table`. With a macOS
release, which no command-line tool reaches, those can be set only in the
files, with the host stopped.

**Checking.** The host refuses a value the setting does not take, a table
that is too long, and control characters. The frontend, which on Windows
runs inside every application, treats a table as untrusted input all the
same: it reads it with bounds of its own and skips a line it cannot use, so
that nothing in a table can make a key press slower or fail. The files can
be edited with the host stopped, and are read under the same rules
([Damaged files](#damaged-files)).

**A host that keeps no user data** (the elevated one on Windows, or one
started with `--no-user-data`) has every setting at its default, except
`live`, which is off, since the host cannot read whether the user switched
it off. It refuses to change settings.

### Live conversion

`tsubame live status` says whether live conversion is on, its policy and
what the host has measured. `tsubame live on`, `off`, `preset calm`, `enter
shown` and `policy calm,pause=500` are shorter ways to change the `live`
settings. A change applies from the next composition.

### The key table

`keys.table` is text in the format in which Google Japanese Input exports
its keymap: `status<TAB>key<TAB>command`, one binding per line
([windows-frontend.md](windows-frontend.md#key-tables) lists the stages,
keys and commands). Each line replaces the preset's binding of the same key
at the same stage, or adds one. The command `None` removes one.

`tsubame keys show` prints the table in use, `keys export` the user's own
lines, and `keys reset` goes back to the default preset without any.
`tsubame keys import keymap.txt` lays a file over the preset, with
`--complete` over none (the file says everything), and with `--dry-run`
only reports what it would do.

`import` and the settings window list the lines they leave out and why, and
warn when the result has no key that switches Japanese input on or none
that commits.

### The romaji table

`romaji.table` is a whole table, used in the place of the built-in one, in
the format of Google Japanese Input's romaji table editor:
`input<TAB>output[<TAB>next input]`, one rule per line, UTF-8, no header
and no comments. `ka<TAB>か` is a rule; `kk<TAB>っ<TAB>k` types っ and puts
`k` back to be typed again.

`tsubame romaji export` prints the table in use, to start from; `romaji
import romaji.txt` (with `--dry-run`: only report) takes a file in UTF-8,
or in UTF-16 with a byte order mark; `romaji reset` goes back to the
built-in table.

* An empty line, a line without a tab, a field after the third, and a rule
  with no input, or with neither an output nor a next input, are left out;
  `import` counts them. A line that starts with `#` is a rule for the `#`
  key.
* A table is refused, with the line and the reason, if a rule's input is
  longer than 16 characters, its output longer than 64, or its next input
  not shorter than its input (a key could go round for ever); if it has no
  rules, more than 10,000, or more than 48 KB.
* Symbol keys are written as they are pressed (`;`, `t'i`). A rule whose
  input has a capital letter is never used, because a capital starts a
  Latin word; `import` warns about it.
* Kana typed with kana input pass through the table unless it has rules for
  kana. Runs of one key (`www`) are in
  [romaji.md](romaji.md#a-users-own-table).

A program takes a new table at the next word typed in it, never in the
middle of one.

## The user dictionary

```sh
tsubame userdict add つばめ 燕 --pos 名詞
tsubame userdict remove つばめ 燕
tsubame userdict list > backup.txt               # in the format `import` reads
tsubame userdict import exported.txt --dry-run   # what is in the file, nothing changed
tsubame userdict import exported.txt
```

The settings program has the same: 単語の登録, 辞書ツール and
「ほかの IME の辞書を取り込む」. Words are used from the next keystroke on,
in every application.

### Format

UTF-8 text, one entry per line, the tab-separated format that Google
Japanese Input and Mozc export and import:

```text
reading <TAB> word <TAB> part of speech <TAB> comment
```

Empty lines and lines starting with `#` or `!` are skipped. The part of
speech and the comment may be missing. Katakana in a reading is folded to
hiragana.

| Limit | |
| --- | --- |
| A reading, a word, a comment | 300 bytes each |
| A part of speech | 64 bytes |
| Entries | 100,000 |
| Entries under one reading | 1,024 |
| Characters of readings, over all entries | 1,000,000 |
| The file | 64 MB |

The limits keep the index in memory, and the time to build it, bounded. An
entry beyond them is refused (`DictionaryFull`); an import counts it and goes
on with the next. A reading may not start with a half-width `#` or `!`,
because its line would read back as a comment (`InvalidSetting`).

### Bringing a dictionary over

First write the other input method's dictionary to a file:

* **Microsoft IME**: in its user dictionary tool (ユーザー辞書ツール),
  ツール → 一覧の出力.
* **Google Japanese Input**: in its dictionary tool, 管理 → 選択した辞書を
  エクスポート.
* **macOS**: its text replacements are its Japanese user dictionary; select
  them in the list and export them (`ユーザ辞書.plist`).

Then import it, with the settings program or the commands above. The report
says the encoding, the program the file came from, how many entries were
added and how many were already there, the lines it could not read, and
what it did with the parts of speech. Importing a file twice changes
nothing.

How a file is read (`tsubame_core::user::import`):

* **Encoding.** UTF-8, UTF-16 or Shift_JIS (Windows' code page 932). A byte
  order mark decides; a file with zero bytes and no mark is UTF-16; a file
  that starts with `!Microsoft IME` is tried as Shift_JIS before UTF-8, any
  other after it. The decoders are strict: a file that is none of these is
  refused, never read as garbage.
* **Format.** Microsoft IME's export is recognised by its first line. An
  XML property list is read as macOS's text replacements: every entry is a
  noun, and those whose reading is ASCII only, for typing English, are left
  out. A binary property list, and the formats of ATOK and Kotoeri, are
  recognised and refused by name.
* **Bounds.** The limits above hold, and the numbers of at most 1,000 bad
  lines are kept. The reader is fuzzed (`fuzz/`).

The formats of Microsoft IME and macOS are read as published descriptions
give them; `--dry-run` shows what tsubame makes of a file.

### Parts of speech

Each part of speech is mapped to a word class of Mozc's dictionary data,
which decides how the word connects to its neighbours. The classes are
found by name when the dictionary is built (`MOZC_POS_CLASSES` in
`crates/tsubame-core/src/dict/source.rs`).

| Name | What tsubame does |
| --- | --- |
| `名詞`, `短縮よみ`, or no name | Noun |
| `品詞なし`, `名詞サ変` | Noun that takes する |
| `固有名詞`, `人名`, `姓`, `名`, `組織`, `地名` | The matching proper-noun class |
| `名詞形動` | Adjectival noun |
| `数`, `アルファベット` | Number, alphabet |
| `記号`, `顔文字`, `独立語` | Symbol |
| `副詞`, `連体詞`, `接続詞`, `感動詞`, `接頭語`, `終助詞`, `句読点` | The class of that name |
| `助数詞`, `接尾一般`, `接尾人名`, `接尾地名` | The matching suffix class |
| `動詞ワ行五段` and the other `動詞…五段`, `動詞ハ行四段`, `動詞一段`, `動詞カ変`, `動詞サ変`, `動詞ザ変`, `動詞ラ変`, `形容詞`; also `動詞カ行促音便`, `動詞ワ行ウ音便` | **Conjugated**: every form converts ([below](#verbs-and-adjectives)) |
| `抑制単語` | Takes a word away: conversions and suggestions no longer offer the system dictionary's words with this reading and spelling. The input history is not touched ([suggestions.md](suggestions.md#limits)) |
| `サジェストのみ` | Offered as a suggestion while typing its reading, never as a conversion |
| Anything else | Kept under its name, converted as a noun; `import` lists such names |

An entry is never dropped for its part of speech: it is kept, listed and
exported under its name.

Microsoft IME names some parts of speech differently. An import gives those
the names above and lists each renaming; `msime_pos` in
`crates/tsubame-core/src/user/import.rs` has them all, most of them from
Mozc's `third_party_pos_map.def`:

| Microsoft IME | Stored as |
| --- | --- |
| `さ変名詞`, `ざ変名詞` | `名詞サ変` |
| `形容動詞`, `形動名詞`, `さ変形動名詞` | `名詞形動` |
| `地名その他`, `国`, `県`, `市`, `駅`, … | `地名` |
| `か行五段` … `ら行五段`, `あわ行五段`; `一段動詞` | `動詞カ行五段` … `動詞ラ行五段`, `動詞ワ行五段`; `動詞一段` |
| `か行促音便` (`行く`), `あわ行う音便` (`問う`) | `動詞カ行促音便`, `動詞ワ行ウ音便` |
| `接尾語`, `姓名接尾語`, `地名接尾語` | `接尾一般`, `接尾人名`, `接尾地名` |
| `姓名接頭語`, `地名接頭語`; `慣用句` | `接頭語`; `独立語` |
| `副詞的名詞`, `その他自立語`, `代名詞` | `名詞` |

### Verbs and adjectives

A verb or adjective is entered in its dictionary form (`ジワる`, `チルい`),
and every form of it converts: `じわった` gives `ジワった`, `ちるかった`
`チルかった`. Each form is a word of its own for the converter, with the
class the system dictionary gives that form, so it connects to what follows
as the system dictionary's verbs do. Reconversion reads the forms back too.

The forms come from Mozc's table of conjugation endings (`cforms.def`) and
their classes from its `id.def`; the dictionary build records them
(`MOZC_CONJUGATIONS` in `crates/tsubame-core/src/dict/source.rs`).

* A `動詞カ変` word written with `くる` (`もってくる`) conjugates in kana,
  one written with `来る` in kanji.
* An entry whose word or reading does not end as the dictionary form of its
  type does (`ジワり` as `動詞ラ行五段`) is converted as written only.
  `import` counts such entries.
* `動詞カ行促音便` (`行く`: `行った`) and `動詞ワ行ウ音便` (`問う`:
  `問うた`) are names of tsubame's own, for types that Google Japanese
  Input's list does not have. An export writes such an entry under the name
  of its row, after a comment line that gives the name back when tsubame
  imports the file:

  ```text
  #tsubame-pos<TAB>動詞カ行促音便
  いく<TAB>行く<TAB>動詞カ行五段<TAB>
  ```

### Where a user's word stands

A user's word competes with the system dictionary's words for the same
reading. Two things put it ahead:

* **Its cost.** An entry costs 5,000, a fairly common word; the forms of a
  verb or an adjective cost 4,500, because they are mostly short readings
  that would otherwise be split into short words. Lower costs would let a
  registered noun take over readings it was not meant for.
* **Its place in the list.** A registered word, or one of its forms, at the
  start of the reading and followed only by particles and auxiliaries
  written as typed (`映え|ない`, `翼沙|に`), comes directly after the first
  candidate (rule 10 in [special-conversions.md](special-conversions.md)).
  When the search's best few have no such candidate, tsubame searches for
  one, for up to four registered words that start the reading. The first
  candidate stays the search's, and a registered word inside a longer
  reading moves nothing. In the candidate window the same holds for the
  list of each phrase.

If the word is still not first, committing it once teaches the converter.
CI converts readings with and without the words of a made-up user
dictionary (`user-words.tsv` and `user-words.json` in
`crates/tsubame-cli/benchdata`).

## How it is tested

The folder's checks and the atomic replacement: `crates/tsubame-ipc/src/store`,
on each system. The file formats, cut short and altered at every byte, and
the import: `crates/tsubame-core/src/user`. The move from the earlier
folder, each step cut short: `moving.rs`. Encryption: its form, cut short and
with each bit changed, in `crates/tsubame-ipc/tests/sealed.rs`; the change
from plain text, stopped at each step, in
`crates/tsubame-host/src/history_file.rs`. On Windows these use Windows' own
cryptography, on other systems a stand-in. The rest, through a running host:
`crates/tsubame-host/tests`, where `process.rs` also searches the host's
whole log for the text it typed.
