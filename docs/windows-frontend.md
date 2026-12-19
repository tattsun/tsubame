# The Windows frontend

tsubame on Windows is a text service for the Text Services Framework (TSF):
a DLL, `tsubame_tsf.dll`, that Windows loads into every application the user
types in while tsubame is the selected input method. This document describes
how it is built, the decisions behind it, and, at the end, exactly what has
been verified and by whom. For installing and trying a build, see
[`windows-testing.md`](windows-testing.md).

> **Status.** Second milestone. It was written by an AI model without access
> to a Windows machine. It has been compiled, and exercised end to end on
> GitHub's Windows runner by a test program that types into edit controls of
> its own. **One person has installed it and typed with it, on one machine;
> nothing more has been reported.** See
> [What has been verified](#what-has-been-verified).

## Shape

```text
 application process (any; 64-bit or 32-bit)             engine host process
┌─────────────────────────────────────────────────┐     ┌──────────────────────┐
│ Text Services Framework                         │     │ tsubame-host.exe     │
│   │ keys, focus, edit sessions                  │     │  dictionary, engine  │
│   ▼                                             │     │  (later: learning,   │
│ tsubame_tsf.dll                                 │     │   the neural lane)   │
│  ├ TSF layer (crates/tsubame-tsf)               │     │                      │
│  │   translates; no decisions                   │     │                      │
│  ├ state machine (crates/tsubame-frontend)      │     │                      │
│  │   what a key does, what is displayed         │     │                      │
│  └ thread-free IPC client (tsubame-ipc::inline) │◄───►│  named pipe, one     │
│      short deadlines, no threads                │     │  connection per      │
└─────────────────────────────────────────────────┘     │  typing thread       │
                                                        └──────────────────────┘
```

* **`tsubame-frontend`** is pure, safe Rust with no operating-system calls.
  It holds the composition state machine: idle, composing (kana being
  typed), converting (phrases and candidates), and everything a key does in
  each. Its tests type through a real in-process engine host on every
  platform, including the cases that are hard to stage on a desktop: the
  host dying mid-composition, a host that is still loading, an older host, a
  refused request, a pushed update arriving at every possible moment, random
  key sequences.
* **`tsubame-tsf`** is the part that only exists on Windows. It turns key
  messages into the state machine's key events, the state machine's outcome
  into edits of the application's document, and its candidate page into a
  window. It makes no decision about what a key does.
* **The engine host** does all conversion. The DLL does not link the engine
  and does not map the dictionary, which keeps it small (about a third of a
  megabyte, see below) and keeps conversion bugs out of other people's
  processes.

### What works in this milestone

* **Typing and converting**: romaji → kana, Space to convert, a candidate
  window for the focused phrase (↑ ↓, Tab, PageUp, PageDown, digits to pick),
  ← → to move between phrases, **Shift+← → to make the focused phrase shorter
  or longer**, Enter to commit, Esc and Backspace to step back one level at a
  time, F6 to F10 and 無変換 to write the reading out as hiragana, katakana,
  half-width katakana, full-width and half-width letters. The key table is in
  [`windows-testing.md`](windows-testing.md) and is what the state machine's
  tests assert.
* **The forms at the end of every list** (TSU-123): all hiragana, all
  katakana, full-width and half-width letters of the keys typed,
  capitalised and lowercase, each labelled at the right of its row; ↑
  from the first candidate goes there. See
  [candidate-list.md](candidate-list.md).
* **Widths and Latin words as people expect them from other input
  methods**: full-width symbols and digits while typing, a full-width space,
  a capital letter to type a Latin word inside Japanese text. See
  [Widths and Latin words](#widths-and-latin-words).
* **Editing inside what was typed**: ← → Home End move the cursor, keys are
  typed and Backspace and Delete delete where it is; **Ctrl+Backspace right
  after Enter takes the commit back** as the conversion it was. See
  [The cursor, and taking a commit back](#the-cursor-and-taking-a-commit-back).
* **Microsoft IME's five input modes, visible, with the standard
  controls**: hiragana, katakana, half-width katakana, full-width
  alphanumeric and direct input; the mode's glyph (あ カ ｶ Ａ A) in the
  taskbar's input indicator, which can be clicked; 半角/全角, Alt+\`,
  変換 (from direct input) and the mode keys of a Japanese keyboard; the
  framework's compartments, where Windows and applications read and set
  the mode. See [Input modes](#input-modes).
* **Key tables as data**: every key that is not a plain character goes
  through a table. Microsoft IME's keys are the default; ATOK's and
  Kotoeri's can be chosen, and the user can lay a table of their own over
  any of them, in the format Google Japanese Input exports. See
  [Key tables](#key-tables).
* **Kana input**: the kana printed on a Japanese keyboard instead of
  romaji, as the keyboard layout says (the ろ and ¥ keys told apart), with
  the sound marks joining the kana before them; a setting, switched with
  Alt+ImeOn too. See [Kana input](#kana-input).
* **The user's romaji table**, in the place of the built-in one: a
  setting kept by the host, imported from Google Japanese Input's export
  format with the command-line tool. See
  [user-data.md](user-data.md#the-romaji-table).
* **Phrases come from the host** (`PHRASES`, `PHRASE_CANDIDATES` of protocol
  version 2) instead of being guessed, and choosing or resizing does not
  touch the reading on the connection.
* **A commit says whether the user chose it** (`COMMIT_CHOSEN` of protocol
  version 12): a phrase taken from the candidates other than the first, or
  written out with F6 to F10. The host keeps the language model from
  bringing back a spelling the user replaced with a choice, and holds a
  spelling chosen twice against it ([learning.md](learning.md#how-sure-a-lesson-is)).
  The rule is in the code the macOS frontend shares.
* **Password and private fields** use the host's secure-input setting; a
  commit that is taken back at once (Ctrl+Z, or deleting it with Backspace)
  is unlearned (`UNDO_COMMIT`).
* **A better answer pushed by the host** after Space replaces the first
  candidate only while the user has not touched the conversion. See
  [Pushed updates](#pushed-updates).
* **Reconversion (再変換)**: 変換 with nothing composed makes the selection,
  or the phrase at the caret, a conversion again; Escape puts the text
  back; applications can ask through the framework's reconversion
  function. See [Reconversion](#reconversion) and
  [reconversion.md](reconversion.md).
* **Live conversion**, on unless the user switches it off (`tsubame live
  off`, or the settings window), and never in sandboxed or elevated
  programs: the text converts while it is typed, as the engine host's
  display policy decides; Space converts what is on screen phrase by
  phrase; what the user chose is never replaced. See
  [Live conversion](#live-conversion). Nobody has typed with it on a real
  machine yet.
* **Suggestions while typing** (protocol version 6): a list under the
  composition, without Space, from the user's input history and the
  dictionaries. Its keys are in the key table; with Microsoft IME's: Tab
  or ↓ to enter it, Enter or a digit to commit, Ctrl+Delete to forget a
  phrase. See
  [Candidate window](#candidate-window) and [suggestions.md](suggestions.md).
* **Settings, word registration and the dictionary tool**, in a program of
  their own, opened from the mode icon's right-click menu, with Ctrl+F7 (word
  registration, with the selected text) and from the Start menu; the import
  of Microsoft IME's and Google Japanese Input's dictionaries, offered once
  after installation; a private mode for the whole engine. See
  [The settings program](#the-settings-program).

Not in this milestone: the
things listed under [Required for the product, not in this
milestone](#required-for-the-product-not-in-this-milestone).

## Being a guest in every process

This is the part that was designed first. A text service that misbehaves
takes other people's programs down with it.

### No panic leaves the DLL

Every function that Windows calls and that does more than read a flag runs
inside `guard::run`: the COM methods of every object, the exported functions,
the window procedure of the candidate window, the thread-pool callback. A panic is caught there and a
harmless value is returned (for a key: "not consumed"). After a panic the DLL
marks itself *poisoned* and from then on lets every key through untouched: its
state can no longer be trusted, and an input method that is absent is better
than one that is confused. The panic hook of the DLL's own copy of the Rust
runtime is replaced by an empty one, so nothing is written to the
application's standard error.

What this does not cover: a stack overflow and memory exhaustion abort the
process in Rust; they cannot be caught. Nothing in the DLL recurses deeply or
allocates in proportion to anything but the composition (which the protocol
limits), but this is an argument, not a guarantee.

### No unbounded wait, and no thread

The original IPC client has a reader thread per connection. A DLL that
creates threads in other people's processes makes their shutdown, their
sandbox policies and their debugging harder, and a thread cannot be cleaned up
safely when the process exits. So `tsubame-ipc` gained a second client,
`inline`, that has **no thread and never sleeps**: it does all its I/O inside
the caller's call, with a deadline, and is told the time by the caller. The
protocol is unchanged and both clients are tested against the same hosts. The
fuzz targets are unaffected (they cover the codec, which both clients share).

| Situation | What the user sees | Cost on the application's thread |
|---|---|---|
| Host running | conversion | one request per key; see the CI summary for measured times |
| No host | the DLL asks the thread pool to start the host (in a process whose job object keeps the programs it starts, only once a key has been typed there; until then a host counts as on its way, so that key is held). For three seconds after that, and for as long as a host that has answered says it is still loading its dictionary, a key starts a composition and stays in it as typed; the composition becomes kana as soon as the host can convert, without another key. With no host on its way (none installed, none came, or the DLL is waiting out the pause between starts of a host that keeps dying), keys pass through as direct input | one failed `CreateFile` per attempt; attempts are spaced out. While a composition waits, a timer looks every 25 ms for at most 10 s: a connection attempt when the link allows one, a status request at most every 40 ms to a host that is loading (each bounded as below) |
| Host slow or hung | the key that hits the deadline passes through or is kept unconverted in the composition | at most **100 ms** for a request, **50 ms** for connecting, once; then nothing is tried for 1 s, doubling to 60 s, and each attempt after such a pause gets only **30 ms** until the host has answered one call. A host that hangs for good costs one 100 ms stall and then 30 ms at ever longer intervals. `host_stalls` in the diagnostics counts them; `host_failures_*` count every request that failed, by why |
| Host refuses the connection (wrong owner, failed trust checks) | direct input | retried every 5 s |
| Sandboxed process (AppContainer, low integrity) | conversion through the host's sandboxed endpoint; if no host is running, direct input until one is (the DLL does not start one from a sandbox) | as "host running" or "no host", without the start |
| This process may not use a host (restricted token, system account) | direct input | decided once; never retried |
| Host dies mid-composition | the composition stays on screen; the next keys are added to it unconverted; when a new host is up the composition is sent to it again and becomes kana, without another key. Enter in between waits for that and then commits the kana; if no host comes, it commits the composition as it stands | as "no host" |

The rows "No host" and "Host dies mid-composition" are a decision: the
frontend keeps its own copy of the reading (kana plus pending romaji) and
re-sends it to a new host, rather than committing or discarding what is on
screen, and it does the same with keys typed before the composition began,
as long as a host is on its way. If the host stays away, the composition is
committed as it stands after 24 more keys, so that it cannot grow without
bound. The protocol makes the re-send exact (`SET_READING` then `INPUT`),
and the state machine's tests kill the host at every point of a composition,
hold a restarted host in its loading state while keys and Enter arrive, and
play random sequences of deaths, held starts and keys
(`crates/tsubame-frontend/tests/restart.rs`).

In [kana input](#kana-input) the keys that wait are kana: they are kept as
kana (with the keys pressed, for F9 and F10), shown with each sound mark
joined to the kana before it as the host joins them (か ゛ is shown as が),
and given to the new host as kana. A mark typed right after a kana the host
already had is joined to it at once in the frontend's copy, because the
host joins no mark to a reading it is given with `SET_READING`; without
that, か ゛ typed across a restart would be committed as か゛ (the random
test found it). Backspace takes a
joined kana whole, as the host does. The same tests run in kana input,
random restarts included.

Before December 2026 a key typed with nothing composed while the host
restarted went into the document as typed, and Enter committed pending
romaji as they stood. The probe's `host-death` check failed twice that way
in the 32-bit run (`ねko` and `ねkお` instead of `ねこ`): the rich edit
control had ended the composition `ねk` after the focus left the probe's
window and came back, and the keys after it met an idle text service and a
host that was not up yet. What took the focus was not found. Two
experiments on CI did not bring it back: the probe's thread waiting seven
seconds without handling messages in a composition, once in each of the
three runs, and the old steps of the check replayed four times in each run
with a thread of the probe watching the foreground window. Neither changed
the focus or ended a composition. Since then the probe waits for the
programs it runs while handling its messages, `host-held` decides itself
when the new host is ready (`tsubame-host serve --hold-warm-up`), and both
checks name any window that takes the foreground.

The DLL never creates a thread. The one piece of work that is too slow for a
key event, starting the host process, is handed to the process's existing
thread pool (`TrySubmitThreadpoolCallback`). Waiting for something the host
may push later (see [Pushed updates](#pushed-updates)) is done with a timer
of a hidden message-only window on the application's own thread: the
application's message loop calls the DLL, which looks at the pipe without
waiting and returns.

### Nothing typed is logged

The DLL has no log file. Its diagnostics (`trace.rs`) are counters, timings
and a handful of states; the functions that record them accept no text, so
there is no path from a document or a key to the diagnostics. With an
administrator-only registry switch they are also written to the debug output,
as fixed messages with a number. Types that hold text print their length under
`Debug`, in the frontend as in the protocol.

### Other precautions

* **The DLL is never unloaded** once the text service has been created (it
  pins itself). Code of the DLL can be called at times nobody can cancel (the
  candidate window's class, a queued thread-pool callback); ruling unloading
  out is simpler and safer than making it safe.
* **One thread per instance.** A text service belongs to the thread it was
  created on. A call from another thread is refused before it touches any
  state, and an object released on another thread is leaked rather than
  destroyed there.
* **No state is borrowed across a call into the framework**, because such a
  call can re-enter the DLL. A re-entrant call that would find the state in
  use is turned away and counted, not trusted to be impossible.
* **No environment variables, no per-user settings** decide what the DLL
  loads or starts, with one documented exception that starts nothing in an
  elevated program (the welcome's `WelcomeShown`, below). The DLL also runs
  inside elevated programs, where a path an unprivileged program can
  influence would be a privilege escalation. The user's choice of light or
  dark (`AppsUseLightTheme`, Windows' value) decides only the candidate
  window's colours: a program of the user that changes it changes the
  colours of an elevated program's candidate window, and nothing else.

## Keys and documents

TSF asks two questions about a key: *would you consume it?* (`OnTestKeyDown`)
and then *here it is* (`OnKeyDown`). An application may act on the first
answer, so the two must agree, and the document may only be changed inside an
*edit session* that the application grants, possibly later.

* Both answers come from `Machine::would_eat`, a function of the state that
  changes nothing. The state machine only changes "is there an engine" at
  moments that cannot fall between the two questions (key release, focus
  change). In addition the TSF layer remembers the answer it gave to the test
  and honours it when the key arrives: a key that was declined is declined
  again, and a key that was accepted but can no longer be handled is consumed
  and does nothing.
* `OnKeyDown` updates the state machine (which talks to the host) and
  *requests* an edit session. The session does not replay the key: it makes
  the document show what the state machine says **at the time the session
  runs**: committed text first, in order, then the composition text with its
  display attributes, then the candidate window. Sessions that are granted
  late, or after the application ended the composition on its own, therefore
  cannot write stale text.
* If the application refuses edits three times in a row, or will not accept a
  composition, tsubame stops composing in that place and passes keys through
  until the focus moves.
* What a key does is decided by the state machine alone
  (`tsubame-frontend/src/machine.rs`); the DLL maps virtual-key codes to its
  `Key` type and nothing more. Keys that Windows treats specially are
  consumed like the others while something is being composed: F10 does not
  open the application's menu, Tab does not leave the field. With nothing
  being composed every key except the mode keys and Space (which types the
  full-width space, as the other Japanese input methods do; Shift+Space types
  the ordinary one) is the application's.
* When the focus moves in the middle of a composition, the composition is
  committed where it is. When the application ends it (a click elsewhere),
  the text stays as displayed and the host is told what was left in the
  document.

Display attributes: typed text gets a dotted underline, converted text a solid
one, the focused segment a bold one, and a phrase of a live conversion that
the language model was unsure of a dashed one (`TF_LS_DASH`; [Live
conversion](#live-conversion)). A squiggle was not used for that: it reads
as a spelling mistake. A phrase the model changed (TSU-86) has the same
lines in blue, solid, dashed when the model was also unsure of it, and bold
when it is the focused segment: three more attributes, the only ones with
a colour (`crLine`, `#0078D4`, `tsubame_look::MODEL_LINE`). Nothing else
has a colour, and the text and its background never do, so applications'
themes are respected. The blue is one colour for light and dark pages
alike: the text service cannot know the application's background, and
`#0078D4` has a contrast of at least 3:1 against white, black and the
candidate window's backgrounds (a test checks it). In high contrast the
three are drawn without a colour, as the others are (the attribute is
looked up each time the application asks, `attrs.rs`). An application
that ignores `crLine` shows the ordinary line.

### Candidate window

A small GDI pop-up made by the DLL on the application's thread, never
activated (the application must keep the keyboard), topmost, and owned by
the application's window while it is on screen.

* **Look** (TSU-22, part 1). A flyout in Windows 11's manner, in the
  settings program's colours (`crates/tsubame-look`, shared by both):
  light or dark as the user has chosen for applications
  (`AppsUseLightTheme` under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`,
  the documented value the Settings app writes; light where it is not set
  or cannot be read), and in a high-contrast theme only the scheme's
  system colours (window, text, highlight), with nothing shaded. The
  selected entry has a rounded fill and a short mark in the accent colour,
  as Windows 11's lists have; in high contrast it is in the highlight
  colours. Windows 11 is asked for rounded corners and a frame in the
  theme's colour (`DWMWA_WINDOW_CORNER_PREFERENCE`, `DWMWA_BORDER_COLOR`);
  the window draws a frame of its own too, which is all Windows 10 shows.
  Each paint is drawn off screen (shapes anti-aliased on a 32-bit bitmap,
  text with GDI over them) and put on screen at once. Sizes are in
  `layout.rs`, plain arithmetic with tests. The list of suggestions is
  the same window and looks the same.
* **The model's candidate** (TSU-86). In the list of a phrase that the
  language model changed, the model's spelling has a small four-pointed
  star (✦) at the right end of its row, in the accent colour, or in high
  contrast in the colour of the row's text. The window is made wider by
  the star's room when a page has one. It is drawn as a shape on the
  canvas (`Canvas::sparkle`), not as a character, so it looks the same in
  every font. When there is no memory for the picture, the window draws
  plain rectangles and no star. Screen readers are told in the entry's
  `ItemStatus` (below).
* **The labels of the block of forms** (TSU-123). The entries at the end
  of every list (すべてひらがな, すべてカタカナ, 全角英字, 半角英字,
  先頭だけ大文字, すべて小文字; [candidate-list.md](candidate-list.md))
  have their label right-aligned at the end of their rows, as text in the
  colours of the entries' numbers (the secondary text colour, the selected
  entry's text colour on its row, the scheme's text colour in high
  contrast). A page that has one is wider by the widest label and room
  before it; a row has a label or the model's star, never both. The label
  is the entry's `ItemStatus` too, and the diagnostics say which rows were
  drawn with one (`labels=`).
* **An application that runs an older version** (TSU-96). An update
  cannot replace the text service in a program that has it loaded
  ([installer.md](installer.md#upgrading-while-tsubame-is-in-use)): that
  program keeps the text service it had, which talks to the new host,
  until it is restarted. The text service asks the host for its version
  once per connection (`HostEngine::host_version`, from `STATUS`, which
  every protocol version has, sandboxed connections too), so no protocol
  change was needed. When the host's version is later than the DLL's own,
  the first list the program shows, of candidates or suggestions, has two
  lines under a thin rule:
  「このアプリでは前のバージョンの tsubame が動いています。」
  「アプリを開き直すと新しいバージョンになります。」
  (`notice.rs`). The window is made wide and tall enough for them. They
  stay while that list is on screen, whatever it lists meanwhile, and the
  process never shows them again once it has gone. Nothing takes the
  focus, and nothing comes where tsubame composes nothing (password
  fields, secure desktops). A screen reader is told the note once, after
  the list's own announcements, as a UI Automation notification
  (`UiaRaiseNotificationEvent`, looked up at run time, activity
  `tsubame.older-version`), and finds it as the list's help text while it
  is shown. In UI-less mode (below) the application draws the list, and
  the note waits for a list tsubame draws. Text services of v0.1.0 to
  v0.3.0, made before this note, show nothing; for them, and for every
  version, the settings program's 更新 page names the programs that still
  run one ([updater.md](updater.md#installing-while-the-text-service-is-loaded)).
  The diagnostics report `version=` and `note=` (`unseen`, `shown`,
  `done`) and count `notes_shown` and `notes_announced`.
* **Switching while it is open.** The theme is read when the window is
  made, each time it comes on screen, and whenever Windows tells its
  windows that the colours or the theme changed (`WM_SETTINGCHANGE`, which
  the Settings app sends with `ImmersiveColorSet` after switching light
  and dark; `WM_SYSCOLORCHANGE` and `WM_THEMECHANGED` when high contrast
  goes on or off). Reading it costs one registry value and one system
  parameter (`time.theme` in the diagnostics). The probe checks light and
  dark from the screen's pixels with the window open; switching high
  contrast on the CI runner ends the composition (the probe's text box is
  empty afterwards, so the window closes with it), and there the probe
  checks the window opened again in high contrast.
* **The mode button's menu** stays Windows' own popup menu, drawn by
  Windows in the application's process. Windows draws it in the
  high-contrast colours; it has no documented dark look for menus: the
  call that makes them dark is undocumented and applies to every menu of
  the process, so the text service does not make it inside other people's
  programs. The menu is therefore dark only in applications that made
  their own menus dark. Drawing a menu of our own (owner-drawn items, or a
  window of the text service's) is possible and would have to bring its
  own keyboard handling and accessibility; it was not done.
* **The mouse** (TSU-22, part 2). A click on a candidate takes it as its
  digit does (the phrase takes it, the window closes, the next phrase has
  the focus); a click on a suggestion commits it as its digit does once
  the list is entered. A list of more than one page has two buttons under
  its entries, an up and a down chevron, for the page before and after,
  as PageUp and PageDown (a button with no page there is greyed and does nothing), and
  the wheel over the window turns pages too, a notch towards the user to
  the next. A click counts where the button is released, on what it was
  pressed on, as Windows' buttons do; the window keeps the pointer while
  the button is held. What the pointer is over is shaded (outlined in the
  highlight colour in high contrast). The window answers
  `WM_MOUSEACTIVATE` with `MA_NOACTIVATE` and has `WS_EX_NOACTIVATE`, so
  a click never takes the foreground or the keyboard from the
  application. The wheel reaches the window when Windows sends it to the
  window under the pointer ("Scroll inactive windows", on by default in
  Windows 10 and 11); otherwise it goes to the application, as before. A
  click is passed to the text service with the text of the entry that was
  under the pointer, and is dropped if the list has moved on since it was
  drawn (a list of suggestions can be a key behind); what it does then is
  what the keys do, through the same state machine, edit session and
  window update.

* **Position** comes from `ITfContextView::GetTextExt` for the focused
  segment. When the application answers `TS_E_NOLAYOUT` (it has not laid the
  new text out yet) the window is placed at the last known position, else at
  the system caret, else at the corner of the application's window, and it is
  moved when the application announces a layout change
  (`ITfTextLayoutSink`), through a read-only edit session. For the list of
  suggestions both happen after the key, from a timer (below).
* **Mixed-DPI setups** (TSU-22, part 3). The window is created on the
  application's thread and so has the thread's DPI awareness, and declares
  none of its own, as Microsoft's requirements ask; the rectangle the
  application reports and the coordinates the window is placed with are
  therefore in the same space, whatever that space is, without arithmetic
  of our own. An application may change its thread's awareness as it goes
  (programs that mix old and new windows do): a window made in another
  awareness than the thread has when it is shown is replaced by a new one
  (`windows_replaced` in the diagnostics). Sizes are computed from the DPI
  Windows reports for the window once it is on the monitor the text is
  on, read again each time it is shown, and again when Windows says the
  DPI changed under it while it is open (`WM_DPICHANGED`: the monitor's
  scale was changed, or the window moved to another monitor). A
  per-monitor-aware application gets a sharp window of the right size on
  each monitor; a DPI-unaware application gets one that Windows scales
  (blurrily) along with the application. The window is kept inside the
  work area of the monitor the text is on, below the text if it fits and
  above it otherwise, moved left at the right edge, never past the left
  one (`layout::place`, with tests, also for monitors left of and above
  the primary one, whose coordinates are negative).
* **Owner and events** (Microsoft's requirements: "Owned window", "IME
  candidate window interaction with light dismiss surfaces"). While it is
  on screen the window is owned by the top-level window of
  `ITfContextView::GetWnd` (else of the window with the keyboard), "so it
  can display over the currently running app", in Microsoft's words; it
  is let go when hidden, so that it does not go down with a
  dialog that closes. A window of another thread is never taken as the
  owner: that would join the two threads' input. If the owner closes
  while the window is up, Windows destroys the window with it; the window
  notes that and the text service makes another. Showing, hiding, moving
  and resizing it are announced with `EVENT_OBJECT_IME_SHOW`, `_HIDE` and
  `_CHANGE` (`NotifyWinEvent`, `OBJID_CLIENT`), so pop-ups that close when
  another window comes up (a search box's suggestions) can tell an input
  method's window apart.
* **Screen readers** (TSU-22, part 4; Microsoft's requirements: "IME
  accessibility"). The window is a UI Automation provider (`access.rs`)
  and follows the convention Microsoft gives for candidate lists, to the
  letter:
  * the list's `AutomationId` is `IME_Candidate_Window` for the
    candidates of a conversion and `IME_Prediction_Window` for the list
    of suggestions;
  * it raises `MenuOpened` when it comes on screen and `MenuClosed` when
    it goes (both, in that order, when Space turns the suggestions into
    candidates while it is open);
  * when the selected entry changes, by a key, another page or the list
    opening with one selected, it raises `SelectionItem_ElementSelected`
    on that entry, whose `SelectionItemIsSelected` is then true;
  * each entry's `Name` is its candidate or suggestion; the language
    model's candidate (TSU-86) has the `ItemStatus`
    「言語モデルが選んだ候補」, which a reader says after the name, and an
    entry of the block of forms (TSU-123) its label (「すべてカタカナ」, …).

  Beyond the letter: the list is a `List` named 変換候補 or サジェスト with
  the Selection pattern; each entry is a `ListItem` with its place in the
  whole list and the list's size (`PositionInSet`, `SizeOfSet`, so that a
  reader can say "2 of 64"), its rectangle on screen, and the Invoke
  pattern, which chooses it as a click does (posted to the window, so
  that the call returns at once, and dropped if the list has moved on by
  then). The optional `HelpText` Microsoft mentions for more about a
  candidate is not given. Nothing takes the keyboard (the application
  keeps it), and `Select` on an entry that is not the selected one is
  refused: moving the selection is the keys' business, choosing is
  Invoke's.

  UIAutomationCore.dll is not linked, which would load it into every
  application: it is loaded from System32 the first time a client asks
  the window for its provider (`WM_GETOBJECT` with `UiaRootObjectId`), or
  when the window opens while Windows says a screen reader runs
  (`SPI_GETSCREENREADER`, which Narrator sets) or something in the process
  has loaded it already, and events are raised only while it says clients
  listen. The providers run on the window's thread
  (`ProviderOptions_UseComThreading`), refuse calls from any other, and
  read only what the window shows: nothing more of the document. What the
  list shows can then be read by other programs, as anything on screen
  can, within Windows' integrity rules for window messages (a program
  below the application's level gets nothing); in a password field there
  is no list. `access_answers`, `access_events` and `entries_invoked` in
  the diagnostics count what UI Automation asked and was told. The probe
  has a UI Automation client of its own (`src/bin/probe/uia.rs`, the
  native `IUIAutomation` as screen readers use it) that watches these
  events on the desktop and reads the list from another thread.
  Registering those handlers on the desktop waits until every visible
  top-level window has answered UI Automation, other programs' windows
  too. On a test machine, one visible window of another program that had
  stopped handling messages held the first registration for 82 s, until
  that program ended; a hidden one held nothing. So the probe gives the
  registration 10 s, and 60 s in all. The 10 s count from when the
  desktop's element exists (making the client and finding the desktop
  run none of tsubame's code: Windows loads its UIAutomationCore.dll,
  which is cold in a 32-bit program) and not while a visible window of
  another program fails to answer a message within 250 ms (and all of
  the probe's and tsubame's do). The `access-watcher`
  note says how long each call took and which windows did not answer
  (TSU-87). How
  Narrator reads it is a person's check
  ([windows-testing.md](windows-testing.md#narrator)).
* **Games: UI-less mode** (TSU-22, part 5; Microsoft's "UILess Mode
  Overview"). A full-screen game draws the input method's lists itself,
  in its own style, and wants no window of the input method's over it.
  The framework's way to do it is the UI element: before a list comes up
  (the candidate window, or the list of suggestions) the text service
  announces it to the thread's `ITfUIElementMgr` (`BeginUIElement`), and
  the application's `ITfUIElementSink` answers whether the text service
  shows its window. An application that draws the list answers no: the
  window stays hidden, and the list reaches the application through the
  element, an `ITfCandidateListUIElement` (`elements.rs`): every
  candidate on all pages (not only the nine on screen), the one
  selected, where the pages start and which is current, and a name (変換候補
  or サジェスト, as for screen readers). Each change is announced
  (`UpdateUIElement`) with flags saying what changed, the first time all
  of them, as Microsoft's rule asks, and the end of the list too
  (`EndUIElement`). Through `ITfCandidateListUIElementBehavior` the game
  selects an entry, chooses the selected one or leaves the list, which
  do what the arrow keys, its digit and Escape do (the state machine's
  `select_listed`, `choose` and `leave_list`, tested against those keys).
  A game may change its mind while a list is up (`ITfUIElement::Show`):
  the window then comes or goes at once. The pages are runs of nine
  that do not move when the selection does (Microsoft asks for paging,
  not scrolling, so that the game's pages stay put); a game cannot set
  pages of its own (`SetPageIndex` is not supported). The text service
  is registered as *UI element enabled*, which is what a thread that
  takes only such text services (`TF_TMAE_UIELEMENTENABLEDONLY`) looks
  for; in such a thread the window is not even prepared in advance. An
  application without a sink, nearly every one, is answered yes by the
  framework: nothing changes there, apart from the announcement. The
  element gives only what the window would show, and the document
  manager the composition is in, which the application gave the
  framework: nothing more of the document. The element manager is in the
  application's own process, so sandboxed and elevated applications are
  no different. `elements_begun`, `elements_drawn_by_app`,
  `element_updates` and `element_acts` in the diagnostics count what was
  announced and done. The probe plays the game (`src/bin/probe/uiless.rs`:
  a sink on its thread manager that answers no and reads the element at
  each update); a real game is a person's check
  ([windows-testing.md](windows-testing.md#game)).
* **The touch keyboard** is not avoided: Microsoft asks that the
  candidate window not be drawn under it, through `IFrameworkInputPane`
  (its position, or its Showing and Hiding events). That interface is a
  COM class created through the registry in every application the window
  appears in, elevated ones included, and has not been looked at for that
  yet; until it has, the window can be covered by the touch keyboard in an
  application that does not make room for it.
* Checked on the CI runner with one display, its scale changed to 150%
  and back while the window is open (in a larger display mode): there
  Windows tells no window of the change, neither the candidate window nor
  a plain per-monitor-aware window the probe opens beside it to find out
  (`WM_DPICHANGED` counted 0 and 0), so the open window keeps its size,
  and the window shown again afterwards has the new DPI and its layout's
  height there. The probe would fail if either window were told and the
  candidate window did not follow. The handling of `WM_DPICHANGED` itself,
  and **two monitors**, are therefore left to a person
  ([windows-testing.md](windows-testing.md#several-monitors)).
* **Suggestions** use the same window while typing, placed the same way
  under the composition, but **drawn after the key, not in it**. The key's
  edit session updates the composition and starts a timer (the second
  timer of the text service's hidden window, next to the one that looks
  for pushed updates); it reads no rectangle and touches no window. Windows
  delivers the timer message once the thread has no key, posted message or
  paint left, so the composition is on screen first and a burst of keys is
  usually drawn once (a timer that falls due while keys are still arriving
  can go off between two of them, never inside one). The timer's read-only edit session reads the rectangle and
  measures, places and shows the list, if the focused document still has
  the composition; a layout change re-arms the same timer instead of
  asking for a session of its own. The window is only repainted when it
  stays in place at the same size, and keeps its width while the
  composition grows from the same place. A key that leaves nothing to list,
  or starts another composition, or ends a conversion, hides the window at
  once, so no list stays up for text that is gone. Where the application's
  loop never delivers the timer, a key draws the list itself once it has
  waited 100 ms. What this saves and costs is in
  [suggestions.md](suggestions.md#speed-does-it-slow-a-key-press).
  Candidates and suggestions never show at once:
  Space replaces the suggestions with candidates. The list is numbered
  once it is entered. While the selected entry came from the history,
  the list ends with a line saying that Ctrl+Delete removes it. The state
  machine decides when there is a list, at all only:
  * while typing;
  * with the cursor at the end;
  * outside a Latin run;
  * in an ordinary field.

  So the window shows nothing in a private field, whatever the host
  sends.

### Phrases and their candidates

Space asks the host for the best conversion **in phrases** (`PHRASES`). The
state machine keeps the phrases; ← → move the focus between them, the
candidates of the focused phrase come from `PHRASE_PAGE` (protocol version
8; its first page is what `PHRASE_CANDIDATES` gives, which always includes
the phrase in hiragana and katakana), and Shift+← → ask for the
conversion again with the focused phrase one character shorter or longer and
everything before it as the user left it. None of these requests changes the
reading on the connection, so the first milestone's detour (set the reading
to one segment, ask, set it back) is gone, and with it the frontend's own
guess at where phrases end.

**A list longer than 64.** The window opens on the first 64 candidates of
the phrase's list. When the user moves past the last one there is, with
Space, ↓ or PageDown (on the window page that has it), the state machine
asks for the next 64 and goes on into them; the footer says `64/64+`
while the list may go on. Going back (↑, PageUp, from the first to the
last) never asks: what was received stays, at the place it was shown, and
a page only adds after it what is not there yet. Digits pick from the
window page shown, wherever it is in the list. A host restarted in between
answers with the list's first page again (it has no list for the new
connection); nothing of it is new, so the state machine asks once more
and gets the page after. Against a host of version 7 or older the list is
the 64 of `PHRASE_CANDIDATES`, as before. Up to 1,024 candidates; `こう`,
with the most, has 505.

What the user ends up with is committed as one text (`COMMIT`); the host
compares it with its own first choice and learns from the difference, so a
resized phrase and a chosen candidate teach it without the frontend knowing
anything about learning. If the very next thing the user does is take the
commit back (Ctrl+Z, or as many Backspaces as it had characters), the state
machine tells the host (`UNDO_COMMIT`) and the lesson is unlearned. It can
only see this through keys: a commit removed with the mouse or a menu is not
noticed, and the lesson stays.

Against a host that only speaks protocol version 1 (an old host left running
across an update) the state machine converts the whole reading as one phrase
with the candidates of version 1.

### Widths and Latin words

What the keys type in Japanese input was changed to what a person coming
from Microsoft IME or Google Japanese Input expects
([parity.md](parity.md), section 1). What those two do was taken from their
documentation and, for Google's, from the Mozc source as summarised in
`parity.md`; **nobody compared the three side by side**, and where this text
says what the others do, that is an AI model's reading, to be checked on the
owner's machine.

| | tsubame now | Followed |
|---|---|---|
| Symbols (`?` `!` `(` `)` `"` …) | full-width while typing and in what is converted (`？`); `\` is `￥`, the quotes are `’` `”` | both show full-width symbols in the composition by default |
| `-` `,` `.` `[` `]` `/` `~` | `ー` `、` `。` `「` `」` `・` `〜`, by the host's romaji table, as before | both |
| Digits | shown full-width while typing (`２０２４`) and committed so by Enter; **the engine is given them as typed**, so a conversion has them half-width (`2024年`) and offers the full-width form further down | both show full-width digits in the composition. For the converted form Mozc remembers the last form chosen and starts with half-width; what Microsoft IME does was not found in a document. tsubame does not remember a choice of width |
| Space with nothing typed | full-width; Shift+Space is left to the application (half-width) | both |
| A capital letter | starts a *Latin run*: keys go in as typed, half-width, digits and symbols included (`Windows11`, `Wi-Fi`), until the text is committed or the cursor moves | Mozc's default (Shift switches to alphanumeric for the rest of the composition). Microsoft IME: not found in a document |
| A small letter after two or more capitals (`PC`, `USB`) | kana again: `PCwokau` is `PCを買う` | Mozc, as the AI model that wrote this remembers its behaviour; not in `parity.md`'s sources. If the others keep `PCw…` Latin, this is the line to change (one condition in `Machine::type_char`) |

Not done, and different from at least one of the others as far as known: a
comma or a full stop between digits stays `、` `。` (`１、０００`); no
automatic Latin for `http`; the pending consonant of a syllable is shown
half-width (`ｋ` in the others).

**Where the rule lives, and why that is a compromise.** The symbols are made
full-width by the state machine before the key is sent to the host, and the
digits by the state machine when it displays the reading. Both rules belong
to the romaji table or to a width setting in the host, next to the seven
symbols the table already handles. A user's romaji table that gives a
symbol key a meaning (AZIK uses `;`, Google's table has `t'i`) works all
the same: the host reads every table it types with through the rule the
state machine sends keys by (`tsubame_ipc::proto::input_symbol`), so a rule
for `;` is one for `；` ([user-data.md](user-data.md#the-romaji-table)).
That also makes the built-in table's `n'` (ん) work, which it did not while
the apostrophe arrived as `’`. What a table cannot change is the width of
a symbol no rule takes: it is full-width. They are in
the frontend because that could be done without changing the shared core
while two other changes are being made there; moving them is a protocol
question (a table can already be replaced over the protocol) and is listed
under the weaknesses.

A Latin run never goes to the host key by key: the state machine appends
the characters to its copy of the reading and sends the whole reading
(`SET_READING`) before the next thing that needs the host. The engine
passes Latin text through a conversion unchanged.

### The cursor, and taking a commit back

The host's composer appends keys at the end of the composition and its
backspace deletes there; it has no cursor. The state machine therefore
gives the host **only what is in front of the cursor** and keeps what is
behind it. Moving the cursor costs one `SET_READING` with the next key
(the keys after that are ordinary `INPUT`s again), romaji is put together
where the cursor is, and before a conversion or a commit the whole reading
is sent. The typed keys (which F9 and F10 write) are kept for both sides;
they are lost only for a syllable that an insertion or a deletion splits.
The DLL puts the application's cursor where the state machine has it, and
at the end of the composition if the application will not have it inside.

**Ctrl+Backspace as the very next key after Enter** puts the composition
back as it was before the Enter: the same phrases, the same choices. Three
things happen: the host is told to forget what the commit taught it
(`UNDO_COMMIT`), the state machine restores what it had, and the DLL, in an
edit session, checks that the committed text still stands directly in front
of the cursor with nothing selected, and starts a composition over it.
Nothing is deleted or replaced unless the text that is there is exactly the
text that was committed. If it is not, or the application will not show its
text, the commit stands, the host is told of it again, and the key has done
nothing.

That check needs the application's text. Applications that implement the
framework themselves have it (the rich edit control in CI; Notepad,
browsers and Office are expected to, untested). Applications that reach the
framework through Windows' compatibility layer for the older input method
interface do not show committed text to a text service; there the key does
nothing. The other input methods cover those applications through that
older interface's reconversion messages, which tsubame does not use.

### Reconversion

変換 with nothing being composed (the key table's `Reconvert`; ATOK's is
Shift+変換) asks the state machine for a reconversion
(`Outcome::reconvert`), and the DLL does the rest in **one read-write edit
session**:

1. It brings the document up to date, so that whatever waited to be
   committed is in.
2. It reads the selection, and up to 128 UTF-16 units on each side of it
   (at most 4096 units of selection; a longer one is left alone).
3. It hands that to the state machine. The state machine keeps the line
   and 64 characters on each side, asks the host (`RECONVERT`, protocol
   version 4), and says which characters became the conversion.
4. It starts a composition over exactly those characters of the range it
   read, after comparing their text once more.

The composition then shows the conversion, which reads the same as the
document, and the candidate list opens. **Nothing is written** for that:
the composition is made of the document's own characters (`Doc::in_place`).
From here on it is an ordinary conversion, and Escape at the reading puts
the original text back as final text. While it lasts, `edit::render` and
`edit::finish` write only what differs from what the composition shows, and
where they can each character over the characters it stands for
(`diff::pieces`), because the application gives written text a format of
its own choosing: a rich edit control, that of the first character
replaced. So formatting survives an unchanged commit, a cancel through the
reading and the untouched phrases of a change. Typed compositions are
written whole, as before. Details, the sources, what was tried and does
not help, and what undo does: [reconversion.md](reconversion.md#formatting-and-undo). Because all of it happens inside one session, the application cannot
change the document between what the host was given and what becomes the
composition. If the composition cannot be started, the text stays as it
was, and the state machine is told that the conversion ended there.

Some characters end the text that may be sent, like a line break:

* U+FFFC, which is how an embedded object (a picture) reads;
* U+FFFD, which is what a broken surrogate of the document reads as;
* the Unicode line and paragraph separators.

So a reconversion never includes them, and writing the text back cannot
destroy an object. Positions are translated between UTF-16 units and
characters by the state machine (`Surrounding::from_utf16`, `utf16_range`),
which is tested on every platform.

Applications can ask too. The text service registers a function provider
when it is activated (`ITfSourceSingle::AdviseSingleSink` with
`IID_ITfFunctionProvider`, as the documentation says a text service does,
and as Mozc does). It hands out `ITfFnReconversion`:

* `QueryRange` answers without reading the document: the range it was
  given, or "no" while something is composed, outside the focused
  document, in a transitory document (below), or where nothing may be
  composed.
* `Reconvert` requests the same edit session as the key, over the given
  range. An empty range is a caret.
* `GetReconversion` (candidates for an application that draws them itself)
  returns `E_NOTIMPL`.

The objects follow the existing COM patterns: hand-written vtables
checked against Microsoft's bindings, every entry point inside the panic
guard and on its own thread only, and no thread of their own.

Like taking a commit back, this needs the application's text. For
applications behind the compatibility layer for the older interface the
framework makes a *transitory* document (`TS_SS_TRANSITORY`), which holds
what is being composed and not the application's text. tsubame does not
read it for a reconversion: the key does nothing there, and `QueryRange`
says no. Mozc covers those applications by sending them the older
interface's reconversion request (`IMR_RECONVERTSTRING`) itself; tsubame
does not, yet.

### Pushed updates

A host with a second, slower source of conversions (the neural lane) pushes
a better answer for the same reading some time after it has answered
(`UPDATE`). This milestone uses it in the "Space to convert" flow only:

* After Space the DLL looks for an update every 25 ms for at most 1.5 s, from
  a window timer, without waiting.
* An update is applied only if it is for the reading on screen (the protocol
  tags both with a revision) **and the user has done nothing to the
  conversion**: no candidate chosen, no focus moved, nothing resized, the
  list not opened. Then the phrases on screen are replaced by the update's,
  and what was shown before stays reachable as the next candidate.
* After any of those, an update is dropped: nothing the user chose changes.
* An update can still arrive between the user reading the screen and
  pressing Enter. That race is inherent in replacing text after showing it;
  the 1.5 s limit bounds how late it can happen.

### Live conversion

Settings of the user, kept by the engine host with the key table's and
read the same way (`live`, **on by default**, and `live.enter`;
[user-data.md](user-data.md#settings)). It was off by default until
TSU-51; a user who switched it off with an earlier build left nothing on
disk to say so and has it on again after updating
([user-data.md](user-data.md#live-conversion)). The elevated host, which
keeps no user data, answers off: the user's choice cannot be read there.
Switched off, nothing in this document changes: the requests are the ones of protocol 2, and the tests
of that path are the same as before live conversion existed. On, the engine
host runs the display policy ([live-conversion.md](live-conversion.md)) and
the DLL shows what it says:

* **The host owns the reading and the caret.** A composition that starts
  in hiragana mode while live conversion is on is a live one. Its keys are
  the key table's for a composition (Microsoft IME's, ATOK's, Kotoeri's or
  the user's own), and each is an `EDIT` of protocol 7 at the caret
  (insert keys, Backspace, Delete, move the caret),
  and the reply (`DISPLAY`) is what to show: the reading in pieces, each
  converted or still kana, the pending keys at the caret. The state machine
  keeps the last display and nothing else; the two copies of the reading of
  an ordinary composition ([the cursor](#the-cursor-and-taking-a-commit-back))
  do not exist here.
* **Between keys** the host pushes a new display when a pause converts the
  word at the caret or the model answers. The DLL looks for one from the
  same window timer as for [pushed updates](#pushed-updates), every 25 ms,
  until 1.5 s after the last key or change (the longest pause the host
  adapts to is 1.2 s), while the host says that more may come. A display for
  an older revision is not shown.
* **Space** converts what is on screen, phrase by phrase, with the
  candidates of each, exactly like an ordinary conversion: the DLL settles
  the pending keys and puts the caret at the end (`EDIT`), says that the list
  is open (`CONVERTING`, after which nothing automatic changes the display),
  and asks for `PHRASES`, which the host answers with what it shows, the
  words still kana converted. Escape or Backspace goes back to live typing
  (`CONVERTING` off). Typing on commits the conversion, as everywhere in
  Windows input: **what the user chose is committed and cannot be replaced
  by anything the host does afterwards**. `DECIDE`, which keeps a choice
  inside a composition that goes on, is not used by this frontend.
* **Enter** commits what is shown, or first converts what is still kana
  (`EDIT` flush), as the setting `live.enter` says: `twice` (the default
  since TSU-60: the first Enter converts and shows it, the second commits;
  if converting changes nothing, the first commits), `shown`, or
  `convert`.
* **A capital letter** starts a Latin run as in an ordinary composition; its
  keys go into the reading as typed (`EDIT` with the whole reading) and are
  converted with it.
* **Kana input** ([below](#kana-input)): a key sends its kana as the edit,
  never a Latin run, and the host joins a sound mark to the kana in front
  of it, as in an ordinary composition.
* **Suggestions** ([suggestions.md](suggestions.md)) come with each display
  while the caret is at the end, and the list works as in an ordinary
  composition, with the same keys: Tab or ↓ enters it, Enter or a digit
  commits an entry, Esc goes back to the live composition as it was, a
  character commits the selected entry and starts the next composition
  (live again), Ctrl+Delete forgets an entry of the history. A display the
  host pushes between keys leaves the list as it is. Committing an entry
  teaches the host its whole reading, as outside live conversion.
* **Leaving live conversion.** F6 to F10 and 無変換 write the whole
  reading another way, as in an ordinary composition (F9 and F10 the keys
  typed, which the state machine keeps for keys typed and deleted at the
  end of a live composition); the composition goes
  on as an ordinary one, from its reading, and what was converted shows as
  kana again (Space converts it). So do switching to another input mode
  (katakana, full-width letters: they spell the text, not the converter),
  and losing the host in the middle of a composition. That composition then
  waits for the host as any other does while it restarts or loads its
  dictionary (the keys typed meanwhile stay as typed, become kana when it
  answers, and Enter waits for that). A key typed with nothing composed
  while no host answers starts such an ordinary composition too: whether
  live conversion is on cannot be asked then. The composition after that is
  live again. Ctrl+Backspace after a live commit brings the text back as
  kana.
* **Reconversion** ([above](#reconversion)) is never live, whatever the
  setting: the user asked for that conversion by hand. It is the same
  ordinary conversion as with live conversion off; the host runs no policy
  on it and pushes nothing for it, and its commit is learned from as a
  reconversion. Escape goes back to its reading as an ordinary composition
  (kana until Space), and once more puts the text back. 変換 with a live
  composition on screen converts it, as Space does; it reconverts only with
  nothing composed. Checked by the frontend's tests, the host's tests and
  the CI probe (`live-reconversion-kept`); not by a person.
* **When the setting is read.** Whether live conversion is on is asked
  (`GET_SETTING` of `live`; of `live.enter` too when the settings'
  generation moved) when the focus comes to a place and when a key is
  released with nothing composed, at most once per composition and once
  after Japanese input is switched on, so that the key that starts a
  composition never waits for it. It is also asked again when the user's
  keys are ([Key tables](#key-tables)): after a key release, at most once a
  second, the settings' generation is asked for, and when it moved, live
  conversion's settings are read again at once if nothing is composed, or
  at the release that ends the composition. A change made with `tsubame
  live` or the settings window is then used from the next composition in a
  program the user goes on typing in, with no focus change; a composition
  on screen when the change is seen stays as it began. When nothing has
  changed this costs no request beyond the key table's one. A host from
  before protocol 7 is asked once per connection.
* **The keystroke.** A key of a live composition is one request, as an
  ordinary key is; the host runs the policy before it replies. `bench ipc`
  times both ([live-conversion.md](live-conversion.md#with-edits-and-through-the-host)).
* **Phrases the model was unsure of** ([live-conversion.md](live-conversion.md#unsure-phrases);
  TSU-77). A piece the host marks `unsure` (protocol 10) is drawn with the
  fourth display attribute, a dashed underline in the application's
  colour, instead of the solid one; a phrase that holds one is drawn so in
  the conversion after Space as well, until the user changes it. The key
  `FocusUnsurePhrase`, Ctrl+. in every preset, goes to the next marked
  phrase with its candidates open, what is shown selected and the model's
  alternative right after it; from a live composition it first converts it
  as Space does. With nothing marked the key does nothing. Choosing the
  alternative is an ordinary choice, committed and learned as any other.
  Why Ctrl+.: no preset binds it, in any stage; while something is being
  composed the text service already keeps every Ctrl key the table has no
  line for, so binding it takes nothing from the application (which still
  gets Ctrl+. when nothing is composed); and the common shortcuts on it
  (Quick Fix in some code editors, the next item in some mail programs)
  are not used in the middle of typing a Japanese sentence. It is a line
  of the key table like any other, so a user who wants another key puts it
  in their own table. The text service counts the drawn marks and the jumps
  (`unsure_drawn`, `unsure_jumps`, never what was marked); the CI probe's
  `marks` step photographs the mark ([What has been
  verified](#what-has-been-verified)).
* **Phrases the model changed** ([live-conversion.md](live-conversion.md#changed-phrases);
  TSU-86). A piece the host marks `model_changed` (protocol 11) is drawn
  with the blue line of the attributes above, solid, or dashed if it is
  also unsure. After Space a phrase keeps the line while it shows the
  model's text (`Machine::model_changed`, one flag per span of the
  preedit, beside the preedit so that its types stay as the macOS
  frontend uses them), and the list of such a phrase has the star on the
  model's candidate (`Machine::model_candidate`). The line goes away on
  commit and when the user changes the phrase. There is no key and no
  setting for it. The text service counts the lines it draws and the
  lists with a star it shows (`model_drawn`, `model_listed`, never what
  was marked), and the diagnostics say beside which entry of its page the
  window last drew the star (`star`, a number), for the probe.

### Password and private fields

Nothing is composed and nothing is sent to the host in a place that is
*disabled*:

* when the application declares one of the password or PIN input scopes
  (`IS_PASSWORD`, `IS_NUMERIC_PASSWORD`, `IS_NUMERIC_PIN`,
  `IS_ALPHANUMERIC_PIN`, `IS_ALPHANUMERIC_PIN_SET`), which is how browsers
  and modern frameworks mark such fields;
* when the document is read-only, or the framework's "keyboard disabled" or
  "empty context" flags are set;
* when the window is a standard edit control with the password style (Windows
  normally keeps input methods away from those by itself; this is a second
  check);
* when the text service was activated on a secure desktop (it is not
  registered for that, so this should not happen);
* until the place that received the focus has been looked at.

All of these are decided together, by one function, wherever the text
service decides whether it may read a place (when the focus arrives, for
"add a word" from the selection, and for a reconversion the application
asks for); and the cheap ones (read-only, keyboard disabled, empty
context, the password style) are checked again at every key, so a field
that closes without the focus moving is disabled from its next key, and a
place disabled only because it was closed to input, whether found so when
the focus arrived or at a key, is decided again as a whole (scopes, secure
mode and all) at the first key after it opens. A place disabled by its
input scopes or by secure mode stays so until the focus moves; the input
scopes are read when the focus arrives. Before the second security review
three of those paths looked at the input scopes alone, and the decision
held until the focus moved. The decision at a key is
`crates/tsubame-tsf/src/closing.rs`, with tests that run on any platform.

The last point was a defect of the first milestone: looking at a field needs
a read lock on the document, which was requested when the focus arrived and
which an application may grant later; a key pressed before that passed
through as a plain letter. Now, when a key arrives and the field has not been
looked at yet, the DLL asks for the lock *synchronously* (the framework
allows that while a key is being handled) and decides before it answers. An
application that refuses even that still gets the old behaviour for that
key; `keys_before_policy` in the diagnostics counts those.

A field with the *private* input scope (`IS_PRIVATE`, used by private browsing
windows) is composed in normally, with the connection in the host's
**secure input** mode (`CONFIGURE SecureInput`): the host converts, learns
nothing, keeps nothing of the text and forgets its context. If the host
cannot be put into that mode (a version 1 host, or the setting was lost with
a connection and not yet restored) the composition is cancelled at the host
instead of committed, as the first milestone always did. No suggestions are
shown there: the host sends none in secure input, and the state machine
shows none outside an ordinary field.

### Input modes

tsubame has Microsoft IME's five input modes ([`mode.rs`](../crates/tsubame-frontend/src/mode.rs)):

| Mode | Indicator | Typing | Enter commits |
|---|---|---|---|
| ひらがな | あ | romaji (or kana, [below](#kana-input)), shown as hiragana | hiragana |
| 全角カタカナ | カ | romaji or kana, shown as katakana | katakana |
| 半角カタカナ | ｶ | romaji or kana, shown as half-width katakana | half-width katakana |
| 全角英数 | Ａ | keys as typed, shown full-width | full-width letters |
| 半角英数 | A | direct input: keys reach the application | — |

Space converts the reading in the three kana modes alike; in full-width
alphanumeric what was typed is a Latin word, as after a capital letter, and
the converter leaves it as it is. Half-width alphanumeric is direct input:
switching to it switches Japanese input off, and switching on again comes
back to the mode that was on before. Microsoft IME's documentation does not
say what its half-width alphanumeric mode does differently from off; the
glyph is the same (A), and tsubame treats the two alike.

Three choices are tsubame's own, where no document of Microsoft's or
Google's says what they do:

* **A mode switched while typing applies to the whole composition**:
  `kyou` and then the katakana key shows キョウ, and Space still converts
  the reading. Switching to direct input commits what is shown, as
  switching off always has.
* **A commit in a mode other than hiragana teaches the host nothing**: the
  mode chose the spelling, not the user.
* **The pending consonant** of a syllable is shown as typed (`k`) in every
  mode.

**Where the mode lives.** In the framework's per-thread compartments, as the
system expects: `GUID_COMPARTMENT_KEYBOARD_OPENCLOSE` says whether the input
method is on, `GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION` which
characters it produces, in the bits Microsoft IME uses
([`modes.rs`](../crates/tsubame-tsf/src/modes.rs)):

| Mode | Bits | Value |
|---|---|---|
| ひらがな | NATIVE, FULLSHAPE, ROMAN | 0x19 |
| 全角カタカナ | NATIVE, KATAKANA, FULLSHAPE, ROMAN | 0x1B |
| 半角カタカナ | NATIVE, KATAKANA, ROMAN | 0x13 |
| 全角英数 | FULLSHAPE, ROMAN | 0x18 |
| 半角英数 | ROMAN | 0x10 |

tsubame writes both when the user switches, and follows both when Windows
or an application changes them (a form field that asks for alphanumeric
input; `ImmSetOpenStatus` and `ImmSetConversionStatus` in an older
application). "On" with neither NATIVE nor FULLSHAPE is direct input. Bits
tsubame does not use (`CHARCODE`, `NOCONVERSION`, ...) are left as they
are. `ROMAN` says romaji input: it is cleared with [kana input](#kana-input)
(hiragana is then 0x09), as Google Japanese Input clears it
(`win32/base/conversion_mode_util.cc`). It is written and never read: an
application that sets the mode without it does not switch tsubame to kana
input, which is also what Google's client does ("we will intentionally
ignore kRoman. This behaviour is the same to that of MS-IME 98 or later",
its source says). The text service declares the category that says it
keeps its mode there (`GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT`).

**How it is shown.** Since Windows 8 the taskbar's input indicator shows a
mode icon for exactly one kind of language bar item: a button whose
identifier is `GUID_LBI_INPUTMODE`. `modebar.rs` implements that button
(`ITfLangBarItemButton` and `ITfSource`) and adds it to the thread's language
bar when the service is activated. Its icon is the mode's glyph (あ, カ, ｶ,
Ａ, and A for direct input, the glyphs Microsoft IME shows according to a PC
maker's support page, [parity.md](parity.md) source m-fujitsu-faq), and its tooltip
names the mode (`tsubame: 全角カタカナ`). The icon is drawn at run time
with GDI in the size Windows asks for, white with a thin dark outline as
Microsoft's guidance for these icons says. A click on the icon switches
between direct input and the mode Japanese input was last in; a right
click opens a menu of the settings program's windows (see
[The settings program](#the-settings-program)). Not there yet: mode items
in that menu. tsubame's own icon, the swallow, is a different one: the
*brand icon* in the list of input methods, an icon resource of the DLL
named at registration ([The icon](#the-icon)). The mode icon stays the
mode's glyph, since a swallow would not say which mode is on.

**Keys.** 半角/全角 and Alt+\` are registered with the framework as
*preserved keys* (so they also work in applications that do not route every
key to the text service) and switch between Japanese and direct input.
Alt+ImeOn is a preserved key too, because a key pressed with Alt never
reaches a text service's key event sink (the probe showed it: before it was
preserved, Alt+ImeOn went to the window); what it does is the key table's.
Everything else, the mode keys included, is in the key table
([below](#key-tables)). With the default table, Microsoft IME's:

| Key | Does | Source |
|---|---|---|
| 変換, in direct input | Japanese input on, and a selection reconverted | kept from before (reconversion added by [reconversion.md](reconversion.md)); not in Microsoft's template |
| 変換, nothing typed | reconversion (再変換) | Microsoft IME template |
| ImeOn (the あ key of newer keyboards) | hiragana, switching Japanese input on | Microsoft IME template |
| Shift+ImeOn | full-width katakana, switching Japanese input on | Microsoft IME template |
| Ctrl+ImeOn, nothing typed or in direct input | reconversion | Microsoft IME template; Microsoft's keyboard guide (M-keyboard-japan) |
| Ctrl+ImeOn, typing or converting | nothing (the key is kept from the application) | tsubame's choice: the template gives no stage |
| Alt+ImeOn | kana input ↔ romaji input ([below](#kana-input)) | Microsoft IME template |
| ImeOff (the A key) | direct input (half-width alphanumeric) | Microsoft IME template |
| Ctrl+ImeOff | what 無変換 does: with nothing typed the kana modes in turn, while typing the kana types of the composition | Microsoft IME template, which describes it in the same words as 無変換 |
| Shift+ImeOff, typing or converting | the composition in full-width letters: small, capitals, capitalised in turn (what F9 does) | Microsoft IME template |
| ひらがな (the カタカナ/ひらがな key) | hiragana | Microsoft IME template |
| Shift+ひらがな | full-width katakana | Microsoft IME template |
| 英数 | hiragana ↔ direct input | Microsoft IME template |
| 無変換, nothing typed | hiragana → katakana → half-width katakana → hiragana | Microsoft IME template |
| 無変換, typing | the composition as katakana, half-width katakana, hiragana in turn | Microsoft IME template |
| Shift+無変換 | full-width ↔ half-width alphanumeric | Microsoft IME template |
| Ctrl+Caps Lock | hiragana (the ひらがな key of a keyboard without one) | Microsoft IME template |
| Caps Lock alone | the system's: letters in capitals in direct input | — |

"Microsoft IME template" is Microsoft's support page on its Japanese IME
([parity.md](parity.md) source M-ime-support), which lists the keys of its two key
templates; it was read by the AI model that wrote this, and nobody has
pressed these keys on Microsoft IME to compare. The ImeOn and ImeOff rows
are the same in both of Microsoft's templates, and the ATOK preset has the
ones with modifiers too (its keys alone keep the lines of Google's ATOK
table: ImeOff there discards what is typed). A table that names no
modifier with ImeOn or ImeOff (Google's Kotoeri table, a user's table
exported from Google Japanese Input) gets what the key does alone for
every modifier, as before. Ctrl+Caps Lock is two things depending on the keyboard layout:
on the CI runner, whose layout is the Japanese one (`0x04110411`), it
reached the text service not as Caps Lock but as a mode key with Ctrl still
held (the ひらがな key, by elimination: until such keys were looked up
without their modifiers, [below](#key-tables), the press went to the
application and the mode stayed where it was), and Caps Lock was not
toggled. With a layout that delivers Caps Lock itself, the table's `Ctrl
CapsLock` line does it; nobody has tried such a layout.

**The starting mode: what the thread's compartments say; direct input if
they say nothing.** The first milestone switched to Japanese input every
time it was activated, because without an indicator a tsubame in direct
input looked broken. That overrode the user in every new window, and the
system (which carries the mode from window to window through the
compartments). With the indicator there is no reason left to. Microsoft's
and Google's input methods behave the same way: a program nobody has typed
Japanese in starts with A. The alternative, "always start in Japanese
input", is what Microsoft's *requirements for IMEs* page recommends as the
default for an IME, and what some people prefer; it should be a setting once
there are settings, and it is one line (`starting_mode` in `service.rs`).

### Kana input

With the `input.method` setting at `kana` (`tsubame settings set
input.method kana`, [user-data.md](user-data.md#settings)), or after
Alt+ImeOn in the Microsoft IME and ATOK presets, the keys type the kana
printed on a Japanese keyboard (the JIS kana layout) instead of spelling
kana in romaji. That holds in the three kana modes; in full-width
alphanumeric a key types its character, and direct input is direct input.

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

The two columns are the two arrangements of Windows' own Japanese layout,
one for each kind of keyboard it can be set to ("Japanese keyboard
(106/109 keys)" or "English keyboard (101/102 keys)" in the language
settings). Both come from Microsoft's sources of the layout, published with
the Windows driver samples (`input/layout/fe_kbds/jpn/106/kbd106.c` and
`101/kbd101.c`, the kana columns of their tables); on the 101/102-key
keyboard the key right of the left Shift, where there is one, types む as
`\` does. The test machine's layout is the 101/102-key one, and the probe
compares it with tsubame's copy key by key (`kana-input/layout-table`):
they agree. The 106/109-key arrangement is checked against Microsoft's
source only; no Japanese keyboard has typed into tsubame.

**How the kana are found.** The text service asks the keyboard layout what
the key types with the kana lock on (`ToUnicode` with `VK_KANA` set, Ctrl
and Alt taken as up), as Google Japanese Input's Windows client does
(`win32/base/keyevent_handler.cc`), whatever the lock's real state. The
Japanese layout answers with half-width katakana, which
[`kana_input.rs`](../crates/tsubame-frontend/src/kana_input.rs) makes
hiragana. That is how the ろ key and the ¥ key are told apart: without the
kana lock both type `\`, with it they type different kana (the layout
knows them as `VK_OEM_102` and `VK_OEM_5`). The state machine sends the
kana to the engine and keeps the key's own character for F9 and F10; the
engine's composer joins a sound mark to the kana before it, whatever the
romaji table says ([`romaji.rs`](../crates/tsubame-core/src/romaji.rs)).
The layout is asked only while kana input is in use and the mode types
kana; with romaji input a key costs what it did, plus one byte cleared (the
kana lock is taken as off for the key's own character, as Google's client
takes it: a lock some program left on used to send such keys to the
application as half-width katakana; now they are romaji).

**A layout without kana** (US English, for one) answers with its usual
character. Then the key's place on the keyboard decides (its scan code),
as Windows' Japanese layout places the kana on a 101/102-key keyboard,
since a layout without kana is most likely on such a keyboard: the US `A`
key types ち, `[` types ゛, `` ` `` types ろ, Shift+`-` types ー. The ろ and
¥ keys of a Japanese keyboard, if there are any, type ろ and ー. What
Microsoft IME does with kana input on a layout without kana is not in its
documentation (the support page has a tab for English keyboards, without
kana) and nobody has tried; Google Japanese Input's client asks the layout
the same way and, as far as the AI model that wrote this read its source,
has nothing for a layout without kana. Not tried either.

**F9 and F10** write the keys that were pressed: ちか typed with A and T
gives `at` with F10 and `ａｔ` with F9, and が is two keys (`t@`). That is
what Google Japanese Input's source does (its composition keeps the raw
keys as well as the kana); what Microsoft IME does is neither documented
nor tried. F6 to F8 work on the kana as in romaji input. The block of
forms at the end of the candidate list has the two kana forms only here:
letters of kana keys are not something anyone chooses from a list
([candidate-list.md](candidate-list.md)).

**Other keys.** With the candidate list open the digit keys still pick a
candidate by the digit printed on them. Ctrl and Alt with a key make a
shortcut, never a kana (Ctrl+T is Ctrl+T). Backspace deletes a joined kana
(が) whole. Shift never starts a Latin word.

**Switching.** Alt+ImeOn switches between kana and romaji input, as in
Microsoft's templates. The text service writes the choice to the host as
the `input.method` setting, so every application follows it within a
second (the next key release there), and it is kept. The elevated host
keeps no settings: there the switch lasts in that application until the
next connection. A sandboxed application (a Store app, the Start menu's
search) reads the setting but may not change it
([why](ipc-security.md#sandboxed-processes)): there the switch lasts in
that application until the user's settings next change. Microsoft IME also switches with Alt+カタカナひらがな when a
setting of its is on (off by default, per its support page); tsubame does
not bind that key, and what the Japanese layout reports for it was not
observed. Thumb-shift (NICOLA) input is not supported.

### Key tables

What a key does is data: a table of *stage, key with modifiers → command*
([`keymap/mod.rs`](../crates/tsubame-frontend/src/keymap/mod.rs)). The
state machine asks it about every key that is not a plain character (a
character typed without Ctrl or Alt is always typed); a key the table has
no line for does nothing in the middle of a composition and is the
application's otherwise. The stages, keys and commands are those of Google
Japanese Input's keymap export (`DirectInput`, `Precomposition`,
`Composition`, `Conversion`, and `Suggestion` and `Prediction` for the
list of suggestions; `Ctrl Shift Henkan`; `ConvertToHiragana`), so that a
table exported from it can be read as it is, plus a few commands of
tsubame's own for what Microsoft's templates do and Google's tables have no
name for (`ToggleAlphanumericWidth`, `CycleAlphanumericMode`,
`IMEOnAndReconvertSelection`, `PredictAndConvertPrev`, `ToggleKanaInput`,
`FocusUnsurePhrase`),
and `None`, which removes a binding. As in Google Japanese Input,
`Suggestion` (the list is shown, nothing in it selected) falls back to
`Composition`, and `Prediction` (an entry is selected) to `Conversion`; what
each preset binds there is in [suggestions.md](suggestions.md#what-tsubame-does).

**Presets.** A table that ships with tsubame, chosen with the `keys.preset`
setting ([user-data.md](user-data.md#settings)):

* `ms-ime`, the default: Microsoft IME's keys. Every key does what it did
  before key tables existed; the state machine's tests, unchanged, prove it
  (two assertions of the key translation test changed because Caps Lock
  and the Japanese keyboard's mode keys became keys of their own).
  Reconversion ([reconversion.md](reconversion.md)) came in while the
  tables were being written and is in the table too: 変換 with nothing
  typed is `Reconvert`, 変換 in direct input `IMEOnAndReconvertSelection`
  (Japanese input on, and a selection reconverted), as before; its tests
  are unchanged except one, whose stand-in for "a key bound to
  reconversion" became a line of a table.
* `atok`: Google Japanese Input's ATOK table, line by line, with the mode
  keys of Microsoft's ATOK template where Google's table has none for them.
  Shift+変換 reconverts.
* `kotoeri`: Google Japanese Input's table for the macOS input method.
  Ctrl+Shift+R reconverts.
* `none`: no keys at all, as a base for a complete table of the user's.

Google's tables are from the Mozc source (BSD licence, attributed in
`THIRD_PARTY_NOTICES`). Lines whose command tsubame does not have
(conversion without the history, the configuration dialogs) are left out,
and each table's header lists them. Their lines for the list of
suggestions are in, as Google has them. One consequence in the ATOK table:
↓ while converting commits the first phrase in ATOK; here it walks the
candidates, until tsubame can commit one phrase.

**The user's table** (the `keys.table` setting, `keys.tsv` in the user-data
directory) is laid over the preset: each of its lines replaces the preset's
binding of that key at that stage, or adds one. `tsubame keys import FILE`
reads a file (a Google Japanese Input export, or a few lines written by
hand), lists the lines it leaves out and why, and stores it in the host;
`--complete` lays it over no preset, for an export that says everything.

**The mode keys have no modifiers; ImeOn and ImeOff have theirs.** A Japanese keyboard layout makes some
key combinations into the mode keys themselves, and the modifier is still
held when the key arrives: Shift with the カタカナ/ひらがな key arrives as
`VK_DBE_KATAKANA` with Shift down, and on the CI runner Ctrl+Caps Lock
arrived as a mode key with Ctrl down. So `Hiragana`, `Katakana` and `Eisu` are
looked up without Shift, Ctrl or Alt, whatever is held, and a table line
that names a modifier with one of them (`Ctrl Hiragana`) means the key
alone. Google Japanese Input does the same: its Windows key handling clears
the modifiers of these keys (`ClearModifyerKeyIfNeeded` in Mozc's
`win32/base/keyevent_handler.cc`, read by the AI model that wrote this).
`ON` and `OFF` (the ImeOn and ImeOff keys) are looked up with their
modifiers, Alt included (with any other key, Alt is the application's), as
Microsoft's template gives Shift, Ctrl and Alt with them meanings of their
own. A table that names no line of `ON` with a combination of modifiers, at
any stage, gets what `ON` alone does for it; the same for `OFF`. So a table
from Google Japanese Input, which names none, works as it does there, and
in the Microsoft IME preset Ctrl+ImeOn while typing does nothing, since the
preset names Ctrl+ImeOn for the other stages.

**How the text service gets it.** The engine host keeps the setting; the
DLL reads no file. It asks the host (`GET_SETTING`, protocol version 5)
after a key is released and when the focus moves, at most once a second on
a connection, never on the way of a key press. Each question is one short
request (`keys.preset`, whose answer carries the generation of all the
settings); only when the generation changed does it read the table and the
input method and build the table again, and read live conversion's
settings again ([Live conversion](#live-conversion)). A change made with the
command-line tool therefore reaches an application that is being typed in
within about a second, at a key release, and one that is not when it next
gets the focus. A host of version 4 or older, and the elevated host, which
keeps no user data, mean Microsoft IME's keys and romaji input; a host of
version 5 that does not know `input.method` (one older than the text
service) means romaji input.

**Untrusted input.** The table comes from a file the user (or anything
running as the user) can write, and it is read inside every application.
It is read with bounds: at most 32 KB and 1024 lines, every line parsed on
its own, a line that is wrong left out with a reason (at most 64 reasons
are kept), and nothing it says can make the parser loop or allocate more
than the text. The host checks the same limits before it stores a table.
What a table *can* do is bind keys to commands that exist: it can leave a
user without a key that switches Japanese input on (the indicator still
does, and `keys import` warns), but it cannot make a key press slower: a
key is looked up in an array built when the table changes (one read;
measured in [What has been verified](#what-has-been-verified)).

## Starting and finding the host

**Layout.** Everything is installed into one directory that only
administrators can write, `%ProgramFiles%\tsubame`:

```text
tsubame-host.exe      the engine host (64-bit)
tsubame-settings.exe  the settings, word registration, the dictionary tool
tsubame.dic           the dictionary
x64\tsubame_tsf.dll   the text service for 64-bit applications
x86\tsubame_tsf.dll   the text service for 32-bit applications
```

The DLL finds the host and the dictionary relative to its own file
(`..\tsubame-host.exe`, `..\tsubame.dic`) and nowhere else. A 32-bit
application loads the 32-bit DLL and talks to the same 64-bit host.

**When the host starts: both at sign-in and on demand.**

* The installer adds the host to the machine's sign-in programs (`Run` key),
  so it is normally up, with the dictionary verified, before the first key.
  Starting on demand alone would make the first keys of a session wait in
  the composition, as typed, while the host starts.
* The DLL also starts the host whenever it finds none: after a crash, after
  the user ended it, and always for elevated applications. Those talk to a
  separate, elevated host (a rule of the IPC layer: an elevated program must
  not trust a host that ordinary programs can control, see
  `ipc-security.md`), and nothing else starts that one. Starts are rate
  limited by the link (at once the first time, then pauses doubling from one
  second to a minute). It never starts one from a sandboxed application:
  the host would inherit the sandbox.
* On Windows the host is built as a program without a console window, since
  a console program started at sign-in would show one. Its output is still
  available when redirected, which is what `diagnose.ps1` does.

**Out of the application's job.** A process inherits the job objects of
the process that creates it, and cannot leave them afterwards: a host the
DLL started inside an application's job would be ended with that job, also
while other applications use it. So:

* Where the application's immediate job lets the programs it starts go
  (`JOB_OBJECT_LIMIT_BREAKAWAY_OK`), the host is created with
  `CREATE_BREAKAWAY_FROM_JOB` and is in none of the application's jobs that
  allow it. (Windows moves it up the chain of jobs until one does not;
  where the immediate job itself does not, the flag would make the call
  fail, so it is asked for only where it is allowed.)
* Where the immediate job keeps them, the DLL starts the host only once a
  key has been typed in that process. Windows runs its accessibility helper
  `sethc.exe` in such a job of `winlogon.exe`'s whenever high contrast or
  sticky keys are switched: the helper loads the DLL without anyone typing
  in it, and the job is ended about five minutes later. On the CI runner
  (where UAC is off, so the helper is elevated) the elevated host it
  started ended 299.9 s after its start with exit code `0x42b`
  (`ERROR_PROCESS_ABORTED`), in three runs out of three, and the probe's
  elevated pass lost it in the middle of its checks (TSU-78). Until the
  first key a host counts as on its way, so that key starts a composition
  and is held while the host starts.
* What is left: a process in a job that keeps its children, where the user
  did type, can still be the one that starts the host, which then ends with
  that job. The other applications lose it then and start another; what
  they were typing waits in the composition meanwhile. Avoiding that
  altogether needs a starter outside every application's job (a COM server,
  a scheduled task), a new privileged way in that tsubame does not have.
  The sign-in start avoids it for the ordinary host in the common case.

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
tsubame-settings learned [spellings|words|history]
                                       a list of what was learned (spellings by default)
tsubame-settings first-run             the welcome (offers the import, once)
```

**Two layers.** What the windows show and do is a library without windows
or operating-system calls (`crates/tsubame-settings`, which forbids
`unsafe`): the groups and items of the settings, the word form and its
checks, the dictionary tool's list (search, sort, selection), the steps and
the report of an import, what a romaji or key table file holds and what
the engine would make of it (`table.rs`), and every text the user sees
(`text.rs`). Its tests run on Linux, macOS and Windows, against fakes and
against a real engine host in the test process. The Win32 layer (`src/win`, about 7,300 lines)
draws the windows from it and decides nothing the model does not. Everything
is changed through the engine host, as the command-line tool does it; the
program never writes the host's files.

### From the text service

* **The menu.** A right click on the あ / A item of the taskbar's input
  indicator opens 単語の登録, 辞書ツール and 設定. Microsoft IME's menu has
  Settings and Add Word among others (Microsoft's support page, M-ime-support in
  [parity.md](parity.md#sources)). Mozc opens its menu the same way tsubame
  does: `OnClick` with the right button, `TrackPopupMenu` on the
  application's thread, owned by the window that has the focus, the chosen
  item returned rather than sent as a message
  (`win32/tip/tip_lang_bar_menu.cc`). The menu has no mode items: there are
  two modes, and the left click switches them.
* **Ctrl+F7** opens word registration, as in Microsoft IME (a 2016 article
  about the IME before 2020 lists it, m-pcwatch-keys in parity.md; whether today's
  Microsoft IME still has it is not confirmed, and Mozc's Microsoft IME key
  map does not have it). The selected text becomes the word, and the
  reading too if it is kana. It is a preserved key like 半角/全角, and is
  taken only in Japanese input, with nothing being composed, in a field that
  is not a password field; anywhere else it is the application's (Visual
  Studio, Excel and others use it). The selection is read in a read-only
  edit session, at once while the key is handled; the menu asks for the same
  session and opens the window without a selection if the application does
  not grant it soon. At most 256 UTF-16 units are read; a longer selection
  is not a word and is not passed on.
* **Starting the program** works like starting the host: the request goes
  to the process's thread pool (`TrySubmitThreadpoolCallback`), so the DLL
  still has no thread of its own and the application's thread does not wait
  for `CreateProcess`. The program is named by its full path next to the
  DLL's directory, like the host; nothing is searched for. It is started
  outside the application's job if the job allows that (so that closing a
  terminal does not close the dictionary tool), inside it otherwise.
* **The selection** reaches the program through an anonymous pipe as its
  standard input: written once, at most 1 KiB, then closed. It is never on
  the command line, which other programs of the user can read and which
  process auditing records. The read end of the pipe is the only handle the
  program inherits (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`); without a
  selection it inherits none.
* **Where it may be started from.** Only from an ordinary program (medium
  integrity, not in an AppContainer, no restricted token). Everywhere else
  the three items are greyed, a last greyed line says why, and Ctrl+F7 is
  left to the application:
  * **Elevated programs** (「管理者として実行中のアプリからは開けません」).
    Started from there, the settings program would run elevated, talk to
    the elevated host (which keeps no user data, so the user's dictionary
    would not be there) and offer file dialogs with an administrator's
    rights that nobody asked for. Starting it at medium integrity from an
    elevated process can be done (through the shell's own process), but it
    is more code in every elevated program than it is worth; the program is
    in the Start menu.
  * **Sandboxed programs and system processes** (「このアプリからは開けません」).
    A program started from a sandbox stays in it, where it may not reach a
    host, and many sandboxes allow no new process at all. Windows loads
    tsubame into AppContainer programs since it claims immersive support
    (see [Sandboxed applications](#sandboxed-applications)), and into
    low-integrity programs that are not AppContainers; the check refuses in
    both. On the secure desktop (sign-in, UAC prompts) tsubame is
    not loaded; if it were, the same check would refuse.
  * **No program to start** (「設定プログラムが見つかりません」): a DLL
    copied out of an installation, or the ARM64 DLL, whose package has no
    settings program yet.
* **The welcome.** The first time the text service is activated in an
  ordinary program, it reads one value, `HKCU\Software\tsubame\WelcomeShown`,
  and if it is not set starts `tsubame-settings first-run` (once per
  process). The text service is starting the host at the same moment, so
  the program waits for the host's answer (up to 30 seconds; it starts the
  host itself if none is running). It sets the value as soon as the host
  has answered, before it shows anything, and shows the welcome only if
  the host keeps user data and the user dictionary is empty. Without an
  answer it sets nothing, and the offer comes again the next time the text
  service is first used in a program. The window does not take the focus:
  it appears and flashes in the taskbar. A named mutex keeps it to one window when several programs start
  it at once. This is the only per-user value the DLL reads, and it only
  decides whether to start a program that checks again. Google Japanese
  Input offers its import at first run as well (G-help in parity.md); it reads
  Microsoft IME's dictionary directly, tsubame needs an exported file.

### The windows

* **Settings**, on nine pages, as Google Japanese Input's properties have
  tabs and Windows 11's Settings has pages: the list of pages on the left,
  and on the right the page's title and its settings, each on a card with
  its name, a line of help and its switch or drop-down list, as Windows
  11's Settings shows them; a button that opens a window or asks before
  clearing something is a whole card. 全般 has the input method (romaji or kana, `input.method`), a
  button for the user's romaji table, and private mode. キー操作 has the
  key preset (Microsoft IME, ATOK, Kotoeri or none, the setting
  `keys.preset`) and a button for the user's own key table. 入力 has live conversion: the switch
  (`live`, on by default; its help says so, and that it is not available
  in sandboxed or elevated programs), when it converts (`live.preset`: steady, eager, calm, and the
  two baselines held and raw, named as such) and what Enter does with
  kana left (`live.enter`). Choosing a preset there drops a policy in full
  (`live.policy`), as `tsubame live preset` does; the policy itself is
  set with `tsubame live policy`, the one setting of `tsubame settings
  list` without a control here: a policy is a preset with its parameters
  changed (`calm,pause=500`), and editing those would need a design of its
  own. A program the user types in follows a
  change from its next composition ([Live conversion](#live-conversion)). 辞書と学習 has the user dictionary (how
  many words; word registration, the dictionary tool, the import) and
  learning (on and off; clearing it, after a confirmation). 覚えたこと has
  how many pairs each list of what was learned holds, a button for each
  list (below), and where the data is kept: the folder, a button that
  opens it in Explorer, and a line on each file
  ([user-data.md](user-data.md#seeing-what-was-learned)). 安全のしくみ says
  what keeps the data safe, as it stands now: whether the language model
  runs with no network, no writing to files and no starting of programs
  (said only while `NEURAL_STATUS` reports those restrictions), that the
  update check is the only communication (with its last check and whether
  it runs by itself), that a password field and private mode teach nothing
  (and whether private mode is on), and that sandboxed applications teach
  nothing. Neither page shows a date of the user's typing: none is kept.
  サジェスト has
  the suggestions while typing: on and off (`suggest.show`), how many
  (`suggest.count`), from how many characters (`suggest.min-chars`), the
  two sources (`suggest.history` for the input history and the user
  dictionary, `suggest.dictionary` for the system dictionary), how many
  entries the input history holds, and forgetting it, after a
  confirmation (`CLEAR_HISTORY`, protocol version 6, as `tsubame suggest
  clear`). The settings that only matter while suggestions are on are
  greyed out while they are off. 言語モデル has
  the language model: the state the host
  reports (ready, resting, no model, the wrong model, and so on) and,
  without a model, how to get one, with the command for `fetch-model.ps1`
  in a field that can be selected and copied. The program downloads
  nothing. The window asks the host again every two seconds and whenever it
  is activated, so a change made elsewhere shows. With everything on one
  page the window was 844 pixels high at 100%: taller than a 1366x768
  laptop's display, and at 175% on a 1920x1080 display its lower part was
  off the screen (CI's screenshots showed it). Now the window is never
  taller than the screen's working area, and a page that does not fit
  scrolls (the scroll bar, the wheel, and the control that gets the focus
  is scrolled into view; the wheel over a closed drop-down list scrolls
  the page rather than changing the value). The list of pages is a list box
  that Tab reaches and the arrow keys move through, and Ctrl+Tab and
  Ctrl+Shift+Tab (and Ctrl+PageDown and Ctrl+PageUp) change the page from
  anywhere in the window, as in Windows' property sheets. A modal dialog's
  loop belongs to the dialog manager, so the keys are seen through a
  message filter hook of the program's own thread (`WH_MSGFILTER`).
* **Word registration**: word, reading, part of speech (Google's names, as
  the import uses them; one that the engine does not know is said to be
  converted as a noun), comment. It stays open after a word is registered,
  with a line saying so, for the next word.
* **The dictionary tool**: the words in a list (a virtual list, so a large
  dictionary costs nothing to show), search as one types, sorting by any
  column, add, change, delete (several at once, after a confirmation),
  import, and export to Google Japanese Input's format (UTF-8), which
  tsubame and Google Japanese Input read.
* **The lists of what was learned**: 変換で覚えたこと (each spelling marked
  よく使う or 使わない), 覚えた言葉 and 入力履歴, a window each, opened
  from the buttons on 覚えたこと (or `tsubame-settings learned
  spellings|words|history`). Nothing is shown before the button is
  pressed, and each opening reads the list from the host again (protocol
  version 9, `LIST_LESSONS` and `LIST_HISTORY`, in pages of up to 1,024;
  a list that changes while it is read is read again). The list is a
  virtual list in the order of the last used first, a search box narrows
  it as one types (by reading or by text), and 削除 or the Delete key
  forgets the selected rows after a confirmation that says how many and
  that there is no undo (`FORGET_LESSON`, and `FORGET_SUGGESTION` for the
  history). A line under the list says what deleting does to conversion.
  One window of each list at a time.
* **Import**: Microsoft IME's export (UTF-16 or Shift-JIS; its parts of
  speech mapped as Mozc maps them, keeping two verb types that Mozc folds
  into their rows) and Google Japanese Input's. Before anything is added
  the window says what the file holds: how many words, lines that are not
  words, parts of speech that are renamed or that tsubame does not have,
  verbs and adjectives that cannot be conjugated, suppressed words.
  Then a progress bar and a button to stop, and at the end what was added,
  what was there already and what the engine refused. Reading the file is
  the core's (`tsubame_core::user::import`), with its limits on size, line
  length and number of entries, and its fuzz target.
* **The romaji table and the key table**: a window each, opened from the
  buttons on 全般 and キー操作 (or `tsubame-settings romaji|keys [FILE]`),
  as Google Japanese Input opens its table editors from its General tab.
  It says what is in use: the built-in romaji table or the user's own, and
  how many rules; the key preset and how many lines of the user's own key
  table lie over it. A file chosen in the system's file dialog (UTF-8, or
  UTF-16 with a byte order mark, as `tsubame romaji import` and `tsubame
  keys import` read it) is described before anything changes, as `--dry-run`
  describes it. For a romaji table: its rules, the lines left out as Google
  Japanese Input leaves them out, rules with a capital letter (never used,
  since tsubame types a capital as the start of a Latin word), and the
  lines that make the table unusable and why; a table with such a line
  cannot be used. For a key table: the lines used, the lines left out and
  why, whether it lies over the preset or is used alone (a check box; alone
  sets `keys.preset` to none, as `--complete` does), and a warning when no key
  turns tsubame on, commits, or commits a conversion. The reading is the
  one the engine and the text service do (`RomajiTable::from_user_tsv` in
  the core, `Keymap::overlaid` in `tsubame-frontend`), so the window and
  the command line say the same; the reasons are shown in Japanese, from
  the key table's typed reasons (`keymap::Why`) and, for the romaji table,
  worked out again in the reader's order and tested against the core's
  messages. Using a table sends its text to the host (`romaji.table`,
  `keys.table`), which checks it again. 書き出し writes the table in use in
  the system's save dialog (the built-in romaji table when the user has
  none), UTF-8 with line feeds, `romantable.txt` and `keymap.txt` by
  default, as Google Japanese Input exports them. 標準に戻す, after a
  confirmation, empties the user's table; for the key table it also puts
  the preset back, as `tsubame keys reset` does. Editing single rules or
  key lines in the window, as Google Japanese Input's editors do, is not
  built.

One window of a kind: asking for the settings or the dictionary tool while
one is open brings that one forward (a named mutex, and the window's
title), since two dictionary tools would each show a list the other one
changes. The window brought forward must belong to a process running the
same program file at no lower integrity level; a window of another
program with the same title is passed over, and so is one whose process
cannot be read. If no such window appears within two seconds, the
program opens its own window. Word registration may be open several times, each with its own
selection.

**Private mode** is one of the user's settings, `private`, which the window
changes as the command line does (`SET_SETTING`, protocol version 5; the
settings are listed in [user-data.md](user-data.md#settings)): while it is
on, every connection of the engine host is treated as secure input
(nothing learned, no left context kept, no neural lane), whatever the
program. Unlike the other settings it is kept in the host's memory only and
is off whenever the host starts. Microsoft IME has private mode in its menu and on
Ctrl+Shift+F10; tsubame has neither yet.

### Windows' controls, drawn in Windows 11's look

The windows are Win32 dialogs whose controls are Windows' own (buttons,
check boxes, edit fields, combo boxes, list boxes, a list view, a progress
bar), so the dialog manager, UI Automation and input methods treat them
as they treat any dialog. Only how they look is the program's
(`src/win/look.rs`, `src/win/dialog.rs`, and the colours and shapes in
`crates/tsubame-look`, which has tests and which the candidate window
shares):

* **Drawing.** Push buttons, check boxes, switches, whole-card buttons,
  labels, drop-down lists and their items, the progress bar and the list of
  pages are painted by the program (the buttons through `NM_CUSTOMDRAW`,
  the lists as owner-drawn, the rest by subclassing their `WM_PAINT`), with
  the shapes and colours of Windows 11's Settings: rounded corners,
  anti-aliased edges, the accent colour on the button that does the
  window's job and on a switch that is on, a focus ring around the control
  with the focus. The background, the cards, the frames around edit fields
  and the footer with the window's buttons are one backdrop that the dialog
  and each control paint the same way, so a control repaints alone without
  a flicker. A switch is a check box (`BS_AUTOCHECKBOX`) drawn as a switch,
  with オン or オフ beside it: UI Automation and a screen reader still see a
  check box with the setting's name, and Space still changes it. Text is
  drawn with GDI in the system's message font and size (scaled with the
  text size in Windows' accessibility settings); the glyphs (the chevrons,
  the page icons) come from Segoe Fluent Icons, or Segoe MDL2 Assets on
  Windows 10. Edit fields and the dictionary tool's list are not painted
  here: Windows draws their text, so the caret, selection and an input
  method's composition are its own.
* **DPI.** The program is per-monitor aware (version 2, in its manifest and
  at start). Every window is a dialog template built in memory from the
  measured size of its texts in the system's message font, in pixels at
  100%; when it opens, and again when it moves to a monitor of another
  scale (`WM_DPICHANGED`), every control is placed and every font made
  again for that monitor's DPI, with the dialog manager's own scaling
  turned off (`SetDialogDpiChangeBehavior`). The dictionary tool, the one
  window that can be resized, lays itself out at the DPI it is shown at.
* **Dark mode.** Light or dark follows the user's choice for apps
  (`AppsUseLightTheme`), with the colours Windows 11 uses for each. The
  title bar is dark through `DWMWA_USE_IMMERSIVE_DARK_MODE`, tinted by the
  desktop's wallpaper as Mica (`DWMWA_SYSTEMBACKDROP_TYPE`, Windows 11
  only; Windows 10 shows a plain title bar); edit fields through the
  `WM_CTLCOLOR*` messages and the list view's colour messages (documented);
  scroll bars, the list's header and the file dialogs through the theme
  names `DarkMode_Explorer`, `DarkMode_ItemsView` and `DarkMode_CFD` (not
  documented; Windows' own programs use them; a name Windows does not know
  is ignored, so the worst case is a light scroll bar). Everything the
  program draws is dark, push buttons included. `--theme dark` or `--theme
  light` overrides the choice, for screenshots.
* **High contrast.** With a high-contrast theme on, every colour is one of
  the theme's system colours (window, text, button face and text, the
  highlight, grey text), nothing is shaded or translucent, the cards and
  buttons have outlines, and the title bar is left to Windows. The checker
  switches high contrast on, photographs every window and switches it off
  again.
* **Keyboard and screen readers.** The dialog manager's, as before: every
  control is reached with Tab, every label has an access key (a test checks
  that no two in a window are the same), and every field is preceded by its
  label, which UI Automation takes as the field's name. Access keys are
  underlined, and the focus ring drawn, only once the keyboard is used, as
  in Windows' own dialogs (`WM_QUERYUISTATE`). The list's sort order is
  shown in its header, where a screen reader finds it.
* **Layout.** Each template is laid out in pixels at 100 % from its texts
  measured in the message font: wrapped at 100 %, with each line as tall as
  the tallest it is at 125 % to 200 % (a line of text is not 1.75 times as
  tall at 175 % as at 100 %: font heights are rounded per size, and a help
  text laid out for 100 % lost its last line at 175 %), and wrapped a
  little narrower than it will be shown.
* **What it costs.** No new dependency; `tsubame-settings.exe` grew from
  0.80 to about 0.88 MB.
* **Text.** Japanese, with names such as IME, UTF-8, SHA-256 and PowerShell
  as they are. All of it is in `text.rs`, one function per language: English
  is a second `match` and a choice of language at start.
* **Dependencies.** Linked with the static C runtime like everything else;
  besides the DLLs the rest of the package uses, the program imports
  `comctl32`, `comdlg32`, `dwmapi` and `uxtheme`, all part of Windows, which
  the package's import check now allows. The manifest asks for version 6 of
  the common controls, for the list view and the scroll bars in today's
  look. The questions (deleting, forgetting, clearing) are windows of the
  program's own, not Windows' task dialogs: the first task dialog of a
  process starts a part of the common controls (DirectUI) that once kept
  the program from answering for more than 40 s on a busy CI runner
  (TSU-81, [ci.md](ci.md#a-program-that-stops-answering)).

### Choosing the look (TSU-53)

The owner asked, in December 2026, for windows at home beside Windows 11's
Settings rather than plain dialogs. The options were weighed on what code
comes in and from whom, the installer (offline, no Microsoft Store),
accessibility, typing Japanese in the window, Windows 10, start-up and
size. The two most promising were built as prototypes of the 全般 page
with made-up values and photographed beside the current window, light and
dark, at 100% and 175% and in high contrast, by the Windows job of draft
pull request #50:

| | Own drawing over Win32 controls | WinUI 3 (Windows App SDK) from Rust |
|---|---|---|
| Code that comes in | none | Microsoft's `windows-reactor` 0.101 (a preview) and twelve other `windows-*` crates, all from microsoft/windows-rs, MIT or Apache-2.0, `cargo deny` clean; the Windows App Runtime 2.6.4 binaries, which the build downloads from NuGet (pinned by SHA-512 in CI) |
| Size on disk | 0.3 MB for the page (the current program, all windows: 0.8 MB) | 3.1 MB and 64 MB of runtime in 124 files |
| Window shown, first page usable | 0.1-0.2 s, 0.2-0.4 s (current: 0.3 s, 0.45 s) | 0.2 s, 0.4-0.5 s |
| UI Automation | the current window's 25 elements, every operable one named | 48 elements, every operable one named |
| Visual C++ runtime | not needed | not needed (started with it hidden) |
| Input methods | Windows' own fields, as now | XAML's fields (read, not tried: the page has none) |
| Windows 10 | runs, without Mica (read, not run) | 1809 and later (read, not run) |
| What stays | the dialogs, the model's tests, `tsubame-settings-check` | the model; `src/win` rewritten; the check's control messages replaced by UI Automation |

Times are from one run on a GitHub runner, polled every 100 ms: an order
of magnitude, not a benchmark. Also considered and dropped: the system's
XAML Islands and WinRT composition from Rust (no controls: UI Automation
would be by hand), Slint (240 to 250 crates; GPL-3.0 or Slint's own
licences, which `cargo deny` refuses), iced (164 crates, no
accessibility), egui (185 crates, not Fluent), WPF or Windows Forms (a .NET
runtime) and a web view (a browser engine in front of private data).

The owner chose own drawing (2026-12-11): nothing from outside, the
controls stay Windows' own (UI Automation, the keyboard and input methods
work as before), Windows 10 keeps working, and so does
`tsubame-settings-check`. The cost is that every control's look is drawn
here, and every control drawn needs its accessibility checked by hand.
The windows were converted in the same issue, as described above. The WinUI 3 prototype is kept on the branch
`experiment-settings-winui3-not-adopted`, with these figures in its last
commit. What would change the answer: a stable release that an offline
installer can carry without tens of MB of runtime, or a control Win32 does
not have. The candidate window (TSU-22) runs inside other programs'
processes, where WinUI cannot be used at all; it can share this drawing.

The options were measured, and this section written, by an AI model.

## Registration

`regsvr32` calls `DllRegisterServer`, which writes, machine-wide: the COM
class (`InprocServer32`, apartment threading), the language profile for
Japanese (`0x0411`, shown as "tsubame"), and the categories. 64-bit and
32-bit programs see different registry views, so each DLL is registered by the
`regsvr32` of its kind; the install script does both.

The profile is registered **not enabled by default**: a user gets tsubame by
adding it to their keyboards. A test build that misbehaves then only reaches
accounts that chose it.

The profile's icon is the DLL's own icon group ([The icon](#the-icon)):
`RegisterProfile` gets the DLL's path and the index -101, which Windows'
functions for icons read as resource number 101 (a positive index would be
a position). Microsoft's sample input method registers its icon the same
way. Windows keeps both under the profile's key
(`HKLM\SOFTWARE\Microsoft\CTF\TIP\{class}\LanguageProfile\0x00000411\{profile}`,
values `IconFile` and `IconIndex`). That key is one for both registry views:
whichever DLL registers last, both views read its path, and both DLLs hold
the same icon.

The list of input methods that Win+Space opens shows the profile's icon in
front of the language and the input method's name, and the language's
short name (日本) when it cannot load the icon. On CI's Windows (build
26100) it showed the short name while the icon group was number 1 and the
profile named it -1, and the swallow with -101. `ExtractIconEx` too gave no
icon for -1, which is also how that function is asked for the number of
icons in a file; hence 101.

Categories claimed: *keyboard text service*, *display attribute provider*,
*COM-less* (the DLL does not rely on COM being initialized in the
application), *input mode compartment* (the mode is kept in the standard
compartments), *systray support* (the mode icon is made for the taskbar's
indicator), *immersive support* (AppContainer applications; see
[Sandboxed applications](#sandboxed-applications)) and *UI element
enabled* (applications that draw the lists themselves; see
[Games: UI-less mode](#candidate-window)). The one category **not**
claimed, with the consequence that Windows does not load tsubame there:

* *secure mode*: the sign-in screen and other secure desktops. Deliberate.

## The icon

tsubame's icon is the swallow of the official site, `site/mark.svg`, the
mark the owner chose (2026-12-15; where it comes from:
[site.md](site.md#the-mark-and-the-mascot)). Windows shows it for the input
profile in the list of Win+Space (above), for every program and DLL of the
package (in Explorer, Task Manager), on the Start menu's shortcuts, in the
settings program's title bar and taskbar button, and for the installer's
entry in Settings > Apps ([installer.md](installer.md#installing)). Not for the mode
indicator in the taskbar, which shows the mode ([Input modes](#input-modes)).

**The picture.** `packaging/windows/icon/tsubame.ico`, eight sizes: 16, 20,
24, 32, 40 and 48 pixels, which Microsoft's requirements for input methods
list, and 64 and 256 for Explorer's larger views. It is the mark as the site
shows it in dark mode: the bird at 80 % on its pale rounded badge. An icon
file has one picture for every background, and the navy bird alone is
nearly invisible on a dark taskbar or Start menu; on a light one the badge
is barely there. At 16, 20 and 24 pixels the whole drawing does not read
(the white patch on the front wing turns that wing into a pale smear, and
the eye, the cheek and the gradient are under a pixel), so those sizes
leave those details out and draw the bird at 90 %: a navy swallow with its
wings in a V and a red throat. Microsoft's page also says input method
icons should be black and white glyphs, the style of Windows 8's tray
icons; tsubame's is the swallow in colour, as the owner asked.

**How it is made.** `scripts/make-icon.py` draws it from `mark.svg` with
Python's standard library only, without the network: a small rasterizer that
knows exactly what the file uses (filled paths of `M`, `L`, `C`, `Z`, a
translation, one linear gradient, the badge) and stops at anything else.
Each pixel's coverage is the exact area of the outline inside it, and only
the four basic operations and square roots are used, so every platform
draws the same pixels. `--preview <dir>` writes each size and a sheet of
all of them on light and dark backgrounds, to look at before committing.
The file holds the images and nothing else: the smaller sizes are 32-bit
bitmaps with alpha, 256 a PNG with only its header, data and end chunks.
CI's Linux job runs `make-icon.py --check`, which fails if the committed
file is not what the script draws from the mark, pixel for pixel, or holds
anything more. When it was written, the script's drawing was compared by an
AI model with Chromium's rendering of the same SVG at 32 to 256 pixels:
the mean difference was 0.3 to 1.6 of 255 per colour, and at 256 pixels the
larger ones lay only along edges, where the two smooth differently; the
script's coverage matched the exact areas of random polygons. To change the icon, change the mark (or
the script), run the script, look at the preview at 16 pixels, and commit
both.

**How it gets into the programs.** No resource compiler and no crate.
`packaging/windows/icon/resource.rs` writes a compiled resource file
(`.res`, the format `rc.exe` writes and Microsoft's linker and LLVM's read)
with the icon's images and one icon group, number 101, and the build scripts
of the text service, the settings program, the engine host, the inference
program, the updater and the command-line tool include it with `#[path]`
and give the file to the linker for their one program or DLL. The same
file holds the program's version information
([below](#version-information)). It is only
done for Windows targets with Microsoft's linker; the test probe and the
settings checker get none, and the installer's custom actions, which no one
sees, only the version information. A resource adds no import, so the DLL loads wherever it did and the
import check sees no difference. A test
(`crates/tsubame-settings/tests/icon.rs`, on every platform) reads the
resource file back. The settings program loads the icon for each window
at the sizes of the window's DPI, again when the window moves to a display
of another scale; before, it drew a 「あ」 on blue at run time.

**What CI checks.** The installer's step "What it installed"
([installer.md](installer.md#what-ci-checks)) asks Windows for each icon
with the shell's function for taking an icon out of a file
(`ExtractIconEx`) and compares its pixels with the committed file's at the
same size: the profile's as both registry views give it, each program's and
DLL's, the three shortcuts' and the Apps entry's. A step after it takes
pictures of the screen for a person to look at.

## Version information

Every program and DLL the installer puts on a machine, and the installer's
custom actions DLL, has version information (Microsoft's `VERSIONINFO`
resource), written by the same `packaging/windows/icon/resource.rs` into
the same resource file as the icon, so still without a resource compiler.
SignPath Foundation signs only files that have it
([release-ci.md](release-ci.md#authenticode-through-signpath-prepared-off)),
and Windows shows it: Explorer in a file's properties (the Details tab),
Task Manager as the name of a process, the 更新 page of the settings window
as the name of a program that still runs an earlier text service
([updater.md](updater.md)).

What each file says: the product `tsubame`, the version of the build (the
workspace's, for example `0.5.0` as text and 0.5.0.0 as numbers, the same
for the file and the product), the copyright line of `LICENSE-MIT`, the
file's own name, and what it is, in Japanese, the language of tsubame's
pages (the resource's language is Japanese, its strings UTF-16):

| File | Its description |
|---|---|
| `tsubame_tsf.dll` | tsubame 日本語入力 |
| `tsubame-host.exe` | tsubame の変換エンジン |
| `tsubame-infer.exe` | tsubame の AI による変換 |
| `tsubame-settings.exe` | tsubame の設定 |
| `tsubame-update.exe` | tsubame の更新 |
| `tsubame.exe` | tsubame のコマンド ライン ツール |
| `tsubame_setup.dll` (the custom actions) | tsubame のインストーラーの処理 |

Before this, Task Manager named the background programs by their file
names (`tsubame-host.exe`).

**What checks it.** The test that reads the resource file back
(`crates/tsubame-settings/tests/icon.rs`) walks the version resource as
Windows does and checks every string, the numbers and their place after the
icon; a version that is not three numbers stops the build. On Windows, the
step "Every program and DLL has its version information" of the job that
builds the package (`windows.yml`)
asks Windows for each file's version information, every `.exe` and `.dll`
of the package (the test probe, which is not installed, left out) and the
custom actions: product `tsubame`, the workspace's version as text and as
numbers, the file's own name, a description.

## The C runtime, and what the package may depend on

**What went wrong.** The first package a person tried, on a freshly
installed Windows, did not install: `regsvr32` exit code 3, which means
Windows could not load `x64\tsubame_tsf.dll` at all. Rust's MSVC targets
link the C runtime dynamically unless told otherwise, so every program in
the package (both DLLs, the host, the tools) imported `VCRUNTIME140.dll`
and the `api-ms-win-crt-*` sets. `VCRUNTIME140.dll` belongs to the Visual
C++ redistributable, not to Windows; the tester's machine did not have it
in `System32`.

**What had been assumed.** That a package which installs and types on
GitHub's Windows runner installs on Windows. The runner has Visual Studio,
and with it everything a Visual Studio build can depend on, so no test that
runs there can notice such a dependency. Nothing in this repository had
said "the package depends on nothing but Windows"; it was taken for granted.

**The rule now.** Everything in the Windows package runs on a freshly
installed Windows 10 or 11 with nothing added. In particular the C runtime
(and, for C++ code, the C++ runtime) is linked statically into every DLL
and program:

* `.cargo/config.toml` sets `-C target-feature=+crt-static` for every
  `*-pc-windows-msvc` target, so a local `cargo build` and CI produce the
  same thing, for x64, x86 and ARM64.
* `RUSTFLAGS` in the environment *replaces* what the configuration file
  sets. So the crates whose output is in the package (`tsubame-tsf`,
  `tsubame-host`, `tsubame-cli`) refuse to compile for Windows without the
  static runtime (`compile_error!`), with a message that says what to add.
* Each DLL and program has its own copy of the runtime. That is safe here
  because nothing allocated by one is freed by another: the DLL's only
  interfaces are COM and the pipe to the host.

**Native code linked into a Rust program must follow** (`/MT`, not `/MD`).
Rust does not check this: objects compiled with `/MD` can link into a
`crt-static` program with nothing worse than a linker warning, which cargo
does not show, and the result imports `VCRUNTIME140.dll` and `MSVCP140.dll`
again. The only native code
today is llama.cpp and tsubame's C++ shim over it, built by CMake from a
build script:

* The build script (`crates/tsubame-infer/build.rs`; llama.cpp is linked
  into the inference program and into nothing else) reads `crt-static`
  from `CARGO_CFG_TARGET_FEATURE` and passes
  `-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded` (or `MultiThreadedDLL`) to
  CMake, and `CMakeLists.txt` keeps policy CMP0091 on for llama.cpp's
  directory so that the variable is honoured there.
* `tsubame-infer.exe` is in the package, so its crate has the
  `compile_error!` guard too, it is built without a `RUSTFLAGS` of its own
  (one that lacked `crt-static` would switch the static runtime off for
  that build), and the import check below covers it like every other file.
  The list of allowed DLLs needed no entry for it: with llama.cpp inside,
  it imports `advapi32.dll`, `kernel32.dll`, `ntdll.dll` and the
  synchronisation API set, and nothing else.
* A different C++ dependency later (anything built with the `cc` crate
  follows `crt-static` by itself; anything with its own build system does
  not) has to do the same.

**What CI proves now** (the *Windows frontend* workflow, on the staged
package, so on the files a tester gets):

* *No import outside Windows.* `scripts/check-pe-imports.py` reads the
  import tables (ordinary and delay-loaded) of every `.dll` and `.exe` in
  the package, the ARM64 DLL included, and fails if one names a DLL that is
  not on an explicit list of DLLs of Windows itself. The list is exact
  names, fifteen of them today, and has nothing for networking on it: a
  program in the package that starts importing `ws2_32.dll` fails the
  same check. Since the security review of 2026-12-12 it also fails a
  file that contains the name of a networking DLL or of Windows' HTTP
  objects, or the class id of WinHTTP's or BITS's, anywhere in its bytes
  (loading one by name at run time needs no import); since the second
  review, also the names of more such DLLs, of COM objects and Windows
  Runtime classes that open an address, of programs that download, class
  ids written as text, the functions of listed DLLs that reach another
  machine (`RegConnectRegistryW`, `CoCreateInstanceEx`, `CoGetObject`,
  `ShellExecuteW` …), and a program under another name (`.cpl`, none).
  Still a tripwire: a name put together at run time, or a path to a share
  on another machine given to an ordinary file function, passes it. The neural job of the *CI* workflow runs the same script on
  the Windows program that contains llama.cpp, for the runtime DLLs only.
* *The check can fail.* A control DLL built the way the first package was
  (dynamic runtime) is rejected by the script in every run.
* *The original failure, reproduced.* For the rest of the job the Visual
  C++ runtime DLLs are renamed out of `System32` and `SysWOW64` and the
  steps run with a search path of Windows' directories only. In that
  state `regsvr32` on the control DLL exits with code 3, as on the
  tester's machine, and the package installs, registers, is typed through
  by the probe (64-bit at medium integrity, 64-bit and 32-bit elevated),
  is diagnosed, fetches the language model with its own script, starts
  the inference program and verifies conversions with it, and is
  uninstalled.
* *The install script's failures* (`scripts/ci-installer-failures.ps1`):
  a package whose DLL needs the Visual C++ runtime is refused before
  anything is copied, naming `VCRUNTIME140.dll`; a DLL for the wrong
  architecture likewise; a DLL that loads but cannot be registered makes
  the script take back what it had installed, the 64-bit registration
  included, and nothing is left; in PowerShell's restricted language mode
  the script stops with the reason; `diagnose.ps1` runs without an
  installation and on a partial one, and `uninstall.ps1` removes the
  partial one.

**What it still cannot prove.**

* The runner is not a fresh Windows 11. Renaming the runtime DLLs removes
  the one difference that was hit; it is still Windows Server with
  hundreds of programs installed, an elevated shell and no Smart App
  Control. A dependency on something else the runner has and a new machine
  lacks, that is not an imported DLL, would not be seen: a DLL loaded by
  name at run time, a COM class, a font, a registry key. The DLL loads
  nothing by name (it looks up one function in `msctf.dll`, which the
  framework has loaded already); the classes it creates are the
  framework's own.
* The import check proves that the names are on the list, not that the
  list is right for every edition of Windows. The ten names are DLLs
  present since Windows 8 at least; a function missing from an older
  version of one of them would only show on that version.
* Smart App Control, App Control for Business and antivirus products have
  not been met by this build anywhere. What the scripts print when
  PowerShell is restricted was tested by switching PowerShell's
  constrained language mode on in a session, which restricts the scripts
  and nothing else: the error codes Windows gives for a blocked DLL, and the texts chosen
  for them in `check-load.ps1`, come from documentation, not from a run.
* The registry value read for Smart App Control's state
  (`VerifiedAndReputablePolicyState`) is not a documented interface; the
  script prints the raw number next to its reading of it.
* One person has confirmed the fix, on the machine where the first package
  failed: the package built from the fix installed there and typing works.
  That is one freshly installed x64 Windows, with the Visual C++ runtime
  absent. It says nothing about the paths above that the machine did not
  take: Smart App Control and the other policies, the installer's other
  failure messages, a failed registration being taken back.

## Hardening

The text service's DLL is loaded into every program the user types in, so
it is part of each of those programs: a fault in it is a fault there, and a
program may refuse it. Some programs start their processes with strict
Control Flow Guard, which loads no DLL built without it, and Windows can
give a process shadow stacks in strict mode, and refuse every DLL not
marked compatible with them (TSU-100). Until 0.4.0 nothing asked for
either: the Rust MSVC targets pass the linker `/NOLOGO` only.

**What every program and DLL of the package is built with** (since
TSU-100; `.cargo/config.toml`, for every `*-pc-windows-msvc` target):

| | Flag | What it does |
|---|---|---|
| Control Flow Guard | `-C control-flow-guard` (the linker's `/guard:cf`) | an indirect call may only go to a function the program lists as a target |
| Shadow stack compatibility | `-C link-arg=/CETCOMPAT`, x86 and x64 | marks the file as working with the processor's shadow stack, which checks every return address (CET); ARM64 has no such mark. Where the processor has shadow stacks, Windows gives a program so marked shadow stacks by itself (on the CI runners with AMD processors the probe has them without asking), in compatibility mode, where a violation ends the process if it happens in a module so marked |
| Where imports are loaded from | `-C link-arg=/DEPENDENTLOADFLAG:0x800` | the DLLs a file imports are looked for in System32 only (`LOAD_LIBRARY_SEARCH_SYSTEM32`), never in the program's own directory or the current one, where somebody could have put a DLL of the same name; everything tsubame imports is part of Windows (the import check above) |
| Address space layout randomization, data execution prevention | the linker's defaults (`/DYNAMICBASE`, `/HIGHENTROPYVA` for 64-bit files, `/NXCOMPAT`) | checked, not set |

`RUSTFLAGS` in the environment replaces that list, as it does for
`crt-static` above. So the build scripts of the crates whose output is in
the package (`tsubame-tsf`, `tsubame-host`, `tsubame-cli`,
`tsubame-settings`, `tsubame-infer`, `tsubame-update`) refuse a Windows
build without the three flags, with a message that says what to add
(`packaging/windows/hardening.rs`, which they include as they include the
icon's `resource.rs`). A test on every platform checks that the flags in
`.cargo/config.toml` are what that check asks for.

llama.cpp, the only native code, follows the Rust side as it does for the
runtime: `crates/tsubame-infer/build.rs` passes `TSUBAME_LLAMA_GUARD=ON` to
CMake when the Rust code has Control Flow Guard, and `native/CMakeLists.txt`
then compiles every target of llama.cpp with `/guard:cf`. The linker would
mark the program as guarded whatever its objects were compiled with, and
the indirect calls of code compiled without it would simply go unchecked,
so this needs a check of its own (below). `/CETCOMPAT` is a linker flag:
for the static libraries CMake builds here it changes nothing, and the
program gets it when rustc links it.

**What CI proves** (the *Windows frontend* workflow, and the neural job of
*CI* for the Windows programs it builds):

* *The bits are there.* `scripts/check-pe-imports.py` fails any file of the
  staged package, and the installer's custom-action DLL, that lacks
  `DYNAMIC_BASE` (or has its relocations stripped), `HIGH_ENTROPY_VA`
  (64-bit files), `NX_COMPAT`, `GUARD_CF` with instrumented code in the load
  configuration, the shadow stack mark (a debug directory entry of type 20,
  x86 and x64) or `DependentLoadFlags` with `0x800`. The package of 0.4.0
  fails it on the last three for every file (29 problems in 10 files).
* *llama.cpp's code is guarded.* `check-pe-imports.py --guarded-objects`
  reads every object in llama.cpp's static libraries and fails one without
  the compiler's mark for `/guard:cf` (bit `0x800` of `@feat.00`).
* *The check can fail.* Two control DLLs are built in every run, one
  without Control Flow Guard and one without `/CETCOMPAT`, each with
  everything else; the check must refuse each, for that one reason.
* *A program in strict mode types.* The probe starts itself, as an
  ordinary program, with strict Control Flow Guard and, where the machine
  can give a process shadow stacks (`IsUserCetAvailableInEnvironment`),
  strict shadow stacks, under which any shadow stack
  violation ends the process (`tsubame-tsf-probe strict`,
  `src/bin/probe/strict.rs`). There it checks that the policies are in
  force and that the control DLL without Control Flow Guard is refused,
  then selects tsubame and types in a rich edit and a plain edit control,
  the candidate window open and paged.
* *The engine host runs with them, confined.* In that process the probe
  also asks the engine host its text service reached what it took away
  from itself (`tsubame_ipc::confine`: Microsoft-signed images only, no
  dynamic code and the rest; TSU-99) and looks at its process from
  outside: it must hold all of that and have Control Flow Guard and, where
  the machine has shadow stacks, them too. A process cannot take either
  at run time; Windows gives both to a program built as above. The
  inference process is built the same way and checked for the bits.
* *The DLL loads where unmarked DLLs are refused.* Before that the probe
  starts itself without a window, with the same policies and the one that
  refuses DLLs not marked `/CETCOMPAT`, and checks that both control DLLs
  are refused and the text service's DLL, as Windows registered it, is
  loaded. Where the machine has no shadow stacks the probe says so (a note
  in the log and the job's summary) and checks Control Flow Guard alone,
  in which case the DLL without `/CETCOMPAT` must load. The runners differ:
  those with AMD processors (families 25 and 26) had shadow stacks in every
  run seen, one with an Intel processor (family 6, model 207) did not
  show them to its virtual machine (CPUID), and GitHub does not let a job
  choose. So a run checks shadow stacks or says it did not.

**What it cannot prove.**

* Rust's standard library comes precompiled, without Control Flow Guard:
  the indirect calls inside it are not checked. Building it with the
  program needs an unstable compiler option (`-Zbuild-std`).
* The strict pass runs the 64-bit probe. The 32-bit and ARM64 DLLs are
  checked for the bits, not loaded into a process in strict mode.
* Typing where unmarked DLLs are refused. On the runners' Windows (Server
  2025, build 26100) no process with that policy can show a window: when
  a process first shows one, Windows' text input framework
  (`textinputframework.dll`) loads `CoreUIComponents.dll`, which is not
  marked `/CETCOMPAT`, and the process ends there (exit code `0x675`,
  `ERROR_FAIL_FAST_EXCEPTION`). So no program the user types in runs with
  it today, and the probe types without it.
* It says nothing about the other mitigations a program may set: the one
  that loads only DLLs signed by Microsoft (see [Sandboxed
  applications](#sandboxed-applications), "Still open") refuses tsubame
  however it is built.

**What it costs**, on the CI runner (Windows Server 2025, an AMD processor
of family 25 with 4 logical cores, which has shadow stacks): the commit
before the change and the change, built on one runner and timed
alternately, in two runs of six rounds (branch
`hardening-cost-measurement`, runs 50066988619 and 50068306671); medians
of the twelve. The engine host and the command-line tool ran with shadow
stacks, which Windows gave them for `/CETCOMPAT`; the benchmarks use the
test dictionary of 13 entries and, for the neural lane, the real model.

| | Before | With the hardening | |
|---|---|---|---|
| Size of the programs and DLLs | | | +0.2 % to +2.3 % (the text service's DLL: x64 +1.0 %, x86 +2.2 %) |
| A key through the engine host (`bench ipc`), p50 / p95 | 58.6 / 78.8 µs | 59.3 / 79.9 µs | +1.2 % / +1.4 % |
| The same with live conversion on, p50 | 69.3 µs | 69.2 µs | none |
| A request the host answers without converting, p50 | 47.2 µs | 47.8 µs | +1.3 % |
| A phrase's list of candidates in one request, p50 | 6.61 ms | 7.26 ms | +9.9 % (the twelve timings: 6.55 to 7.08 ms before, 7.08 to 7.44 ms with) |
| Neural lane in one process, a key to its verified result, p50 | 25.7 ms | 26.5 ms | +2.9 % |
| Neural lane through the host, a key every 120 ms, p50 | 27.7 ms | 28.6 ms | +3.0 % |
| The engine host's memory when ready | 9.0 MiB | 9.3 MiB | +0.3 MiB |

The phrase's list is the shadow stacks, not Control Flow Guard. In a third
run (run 50078846029, a runner with an AMD processor of family 26, about
twice as fast), the change's programs also ran with shadow stacks off and
with Control Flow Guard off (Image File Execution Options, for those
programs only; `Get-ProcessMitigation` on the running processes showed
each state), alternately with both versions as built, six rounds each:

| p50 | Before | With the hardening | Shadow stacks off | Control Flow Guard off |
|---|---|---|---|---|
| A phrase's list of candidates in one request | 3.99 ms | 4.30 ms (+7.8 %) | 3.90 ms (−2.3 %) | 4.34 ms (+8.8 %) |
| A key through the engine host (`bench ipc`) | 33.0 µs | 33.3 µs | 32.8 µs | 33.6 µs |

A key handed to the text service's DLL itself took the same time with
either DLL (the workflow's `compare`, run 50087720122: the change against
the commit before it, six runs of each, alternately). Letters with the
list on screen, p50: 1,711 µs before and 1,704 µs with in the rich edit
control, 646 and 649 µs in the plain edit control, while the six runs of
one DLL spread by about 200 µs in the rich edit control. The probe that
typed was the change's in both, so it had shadow stacks in both.

## COM bindings: hand-written vtables

TSF is a COM API. `windows-sys`, which tsubame already used, has functions,
structures and constants but no COM interfaces. The choice was:

| | What it adds to `Cargo.lock` | |
|---|---|---|
| Microsoft's **`windows`** crate with `#[implement]`/`#[interface]` | 16 packages: `windows`, `windows-core`, `windows-collections`, `windows-future`, `windows-numerics`, `windows-reference`, `windows-threading`, `windows-time`, `windows-implement`, `windows-interface`, `windows-result`, `windows-strings` (Microsoft's), and `proc-macro2`, `quote`, `syn`, `unicode-ident` (not Microsoft's; they run at build time) | generated, complete, maintained; reference counting and `QueryInterface` are written for you |
| **Hand-written vtables over `windows-sys`** (chosen) | nothing | about 700 lines in `com.rs`; correctness is ours to show |

The product has four third-party packages; the first option would have made
it twenty, including build-time code from outside the platform vendor, for a
DLL that is loaded into every process. A COM interface is a table of function
pointers in a fixed order that has been frozen since Windows XP, so writing
the tables out is tractable. What makes it acceptable is how the risk of a
wrong table is handled:

* every interface is declared in one uniform notation (`interface!`) with
  **all** of its methods in order; methods tsubame never calls are `skip`
  entries that hold their slot without a signature that could be wrong;
* `scripts/check-com-vtables.py` compares every declaration with the tables
  in Microsoft's `windows` crate (generated from the Windows SDK's metadata):
  the interface identifier, all method names in vtable order, and for each
  method with a signature the parameter count, each parameter's ABI type and
  the return type. CI runs it on every change, against a checksum-verified
  copy of that crate that is downloaded as data and never built. Currently:
  34 interfaces, 191 vtable slots, 100 signatures, all matching (this
  milestone added the language bar interfaces, the preserved-key methods,
  and two methods of a range that reading back committed text needs);
* for the interfaces tsubame *implements*, the vtable is a struct literal, so
  the compiler checks every implemented function against the declaration;
* the end-to-end test calls through the tables in a 64-bit and a 32-bit
  process.

The comparison script and the choice of what to compare were written by the
same AI model that wrote the declarations. It was checked that the script
fails on a swapped pair of methods, a changed parameter, an extra parameter
and a wrong identifier.

## `unsafe`

`tsubame-frontend` forbids `unsafe`. In `tsubame-tsf` it is used where the
Windows API requires it and nowhere else, and every block says why it is
sound:

* `com.rs`: calling through COM vtables; the reference-counted object
  wrapper; `QueryInterface`/`AddRef`/`Release` for objects we implement;
* `service.rs`, `attrs.rs`, `dll.rs`: the `extern "system"` entry points
  (dereferencing the framework's pointers after null checks), the object with
  two interfaces (one pointer adjustment), looking up one function of
  `msctf.dll` by name;
* `edit.rs`: TSF calls inside edit sessions; reading the `VARIANT` union;
* `window.rs`, `ticker.rs`: window, timer and GDI calls; the windows' data
  pointers;
* `modebar.rs`: the language bar button (an object with two interfaces, like
  the text service itself) and drawing its icon;
* `host.rs`, `register.rs`, `trace.rs`, `keys.rs`: registry, module path,
  thread pool, keyboard state;
* `tools.rs`: starting the settings program and the dictionary tool, and
  the pipe that hands them the selection;
* `bin/probe.rs`: the test program.

## Sandboxed applications

*Built in TSU-15. CI runs it in an AppContainer and at low integrity of
its own making; nobody has tried it in a real Store application, the Start
menu's search box or Settings yet. The security design (why the user's
ordinary host serves sandboxes, what they may do, what an attacker there
gets) is in [ipc-security.md](ipc-security.md#sandboxed-processes).*

**Where this applies.**

* **AppContainer applications**: Store/UWP applications, the Start menu's
  search box, the Settings application, parts of the shell. Windows offers
  them only text services that claim the *immersive support* category;
  tsubame now claims it.
* **Low-integrity processes that are not AppContainers**: some browsers'
  sandboxed processes and older programs' protected modes. Windows loads
  the DLL there anyway.
* **Browsers.** Chrome, Edge and Firefox do text input in their main
  process, which is not sandboxed; their sandboxed renderers do not load
  input methods. The CI probe types into Edge as an ordinary application.
* **Packaged desktop applications** (Windows 11 Notepad, Windows Terminal)
  run with full trust at medium integrity: ordinary applications.

**How it works.**

1. *Windows loads the DLL there.* The text service registers
   `GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT` (CI checks the registry for it), and
   AppContainers can read and run its two DLLs: `%ProgramFiles%` grants
   *all application packages* read and execute, the files inherit it, and
   the install script checks that it is so and grants it on the two DLLs
   if an administrator took it away. CI checks the DLLs' access lists after
   installing.
2. *The DLL finds the host.* In a sandboxed process the IPC layer computes
   the name of the sandboxed endpoint (`...-s`) instead of the ordinary one,
   and checks the pipe it opens: labelled low, created by an ordinary
   process of the user. Nothing else in the DLL changes: it creates no
   thread and reads no file (its one setting, the key table, comes from
   the host).
3. *It never starts a host there.* A host started from inside a sandbox
   would inherit the sandbox; the DLL leaves that to the sign-in start and
   to ordinary applications. Until one has started a host, keys in a
   sandboxed application pass through as direct input, and the DLL tries
   again with its usual pauses.
   Nor does it ask for suggestions there: the list would show a sandbox
   the user's input history, and the host refuses it
   ([suggestions.md](suggestions.md#sandboxed-applications)).
4. *The host serves it under a stricter contract:* conversions with the
   user's dictionary and lessons, nothing taught, no way to read or change
   the user's data, no neural lane, limits of its own. A sandboxed DLL
   asks for nothing that is refused there: it types, converts, reconverts,
   commits, takes a commit back and reads the key table's two settings, so
   keys do what they do in every other application. It does not ask
   whether live conversion is on (the DLL knows its connection is the
   sandboxed one), and types as with it off. It changes no setting
   (the command-line tool does that, outside any sandbox).

**Differences the user can notice:**

* Corrections made in a sandboxed application are not learned. What was
  learned elsewhere applies.
* The language model does not check conversions there.
* No live conversion there, whatever `live` says: the text stays kana
  until Space, and Enter commits it as typed, as with live conversion off.
  The host does not serve it to sandboxed connections; why is in
  [ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection).
* No list of suggestions appears while typing, and what is committed
  there is not offered as a suggestion elsewhere.
* Readings are limited to 512 kana (elsewhere 1,365); a key beyond that
  is refused by the host as at the ordinary limit.
* If no host is running, nothing starts one from there.

**Still open** (needs a real machine):

* *The candidate window* is an ordinary top-level window of the
  application's process. Over an immersive application (the Start menu's
  search, a Store application) Windows has rules for such windows, and the
  documented route is the framework's UI-element interfaces, which let the
  application or the system draw the list. The search box in particular
  draws candidates itself for input methods that support UI-less mode and
  its search interfaces; tsubame supports the first since TSU-22, not the
  second. Whether the search box then draws tsubame's list, or tsubame's
  window shows (where, and above what), is the first thing to look at.
* Whether the Start menu's search host, Settings or particular Store
  applications refuse DLLs that are not signed by Microsoft (a process
  mitigation; signing tsubame would not help there).
* `SetTimer` on the DLL's message-only window (pushed updates; sandboxed
  connections get none anyway) and the mode icon in the taskbar indicator
  while an immersive application has the focus.

**How another input method does it.** Mozc (the open-source base of Google
Japanese Input) grants *all application packages* access to its converter's
pipe and read access to its program files, and claims immersive support.
Its converter then serves sandboxed clients with the same state as
everyone else, the user's history included, and learns from them. tsubame's
design is that route with the connections marked untrusted. (From reading
Mozc's source for the idea; no code is taken from it.)

## ARM64

Required for the product; not in this milestone. The DLL builds for
`aarch64-pc-windows-msvc` in CI and the result is in the package under
`unsupported\arm64`. It has never been loaded. Making ARM64 Windows work
takes more than that file:

* On ARM64 Windows, native ARM64 programs and emulated x64 programs share
  **one** 64-bit registry view, so the one `InprocServer32` path must work
  for both. The supported way is an ARM64X file: either one DLL that contains
  both ARM64 and ARM64EC code, or a small ARM64X *forwarder* DLL (built by the
  linker from a definition file, no code) that redirects to the ARM64 or the
  x64 DLL depending on the process. The forwarder needs a link step that
  cargo does not do by itself.
* The host can be built natively for ARM64 (it is plain Rust; the neural
  lane's llama.cpp builds for ARM64 as well) or run as x64 under emulation;
  the 32-bit DLL is used as it is.
* The install script needs an architecture branch.
* GitHub offers hosted `windows-11-arm` runners, so the probe could run
  there natively and under emulation; this is what would make it verifiable.

Estimated at a day or two with CI able to check the result.

## Required for the product, not in this milestone

tsubame is meant to replace the input method people use now. These are not
optional extras; they are later work, and nothing in this milestone is built
in a way that assumes they will not come:

* **Sandboxed applications**: built (above); the candidate window over
  immersive applications and the Start menu's own candidate list need a
  real machine.
* **ARM64** (above).
* **Settings that the text service follows.** The settings are kept by
  the engine host and read from it over the protocol, so that an elevated
  or sandboxed text service needs no access to the user's files; today
  they are the key table's preset and the user's own table, the input
  method (romaji or kana), and private mode
  ([user-data.md](user-data.md#settings)). The settings window changes
  all of them ([The settings program](#the-settings-program)), as the
  command-line tool does, and the input method changes with Alt+ImeOn
  too. Other choices a setting should cover
  are written down where they are made (the starting mode, the space bar's
  full-width space). Apart from the welcome's mark, the DLL reads no
  per-user value of its own.
* **Editors for the key table and the romaji table** in the settings
  window, as Google Japanese Input has: a list of rules or key lines to
  change one by one. Today the window reads a whole table from a file
  (describing it first), writes the one in use to a file and goes back to
  the built-in one ([The windows](#the-windows)).
* **An installer with a user interface**, and an updater that does not need
  the network from inside the product. Today: two PowerShell scripts.
* **Code signing.** Without it Smart App Control and some applications will
  not load the DLL at all. When and how is the owner's decision.

## What has been verified

Several levels, and nothing should be read as more than its level. Everything
except the first paragraph below was done by an AI model and by automation.

**Tried by a person, once.** The first package a person tried could not be
installed on their freshly installed Windows (see
[The C runtime](#the-c-runtime-and-what-the-package-may-depend-on)). The
package built from the fix (workflow run 48571112366) installed on that
same machine, and the tester reports that typing works. That is all that is
known from a real machine: one x64 virtual machine, installation and basic
typing. Which programs and keys were tried was not reported, and none of
the items in the testing guide's list has been reported on.

**Ran on GitHub's Windows runner (automation, not a person).** The *Windows
frontend* workflow builds the DLL for x64 and x86, stages the package, runs
`install.ps1` in Windows PowerShell 5.1, and runs `tsubame-tsf-probe` three
times: as a 64-bit program at medium integrity (what a program started from
the Start menu has), as a 64-bit program elevated, and as a 32-bit program
elevated. The probe creates a rich edit control (which implements the
framework itself) and a plain edit control (which goes through Windows'
compatibility layer), selects tsubame for its process, and presses keys
with `SendInput`; the DLL has to start the real host itself, with the full
dictionary. About a hundred checks per run; a run fails if one does, or if
the DLL counted a panic or a call on the wrong thread. What they cover:

* *The classic flow*, in both controls: kana and Enter; Space and Enter;
  Esc; Backspace; typing on after a conversion; choosing another candidate
  (the candidate window visible, then gone, and where it was).
* *The candidate window's theme*, in the rich edit control, with the
  window open: the colours it starts in (the runner's: light), then dark
  switched on as the Settings app switches it (the user's
  `AppsUseLightTheme`, then `WM_SETTINGCHANGE` with `ImmersiveColorSet` to
  every window), then high contrast switched on through
  `SPI_SETHIGHCONTRAST` as the Settings app does, then both back. Each
  time three pixels are read off the screen where the window's layout at
  its DPI puts them (the room inside the frame, the selected entry's fill,
  its mark) and must be the theme's colours, and the window is
  photographed (`*-richedit-dark.png`, `*-richedit-hc.png`), and in each
  theme the block of forms at the end of the list is photographed too, ↑
  twice from the second candidate and ↓ twice back
  (`*-richedit-forms-light.png`, `-forms-dark.png`, `-forms-hc.png`). If a switch
  closes the window (on the runner, switching high contrast ends the
  composition), the probe logs what became of it (the text service's
  phase, the control's text, which window has the foreground) and opens it
  again by typing before it looks. In the
  sandboxed runs the probe notes whether the user's choice could be read
  from inside the sandbox.
* *The block of forms*, in the rich edit control: `neko`, Space and ↑
  must give `neko` with the window up; UI Automation must read the
  block's labels as the `ItemStatus` of the last entries of the page, in
  order, with the selected entry `neko`, すべて小文字, last in the whole
  list; the window must have drawn a label beside exactly those rows
  (`labels=`); ↑ gives `Neko` and ↓ `neko` again, and Enter commits
  `neko` (`candidate-forms`, `candidate-forms-commit`).
* *The mouse in the candidate window*, in the rich edit control, with
  real pointer input (`SendInput`) where the window's layout at its DPI
  puts its entries and buttons: the entry under the pointer is shaded and
  is not once the pointer has left (pixels, in light and dark); a click
  on the first candidate gives what its digit gives; the down, down and up
  buttons and a click on the second entry give what PageDown and 2 give; a wheel
  notch and 2 give the same (asserted when Windows sends the wheel to the
  window under the pointer, noted otherwise); a click on the first
  suggestion gives what Tab and Enter give. After each, the probe's
  window still has the foreground and the control the keyboard. The page
  buttons are photographed (`*-richedit-pages.png`).
* *The candidate window among windows and screens*, in the rich edit
  control: owned by the probe's window while up and by none when hidden;
  `EVENT_OBJECT_IME_SHOW`, `_CHANGE` (the control moved 40 px lower, the
  window with it) and `_HIDE`, counted by a WinEvent hook; with the
  probe's window moved so that the text is in the bottom right corner of
  the work area, the window inside the work area and above the text; with
  the probe's thread switched to per-monitor awareness (v2) and back, the
  window made again in each; and, per-monitor aware, the display's scale
  changed to 150% with the window open (after switching to the display's
  largest mode if the runner's is too small for that scale, as the
  settings program's check does): the window at 144 DPI and of the height
  its layout has there, and at 96 again once the scale is back
  (`*-richedit-150-open.png`: the window that was open while the scale
  changed, drawn at 150% only where Windows told it so).
* *The mode*: a new thread starts in direct input; writing the framework's
  compartment switches it; the language bar has tsubame's input-mode item,
  a click on it switches, its two icons differ and are painted into the
  screenshot; 半角/全角, Alt+\` (the window does not fall into its menu) and
  変換 each switch exactly once and the compartments agree.
* *The input modes*, in the rich edit control: the katakana key, Shift+無変換,
  英数 and the ひらがな key each give the mode they should, the conversion
  compartment then holds Microsoft IME's value for it (0x1B, 0x18, 0x19),
  and typing in it commits ネコ, ｏｋ, ねこ; 英数 from hiragana is direct
  input; an application writing 0x13 into the compartment gets half-width
  katakana (ﾈｺ); Ctrl+Caps Lock gives hiragana, and of the keys pressed
  only Ctrl reaches the window. Whether Windows toggled Caps Lock under
  that key is written down, not checked (on the runner it did not). The keys are sent
  as the virtual-key codes in Windows' headers (`VK_DBE_KATAKANA`,
  `VK_DBE_HIRAGANA`, `VK_DBE_ALPHANUMERIC`, `VK_NONCONVERT`); which code a
  real Japanese keyboard sends for which key and Shift state was not
  checked.
* *The key table*: a one-line table imported with the packaged
  `tsubame.exe keys import` reaches the text service at a key release,
  without a focus change (a counter in the DLL says so; under a second
  after the import), Ctrl+J while typing then does what the line says
  (ネコ, where Microsoft IME's keys leave ねこ), and `tsubame keys reset`
  puts it back. Only where the host keeps the user's data: in the run at
  medium integrity, not in the two elevated ones; on a machine where the
  user has chosen keys of their own the step is skipped.
* *ImeOn and ImeOff with modifiers*, sent as the virtual keys
  `VK_IME_ON` and `VK_IME_OFF`: Shift+ImeOn gives full-width katakana and
  ImeOn hiragana again; while typing, Ctrl+ImeOff makes the composition
  katakana (ネコ) and Shift+ImeOff full-width letters (ｎｅｋｏ).
* *Kana input*, in the run at medium integrity: the keyboard layout's kana
  are compared with tsubame's copy of its arrangement, key by key, with
  and without Shift (the runner's Japanese layout is the one for
  101/102-key keyboards); `tsubame settings set input.method kana` reaches
  the text service at a key release and clears the compartment's `ROMAN`
  bit; か ゛ は ゜ う ゛ ろ ー and Shift with 3 0 Z, typed on the keys the
  layout has them on, give がぱゔろーぁをっ; the , and B keys and Space
  give 猫; F10 after ちか gives `at`; Alt+ImeOn switches back to romaji,
  the text service writes the setting once, the window does not fall into
  its menu, and `ka` is か again.
* *The user's romaji table*, in the run at medium integrity: the packaged
  `tsubame.exe romaji export` prints the built-in table; with two rules
  added (`zq` → 猫, `;` → っ) and the file imported with
  `tsubame.exe romaji import`, `zq` `;` `ka` and Enter give 猫っか, so a
  rule for `;` matches the `；` the text service sends; after
  `tsubame romaji reset`, `ka` is か. On a machine where the user has a
  table of their own the step is skipped. Typing with the table was
  checked; when a connection takes it (between words) was checked by the
  host's tests only.
* *Keys*: F6 to F10 (F10 does not open the menu); Esc level by level; the
  full-width space; a digit picking from the list; Shift+← and Shift+→
  resizing a phrase.
* *Widths, Latin words, the cursor*: `？！１２`; `Windows11` after a capital;
  `PCを`; three times ←, then typing, lands in the middle, and the rich
  edit control reports its cursor there; Delete and Backspace on either
  side.
* *Taking a commit back*: Ctrl+Backspace restores the conversion in the
  rich edit control; in the plain edit control, and after the text was
  changed behind tsubame's back, it changes nothing and nothing is being
  composed afterwards.
* *Focus*: leaving a control in the middle of a composition leaves the
  text there, and the first key in the other control is converted (the
  defect of the first milestone; zero keys arrived before the policy of
  the new place was known).
* *A busy application*: the probe holds the document's lock (an edit
  session of its own, for reading and for writing) while it types a word
  and Enter. In the rich edit control the text service gets no edit
  session meanwhile, none is refused, and the text arrives when the lock
  is released: five sessions that had been queued. (The compatibility
  layer of the plain edit control lets the text service in under the
  probe's write lock; the text arrives there too.) A read-only control:
  nothing is composed, no key is taken.
* *A program from somebody else*: in the first of the three runs the
  probe selects tsubame for the whole session, starts Microsoft Edge on a
  page with one text box, types two plain letters, presses 半角/全角, types
  `nihongo`, Space, Enter, and reads the result from the window's title:
  `ab日本語`. The DLL is then running inside the browser, where the probe
  cannot ask it anything, so this shows that composition and conversion
  work there and nothing more (no look at the candidate window, the
  indicator or the timings). Edge hands the text service the text box
  only once the page has told the browser where the focus is; until then
  keys reach the page as letters, whatever input method is on. After a
  slow start of the browser (on runners busy installing updates its
  window came after 21 and 28 s instead of 1 to 3) that came seconds
  after the first keys, and `nihongo` arrived as letters while the text
  service was connected and Japanese input on. So the probe types the
  word up to six times, 3 s apart, and says which attempt was converted;
  it fails if none was (TSU-55).
* *Learning*: choosing the second candidate teaches the host; Ctrl+Z
  right after takes it back (`UNDO_COMMIT`). The probe switches learning
  off for the rest of its run and restores the setting, so that a person
  who runs it loses nothing.
* *The user dictionary*: a file in Google Japanese Input's export format
  is imported with the packaged `tsubame.exe`, the word is typed and
  converted, and removed again.
* *Secrets*: a password edit control and a control that declares the
  password input scope get plain letters; in a control that declares the
  private scope conversion works, nothing is learned and no suggestion is
  shown.
* *Reconversion*, in the rich edit control:
  * 変換 on a selection gives a conversion with the list open, and Escape
    goes to the reading and then back to the original;
  * another candidate replaces exactly the selection;
  * at a caret in `日本語を話す` only `日本語を` is taken;
  * in direct input 変換 switches on and reconverts a selection, and
    leaves a caret alone;
  * an application's `QueryRange` and `Reconvert` work through tsubame's
    function provider and through the system's, which passes them on;
  * with learning on, a cancelled and an unchanged reconversion teach
    nothing;
  * with bold and italic characters in the selection, an unchanged commit
    and a cancel through the reading leave every character's format and
    the control's undo history as they were, and a change of one phrase
    leaves the other phrase's formatting alone. A change of the same
    length is not recorded in this control's undo history; one that makes
    the text longer only in part: one undo removes the added characters
    alone, and the history before it is gone (reported, the control's
    decision).

  In the plain edit control nothing is reconverted and nothing changes.
  In both password fields 変換 never reaches the reconversion.
* *Suggestions*: typing `arigatou` without Space shows the list (the
  window is on screen and `suggestions_shown` counted it). Tab enters it,
  and Enter commits a suggestion, which differs from what was typed. The
  list then closes. This is checked in both controls, and the list is
  painted into a screenshot. The probe types with learning off, so the
  input history is not exercised there, and neither is Ctrl+Delete.
  That the list is drawn after the key: the probe hands `arigatou` over
  as a burst with no timer or painting between the keys (straight to the
  framework's keystroke manager in the rich edit control; through the
  input queue in the plain one, which takes its keys through IMM32, and
  where the probe holds back a timer message that comes out of the queue
  between the keys). No key draws the list, and it is drawn once
  afterwards (`suggestions-after-keys`). These checks go by the text
  service's counters: that no key drew the list itself (`lists_late`)
  holds in every attempt; the rest needs an attempt in which nothing was
  drawn and no timer went off while the keys were handled. Through the
  input queue the timer went off between the keys twice on slow runners
  (PR #43's and PR #41's runs); such an attempt is reported and repeated,
  at most three times. With Tab and Enter in the same burst, the
  suggestion is committed and nothing is drawn
  (`suggestion-before-drawn`). A composition ended by Escape, or by the
  focus moving to the other control, before the timer goes off gets no
  list (`suggestions-gone`). With 150 ms of no messages before the last
  key, as in a program that never delivers the timer, that key draws the
  list itself (`suggestions-late-timer`). In the rich edit control, the
  list follows the text when the control's margin grows and when the
  control moves in its window; text the program puts in front of the
  composition ends it there, so that case shows nothing
  (`suggestions-follow-layout`).
* *The host*: killed in the middle of a composition, the word is finished
  in kana once a new host is up, with the keys after the kill and Enter
  arriving while the text service starts it (`host-death`), and while a
  host started by the probe is held in its loading state until the probe
  lets it go (`host-held`: the keys and Enter wait, and the kana come
  without another key); neither may change the focus or see the control
  end the composition. A host that pushes a second answer 400 ms late
  replaces an untouched conversion and does not replace one the user has
  moved in.
* *Live conversion's default*, before anything else is typed: where the
  host keeps the user's data (the medium-integrity run, a new user on the
  runner) the setting `live` is `on` and `live.enter` is `twice`, neither
  set by the user (`live-default/on`, `live-default/enter`), and
  `nihongo` typed at the probe's pace, a pause, and one Enter without
  Space commit `日本語` in both controls (`live-default`; after the pause
  nothing is left in kana, so the first Enter commits; the plain edit
  control shows the composition outside its text, so what Enter commits
  is what tells); then the probe types
  `kyouhaiitenkidesune` at 120 ms a key and prints what was on screen and
  what Enter committed, with Enter at once and after a second's pause, and
  whether the first Enter converted and showed something before a second
  committed (`live-default/first-sentence-*`, notes). Then it switches live
  conversion off as the user would, for the checks below, which were
  written for it off (`setup/live-off`), and puts it back at the end
  (`cleanup/live`). After `host-held` and `host-death` have replaced the
  host, the new host still has it off and Enter commits `nihongo` as
  `にほんご` (`live-off-kept`): an explicit off survives the host. In the
  two elevated runs the host keeps no user data: it says off, and Enter
  commits `にほんご` in both controls (`live-default-off`).
* *Live conversion*, in the rich edit control: the probe switches it on
  through the protocol, moves the focus away and back, and checks that
  `nihongo` shows as `日本語` before Enter (preset `eager`) and is committed
  so without leaving live conversion; that with `steady` and a 400 ms pause
  `sakana` stays kana right after the keys and converts to `魚` by itself
  through the DLL's timer (the `live_displays` counter goes up); and that a
  candidate chosen with Space and ↓ is still what the control shows a
  second later, while the pause passes, and is what Enter commits. Then,
  with `live.enter` at its default (`twice`), in both controls: with
  everything converted (`eager`) one Enter commits `日本語`
  (`live-enter-nothing-left`); with the word at the caret still kana
  (`steady` with a pause that never comes, `sakana`) the first Enter
  leaves the composition open, showing `魚` in the rich edit control and
  nothing committed in the plain one, and the second commits `魚`
  (`live-enter-twice`). Then it puts the settings back as they were.
  Without a model: the installed host has none, so this is the
  dictionary-only path. The key-timing runs (`timing`) with live
  conversion on set `live.enter` to `convert`: each word is committed by
  its one Enter, with the round trip the default's first Enter makes.

* *Marks under unsure phrases* (`marks`, with the model installed,
  TSU-77): the probe types 「とてもきれいな字ですね」 (or the next of three
  like it, if the model on the runner's processor does not hesitate over
  the first) with live conversion waiting for the model, and checks in its
  rich edit and plain edit controls that the text service drew the mark
  (`unsure_drawn`) and that Ctrl+. opened the candidates (`unsure_jumps`,
  the list on screen); then it types the same sentence into Microsoft
  Edge (a `textarea`) and Notepad and photographs each, before and after
  Ctrl+. (`marks-*.bmp` in the evidence). What the pictures show (an AI
  model read them, pixel by pixel where the lines are small; no person
  has looked): Edge, Notepad and the plain edit control (whose
  composition the compatibility layer draws) draw the mark as a dashed
  line under きれい, plainly longer than the dots under the kana around it
  and different from the solid line under 字. The rich edit control
  draws the dotted and the dashed line alike (3 pixels on, 3 off, at
  100%), so the mark cannot be seen there; its counter says it
  was asked for. After Ctrl+. the list opens on きれいな with 綺麗な
  second, in all four. Nobody has looked at the mark in Word or in a
  Store application.

* *The line under what the model changed, and its star* (the same
  `marks` step, TSU-86): in that sentence the model writes 字 where the
  dictionary writes 地. In its rich edit and plain edit controls the probe
  checks that the text service drew the line (`model_drawn`). In the rich
  edit control it then converts and opens the list of one phrase after
  another until one has the star (`model_listed`). It checks on the
  screen that the square beside the entry the window names (`star` in the
  diagnostics) differs from its row, and the same square of the entry
  beside it does not: in light, in dark (switched while the list is open)
  and in high contrast (switched as Windows does; on the runner that ends
  the composition, and the probe types it again). In every program it
  counts the pixels of the line's blue (`#0078D4`, give or take 40 per
  channel) that lie in runs of four or more side by side, with the
  composition on screen and after it. CI run 49767204295 counted 13 and 0
  in the rich edit control, 15 and 0 in the plain edit control, 22 and 0
  in Edge and 12 and 0 in Notepad: all four draw `crLine` in its colour,
  the plain edit control through the compatibility layer. In the pictures
  (an AI model read them, enlarged; no person has looked) the blue line
  is under 字 alone, solid, in each; the other lines keep their colour.
  The list of 字ですね has the star at the end of its row in all three
  themes, with 地ですね selected under it (the probe's Space moved the
  selection). In high contrast the rich edit control drew its text white
  on a white box after the switch, so that picture shows nothing of the
  line. That high contrast sets no colour is checked by the attributes'
  own test (`attrs.rs`), and the probe counted none of the blue there.

**Sandboxed processes**, in two more runs of the installed probe. As an
ordinary program it adds a made-up word to the user dictionary, teaches
the user's host one conversion and switches live conversion on (`eager`;
on is also the default),
then starts itself in an AppContainer of
its own (a profile it creates and deletes) and, in the second run, at low
integrity. Inside, it checks that it is where it should be (integrity
level, AppContainer or not), that the plain endpoint is the sandboxed one,
that the word and the taught conversion are there, that committing another
conversion teaches nothing, that every request a sandboxed client may not
make is refused (live conversion's requests and settings among them)
while the connection keeps converting, that the status is the reduced one
and that a reading of 513 kana is refused; then it types `nihongo`, Space,
Enter in a rich edit control through the text service and expects
`日本語`, types `nihongo` again and expects `にほんご` half a second later
with no live display taken (live conversion is on, and not there), and
checks that the DLL did not try to start a host. Outside again it checks
that the user's data is as it left it and takes the word, the lesson and
the live conversion settings back. The workflow also checks the immersive
support category in both registry views and that the DLLs' access lists
let AppContainers read and run them and nothing more.

Then `diagnose.ps1` and `uninstall.ps1` run, and the workflow checks the
diagnostics' new lines and that nothing is left registered, running or
installed.

Measured there, inside the DLL, over the roughly 500 keys each run consumes
(one job on a shared runner; expect these to move): a consumed key took 1.1
to 1.5 ms on average from `OnKeyDown` to its return, which includes the
requests to the host and, in these controls, the edit of the document; half
of them at most 1.6 ms (3.2 ms in the 32-bit run), nine in ten at most
3.2 ms, 99 in 100 at most 6.4 ms. The state machine's share, with every
request to the host, was 0.11 ms on average and 0.66 ms at most. Answering
`OnTestKeyDown` took under 10 µs on average. This is not key-to-display
time: what the application and the compositor do after the DLL returns is
not in it. The x64 DLL is 448 KB, the x86 DLL 376 KB, the host 671 KB
(release builds with the workspace's settings). Each run's summary page has
that run's numbers.

**The slow first key** (90 to 113 ms in the first milestone, once per
freshly started system) was looked for with timers inside the DLL. It is
not the host and not the state machine (0.7 ms at most in the same runs).
It is Windows drawing or measuring Japanese glyphs for the first time in
the session, which loads them from the font file. Three places were seen,
in the first program of four runs: measuring the text of the candidate
list (58 ms twice; putting the window on screen took under 1 ms), drawing
the あ icon when a key first switches to Japanese input (70 to 248 ms),
and, in the application's own code, drawing the composition. The slowest
key of the first program was between 93 and 343 ms in those runs, and
between 5 and 23 ms in the second and third program of the same runs,
which start when the glyphs are loaded.

What was done about it: tsubame creates the candidate window, uses its
font and draws both mode icons from a timer 200 ms after it is activated,
when no key is waiting (38 to 128 ms there in the first program of a run,
2 to 4 ms in the later ones). What remains is per glyph: candidates the
warm-up did not draw are still loaded when they are first measured, and
what the application draws is the application's. It is not bounded
further. Measuring text on another thread is not available to a DLL that
has none, and a candidate window sized without measuring would only move
the same work to the paint that follows. This is a cost of a system on
which nothing Japanese has been drawn yet, which is what a CI runner is
and a Japanese user's desktop is not; nobody has measured the latter.

Limits of that test: the runner is Windows Server 2025, not Windows 11; one
display at 100% scaling; the runner's Japanese layout is the one for
101/102-key keyboards, so the keys only a Japanese keyboard has (ろ, ¥)
were never pressed, and no physical keyboard is involved; two controls
in a program written for the purpose and one text box in one browser; the medium-integrity run still uses an
administrator's token with a lowered integrity level, not a standard user's;
nobody looks at the taskbar, so that the mode item is registered and paints
two different icons is known, and that Windows shows it next to the clock
is not; the screenshots in the run's artifacts are the only look anyone has
had at the composition and the candidate window.

**The settings program, on the same runner (automation).** Two programs
look at it, both written by the same AI model as the windows.

* *The probe*, in each of its three runs: text is put into the rich edit
  control and selected, and Ctrl+F7 is pressed. In the ordinary run the
  word registration window must open with the selection as its word, and
  is closed again; in direct input Ctrl+F7 must open nothing. Then the
  probe calls the mode item's click method with the right button, reads
  the menu while it is open (texts, greyed or not), photographs it
  (`medium-menu.png`, `x64-menu.png`, `x86-menu.png` in the artifacts) and
  presses the access key of 設定; the settings window must open. In the
  two elevated runs Ctrl+F7 must open nothing and leave the text as it
  was, and the menu must have its three items greyed and the line for
  elevated programs.
* *`tsubame-settings-check`* (`crates/tsubame-settings/src/bin/check.rs`),
  at medium integrity, against the installed program and the user's host:
  the welcome (appears without taking the focus, sets its mark, a second
  start ends without a window); the settings (the language model's state
  is shown, the learning box agrees with the host, the private mode box
  switches the host's private mode on and off, so does the live conversion
  box with the host's `live` on a page not shown, the key preset list and
  the input method list show the host's value and choosing another changes
  it, then back; the suggestion count likewise, the settings under the
  suggestion switch are greyed out exactly while it is off, and the input
  history's line says what the host counts; each page,
  chosen in the list as a click chooses it, shows its own sections and no
  others; and Ctrl+Tab, pressed as keys when the window is in the
  foreground, moves to the next page, which the log says was skipped
  otherwise); the list of spellings (as many rows as the host has; a
  search narrows them; the Delete key asks, in a window of the program's
  own with the question's text and its two buttons, and yes makes the
  host forget the row); word
  registration with a
  selection on standard input (the word field holds it; registering adds
  the word to the host's user dictionary); the dictionary tool (as many
  rows as the host has entries; searching narrows them); the import of a
  made-up Microsoft IME export in UTF-16 (the window describes it, the
  import runs, the words are in the host); the romaji table window with a
  made-up table (it describes the rules, the line left out and the rule
  with a capital; using it changes the host's table and the line of what
  is in use; a table with a line the reader refuses says why and cannot be
  used); the key table window with a made-up table (the lines used and the
  one left out; used alone, the host's preset becomes none); in both, the
  file's path shown whole or, too long for its line, shortened in the
  middle with its name kept (`romaji/path`, `keys/path`; the program does
  that itself, since Windows' path ellipsis cut off the end of a path only
  a little too long). For each window it asks UI
  Automation what the controls are and what they are called, through the
  COM interface that screen readers use (`IUIAutomation`; the .NET client
  has proxies of its own for Win32 controls, which called every control a
  pane and named a field by its contents). It fails on a control that can
  be reached or operated but has no name, and on a field named only by
  what is in it rather than by its label. It photographs the windows, also
  with `--theme dark`, and in each look the question the Delete key asks
  (`settings-learned-confirm*`, answered no). Then it tries to set the display to 200% (through
  an undocumented call that Windows' Settings app makes, after raising the
  display's resolution if 200% is not offered at the current one) or, if
  the display does not offer 200% at any resolution, to the largest scale
  it offers; it opens the windows again, checks the DPI they were made for
  and photographs them, light and dark. The step's log says what scale was
  reached: on the hosted runner, whose largest mode is 1920x1080, that is
  175%. Last it switches high contrast on (`SPI_SETHIGHCONTRAST`, without
  saving it to the profile), photographs every window in it (`-hc` in the
  file names) and switches it off again. If a
  welcome is open before its check (the text service starts one by itself
  the first time it is used while the mark is not set), the log says which
  process started it. Everything it added is removed at the end. A
  window procedure that faults ends the program with 0xC000041D, which
  says nothing about where; so the checker names a file in
  `TSUBAME_SETTINGS_CRASH_NOTE` when it starts the program, the program
  writes there the exception, where it happened and the stack (with
  function names, from the PDB the build left on the runner), and the
  checker prints it after the window's `close` check. Without the
  variable the program sets nothing up (`src/win/crash.rs`), and an
  elevated program ignores it: the user's environment can be set by any
  program of the user that is not elevated, and it would make an elevated
  one write to a file of its choosing (second security review). The
  checker runs the program at medium integrity in CI, where the note
  works.

What this cannot show: what the windows look like to a person (only the
screenshots, of one display, show that); the mouse; moving through a window
with Tab and the access keys (they are only checked to be distinct); a
screen reader reading the windows aloud (the names are what Narrator would
read, nobody listened); dark mode chosen in Windows' own settings (it is
forced with `--theme`); high contrast beyond the screenshots (that the
controls are still named in it is checked, that they are easy to see is
for a person); a window moved to a monitor with
another DPI; the file dialogs and the other questions (exporting,
deleting words, clearing learning); the welcome started by the text service
itself (the mark is set before the probe runs, so that it stays out of the
typing tests; the program is started directly instead); a right click on
the real taskbar (the probe calls the item's method; that Windows 11 passes
a right click on the input indicator to it is what Mozc relies on, and is
unverified here); whether a window started from the menu or with Ctrl+F7
comes to the front (Windows' foreground rules decide; the probe only looks
for the window); a real export from Microsoft IME.

**Ran on Linux, macOS and Windows runners (unit and integration tests).** The
state machine and the thread-free client, through real in-process hosts:
every key of the table in the testing guide, a host that dies, hangs,
restarts or speaks version 1, pushed updates, secure input, and random key
sequences with all of those mixed in; the five input modes and their keys,
the three presets where they differ from Microsoft IME's, and a key table
set in a real host, read by the frontend, used, and read again after the
host restarts. That every preset parses without a problem and that the
quick lookup agrees with the table for every key, stage and modifier. Live
conversion (`crates/tsubame-frontend/tests/live.rs`): what the host
converts is shown while typing, a pause converts through a pushed display,
a display for an older revision is ignored, the three Enter modes, Space
converting what is shown and Escape going back, a chosen candidate not
replaced while the pause passes, caret moves and edits, Latin runs,
function keys, other input modes, a key of the user's own table, the list
of suggestions in a live composition (the same list and keys, Escape back
to the live text, a commit learned for the whole reading, an entry
forgotten staying gone when the host pushes, none in a Latin word or a
private field), kana input with sound marks, a host
that dies mid-composition, a host without protocol 7, the setting taking
effect from the next composition, and the setting never being asked for
while a key is pressed; for a user who never chose, live typing in an
ordinary process and none in a sandboxed one. The tests of everything else
were not changed by it: they run for a user who switched it off (the rig
writes that into the user's settings before a host starts) and pass as
before.

**Only compiled.** The ARM64 DLL. Everything about the DLL that the probe
does not reach: `TS_E_NOLAYOUT` handling (unless the probe's log shows
`no_layout` above zero; it has not), layout-change repositioning other
than the list of suggestions in the rich edit control, an
application that refuses edit sessions outright (three refusals in a row
switch to direct input; no control in the probe refuses), re-entrancy, the
poisoned state, the cursor in an application that will not have it inside
a composition.

**What could not be automated, or was not.** The taskbar: nothing on the
runner looks at it. A Japanese keyboard's keys as a real keyboard sends
them. Anything that takes more than a few minutes, such as the host's
back-off over a minute. Programs the probe cannot read text back from:
the browser step works because a page can put its text into the window's
title; a console window could be driven the same way (a child that
echoes what it reads) and was not; Store applications (the probe runs
in an AppContainer of its own, not in a real Store application). A control that refuses or delays edit sessions *by
its own choice*: the probe gets delay by holding the lock itself, which
is the framework's queue and not an application's.

**Nobody has tried, or nobody has reported on.** Real applications by hand,
one by one: Notepad, browsers,
Office, terminals, games, Electron applications, elevated windows, password
fields in real programs, UWP applications. Multiple monitors and mixed DPI.
A Japanese keyboard (the 半角/全角 key, the mode keys). The ATOK and
Kotoeri presets with a person's hands on them. Sign-in start of the host. Running
for more than a few minutes. Smart App Control, antivirus products,
applications that only load signed code. A second machine. The recovery
steps in the testing guide. Whether the widths and the Latin runs are what Microsoft IME and
Google Japanese Input do.

## Known weaknesses of the design

Stated plainly, for whoever reviews this:

* **The cursor lives in the frontend, not in the host**, in an ordinary
  composition. The host's composition is append-only there, so the
  frontend keeps what is behind the cursor to itself and re-sends the part
  in front of it after every move. A live composition uses protocol 7,
  where the host has the caret (`EDIT`), and has one owner, which also
  decides that suggestions come only with the caret at the end; the
  ordinary path was left as it was so that live conversion off changes
  nothing. The two could become one: the ordinary path on `EDIT` too.
* **Live conversion: leaving it shows kana.** A function key or a host
  that went away turns a live composition into an ordinary one, which has
  no converted text: what was converted shows as kana until Space. The same
  for Ctrl+Backspace after a live commit. Keeping the converted text would
  need `DECIDE` or a conversion state built from the display.
* **Live conversion: a choice ends the composition.** A candidate chosen
  after Space is committed when the user types on, as in every Windows
  input method; there is no way yet to correct one word and go on typing
  the same sentence with it kept in the composition (`DECIDE` exists in the
  protocol for that).
* **Live conversion: Enter with pending keys.** With `enter=shown`, a
  trailing `n` is committed as `ん` without asking the host first, so the
  host sees a commit that differs from what it displayed by that `ん` and
  treats it as a correction of the words it held back (it learns from it
  as from any commit).
* **Width rules are in the frontend, in front of the romaji table.** The
  host reads a user's table through the same rule so that symbol keys in
  it work, but the rule is fixed (a symbol no rule takes is full-width),
  and macOS will need it again. It belongs to the table or to a setting in
  the host.
* **A rule of the user's romaji table with a capital letter is never
  used.** A capital starts a Latin word in the state machine before the
  host sees the key; Google Japanese Input instead gives up its Shift
  switching for such a table. `tsubame romaji import` warns.
* **Latin runs are a guess at what people expect.** The rule (capital
  starts, two capitals then a small letter ends) is cheap to change, but
  it is not a setting and it was not compared with the other input
  methods by anyone.
* **Taking a commit back works only where the application shows its
  text.** Applications behind the compatibility layer are left out, and
  the check that the text is still there is the only thing between the
  key and replacing the wrong text; it compares exactly and gives up
  otherwise. An edit session that is granted late adds a second path
  (the queue of pending changes) that only the state machine's tests and
  reasoning cover.
* **Undo is seen through keys.** Ctrl+Z, Backspaces and Ctrl+Backspace
  right after a commit are noticed; a commit removed with the mouse or a
  menu is not, and what it taught stays.
* **A pushed update can replace the conversion between the user reading
  it and pressing Enter.** Bounded to 1.5 s after Space and to
  conversions the user has not touched, not excluded.
* **Polling for pushed updates** uses a window timer on the application's
  thread, 25 ms for 1.5 s after each Space. Cheap, but it is work on a
  thread that is not ours whenever the user converts.
* **Keys are lost when an application will not be read.** If the
  application refuses the synchronous read needed to look at a field, the
  first key there passes as direct input; if it refuses three edits in a
  row, composing stops there until the focus moves, and what was typed
  into those three is gone.
* **A dead host is noticed at the next key**, which then waits up to
  100 ms once. An idle connection is not watched.
* **Waiting for a restarted host has edges.** The keys wait for a host
  that the DLL asked for less than three seconds ago (or, after a lost
  connection, will ask for within three seconds), or that says it is
  loading; one that takes longer to appear finds the keys typed by then
  in the document as they were typed, and so does a host that keeps dying
  young, which the DLL starts again only after a pause that doubles up to
  a minute. Another program's text service may start a host meanwhile;
  this one does not know that and does not wait for it. The timer gives up after ten
  seconds; a composition still waiting then stays as typed until the next
  key. Moving the cursor, or the focus, while a composition waits settles
  it as it stands, romaji included. A key typed after Enter but
  before the kana came joins the composition instead of starting a new
  one. And whatever ended the composition in the two old failures of
  `host-death` (see "No unbounded wait") is not known, so it may happen
  again; it would now show as a failed check that names the windows that
  took the foreground.
* **The input modes were built from documents, not from watching
  Microsoft IME.** What a mode does mid-composition, that half-width
  alphanumeric is the same as off, and that commits in the katakana and
  alphanumeric modes teach nothing are tsubame's choices; the keys follow
  Microsoft's description of its key template as an AI model read it.
* **`ROMAN` is written, never read.** An application or the system that
  clears or sets `TF_CONVERSIONMODE_ROMAN` does not switch between kana and
  romaji input, and the bit is written again at the next switch of mode,
  as Google Japanese Input does; the setting decides.
* **Kana input was built from the layout's answers and other programs'
  sources, not from watching Microsoft IME.** F9 and F10 writing the keys,
  a sound mark joining the kana before it whatever the table says, the
  digit keys picking candidates and the switch being kept as a setting
  are Google's behaviour as read in its source, or tsubame's choices. On a
  layout without kana, tsubame goes by the key's position, which no
  document of either program describes, and a US keyboard cannot type ろ
  and ー. CI types through the Japanese layout with injected keys; nobody
  has typed kana on a real keyboard.
* **ImeOn and ImeOff with modifiers follow Microsoft's template as text**:
  nobody has pressed either key, with or without modifiers (CI sends the
  virtual-key codes), and what Microsoft IME does with Ctrl+ImeOn while
  typing is not documented (tsubame does nothing).
* **A changed key table is asked for once a second while typing.** The
  text service asks the host after a key is released (and when the focus
  moves), at most once a second on a connection: one short request when
  nothing changed, so a table imported while typing is used about a second
  later. That request costs a round trip to the host on the application's
  thread after some key releases, never during a key press; nothing is
  pushed.
* **The presets are other programs' tables, translated.** Google's ATOK and
  Kotoeri tables lose the lines whose command tsubame lacks (prediction,
  committing one phrase), so ATOK's ↓ and Tab do something else or
  nothing. Microsoft's own ATOK template lists only the
  mode keys; the rest of the ATOK preset is Google's idea of ATOK.
* **Elevated programs always have Microsoft IME's keys, and no live
  conversion**, since their host keeps no user data; a user of the ATOK
  preset gets other keys there, and a user who never switched live
  conversion off types differently there than everywhere else. (Live
  conversion's default, on, is not used there: a user who switched it off
  must not get it where their choice cannot be read.)
* **The mode indicator's menu has no modes and no private mode**; that the
  indicator and its menu show up on a
  real taskbar, in all the places Windows has one, is unverified (the probe
  calls the item's click method itself). Its icon is drawn at run time, which on
  a system that has drawn no Japanese yet is slow the first time (up to a
  quarter of a second on a runner).
* **No left context from the document**, except for a reconversion, which
  sends the line around the selection. Otherwise the host's left context is
  only what tsubame itself committed, and it is reset when the focus moves.
* **A reconversion asks the host inside an edit session**, so the
  application's document is locked while the host answers: under a
  millisecond normally, up to the call deadline (100 ms) for a host that
  hangs. Formatting survives where tsubame does not write, and where a
  character is written over the one it stands for in an application that
  keeps the replaced character's format (the probe's rich edit control);
  other editors are untried, and in that control a changed reconversion
  cannot be undone (one that makes the text longer only partly, leaving
  text that was never there).
* **One connection per typing thread, kept open.** The host serves 256
  connections; a session with very many programs could reach that, after
  which further threads get direct input. Idle connections should be
  dropped.
* **A hung host** costs one bounded stall (100 ms), then nothing is tried
  for a second, doubling up to a minute; conversion comes back that much
  later after the host recovers. The host has no watchdog.
* **The candidate window** can be covered by the touch keyboard (above).
* **Uninstalling leaves the DLL loaded** in running programs until they
  exit, because it pins itself.
* **Hand-written COM** shifts a maintenance burden onto this repository: a
  new interface means new declarations, and the mechanical check only covers
  what the `windows` crate also has (the one `msctf.dll` function the DLL
  looks up by name is not in it).
* **The elevated host** is started by whichever elevated program types first
  and runs from then on; it is never stopped.
* **"Runs on a fresh Windows" is checked by subtraction.** CI takes the
  Visual C++ runtime away from a machine that has everything, and lists
  what the programs import. Nothing in CI installs the package on a Windows
  that was never anything else (one tester has, once), so a dependency of
  a kind nobody thought of would again be found by a tester.
* **The install script takes a failed upgrade back to nothing**, not to
  the version that was installed before: it does not keep the old files.
* **The probe is the only witness.** It is a program written by the same
  AI model as the DLL, with two controls and one page in a browser. What
  it shows is that the DLL does what its author expected in the cases its
  author thought of. The same holds for `tsubame-settings-check` and the
  settings program.
* **The settings program talks to the host on its window's thread.** Every
  request is synchronous, with the client's limits (ten seconds a call,
  five to connect); a host that hangs freezes the window that long. If no
  host is running the program starts one and waits up to five seconds for
  it, with the window not yet shown or not answering. An import runs in
  steps of 200 words from a timer, so the window answers between steps.
* **A window found by its title, and a name anyone can take.** A second
  request for the settings or the dictionary tool looks for the open
  window by its title and brings it forward only if it is this program's,
  at no lower integrity level (before the second security review another
  program's window with the same title could be brought forward instead).
  The name that says one is open is a mutex any program of the user can
  make first, so such a program can make every request wait two seconds
  and open a window of its own, two dictionary tools possibly among them.
  Word registration opens a new window each time.
* **Dark mode uses names Windows does not document** (`DarkMode_Explorer`,
  `DarkMode_ItemsView`, `DarkMode_CFD`); a Windows that drops them shows
  light scroll bars, a light list header and light file dialogs in a dark
  window.
* **The settings windows draw their own controls.** A control drawn here
  looks right only as far as it was drawn and photographed: a state never
  photographed (a button held down, a disabled switch with the focus) is
  only as right as the code reads, and a change of Windows' own look
  (a new accent shape, new colours) is not followed by itself. The
  controls underneath are Windows' own, so what UI Automation and the
  keyboard see does not depend on the drawing.
* **Private mode ends when the host restarts**, which it does after a crash
  or at sign-in; the settings window shows the box unticked again, and
  nothing else tells the user.
* **The high-DPI screenshots depend on an undocumented call** and on the
  runner's virtual display. The hosted runner's display goes up to
  1920x1080, where Windows offers at most 175%, so the pictures are at
  175%, not 200%. When the call fails, the step says so and there are no
  pictures above 100%; the check does not fail for it.
