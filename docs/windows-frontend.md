# The Windows frontend

tsubame on Windows is a text service for the Text Services Framework (TSF):
a DLL, `tsubame_tsf.dll`, that Windows loads into every application the user
types in while tsubame is the selected input method. This document describes
how it is built and why: the text service, its candidate window, the settings
program, how they are registered and hardened, and what they may depend on.
For installing and trying a build, see
[`windows-testing.md`](windows-testing.md).

## Shape

```text
 application process (any; 64-bit or 32-bit)             engine host process
┌─────────────────────────────────────────────────┐     ┌──────────────────────┐
│ Text Services Framework                         │     │ tsubame-host.exe     │
│   │ keys, focus, edit sessions                  │     │  dictionary, engine, │
│   ▼                                             │     │  learning, settings  │
│ tsubame_tsf.dll                                 │     │        │             │
│  ├ TSF layer (crates/tsubame-tsf)               │     │        ▼             │
│  │   translates; no decisions                   │     │  tsubame-infer.exe   │
│  ├ state machine (crates/tsubame-frontend)      │     │  (language model, a  │
│  │   what a key does, what is displayed         │     │  process of its own) │
│  └ thread-free IPC client (tsubame-ipc::inline) │◄───►│  named pipe, one     │
│      short deadlines, no threads                │     │  connection per      │
└─────────────────────────────────────────────────┘     │  typing thread       │
                                                        └──────────────────────┘
```

* **`tsubame-frontend`** is safe Rust with no operating-system calls. It
  holds the composition state machine: idle, composing (kana being typed),
  converting (phrases and candidates), and everything a key does in each.
  Its tests type through a real engine host in the test process on every
  platform, including what is hard to stage on a desktop: a host that dies,
  one that is still loading, an older one, random key sequences. The macOS
  frontend uses the same crate.
* **`tsubame-tsf`** exists only on Windows. It turns key messages into the
  state machine's key events, the state machine's outcome into edits of the
  application's document, and its candidate page into a window. It makes no
  decision about what a key does.
* **The engine host** does all conversion. The DLL does not link the engine
  and does not map the dictionary, which keeps conversion bugs out of other
  people's processes. What each side may ask of the other is in
  [`ipc-security.md`](ipc-security.md).

## Platform rules

What Windows asks of an input method that does not come with it, and what
tsubame does about it.

* **Text Services Framework only.** Windows blocks input methods built on the
  older interface, IMM32 ([requirements][ime-req]).
