# Security review of 2026-12-16: the macOS input method

A review of the macOS input method while it is still in four open pull
requests, by a reviewer that wrote none of it. Nothing was changed: this
report proposes fixes and does not make them.

| Pull request | What it adds | Head reviewed |
|---|---|---|
| #103 | the engine host as a launchd agent, and its Mach service | `3eefec4` |
| #104 | the input method (Swift over a Rust core), its bundle, the Mach-O import check | `d6eff3e` |
| #105 | the candidate window | `f555ccd` |
| #107 | the end-to-end typing test | `8e0e523` |

Each pull request is based on the one before, so `8e0e523` holds all four.
File and line references are to `8e0e523`.

**An AI model did this review and wrote this report. No person has checked
it.** In particular:

- **No Mac was used.** Nothing was run on macOS. What macOS, InputMethodKit
  or launchd do is taken from Apple's documentation, from what the
  pull requests' own documents report of their CI runs, and from general
  knowledge of the platform. Every finding says which parts are
  **unverified** for that reason.
- No CI run, log or artifact of these pull requests was read.
- What was shown: the gaps in the import check's name scan (M7), by
  running the script's own functions on Linux. Everything else was found
  by reading the code.

## What was fixed where

*Added after the review, with the fixes; the review below is as it was
written.* The fixes are in pull requests #111 to #114 and #116, stacked
on #110; this copy of the review came with #117. An AI agent made them;
no person has reviewed them yet. The owner decided the four questions
under [Left for the owner](#left-for-the-owner) on 2026-12-16, and
changed the answer to question 2 the same day, once CI had settled it.
Each answer is given at the finding it settles.

| # | Fixed in | What changed | Left open |
|---|---|---|---|
| M1 | #114 | The owner chose yes for question 1. XPC checks both ends' code signatures at the Mach service. A release requires the team's signature; its Team ID is given at build time and is never in the repository. A development build requires identifiers, and the input method also requires the host's code hash. The socket handed out must come from the process XPC checked. The bundle and the agent are installed in `/Library`, owned by root. CI shows an unsigned client, two impostor hosts and a sandboxed probe refused | A development build's host checks its clients by identifier only. Whether launchd lets a program of the user replace the agent without a prompt needs a Mac ([macos-testing.md](macos-testing.md#another-program-in-tsubames-place)). Enabling the copy in `/Library` is not tested by CI: System Settings asked nothing for it on the runners, so CI allows the same bundle copied to `~/Library` instead, after which macOS ran the copy in `/Library` |
| M2 | #116 | **Accepted, with a CI guard.** Not reproduced on CI: key events a test window made itself went into its text unconverted when it gave them to its input context, put them in its own event queue or gave them to its window (`NSTextInputContext.handleEvent`, `NSApp.postEvent`, `NSWindow.sendEvent`), and did not arrive at all when it posted them to its own process as Quartz events (`CGEventPostToPid`), in App Sandbox and outside it, on both runners. For question 2 the owner first chose the Windows contract, then, after this result, the full host: on macOS, applications in App Sandbox learn and get suggestions like any other. The other known ways to make keys that reach the input method need a permission, such as Accessibility, that already lets a program read every key; and Safari, Mail, Notes and TextEdit run in App Sandbox, so the Windows contract would cost most everyday typing ([ipc-security.md](ipc-security.md#on-macos)). The test stays as a guard: `ci-typing.sh` fails if an application's own keys ever reach the input method in any of these four ways, and says that this decision rests on it | A way for an application without such a permission to give the input method keys is not known, and not proven impossible. One cannot be ruled out by a test that uses only the public APIs: code in the application that sends messages itself on the connection to the input method, which lives in the application's process. The input method could not tell such keys from a person's, since every key names the input method's own process |
| M3 | #112 | The owner chose "send nothing" for question 3. Secure input is asked for every key. While it is on, nothing is composed, no key is eaten and nothing goes to the host, as in a Windows password field. CI found that macOS itself selects an ASCII input source when secure input comes on, and does not select tsubame again | Real password fields and Terminal's secure keyboard entry: by a person ([macos-testing.md](macos-testing.md)) |
| M4 | #113 | The host's own workers are refused at the Mach service and at the socket. `tests/worker.rs` looks up the host's service and three system services under the lockdown, and all are refused | — |
| M5 | #112 | Selections, lengths and line rectangles from an application are checked before use (`ClientValues.swift`, with Swift tests). On CI, the input method before the fix was ended by such values and started again; after the fix it stays the same process and converts | — |
| M6 | #114 | The owner chose both for question 4. The package's SHA-256 goes in the run's summary, and a build provenance attestation is made every night and on demand. `install.sh` removes the quarantine mark only from a development build, and only with `--verified`. Since releases are signed and notarized (in CI since TSU-121), it removes no mark (TSU-85): it refuses a development build that has one, which CI checks, and testers fetch CI builds with the GitHub CLI | — |
| M7 | #111 | The import check also finds Foundation's URL loaders, Apple events and process starts, and refuses process starts and code loading to the input method. CI types through the host with IP networking refused | — |
| M8 | #111 | After each signing, each program's entitlements must be exactly its file's. CI requires the input method's App Sandbox container, and the kernel's answer that it is sandboxed | — |
| N1 | #113 | The Mach service checks the sender before the version | — |
| N2, N3 | #114 | Only tsubame's input method and the host's `status` command meet the client requirement | — |
| N4 | #114 | Installed in `/Library` | Whether the text input system checks who serves the input method's own name is Apple's |
| N5 | #114 | The documents say that every program gets the hardened runtime | — |
| N6 | #114 | The scripts end the input method's process by its path | — |
| N7 | #111 | The import check knows each program by its path in the bundle | — |
| The inference process | #108, #113 | In the bundle, with its own import list (#108). A memory limit (the host ends it past 1 GiB; on CI it was ended at 1024 MiB), a check from inside that its sandbox is in force, and Mach lookups probed (#113) | — |

## The answer first: can a person try it on a Mac?

**Yes, as the testing guide intends: on a Mac of your own, for typing that
is not secret, and on a Mac where you run no program you do not trust.**
Nothing found lets a web page, another user of the Mac, or another
machine read what is typed, and nothing typed leaves the machine: the
input method has no network code and its sandbox refuses the network
(checked by CI), and the host and the inference process have none.

Two findings change what "trust" means here, and should be settled before
the input method is offered to people who did not ask to test it:

1. **Any program running as you can read everything you type through
   tsubame (M1).** It can take the engine host's place, and the input
   method then sends it every key. On Windows such a program could read
   your keys anyway. On a Mac it could not: macOS asks you first
   (Input Monitoring). Until M1 is fixed, tsubame on macOS takes that
   question away.
2. **An app from the App Store might be able to read your input history
   (M2, unverified).** On Windows, tsubame does not show your history or
   learn anything in sandboxed apps. On macOS every app gets your full
   history suggestions, and if an app can type into itself (which needs a
   Mac to confirm), it can read them out.

The rest is Low: password and secure-keyboard fields (M3), the inference
process and the new Mach service (M4), a client app ending the input
method (M5), where the test package comes from (M6), the import check
(M7) and CI's checks of the sandbox (M8).

## Scope and method

**Scope**: what the four pull requests add or change, read against the
threat model: [ipc-security.md](ipc-security.md) (as changed by #103),
`docs/macos-frontend.md`, `docs/macos-testing.md`,
[SECURITY.md](../SECURITY.md), and the two earlier reviews
([round 1](security-review-2026-12-12.md),
[round 2](security-review-2026-12-12-round2.md)). Their rules hold here:
nothing typed may leave the machine; no network code in the input method,
the host or the inference process; no new third-party dependencies.

**Method**: one reviewer, one pass, no sub-agents. The reviewer read the
code in the order an attacker would reach it: who can talk to the host's
Mach service; what crosses the hand-written XPC and block interface; the
descriptor passed back; what a client application can hand the input
method through InputMethodKit; the input method's sandbox; secure input;
the files installed and the scripts that install them; the import check;
the inference process; CI. Apple's documentation was read (as Markdown,
from developer.apple.com) for `xpc_connection_get_euid`, `_get_asid`,
`_get_pid`, `xpc_connection_set_peer_code_signing_requirement`,
`NSTextInputContext.handleEvent(_:)` and
`CGEventField.eventSourceUnixProcessID`.

| Area | How | Files |
|---|---|---|
| 1. Mach service, XPC, blocks, descriptor | Line by line | `crates/tsubame-ipc/src/transport/unix/service.rs`; the macOS changes to `transport/unix.rs` and `transport/mod.rs`; the host's changes in `crates/tsubame-host/src/{lib,main,event,neural}.rs` |
| 2. The input method | Line by line | `crates/tsubame-imk/src/{ffi,core,reply}.rs`; all of `crates/tsubame-imk/swift/`. Sampled: `keys.rs`, `modes.rs`; in `tsubame-frontend`, `Machine::enter`, `key_passed` and the private policy |
| 3. Sandbox and entitlements | Line by line | `packaging/macos/*.entitlements`, `Info.plist.in`, `build-bundle.sh`, `sign-bundle.sh`. Sampled: `check-sandbox.sh`, `crates/tsubame-ipc/examples/sandbox-probe.rs` |
| 4. Installed files | Line by line | `packaging/macos/{install,uninstall,agent,ids}.sh` |
| 5. Import check | Line by line, and run on Linux | `scripts/check-macho-imports.py` |
| 6. Inference process | Sampled | `crates/tsubame-ipc/src/worker/{mod,unix}.rs` (on main), the macOS part of `crates/tsubame-ipc/tests/worker.rs` |
| 7. CI | Line by line | the `frontend` job of `.github/workflows/macos.yml`; in `packaging/macos/ci-typing.sh`, what goes into the log and the evidence |

**Severity**, as in the earlier rounds:

- **High**: reachable by a less privileged party and gives code execution,
  someone else's typing, or the network.
- **Medium**: needs particular conditions, but then gives a lot.
- **Low**: limited gain, or reachable only in unusual set-ups.

**One change to the rule, for macOS** (an assumption, written down because
the owner was not available to ask): [ipc-security.md](ipc-security.md#the-rule)
does not defend against "another process of the same user, in the same
session, at the same privilege level", because such a process "can
already read the frontend's memory, inject into the host or install a
keyboard hook". That is true of Windows. On macOS it is not: reading
keys from other programs needs the user's Input Monitoring permission,
reading another program's memory needs root or a debugger entitlement
(and is refused for programs with the hardened runtime, which
`sign-bundle.sh` gives every program of tsubame), and reading text fields
needs the Accessibility permission. So this review treats a program of
the user *without those permissions* as a less privileged party where
keys are concerned. M1 is the result.

## Findings

| # | Severity | PR | Finding | Verified |
|---|---|---|---|---|
| M1 | Medium | #103, #104 | Any program of the user can take the host's place and gets every key typed through tsubame, which macOS otherwise guards with the Input Monitoring permission | The checks: read in the code. That launchd lets it happen without a prompt: unverified |
| M2 | High if confirmed | #103, #104 | Every application, sandboxed ones included, gets the user's whole host through the input method: history suggestions and learning, which Windows refuses to sandboxed apps | Unverified: needs a Mac to show that an app's own key events reach the input method |
| M3 | Low | #104 | Secure input is read only when the input method becomes active, and makes it private, not off | Read in the code; how password fields and password prompts behave: unverified |
| M4 | Low | #103 | Nothing shows that the inference process cannot reach the new Mach service, and the host would serve it | Unverified |
| M5 | Low | #104, #105 | A client application can end the input method with the values it reports | Swift's overflow traps: read in the code; AppKit with a non-finite frame: unverified |
| M6 | Low | #104, #107 | The package testers install has no provenance, and `install.sh` removes its quarantine mark | Read |
| M7 | Low | #104 | The import check's scan misses Foundation's URL loaders, Apple events and process starts; nothing checks the host's network rule at run time | Shown on Linux |
| M8 | Low | #103, #104 | CI never checks that the bundle it types through and packages runs in App Sandbox | Read |

M1 comes first because it is certain from the code. M2 would outrank it
if a Mac confirms it.

### M1. Any program of the user can take the host's place (Medium)

- **Where**:
  - The host accepts any sender of the same effective user and audit
    session: `crates/tsubame-ipc/src/transport/unix/service.rs:433-447`
    and `:296-310`.
  - The input method accepts any service of the same user and session
    (`service.rs:693-705`), and then any socket whose `LOCAL_PEERTOKEN`
    says the same (`transport/unix.rs:937-953`).
  - The job's program is in a folder the user can write
    (`~/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host`,
    `packaging/macos/agent.sh:41-52`), and so is its property list
    (`~/Library/LaunchAgents/io.github.tattsun.tsubame.host.plist`).
  - The documents call this the same-user case and leave it
    (`docs/macos-frontend.md:206-211` and `:426-430`;
    [ipc-security.md](ipc-security.md#the-rule)).
- **Who and how**: a program that runs as the user with no permission
  granted: a downloaded tool, a build script, a package's install hook.
  Any one of these is enough:
  - `launchctl bootout gui/$UID/io.github.tattsun.tsubame.host`, then
    `launchctl bootstrap gui/$UID` a job of its own that declares the same
    name in `MachServices`. A user may do both in their own GUI domain
    without administrator rights. The input method's next lookup reaches
    the program. It is the same user in the same audit session, so it
    passes both checks, hands back a socket pair of its own, and passes
    `LOCAL_PEERTOKEN` too.
  - Edit `ProgramArguments` in tsubame's property list, or replace
    `tsubame-host` in the bundle, and wait for the next login.
  - Replace the input method in `~/Library/Input Methods` itself. The
    user's consent to enable tsubame is kept by its identifier, so the
    replacement probably inherits it (unverified).

  From then on the program gets every key typed into every application
  while tsubame is selected. Most password fields make macOS switch away
  from tsubame, so those keys never reach it; M3 covers the cases where
  they may.
- **Why it matters**: on a Mac, an unprivileged program cannot read keys
  typed into other programs until the user grants it Input Monitoring.
  Through tsubame it can, without asking. The dialog macOS shows when
  tsubame is enabled warns that "the developer of the input source will
  be able to access anything you type". The user agrees to tsubame's
  developer, not to whichever program holds its name. The pid is not the
  problem: no decision rests on a pid (see [What held](#what-held)). What
  is missing is any check of *which program* is on the other end.
- **Unverified**: that `bootout` and `bootstrap` go through with no
  prompt. macOS 13 and later show a "Background Items Added" notice when
  a launch agent's property list is added, which may or may not cover a
  job bootstrapped from elsewhere. Whether App Management protection
  covers an ad hoc bundle whose quarantine mark was removed (probably
  not).
- **Fix**, in this order:
  1. **Check the code at both ends of the Mach service.**
     `xpc_connection_set_peer_code_signing_requirement` (public since
     macOS 12, part of libSystem, so no new library and no change to the
     import check's lists) on each peer connection before
     `xpc_connection_resume` in `on_listener_event` (`service.rs:399-402`),
     and on the client's connection before it is resumed
     (`service.rs:603-606`). For a Developer ID build the requirement is
     `anchor apple generic and certificate leaf[subject.OU] = "<Team ID>"
     and identifier "<the other program's identifier>"`. For an ad hoc
     build the input method can require the host's `cdhash`, written into
     its `Info.plist` by `sign-bundle.sh`: it already signs the host first
     and the bundle last. Then have the input method require that the
     socket's `LOCAL_PEERTOKEN` names the same process as the XPC peer
     (`xpc_connection_get_pid` of the reply's connection against token
     index 5, and the pid version at index 7). Both processes are alive
     at that moment, so the pid cannot have been reused.
  2. **Install into folders the user's programs cannot change**: the
     bundle in `/Library/Input Methods` and the agent's property list in
     `/Library/LaunchAgents`, owned by root, as the installer (TSU-85)
     plans. The per-user `install.sh` cannot be protected this way, and
     `docs/macos-testing.md` should say so.
  3. **Correct the documents now**: [ipc-security.md](ipc-security.md#the-rule)
     says why same-user processes are not defended against, and that
     reason does not hold on macOS. `docs/macos-frontend.md`'s known gap
     says "a program of the same user could ask for a connection". The
     larger gap is that it can *serve* one.
- **Check**: in `service.rs`'s unit tests, a listener with a requirement
  that the test binary does not satisfy refuses it. In
  `tsubame-host/tests/launchd.rs`, a second job declaring the name with a
  program signed differently is refused by a frontend.

### M2. Every application gets the whole host through the input method (High if confirmed)

- **Where**:
  - One connection, on the ordinary endpoint, serves every client
    application: `crates/tsubame-imk/src/ffi.rs:75-98`. It asks for
    suggestions (`HostEngine::suggestion_setting()`, `:88-91`).
  - The Mach service only hands out ordinary connections
    (`Endpoint::sandboxed` drops the service, `transport/mod.rs:177`).
  - The input method handles whatever key event the client's text system
    passes it (`swift/Session.swift:52-70`).
  - The document says "On macOS no application's sandbox reaches the
    input method, which is a process of its own"
    (`docs/macos-frontend.md:196-199`).
- **Who and how**: an app from the App Store, in App Sandbox with no
  entitlement beyond its own. It builds key events
  (`NSEvent.keyEvent(with:...)`) and hands them to its own text input
  context with `NSTextInputContext.handleEvent(_:)`. That call is public;
  Apple documents it as "Tells the Cocoa text input system to handle
  mouse or key events". If InputMethodKit passes such events to tsubame as
  it passes typed keys (**unverified**), the app can, with no user action:
  - **Read the input history.** Suggestions from history are on by
    default (`suggest.history`, `crates/tsubame-ipc/src/settings.rs:224-230`)
    from the first kana. Tab enters the list, and the selected suggestion
    becomes the marked text, which the client receives in
    `setMarkedText`. One kana and a Tab at a time, the app reads what the
    user typed before in other applications.
  - **Teach the host.** Commits on an ordinary connection are learned and
    kept, so the app can shape what the user is offered everywhere.
  - **Probe the user's words and lessons** through which candidate comes
    first (round 1's O1, which on Windows was accepted for these texts
    and their order only).
- **Why it matters**: on Windows a sandboxed application gets the
  sandboxed endpoint's contract: no suggestions at all, nothing learned
  ([ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection)).
  The input method does not change who decides what is typed. On Windows
  the text service runs inside the application and the application can
  drive it, which is why that contract exists. On macOS the application
  drives the input method through its text input context instead.
- **Fix**:
  1. **A sandboxed kind of Mach-service connection.** The request names
     it (`{tsubame: 1, sandboxed: true}`), and the host serves it under the
     sandboxed endpoint's contract, marked by the service as the listener
     marks it on Windows. The host's rules in
     `crates/tsubame-host/src/sandbox.rs` then apply as they are.
  2. **Use it for what cannot be attributed to the user.** Candidates, to
     be measured on a Mac: a key whose `cgEvent` was not routed by the
     window server (`.eventTargetUnixProcessID` 0) or was made by the
     client itself (`.eventSourceUnixProcessID` equal to the client's
     process); a client that runs in App Sandbox, if the input method can
     tell from inside its own sandbox. CI's own keys come from another
     process at the HID tap (`packaging/macos/type-keys.swift:26-32`), so
     the typing test would still pass.
  3. **Correct `docs/macos-frontend.md:196-199`.**
- **Check, which also settles whether M2 is real**: `text-probe` (already
  built by `ci-typing.sh`) first gets 日本語 committed by CI's typed keys.
  Then it hands itself `n`, `i`, Tab through `handleEvent` and records its
  marked text. If 日本語 shows up there, M2 is confirmed. After the fix it
  must not.

### M3. Secure input is read once, and makes the input method private, not off (Low)

- **Where**: `swift/Session.swift:33` reads `IsSecureEventInputEnabled()`
  in `activateServer` only. `src/ffi.rs:137-141` maps it to
  `Policy::Private`. The 英数 mode is a Roman-script mode
  (`packaging/macos/Info.plist.in:147-156`).
- **Who and how**: no attacker. The user, in three cases:
  - **Secure input turned on while tsubame is active.** iTerm2 does this
    at a password prompt, and a user can do it in Terminal (Secure
    Keyboard Entry). No new activation follows, so the policy stays
    `Normal`. What is typed in Japanese mode is learned and kept in the
    history, from where it is suggested in every application (and, with
    M2, readable by an app).
  - **Secure input on at activation.** Keys still go to the host.
    `Private` keeps nothing, but the host receives every key, and
    candidates and history suggestions are drawn on screen under the
    field. On Windows a password field composes nothing and sends the
    host nothing (`Policy::Disabled`,
    [windows-frontend.md](windows-frontend.md#password-and-private-fields)).
  - **A password field that allows only Latin input sources** may leave
    tsubame active in its 英数 mode, which is declared as Roman. かな
    then switches it back to Japanese inside the field (unverified).
- **Fix**: read `IsSecureEventInputEnabled()` on every key (a cheap call)
  and treat a change like a new activation. While it is on, show no
  history suggestions and keep nothing. Whether to go as far as Windows
  (send nothing at all) is for the owner: here macOS does not tell a
  password field from Terminal's secure keyboard entry, where people do
  type Japanese.
- **Check**: in `ci-typing.sh`, `text-probe` calls
  `EnableSecureEventInput()` after tsubame is active. Typed text then
  must not appear in the host's history (`LIST_HISTORY`, through the
  command-line tool), and no history suggestion may appear.

### M4. The inference process and the new Mach service (Low)

- **Where**: the inference process confines itself with Apple's
  pure-computation profile (`crates/tsubame-ipc/src/worker/unix.rs:154-195`,
  on main). The macOS part of its test checks files only
  (`crates/tsubame-ipc/tests/worker.rs:973`). The host serves any sender
  of the same user and session (`service.rs:433-447`).
- **Why it matters**: before #103, a compromised inference process on
  macOS had its pipe and nothing else, because the profile refuses
  sockets. #103 adds a second way into the ordinary endpoint that is not
  a socket. Through it the process could list the history, the user's
  words and lessons, and change settings. It is a child of the host, so
  it has the same user and audit session, and the Mach bootstrap port
  survives `exec`. Whether the pure-computation profile refuses
  `mach-lookup` is not documented and not probed (**unverified**; likely
  refused, since the profile denies by default).
- **Fix**: a probe in `tests/worker.rs` for macOS. Inside the worker,
  `xpc_connection_create_mach_service(<the host's label>)` with a request
  must fail, and so must `bootstrap_look_up` of a few system services
  (`com.apple.nsurlsessiond`, `com.apple.dnssd.service`). M1's code
  requirement on the host side would refuse the worker anyway. Until
  then the host can refuse a peer whose pid is one of its own live
  workers: it holds their `Child`, so the pid cannot be reused.
- For the follow-up pull request; see also
  [The inference process on macOS](#the-inference-process-on-macos).

### M5. A client application can end the input method (Low)

- **Where**:
  - `swift/Session.swift:162-169`:
    `selection.location - 64` and
    `selection.location + selection.length + 64` on the range the client
    reports. Swift traps on overflow.
  - `swift/Core.swift:84`: `UInt32(start)` and `UInt32(end)` trap on a
    negative value or one above `UInt32.max`.
  - `swift/CandidateWindow.swift:103` and `:114-128`: the line rectangle
    the client reports goes into `NSPanel.setFrame` unchecked.
- **Who and how**: any application, through the answers it gives
  InputMethodKit (`selectedRange`, `length`,
  `attributes(forCharacterIndex:lineHeightRectangle:)`), when the user
  presses the reconversion key in it (or through M2's own keys). A
  selection of `{2^62, 2^62}` overflows; a negative location (an
  `NSUInteger` above `Int.max`) reaches `UInt32(_:)`. The process ends.
  Whether AppKit raises on a non-finite frame is unverified. One input
  method process serves every application, so conversion stops everywhere
  until macOS starts it again. The Rust core checks the range itself
  (`Surrounding::from_utf16`), and its panics are caught (`ffi.rs:40-58`).
- **Fix**: treat every value from the client as hostile. Refuse ranges
  outside `0...client.length()` or beyond `Int32.max`, use
  `UInt32(exactly:)` with a guard, and fall back to the mouse for a
  rectangle that is not finite or is larger than any screen.
- **Check**: a test of `CandidateWindow.place` with NaN, infinite and huge
  rectangles. `text-probe` answering a hostile selected range in CI,
  after which the input method must still convert.

### M6. The test package has no provenance (Low)

- **Where**: `packaging/macos/install.sh:38-39`; the package step of
  `.github/workflows/macos.yml:308-349`; "Get the build" in
  `docs/macos-testing.md`.
- **How**: the package is signed ad hoc, which anyone can do for any
  bundle. `codesign --verify --strict` shows only that the bundle matches
  its own signature. `install.sh` removes the quarantine mark, so
  Gatekeeper never looks. A tester who receives the folder from someone
  else (a chat message, a mirror, a "fixed build") installs that person's
  input method, which sees everything they type. Windows releases carry
  attestations (`release.yml`); this package carries none, and no
  checksum appears in the run's summary.
- **Fix**: attest `tsubame-macos.tar.gz` with the `actions/attest` action
  that `release.yml` already pins. That needs `id-token: write` and
  `attestations: write` for that job only. `docs/macos-testing.md` then
  says to run `gh attestation verify tsubame-macos.tar.gz -R
  tattsun/tsubame` before `./install.sh`. If the owner does not want a
  permanent public entry for every nightly package (release.yml makes
  attestations opt-in for that reason), write the SHA-256 into the job
  summary and have the guide compare it.

### M7. The import check misses some ways to the network (Low)

- **Where**: `scripts/check-macho-imports.py:81-125` (`NETWORK_NAMES`,
  `NETWORK_SYMBOLS`).
- **Shown on Linux**: the script's `network_names()` finds nothing in any
  of these:
  - Swift's `Data(contentsOf:)` (its mangled name);
  - `dataWithContentsOfURL:`, `stringWithContentsOfURL:` and
    `initWithContentsOfURL:encoding:error:`. Each of these fetches an
    `https:` URL through Foundation without naming `URLSession`.
  - `NSXMLParser`, `NSAppleScript`, `/usr/bin/osascript`,
    `/usr/bin/nscurl`, `NSTask`, `NSSharingService`, `openURL:`.

  The script's own test of named classes still passes. Imports of
  `_posix_spawn` and `_dlopen` are not refused either. The document's
  account of the first bundle ("imported `getaddrinfo`, `fork` and
  `posix_spawn` ... the import check refused it") was refused for
  `getaddrinfo`; the other two would have passed.
- **Why it matters little, and where it matters**: the input method runs
  in App Sandbox without the network entitlement, and CI checks that a
  program with its entitlements is refused the network (but see M8). The
  host has no sandbox. It may link only libSystem and libiconv, so it
  would need `dlopen` with a name built at run time, or a plain
  `socket(AF_INET, ...)`, which no static check can tell from the Unix
  sockets it uses. For the host this script is the only check, and it
  cannot see either.
- **Fix**:
  - Add the names above. Match Foundation's URL loaders by the URL type
    in the mangled name (`10Foundation3URLV`) and by `ContentsOfURL`,
    which leaves `contentsOfFile` alone.
  - Refuse `_fork`, `_execve`, `_posix_spawn`, `_system`, `_popen` and
    `_dlopen` imports for the input method. The host needs `posix_spawn`
    for the inference process.
  - In the typing test, run the host under a Seatbelt profile that
    refuses IP networking (`(allow default) (deny network-outbound
    (remote ip)) (deny network-inbound (local ip))`, through
    `sandbox-exec` in the CI job's property list), so that a regression
    fails visibly. CI's bundle has no inference program, so nesting two
    sandboxes is not a problem there.
  - Later: start the inference process from launchd rather than from the
    host, so that the host itself can run without the network. That is a
    design question for the inference sandbox's pull request.

### M8. CI does not check that the real bundle is sandboxed (Low)

- **Where**: `.github/workflows/macos.yml:264` prints the bundle's
  entitlements and checks nothing. `packaging/macos/check-sandbox.sh`
  signs a *probe* with `tsubame.entitlements`, not the input method.
  `ci-typing.sh` types through the real bundle without looking at its
  sandbox. The package step signs the bundle a second time (`:323`),
  also without a check.
- **How**: a change to `sign-bundle.sh` that drops `--entitlements` for
  the bundle, or passes another file, would leave the input method
  outside App Sandbox. The signature still verifies. It still reaches the host
  through the Mach service, so every check would pass, the typing test
  and the import check included. The input method's sandbox is what
  refuses it the network.
- **Fix**: after each signing, compare each program's entitlements
  (`codesign -d --entitlements - --xml`) with its file in
  `packaging/macos/`, exactly. In `ci-typing.sh`, once the input method
  runs, require its container
  (`~/Library/Containers/io.github.tattsun.inputmethod.tsubame`), which
  App Sandbox creates at the first start.

### Smaller things

- **N1. The version is checked before the sender** (`service.rs:297-303`).
  A sender of another user or session that sends another version gets
  `REFUSED_VERSION`, no `Rejected` event is recorded, and its connection
  is not cancelled. The documents say the identity is checked "before
  anything else". Check the sender first.
- **N2. The host cannot check its end of the pair again.** It takes the
  XPC sender's identity for the connection's whole life
  (`transport/unix.rs:740-751`); `LOCAL_PEERTOKEN` on its own end would
  name the host itself. The sender may pass its end to another process
  (an XPC message can carry it), a sandboxed app among them, which then
  holds an ordinary connection. Only a program of the user can do this,
  so it is M1's case, and M1's code requirement limits it to the input
  method.
- **N3. "A sandboxed app cannot reach the host" holds for apps that did
  not ask.** Apple reviews temporary-exception entitlements only in the
  App Store. A Developer ID app can give itself
  `mach-lookup.global-name` for tsubame's name and still run in App
  Sandbox, and the host would accept it. M1's fix 1 covers this.
- **N4. The input method's own InputMethodKit name**
  (`io.github.tattsun.inputmethod.tsubame_Connection`) could be
  registered first by a program of the user. Whether the text input
  system checks who serves it is Apple's to decide (unverified). Only
  installing to `/Library` (M1's fix 2) helps.
- **N5. The documents understate the signing.** `docs/macos-frontend.md:48`
  gives the host the hardened runtime "once it is signed with a Developer
  ID". `sign-bundle.sh` gives it to every program, ad hoc included. The
  code is the better of the two; correct the document.
- **N6.** `install.sh` and `uninstall.sh` run `pkill -x tsubame`, which also
  ends the command-line tool of the same name. Not a security problem.
- **N7.** The import check gives the input method's allowances to any file
  named `tsubame` (`ALLOWED_FOR` by file name,
  `check-macho-imports.py:58-68`), the command-line tool included. Key them
  by the path in the bundle (`Contents/MacOS/tsubame`).

## What held

Checked, with no finding:

- **Another user, and other sessions of the same user.** The service lives
  in the user's GUI domain, where other users' programs cannot look it
  up. A job of the same name in the system domain, which a lookup without
  `XPC_CONNECTION_MACH_SERVICE_PRIVILEGED` can fall back to, would run as
  root, and the input method refuses a service of another effective user
  (`service.rs:695-705`). An SSH login or a second graphical login of the
  same user is another audit session and is refused at both ends.
  `LimitLoadToSessionType` `Aqua` keeps the job out of SSH sessions.
- **No check rests on a process id.** The host reads the sender with
  `xpc_connection_get_euid` and `_get_asid`, which Apple documents as the
  peer's values "at the time the connection was made". They come from the
  kernel's audit trailer and are not looked up by pid. The input method
  reads `LOCAL_PEERTOKEN`, an audit token. The pid is kept for diagnostics
  and for the sandboxed endpoint's per-application budget, which these
  connections do not use. (Apple's warning on `xpc_connection_get_pid`
  about reused pids does not apply.)
- **Sandboxed applications and the socket**: refused by App Sandbox, as
  `check-sandbox.sh` shows on both runners (from the pull request's
  documents; not re-run here). The Mach name needs the exception
  entitlement (N3).
- **The hand-written blocks.** They are global blocks (`BLOCK_IS_GLOBAL`,
  `_NSConcreteGlobalBlock`): the block runtime never copies or frees
  them, so a handler XPC calls later, on any queue, is valid. One is
  leaked per served name, a bounded number. Their layout and invoke
  signature match `void (^)(xpc_object_t)`.
- **XPC object lifetimes.**
  - A reply made with `xpc_dictionary_create_reply` is released after
    sending.
  - The peer is borrowed from the message and not kept past the handler.
  - A new peer connection is resumed without a retain, as Apple's
    examples do (not re-checked on a Mac).
  - On the client, the thread that sent the request releases the
    connection only after taking it out of `asking` under the lock, so
    the cancel in `connect` (`service.rs:569-574`) never acts on a freed
    object.
- **Malformed messages.** A missing or mistyped key reads as 0 (another
  version, or no refusal). An event that is not a dictionary is ignored,
  and an error object in place of a reply means "no host".
- **The descriptor passed back.** The input method takes the descriptor
  from `xpc_dictionary_dup_fd` as its own, marks it close-on-exec, and
  trusts nothing about it until `LOCAL_PEERTOKEN` on it passes. A
  descriptor that is not a connected Unix socket fails that call and is
  refused. `SO_NOSIGPIPE` is set (`transport/unix.rs:951`), which matters
  more here than elsewhere: the input method is a Swift program, and
  Rust's start-up code, which ignores `SIGPIPE`, never runs in it. The
  host receives no descriptor; it makes the pair. std makes a socket
  pair and marks it close-on-exec in two calls on macOS, so an inference
  process started at the same moment could inherit one end. It closes
  everything above descriptor 2 first thing in `main`, before it reads
  anything.
- **The interface between Swift and Rust.** Replies are JSON with every
  control character escaped (`reply.rs:209-226`), so no NUL can cut one
  short. A reply that does not decode lets the key through. Panics are
  caught and stop the core for good (`ffi.rs:40-58`), and the release
  profile unwinds.
- **Text goes to the application it was typed in.** On activation any
  composition left is dropped (`Machine::enter`), and the undo and
  take-back state is cleared. Each commit goes to the client the call
  names. So text composed in one application cannot be committed into
  another, whichever order InputMethodKit activates and deactivates them.
- **The entitlements are as narrow as an InputMethodKit server in App
  Sandbox allows**: two temporary exceptions, each for one exact name, and
  nothing for the network, files, devices or Apple events. Every program
  gets the hardened runtime, none `get-task-allow`.
- **The agent's property list**: no environment variables, no log files
  (`StandardOutPath` and `StandardErrorPath` are not set, and the host is
  `--quiet`), the path XML-escaped, written to a new file and renamed
  into place.
- **The project's rules.** There is no network code in the input method
  (Swift or Rust) or in the host's changes. The only new crate is the
  workspace's own `tsubame-imk`, so there is no new third-party
  dependency.
- **CI.**
  - The workflow's token is `contents: read`, with no secrets; actions
    are pinned by hash; checkout keeps no credentials.
  - The print of the runner's GUI domain is cut to its header lines, so
    its environment stays out of the log.
  - The log kept is of tsubame's own processes, which write nothing of
    their own.
  - The evidence holds the bundle, screenshots of the runner and the
    test's own text. The package holds none of the CI tools (`ax`, `tis`,
    `type-keys`).
  - The restored data cache is checked against `fetch-data.sh`'s
    checksums.
  - Nothing of the owner's is in a log or an artifact.

## The inference process on macOS

**Promised** (`docs/macos-frontend.md:49`): the inference program
confines itself with the pure-computation sandbox before it reads
anything. It may compute on the model and the pipe it was given, and may
not open files, make sockets, or start or inspect processes.

**Built**, on main before these pull requests: `lockdown()` calls
`sandbox_init` with `kSBXProfilePureComputation`, lowers its priority and
turns off core dumps (`worker/unix.rs:154-195`). If the sandbox cannot be
applied, it refuses to run. The host starts it with an empty environment,
`/` as its working directory, and every other descriptor closed.

**In these pull requests**:

- `tsubame-infer.entitlements` (empty), and signing with the hardened
  runtime when the program is in the bundle;
- the model found in `Contents/Resources/models/`
  (`crates/tsubame-host/src/neural.rs`);
- the finding that the inference sandbox cannot be applied inside App
  Sandbox, which is why the host is not sandboxed.

**Missing**:

- **It is not in the bundle.** CI runs `build-bundle.sh` without
  `--infer` or `--model`, so the bundle and the testers' package have no
  inference program and no neural lane.
- **The import check has no list for it yet.** llama.cpp built with Metal
  or Accelerate would link frameworks that the check refuses to every
  program but the input method. That is a decision for the follow-up.
- **No memory limit.** Linux sets `RLIMIT_DATA` and Windows a job limit;
  macOS has neither, and `RLIMIT_DATA` is not enforced there.
- **No probe of Mach lookups (M4).**
- **No check from inside that the sandbox is in force** beyond
  `sandbox_init`'s result. The Windows worker checks its own token.

## Left for the owner

1. **Same-user programs on macOS (M1).** Should "The rule" defend against
   programs of the user that lack Input Monitoring? This review assumed
   yes. It means code requirements at both ends of the Mach service, and
   an installer that writes to `/Library`.
2. **Sandboxed applications on macOS (M2).** Should they get the Windows
   contract (no suggestions, nothing learned), or the full host, as
   Apple's own input method gives every application? First settle on a
   Mac whether an application can drive the input method by itself.
3. **Secure input (M3).** Keep composing in Terminal's secure keyboard
   entry, without history or learning, or send nothing at all, as in
   Windows password fields?
4. **Provenance of nightly packages (M6).** A permanent public
   attestation for each, or a checksum in the run's summary?

## What was not examined

- Apple's code: what InputMethodKit's own connection lets a client
  application do to the input method beyond the values tsubame reads,
  and the text input system's choice of input method. Only a Mac can
  answer most of the "unverified" marks above.
- The test code (`crates/tsubame-imk/tests/core.rs`,
  `crates/tsubame-ipc/tests/service_macos.rs`,
  `crates/tsubame-host/tests/launchd.rs`, beyond a skim), the CI tools
  `ax.swift`, `tis.swift`, `text-probe.swift`, `type-keys.swift` and
  `make-icons.swift`, and the edits to `parity.md`, `roadmap.md` and
  `suggestions.md`.
- `keys.rs` and `modes.rs` were sampled: safe Rust, with no indexing by a
  key code.
- The CI runs of these pull requests: no log or artifact was downloaded.
