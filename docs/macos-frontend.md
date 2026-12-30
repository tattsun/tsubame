# The macOS frontend

tsubame on macOS is an input method built on InputMethodKit: an
application bundle in `/Library/Input Methods` that macOS starts when the
user selects it, and that talks to the same engine host over the same
protocol as the Windows text service. This page describes its parts, the
rules they keep and why. How it is installed:
[macos-installer.md](macos-installer.md); trying a change by hand:
[macos-testing.md](macos-testing.md).

## Shape

```text
 any application          tsubame.app/Contents/MacOS/                                  Contents/XPCServices/
┌────────────────┐       ┌────────────────────────┐        ┌───────────────────┐        ┌─────────────────┐
│ text input     │ keys  │ tsubame                │ socket │ tsubame-host      │ socket │ tsubame-infer   │
│ system         ├──────►│ the input method       │ pair   │ the engine host   │ pair   │ the language    │
│ (InputMethod-  │◄──────┤ App Sandbox: no        │◄──────►│ a launchd agent;  │◄──────►│ model; its own  │
│  Kit)          │ text  │ network, no files      │        │ no IP networking  │        │ sandbox: only   │
└────────────────┘       └───────────┬────────────┘        └─────────▲───────┬─┘        │ computation     │
                                     │ looks up the Mach service     │       │          └────────▲────────┘
                                     └──────────► launchd ───────────┘       │ asks for its XPC  │
                                                  (starts the host,          │ service           │
                                                   passes the request)       └───► launchd ──────┘
                                                                                   (starts it, passes
                                                                                    the request)
```