* **Both sizes.** A 32-bit application loads only a 32-bit text service, so
  the installer brings both, and not into `%WINDIR%\IME`
  ([64-bit platforms][64bit]). What ARM64 would take is in [ARM64](#arm64).
* **The profile is registered through the API**,
  `ITfInputProcessorProfileMgr::RegisterProfile`, not by writing it to the
  registry, and enabled for a user with [`InstallLayoutOrTip`][iloh]
  ([Registration](#registration)).
* **Categories declare what it can do** ([predefined categories][categories]).
  Without *immersive support* it would not run in Store applications, without
  *systray support* the taskbar shows the language instead of its icon, and
  without *UI element enabled* programs that draw the candidates themselves
  get none. tsubame does not register for *secure mode*, the sign-in screen
  and other secure desktops: an input method that misbehaves there can lock
  the user out.
* **Inside an AppContainer it has the application's restrictions.** Its files
  are therefore under Program Files, which containers can read, and the
  engine host is reached through a pipe made for them
  ([Sandboxed applications](#sandboxed-applications)).
* **The input mode** lives in the framework's compartments and is shown by a
  language bar button with the identifier `GUID_LBI_INPUTMODE`
  ([requirements][ime-req]; [Input modes](#input-modes)). Microsoft
  recommends starting in Japanese input; tsubame starts in the mode Windows
  carries over from window to window.
* **Password and private fields** are marked by the application with
  [input scopes][scopes]
  ([Password and private fields](#password-and-private-fields)).
* **The candidate window** is owned by the application's window, announces
  itself with `EVENT_OBJECT_IME_SHOW`, `_HIDE` and `_CHANGE`, declares no DPI
  awareness of its own, and follows the UI Automation convention for candidate
  lists ([requirements][ime-req]; [Candidate window](#candidate-window)). The
  same page asks that it keep clear of the touch keyboard; tsubame does not do
  that.
* **UI-less mode.** Every list goes through `ITfUIElementMgr` before it is
  shown, so that a full-screen program can draw it itself
  ([overview][uiless]).
* **Not an MSIX package.** Processes outside such a package cannot load a DLL
  from it ([preparing a desktop application][msix]).
* **Unsigned code is blocked by Smart App Control** ([overview][sac]), so
  tsubame, whose programs are not signed, does not load while it is on.
  Processes that take only Microsoft-signed code do not load it either
  ([binary signature policy][signature]).
* **Strict processes** refuse a DLL built without Control Flow Guard, or, on
  x64 and x86, not marked compatible with shadow stacks
  ([process mitigations][mitigations]; [Hardening](#hardening)).

[ime-req]: https://learn.microsoft.com/en-us/windows/apps/design/input/input-method-editor-requirements
[64bit]: https://learn.microsoft.com/en-us/windows/win32/tsf/64-bit-platform-considerations
[iloh]: https://learn.microsoft.com/en-us/windows/win32/tsf/installlayoutortip
[categories]: https://learn.microsoft.com/en-us/windows/win32/tsf/predefined-category-values
[scopes]: https://learn.microsoft.com/en-us/windows/win32/api/inputscope/ne-inputscope-inputscope
[uiless]: https://learn.microsoft.com/en-us/windows/win32/tsf/uiless-mode-overview
[msix]: https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-prepare
[sac]: https://learn.microsoft.com/en-us/windows/apps/develop/smart-app-control/overview
[signature]: https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-process_mitigation_binary_signature_policy
[mitigations]: https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute

## Being a guest in every process

A text service that misbehaves takes other people's programs down with it.
The rules of this section come before every feature.

### No panic leaves the DLL

Every function that Windows calls and that does more than count a reference,
hand out an interface or give a fixed answer runs inside `guard::run`: the COM
methods of every object, the exported functions, the window procedures, the
thread-pool callback. A panic is caught there and a harmless value is returned
(for a key: "not consumed"). After a panic the DLL marks itself *poisoned* and
from then on lets every key through untouched: an input method that is absent
is better than one that is confused. The DLL's panic hook is an empty one, so
nothing is written to the application's standard error.

A stack overflow and memory exhaustion cannot be caught in Rust; they end the
process. Nothing in the DLL recurses deeply or allocates in proportion to
anything but the composition, whose length the protocol limits.

### No unbounded wait, and no thread

A DLL that creates threads in other people's processes makes their shutdown,
their sandbox policies and their debugging harder, and a thread cannot be
cleaned up safely when the process exits. So the DLL creates none. Its IPC
client, `tsubame_ipc::inline`, **has no thread and never sleeps**: it does
all its I/O inside the caller's call, with a deadline.

| Situation | What the user sees | Cost on the application's thread |
|---|---|---|
| Host running | conversion | one request per key |
| No host | the DLL asks the thread pool to start the host ([when](#starting-and-finding-the-host)). For three seconds after that, and for as long as a host that has answered says it is still loading its dictionary, a key starts a composition and stays in it as typed; the composition becomes kana as soon as the host can convert, without another key. With no host on its way, keys pass through as direct input | one failed `CreateFile` per attempt; attempts are spaced out. While a composition waits, a timer looks every 25 ms for at most 10 s: a connection attempt when the link allows one, a status request at most every 40 ms to a host that is loading |
| Host slow or hung | the key that hits the deadline passes through, or is kept unconverted in the composition | at most **100 ms** for a request and **50 ms** for connecting, once; then nothing is tried for 1 s, doubling to 60 s, and each attempt after such a pause gets only **30 ms** until the host has answered one call |
| Host refuses the connection, or is not the user's own | direct input | retried, with pauses of up to 5 s |
| Sandboxed process (AppContainer, low integrity) | conversion through the host's sandboxed endpoint; without a host, direct input until there is one (the DLL starts none from a sandbox) | as "host running" or "no host", without the start |
| This process may not use a host (restricted token, system account) | direct input | decided once; never retried |
| Host dies in the middle of a composition | the composition stays on screen; the next keys are added to it unconverted; when a new host is up the composition becomes kana, without another key. Enter in between waits for that; if no host comes, it commits the composition as it stands | as "no host" |

The frontend keeps its own copy of the reading (kana and pending romaji) and
sends it to a new host, rather than committing or discarding what is on
screen. It does the same with keys typed before the composition began, as
long as a host is on its way. If the host stays away, the composition is
committed as it stands after 24 more keys, so that it cannot grow without
bound. `crates/tsubame-frontend/tests/restart.rs` kills the host at every
point of a composition and plays random sequences of deaths, held starts and
keys.

The one piece of work that is too slow for a key event, starting a process,
is handed to the thread pool the application's process already has. Waiting
for something the host may push later ([Pushed updates](#pushed-updates)) is
done with a timer of a hidden message-only window: the application's message
loop calls the DLL, which looks at the pipe without waiting and returns.

### Nothing typed is logged

The DLL has no log file. Its diagnostics (`trace.rs`) are counters, timings
and a handful of states. The functions that record them accept no text, so
there is no path from a document or a key to the diagnostics. Types that hold
text print only their length under `Debug`, in the frontend as in the
protocol. A switch that only an administrator can set, the DWORD `Trace` = 1
under `HKLM\SOFTWARE\tsubame`, also writes them to the debug output, as fixed
messages with a number.

### Other precautions

* **The DLL is never unloaded** once the text service has been created: it
  pins itself. Its code can be called at times nobody can cancel (the
  candidate window's class, a queued thread-pool callback), and ruling
  unloading out is simpler and safer than making it safe.
* **One thread per instance.** A text service belongs to the thread it was
  created on. A call from another thread is refused before it touches any
  state, and an object released on another thread is leaked rather than
  destroyed there.
* **No state is borrowed across a call into the framework**, because such a
  call can re-enter the DLL. A re-entrant call that would find the state in
  use is turned away and counted.
* **No environment variable and no per-user setting decides what the DLL
  loads or starts.** The DLL also runs inside elevated programs, where a path
  that an ordinary program can influence would be a privilege escalation. It
  reads two values of the user itself: whether the welcome has been shown
  ([From the text service](#from-the-text-service)), which starts nothing in
  an elevated program, and Windows' choice of light or dark, which decides
  only the candidate window's colours. All other settings come from the
  engine host.

## Keys and documents

TSF asks two questions about a key: *would you consume it?* (`OnTestKeyDown`)
and then *here it is* (`OnKeyDown`). An application may act on the first
answer, so the two must agree. The document may only be changed inside an
*edit session* that the application grants, possibly later.

* Both answers come from `Machine::would_eat`, a function of the state that
  changes nothing. The TSF layer also remembers the answer it gave to the
  test and honours it when the key arrives: a key that was declined is
  declined again, and a key that was accepted but can no longer be handled is
  consumed and does nothing.
* `OnKeyDown` updates the state machine, which talks to the host, and
  *requests* an edit session. The session does not replay the key: it makes
  the document show what the state machine says **at the time the session
  runs**: committed text first, in order, then the composition with its
  display attributes, then the candidate window. A session that is granted
  late, or after the application ended the composition on its own, therefore
  cannot write stale text.
* If the application refuses three times in a row, tsubame stops composing
  in that place: keys pass through as direct input until the focus moves. A
  refusal now and then changes nothing. Two things can be refused, and they
  are counted apart (`refusals.rs`):
  * *The composition*: the edit session runs, but no composition starts, and
    only final text gets in. At the third refusal what has been typed goes in
    as final text, as when the focus moves.
  * *The edit session*: nothing gets in. What was typed is kept, and the
    application is asked once more before the next key. If the session is
    granted then, nothing is lost and typing goes on in Japanese.
* What a key does is decided by the state machine alone
  (`tsubame-frontend/src/machine.rs`); the DLL maps virtual-key codes to its
  `Key` type and nothing more. Keys that Windows treats specially are
  consumed like the others while something is being composed: F10 does not
  open the application's menu, Tab does not leave the field.
* When the focus moves in the middle of a composition, the composition is
  committed where it is. When the application ends it (a click elsewhere),
  the text stays as displayed, and the host is told what was left in the
  document.

**Display attributes.** The composition is marked with underlines:

| Text | Line |
|---|---|
| being typed | dotted |
| converted | solid |
| the focused phrase | bold |
| a phrase the language model was unsure of ([Live conversion](#live-conversion)) | dashed |
| a phrase the language model changed | as the three rows above, in blue |

A squiggle is not used, because it reads as a spelling mistake. The blue
(`crLine`, `#0078D4`, `tsubame_look::MODEL_LINE`) is the only colour. The
text and its background never get one, so applications' themes are respected.
One blue serves light and dark pages, since a text service cannot know the
application's background: its contrast is at least 3:1 against white and
black. In high contrast the lines have no colour. An application that ignores
the colour, or a kind of line, shows its usual one.

### Candidate window

A small GDI pop-up made by the DLL on the application's thread, never
activated (the application must keep the keyboard), topmost, and owned by
the application's window while it is on screen. It shows nine entries a page.

* **Look.** A flyout in Windows 11's manner, in the settings program's
  colours (`crates/tsubame-look`, shared by both): light or dark as the user
  has chosen for applications (`AppsUseLightTheme`; light where it is not set
  or cannot be read), and in a high-contrast theme only the scheme's system
  colours, with nothing shaded. The theme is read each time the window comes
  on screen and when Windows says that it changed. Windows 11 is asked for
  rounded corners; where Windows refuses them, the window has the plain frame
  it draws itself. Sizes are in `layout.rs`, plain arithmetic with tests.
* **The model's candidate.** In the list of a phrase that the language model
  changed, the model's spelling has a small four-pointed star (✦) at the
  right end of its row, drawn as a shape so that it looks the same in every
  font.
* **The forms at the end of every list** (すべてひらがな, すべてカタカナ,
  全角英字, 半角英字, 先頭だけ大文字, すべて小文字;
  [candidate-list.md](candidate-list.md)) have their label right-aligned at
  the end of their rows, in the colour of the entries' numbers. A row has a
  label or the star, never both.
* **An application that runs an older version.** An update cannot replace the
  text service in a program that has it loaded: that program keeps the text
  service it has, which talks to the new host, until it is restarted. The
  text service asks the host for its version once per connection. When the
  host's is later than its own, the first list the program shows has two
  lines under it (`notice.rs`):
  「このアプリでは前のバージョンの tsubame が動いています。」
  「アプリを開き直すと新しいバージョンになります。」
  They go with that list, and the process never shows them again. The note
  that [private mode](#private-mode) ended is shown in the same way and goes
  first. A screen reader is told a note once, as a UI Automation
  notification (activity `tsubame.older-version`, or
  `tsubame.private-mode-ended`; Windows 10 version 1709 and later). In
  UI-less mode the note waits for a list tsubame draws. The settings program's 更新
  page names the programs that still run an older version
  ([updater.md](updater.md)).
* **The mouse.** A click on a candidate takes it as its digit does (the
  phrase takes it, the window closes, the next phrase has the focus); a click
  on a suggestion commits it. A list of more than one page has two buttons
  under its entries for the page before and after, and the wheel over the
  window turns pages too. A click counts where the button is released, on
  what it was pressed on, and is dropped if the list has moved on since it
  was drawn. The window answers `WM_MOUSEACTIVATE` with `MA_NOACTIVATE` and
  has `WS_EX_NOACTIVATE`, so a click never takes the foreground or the
  keyboard from the application.
* **Position** comes from `ITfContextView::GetTextExt` for the focused
  phrase. When the application has not laid the new text out yet
  (`TS_E_NOLAYOUT`), the window is placed at the last known position, else at
  the system caret, else at the corner of the application's window, and is
  moved when the application announces a layout change
  (`ITfTextLayoutSink`). It is kept inside the work area of the monitor the
  text is on: below the text if it fits and above it otherwise, moved left at
  the right edge, never past the left one (`layout::place`).
* **DPI.** The window has the DPI awareness of the application's thread and
  declares none of its own, so the rectangle the application reports and the
  coordinates the window is placed with are in the same space. If the thread's
  awareness has changed when the window is shown, a new one replaces it. Sizes
  come from the DPI Windows reports for the window, read each time it is shown
  and on `WM_DPICHANGED`. In a DPI-unaware application Windows scales the
  window along with the application.
* **Owner and events.** While it is on screen the window is owned by the
  top-level window of `ITfContextView::GetWnd`, else of the window with the
  keyboard, so that it shows above that window; once hidden it has no owner.
  A window of another thread is never taken as the owner: that would join the
  two threads' input. Showing, hiding, moving and resizing are announced with
  the three `EVENT_OBJECT_IME_` events, so that pop-ups that close when
  another window comes up can tell an input method's window apart.
* **Screen readers.** The window is a UI Automation provider (`access.rs`)
  and follows Microsoft's convention for candidate lists. The list's
  `AutomationId` is `IME_Candidate_Window` for the candidates of a conversion
  and `IME_Prediction_Window` for the suggestions. It raises `MenuOpened`
  when it comes on screen, `MenuClosed` when it goes, and
  `SelectionItem_ElementSelected` on the entry that becomes the selected one.
  Each entry's `Name` is its candidate or suggestion. The language model's
  candidate has the `ItemStatus` 「言語モデルが選んだ候補」, and an entry of
  the block of forms its label. The list is named 変換候補 or サジェスト;
  each entry has its place in the whole list and the list's size, its
  rectangle on screen, and the Invoke pattern, which chooses it as a click
  does. `Select` on an entry that is not the selected one is refused: moving
  the selection is the keys' business.

  UIAutomationCore.dll is not linked, which would load it into every
  application. It is loaded from System32 the first time a client asks the
  window for its provider, or when the window opens while Windows says a
  screen reader runs or something in the process has loaded it already.
  The provider reads only what the window shows. Other programs can read the
  list, as they can read anything on screen, within Windows' integrity rules;
  in a password field there is no list.
* **Games: UI-less mode.** A full-screen game draws the input method's lists
  itself. Before a list comes up, the text service announces it to the
  thread's `ITfUIElementMgr`, and the application answers whether the text
  service shows its window. If not, the window stays hidden, and the list
  reaches the application as an `ITfCandidateListUIElement` (`elements.rs`):
  every candidate on all pages, the one selected, where the pages start and
  which is current, and a name. Each change is announced with flags saying
  what changed, the first time all of them. Through
  `ITfCandidateListUIElementBehavior` the game selects an entry, chooses the
  selected one or leaves the list, which do what the arrow keys, its digit
  and Escape do; it may change its mind while a list is up
  (`ITfUIElement::Show`). The pages are runs of nine that do not move when
  the selection does; a game cannot set pages of its own. For an application
  that takes no part, which is nearly every one, the framework answers yes,
  and nothing changes there.
* **Suggestions** use the same window while typing, but are **drawn after the
  key, not in it**. The key's edit session updates the composition and starts
  a timer of 10 ms, the shortest Windows has. Windows delivers a timer
  message once the thread has no key, posted message or paint left, so the
  composition is on screen first and a burst of keys is usually drawn once. A
  key that leaves nothing to list hides the window at once. Where the
  application's loop never delivers the timer, a key draws the list itself
  once it has waited 100 ms. The list is numbered once it is entered; the
  numbers' column is there before that, so that the entries stay where they
  are. Under the entries a line in the secondary text's colour and a smaller
  size (9 points to the entries' 11) says the key that enters the list
  (`Tab 選択`) and, once an entry is selected, the key that takes it off
  (`Shift+Delete 削除`): the keys of the table in use, or nothing where it has
  none. The window is as wide as the wider of the two from the start. A
  conversion's list has no such line. There is a list only while typing, with the
  cursor at the end, outside a Latin run, and in an ordinary field; a private
  field shows none, whatever the host sends. What is suggested is in
  [suggestions.md](suggestions.md).

### Phrases and their candidates

Space asks the host for the best conversion **in phrases** (`PHRASES`). The
state machine keeps the phrases; ← → move the focus between them, the
candidates of the focused phrase come from `PHRASE_PAGE`, and Shift+← → ask
for the conversion again with the focused phrase one character shorter or
longer and everything before it as the user left it. None of these requests
changes the reading on the connection.

**A list longer than 64.** The window opens on the first 64 candidates of the
phrase's list. When the user moves past the last one with Space, ↓ or
PageDown, the state machine asks for the next 64 and goes on into them, up to
1,024; the footer says `64/64+` while the list may go on. What was received
stays at the place it was shown.

What the user ends up with is committed as one text (`COMMIT`, or
`COMMIT_CHOSEN` when a phrase was taken from the candidates other than the
first or written out with F6 to F10). The host compares it with its own first
choice and learns from the difference ([learning.md](learning.md)). If the
very next thing the user does is take the commit back (Ctrl+Z, or as many
Backspaces as it had characters), the state machine tells the host
(`UNDO_COMMIT`) and the lesson is unlearned.

With a host that speaks an older version of the protocol, the text service
uses what that version has.

### Widths and Latin words

| Key | Japanese input |
|---|---|
| Symbols (`?` `!` `(` `)` `"` …) | full-width while typing and in what is converted (`？`); `\` is `￥`, the quotes are `’` `”` |
| `-` `,` `.` `[` `]` `/` `~` | `ー` `、` `。` `「` `」` `・` `〜`, by the host's romaji table |
| Digits | shown full-width while typing (`２０２４`) and committed so by Enter. The engine is given them as typed, so a conversion has them half-width (`2024年`) and offers the full-width form further down. With [live conversion](#live-conversion) they stay full-width after Space too (`２０２４年`), and the half-width form is the next candidate |
| Space with nothing typed | a full-width space; Shift+Space is left to the application, which types an ordinary one |
| A capital letter | starts a *Latin run*: keys go in as typed, half-width, digits and symbols included (`Windows11`, `Wi-Fi`), until the text is committed or the cursor moves |
| A small letter after two or more capitals (`PC`, `USB`) | kana again: `PCwokau` is `PCを買う` |

tsubame does not remember a choice of width.

The symbols are made full-width by the state machine before the key is sent
to the host, and the digits when it displays the reading. The host reads
every romaji table through the same rule
(`tsubame_ipc::proto::input_symbol`), so a user's table that gives a symbol
key a meaning (AZIK uses `;`) works: a rule for `;` is one for `；`
([user-data.md](user-data.md#the-romaji-table)). A symbol that no rule takes
is always full-width.

### The cursor, and taking a commit back

In an ordinary composition the host appends keys at the end and deletes
there; it has no cursor. The state machine therefore gives the host **only
what is in front of the cursor** and keeps what is behind it. After a move,
the next key costs one `SET_READING`; romaji is put together where the cursor
is, and before a conversion or a commit the whole reading is sent. The typed
keys, which F9 and F10 write, are lost only for a syllable that an insertion
or a deletion splits.

**Ctrl+Backspace as the very next key after Enter** puts the composition back
as it was before the Enter: the same phrases, the same choices. The host is
told to forget what the commit taught it (`UNDO_COMMIT`), the state machine
restores what it had, and the DLL, in an edit session, checks that the
committed text still stands directly in front of the cursor with nothing
selected, and starts a composition over it. If the text that is there is not
exactly the text that was committed, the commit stands, the host is told of
it again, and the key has done nothing. The key also does nothing in
applications that reach the framework through Windows' compatibility layer
for the older input method interface: they do not show committed text to a
text service.

### Reconversion

変換 with nothing being composed asks the state machine for a reconversion,
and the DLL does the rest in **one read-write edit session**:

1. It brings the document up to date, so that whatever waited to be
   committed is in.
2. It reads the selection, and up to 128 UTF-16 units on each side of it. A
   selection longer than 4096 units is left alone.
3. The state machine keeps the line and 64 characters on each side, asks the
   host (`RECONVERT`), and says which characters became the conversion.
4. It starts a composition over exactly those characters, after comparing
   their text once more.

The composition then shows the conversion, which reads the same as the
document, and the candidate list opens. **Nothing is written** for that: the
composition is made of the document's own characters. Escape at the reading
puts the original text back as final text. While the reconversion lasts, only
what differs is written, because an application gives written text a format
of its own choosing. So formatting survives an unchanged commit, a cancel,
and the untouched phrases of a change
([reconversion.md](reconversion.md#formatting-and-undo)). Because all of it
happens inside one session, the application cannot change the document
between what the host was given and what becomes the composition.

The text that may be sent ends at a line break, a Unicode line or paragraph
separator, U+FFFC (how an embedded object reads) and U+FFFD (a broken
surrogate). So writing the text back cannot destroy an object.

Applications can ask too, through `ITfFnReconversion`, which the text service
offers with a function provider (`ITfSourceSingle::AdviseSingleSink`,
`IID_ITfFunctionProvider`). `QueryRange` answers without reading the
document, and says no while something is composed, outside the focused
document, or where nothing may be composed. `Reconvert` requests the same
edit session as the key, over the given range; an empty range is a caret.
`GetReconversion` returns `E_NOTIMPL`.

For applications behind the compatibility layer the framework makes a
*transitory* document (`TS_SS_TRANSITORY`), which holds what is being
composed and not the application's text. tsubame does not read it for a
reconversion: the key does nothing there, and `QueryRange` says no.

### Pushed updates

The language model answers later than the dictionary. When its answer for the
same reading is better, the host pushes it (`UPDATE`):

* After Space the DLL looks for an update every 25 ms for at most 1.5 s, from
  a window timer, without waiting.
* An update is applied only if it is for the reading on screen (the protocol
  tags both with a revision) **and the user has done nothing to the
  conversion**: no candidate chosen, no focus moved, nothing resized, the
  list not opened. Then the phrases on screen are replaced by the update's,
  and what was shown before stays reachable as the next candidate.
  After any of those, an update is dropped: nothing the user chose changes.
* There is one such update after Space at the most: the host sends its final
  answer only, and nothing if that is on screen already.
* An update can still arrive between the user reading the screen and pressing
  Enter. The 1.5 s limit bounds how late that can happen.

### Live conversion

With live conversion, text converts while it is typed. Which words, and when,
is the engine host's display policy ([live-conversion.md](live-conversion.md));
the DLL shows what the host says. Its settings are kept by the host and read
as the key table is: `live`, on by default, and `live.enter`
([user-data.md](user-data.md#settings)). It is off in sandboxed applications
and in elevated ones, whose host keeps no user data and so cannot read the
user's choice. Switched off, compositions work as described above.

* **The host owns the reading and the caret.** A composition that starts in
  hiragana mode while live conversion is on is a live one. Each of its keys
  is one `EDIT` at the caret (insert keys, Backspace, Delete, move the
  caret), and the reply (`DISPLAY`) is what to show: the reading in pieces,
  each converted or still kana, the pending keys at the caret.
* **Between keys** the host pushes a new display when a pause converts the
  word at the caret or the model answers. The DLL looks for one from the same
  timer as for [pushed updates](#pushed-updates), every 25 ms, until 1.5 s
  after the last key or change, while the host says that more may come. A
  display for an older revision is not shown.
* **Space** converts what is on screen, phrase by phrase, with the candidates
  of each, like an ordinary conversion. The DLL settles the pending keys, says
  that the list is open (`CONVERTING`, after which nothing automatic changes
  the display), and asks for `PHRASES`, which the host answers with what it
  shows, the words still kana converted
  ([live-conversion.md](live-conversion.md#space-keeps-the-text)). Escape or
  Backspace goes back to live typing. Typing on commits the conversion:
  **what the user chose is committed and cannot be replaced by anything the
  host does afterwards**.
* **Enter** commits what is shown, or first converts what is still kana, as
  `live.enter` says: `twice` (the default: the first Enter converts and shows
  it, the second commits; if converting changes nothing, the first commits),
  `shown`, or `convert`.
* **A capital letter** starts a Latin run as in an ordinary composition; its
  keys go into the reading as typed and are converted with it. In kana input
  a key sends its kana.
* **Suggestions** come with each display while the caret is at the end, and
  the list works with the same keys as in an ordinary composition. A display
  the host pushes between keys leaves the list as it is.
* **Leaving live conversion.** F6 to F10 and 無変換 write the whole reading
  another way; the composition goes on as an ordinary one, from its reading,
  and what was converted shows as kana again until Space. So do switching to
  another input mode and losing the host in the middle of a composition. The
  next composition is live again. Ctrl+Backspace after a live commit brings
  the text back as kana.
* **Reconversion** is never live, whatever the setting: the user asked for
  that conversion by hand. 変換 with a live composition on screen converts
  it, as Space does.
* **When the setting is read.** When the focus comes to a place and when a
  key is released with nothing composed, at most once per composition, so
  that the key that starts a composition never waits for it; and again when
  the user's settings have changed ([Key tables](#key-tables)). A change is
  used from the next composition.
* **Phrases the model was unsure of**
  ([live-conversion.md](live-conversion.md#unsure-phrases)). A piece the host
  marks `unsure` has a dashed underline, and so has a phrase that holds one
  after Space, until the user changes it. The key `FocusUnsurePhrase`, Ctrl+.
  in every preset, goes to the next marked phrase with its candidates open,
  what is shown selected and the model's alternative right after it. Ctrl+.
  takes nothing from the application: while something is composed the text
  service keeps Ctrl with any character anyway, and with nothing composed the
  application still gets it. The setting `live.unsure` switches the marks off.
* **Phrases the model changed**
  ([live-conversion.md](live-conversion.md#changed-phrases)). A piece the
  host marks `model_changed` has the blue line. After Space a phrase keeps it
  while it shows the model's text, and the list of such a phrase has the star
  on the model's candidate. There is no key and no setting for it.

### Password and private fields

Nothing is composed and nothing is sent to the host in a place that is
*disabled*:

* when the application declares one of the password or PIN input scopes
  (`IS_PASSWORD`, `IS_NUMERIC_PASSWORD`, `IS_NUMERIC_PIN`,
  `IS_ALPHANUMERIC_PIN`, `IS_ALPHANUMERIC_PIN_SET`), which is how browsers and
  modern frameworks mark such fields;
* when the document is read-only, or the framework's "keyboard disabled" or
  "empty context" flags are set;
* when the window is a standard edit control with the password style;
* when the text service was activated on a secure desktop (it is not
  registered for that);
* until the place that received the focus has been looked at.

One function decides all of these together, wherever the text service decides
whether it may read a place: when the focus arrives, for word registration
from the selection, and for a reconversion the application asks for.
Read-only, keyboard disabled, empty context and the password style are
checked again at every key (`closing.rs`), so a field that closes without the
focus moving is disabled from its next key or, if something is being composed
there, once that has ended; one that opens is decided again as a whole. Input
scopes are read when the focus arrives: a field that changes only its scopes
while it has the focus is treated as before until the focus moves.

Looking at a field needs a read lock on the document, which an application
may grant later than the first key. When a key arrives and the field has not
been looked at yet, the DLL asks for the lock *synchronously*, which the
framework allows while a key is being handled, and decides before it answers.

A field with the *private* input scope (`IS_PRIVATE`, used by private
browsing windows) is composed in normally, with the connection in the host's
**secure input** mode (`CONFIGURE SecureInput`): the host converts, learns
nothing, keeps nothing of the text and forgets its context. If the host
cannot be put into that mode, the composition is cancelled at the host
instead of committed, so that it still learns nothing. No suggestions are
shown there.

### Input modes

tsubame has Microsoft IME's five input modes
([`mode.rs`](../crates/tsubame-frontend/src/mode.rs)). They live in the
framework's per-thread compartments, as Windows expects:
`GUID_COMPARTMENT_KEYBOARD_OPENCLOSE` says whether the input method is on,
`GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION` which characters it
produces ([`modes.rs`](../crates/tsubame-tsf/src/modes.rs)).

| Mode | Indicator | Typing | Conversion bits | Value |
|---|---|---|---|---|
| ひらがな | あ | romaji (or kana, [below](#kana-input)) becomes hiragana | NATIVE, FULLSHAPE, ROMAN | 0x19 |
| 全角カタカナ | カ | … becomes katakana | NATIVE, KATAKANA, FULLSHAPE, ROMAN | 0x1B |
| 半角カタカナ | ｶ | … becomes half-width katakana | NATIVE, KATAKANA, ROMAN | 0x13 |
| 全角英数 | Ａ | keys as typed, full-width | FULLSHAPE, ROMAN | 0x18 |
| 半角英数 | A | direct input: keys reach the application | ROMAN | 0x10 |

Space converts the reading in the three kana modes alike; in full-width
alphanumeric the converter leaves what was typed as it is. Half-width
alphanumeric is direct input: switching to it switches Japanese input off,
and switching on again comes back to the mode that was on before.

* **A mode switched while typing applies to the whole composition**: `kyou`
  and then the katakana key shows キョウ, and Space still converts the
  reading. Switching to direct input commits what is shown.
* **Text committed as typed in a mode other than hiragana teaches the host
  nothing**: the mode chose the spelling, not the user. A conversion made
  there is learned like any other.

tsubame writes both compartments when the user switches, and follows both
when Windows or an application changes them, a form field that asks for
alphanumeric input for one. "On" with neither NATIVE nor FULLSHAPE is direct
input. Bits tsubame does not use are left as they are. `ROMAN` says romaji
input and is cleared with [kana input](#kana-input) (hiragana is then 0x09).
It is written and never read, so an application that sets the mode without it
does not switch tsubame to kana input.

**The starting mode** is what the thread's compartments say, and direct input
if they say nothing. Windows carries the mode from window to window through
the compartments; an input method that switched itself on in every new window
would override the user there.

**How it is shown.** The taskbar's input indicator shows the icon of a
language bar button whose identifier is `GUID_LBI_INPUTMODE`
(`modebar.rs`): the mode's glyph, drawn at run time in the size Windows asks
for, white with a thin dark outline. Its tooltip names the mode
(`tsubame: 全角カタカナ`). In [private mode](#private-mode) both look
different. A click switches between direct input and the mode
Japanese input was last in; a right click opens a menu
([From the text service](#from-the-text-service)). It is Windows' own pop-up
menu, dark only in applications that made their own menus dark.

**Keys.** Four keys are registered with the framework as *preserved keys*, so
that they also work in applications that do not route every key to the text
service: 半角/全角 and Alt+\`, which switch between Japanese and direct input,
Alt+ImeOn, and Ctrl+F7 ([From the text service](#from-the-text-service)). A
key pressed with Alt reaches a text service in no other way. Everything else
is in the [key table](#key-tables). The mode keys of the default table (変換,
無変換, ひらがな, 英数, Ctrl+Caps Lock, and ImeOn and ImeOff with and without
modifiers) follow the Microsoft IME key template as [Microsoft's support
page][ms-keys] describes it; [`windows-testing.md`](windows-testing.md) lists
what each does. Two are tsubame's own, where that page says nothing: 変換 in
direct input switches Japanese input on and reconverts a selection, and
Ctrl+ImeOn while typing or converting does nothing. Caps Lock alone is
Windows' own.

[ms-keys]: https://support.microsoft.com/en-us/windows/microsoft-japanese-ime-da40471d-6b91-4042-ae8b-713a96476916

### Kana input

With the `input.method` setting at `kana`
([user-data.md](user-data.md#settings)), or after Alt+ImeOn in the Microsoft
IME and ATOK presets, the keys type the kana printed on a Japanese keyboard
(the JIS kana layout) instead of spelling kana in romaji. That holds in the
three kana modes; in full-width alphanumeric a key types its character.

| Key of a Japanese keyboard | Of a 101/102-key keyboard | Types |
|---|---|---|
| the 44 keys with a kana of the gojūon table but ろ | the same keys | that kana, in the mode's form (か, カ, ｶ) |
| ろ (the `\` `_` key next to the right Shift) | `` ` `` (left of 1) | ろ |
| @ | `[` | the voiced sound mark ゛, joined to the kana before it if that kana takes it (か゛ → が, う゛ → ゔ); otherwise it stays beside it (あ゛) |
| [ | `]` | the semi-voiced mark ゜, joined the same way (は゜ → ぱ) |
| Shift with [ | Shift with `[` | 「 |
| Shift with ] | Shift with `]` | 」 |
| ¥ | Shift with `-` (ほ) | ー |
| Shift with 3 E 4 5 6 | the same | ぁ ぃ ぅ ぇ ぉ |
| Shift with 7 8 9 | the same | ゃ ゅ ょ |
| Shift with 0 | the same | を |
| Shift with Z | the same | っ |
| Shift with , . / | the same | 、 。 ・ |
| Shift with the other kana keys | the same | the same kana as without Shift |
| the number pad | the same | digits, as in romaji input |

The two columns are the two arrangements of Windows' own Japanese layout, for
a Japanese keyboard (106/109 keys) and an English one (101/102 keys), as in
[Microsoft's sources][layout].

[layout]: https://github.com/microsoft/Windows-driver-samples/tree/main/input/layout/fe_kbds/jpn

**How the kana are found.** The text service asks the keyboard layout what
the key types with the kana lock on (`ToUnicode` with `VK_KANA` set, Ctrl and
Alt taken as up), whatever the lock's real state. The Japanese layout answers
with half-width katakana, which
[`kana_input.rs`](../crates/tsubame-frontend/src/kana_input.rs) makes
hiragana. That tells the ろ key and the ¥ key apart, which both type `\`
without the kana lock. For the key's own character the lock is taken as off.

**A layout without kana** (US English, for one) answers with its usual
character. Then the key's place on the keyboard decides (its scan code), as
Windows' Japanese layout places the kana on a 101/102-key keyboard: the US
`A` key types ち, `[` types ゛, `` ` `` types ろ, Shift+`-` types ー.

**Other keys.** F9 and F10 write the keys that were pressed: ちか typed with A
and T gives `at` with F10 and `ａｔ` with F9. The block of forms at the end of
the candidate list has only the two kana forms. With the list open the digit
keys still pick a candidate by the digit printed on them. Ctrl and Alt with a
key make a shortcut, never a kana. Backspace deletes a joined kana (が) whole.
Shift never starts a Latin word.

**Switching.** The text service writes the choice of Alt+ImeOn to the host as
the `input.method` setting, so it is kept, and every application follows it
within a second. Elevated and sandboxed applications cannot keep a setting
([why](ipc-security.md#sandboxed-processes)): there the switch holds in that
application alone, and only until a setting changes or the connection to the
host ends. Thumb-shift (NICOLA) input is not supported.

### Key tables

What a key does is data: a table of *stage, key with modifiers → command*
([`keymap/mod.rs`](../crates/tsubame-frontend/src/keymap/mod.rs)). The state
machine asks it about every key that is not a plain character (a character
typed without Ctrl or Alt is always typed). A key the table has no line for
does nothing in the middle of a composition and is the application's
otherwise; function keys, Insert, Caps Lock and the ひらがな, カタカナ and
英数 keys without a line are always the application's.
[`windows-testing.md`](windows-testing.md) lists the default table, key by
key.

The format is that of Google Japanese Input's keymap export, so that a table
exported from it can be read as it is: one binding per line, three fields
separated by tabs. Empty lines and lines that start with `#` are skipped.
Names are read in capitals or small letters alike, but a single capital letter
is that letter with Shift.

```text
status	key	command
Composition	Ctrl u	ConvertToHiragana
```

| Stage | When | Falls back to |
|---|---|---|
| `DirectInput` | Japanese input is off | |
| `Precomposition` | on, nothing typed | |
| `Composition` | kana are being typed | |
| `Conversion` | candidates are being chosen | |
| `Suggestion` | suggestions are shown, none selected | `Composition` |
| `Prediction` | a suggestion is selected | `Conversion` |

**Keys**: `Space`, `Enter`, `ESC`, `Backspace`, `Tab`, `Delete`, `Insert`,
`Left`, `Right`, `Up`, `Down`, `PageUp`, `PageDown`, `Home`, `End`, `F1` to
`F24`, `Henkan` (変換), `Muhenkan` (無変換), `Hankaku/Zenkaku`, `ON` (ImeOn),
`OFF` (ImeOff), `Hiragana`, `Katakana`, `Eisu`, `CapsLock`, and a single
character with `Ctrl`. The modifiers `Ctrl`, `Shift` and `Alt` stand before
the key: `Ctrl Shift Henkan`. `Alt` can be bound only with `ON` and `OFF`;
with any other key it is the application's.

**Commands**:

* mode: `IMEOn`, `IMEOff`, `CancelAndIMEOff`, `InputModeHiragana`,
  `InputModeFullKatakana`, `InputModeHalfKatakana`,
  `InputModeFullAlphanumeric`, `InputModeHalfAlphanumeric`,
  `InputModeSwitchKanaType`, `ToggleAlphanumericMode`;
* nothing typed: `InsertSpace`, `Undo` (take the commit back), `Reconvert`;
* typing: `Convert`, `Backspace`, `Delete`, `MoveCursorLeft`,
  `MoveCursorRight`, `MoveCursorToBeginning`, `MoveCursorToEnd`;
* typing or converting: `Commit`, `Cancel`, `StepBack`, `ConvertToHiragana`,
  `ConvertToFullKatakana`, `ConvertToHalfWidth`, `ConvertToFullAlphanumeric`,
  `ConvertToHalfAlphanumeric`, `SwitchKanaType`, `PredictAndConvert`;
* converting: `ConvertNext`, `ConvertPrev`, `CandidateNext`, `CandidatePrev`,
  `ConvertNextPage`, `ConvertPrevPage`, `SegmentFocusLeft`,
  `SegmentFocusRight`, `SegmentFocusFirst`, `SegmentFocusLast`,
  `SegmentWidthShrink`, `SegmentWidthExpand`;
* in the list of suggestions: `CommitFirstSuggestion`,
  `DeleteSelectedCandidate`;
* tsubame's own, most of them for what Microsoft's template does and the
  export format has no name for: `ToggleAlphanumericWidth`,
  `CycleAlphanumericMode`, `IMEOnAndReconvertSelection`,
  `PredictAndConvertPrev`, `ToggleKanaInput`, `FocusUnsurePhrase`,
  `TogglePrivateMode` ([Private mode](#private-mode));
* `None` removes a binding.

A line that names a command or a stage tsubame does not have
(`CommitOnlyFirstSegment`, `ConvertWithoutHistory`, `Revert`, the ones that
open dialogs or insert a space of a given width; `ZeroQuerySuggestion`), or a
command that does nothing at that stage, is left out, and the reader says so.

**Presets.** A table that ships with tsubame, chosen with the `keys.preset`
setting ([user-data.md](user-data.md#settings)):

* `ms-ime`, the default: Microsoft IME's keys.
* `atok`: ATOK's keys as Google Japanese Input's table has them, with the
  mode keys of Microsoft's ATOK template where that table has none for them.
  Shift+変換 reconverts. ImeOff discards what is typed.
* `kotoeri`: Google Japanese Input's table for macOS. Ctrl+Shift+R
  reconverts.
* `none`: no keys at all, as a base for a complete table of the user's.

On the Mac each of the three has one line more: Shift+Backspace takes a
selected suggestion off ([suggestions.md](suggestions.md#keys)).

The tables for ATOK and Kotoeri come from the Mozc source (BSD licence,
attributed in `THIRD_PARTY_NOTICES`). Each table's header lists the lines
that are left out. tsubame cannot commit one phrase alone, so ATOK's ↓ while
converting walks the candidates. All three add one key of tsubame's own,
Ctrl+Shift+F10 with nothing typed, for private mode.

**The user's table** (the `keys.table` setting) is laid over the preset: each
of its lines replaces the preset's binding of that key at that stage, or adds
one. The settings window and `tsubame keys import FILE` read a file, list the
lines they leave out and why, and store it in the host; for an export that
says everything it can be used alone, over no preset.

**The mode keys have no modifiers; ImeOn and ImeOff have theirs.** A Japanese
keyboard layout makes some key combinations into the mode keys themselves,
and the modifier is still held when the key arrives: Shift with the
カタカナ/ひらがな key arrives as カタカナ with Shift down. So `Hiragana`,
`Katakana`, `Eisu` and `Hankaku/Zenkaku` are looked up without modifiers,
whatever is held. `ON` and `OFF` are looked up with theirs. A table that names
a combination of `ON` with modifiers at no stage gets what `ON` alone does for
it, as a table exported from Google Japanese Input expects; the same for
`OFF`.

**How the text service gets it.** The engine host keeps the settings; the DLL
reads no file. It asks the host (`GET_SETTING`) after a key is released and
when the focus moves, at most once a second on a connection, never on the way
of a key press. The answer carries the generation of all the settings; only
when it changed does the DLL read them again. A change therefore reaches an
application that is being typed in within about a second, and one that is not
when it next gets the focus.

**Untrusted input.** The table comes from a file that anything running as the
user can write, and it is read inside every application. It is read with
bounds: at most 32 KB and 1024 lines, every line parsed on its own, a line
that is wrong left out with a reason (at most 64 are kept), and nothing it
says can make the parser loop or allocate more than the text. The host checks
the same limits before it stores a table. A table can bind keys only to
commands that exist. It can leave a user without a key that switches Japanese
input on: the indicator still does, and the import warns.

## Starting and finding the host

**Layout.** Everything is installed into one directory that only
administrators can write, `%ProgramFiles%\tsubame`:

```text
tsubame-host.exe      the engine host (64-bit)
tsubame-infer.exe     the inference process, which runs the language model
tsubame-settings.exe  the settings, word registration, the dictionary tool
tsubame-update.exe    the updater
tsubame.dic           the dictionary
x64\tsubame_tsf.dll   the text service for 64-bit applications
x86\tsubame_tsf.dll   the text service for 32-bit applications
tools\tsubame.exe     the command-line tool
```

The language model, the licences, this documentation and a few PowerShell
scripts lie beside them ([installer.md](installer.md)). The DLL finds the host
and the dictionary relative to its own file (`..\tsubame-host.exe`,
`..\tsubame.dic`) and nowhere else. A 32-bit application loads the 32-bit DLL
and talks to the same 64-bit host.

**When the host starts: both at sign-in and on demand.**

* The installer adds the host to the machine's sign-in programs (`Run` key),
  so it is normally up, with the dictionary verified, before the first key.
* The DLL also starts the host whenever it finds none: after a crash, after
  the user ended it, and always for elevated applications. Those talk to a
  separate, elevated host, because an elevated program must not trust a host
  that ordinary programs can control ([ipc-security.md](ipc-security.md)).
  The first start is at once; the pauses between further ones double from one
  second to a minute.

**Out of the application's job.** A process inherits the job objects of the
process that creates it, and cannot leave them afterwards. A host started
inside an application's job would be ended with that job, also while other
applications use it. So:

* Where the application's immediate job lets the programs it starts go
  (`JOB_OBJECT_LIMIT_BREAKAWAY_OK`), the host is created with
  `CREATE_BREAKAWAY_FROM_JOB`. Elsewhere that flag would make the call fail,
  so it is asked for only there.
* Where the immediate job keeps them, the DLL starts the host only once a key
  has been typed in that process. Windows runs its accessibility helper
  `sethc.exe` in such a job whenever high contrast or sticky keys are
  switched, and later ends that job with everything in it. Until the first
  key a host counts as on its way, so that key starts a composition and is
  held while the host starts.
* A host that such a process did start ends with that job. The other
  applications start another; what they were typing waits in the composition
  meanwhile.

## The settings program

The windows a user sets tsubame up with are a program of their own,
`tsubame-settings.exe`, next to the host. Nothing of them is in the DLL: it
has the menu of the mode button and a function that starts the program.

```text
tsubame-settings                       the settings
tsubame-settings word                  word registration
tsubame-settings dictionary            the dictionary tool
tsubame-settings import [FILE]         the import window
tsubame-settings romaji [FILE]         the user's romaji table (read, write, reset)
tsubame-settings keys [FILE]           the user's key table (read, write, reset)
tsubame-settings learned [spellings|words|history|hidden]
                                       a list of what was learned (spellings by default)
tsubame-settings first-run             the welcome (offers the import, once)
```

**Two layers.** What the windows show and do is a library without windows or
operating-system calls (`crates/tsubame-settings`, which forbids `unsafe`),
with every text the user sees in `text.rs`; its tests run on every platform.
The Win32 layer (`src/win`) draws the windows from it. Everything is changed
through the engine host, as the command-line tool does it; the program never
writes the host's files.

### From the text service

* **The menu.** A right click on the taskbar's input indicator opens
  プライベート モード ([Private mode](#private-mode)), 発表中は履歴を出さない,
  単語の登録, 辞書ツール and 設定 (`TrackPopupMenu` on the application's
  thread, owned by the window that has the focus).
* **発表中は履歴を出さない** switches `suggest.history` off, the setting behind
  「入力履歴とユーザー辞書から表示する」 in the settings, until it is chosen
  again; the Mac's input menu has the same item
  ([suggestions.md](suggestions.md#settings)). The text service asks the host
  each time the menu opens, and never while the user types; the item is greyed
  if the host does not answer. If the host cannot be told, nothing changes,
  and Windows' warning sound says so. The indicator does not show it.
* **Ctrl+F7** opens word registration. The selected text becomes the word,
  and the reading too if it is kana. The key is taken only in Japanese input,
  with nothing being composed, in a field that is not disabled; anywhere else
  it is the application's. A selection longer than 256 UTF-16 units is not a
  word and is not passed on.
* **Starting the program** works like starting the host: from the process's
  thread pool, by its full path next to the DLL's directory, outside the
  application's job if the job allows that.
* **The selection** reaches the program through an anonymous pipe as its
  standard input: written once, at most 1 KiB, then closed. It is never on
  the command line, which other programs of the user can read and which
  process auditing records. The read end of the pipe is the only handle the
  program inherits; without a selection it inherits none.
* **Where it may be started from.** Only from an ordinary program (medium
  integrity, not in an AppContainer, no restricted token). Everywhere else
  the items are greyed, the two switches with them, a last greyed line says
  why, and Ctrl+F7 is left to the application:
  * **elevated programs**
    (「管理者として実行中のアプリからは使えません（入力した内容は覚えません）」):
    the settings program would run elevated too, without the user's data and
    with file dialogs that have an administrator's rights;
  * **sandboxed programs and system processes**
    (「このアプリからは使えません（入力した内容は覚えません）」): a program
    started from a sandbox stays in it;
  * **no program to start** (「設定プログラムが見つかりません」). Private mode
    is not greyed then: it needs no program.
* **The welcome.** The first time the text service is activated in an
  ordinary program, it reads `HKCU\Software\tsubame\WelcomeShown` and, if it
  is not set, starts `tsubame-settings first-run` (once per process). The
  program waits up to 30 seconds for the host's answer, sets the value, and
  shows the welcome only if the host keeps user data and the user dictionary
  is empty. The window does not take the focus: it flashes in the taskbar.

### The windows

**Settings** has nine pages, with the list of pages on the left and the
page's settings on the right, each on a card with its name, a line of help
and its control. A change takes effect as it is made. What each setting means
is in [user-data.md](user-data.md#settings).

| Page | What is on it |
|---|---|
| 全般 | the input method (`input.method`), the user's romaji table, private mode (`private`) |
| キー操作 | the key preset (`keys.preset`), the user's own key table |
| 入力 | live conversion: the switch (`live`), when it converts (`live.preset`), what Enter does with kana left (`live.enter`), the marks under unsure phrases (`live.unsure`) |
| サジェスト | suggestions: on and off, how many, from how many characters, from which sources; the size of the input history, and forgetting it |
| 辞書と学習 | the user dictionary: how many words, word registration, the dictionary tool, the import; learning: on and off, and clearing it |
| 覚えたこと | the lists of what was learned and of what was taken off the suggestions, and where the data is kept |
| 安全のしくみ | what keeps the data safe, as it stands now: whether the language model runs without network, files or other programs (as the host reports it), that checking for updates and downloading them is the only communication, where nothing is learned |
| 言語モデル | the state of the language model and, without one, how to get it |
| 更新 | automatic updates, what the updater is doing or last found, the version, a button that checks now, and the programs that still run an older text service ([updater.md](updater.md#installing-while-the-text-service-is-loaded)) |

One setting for Windows has no control here: `live.policy`, set with `tsubame
live policy`. The window asks the host again every two seconds (every second
while the updater runs), so a change made elsewhere shows. Ctrl+Tab and Ctrl+Shift+Tab (and Ctrl+PageDown and
Ctrl+PageUp) change the page.

* **Word registration**: word, reading, part of speech, comment. It stays
  open after a word is registered, for the next one.
* **The dictionary tool**: the words in a list, search as one types, sorting
  by any column, add, change, delete, import, and export to Google Japanese
  Input's format (UTF-8).
* **The lists of what was learned**: 変換で覚えたこと, 覚えた言葉 and
  入力履歴, a window each, the last used first. Nothing is shown before the
  button is pressed. Selected rows are forgotten after a confirmation. A
  fourth window, サジェストから消した候補, has 戻す in the place of 削除 and
  asks nothing.
* **Import**: Microsoft IME's export (UTF-16 or Shift-JIS) and Google
  Japanese Input's. Before anything is added the window says what the file
  holds and which lines cannot be used.
* **The romaji table and the key table**: what is in use; a file, described
  before anything changes, with the lines left out and why; writing the table
  in use to a file; going back to the built-in one. A key table lies over the
  preset or is used alone (a check box). Files are read by the engine's and
  the text service's own code, and the host checks a table again when it gets
  it. Single rules or keys cannot be edited in the window.

One window of a kind: asking for the settings or the dictionary tool while
one is open brings that one forward. It must belong to a process running the
same program file at no lower integrity level; another program's window with
the same title is passed over. Word registration may be open several times.

**Private mode** (`private`) is on the 全般 page as well as in the menu
([below](#private-mode)). If it ended without being switched off, the page
says so on its card
(「前にオンにしたプライベート モードは終わりました。いまはオフです。」) for as long as
the window that found it is open. Then the user has seen it, and nothing says
it any more.

### Private mode

What it does and how long it lasts is in
[user-data.md](user-data.md#private-mode). In a program it is switched, shown
and watched by the text service (`private.rs` in `crates/tsubame-frontend`):

* **Switched** with プライベート モード in the menu of the input indicator, and
  with Ctrl+Shift+F10, which is a line of the [key tables](#key-tables)
  (`TogglePrivateMode`) and so can be changed or taken away. The key is taken
  only in Japanese input with nothing being composed. In direct input it is
  the application's (Shift+F10 opens a context menu in many programs, and
  some development tools use it with Ctrl), and with something typed it does
  what it did before. The menu shows the key only if the user's table has it.
  If the host cannot be told, nothing changes, and Windows' warning sound says
  so.
* **Shown** by the indicator: while it is on, the letter is dark on a white
  box with rounded corners, which can be told from the ordinary white letter
  on a light and on a dark taskbar (`icon.rs`), and the tooltip ends in
  「（プライベート モード）」. The menu's item has a check mark. The text
  service asks the host with the settings: when the focus arrives and after a
  key is released, at most once a second, and each time the menu opens. So a
  switch in one program shows in another when it gets the focus.
* **Watched.** The text service remembers that private mode was on with a
  host. If the next host has it off and has no record of it, private mode was
  lost although the user is still signed in. The text service tells the host
  (`private.ended`, [ipc-protocol.md](ipc-protocol.md#the-users-settings)), so
  that every program shows it.

| It ended | The indicator | Under the first list | The settings window |
|---|---|---|---|
| with the sign-in, or when the machine was started again | as always | a note, once | says so once |
| in the same sign-in | a small mark (!), and 「（プライベート モードは終わりました）」 in the tooltip, until its menu or the settings window was opened | a note, once | says so once |

The note is in the place of the one of an older version
([Candidate window](#candidate-window)):
「プライベート モードは終わりました。」
「続けるときは、「あ / A」を右クリックして選んでください。」

Two kinds of program do not have it. **Elevated programs** use a host of
their own, which keeps nothing in any case. **Sandboxed programs** are not
told whether it is on ([ipc-security.md](ipc-security.md#sandboxed-processes));
nothing typed there is kept either. In both the item is greyed, the key is the
application's, and the indicator is the ordinary one even while private mode
is on elsewhere.

### Windows' controls, drawn in Windows 11's look

The windows are Win32 dialogs whose controls are Windows' own, so the dialog
manager, UI Automation and input methods treat them as they treat any dialog.
Only how they look is the program's (`src/win/look.rs`, `src/win/dialog.rs`,
and the colours and shapes in `crates/tsubame-look`):

* **Drawing.** Buttons, check boxes, switches, labels, drop-down lists, the
  progress bar and the list of pages are painted by the program. A switch is
  a check box drawn as a switch: a screen reader still sees a check box with
  the setting's name. Edit fields and the dictionary tool's list are not
  painted here, so the caret, the selection and an input method's composition
  are Windows' own.
* **DPI.** The program is per-monitor aware (version 2). Every window is laid
  out from the measured size of its texts, and again when it moves to a
  monitor of another scale.
* **Dark mode** follows the user's choice for apps. Scroll bars and the
  list's header become dark through theme names that Microsoft does not
  document; a name Windows does not know is ignored. `--theme dark` or
  `--theme light` overrides the choice. In **high contrast** every colour is
  one of the theme's system colours.
* **Keyboard and screen readers.** Every control is reached with Tab, and
  every field is preceded by its label, which has an access key and which UI
  Automation takes as the field's name.
* **Questions** are windows of the program's own. Windows' task dialogs must
  not be used: the first one in a process starts a part of the common
  controls that can keep the program from answering for a long time.

### Choosing the look

Drawing the look over Win32 controls brings nothing in from outside and
keeps the controls Windows' own. The price is that every control's look is
drawn here, and that each one needs its accessibility checked. WinUI 3 would
bring tens of megabytes of runtime and, from Rust, preview bindings, and
cannot be used for the candidate window at all, which runs inside other
programs' processes. Cross-platform toolkits bring more than a hundred
crates each and text fields of their own. A web view puts a browser engine
in front of private data.

## Registration

`DllRegisterServer` writes, for the whole machine, the COM class
(`InprocServer32`, apartment threading), the language profile for Japanese,
and the categories. 64-bit and 32-bit programs see different registry views,
so each DLL is registered by a program of its kind. A registration that fails
takes itself back.

| | |
|---|---|
| Class | `{5D2A4971-57DA-45F1-975C-4A413454E9F7}` |
| Profile | `{3517F251-76BE-44A2-81E0-D582196CAE09}` |
| Language, name | `0x0411` (Japanese), "tsubame" |

The profile is registered **not enabled by default**: only accounts that
choose tsubame get it. The installer enables it for the user who installs
([installer.md](installer.md)).

Seven categories are claimed: *keyboard text service*, *display attribute
provider*, *COM-less* (the DLL does not rely on COM being initialized in the
application), *input mode compartment*, *systray support*, *immersive
support* and *UI element enabled*. *Secure mode* is not, on purpose
([Platform rules](#platform-rules)).

## The icon

tsubame's icon is the swallow of the official site, `site/mark.svg`
([site.md](site.md)). Windows shows it for the input method in the list of
Win+Space, for every program and DLL of the package, on the Start menu's
shortcuts, in the settings program's windows, and for the entry in Settings >
Apps. The mode indicator in the taskbar shows the mode instead
([Input modes](#input-modes)).

`packaging/windows/icon/tsubame.ico` has eight sizes: 16, 20, 24, 32, 40 and
48 pixels, which Microsoft's requirements for input methods list, and 64 and
256 for Explorer. The bird stands on a pale rounded badge, because an icon
file has one picture for every background and the navy bird alone is nearly
invisible on a dark taskbar. The sizes up to 24 pixels leave out the details
that would be under a pixel.

`scripts/make-icon.py` draws the file from `mark.svg` with Python's standard
library only. Every platform draws the same pixels, so CI (`make-icon.py
--check`) fails if the committed file is not what the script draws from the
mark. To change the icon, change the mark or the script, run the script, look
at the preview (`--preview <dir>`), and commit both.

`packaging/windows/icon/resource.rs` writes a compiled resource file (`.res`)
with the icon group, number 101, and the version information
([below](#version-information)), and the build scripts of the programs and
the DLL give it to the linker. No resource compiler and no crate is needed.

`RegisterProfile` gets the DLL's path and the index -101, which Windows'
functions for icons read as resource number 101. The number must not be 1:
Windows does not read -1 as a resource number and then shows the language's
short name (日本) in place of the icon. Windows keeps path and index
(`IconFile`, `IconIndex`) under
`HKLM\SOFTWARE\Microsoft\CTF\TIP\{class}\LanguageProfile\0x00000411\{profile}`,
one key for both registry views, so both DLLs hold the same icon.

## Version information

Every program and DLL the installer puts on a machine, and the installer's
custom actions DLL, has version information (Microsoft's `VERSIONINFO`
resource). Explorer shows it in a file's properties and Task Manager as the
name of a process. Each file says the product `tsubame`, the version of the
build as text and as numbers, the copyright line of `LICENSE-MIT`, the file's
own name, and what it is, in Japanese: `tsubame_tsf.dll` is
「tsubame 日本語入力」, `tsubame-host.exe` 「tsubame の変換エンジン」,
`tsubame-infer.exe` 「tsubame の AI による変換」. The text of each stands in the
build script of its crate.

A version that is not three numbers stops the build. The *Windows frontend*
workflow asks Windows for the version information of each of these files.

## The C runtime, and what the package may depend on

**The rule.** Everything in the Windows package runs on a freshly installed
Windows 11 with nothing added. Rust's MSVC targets link the C runtime
dynamically unless told otherwise, and `VCRUNTIME140.dll` belongs to the
Visual C++ redistributable, not to Windows: a DLL that imports it does not
load on a new machine. So the C runtime, and for C++ code the C++ runtime, is
linked statically into every DLL and program.

* `.cargo/config.toml` sets `-C target-feature=+crt-static` for every
  `*-pc-windows-msvc` target. `RUSTFLAGS` in the environment *replaces* what
  that file sets, so `tsubame-tsf`, `tsubame-host`, `tsubame-cli`,
  `tsubame-settings` and `tsubame-infer` refuse to compile for Windows
  without the static runtime.
* Each file has its own copy of the runtime. That is safe because nothing
  allocated by one is freed by another.
* Native code linked into a Rust program must follow (`/MT`, not `/MD`). Rust
  does not check this: a mismatch is a linker warning that cargo does not
  show. The only native code is llama.cpp and tsubame's shim over it, in the
  inference program; `crates/tsubame-infer/build.rs` tells its CMake build.

**What may be imported.** `scripts/check-pe-imports.py` reads the import
tables of every `.dll` and `.exe` of the package and fails if one names a DLL
that is not on an explicit list of DLLs of Windows itself:

| | |
|---|---|
| Any file | `advapi32`, `api-ms-win-core-synch-l1-2-0`, `bcryptprimitives`, `combase`, `comctl32`, `comdlg32`, `dwmapi`, `gdi32`, `kernel32`, `ntdll`, `ole32`, `oleaut32`, `user32`, `userenv`, `uxtheme` |
| `tsubame-update.exe` only | `winhttp`, `wintrust` |
| `tsubame-update.exe` and `tsubame-host.exe` only | `bcrypt`, `crypt32` (the host: only the two functions that encrypt and decrypt a key for the user, `CryptProtectData` and `CryptUnprotectData`; [user-data.md](user-data.md#encryption)) |
| `tsubame-settings.exe` only | `rstrtmgr`, `version` |
| `tsubame_setup.dll` only | `msi` |

The updater is the only program that uses the network; the list has nothing
for networking for any other file. The script also fails a file that
contains the name of a networking DLL, or of a class, a function or a program
that reaches another machine, because loading a DLL by name at run time needs
no import. That is a tripwire, not a proof.

**How it is tested.** The script must refuse a control DLL built with the
dynamic runtime. The Visual C++ runtime is taken away from the CI machine
before the package is installed, typed through and uninstalled there.

## Hardening

The text service's DLL is part of every program the user types in: a fault in
it is a fault there, and a program may refuse it. Some programs start their
processes with strict Control Flow Guard, which loads no DLL built without
it, and Windows can give a process strict shadow stacks and refuse every DLL
not marked compatible with them. So every program and DLL of the package is
built with these (`.cargo/config.toml`, for every `*-pc-windows-msvc`
target):

| | Flag | What it does |
|---|---|---|
| Control Flow Guard | `-C control-flow-guard` | an indirect call may only go to a function the program lists as a target |
| Shadow stack compatibility | `-C link-arg=/CETCOMPAT`, x86 and x64 | marks the file as working with the processor's shadow stack, which checks every return address (CET); ARM64 has no such mark. Where the processor has shadow stacks, Windows gives a program so marked shadow stacks by itself, in compatibility mode |
| Where imports are loaded from | `-C link-arg=/DEPENDENTLOADFLAG:0x800` | the DLLs a file imports are looked for in System32 only, never in the program's own directory or the current one, where somebody could have put a DLL of the same name |
| Address space layout randomization, data execution prevention | the linker's defaults (`/DYNAMICBASE`, `/HIGHENTROPYVA` for 64-bit files, `/NXCOMPAT`) | checked, not set |

`RUSTFLAGS` in the environment replaces these flags too. So the build scripts
of every crate whose output is in the package refuse a Windows build without
them (`packaging/windows/hardening.rs`), and a test on every platform checks
that `.cargo/config.toml` sets what that check asks for. llama.cpp is
compiled with `/guard:cf` as well: calls in objects compiled without it would
go unchecked, whatever the program is marked as.

**How it is tested.** `check-pe-imports.py` fails any file of the package
that lacks one of these properties, and `--guarded-objects` any object of
llama.cpp compiled without the guard. Two control DLLs, each without one of
the first two, must be refused. `tsubame-tsf-probe strict` starts itself with
strict Control Flow Guard and, where the machine has shadow stacks, strict
shadow stacks, and types through the text service.

Rust's standard library comes precompiled without Control Flow Guard, so the
indirect calls inside it are not checked. The hardening makes the files a
little larger and the engine host a little slower, most of all where it
builds a phrase's whole candidate list, because of the shadow stacks.

What the engine host and the inference process take away from themselves when
they start is in [ipc-security.md](ipc-security.md#the-hosts-own-confinement).

## COM bindings: hand-written vtables

TSF is a COM API, and `windows-sys` has no COM interfaces. Microsoft's
`windows` crate has them, and would bring sixteen packages into a DLL that is
loaded into every process, some of them other authors' code that runs at
build time. A COM interface is a table of function pointers in a fixed order
that does not change, so tsubame writes the tables out (`com.rs`). Every
interface is declared in one notation (`interface!`) with **all** of its
methods in order. `scripts/check-com-vtables.py` compares every declaration
with Microsoft's `windows` crate, which is generated from the Windows SDK's
metadata: the interface identifier, the method names in order, and the
parameters and return types of the methods tsubame uses. CI reads a
checksum-verified copy of that crate as data and never builds it.

`tsubame-frontend` forbids `unsafe`. In `tsubame-tsf` it is used where the
Windows API requires it and nowhere else, and every block says why it is
sound.

## Sandboxed applications

Why the user's ordinary host serves sandboxes, what they may do, and what an
attacker there gets is in
[ipc-security.md](ipc-security.md#sandboxed-processes).

**Where this applies.**

* **AppContainer applications**: Store applications, the Start menu's search
  box, the Settings application, parts of the shell. Windows offers them only
  text services that claim the *immersive support* category.
* **Low-integrity processes that are not AppContainers**: some browsers'
  sandboxed processes and older programs' protected modes. Windows loads the
  DLL there anyway.

Browsers do text input in their main process, which is not sandboxed, and
packaged desktop applications such as Windows 11's Notepad run at medium
integrity: ordinary applications here.

**How it works.**

1. *Windows loads the DLL there.* AppContainers can read and run its two
   DLLs, because `%ProgramFiles%` grants *all application packages* read and
   execute and the files inherit it.
2. *The DLL finds the host.* In a sandboxed process the IPC layer computes
   the name of the sandboxed endpoint (`...-s`) instead of the ordinary one,
   and checks the pipe it opens: labelled low, created by an ordinary process
   of the user.
3. *It never starts a host there.* A host started from inside a sandbox would
   inherit the sandbox. Until something else has started one, keys pass
   through as direct input.
4. *The host serves it under a stricter contract*
   ([ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection)):
   conversions with the user's dictionary and lessons, nothing taught, no
   list of the user's data and no change to it, limits of its own.

**Differences the user can notice:**

* What is typed and corrected in a sandboxed application is not learned. What
  was learned elsewhere applies.
* The language model does not check conversions there, and there is no live
  conversion: the text stays kana until Space.
* No list of suggestions appears, since it would show a sandbox the user's
  input history.
* Readings are limited to 512 kana; elsewhere to 1,365.

## ARM64

ARM64 Windows is not supported. The DLL builds for
`aarch64-pc-windows-msvc`, and the package that CI builds holds it under
`unsupported\arm64`; nothing loads it. Native ARM64 programs and emulated x64
programs share **one** 64-bit registry view, so the one registered path must
work for both. That takes an ARM64X file: one DLL with both kinds of code, or
a small forwarder that leads to the ARM64 or the x64 DLL, which needs a link
step that cargo does not do by itself.

## What has been verified

`tsubame-tsf-probe` (`crates/tsubame-tsf/src/bin/probe.rs`) is a program with
edit controls of its own. It selects tsubame as Windows does, types into them
with injected keys, and compares the document, the candidate window and the
text service's counters with what they must be. The *Windows frontend*
workflow runs it on GitHub's Windows machines against the installed text
service and, for ordinary and sandboxed programs, once more against what the
MSI installed:

* in a 64-bit program at ordinary integrity, in elevated 64-bit and 32-bit
  programs, in an AppContainer, at low integrity, and in a process with
  strict Control Flow Guard and shadow stacks (some of the machines have no
  shadow stacks, and the run says so);
* typing, converting, reconversion, live conversion, suggestions, the input
  modes, kana input through Windows' Japanese layout, a user's key and romaji
  tables, taking a commit back; password, read-only and private fields; a
  host that dies in the middle of a composition; private mode, over a host
  that is ended and one that finds no record of it: in a rich edit control, much
  of it in a plain edit control too, and typing and converting in Edge;
* a text field of the probe's own, with a text engine of its own, that
  refuses compositions or edits, now and then or always;
* the candidate window's place, look and mouse, its UI Automation events as a
  screen reader's client sees them, and UI-less mode, with the probe in the
  game's part;
* the marks of live conversion, with the language model. The probe
  photographs them in a rich edit control, a plain edit control, Edge and
  Notepad. All four show the blue line. A rich edit control draws the dashed
  line like the dotted one, so the mark of an unsure phrase is lost there.

`tsubame-settings-check` opens the windows of the settings program, uses
their controls, and photographs them in light, dark and high contrast and
enlarged. The state machine's own tests (`crates/tsubame-frontend/tests`) run
on every platform.

No automatic check covers:

* Store applications, the Start menu's search box and Settings themselves;
* Smart App Control, App Control for Business, antivirus products, and
  programs that accept only DLLs signed by Microsoft;
* a real keyboard: the probe sends virtual keys, also for the mode keys and
  the kana keys of a Japanese keyboard;
* Narrator, and a real full-screen game;
* two monitors, or a monitor's scale that changes while the candidate window
  is open;
* the look of the taskbar's input indicator;
* Office and other applications with text engines of their own;
* a Windows that is freshly installed.

[`windows-testing.md`](windows-testing.md) says how to try these by hand.

## Known limits

**The text service**

* **tsubame does not run while Smart App Control is on**, because its programs
  are not signed.
* **The touch keyboard can cover the candidate window** in an application that
  does not make room for it.
* **Taking a commit back and reconversion need the application's text.** They
  do nothing in applications behind the compatibility layer for the older
  input method interface. In some editors a changed reconversion can be
  undone only in part, or not at all
  ([reconversion.md](reconversion.md#formatting-and-undo)).
* **Undo is seen through keys.** A commit that is removed with the mouse or a
  menu stays learned.
* **Keys can be lost where an application will not be read or edited.** If it
  refuses the synchronous read of a new field, the first key there passes as
  direct input; if it lets no edit in for three keys and refuses the next one
  too, what was typed into the three is gone: tsubame cannot reach the
  document, and later the text would stand behind the keys that did.
* **After a host has hung**, conversion comes back up to a minute after the
  host does. If a host takes longer than three seconds to appear, what was
  typed by then can end up in the document unconverted, in Latin letters.
* **Elevated programs always have Microsoft IME's keys, romaji input and no
  live conversion**, since their host keeps no user data. That host runs on
  until the user signs out.
* **The host knows little of the text before the cursor**: what tsubame itself
  committed since the focus came, and for a reconversion the line around the
  selection.
* **A rule of the user's romaji table with a capital letter is never used**,
  because a capital starts a Latin word. The import warns.
* **The host serves 256 connections**, one for each thread that types. Beyond
  that, further threads get direct input.
* **Uninstalling leaves the DLL loaded** in running programs until they exit.

**The settings program**

* **Every request is made on the window's thread**, with limits of ten
  seconds a call and five to connect. A host that hangs freezes the window
  that long.
* **Another program of the same user can delay a window or make it open
  twice**, two dictionary tools among them, or keep the welcome from showing.
