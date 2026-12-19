# The macOS frontend

tsubame on macOS is to be an input method built on InputMethodKit: an
application bundle in `~/Library/Input Methods` (or `/Library/Input
Methods`) that macOS starts when the user selects it, and that talks to the
same engine host over the same protocol as the Windows text service. This
page describes the parts that exist, the decisions behind them, and what CI
checks. It grows with the work (TSU-8).

> **Status.** Work in progress, written by an AI model without access to a
> Mac. What exists: the input method, in App Sandbox, over a Rust core; the
> engine host as a per-user launchd agent, and the Mach service through
> which the input method reaches it; the neural lane, on as on Windows,
> in an inference process with a sandbox of its own; the checks of what
> each process may reach and link; a package to try it by hand
> ([macos-testing.md](macos-testing.md)); the settings app, in App
> Sandbox as well ([below](#the-settings-app)). On GitHub's macOS 15 and 26
> runners (Apple silicon), CI installs it, enables it, and types `nihongo`,
> Space, Return into TextEdit, Terminal, Safari and Google Chrome, which
> end up with 日本語, and the candidate window opens under the phrase. Not
> yet: an installer, a signature.
> Everything below was exercised by
> the `frontend` job of [`macos.yml`](../.github/workflows/macos.yml);
> no person has run any of it on a Mac.

## Shape

```text
 any application          tsubame.app/Contents/MacOS/
┌────────────────┐       ┌────────────────────────┐        ┌───────────────────┐        ┌─────────────────┐
│ text input     │ keys  │ tsubame                │ socket │ tsubame-host      │  pipe  │ tsubame-infer   │
│ system         ├──────►│ the input method       │ pair   │ the engine host   ├───────►│ the language    │
│ (InputMethod-  │◄──────┤ App Sandbox: no        │◄──────►│ a launchd agent   │        │ model; its own  │
│  Kit)          │ text  │ network, no files      │        │ of the user       │        │ sandbox: only   │
└────────────────┘       └───────────┬────────────┘        └─────────▲─────────┘        │ computation     │
                                     │ looks up the Mach service     │                  └─────────────────┘
                                     └──────────► launchd ───────────┘
                                                  (starts the host, passes the request)
```

The command-line tools (`tsubame`, `tsubame-host status`) are not
sandboxed and keep using the host's socket, as on Linux
([ipc-security.md](ipc-security.md#unix-macos-and-linux)).

## What each process may do

| Process | Started by | Confinement | It may | It may not |
|---|---|---|---|---|
| `tsubame`, the input method | macOS, when the user selects tsubame | App Sandbox, with [`tsubame.entitlements`](../packaging/macos/tsubame.entitlements): no entitlement for the network, for files or for devices | register its InputMethodKit connection; look up the host's Mach service (one name each, as temporary exceptions); use its own container; open the settings app inside its own bundle through Launch Services ([the input menu](#the-input-menu)) | connect to anything on the network, the loopback interface included (refused, checked); connect to the host's socket (refused, checked); open files outside its container (App Sandbox's rule; not probed); start or open any other program (the import check) |
| `tsubame-settings`, the settings app | Launch Services, when the user chooses 設定を開く… in the input menu, or opens it in the Finder or with `open` | App Sandbox, with [`tsubame-settings.entitlements`](../packaging/macos/tsubame-settings.entitlements): the input method's without InputMethodKit's connection | look up the host's Mach service; use its own container | connect to anything on the network (asked of the kernel on CI); read or write the user's files, the user's data folder included (asked of the kernel on CI); start a program (the import check) |
| `tsubame-host`, the engine host | launchd, at login and whenever its Mach service is looked up while it is not running | none beyond the user's own rights; the hardened runtime, as every program in the bundle has, ad hoc signatures included ([`tsubame-host.entitlements`](../packaging/macos/tsubame-host.entitlements) is empty) | read the dictionary and the model in the bundle, keep the user's data ([user-data.md](user-data.md)), start the inference program, serve its socket and the Mach service | nothing is taken away by the system; it has no network code ([ipc-security.md](ipc-security.md#the-rule)) |
| `tsubame-infer`, the inference program | the engine host | the pure-computation sandbox, applied by the program itself before it reads anything ([below](#the-inference-process)) | compute on the model and the pipe it was given | open, read or examine any file; make any socket; start or inspect a process; look up any Mach service, the host's included (asked of the kernel, and tried from inside, on CI) |

### Why the host is not in App Sandbox

A process started by a sandboxed process inherits its sandbox, and macOS
does not let a sandboxed process apply a second one. The probe of the
sandbox check (below) tries: inside App Sandbox, the inference program's
own sandbox is refused (`sandbox initialization failed: Operation not
permitted`, on both runners). App Sandbox allows more than pure
computation (the container's files, for one), so a sandboxed host would
leave the inference process, the one that runs a model published by
others on what is typed, with more rights than it has now. The host
stays outside App Sandbox, and the process that is most exposed stays
the most confined.

## The input method

Two layers, so that what decides can be tested without a Mac:

* **The core, in Rust**: [`crates/tsubame-imk`](../crates/tsubame-imk).
  It holds the same state machine as the Windows text service
  (`tsubame-frontend`), the link to the host, the translation of macOS key
  events, and the rules for asking the host again while a conversion is
  still being finished, or while a host is on its way and not connected
  yet ([How the input method reaches the host](#how-the-input-method-reaches-the-host)). For each event it returns a reply that says what
  to do: the text to commit, the marked text and its parts, the candidate
  page, the input mode, whether to ask again. It is a static library with
  a C interface ([`tsubame_imk.h`](../crates/tsubame-imk/include/tsubame_imk.h));
  each call returns its reply as JSON. Its tests
  ([`tests/core.rs`](../crates/tsubame-imk/tests/core.rs)) type through it
  into an engine host in the same process, on every system CI runs.
* **The InputMethodKit layer, in Swift**:
  [`crates/tsubame-imk/swift/`](../crates/tsubame-imk/swift). The
  controller passes key events, activation, the end of a composition and
  the mode menu to the core, and does what the reply says to the
  application (`insertText`, `setMarkedText`, `selectMode`) and to the
  candidate window ([below](#the-candidate-window)). It decides nothing
  that the core's tests cannot see.

A key, step by step:

1. InputMethodKit hands the controller a key-down event. It hands an input
   method no key releases, so what the Windows text service does when a
   key is released is done right after the key, once the application has
   had the reply.
2. The Swift layer passes the virtual key code (the key's place), the
   modifier flags, the characters the key types with Shift and Caps Lock
   alone, and whether the keyboard is a JIS keyboard.
3. The core translates it ([`keys.rs`](../crates/tsubame-imk/src/keys.rs)):
   英数 and かな switch Japanese input off and on; F6 to F10 convert to
   hiragana, katakana, half-width katakana, full-width and half-width
   alphanumerics; with kana input, the key's place on a JIS or a US
   keyboard decides the kana, as the scan code does on Windows. A key with
   Command is a shortcut: the composition is committed and the key goes on
   to the application. The other keys do what the key table the user
   chose says (`keys.preset`, read from the host as the Windows text
   service reads it): Kotoeri's keys unless the user chose others, the
   default on macOS ([user-data.md](user-data.md#settings)).
4. The reply says whether the application gets the key, and what to show.
   The marked text carries InputMethodKit's marks for typed text,
   converted text and the phrase being converted. While the host is still
   finishing a conversion, the reply asks to be asked again in 25 ms, for
   at most 1.5 s: the rule of the Windows text service.

| Event | What the core does |
|---|---|
| The input method becomes active in an application | starts a new composition in the mode the menu shows |
| Secure input is on (`IsSecureEventInputEnabled`, asked at activation and for every key: a password field has the keyboard, or an application has turned on secure keyboard entry, as a terminal does at a password prompt) | composes nothing, eats no key and sends nothing to the host, as in a Windows password field: the keys go to the application as typed. It can come on without a new activation; the next key then counts as one, and a composition under way is dropped, not committed. The mode stays, for when it is off again. In practice macOS gets there first: when secure input comes on it selects an ASCII input source itself, and it does not select tsubame again when secure input is off (seen on both runners), so this check is reached only when tsubame is selected again while secure input is on. On CI, once a window had had secure input on, macOS gave neither that window nor a later window of the same application back to the input method, even with tsubame selected; other applications got it. Whether a person's application behaves so after a password field is not known ([macos-testing.md](macos-testing.md)) |
| It stops being active, or the application ends the composition | commits what is shown |
| The user chooses a mode in the menu | switches to it; switching to 英数 commits what is shown |
| A candidate in the candidate window is clicked | chooses it |
| The host has stopped, or does not answer | as on Windows ([no unbounded wait](windows-frontend.md#no-unbounded-wait-and-no-thread)): the composition stays, keys typed meanwhile are added to it unconverted, and it is sent again to the next host, which the next lookup of the Mach service starts. With no host at all, keys go to the application unconverted |

**What an application says is checked.** One input method process serves
every application, and any of them can answer InputMethodKit's questions
with any values. The input method checks a selection, a length and a line
rectangle before it uses them
([`ClientValues.swift`](../crates/tsubame-imk/swift/ClientValues.swift)).
A selection or a length that overflows, is negative or lies past the end
is not used: the reconversion or Ctrl+Backspace then does nothing.
Offsets given to the core must fit 32 bits, and a rectangle that cannot
be one puts the candidate window under the mouse. Before the security
review of 2026-12-16, such values could end the input method, and with
it conversion in every application, until macOS started it again.

### Input modes

The bundle's `Info.plist` declares five modes, with the mode ids Apple's
own Japanese input uses, so that the system and applications treat them as
Japanese input:

| Mode | Input source | Mode id |
|---|---|---|
| ひらがな | `io.github.tattsun.inputmethod.tsubame.Japanese` | `com.apple.inputmethod.Japanese` |
| カタカナ | `….Katakana` | `com.apple.inputmethod.Japanese.Katakana` |
| 半角カナ | `….HalfWidthKana` | `com.apple.inputmethod.Japanese.HalfWidthKana` |
| 全角英数 | `….FullWidthRoman` | `com.apple.inputmethod.Japanese.FullWidthRoman` |
| 英数 | `….Roman` | `com.apple.inputmethod.Roman` |

Their names in the input menu are in `ja.lproj` and `en.lproj`
(`InfoPlist.strings`); their icons are drawn by
[`make-icons.swift`](../packaging/macos/make-icons.swift) when the bundle
is built.

### The input menu

Under the modes, the input menu has tsubame's own item, 「設定を開く…」,
which opens [the settings app](#the-settings-app) (the owner's decision of
2026-12-17). InputMethodKit asks the controller for the items each time
the menu opens (`menu()`, [`InputMenu.swift`](../crates/tsubame-imk/swift/InputMenu.swift))
and sends the chosen one's action to it. Private mode and clearing the
input history and what was learned (TSU-89) are to go above it.

* **Only the settings app in its own bundle.** Where the app is and what
  it is called come from the bundle's own `Info.plist`
  (`TsubameSettingsApp` and `TsubameSettingsID`, which `build-bundle.sh`
  writes from `ids.sh`), never from an application or the host: the app
  must be one directly inside `Contents/Helpers`, reached through no
  link, with that identifier, or nothing opens and the log says why
  ([`SettingsApp.swift`](../crates/tsubame-imk/swift/SettingsApp.swift)).
  The bundle's signature covers the `Info.plist` and the app.
* **Through Launch Services**, with
  `NSWorkspace.shared.openApplication(at:configuration:completionHandler:)`
  and the configuration as it is made (no arguments, environment or Apple
  event). Launch Services starts the app as the user's own application:
  its parent is launchd, and it runs in App Sandbox with its own
  entitlements, not as a child of the input method in the input method's
  sandbox. If it runs already, it comes to the front.
* **What the import check allows.** Until now no program of tsubame could
  start another one. The input method may now name `NSWorkspace` and that
  one selector, `openApplicationAtURL:configuration:completionHandler:`,
  and nothing else of the kind: NSWorkspace's other ways to open, launch
  or find an application (`openURL:`, `launchApplication…`,
  `URLForApplicationWithBundleIdentifier:`, ...), `LSOpen…`, Apple
  events, `NSTask`, `posix_spawn`, `exec…` and the like stay refused to
  it, and all of them to every other program (`LAUNCHERS` and
  `LAUNCHERS_ALLOWED_FOR` in
  [`check-macho-imports.py`](../scripts/check-macho-imports.py)).

### The candidate window

tsubame draws its own candidate window
([`CandidateWindow.swift`](../crates/tsubame-imk/swift/CandidateWindow.swift)),
in the input method's process, rather than InputMethodKit's
`IMKCandidates`:

* **Where**: under the phrase being converted, at the line rectangle the
  application reports for its first character
  (`attributes(forCharacterIndex:lineHeightRectangle:)`); above it if
  there is no room below; inside the visible part of the screen that
  rectangle is on, so that with two displays it opens on the one the text
  is on. An application that reports no rectangle, or one that cannot be
  one (not finite, inverted, taller than any screen or far from every
  screen), gets it under the mouse; the second kind is written to the
  system log. The application is asked only once the keys have paused for
  50 ms, never while a key is being handled: until it answers, the window
  stays where the application last said the composition is, and the
  window of a new composition appears with the answer. Asked while a key
  was being handled, Terminal sometimes took a second to answer and lost
  the keys typed meanwhile ([found on the way](#what-ci-checks)). An
  answer slower than 20 ms is written to the system log.
* **What**: the page of candidates the core sends, numbered 1 to 9, the
  selected one highlighted, and "position/total" under them; while
  typing, the suggestions, numbered only once one is selected. A click on
  an entry chooses it. The block of forms that ends every list of
  candidates (すべてひらがな to すべて小文字,
  [candidate-list.md](candidate-list.md)) has its labels at the right of
  their rows, in the secondary text colour and a size smaller; the core
  sends them with the page (`labels`, decoded in
  [`Reply.swift`](../crates/tsubame-imk/swift/Reply.swift)).
* **Look**: one panel for both, which never takes the keyboard focus from
  the application. It has the material of a menu, and the system's
  colours for text, secondary text and the selection, so that it follows
  light and dark mode and the accent colour.
* **VoiceOver**: the panel is a list labelled 変換候補, and each change of
  the selected candidate is announced ("ネコ、2番目"; an entry of the block
  with its label, "neko、すべて小文字、6番目").

CI checks on both runners that the window appears under the phrase in
the test window, and that Return commits the candidate selected in it;
then that ↑ from the first candidate goes to the block's last form, and
↑ again to the one above (both photographed).
Dark mode, two displays and VoiceOver have not been tried.

### Applications in App Sandbox

The security review of 2026-12-16 (M2) asked whether an application could
drive the input method with key events it makes itself and hands to its
own text input context (`NSTextInputContext.handleEvent`). Through the
suggestions it could then read what the user typed in other
applications, and through what it commits it could teach the host what
to offer everywhere. On Windows a program in an AppContainer gets no
suggestions and teaches nothing
([windows-frontend.md](windows-frontend.md#sandboxed-applications)):
there the text service runs inside the program.

**What CI found.** A test window made key events of its own
(`s a k a n a w o`, Tab), once outside App Sandbox and once in a copy
signed with App Sandbox, and handed them on in four ways. Given to its
input context (`NSTextInputContext.handleEvent`), put in its own event
queue (`NSApp.postEvent`) or given to its window (`NSWindow.sendEvent`),
they went into the text unconverted, with nothing marked, in windows
where typed keys were converted. Posted to its own process as Quartz
events (`CGEventPostToPid` with its own process id), they did not arrive
at all; the window has no permission to post events, which is likely
why. That was so on both runners. Every key the input method was
given named the input method's own process as the one that made it:
InputMethodKit makes the event again inside the input method. So the
input method could not tell an application's own keys from a person's by
the event, if they reached it.

**What was decided.** On macOS, applications in App Sandbox learn and
get history suggestions like any other application. The owner first
chose the Windows rule, and changed it on 2026-12-16 after the result
above, for three reasons:
- Keys an application makes itself do not reach the input method, in
  any of the four ways CI tries (above).
- The other known ways to make keys that reach the input method need a
  permission the user gives, such as Accessibility, which lets a program
  post key events (CI's `type-keys` has it on the runners). That
  permission already lets the program read every key the user types, in
  every application, so the suggestions would tell it nothing more.
- Safari, Mail, Notes and TextEdit run in App Sandbox (TextEdit and
  Safari were seen sandboxed on the runners), as every application from
  the App Store does. The Windows rule would take learning and
  suggestions away from most everyday typing on a Mac.

So the input method treats every application alike, and does not ask
whether one is sandboxed. Secure input is not affected: while it is on,
nothing is composed, learned or sent to the host
([above](#the-input-method)).

**What a test cannot rule out.** The part of InputMethodKit that talks
to the input method runs inside the application's process: the
application's text input context holds the connection to the input
method's process and sends the keys on it. Code in the application could
send messages on that connection itself, past the text input context,
through interfaces Apple does not publish. A test that uses only the
public APIs cannot show that this is impossible, and CI's does not try.
If it worked, the input method could not tell those keys from a
person's (above).

**The guard.** CI keeps the test, in `ci-typing.sh`'s step "applications
that type into the input method themselves". It fails if an
application's own keys reach the input method in any of the four ways,
in App Sandbox or outside it: if anything is composed, or anything but
the letters as they were made goes into the text. It then says why that
matters: the decision above rests on it and has to be made again. The same step checks that
the host learns in the sandboxed window and suggests there the phrase
committed in the other one.

## How the input method reaches the host

App Sandbox lets a process connect to a Unix socket only inside its own
container or an app group container. The host's socket is in the user's
temporary directory, and the sandbox refuses it (checked). An app group
container was not chosen: its name starts with the Team ID of the
developer account that signs the application, which this public
repository does not hold, and the socket's path there would depend on the
length of the user's home directory, while a socket address holds 103
bytes.

Instead the host also serves a **Mach service**, declared by the launchd
job that runs it (`MachServices`). launchd keeps the name in the user's
graphical login session and starts the host when the name is looked up.
The input method's entitlements allow it to look up exactly that name
(`com.apple.security.temporary-exception.mach-lookup.global-name`); no
other is needed.

1. The input method sends a message to the service: `{tsubame: 1}`, the
   version of this exchange.
2. XPC has checked the sender's code signature before the host sees the
   message ([Signing](#signing)); a sender that is not tsubame's input
   method or the host's own `status` command gets no answer at all. The
   host checks that the sender is the same user in the same login session
   as itself (`xpc_connection_get_euid`, `xpc_connection_get_asid`) and
   not its own inference process (by its process id), and only then the
   version. It makes a new socket pair, keeps one end as a connection like
   one accepted on its socket, and answers with the other:
   `{socket: <descriptor>}`. A sender it refuses gets `{refused: <reason>}`
   and nothing else, and its connection is cancelled.
3. XPC has checked the service's code signature before the input method
   reads the reply: tsubame's engine host, the build whose hash is in the
   bundle. The input method checks the service's process the same way as
   the host checked it, then the socket's other end with
   `LOCAL_PEERTOKEN`, exactly as it would check the host behind the
   socket, and that this is the process that answered. Then it speaks the
   ordinary protocol over it.

The connection is on the ordinary endpoint, with the ordinary rules: the
input method is tsubame's own program, not an application's. (The
sandboxed endpoint exists for Windows, where the text service runs inside
every application, sandboxed ones included. On macOS the input method is
a process of its own, which no application's sandbox reaches.
Applications give it keys through the text input system, and keys an
application makes itself did not get there in any of the four ways CI
tries ([above](#applications-in-app-sandbox)).)

The request is made in a thread of its own. Connecting waits only as long
as the caller allows (the link's connect deadline, a few milliseconds to
keep typing fluid; the input method's is 50 ms); an answer that comes
later is kept for the next attempt, and a request with no answer after
two seconds is given up.

In a release the first answer in a process comes late: both ends check
the other's Developer ID signature, which took 0.44 s on macOS 15 and
0.10 s on macOS 26 in release.yml's first macOS try (2026-12-19; 5 ms in
a development build, whose requirement is a code hash). The host closes
a connection that has not greeted it within two seconds, and the input
method's next attempt came with the next key, 5 s later in that try: it
found the connection closed and the host no longer counted as on its
way, so `n` and `i` of `nihongo` went to TextEdit as they were
(`ni本ご`). Since then:

* an answer is kept for at most a second
  (`tsubame_ipc::transport::LATE_ANSWER_KEPT_FOR`, shorter than the host's
  handshake deadline, which a test checks); an older one is dropped and
  the service asked again, which takes milliseconds once the signatures
  have been checked in the process;
* while a host is on its way and not connected, with nothing composed,
  the core asks to be polled every 100 ms (`CONNECT_POLL_MS`) for as long
  as the link counts the host as coming (three seconds), so the answer is
  taken when it comes, not at the next key. The Swift layer goes on
  polling for it after a client is left, and with no client.

**Who else could take the name.** Only a launchd job of the same user, in
the same login session, can declare it, but any program of the user can
load one: unload tsubame's agent (`launchctl bootout`) and load its own
under the same name. That program would get every key typed through
tsubame, which macOS otherwise keeps from it until the user grants it
Input Monitoring (security review of 2026-12-16, M1). So the input method
takes a connection only from tsubame's engine host, by its code signature
([Signing](#signing)), and a program in tsubame's place gets nothing from
it: conversion stops, and keys go to the application unconverted. The
other way round, the host gives a connection only to tsubame's input
method and its own `status` command, so an application in App Sandbox
that gave itself the entitlement to look the name up is refused too (N3
of the same review). This changes [the rule](ipc-security.md#the-rule)
for macOS only.

Code: `crates/tsubame-ipc/src/transport/unix/service.rs` (both sides),
`Endpoint::with_service`, and `tsubame-host serve --mach-service <name>`.

## The launchd agent

The host runs as a launchd agent of the user, `io.github.tattsun.tsubame.host`
([`ids.sh`](../packaging/macos/ids.sh) holds the names). Its property list,
as [`agent.sh`](../packaging/macos/agent.sh) writes it:

| Key | Value | Why |
|---|---|---|
| `ProgramArguments` | `tsubame-host serve --quiet --mach-service <label>` | the dictionary (`Contents/Resources/tsubame.dic`) and the model (`Contents/Resources/models/`) are found in the bundle the host is in; no log, as on Windows |
| `MachServices` | the label | the name the input method looks up |
| `RunAtLoad` | true | started at login, so that the first key typed does not wait for the dictionary |
| `ProcessType` | `Interactive` | what is typed waits for it: launchd does not hold it back as a background job |
| `LimitLoadToSessionType` | `Aqua` | only in the graphical login, not in an SSH session |
| `KeepAlive` | not set | a host that has stopped is started again by the next lookup, whatever stopped it |

launchd starts a job at most once in ten seconds. A host that dies within
ten seconds of its start is started again ten seconds after that start:
10.1 to 10.2 s in the test that kills it a moment after starting it.

By hand: `packaging/macos/agent.sh install [<tsubame.app>]` writes
`/Library/LaunchAgents/io.github.tattsun.tsubame.host.plist`, owned by
root (it asks for an administrator's password), and loads it for the
user (`launchctl bootstrap gui/<uid>`); other users get it at their next
login. `agent.sh status` and `agent.sh uninstall` do what they say. A
list an earlier version wrote into `~/Library/LaunchAgents` is removed.
`launchctl bootout gui/$(id -u)/io.github.tattsun.tsubame.host` stops it
from any shell of the user, an SSH login included. The list is in a
folder only an administrator can change, so a program of the user cannot
change what the agent runs; it can still unload the agent and load a job
of its own under the name, which the signature checks refuse
([above](#how-the-input-method-reaches-the-host)). An installer writes the
same list: `agent.sh plist <tsubame-host>` prints it.

## The inference process

The engine host starts `tsubame-infer` from the bundle
(`Contents/MacOS/`) when the bundle has a model in
`Contents/Resources/models/`, and the neural lane is on, as on Windows
([architecture.md](architecture.md#the-neural-lane-in-the-host)). The
host hands it the model and a pipe, both already open, an empty environment and `/` as its working
directory. The program closes every other descriptor, applies the
system's pure-computation sandbox to itself (`sandbox_init`), lowers its
priority and forbids core dumps, and only then reads the model
([ipc-security.md](ipc-security.md#the-inference-process)). If the
sandbox cannot be applied, it does not run, and the host converts
without the lane. `agent.sh status` (`tsubame-host status`) shows the
lane, the model, and what was taken away:

```text
  neural lane         ready
    model             zenz-v3.2-small
    inference process 5385; taken away: no files, no sockets, no child processes, low priority, no core dump
```

**Asked of the kernel, from outside.**
[`check-inference.sh`](../packaging/macos/check-inference.sh) asks macOS,
with `sandbox_check` (in libSystem; the call the system's own sandbox
tools use), what each process of the installed bundle may do, once the
typing test has run through it. The answers, the same on both runners:

| Operation | Inference process | Engine host | Input method |
|---|---|---|---|
| has a sandbox | yes | no | yes (App Sandbox) |
| read a file of the user's; the user data folder | denied | allowed | denied |
| read the dictionary; the model | denied | allowed | allowed |
| read `/etc/hosts`; examine `/` | denied | allowed | allowed |
| write a file of the user's | denied | allowed | denied |
| create a file in a temporary folder | denied | denied (no sandbox; the kernel's answer, not explained) | denied |
| connect out, accept, bind; make a socket | denied | allowed | denied |
| fork | denied | allowed | allowed |
| look up a Mach service: the host's, the preferences daemon's, the window server's | denied | allowed | allowed |

The kernel answers no question about starting a program in place
(`process-exec`: "Invalid argument", for every process), so it is not
asked; the test from inside tries it. The host's and the input method's
columns are the control: the same questions get other answers there, so
the inference process's denials are its sandbox's.

**Tried from inside.** `tsubame-ipc`'s
[`tests/worker.rs`](../crates/tsubame-ipc/tests/worker.rs) starts a
worker that locks itself down as the inference program does, then tries:
reading a file of the user's and one every user may read, listing and
writing in a folder, examining a file, connecting to a TCP listener on the
loopback interface, listening, making and sending a UDP datagram,
starting a process, becoming another program, and looking up Mach
services: the host's own (the step runs while the agent the typing test
installed serves it), the preferences daemon's, the DNS service's and the
URL session daemon's, as an XPC connection to one looks it up. On both
runners every one is refused, nothing reached the listener, and the
restrictions reported are all five (files, sockets, processes, priority,
core dumps). Without the lockdown, the same worker does all of them, and
finds the host's service and the preferences daemon's.

**Checked by the program itself.** After applying the sandbox, the
inference program asks the kernel whether it is sandboxed and tries to
examine the root folder; unless the answer is yes and the attempt fails,
it does not run, as the Windows program checks its own token.

**Memory.** macOS enforces no limit on a process's memory that a program
can set (`RLIMIT_DATA` does not hold for mapped memory), so the host looks
at the inference process's footprint every 100 ms and ends it past a
gigabyte, the limit on the other systems ([ipc-security.md](ipc-security.md)).
The footprint is the memory the process has written to, compressed or
not; the model, a mapped file, does not count. `tests/worker.rs` has a
worker take 64 MiB more every 50 ms and write to it: it must be ended
before it holds twice the limit. On both runners it was ended holding
1024 MiB, at the limit.

**What it costs**, on CI's runners (Apple M1, virtual, three cores; the
model on the processor, one thread), measured with `tsubame bench typing
--through-host` and the bundle's own programs:

| | macOS 15 | macOS 26 |
|---|---|---|
| until the lane is ready, first start (of which: hashing the model, loading it) | 1.18 s (571 ms, 149 ms) | 918 ms (415 ms, 90 ms) |
| the same, second start | 972 ms | 918 ms |
| memory when ready: inference process; engine host (a dictionary of 13 entries) | 169.0 MiB; 3.3 MiB | 167.9 MiB; 3.2 MiB |
| key to verified result, median; 95th percentile | 22.0 ms; 38.3 ms | 18.7 ms; 33.8 ms |
| the same, one key every 120 ms | 24.4 ms; 56.7 ms | 25.6 ms; 44.8 ms |
| the same, with two busy threads beside it | 48.2 ms; 120.2 ms | 31.9 ms; 87.7 ms |
| processor time per key typed, one key every 120 ms: inference process; engine host | 14.8 ms; under 0.5 ms | 13.5 ms; under 0.5 ms |
| one key through the host, median, lane idle; lane verifying | 17 µs; 63 µs | 30 µs; 57 µs |
| longest verification (the limit is 500 ms) | 162 ms | 123 ms |
| after the typing test (24 verifications): inference process resident, processor time | 141 MB, 1.7 s | 149 MB, 1.5 s |

The runners are shared virtual machines: an earlier run of the same
programs took up to twice as long (2.04 s to the first start on macOS 26,
100 ms at the 95th percentile). A Mac of a person's own is to be measured
([macos-testing.md](macos-testing.md)). The model adds 70 MiB to
the bundle (79 MB in all) and the testers' package is 96 MB with the full
dictionary.

## The settings app

`tsubame.app/Contents/Helpers/tsubame Settings.app`, 「tsubame の設定」 in
Japanese: a window that shows and changes what the host keeps, as the
Windows settings program does (TSU-84).

* **Its pages** are the Windows program's that apply on a Mac, in the
  same order and with the same texts: 全般, キー操作, 入力, サジェスト,
  辞書と学習, 覚えたこと, 安全のしくみ, 言語モデル, 更新 (`MAC_PAGES` in
  `crates/tsubame-settings/src/settings.rs`). Where a Windows text would
  be wrong on a Mac, `text.rs` has the Mac's own (the `*_on` functions):
  no access keys or Windows programs, the safety page about App Sandbox
  and password fields (and not the Windows line about sandboxed apps),
  the 更新 page saying how to install a new version. Its buttons open the
  Windows program's other windows that apply: 単語の登録, the 辞書ツール
  (search, change, delete), 辞書の取り込み (a file another input method
  or macOS exported) and the lists of 覚えたこと (search, forget), each a
  window of its own. Its tests check that what the Mac shows
  names nothing of Windows and follows the wording rule. What the Windows
  program has and this one has not yet:
  [parity.md](parity.md#8-environments-on-macos).
* **Its shape**: a SwiftUI window
  (`crates/tsubame-settings-macos/swift/`) over a Rust core
  (`crates/tsubame-settings-macos`), the input method's pattern. The core
  holds the connection to the host and the Windows program's model of the
  settings (`tsubame_settings::Settings`; for the other windows
  `DictionaryTool`, `WordForm`, `Import` and `LearnedList`), and gives the window
  each page as JSON; the window sends back what the user switched or
  chose, by the item's id, and the rows it means by their place. A list
  of what was learned is read only while its window is open, and the core
  forgets it when the window closes. Calls to the core run one at a time, off the main thread
  (each may wait up to 10 s for the host). Its tests run against a host
  in the test's process (`tests/through_host.rs`, on Linux too).
* **Where it is.** Inside the input method's bundle, in `Contents/Helpers`,
  one of the two places Apple names for a bundle's helper apps
  ([Placing content in a bundle](https://developer.apple.com/documentation/bundleresources/placing-content-in-a-bundle)).
  It goes everywhere the bundle goes, and nothing else changes:
  `sign-bundle.sh` signs it inside out before the bundle, the bundle's
  signature covers it, one notarization covers both, and the installer
  package installs what is in the bundle (TSU-85). It always has the host
  it was built with: like the input method it requires the host's code
  hash, which `sign-bundle.sh` writes into its `Info.plist`; an app next
  to the bundle could be left at another version than the host, and would
  then refuse it. Against it: an app inside another bundle is not in
  `/Applications` or Launchpad, where people look for one; the input
  menu's 設定を開く… opens it ([the input menu](#the-input-menu)).
* **What it may do.** App Sandbox, with the host's Mach service as its
  only exception (one name, as the input method has it), and read access
  to the one file the user chooses in the import window's open panel
  (`com.apple.security.files.user-selected.read-only`): the core reads it
  at once while the window holds the panel's grant, and keeps its entries,
  not the file. No entitlement for the network, and none to write a file:
  everything else goes through the host. Its bundle identifier is
  its code signing identifier, `io.github.tattsun.tsubame.settings`
  (`TSUBAME_SETTINGS_ID` in `ids.sh`), which the host accepts
  (`client_requirement` in `signing.rs`, whose tests keep it equal to
  `ids.sh`); it requires `host_requirement(..)` of the service, with the
  hash. It shows where the data folder is from the user's home folder
  (App Sandbox points `HOME` at its container) and opens nothing there.
* **Why SwiftUI** (a decision; it is a new framework for tsubame): it is
  part of macOS, so no code from outside Apple comes with it. It gives
  the look of System Settings (a sidebar of pages, grouped forms,
  switches, menus) in about four hundred lines of Swift, with VoiceOver,
  keyboard navigation and the light and dark appearances from the
  system. Everything used is in macOS 15. AppKit alone would take
  several times the code for the same window, every line of it tsubame's
  to keep accessible. The import check allows SwiftUI to the settings app
  alone, so the input method, which sees every key, links nothing new.
  The cost: SwiftUI draws differently between macOS versions, so CI
  photographs every page on macOS 15 and 26. The window uses no `Link`,
  `openURL`, `NSWorkspace` or URL loader, which the import check refuses
  to it (and to every program of tsubame but the one call of the input
  method's [above](#the-input-menu)): the 更新 page shows the site's
  address as text. It has no application delegate either: conforming to
  `NSApplicationDelegate` puts the names of all the protocol's methods in
  the program, among them `application:openURLs:` and one about CloudKit,
  which the check refuses as it would a call (first CI run of the app).
  The app quits when its window closes because that window is its first
  scene, and a notification tells it when it comes to the front. And its
  views use no `.tag(_:)`: in the macOS 26 SDK, `tag` returns a type that
  depends on the version of macOS it runs on, so the compiler adds a
  check of the version (`__isPlatformVersionAtLeast`), and the linker
  takes the one in the Rust standard library inside the core, which
  calls `dlopen` (the import check refused it on the macOS 26 runner; the
  linker's `-why_live` showed the chain). The rows of the sidebar and the
  choices of a menu are tagged by their `ForEach` ids instead.
  The import window's open panel names the file types it offers with
  `UTType` (plain text and property lists), which comes through the Swift
  overlay `libswiftUniformTypeIdentifiers` that the input method links
  too: no framework beyond SwiftUI.
* **Opening it**: 設定を開く… in the input menu, while tsubame is
  selected ([the input menu](#the-input-menu)); or
  `open "/Library/Input Methods/tsubame.app/Contents/Helpers/tsubame Settings.app"`,
  or the Finder.

## The bundle

```text
tsubame.app/Contents/
    Info.plist                    the input method's, with its five modes
    MacOS/tsubame                 the input method, in App Sandbox
    MacOS/tsubame-host            the engine host
    MacOS/tsubame-infer           the inference program
    Resources/tsubame.dic         the dictionary
    Resources/models/<model>.gguf the language model, if installed
    Resources/*.tiff              the modes' icons
    Resources/{ja,en}.lproj/      the names of the input method and its modes
    Helpers/tsubame Settings.app/ the settings app, a bundle of its own
        Contents/Info.plist       its identifier, and the host's code hash
        Contents/MacOS/tsubame-settings
        Contents/Resources/{ja,en}.lproj/  its name (「tsubame の設定」)
```

* **Building**: [`build-bundle.sh`](../packaging/macos/build-bundle.sh)
  `<folder> --dict <file> [--model <file> [--infer <program>]]` builds the
  Rust parts for `aarch64-apple-darwin` with macOS 15 as the deployment
  target. With `--model` and no `--infer` it builds the inference program
  too: llama.cpp on the processor, without Metal or OpenMP, with Apple's
  Accelerate for some vector operations, for the M1's instruction set
  (`TSUBAME_LLAMA_CPU=baseline`), and every object of llama.cpp is checked
  to need no macOS newer than 15. It compiles the Swift layer against the
  core's static library
  (with `-dead_strip`, see [What CI checks](#what-ci-checks)), draws the
  icons and writes `Info.plist` from
  [`Info.plist.in`](../packaging/macos/Info.plist.in).
  [`sign-bundle.sh`](../packaging/macos/sign-bundle.sh) `<app> [identity]`
  signs every program with its own entitlements file and the hardened
  runtime, inside out, then the bundle: ad hoc by default, with a
  Developer ID when one is named ([Signing](#signing)). It asks the host
  what kind of build it is, then leaves the signing to
  [`sign-programs.sh`](../packaging/macos/sign-programs.sh), which runs no
  program of the bundle, as a release's signing must. The installer
  package ([macos-installer.md](macos-installer.md)) puts the signed
  bundle into `/Library/Input Methods`.
* **Trying it by hand**: [`install.sh`](../packaging/macos/install.sh) and
  [`uninstall.sh`](../packaging/macos/uninstall.sh) put the bundle into
  `/Library/Input Methods` and the agent into `/Library/LaunchAgents`,
  owned by root, with an administrator's password
  ([macos-testing.md](macos-testing.md)). A program of the user cannot
  change them there; in the user's own Library it could replace the
  programs or the agent's property list.

* **Names**: [`packaging/macos/ids.sh`](../packaging/macos/ids.sh). The
  bundle's identifier contains `.inputmethod.`, which macOS requires of an
  input method.
* **Entitlements**: one file per program in `packaging/macos/`. Only the
  input method and the settings app have any.
* **Signing**: [below](#signing).

## Signing

[`sign-programs.sh`](../packaging/macos/sign-programs.sh) (through
[`sign-bundle.sh`](../packaging/macos/sign-bundle.sh) for a build of one's
own) signs every program with its own entitlements file and the hardened
runtime, ad hoc signatures included, under its own identifier
([`ids.sh`](../packaging/macos/ids.sh)):

| Program | Code signing identifier |
|---|---|
| `tsubame`, the input method | `io.github.tattsun.inputmethod.tsubame`, its bundle identifier |
| `tsubame-host` | `io.github.tattsun.tsubame.host` |
| `tsubame-infer` | `io.github.tattsun.tsubame.infer` |
| `tsubame-settings`, the settings app | `io.github.tattsun.tsubame.settings`, its bundle identifier |

**What each end of the Mach service requires of the other**, checked by
XPC (`xpc_connection_set_peer_code_signing_requirement`; the requirements
are in `crates/tsubame-ipc/src/transport/signing.rs`):

| | A release (built with `TSUBAME_TEAM_ID`) | A development build |
|---|---|---|
| The host, of the program that asks | signed by Apple's chain for the team, as the input method, the settings app or the host | signed as the input method, the settings app or the host (any signature, ad hoc included) |
| The input method and the settings app, of the service | signed by Apple's chain for the team, as the host, with the hash of the host's code in their `Info.plist` | signed as the host, with the hash of the host's code in their `Info.plist` |

The hash: once `sign-programs.sh` has signed the host, it writes the host's
code directory hash into `Info.plist` (`TsubameHostCodeHash`), and into
the settings app's, then signs the settings app and last the bundle,
whose signature covers both. A program signed ad hoc under
the host's identifier has other code, and another hash. A development
build of the input method without the hash does not start its core. The
host's `status` command is the host's own program, which the host
accepts; the inference program is accepted at neither end.

**The Team ID is not in the repository.** It is given when a release is
built, `TSUBAME_TEAM_ID=<team> packaging/macos/build-bundle.sh ...`, and
checked to be ten upper-case letters and digits when the Rust code is
compiled. Without it the build is a development build: CI's, the testers'
package, a build of one's own. `tsubame-host signing` says which kind a
build is and prints both requirements; the host's log says it too, when it
starts serving the Mach service.

**A release**:

1. `TSUBAME_TEAM_ID=<team> packaging/macos/build-bundle.sh <folder> --dict
   <file> --model <file>`.
2. `packaging/macos/sign-programs.sh <folder>/tsubame.app <Developer ID
   Application identity> <team>`. It refuses a bundle whose host, input
   method or settings app was not built for that team, read from their
   files as in step 3, and it signs ad hoc only what is given as built for
   no team (`- none`): a team build signed ad hoc has a host that would
   not meet its own input method's requirement. `sign-bundle.sh
   <folder>/tsubame.app "<identity>"` does the same for a build of one's
   own, after asking the host which team it was built for.
3. [`check-release.sh`](../packaging/macos/check-release.sh)
   `<folder>/tsubame.app <team>`: every program signed with the team's
   Developer ID, with the hardened runtime and a secure timestamp, under
   its identifier, the settings app's included; the programs built for
   the team; the hash in both `Info.plist` files the host's; the
   entitlements exactly the files'. It refuses
   a development build, with each reason; CI runs it on its own bundle and
   requires the refusal, among the reasons that the host and the input
   method were built for no team. Whether a program was built for the team
   is read from its file, which holds the words of a team build's
   requirement and the Team ID; no program of the bundle is run, so the
   check can run beside the signing credentials. The programs put the
   requirement together when they run, so the two are apart in the file
   and are looked for one by one.
   `build-release.sh` runs it on the unsigned team build and requires that
   it finds no program built otherwise, so the check is tried on every
   release build and every night, without a certificate.
4. The installer package around it, both packages signed with the
   Developer ID Installer identity, notarized and stapled.

For a published release, the release workflow does step 1 (with the Team
ID from a repository variable) and
[`scripts/release-sign-macos.sh`](../scripts/release-sign-macos.sh) does
the rest, from the workflow's attested files: the release workflow runs
it in `macos-sign`, after the owner's approval
([release.md](release.md#macos)), and the owner's
[`scripts/sign-macos.sh`](../scripts/sign-macos.sh) runs it on the
owner's Mac when CI cannot finish the Mac part. `macos-try` then installs
the signed package and types through it. So a development build
cannot be signed with a Developer ID, and cannot be notarized. Every night
CI builds the release files with a stand-in Team ID and signs them with
self-signed stand-ins for the team's identities
([`release-stand-in-apple.sh`](../scripts/release-stand-in-apple.sh)),
everything but notarizing;
[macos-testing.md](macos-testing.md#a-release-signed-with-the-developer-id)
lists what to check with a signed one.

## Decisions

Proposed with the first pull requests, and accepted by the owner on
2026-12-16.

* **macOS 15 (Sequoia) and later.** Apple's security releases from
  September to December 2026 are for macOS 15, 26 and 27; the last one for
  macOS 14 was 14.8.9, on 6 August 2026
  ([Apple security releases](https://support.apple.com/en-us/100100)).
  GitHub's oldest macOS runner is macOS 15, so it is the oldest version CI
  can test. The current Xcode builds for macOS 12 and later; nothing in
  tsubame needs more than 15 so far.
* **Apple silicon only, for the beta.** macOS 27 runs only on Apple
  silicon, and macOS 26 is the last release for Intel Macs. The runners
  that test tsubame are Apple silicon, and the neural lane's speed on an
  Intel Mac's processor has not been measured. A universal build would
  double the build of the inference program. Apple recommends universal
  binaries ([parity.md](parity.md#macos)); Intel Macs on macOS 15 and 26
  can be added later (GitHub has Intel runners for both).
* **The input method finds the host through its Mach service**, as above.
* **macOS stays out of pull-request CI for now.** Hosted macOS runners are
  often not available (on 2026-12-16 one of the two jobs of a run waited
  more than ten minutes for one), and a run of the `frontend` job
  takes about seven minutes on each. A pull request that changes macOS
  code links an on-demand run of it (`gh workflow run macos.yml --ref
  <branch> -f only=frontend`); the whole of `macos.yml` runs every night.

Decided by the owner after the security review of 2026-12-16:

* **Applications in App Sandbox learn and get suggestions**, like any
  other application, unlike Windows' AppContainers. The reasons, and the
  CI test that guards them, are [above](#applications-in-app-sandbox).

Decided by the owner on 2026-12-17:

* **The input menu opens the settings app**, with an item 設定を開く…
  that calls NSWorkspace from the input method, with no change to the
  protocol. The import check allows that one call and nothing more
  ([the input menu](#the-input-menu)).

## What CI checks

The `frontend` job of `macos.yml`, on macOS 15 and macOS 26, every night
and on demand (`-f only=frontend`):

| Check | What it shows |
|---|---|
| Unit tests of the Mach service (`tsubame-ipc`, `transport::unix::service`) | a request gets one end of a socket pair, the host the other, both pass the peer check, the descriptor is not inherited by programs started later, and the client learns the host's process id; a sender of another login session or version gets nothing; a sender whose code signature does not meet the host's requirement gets nothing, and the host records one refusal for a run of them; a service whose signature does not meet the client's requirement, or whose code hash is another, is not used; the release's and the development build's requirements parse; a name nobody serves is "not running" |
| `tsubame-ipc/tests/service_macos.rs` | a host told to serve a name launchd does not keep for it says so once and serves its socket; a frontend asking a name nobody serves finds no host |
| `tsubame-host/tests/launchd.rs` (with `TSUBAME_TEST_LAUNCHD=1`) | run again from a copy of itself signed as the input method, with a copy of the host signed as sign-bundle.sh signs it: a launchd job in the runner's graphical login session serves its Mach service and its socket from one host; killed, the host is started again by the next lookup (about ten seconds later, launchd's limit); the host's `status` command gets an answer through the service, and the same program signed only by the linker is refused and logged; a job of the same name whose program has the host's identifier and other code, and one with another identifier, are refused by a frontend ("not signed as tsubame's engine host"); an answer the host has given up on is not used: with the host stopped (`SIGSTOP`) while it is asked, the answer comes after the frontend stopped waiting (50 ms, as the input method's), the host closes that connection when its handshake deadline has passed ("no handshake in time" in its log), and the next attempt connects through a new answer |
| [`check-sandbox.sh`](../packaging/macos/check-sandbox.sh) | a program in a bundle signed ad hoc with the input method's entitlements, under an identifier of its own, runs in App Sandbox, may look the Mach service up, and is refused by the host for its signature (the host's log says so); it is refused the host's socket and a TCP listener on the loopback interface, both of which are reached from outside the sandbox; whether the inference sandbox can be applied inside App Sandbox (it cannot) |
| The bundle: [`build-bundle.sh`](../packaging/macos/build-bundle.sh), [`sign-bundle.sh`](../packaging/macos/sign-bundle.sh) | the input method compiles with the runner's Xcode (warnings are errors), each program is signed under its identifier, the host's code hash is in `Info.plist` and is the host's after the bundle is signed, and the signature verifies; `tsubame-host signing` says it is a development build, and [`check-release.sh`](../packaging/macos/check-release.sh) refuses it as a release |
| `crates/tsubame-imk/swift-tests` | what the input method makes of what an application says, in Swift alone: a selection or a length that overflows, is negative or lies past the end is refused, the offsets given to the core fit 32 bits, and a line rectangle that is not finite, is inverted, is taller than any screen or is far from every screen is replaced by the mouse's place, with the candidate window then inside the screen; and where the settings app is (`SettingsApp.swift`): found in `Contents/Helpers` as `Info.plist` says, and not for a path that leaves it, an app reached through a link, a missing app or one of another identifier; the core's reply decoded with and without the labels of the block of forms, and what VoiceOver is told of a labelled entry (`Reply.swift`) |
| [`check-macho-imports.py`](../scripts/check-macho-imports.py) `--cross-check --minos 15.0` | the counterpart of the Windows import check: each program, the settings app included, known by its place in the bundle (a file of the same name elsewhere gets no allowance), links only the libraries on its list (exact names; the Swift runtime by pattern, since Xcode 16.4 and 26 link ten different overlays), imports no networking function or class (getaddrinfo, NSURLSession, Network.framework, CFSocket, ... ), names none in its bytes (Foundation's loaders of a URL, `Data(contentsOf:)` among them, Apple events and scripts, `osascript`, `nscurl`, `NSTask` included), and needs no macOS newer than 15.0; the input method and the settings app import nothing that starts a program or loads code at run time (`fork`, `exec…`, `posix_spawn`, `system`, `popen`, `dlopen`); no program names a way to have another program started or opened (NSWorkspace and its selectors that open, launch or look up an application, `LSOpen…`, Apple events), except the input method's one call that opens the settings app ([the input menu](#the-input-menu)); and only the settings app links SwiftUI; what the script reads agrees with `otool -L` and `nm -u`. Its examples run on Linux with the other self-tests |
| [`check-entitlements.py`](../packaging/macos/check-entitlements.py), run by `sign-programs.sh` after every signing (the bundle's, the package's and the release's) | each program carries exactly the entitlements of its file in `packaging/macos/`, nothing missing and nothing added: a signature verifies whatever it was given |
| The input method's sandbox, after the typing test (`ci-typing.sh`, `check-inference.sh`) | the input method that was typed through has the container App Sandbox makes at its first start, and the kernel says it runs in a sandbox |
| The host with IP networking refused | the bundle's host, run under a Seatbelt profile (`sandbox-exec`) that refuses IP networking, is typed through by the benchmark, and macOS logs no refusal of it; the same profile refuses a connection to a listener on the loopback interface, which is made without it. Without the lane: a sandboxed process cannot put the inference program's sandbox on it |
| [`ci-typing.sh`](../packaging/macos/ci-typing.sh) | the bundle installed by `install.sh` into `/Library/Input Methods`, owned by root, with the agent in `/Library/LaunchAgents`, then registered, enabled and selected through the Text Input Sources API, for the runner's user (the input method then reaches the host through the service, both ends checking signatures). Asked to enable the copy in `/Library`, macOS opened System Settings and asked nothing, on both runners, so the test then registers the same signed bundle copied to `~/Library/Input Methods`, where macOS asks and the test allows, and the result says so (macOS then started the input method from `/Library` on both runners); `install.sh`'s pattern for the input method's process (in `/Library`) finds it, and not the command-line tool of the same name; `nihongo`, Space, Return typed as key events into TextEdit (read back through the Accessibility API) and into a test window of its own that also records the marked text; in that window, `neko`, Space, Space opens the candidate window under the phrase (its position compared with the phrase's) with the second candidate selected, and Return commits it (ネコ with the test dictionary, which the host's status tells by its size; with another, such as Mozc's in a release, an entry other than the first, 猫); each of these steps is checked against what it added to the window, so that one that went wrong does not fail those after it; `neko`, Space and ↑ goes to the block of forms at the end of the list (`neko`, すべて小文字) and ↑ again to `Neko`, each photographed (`candidate-forms`), and Return commits `Neko`; 英数 switches to the system's Latin input source and `abc` goes in as it is, かな switches back; `nihongo`, Space, Return into Terminal's shell, which then runs 日本語 as a command (so it was committed), and into a text area of a page in Safari and in Google Chrome (where the runner has it), read back from the window's title, which the page keeps equal to the text area and marks while it is being composed; a second test window, which answers the question of where the text is after a second when it comes while the window handles a key (as Terminal did when it lost keys), gets `nihongo`, Space, Return within 3 s, typed 50 ms and then 150 ms from key to key, and is never asked that while it handles a key; with `-f terminal_rounds=N`, N more rounds of typing into Terminal, each after TextEdit came to the front, half of them at 50 ms and half at 150 ms from key to key; a third test window, which answers every question of where the text is with a rectangle that cannot be one and the questions of the selection during Ctrl+Shift+R (reconversion) with selections that cannot be one: the input method must stay the same process and convert what is typed next; a fourth, which turns two more with secure input on, one with it on before its window opens and one that turns it on in the middle of a composition (with `SIGUSR1`), each selecting tsubame again while it is on and saying whether macOS let it: while it is on, keys must reach the window as typed, nothing may be marked, and the host's counts of what it learned and of the input history must not change; then 設定を開く…, chosen in the input menu through the Accessibility API while a test window is in front with tsubame selected: it must start the settings app of the bundle the input method runs from, with launchd as its parent, and a window with a page's title, photographed, with the open menu before it (the item highlighted with the arrow keys); a screenshot of each window. Each application's part stops after 90 s (Chrome's after 150 s) |
| `tsubame-ipc/tests/worker.rs`, after the typing test (with `TSUBAME_TEST_HOST_SERVICE`) | the inference program's lockdown, tried from inside a worker: files, sockets, processes, becoming another program and Mach lookups (the installed host's service included) refused, all five restrictions reported; without it, all allowed, and the host's service found; a worker that takes ever more memory is ended before twice the limit ([above](#the-inference-process)) |
| `ci-typing.sh`, applications that type into the input method themselves | M2's guard ([above](#applications-in-app-sandbox)): a test window outside App Sandbox and a copy signed with App Sandbox each make key events of their own (`s a k a n a w o`, Tab) and hand them on in four ways: to their input context (`NSTextInputContext.handleEvent`), to their own event queue (`NSApp.postEvent`), to their window (`NSWindow.sendEvent`), and as Quartz events posted to their own process (`CGEventPostToPid`). In both, in every way, those keys must not reach the input method: nothing may be composed, and only the letters as made may go into the text; if they do, the step fails and says that the decision on applications in App Sandbox rests on it. Outside App Sandbox, a phrase typed first with key events must be learned (the host's counts rise), so that the window's own keys would find it among the suggestions. In App Sandbox, typed keys must be converted and learned, `sakanawota`, Tab must select that phrase from the suggestions, and the copy's App Sandbox container must exist |
| `ci-typing.sh`, a host whose answer comes late | what a release's first connection meets ([How the input method reaches the host](#how-the-input-method-reaches-the-host)), in any build: the input method is ended and the host stopped (`SIGSTOP`); a new test window starts a new input method process, whose question to the Mach service shows in the system log; 0.5 s later the host goes on (`SIGCONT`), so its answer comes after the input method stopped waiting; nothing is typed for 4 s (past the host's handshake deadline and the three seconds the link counts a host as coming), then `nihongo`, Space, Return must give 日本語, every key composed. The core's side, on every system: `tests/core.rs` (`a_host_on_its_way_is_connected_to_by_polling_with_nothing_typed`) |
| [`check-inference.sh`](../packaging/macos/check-inference.sh) | after the typing test, the installed bundle's inference process: started by the host from the bundle, in a sandbox of its own, and denied every operation in the table [above](#the-inference-process) by the kernel, where the host and the input method get the answers their own confinement gives; its memory and processor time |
| `tsubame bench typing --through-host` with the bundle's programs | what the neural lane costs: start-up, memory, key to verified result, and the keystroke path with the lane idle and verifying ([above](#the-inference-process)) |
| [`ci-pkg.sh`](../packaging/macos/ci-pkg.sh), at the end | the installer package and the uninstaller package, made from the bundle typed through and installed by macOS's `installer`: over `install.sh`'s copy and a per-user one, then where only a per-user copy is, each time removed again; the bundle lands in `/Library/Input Methods` and nowhere else, owned by root, the agent runs the installed host and the host answers, and the uninstaller leaves nothing ([macos-installer.md](macos-installer.md#what-ci-checks)) |
| [`build-release.sh`](../packaging/macos/build-release.sh) with a stand-in Team ID, last, on macOS 26 | what the release workflow builds ([release.md](release.md#macos)): the bundle built for a team (`0000000000`), with the real dictionary, the model and the licences, through the import check, as a tar file and in both packages, unsigned; `check-release.sh` finds every program built for the team (it refuses the bundle only for what signing adds); `sign-bundle.sh` refuses to sign it ad hoc |
| The release's signing ([`release-sign-macos.sh`](../scripts/release-sign-macos.sh) `--stand-in`), after it, on macOS 26 | the release workflow's signing on those files, with self-signed stand-ins for the team's two Developer ID identities ([`release-stand-in-apple.sh`](../scripts/release-stand-in-apple.sh)) in a keychain made as the release's is ([`release-keychain-macos.sh`](../scripts/release-keychain-macos.sh)), from a `.p12` with both and its password, from one `.p12` for each that also brings Apple's Developer ID intermediate certificate (G2), as an `openssl pkcs12` re-export does (the keychain script must find the intermediate in the job keychain and not import it again), and again from one `.p12` for each with their own passwords (the owner's layout), which must all give the same two identities; an installer `.p12` without its password is refused. With the last keychain: the bundle signed inside out without running any of its programs, `check-release.sh --stand-in` finds it a release (a self-signed identity gives no program a team, so `TeamIdentifier=not set` is expected instead of the Team ID), the installer package made again around it is the unsigned one's but for the signatures, and both packages are signed with the installer identity. Apple notarizes no stand-in, so notarizing, stapling and Gatekeeper wait for the owner's identities ([release-ci.md](release-ci.md#macos)) |

After it, the `package-typed` job, on macOS 15 and macOS 26, each on a
runner of its own, where tsubame was never installed: the package for
trying it by hand ([macos-testing.md](macos-testing.md)), whose bundle
has Mozc's dictionary, put in place as a release's is, as release.yml's
`macos-try` does with the signed package. An installer package made
around the bundle (`build-pkg.sh`) is installed by `installer` as root,
`ci-typing.sh` types through it with `TSUBAME_INSTALLED=1`, and the
uninstaller package removes it. What only the team's signatures make
different is the late first answer, which `ci-typing.sh`'s step "a host
whose answer comes late" brings about in any build. Release.yml's first
macOS try failed in both: its checks expected the test dictionary's
candidates, and the late answer lost the first keys. It has a runner of
its own because on the frontend's, once `ci-pkg.sh`'s uninstaller had
removed the copies tsubame had been enabled with, macOS kept tsubame
enabled and selected but started no input method from the package's
copy (run
[50423779355](https://github.com/tattsun/tsubame/actions/runs/50423779355)).

The `settings` job of `macos.yml`, on macOS 15 and macOS 26, every night
and on demand (`-f only=settings`):

| Check | What it shows |
|---|---|
| `cargo test -p tsubame-settings -p tsubame-settings-macos` | the Mac's pages are the Windows program's without what the Mac lacks, and their texts name nothing of Windows; the core shows what a host has, changes it, says when a change was refused, and finds a host again after it went away; an export of macOS's user dictionary is read and imported through a host |
| The bundle | the settings app compiles with the runner's Xcode (warnings are errors), is signed with its entitlements under its identifier, with the host's code hash in its `Info.plist`; what it links (`otool -L`, in the log) passes the import check |
| [`ci-settings.sh`](../packaging/macos/ci-settings.sh) | the bundle installed by `install.sh`, a word added to the user dictionary through the host, then the settings app opened by `open` on each page in the light and the dark appearance (`-TsubamePage`, `-TsubameAppearance`): its window must have the page's title, the host's values, and no error, and is photographed (`screencapture -l`) with what the Accessibility API reads from it beside each photo; the buttons of 辞書と学習 and 覚えたこと, pressed through the Accessibility API, open the dictionary tool (which must show the word added), the word form, the import window (which must say that no file is chosen yet) and the input history, each photographed; in the import window, ファイルを選ぶ… is pressed and the screen photographed, and the log says whether the open panel was found through the Accessibility API (not required yet: the panel is drawn by another process); the switch for live conversion, pressed through the Accessibility API, changes the host's setting and changes it back (read with `tsubame settings get live`); the kernel says the running app is in a sandbox, refuses it the network and the user's files, and lets it look up the host's service |

Found on the way:

* **App Sandbox does not start a program outside a bundle.** Signed ad
  hoc with the same entitlements but without an `Info.plist`, the probe
  stopped at launch with `SIGTRAP`; the crash report's reason was "Unable
  to get bundle identifier because Info.plist from code signature
  information has no value for kCFBundleIdentifierKey".
* **swiftc does not dead-strip.** The first bundle's input method
  imported `getaddrinfo`, `fork` and `posix_spawn`: the linker had kept
  all of Rust's standard library that the core's static library holds.
  The import check refused `getaddrinfo` (the other two would have passed
  until the security review of 2026-12-16; they are refused to the input
  method now); `-dead_strip`, which rustc passes for its own programs,
  removed them.
* **Enabling an input method asks the user.** `TISEnableInputSource`
  returns at once without enabling it, and System Settings asks: "Allow
  "tis" to enable "tsubame"? The developer of the input source will be
  able to access anything you type with this input source. This could
  include sensitive information such as your credit card number or home
  address." (Don't Allow, Allow). Until then the modes cannot be
  selected (`TISSelectInputSource` says -50). The runners give the
  Accessibility permission, so CI answers it.
* **The input method itself needs no permission.** No dialog appeared for
  it, and it received the keys typed into TextEdit.
* **macOS starts the input method when an application becomes active
  after it has been selected**, not in the application that is in front
  at that moment. Selected by a program (`TISSelectInputSource`) while
  TextEdit was in front, it had not started 60 seconds later, and TextEdit
  got the keys unconverted; it started as soon as another application was
  opened, on both runners. CI selects it first and opens TextEdit after.
  Whether choosing it in the input menu shows the same delay has not been
  tried; the testing guide asks.
* **Apple events need a consent nobody gives on a runner**: `osascript`
  telling TextEdit to make a document waited two minutes and failed
  (-1712). CI sends none.
* **Keys typed one second after an application came to the front** were
  partly lost: Safari's text area got `go ` (unconverted) on macOS 15 and
  `ng` on macOS 26, and Terminal kept お on macOS 26, from `nihongo`,
  Space, Return. Not explained ([Known gaps](#known-gaps)). Waiting until
  a text field has the focus and two seconds more, every application got
  日本語 on both runners.
* **Terminal lost keys while it said where the text is.** On CI's
  macOS 26 runner, once, Terminal kept 「にh」 from `nihongo`, Space,
  Return. The input method's log showed a pause of about a second each
  time it had asked Terminal where the text is (for the candidate
  window), and the keys typed during those pauses never reached it. The
  question reaches the application while it waits for the input
  method's answer to a key: the test window's call stacks show
  InputMethodKit serving it in a nested run loop inside the window's
  `keyDown`. Since then the input method asks only once the keys have
  paused for 50 ms. A test window that takes a second to answer while it
  handles a key was asked 2 times while handling one before the change
  (run [49738408307](https://github.com/tattsun/tsubame/actions/runs/49738408307),
  both runners) and never after it (run
  [49740179349](https://github.com/tattsun/tsubame/actions/runs/49740179349)).
  The loss itself did not come back on CI: the test window got every key
  at once both times, and Terminal kept every key in 20 rounds before the
  change and 40 after it on each runner, at 50 and 150 ms from key to key.
* **The runners' Google Chrome is marked as downloaded from the
  internet**, and macOS asked "“Google Chrome” is an app downloaded from
  the Internet. Are you sure you want to open it?" before its first
  start, in a window of CoreServicesUIAgent; `open` waited for the
  answer. CI removes the mark from the runner's copy. Asked through the
  Accessibility API, Chrome then never said that the page's text area had
  the focus, which its screenshot shows it had; CI reads the page's title
  instead.
* **Screenshots of Safari on macOS 26 show no page**: the text area is
  missing from them while the Accessibility API reads 日本語 from it and
  tsubame's window shows above it. On macOS 15 the page is in them.
* **macOS 26 hides what NSLog writes.** In `log show`, every line the
  input method wrote with `NSLog` read `<private>` on macOS 26, and in
  full on macOS 15. The input method now writes them through `Logger`
  with the text marked public (`Log.swift`). None of them holds anything
  typed: how long an application took to answer, which value it gave
  that cannot be.

The runners' shells are in the user's graphical login session (`launchctl
managername` says `Aqua`), which is what the launchd test and the sandbox
check need. The runner images at the time of writing: macOS 15.8.3 with
Xcode 16.4 (Swift 6.1), macOS 26.7.3 with Xcode 26.6 (Swift 6.3).

### What CI cannot check

For a person, on a Mac ([macos-testing.md](macos-testing.md) asks for
all but the time from a key to the screen):

* **A real keyboard.** CI posts key events with virtual key codes from a
  program, 英数 and かな included. A JIS keyboard's own events, and Caps
  Lock, are not tried there.
* **Logging in.** The engine host starting at login (`RunAtLoad`), and the
  input method found at login after `install.sh`: a runner cannot log
  out and in.
* **Adding tsubame in System Settings** by hand, and whether macOS asks
  the same question there as it does of a program.
* **Electron applications** (Visual Studio Code, Slack, ...). CI types into
  Google Chrome: both are built on Chromium and share its text input, but
  an Electron application has not been tried.
* **Dark mode, a second display, VoiceOver**, the candidate window near a
  screen's edges, and password fields.
* **Memory and the time from a key to the screen** on a Mac (TSU-8's
  checklist), the neural lane's included; the runners are virtual
  machines shared with other jobs.
* **Days of use**: controllers that InputMethodKit keeps
  ([Known gaps](#known-gaps)), sleep and wake.

## Known gaps

* **Keys typed right after an application comes to the front** may be
  lost, or reach it unconverted (seen on CI, above). Whether a person
  typing at once sees it, and whether macOS or tsubame drops them, is not
  known yet. On 2026-12-16 a test window typed into at once got the
  first key of `nihongo` unconverted (`nいほんご`) in three of four runs
  on macOS 15 (runs
  [49798342748](https://github.com/tattsun/tsubame/actions/runs/49798342748),
  both attempts, and
  [49808985166](https://github.com/tattsun/tsubame/actions/runs/49808985166)),
  and never on macOS 26. CI's test windows now wait two seconds before
  the first key, as its steps for applications already did.
* **A composition was lost when macOS took the input method away from a
  window that stayed in front.** Once, on macOS 26 (run
  [49769506639](https://github.com/tattsun/tsubame/actions/runs/49769506639)),
  InputMethodKit deactivated the input method in the test window between
  `nihongo` and Space, just as a badge appeared on System Settings in the
  Dock; the window stayed in front and kept sending keys, with no new
  activation. The input method committed にほんご on the deactivation, as
  it does when the user moves to another window, but the window never
  got it, and the Space that followed put a full-width space in the
  composition's place. Why macOS deactivated it, and whether a person
  sees this, is not known.
* **InputMethodKit keeps every controller it has made.** It is reported
  to make a new controller each time it gets a new connection object for
  an application, which happens when Caps Lock is toggled, and never to
  release the old ones (from another developer's study of the framework;
  not checked here). tsubame's controllers hold no state, and the session
  takes the application from each event it is given, so an old
  controller costs memory and nothing else. How much, and the input
  method's memory in general, is still to be measured on a Mac.
* **A development build's host checks identifiers only.** It accepts any
  program signed ad hoc as tsubame's input method; only a release has a
  team to check. The input method's end pins the host's code in both
  kinds of build. Any program of the user may still connect to the socket
  ([ipc-security.md](ipc-security.md#the-rule)).
* **That a program of the user can replace the agent without a prompt**
  (the review's M1) was read in the code and in Apple's documents, not
  tried on a Mac. When `install.sh` loaded tsubame's agent on the
  runners, macOS posted its notice that "tsubame-host" is an item that can
  run in the background (BackgroundTaskManagementAgent in the system
  log): a notice, not a question. Whether it posts one for a program that
  replaces the agent is not tried. The signature checks hold either way;
  [macos-testing.md](macos-testing.md) asks for it.
* **Enabling the copy in `/Library` is not tested by CI.** Asked through
  the Text Input Sources API, macOS opened System Settings and asked
  nothing, and the copy stayed disabled (both runners, also after quitting
  System Settings and asking again). CI then registers the same bundle
  copied to `~/Library/Input Methods`, where macOS asks and the test
  allows. After that the modes could be selected, and macOS started the
  input method from `/Library` on both runners. A person logs out and in after
  installing and adds tsubame in System Settings by hand, which is what
  the testing guide says; that is for a Mac to show.
* **The input method's own InputMethodKit name**
  (`io.github.tattsun.inputmethod.tsubame_Connection`) could perhaps be
  registered first by a program of the user (the review's N4). Whether the
  text input system checks who serves it is Apple's to decide, and not
  known; installing into `/Library` is what tsubame can do about it.
* **Every account's login starts an engine host** once tsubame is
  installed in `/Library`, whether or not that account uses tsubame
  (`RunAtLoad`): its memory, for nothing, on a Mac with several accounts
  in use. An installer could leave it to the first lookup in accounts
  that have not added tsubame.
* **Keys an application makes itself** did not reach the input method
  on CI in any of the four ways tried (its input context, its event
  queue, its window, Quartz events posted to its own process), and CI
  fails if they do. The other ways known to make keys need a permission
  that already reads every key; a way that needs none is not known
  ([above](#applications-in-app-sandbox)). One way cannot be ruled out
  by a test that uses only the public APIs: code in the application
  that sends messages itself on the connection to the input method,
  which lives in the application's process. An application outside App
  Sandbox is a program of the user, which can read the user's data files
  anyway.
* **What else App Sandbox refuses the input method** is Apple's default
  profile; the check probes the socket, the network and the container.