The settings app reaches the host in the same way as the input method.
The updater does not talk to the host at all ([updater.md](updater.md#macos)).

The command-line tools (`tsubame`, `tsubame-host status`) are not
sandboxed and use the Mach service too: the host answers its socket, which
any program of the user can connect to, with its status alone
([ipc-security.md](ipc-security.md#unix-macos-and-linux)). A development
build's host accepts `tsubame` if it is signed as tsubame's command-line
tool ([`sign-cli.sh`](../packaging/macos/sign-cli.sh)). A release's host
requires the team's signature, which no command-line tool has, so with a
release only `tsubame-host status` is answered
([ipc-security.md](ipc-security.md#the-users-data)).

## What each process may do

| Process | Started by | Confinement | It may | It may not |
|---|---|---|---|---|
| `tsubame`, the input method | macOS, when the user selects tsubame | App Sandbox, with [`tsubame.entitlements`](../packaging/macos/tsubame.entitlements): none for the network, files or devices | register its InputMethodKit connection and look up the host's Mach service (one name each); use its own container; open the settings app of its own bundle | connect to the network, loopback included; connect to the host's socket; open files outside its container; start or open any other program |
| `tsubame-settings`, the settings app | the user, from the input menu, the Finder or `open` | App Sandbox, with [`tsubame-settings.entitlements`](../packaging/macos/tsubame-settings.entitlements) | look up the host's Mach service; read the one file the user chooses to import; read and write the updater's preferences | connect to the network; read any other file of the user's; write any of the user's files; start a program |
| `tsubame-host`, the engine host | launchd, at login and whenever its Mach service is looked up while it is not running | a sandbox profile it applies to itself as it starts, without which it does not serve ([ipc-security.md](ipc-security.md#the-hosts-own-sandbox-on-macos)); otherwise the user's own rights | read the dictionary and the model in its bundle, keep the user's data ([user-data.md](user-data.md)), ask for the inference service, serve its socket (the status only) and the Mach service | use IP networking, loopback included; start a program, send Apple events, open anything through Launch Services, submit a launchd job; take a dictionary, a data folder, an inference program or a model from its options or its environment ([ipc-security.md](ipc-security.md#what-a-host-that-keeps-to-its-bundle-takes-from-whoever-starts-it)) |
| `tsubame-infer`, the inference program | launchd, as the bundle's XPC service, when the host asks for it | macOS's pure-computation sandbox, applied by the program itself before it reads anything | compute on the model it was sent, and talk to the host over the socket pair made for the two | open or examine any file; make any other socket; start or inspect a process; look up any Mach service, the host's included |
| `tsubame-update`, the updater | launchd, as a per-user agent, every 20 minutes ([updater.md](updater.md#macos)) | App Sandbox, with [`tsubame-update.entitlements`](../packaging/macos/tsubame-update.entitlements): the network as a client, its preferences and Gatekeeper's service | about once a day, fetch the update manifest and a newer package from GitHub's two hosts (by its own check: the entitlement names no host), check them in its own container, and open the package in Installer | install anything itself; run as root; read the user's files or the host's data |

Every program has the hardened runtime, in ad hoc signed builds too, and
none has the entitlement that lets a debugger attach.

### Why the host is not in App Sandbox

A process inherits the sandbox of the process that started it, and macOS
does not let a sandboxed process apply a second one. That is why launchd,
and not the host, starts the inference program: as the host's child it
could not lock itself down once the host had a sandbox.

App Sandbox for the host itself does not work either: a host in it may
neither read the memory of the inference service nor end it, and its
memory limit and its end of a process that has stopped answering need
both ([below](#the-inference-process)).

So the host applies a profile of its own. It allows by default and refuses
IP networking, starting programs and asking other programs to start them.
It is not a full isolation: the host keeps the user's data, and can read
the user's other files.

## The input method

Two layers, so that what decides can be tested without a Mac:

* **The core, in Rust**: [`crates/tsubame-imk`](../crates/tsubame-imk). It
  holds the same state machine as the Windows text service
  (`tsubame-frontend`), the link to the host, the translation of macOS key
  events, and the rules for asking the host again. It is a static library
  with a C interface
  ([`tsubame_imk.h`](../crates/tsubame-imk/include/tsubame_imk.h)); for
  each event it returns a reply, as JSON, that says what to do: the text
  to commit, the marked text and its parts, the candidate page, the input
  mode, whether to ask again. Its tests
  ([`tests/core.rs`](../crates/tsubame-imk/tests/core.rs)) type through it
  into an engine host in the same process, on every system CI runs.
* **The InputMethodKit layer, in Swift**:
  [`crates/tsubame-imk/swift/`](../crates/tsubame-imk/swift). It passes
  key events, activation, the end of a composition and the menu to the
  core, and does what the reply says to the application (`insertText`,
  `setMarkedText`, `selectMode`) and to the candidate window. It decides
  nothing that the core's tests cannot see. InputMethodKit makes a
  controller per client and keeps it, so the controllers hold no state;
  one `Session` does.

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
   alphanumerics; with kana input, the key's place decides the kana. A key
   with Command is a shortcut: the composition is committed and the key
   goes on to the application. The other keys do what the key table the
   user chose says (`keys.preset`), Kotoeri's unless the user chose
   another ([user-data.md](user-data.md#settings)).
4. The reply says whether the application gets the key, and what to show.
   The marked text carries InputMethodKit's marks for typed text,
   converted text and the phrase being converted. While the host is still
   finishing a conversion, the reply asks to be asked again in 25 ms, for
   at most 1.5 s, as on Windows.

| Event | What the core does |
|---|---|
| The input method becomes active in an application | starts with nothing composed, in the mode the menu shows. What is still composed in the application before goes into that one, [once it says that it was left](#a-window-that-says-late-that-it-was-left): text typed in one application is never committed into another. If it is the same window once more, what is composed there goes on |
| Secure input is on (`IsSecureEventInputEnabled`: a password field has the keyboard, or an application such as a terminal has turned on secure keyboard entry) | composes nothing, takes no key and sends nothing to the host, as in a Windows password field: the keys go to the application as typed. It is asked for every key, since it can come on without a new activation; a composition under way is then dropped, not committed. Usually macOS acts first: it selects an ASCII input source itself when secure input comes on, and does not select tsubame again afterwards |
| It stops being active, or the application ends the composition | commits what is shown; if another application is typed into already, what is composed there is left alone |
| The user chooses a mode in the menu | switches to it; switching to 英数 commits what is shown |
| A candidate in the candidate window is clicked | chooses it |
| The host has stopped, or does not answer | as on Windows ([no unbounded wait](windows-frontend.md#no-unbounded-wait-and-no-thread)): the composition stays, keys typed meanwhile are added to it unconverted, and it is sent again to the next host, which the next lookup of the Mach service starts. With no host at all, keys go to the application unconverted |

**What an application says is checked.** One input method process serves
every application, and any of them can answer InputMethodKit's questions
with any values. A value that made the process trap would end conversion
in every application at once. So the input method checks a selection, a
length and a line rectangle before it uses them
([`ClientValues.swift`](../crates/tsubame-imk/swift/ClientValues.swift)):
a selection or a length that overflows, is negative or lies past the end
is not used, offsets given to the core must fit 32 bits, and a rectangle
that cannot be one puts the candidate window under the mouse.

### Input modes

The bundle's `Info.plist` declares five modes, with the mode ids macOS
uses for Japanese input, so that the system and applications treat them as
Japanese input:

| Mode | Input source | Mode id |
|---|---|---|
| ひらがな | `io.github.tattsun.inputmethod.tsubame.Japanese` | `com.apple.inputmethod.Japanese` |
| カタカナ | `….Katakana` | `com.apple.inputmethod.Japanese.Katakana` |
| 半角カナ | `….HalfWidthKana` | `com.apple.inputmethod.Japanese.HalfWidthKana` |
| 全角英数 | `….FullWidthRoman` | `com.apple.inputmethod.Japanese.FullWidthRoman` |
| 英数 | `….Roman` | `com.apple.inputmethod.Roman` |

Their names in the input menu are in `ja.lproj` and `en.lproj`
(`InfoPlist.strings`); [`make-icons.swift`](../packaging/macos/make-icons.swift)
draws their icons when the bundle is built.

### The input menu

Under the modes, the input menu has tsubame's own items:

```text
プライベート モード
発表中は履歴を出さない
このアプリでは直接入力
──────────
入力履歴を消去…
学習した内容を消去…
──────────
設定を開く…
```

InputMethodKit asks the controller for the items (`menu()`,
[`InputMenu.swift`](../crates/tsubame-imk/swift/InputMenu.swift)) when the
menu opens, and also after every change of the marked text, so answering
must be cheap: the core ([`menu.rs`](../crates/tsubame-imk/src/menu.rs))
asks the host for its settings at most once a second, and again after an
item was chosen. A switch whose setting the host did not give is dimmed,
and so are the two items that clear while there is no host. Every item
uses a setting or a request the protocol has anyway, over the input
method's own connection to the host. The words are those of the Windows
settings window where it has the same control, and a test holds them to it
([`tests/menu_words.rs`](../crates/tsubame-imk/tests/menu_words.rs)).

* **プライベート モード** switches the host's `private` setting
  ([user-data.md](user-data.md#private-mode)): while it is on (a check
  mark shows it), tsubame converts as usual, keeps nothing that is typed
  and suggests nothing from what it kept. It lives in the host's memory
  only and is off again when the host starts again.
* **発表中は履歴を出さない** switches `suggest.history` off, the setting
  for suggestions from the input history and the user dictionary, until it
  is chosen again. It is the same setting as the switch in the settings
  app, so either undoes the other.
* **このアプリでは直接入力** puts the application in front in the host's
  saved list `direct.apps` (bundle identifiers, separated by spaces, at
  most 2,048 bytes), or takes it out again. In a listed application the
  input method composes nothing, takes no key and sends the host nothing
  that is typed; the mode shown stays as it was. Choosing it while a
  composition is open commits it first. **The identifier is the one the
  application gives of itself**, and any application can give any. That is
  good enough only because the item takes conversion away: no rule that
  grants an application something may rest on it.
* **入力履歴を消去… and 学習した内容を消去…** ask first, and then send the
  host's requests to clear (`CLEAR_HISTORY`, `CLEAR_LEARNING`). The
  question is a small window of the input method's own
  ([`Question.swift`](../crates/tsubame-imk/swift/Question.swift)), not
  `NSAlert`: the input method is never the active application, and a modal
  run would stop it from taking keys in every application. The window does
  not take the keyboard; its buttons take the first click.
* **設定を開く…** opens [the settings app](#the-settings-app).

What could not be done says why, in the settings app's words for the same
failures.

Opening the settings app is the only case in which the input method opens
a program, and it is kept narrow:

* **Only the settings app in its own bundle.** Its place and its
  identifier come from the bundle's own `Info.plist` (`TsubameSettingsApp`
  and `TsubameSettingsID`), which the bundle's signature covers, never
  from an application or the host. It must be directly inside
  `Contents/Helpers`, reached through no link, with that identifier;
  otherwise nothing opens and the log says why
  ([`SettingsApp.swift`](../crates/tsubame-imk/swift/SettingsApp.swift)).
* **Through Launch Services**, with
  `NSWorkspace.shared.openApplication(at:configuration:completionHandler:)`
  and no arguments, environment or Apple event. The app then runs in its
  own sandbox, as launchd's child and not the input method's.
* **The import check allows that one call** and refuses every other way to
  open, launch or find a program (`LAUNCHERS` in
  [`check-macho-imports.py`](../scripts/check-macho-imports.py)).

### The candidate window

tsubame draws its own candidate window
([`CandidateWindow.swift`](../crates/tsubame-imk/swift/CandidateWindow.swift)),
in the input method's process:

* **Where**: under the phrase being converted, at the line rectangle the
  application reports for its first character
  (`attributes(forCharacterIndex:lineHeightRectangle:)`); above it if
  there is no room below; inside the visible part of the screen that
  rectangle is on. Without a usable rectangle it opens under the mouse.
* **What**: the page of candidates the core sends, numbered 1 to 9, the
  selected one highlighted, and "position/total" under them; while typing,
  the suggestions, numbered only once one is selected, and under them in
  small faint letters the key that selects one (`tab 選択`) or, with one
  selected, the key that takes it off (`⇧delete 削除`), as the key table in
  use has them. The panel has the numbers' column and room for both texts from
  the start, so it does not change its size. A click on an entry chooses it. The forms that end every list
  ([candidate-list.md](candidate-list.md)) have their labels at the right
  of their rows.
* **Look**: one panel for both, which never takes the keyboard focus. It
  has the material of a menu and the system's colours, so that it follows
  light and dark mode and the accent colour.
* **VoiceOver**: the panel is a list labelled 変換候補, and each change of
  the selected candidate is announced ("ネコ、2番目"; an entry with a label,
  "neko、すべて小文字、6番目").

**The application is never asked where the text is while a key is being
handled.** An application that takes long to answer (a terminal can take a
second) would lose the keys typed meanwhile, because the question reaches
it while it waits for the input method's answer to a key. So the question
is put once the keys have paused for 50 ms. If by then the next key has
been pressed and has not come to the input method, the question waits for
that key and is put 20 ms after it, or after a quarter of a second at most
([`KeysOnTheirWay.swift`](../crates/tsubame-imk/swift/KeysOnTheirWay.swift)).
All the input method reads of that key is when it was pressed, which macOS
tells any program without a permission
([`KeyTime.swift`](../crates/tsubame-imk/swift/KeyTime.swift)): not which
key it is, and there is no event monitor or tap. Until the application
answers, the window stays where it last was. An answer slower than 20 ms
is written to the system log.

### What the log says

The input method writes to the system log how it fared, and never what is
typed or which key it was: for the first key after every activation, when
it was pressed, when it arrived, and whether it was composed or why it
went to the application; and a line, once per reason and composition, when
a key goes back to the application in the middle of a composition
([`KeysGivenBack.swift`](../crates/tsubame-imk/swift/KeysGivenBack.swift)).
When letters go in unconverted, these lines tell whether tsubame had them.
The lines go through `Logger` with the text marked public
([`Log.swift`](../crates/tsubame-imk/swift/Log.swift)), since macOS hides
what `NSLog` writes.

### Applications in App Sandbox

On macOS, applications in App Sandbox learn and get suggestions like any
other application. On Windows a program in an AppContainer gets no
suggestions and teaches nothing
([windows-frontend.md](windows-frontend.md#sandboxed-applications)),
because the text service runs inside that program. On macOS the input
method is a process of its own, so what counts is whether an application
can hand it keys that nobody typed, and read the user's earlier typing
from the suggestions. The reasons for the rule:

- In the public ways that CI tries, in App Sandbox and outside it, macOS
  does not pass an application's own key events on to the input method. CI
  fails if one of them starts to work.
- Posting key events to other programs needs a permission the user gives,
  such as Accessibility. That permission already lets a program read every
  key.
- Safari, Mail, Notes, TextEdit and every application from the App Store
  run in App Sandbox. The Windows rule would take learning and suggestions
  away from most everyday typing on a Mac.

The input method cannot tell an application's own key events from a
person's, so here tsubame relies on macOS and has no guard of its own. If
CI's check fails, this rule has to be decided again. Secure input is not
affected: while it is on, nothing is composed, learned or sent to the host
([above](#the-input-method)).

### Keys typed right after an application opens

On macOS 15, the first keys typed into an application that has just opened
can go in unconverted (`nいほんご`). macOS connects a new application to
the input method about 0.3 s after its window has the keyboard, and gives
the keys typed before that to the application itself. tsubame never gets
them, so it can neither convert them nor hold them back. On macOS 26 the
connection comes before a person's first key. A window brought back to the
front, and a new window of an application already open, are connected in
time on both.

The input method's log line about the first key after an activation shows
this case: the letters that went in unconverted are missing from it
([macos-testing.md](macos-testing.md#keys-typed-right-after-an-application-opens)).

CI therefore waits one second before its first key into an application it
has just opened, and types at once into the other two kinds of window. It
measures the time to the activation on every run and warns when it is
longer than the wait (`TSUBAME_NEW_APP_WAIT` in
[`ci-typing.sh`](../packaging/macos/ci-typing.sh)).

### A key lost as one window replaces another

On macOS 15, when a new window of an application replaces another, a key
typed about half a second later can, rarely, go into the text unconverted
in the middle of a word. At that moment the application closes the old
window's connection to the input method, and InputMethodKit in the
application hands the key back to the application. tsubame never gets it.
CI's typing check marks a failed round that has all the signs of this
("seen before"), so that it is not taken for something new.

### A window that says late that it was left

There is one composition for the whole process, and every application
tells the input method on its own when a window of its is typed into and
when it was left. So the two can come in the wrong order: in CI's logs of
macOS 26, about one window in ten was left only after the next one had
begun, mostly some milliseconds later and up to a third of a second. An
application that is busy as the user turns to another says it later still,
when something is composed in the other already.

So the Swift layer keeps which client is typed into
([`ClientInUse.swift`](../crates/tsubame-imk/swift/ClientInUse.swift)):

* a client that says that it was left, or that its composition is to end,
  while another is typed into, changes nothing in the other: not what is
  composed, the candidate window or the polling;
* what was still composed in a client as another began is finished at that
  moment, waits, and is put into its own client when that one says that it
  was left. It is not put there before: the application may be too busy to
  answer, and the keys of the next one would wait for it;
* the client typed into can be activated once more without having been
  left. What is composed there goes on, unless secure input came on;
* macOS can close an application's connection in the middle of a word
  ([above](#a-key-lost-as-one-window-replaces-another)) and make a new one,
  so that the next key comes from a client that was never activated. What is
  composed goes on there only if both give the same bundle identifier and
  secure input is off; in any other case it waits, as above.

CI stops an application (`SIGSTOP`) as another comes to the front, types
into the other, and lets the first go on.

## How the input method reaches the host

App Sandbox lets a process connect to a Unix socket only inside its own
container or an app group's, so the input method cannot reach the host's
socket. Instead the host also serves a **Mach service**, declared by the
launchd job that runs it (`MachServices`). launchd keeps the name in the
user's graphical login session and starts the host when the name is looked
up. The input method's entitlements allow it to look up exactly that name.

1. The input method sends a message to the service: `{tsubame: 1}`, the
   version of this exchange.
2. XPC has checked the sender's code signature before the host sees the
   message ([Signing](#signing)); a sender that is not one of tsubame's
   programs gets no answer at all. The host checks that the sender is the
   same user in the same login session (`xpc_connection_get_euid`,
   `xpc_connection_get_asid`) and not its own inference process, and only
   then the version. It makes a new socket pair, keeps one end as a
   connection like one accepted on its socket, and answers with the other:
   `{socket: <descriptor>}`. A sender it refuses gets `{refused: <reason>}`
   and nothing else; if it failed the check of who it is, its connection is
   cancelled too.
3. XPC has checked the service's code signature before the input method
   reads the reply: tsubame's engine host, the build whose hash is in the
   bundle. The input method checks the user and the login session in the
   same way, then the socket's other end with `LOCAL_PEERTOKEN`, and that
   it is the process that answered. Then it speaks the ordinary protocol
   over it.

The connection is on the ordinary endpoint, with the ordinary rules: the
input method is tsubame's own program, not an application's. (The
sandboxed endpoint exists for Windows, where the text service runs inside
every application, sandboxed ones included.)

**Connecting never holds up a key.** The request is made in a thread of
its own, and the input method waits at most 50 ms for it. A request with
no answer after two seconds is given up. The first answer in a process can
come later than 50 ms, because each end then checks the other's Developer
ID signature. So that no key is lost to it:

* a late answer is kept for the next attempt, for at most a second
  (`LATE_ANSWER_KEPT_FOR` in `tsubame_ipc::transport`). That must stay
  shorter than the host's handshake deadline, after which the host has
  closed the connection; a test checks it;
* while a host is on its way and not connected, with nothing composed, the
  core asks to be polled every 100 ms (`CONNECT_POLL_MS`), so that the
  answer is taken when it comes and not at the next key. The Swift layer
  goes on polling after a client is left, and with no client.

**Why both ends check signatures.** Any program of the user can load a
launchd job under tsubame's name in place of tsubame's agent. If the input
method trusted the name, that program would get every key typed through
tsubame, which macOS otherwise keeps from it until the user grants it
Input Monitoring. So the input method takes a connection only from
tsubame's engine host, by its code signature: with another program in the
host's place, conversion stops and keys go to the application unconverted.
The other way round, the host gives a connection only to tsubame's own
programs ([the rule](ipc-security.md#the-rule)).

Code: `crates/tsubame-ipc/src/transport/unix/service.rs` (both sides),
`Endpoint::with_service`, and `tsubame-host serve --mach-service <name>`.

## The launchd agent

The host runs as a launchd agent of the user,
`io.github.tattsun.tsubame.host`
([`ids.sh`](../packaging/macos/ids.sh) holds the names). Its property
list, as [`agent.sh`](../packaging/macos/agent.sh) and the installer
package write it:

| Key | Value | Why |
|---|---|---|
| `ProgramArguments` | `tsubame-host serve --quiet --mach-service <label>` | the dictionary and the model are found in the bundle the host is in; no log, as on Windows |
| `MachServices` | the label | the name the input method looks up |
| `RunAtLoad` | true | started at login, so that the first key typed does not wait for the dictionary |
| `ProcessType` | `Interactive` | what is typed waits for it: launchd does not hold it back as a background job |
| `LimitLoadToSessionType` | `Aqua` | only in the graphical login, not in an SSH session |
| `KeepAlive` | not set | a host that has stopped is started again by the next lookup, whatever stopped it |

launchd starts a job at most once in ten seconds, so a host that dies
right after its start comes back after ten.

The list is in `/Library/LaunchAgents`, owned by root, so a program of the
user cannot change what the agent runs. Every account of the Mac loads the
agent at its next login, whether or not it uses tsubame. By hand:
`agent.sh install [<tsubame.app>]` writes and loads it, `agent.sh status`
and `agent.sh uninstall` do what they say, and
`launchctl bootout gui/$(id -u)/io.github.tattsun.tsubame.host` stops the
host from any shell of the user.

## The inference process

`tsubame-infer` is the bundle's XPC service, `io.github.tattsun.tsubame.infer`,
in `Contents/XPCServices/`. When the bundle has a model in
`Contents/Resources/models/` and the neural lane is on
([architecture.md](architecture.md#the-neural-lane-in-the-host)), the host
asks for the service, and launchd starts the program: launchd's child, not
the host's, so that both can have a sandbox of their own
([above](#why-the-host-is-not-in-app-sandbox)).

The host sends it one message, the model (already open) and the lane's
settings. The service answers only tsubame's engine host, by its
signature, makes a socket pair and sends one end back. The host uses it
only if its signature is the one the bundle was signed with
([Signing](#signing)), and only if the socket's other end is the process
XPC connected it to. launchd starts an XPC service in an audit session of
its own, so here the two ends check the user and not the login session.

The program empties its environment, lowers its priority, forbids core
dumps, applies macOS's pure-computation sandbox to itself
(`sandbox_init`) and checks from inside that it holds; only then does it
read the model. If the sandbox does not hold, the program does not run and
the host converts without the lane. It serves one request in its life and
ends when the host closes the socket
([ipc-security.md](ipc-security.md#the-inference-process)).
`tsubame-host status` shows the lane, the model, and what was taken away:

```text
  neural lane         ready
    model             zenz-v3.2-small
    inference process 5385; taken away: no files, no sockets, no child processes, low priority, no core dump
```

**Its priority.** launchd runs an XPC service in the background band
except while it holds a message from a process that lends it priority
(`xpc_main(3)`), and what the inference protocol sends over the socket
lends none. In the background band a verification can wait for the
processor until it runs out of time. So the host sends the service one
more message, empty, which the service keeps for as long as it serves. Its
threads then run at the host's priority.

**Memory.** macOS enforces no limit on a process's memory that a program
can set, so the host looks at the inference process's footprint every
100 ms and ends the process past a gigabyte, the limit on the other
systems. The model, a mapped file, does not count. The service is not the
host's child, so its process id could be another process's once it has
ended: the host keeps the id together with the time the process started,
and looks at the process or ends it only while both match.

**Starting it another way.** A host that serves the Mach service, and
every release's host, takes the inference program and the model from its
bundle alone. Only a development build's host that is started by hand may
be given another program (`--infer`). It starts that one as its child, as
on the other systems, and then applies no sandbox to itself.

## The settings app

`tsubame.app/Contents/Helpers/tsubame Settings.app`, 「tsubame の設定」 in
Japanese, shows and changes what the host keeps.

* **Its pages** are those of the Windows settings program that apply on a
  Mac, in the same order and with the same texts (`MAC_PAGES` in
  `crates/tsubame-settings/src/settings.rs`). Where a Windows text would
  be wrong on a Mac, `text.rs` has the Mac's own (the `*_on` functions).
  Its buttons open the word form, the dictionary tool, the import window
  and the lists of what was learned, each a window of its own. Tests check
  that what the Mac shows names nothing of Windows and follows the wording
  rules.
* **Its shape**: a SwiftUI window
  (`crates/tsubame-settings-macos/swift/`) over a Rust core
  (`crates/tsubame-settings-macos`), the input method's pattern. The core
  holds the connection to the host and the Windows program's model of the
  settings, and gives the window each page as JSON; the window sends back
  what the user switched or chose. A list of what was learned is read only
  while its window is open, and the core forgets it when the window
  closes. Calls to the core run one at a time, off the main thread.
* **Where it is.** Inside the input method's bundle, one of the places
  Apple names for helper apps
  ([Placing content in a bundle](https://developer.apple.com/documentation/bundleresources/placing-content-in-a-bundle)).
  So it is signed, notarized and installed with the bundle, and always has
  the host it was built with: like the input method it requires the host's
  code hash, and an app beside the bundle could be left at another version.
  The cost is that it is not in `/Applications`; the input menu's
  設定を開く… opens it, or
  `open "/Library/Input Methods/tsubame.app/Contents/Helpers/tsubame Settings.app"`.
* **What it may do.** App Sandbox, with three exceptions: the host's Mach
  service; read access to the one file the user chooses in the import
  window's open panel; and the updater's preferences
  (`io.github.tattsun.tsubame.update`), whose switch it writes and whose
  last result it shows. `check-sandbox.sh` requires exactly these.
  Everything else goes through the host.
* **Why SwiftUI**: it is part of macOS, so it brings no code from outside
  Apple, and it gives the look of System Settings, VoiceOver, keyboard
  navigation and both appearances in a few hundred lines. The import check
  allows it to the settings app alone, so the input method, which sees
  every key, does not link it. Two things must stay out of the app,
  because the import check rightly refuses what they pull in:
  - an application delegate: conforming to `NSApplicationDelegate` puts
    the names of all the protocol's methods into the program, the ones
    that open URLs among them;
  - `.tag(_:)`: it makes the compiler add a check of the macOS version,
    which the linker takes from Rust's standard library and which calls
    `dlopen`. Rows and menu choices are tagged by their `ForEach` ids.

  It also has no `Link`, `openURL` or URL loader: the 更新 page shows the
  site's address as text.

## The bundle

```text
tsubame.app/Contents/
    Info.plist                    the input method's, with its five modes,
                                  and the hashes of the host's and the
                                  inference program's code
    MacOS/tsubame                 the input method, in App Sandbox
    MacOS/tsubame-host            the engine host
    MacOS/tsubame-update          the updater, in App Sandbox, which a
                                  launchd agent starts (updater.md, "macOS")
    XPCServices/io.github.tattsun.tsubame.infer.xpc/
        Contents/Info.plist       the service's identifier and kind
        Contents/MacOS/tsubame-infer  the inference program, which launchd
                                  starts for the host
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
  target, compiles the Swift layer against the core's static library,
  draws the icons and writes the `Info.plist` files. With `--model` and no
  `--infer` it builds the inference program too: llama.cpp on the
  processor, without Metal or OpenMP, with Apple's Accelerate, for the
  M1's instruction set. swiftc does not dead-strip, so the script passes
  `-dead_strip`: without it the input method would keep all of Rust's
  standard library, `getaddrinfo` and `posix_spawn` included, and the
  import check would refuse it.
* **Signing**: [`sign-bundle.sh`](../packaging/macos/sign-bundle.sh)
  `<app> [identity]`, ad hoc by default ([Signing](#signing)).
* **Names**: [`ids.sh`](../packaging/macos/ids.sh). The bundle's
  identifier contains `.inputmethod.`, which macOS requires of an input
  method.
* **Entitlements**: one file per program in `packaging/macos/`. A program
  in App Sandbox must be in a bundle or have an `Info.plist` built in:
  macOS ends one without an identifier at launch.
* **Installing**: the installer package
  ([macos-installer.md](macos-installer.md)), or
  [`install.sh`](../packaging/macos/install.sh) for a build of one's own.
  Both put the bundle into `/Library/Input Methods` and the agent into
  `/Library/LaunchAgents`, owned by root. In the user's own Library, a
  program of the user could replace the programs or the agent's list.

## Signing

[`sign-programs.sh`](../packaging/macos/sign-programs.sh) (through
`sign-bundle.sh` for a build of one's own) signs every program with its
own entitlements file and the hardened runtime, under its own identifier:

| Program | Code signing identifier |
|---|---|
| `tsubame`, the input method | `io.github.tattsun.inputmethod.tsubame`, its bundle identifier |
| `tsubame-host` | `io.github.tattsun.tsubame.host` |
| `tsubame-infer` | `io.github.tattsun.tsubame.infer`, its bundle identifier |
| `tsubame-settings`, the settings app | `io.github.tattsun.tsubame.settings`, its bundle identifier |
| `tsubame-update`, the updater | `io.github.tattsun.tsubame.updater`, the bundle identifier in its built-in `Info.plist` |
| `tsubame`, the command-line tool (not in the bundle) | `io.github.tattsun.tsubame.cli`, signed ad hoc for a development build; never by the team |

**What each end of a connection requires of the other**, checked by XPC
(`xpc_connection_set_peer_code_signing_requirement`; the requirements are
in `crates/tsubame-ipc/src/transport/signing.rs`):

| | A release (built with `TSUBAME_TEAM_ID`) | A development build |
|---|---|---|
| The host, of the program that asks | signed by Apple's chain for the team, as the input method, the settings app, the command-line tool or the host | signed as one of the same programs (any signature, ad hoc included) |
| The input method and the settings app, of the host | signed by Apple's chain for the team, as the host, with the hash of the host's code in their `Info.plist` | signed as the host, with that hash |
| The host, of the inference service | signed by Apple's chain for the team, as the inference program, with the hash of its code in the bundle's `Info.plist` | signed as the inference program, with that hash |
| The inference service, of the program that asks | signed by Apple's chain for the team, as the host | signed as the host |

The hashes tie the programs of one build together. `sign-programs.sh`
signs inside out: the inference service, the host, then the settings app,
and writes the code directory hashes into `Info.plist`
(`TsubameInferCodeHash`, `TsubameHostCodeHash`) before the signature that
covers them. A development build's input method without the host's hash
does not start its core, and a host of either kind without the inference
program's leaves the neural lane off.

**A development build does not protect the user's data from other programs
of the user**: it has no team to check, and keeps its data in a folder any
program of the user can read. Use a release for everyday typing.

**The app group.** A release's host claims
`<Team ID>.io.github.tattsun.tsubame` in
`com.apple.security.application-groups` and keeps the user's data in that
group's container ([user-data.md](user-data.md#where-it-is)); macOS asks
the user before a program of another team opens it. No other program
claims a group: the input method and the settings app get the user's data
from the host and never open its files. A development build's host claims
none.

**The Team ID is not in the repository.** It is given when a release is
built (`TSUBAME_TEAM_ID=<team> packaging/macos/build-bundle.sh ...`) and
compiled into the requirements. Without it the build is a development
build. `tsubame-host signing` says which kind a build is and prints its
requirements.

**A release** is built for the team, signed with a Developer ID, checked,
packaged, notarized and stapled by the release workflow
([release.md](release.md#macos)). Two checks keep the kinds apart:
`sign-programs.sh` refuses a bundle whose programs were not built for the
team it signs for, and does not sign a team build ad hoc; and
[`check-release.sh`](../packaging/macos/check-release.sh)
`<tsubame.app> <team>` requires of every program the team's signature, the
hardened runtime, a secure timestamp, its identifier and exactly its
file's entitlements, and of both `Info.plist` files the host's hash. It
reads what a program was built for from its file and runs nothing of the
bundle, so it can run beside the signing credentials.

A release's host serves only from its bundle in `/Library/Input Methods`,
if that is owned by root
([ipc-security.md](ipc-security.md#what-a-host-that-keeps-to-its-bundle-takes-from-whoever-starts-it)).
It does not check the bundle's seal at each start: an administrator, or a
program an administrator lets change the bundle, can change what it reads.

## Decisions

* **macOS 15 (Sequoia) and later.** It is the oldest macOS that both
  Apple's security updates
  ([Apple security releases](https://support.apple.com/en-us/100100)) and
  GitHub's runners cover, so the oldest that can be tested.
* **Apple silicon only.** macOS 26 is the last release for Intel Macs.
  tsubame is tested on Apple silicon alone, and the neural lane's speed on
  an Intel Mac is not known. A universal build would double the build of
  the inference program.
* **The input method finds the host through its Mach service**, not
  through a socket in an app group's container: the group's name would
  need the Team ID, which a development build does not have, and the
  socket's path there would depend on the length of the user's home
  directory, while a socket address holds 103 bytes.
* **The inference program is an XPC service of the bundle**, not a second
  launchd job, which would need a property list, a load and an unload of
  its own in every installer, for the same result. The service has no App
  Sandbox: inside one it could not apply the narrower pure-computation
  sandbox.
* **The input menu's items use settings and requests the host has
  anyway**, with no change to the protocol
  ([the input menu](#the-input-menu)).
* **The package holds no command-line tool.** A release's host answers
  none, which keeps the user's data from the user's other programs
  ([ipc-security.md](ipc-security.md#the-users-data)). The input menu and
  the settings app are the controls.

## Platform rules

What Apple asks of an input method that does not come with macOS, and what
follows for tsubame:

| Rule | Source | For tsubame |
|---|---|---|
| An input method is a background application built on InputMethodKit, described by keys in its `Info.plist` (connection name, controller class, icon, input modes) | [InputMethodKit](https://developer.apple.com/documentation/inputmethodkit), [IMKServer](https://developer.apple.com/documentation/inputmethodkit/imkserver), [Technical Note TN2128](https://developer.apple.com/library/archive/technotes/tn2005/tn2128.html) | [the bundle](#the-bundle) |
| It is installed in `/Library/Input Methods` (all users) or `~/Library/Input Methods` (one user) | `TextInputSources.h` in the macOS SDK | in `/Library`, where programs of the user cannot change it |
| Software from outside the Mac App Store is signed with a Developer ID, uses the hardened runtime and is notarized; an installer package is signed with a Developer ID Installer certificate, notarized and stapled | [Notarizing macOS software](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution), [the notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow), [runtime protection in macOS Sequoia](https://developer.apple.com/news/?id=saqachfa) | [Signing](#signing), [release.md](release.md#macos) |
| The Mac App Store does not take input methods | [Apple Developer Forums](https://developer.apple.com/forums/thread/134115), [App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/) 2.4.5 | an installer package from GitHub Releases |
| Sandboxing is not required outside the store. An input method in App Sandbox needs an exception entitlement to register its connection's name | [Temporary exception entitlements](https://developer.apple.com/library/archive/documentation/Miscellaneous/Reference/EntitlementKeyReference/Chapters/AppSandboxTemporaryExceptionEntitlements.html) | tsubame uses App Sandbox all the same: the input method sees every key |
| Universal binaries are recommended | [Building a universal macOS binary](https://developer.apple.com/documentation/apple-silicon/building-a-universal-macos-binary) | not followed ([Decisions](#decisions)) |

Three more, seen in how macOS behaves and not found in Apple's documents:

* macOS finds a new input method when the user logs in, so the user logs
  out and in after installing.
* Enabling an input method that does not come with macOS makes System
  Settings ask the user first, with a warning that its developer can read
  what is typed. No installer or script of tsubame tries to get around
  that. (On its own runners, CI answers the question with a program of its
  tests.) An input method needs no privacy permission (Input Monitoring,
  Accessibility) to receive keys.
* When a program selects the input method, macOS starts it only once
  another application becomes active, not in the one that is in front at
  that moment.

## What CI checks

[`macos.yml`](../.github/workflows/macos.yml) runs these on macOS 15 and
macOS 26; when they run is in [ci.md](ci.md).

| Check | What it shows |
|---|---|
| Unit tests of the Mach service and the inference service (`tsubame-ipc`) | a sender of another login session, another version or another signature gets nothing; a service with another signature or code hash is not used; the requirements of both kinds of build parse; the host does nothing to a process of the service's id that started at another time |
| `tsubame-ipc/tests/confine_macos.rs`, `tsubame-ipc/tests/worker.rs` | what the host's sandbox and the inference program's refuse, tried from inside, and that the same attempts succeed without the sandbox; a worker that takes ever more memory is ended |
| `tsubame-host/tests/launchd.rs` | the real launchd job: the host is started again after it was killed, another program under its name is refused, and an answer the host has given up on is not used |
| `crates/tsubame-imk/swift-tests` | the checks of what an application says, when the candidate window may ask, whose composition it is when a window says late that it was left, where the settings app is, and the decoding of the core's replies |
| [`check-macho-imports.py`](../scripts/check-macho-imports.py) | each program links only the libraries on its list, needs no macOS newer than 15, does not import the names of Gatekeeper's that are to be looked up at run time, and names no networking function (the updater alone may) and no way to have another program opened (but for the two calls that open the settings app and a checked package); the input method and the settings app also import nothing that starts a program or loads code at run time |
| [`check-entitlements.py`](../packaging/macos/check-entitlements.py) | after every signing, each program carries exactly the entitlements of its file |
| [`check-sandbox.sh`](../packaging/macos/check-sandbox.sh) | a program with the input method's entitlements may look the Mach service up, and is refused by the host for its signature; it is refused the host's socket and a TCP connection on the loopback interface |
| [`ci-typing.sh`](../packaging/macos/ci-typing.sh) | the installed bundle, typed through with key events in TextEdit, Terminal, Safari, Chrome and test windows: conversion, [a word ended with a single `n`](live-conversion.md#an-n-at-the-end), the candidate window, the modes, [keys typed as soon as a window comes to the front](#keys-typed-right-after-an-application-opens), [a window left late](#a-window-that-says-late-that-it-was-left), a slow application, one that answers with hostile values, secure input, every item of the input menu, [applications that make their own key events](#applications-in-app-sandbox), a host whose first answer comes late, and [the installer package put over it](macos-installer.md#updating-without-logging-out), as an update is |
| [`check-inference.sh`](../packaging/macos/check-inference.sh) | what the kernel says each running process may do (`sandbox_check`), the inference process's parent and priority, and that a new one is started after it was ended |
| The host with IP networking refused | the bundle's host is typed through under a profile that refuses IP networking, and macOS logs no refusal of it |
| [`ci-settings.sh`](../packaging/macos/ci-settings.sh) | every page and window of the settings app opens in both appearances and shows the host's values, a switch changes the host's setting, the 更新 page dates the last check by the time zone, a tool signed under another identifier is refused, and the kernel refuses the app the network and the user's files |
| [`ci-update.sh`](../packaging/macos/ci-update.sh) | the updater against a local server ([updater.md](updater.md#what-ci-tests-of-it)) |
| [`ci-pkg.sh`](../packaging/macos/ci-pkg.sh) | the installer and the uninstaller package ([macos-installer.md](macos-installer.md#what-ci-checks)) |
| [`package-typed.sh`](../scripts/macos-ci/package-typed.sh) | the development build with the full dictionary, installed from a package where tsubame never was, typed through, and removed by the uninstaller package |
| [`build-release.sh`](../packaging/macos/build-release.sh) and [`release-sign-macos.sh`](../scripts/release-sign-macos.sh) with stand-ins | on one of the two systems, a release is built and signed with a made-up Team ID and self-signed certificates, everything but notarizing; its host refuses other dictionaries and folders and serves only from its place in `/Library` |

Two lessons for whoever changes these tests: wait until the text field has
the keyboard focus before the first key, and keep questions of macOS's own
(screen recording, a downloaded application's first start) off the screen,
since they can take the keys.

### What CI cannot check

These need a person at a Mac ([macos-testing.md](macos-testing.md)):

* a real keyboard: CI posts key events from a program, so a JIS keyboard's
  own events and Caps Lock are not tried;
* logging in: the host started at login, and tsubame added in System
  Settings by hand (for the copy in `/Library`, macOS may show a program
  that enables it no question, and then the copy stays disabled: CI asks
  twice, then goes on with a copy in the user's own Library, and says so);
* Electron applications, a second display, VoiceOver, real password
  fields;
* sleep and wake, and days of use.

## Known gaps

* Keys typed in the first moments of an application that has just opened
  go in unconverted on macOS 15
  ([above](#keys-typed-right-after-an-application-opens)).
* The marks of live conversion under phrases the language model was unsure
  of or changed ([live-conversion.md](live-conversion.md)) are not drawn
  on macOS.
* Every account's login starts an engine host, whether or not that account
  uses tsubame.
* The engine host's sandbox takes away networking and starting programs,
  not the user's files ([above](#why-the-host-is-not-in-app-sandbox)).
