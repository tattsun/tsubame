# Security review of 2026-12-12

A review of the whole repository at `ca2cb6e` (main after pull request #61,
the MSI installer), by a reviewer that wrote none of it, followed by fixes.

**An AI model did this review, the fixes and this report. No person has
checked any of them yet.** In particular, no person has:

- read the findings, their severities or the reasoning against the code;
- reviewed the fixes (pull requests #62, #63 and #64, which adds this
  report);
- tried the installer fix on a machine with other real users, or any of the
  Windows-only tests except through CI.

## The answer first: can it go on a daily-use machine?

**Yes, on a machine whose users trust each other, installed with the MSI,
once the three pull requests of this review are merged.** The review found
no way for a web page, a document, a Store app or another program to run
code, read what is typed in other programs, or reach the network through
tsubame. Nothing serious is left unfixed and unreported.

The conditions, in order of how much they matter:

1. **Use the MSI, not the development scripts, until the fix is in.**
   Before this review's installer fix, an administrator running
   `uninstall.ps1` on a machine with another, untrusted local user could
   be made to delete files that user chose (F1). The MSI never had this.
2. **Store apps can learn your dictionary words and conversion habits**
   (O1, a documented trade-off). Apps from the Store, and Start menu search,
   use tsubame with your user dictionary and what it learned, so a
   malicious app could probe them one reading at a time. If you register
   an address or phone number as a dictionary word, assume an app you
   install from the Store could find it. The owner decided to keep this,
   as with Microsoft's input method and Google Japanese Input
   (2026-12-12): since #70 such an app is told the candidates' texts and
   their order only, nothing that says which are the user's.
3. **Install only a package you can trace to this repository's CI**
   (checksum and attestation): releases are not code-signed yet.
4. **On a shared machine, another user can stop your Japanese input**
   (O4, denial of service only, detected and reported, documented;
   accepted by the owner on 2026-12-12).
5. **Crash reports**: if the engine host crashes, Windows' error report
   may contain what was being typed (O5, documented). Since #71 the MSI
   excludes tsubame's programs that hold typed text from Windows Error
   Reporting (owner's decision of 2026-12-12); the crash reports of the
   applications you type in are those applications' own.

Linux is a development platform; there the inference process is confined
only when the kernel offers Landlock or seccomp (O3).

## Scope and method

**Scope**: every file in the repository at `ca2cb6e`, in nine areas,
heaviest first: the installer's elevated code; the text service DLL; the
engine host and IPC; the inference process and its sandbox; what is stored
and shown; files that are parsed; the settings program; the supply chain and
CI (with [updater.md](updater.md) as a design); and the claim that nothing
leaves the machine. Not in scope: third-party code (see
[What was not examined](#what-was-not-examined)).

**Method**: the `security-review` skill of the AI coding tool, as the owner
asked. The skill is written for the pending changes of one branch, so it
was applied area by area, with each area's files as the scope in place of a
diff. No scratch branch was made and nothing was pushed for it. Its three
steps:

1. **Finding.** The reviewer read the installer, the IPC decoder and
   endpoint security, the sandbox set-up, the workflows and the import
   check itself. Five sub-agents, each given the skill's full text and one
   area's files, read the text service DLL, the settings program, the
   stored data and parsers, the inference process and neural lane, and the
   host's handling of requests. Where a claim could be shown, it was:
   scratch programs outside the repository against the real host on
   Linux, a simulation of the dialog-template reader, and a CI run of the
   new installer check against main's script.
2. **Filtering.** The sub-agents' candidates that were not plain facts
   went to separate agents with the skill's false-positive rules, which
   ask for a confidence from 1 to 10. Those were F2, F3, F4, F6, S1 and
   S14 below. The rest were settled without one:
   - F1 was shown on CI.
   - F5 is a number missing from a list, checked against the bindings.
   - F7 to F9 are facts about the workflows and the check, read in them.
3. **Keeping.** Candidates under 8 are not findings; they are listed under
   [Suspicions](#suspicions-not-confirmed).

**Where the skill's rules were changed, and why** (assumptions, written
down because the owner was not available to ask):

- The skill excludes denial of service and resource exhaustion. Here a
  less privileged client that stops the engine host stops typing in every
  program, so that is in scope.
- It excludes memory safety in Rust. Here `unsafe` code, data handed to
  Win32 and the C++ shim are in scope.
- It trusts environment variables. Here only when the same user sets them
  at the same or a higher integrity level.
- It excludes data stored on disk. Here, where typed text is stored is in
  scope.
- It reports High and Medium only. Here Low findings at confidence 8 or
  more are listed and fixed too.

**Severity**:

- **High**: reachable by a less privileged party and gives code execution,
  someone else's typing, or the network.
- **Medium**: needs particular conditions, but then gives a lot (files
  deleted as an administrator, typing stopped in every program, the user's
  data read).
- **Low**: limited gain, or reachable only in unusual set-ups.

## How each area was read

"Line by line" means every line of the named files, excluding test
modules. "Sampled" means the parts named, found by following calls and by
searching for risky APIs.

| Area | How | By | Files |
|---|---|---|---|
| 1. Installer, elevated code | Line by line | Reviewer | `packaging/windows/setup/src/*` (the custom actions), `installer/tsubame.wxs`, `install.ps1`, `uninstall.ps1`, `scripts/ci-installer-checks.ps1`. Sampled: `scripts/build-installer.ps1` (runs in CI only) |
| 2. Text service DLL | Line by line | Sub-agent | All of `crates/tsubame-tsf/src` except `bin/probe.rs` (sampled) and the tests in `diff.rs`; `crates/tsubame-ipc/src/inline.rs`. Sampled: the parts of `tsubame-frontend` the DLL calls |
| 3. Host and IPC | Line by line | Reviewer, sub-agent | Reviewer: `crates/tsubame-ipc/src/proto/*`, `transport/mod.rs`, `transport/windows.rs`, `tsubame-host/src/sandbox.rs`, the accept loop in `tsubame-host/src/lib.rs`. Sub-agent: all of `tsubame-host/src` except `neural.rs` (area 4) and the end of `event.rs`, and `tsubame-ipc/src/settings.rs`. Sampled: the engine functions the host passes client values to, `transport/unix.rs`. Not read: `client.rs` |
| 4. Inference process and sandbox | Line by line | Reviewer, sub-agent | Reviewer: `crates/tsubame-ipc/src/worker/*`. Sub-agent: all of `crates/tsubame-infer` (with the C++ shim), the wire, admission and model code of `tsubame-neural`, `tsubame-host/src/neural.rs`, `scripts/fetch-llama.sh`, the model fetch scripts. Sampled: the pinned llama.cpp (file loading, backend registration, a search for network and library-loading code) |
| 5. What is stored and shown | Line by line | Sub-agent | `crates/tsubame-core/src/user/*`, `crates/tsubame-ipc/src/store/*`, `tsubame-host/src/userdata.rs`; logging in the DLL, host and settings program. Shown: the DLL's windows (area 2) and the settings program (area 7) |
| 6. Parsed files | Line by line | Sub-agent | `crates/tsubame-core/src/dict/mod.rs`, `dict/special.rs`, `user/import.rs`, `user/cp932.rs`, `romaji.rs`, the learning and history formats, `tsubame-frontend/src/user_keys.rs`. Sampled: prediction and reverse-index verification |
| 7. Settings program | Mostly line by line | Sub-agent | `main.rs`, `lib.rs`, `win/{mod,crash,dialog,import,table,word,welcome}.rs`, `host.rs`, `import.rs`, `table.rs`, the manifest. Sampled: `win/dictionary.rs`, `win/settings.rs`, `win/look.rs`, `win/theme.rs`, `text.rs`, `bin/check.rs` |
| 8. Supply chain and CI | Workflows line by line | Reviewer | All seven workflows; `deny.toml`; `scripts/ci-install-rust.sh`, `fetch-llama.sh`; the release and updater designs. Not audited: the crates in `Cargo.lock` one by one |
| 9. Nothing leaves the machine | Line by line | Reviewer | `scripts/check-pe-imports.py`; the link lists in `tsubame-infer`; a search of the whole repository for networking APIs |

## Findings

All nine are fixed. The file and line references are to `ca2cb6e`.
Confidence is the filter agent's where there was one, otherwise the
reviewer's.

| # | Severity | Area | Finding | Confidence | Fixed in |
|---|---|---|---|---|---|
| F1 | Medium | 1 | An elevated `uninstall.ps1` followed junctions in other users' profiles and deleted what they pointed at | 10 (shown on CI) | #64 |
| F2 | Medium | 3 | A sandboxed app could grow the engine host's memory without bound | 8 (measured) | #62 |
| F3 | Low | 3 | One sandboxed app could take every sandboxed connection slot, and refill its time budget by reconnecting | 8 (shown on Linux) | #62 |
| F4 | Low | 5, 6 | A user dictionary with many entries under one reading was quadratic | 8 (measured) | #62 |
| F5 | Low | 2 | A field for setting an alphanumeric PIN was treated as an ordinary field | 8 | #62 |
| F6 | Low | 7 | Text from outside went into the settings program's dialog template | 8 | #62 |
| F7 | Low | 8 | A release restored windows.yml's caches, including compiled llama.cpp | 8 | #63 |
| F8 | Low | 8 | cargo-fuzz was pinned by version, not by hash | 9 | #63 |
| F9 | Low | 9 | The import check could not see networking DLLs loaded at run time, while the docs called the claim "checked" | 9 | #63 |

### F1. An elevated uninstall.ps1 deleted through other users' junctions (Medium)

- **Where**: `packaging/windows/uninstall.ps1:121-145`. For every profile
  in `ProfileList`, the script removed each `tsubame.inference.*` folder
  under `AppData\Local\Packages` with `Remove-Item -Recurse -Force`. It
  also removed the matching AppContainer registrations in every loaded
  user hive.
- **Who and how**: another local user, without administrator rights,
  creates `tsubame.inference.x\AC` in their own `Packages` folder as a
  junction to a directory they cannot write. When an administrator runs
  `uninstall.ps1`, Windows PowerShell 5.1 follows the junction inside the
  folder and deletes the target's contents as an administrator. Deleting
  chosen files as an administrator is a known step to full control of a
  machine.
- **Who is exposed**: people who installed with `install.ps1` and uninstall
  with `uninstall.ps1` (development and CI) on a machine with another user
  they do not trust. The MSI was not affected: its custom action removes
  only the running user's profiles, through Windows.
- **Shown**: the new installer check, run against main's script on CI
  (run 48857665532, the step "Uninstall"):
  `FAILED: after uninstall.ps1, the canary's files are intact (4 of 5)` and
  `FAILED: after uninstall.ps1, the junctions planted in Packages folders
  are there (1 of 4)`.
- **Fix**: the script now removes only the running user's own profiles,
  through `DeleteAppContainerProfile`, as the MSI does. Profiles that
  other users' engine hosts left behind stay, as they do with the MSI
  ([installer.md](installer.md): "Other users' left-overs are not the
  installer's"). `installer.md` already said the script should follow the
  MSI's rule; it did not say why it mattered.
- **Check**: the CI step "Uninstall" now runs
  `ci-installer-checks.ps1 -Step script-uninstall`. It plants the same
  canary the MSI's checks use (junctions in two other users' profiles and
  in the user's own), leaves a real profile behind, runs `uninstall.ps1`,
  and fails if the canary changed or the profile stayed.

### F2. A sandboxed app could grow the host's memory without bound (Medium)

- **Where**: `crates/tsubame-core/src/convert/lattice.rs:251-271`. Words
  added to a reading (number words, special words, the neural lane's
  words) are appended to a list. The list is emptied only when the
  lattice is cut back to nothing (`:291-294`). `Session::set_reading`
  (`convert/mod.rs:558-584`) keeps the prefix the old and new readings
  share. A word dropped with the rest of the reading stays in the list
  and is appended again when needed.
- **Who and how**: any AppContainer or low-integrity program, with no
  user action. It alternates two readings that share a first character,
  each followed by `Candidates` with a digit in the prefix. Both requests
  are allowed from the sandboxed endpoint. Measured through the sandboxed
  endpoint on Linux: +121 MiB in 20 s on one connection, freed only when
  the connection closed. With several connections the host runs out of
  memory and typing stops in every program.
- **Fix**: once a session holds more than 4,000 added words and most of
  them are no longer in the lattice, `set_reading` builds from the start
  with the words still in use. This is what it already did when the
  user's data changed.
- **Check**: `added_words_stay_bounded_when_readings_alternate` (core).
  Without the bound the lattice held 23,882 added words; with it, at most
  4,800.

### F3. One sandboxed app could keep every other sandboxed app out (Low)

- **Where**:
  - `crates/tsubame-host/src/lib.rs:873-893` counted a sandboxed
    connection against the limit of 32 as soon as it was accepted. The
    limit of 4 per application (`conn.rs:2313-2325`) applies only after
    the first read, because only then does Windows say which application
    it is.
  - `conn.rs:2266` and `sandbox.rs:165-170`: each connection's time budget
    started full.
- **Who and how**: one AppContainer program.
  - It opens 32 connections and says nothing. Start menu search, Settings
    and Store apps are then turned away, for as long as it keeps
    reconnecting. Shown on Linux.
  - It closes and reopens connections to get a full budget each time:
    four processor cores instead of the documented one.
- **Fix**:
  - Only connections known to belong to an application count, under the
    admission lock. At accept time only a backstop of 128 applies.
  - What a closing connection leaves of its budget is handed to the next
    connection of the same application.
  - [ipc-security.md](ipc-security.md) says what is left: the accept pace
    of 20 a second can still be used up.
- **Check**: `silent_sandboxed_connections_do_not_keep_others_out` (fails
  with the old limit) and
  `a_new_connection_of_an_application_inherits_what_the_last_left`.

### F4. A dictionary with many entries under one reading was quadratic (Low)

- **Where**: `crates/tsubame-core/src/user/mod.rs`. Adding an entry,
  rebuilding a reading's words (`refresh`, `:277`), registering an entry
  (`insert_entry`, `:398`), importing (`import_into`, `:529`) and listing
  the candidate list's prefixes (`registered_prefixes`, `:835`) each
  searched a list once per entry.
- **Who and how**: a dictionary file someone gives the user, which the user
  imports. Tens of thousands of entries under one common reading froze
  conversion in every program during the import, made each host start
  take seconds, and made that reading's candidates slower than the text
  service waits. The cap of 100,000 entries does not prevent it.
- **Fix**: hash maps and sets replace those searches. A bulk import
  replaces duplicates' comments in one pass.
- **Check**: `many_entries_under_one_reading_stay_linear`. It takes 99,999
  entries under one reading through import, re-import with new comments,
  load, add and convert, in 0.8 s in a debug build. With only part of the
  fix it took 54 s.

### F5. A PIN-setting field was treated as an ordinary field (Low)

- **Where**: `crates/tsubame-tsf/src/edit.rs:36`. The secret input scopes
  were `[IS_PASSWORD, 63, 64, 65]`, with a comment that the bindings lack
  the others. `IS_ALPHANUMERIC_PIN_SET` (66) was missing, and the bindings
  have all four.
- **Who and how**: no attacker. A user in Japanese mode types into a field
  that declares only scope 66. The keys go to the host, and the result is
  learned and kept in the input history, from where it can come back as a
  suggestion in any program.
- **Fix**: the five password and PIN scopes by name, and the decision as a
  function.
- **Check**: unit tests for every scope (Windows CI).

### F6. Outside text went into the settings program's dialog template (Low)

- **Where**: `crates/tsubame-settings/src/win/word.rs:125` put the word,
  reading and comment into a `DLGTEMPLATEEX` as the fields' titles
  (`dialog.rs:283`). To Windows, a title that starts with U+FFFF is a
  resource number. Windows then misreads the rest of the template and
  reads past the end of the buffer.
- **Who and how**: text selected in any program and sent to word
  registration (Ctrl+F7), or an imported dictionary's word. Then the
  window does not open, or the settings program crashes. The sub-agent
  also found that an attacker could add controls to the window. No path
  to code execution was found.
- **Fix**: the fields are filled once the window exists. The template
  builder writes an empty title for text it cannot hold (starting with
  U+FFFF, or containing NUL), for every dialog.
- **Check**: `text_that_a_template_cannot_hold_is_left_out` reads a built
  template the way Windows documents it (Windows CI).

### F7. A release restored windows.yml's caches (Low)

- **Where**:
  - `release.yml` runs `windows.yml` and builds the installer from the
    package that run tested.
  - That run restored the caches (`windows.yml:160`, `:170`, `:188`,
    `:822`), among them the compiled llama.cpp libraries. Nothing checks
    those again.
  - A tag's run reads cache entries that any run on `main` wrote.
- **Who and how**: code that a compromised dependency or tool ran in any
  job on `main` could put objects into the released inference program.
  The owner had decided on 2026-12-12 that releases build without caches;
  the switch did not exist.
- **Fix**: `windows.yml` takes `without-caches`, which skips each of its
  four cache steps, and `release.yml` sets it.
- **Check**: `scripts/check-workflows.py`, run by the Linux job. It fails
  if a cache step of `windows.yml` ignores the switch, or if `release.yml`
  does not set it. On `main` it found five problems: the four cache steps
  and `release.yml`.

### F8. cargo-fuzz was pinned by version only (Low)

- **Where**: `fuzz.yml:110`, `cargo install cargo-fuzz --version`.
- **Who and how**: a changed crate on the registry under the same version
  would run in the fuzzing job. The registry does not allow that, so this
  is a gap in the rule "every tool pinned by hash", not a known way in.
- **Fix**: the crate is downloaded and checked against the SHA-256 that the
  crates.io index records, then built with its own lock file. This is
  what `release.yml` already does for cargo-cyclonedx.
- **Check**: the job fails if the hash differs.

### F9. The import check was weaker than the documented claim (Low)

- **Where**: `scripts/check-pe-imports.py` read import tables only.
  [updater.md](updater.md) called "no other program makes a network
  connection" *checked, not promised*.
- **Who and how**: a dependency or a change that loads `ws2_32.dll` by name
  at run time, or creates Windows' HTTP COM objects through ole32 (which
  is allowed), passes the check.
- **Fix**: the check also fails a file that contains in its bytes:
  - the name of a networking DLL, of Windows' HTTP objects or of the
    Windows Runtime's network namespaces, in ASCII or UTF-16 and in any
    case;
  - the class id of WinHTTP's or BITS's COM object, which
    `CoCreateInstance` takes instead of a name.

  The docs now call it a tripwire and say what it cannot see: a name put
  together at run time, a class not on its list, a path to a share on
  another machine.
- **Check**: `check-pe-imports.py --self-test`, run by the Linux job; the
  scan itself runs on the package in the Windows job.

### Checks added beyond the findings

`scripts/check-workflows.py` (Linux job) holds the workflow rules this
review found kept everywhere and wants kept:

- every action pinned by commit;
- no checkout keeps credentials;
- every workflow has a top-level `permissions`;
- no run script interpolates `${{ }}` except matrix values;
- releases skip the caches.

Each rule has an example in `--self-test`.

## Left for the owner

Each of these needs a decision: a change users notice, a cost, or a
recorded decision. Recommendations are the reviewer's. The owner decided
O1, O4 and O5 on 2026-12-12 (*Decided* under each); O3 and O6 were taken
up by the second review (its R3 and R5), O2 by TSU-64.

| # | Severity | What | Recommendation |
|---|---|---|---|
| O1 | Medium | Sandboxed apps convert with the user dictionary and what was learned, so they can read both by probing readings | Convert without them in sandboxed programs |
| O2 | Medium, once signing is on | The release job that will sign also builds code | Sign in a job of its own |
| O3 | Low | Linux runs the inference process unconfined when the kernel lacks Landlock and seccomp | Refuse, with a flag for development |
| O4 | Low | Squatting the pipe name stops Japanese input | Accept for now; a per-user secret in the name later |
| O5 | Low | Crash reports of the host may hold typed text | Decide whether to exclude the host from error reporting |
| O6 | Low | No memory limit on the inference process | Add a job memory limit, sized on CI |

**O1. Sandboxed apps can read the user's dictionary and learned
choices.**

- How:
  - `crates/tsubame-host/src/conn.rs:873-886` gives every session the
    user's data. Sandboxed connections only cannot teach.
  - A Store app sends `SetReading` and `Candidates` for readings such as
    じゅうしょ or でんわ, and gets the user's registered words. Shown by
    the sub-agent on Linux: `ListEntries` was refused, but the candidates
    for じゅうしょ began with the address registered under it.
  - Replies carry each candidate's cost and whether a segment is known,
    so walking the public dictionary's readings also shows learned
    choices.
- [ipc-security.md](ipc-security.md) presents this as a trade-off:
  sandboxed programs convert like the rest.
- Recommendation: in sandboxed programs, convert with the system
  dictionary only. A per-package opt-in can come later if people miss
  their words in Start menu search.
  - Cost: registered words and learned choices disappear there, a change
    users notice, which is why it is left to the owner.
  - A smaller step that changes nothing visible: leave costs and the
    known flags out of sandboxed replies. This slows the walk but does not
    close it.
- **Decided** (2026-12-12): the smaller step. Sandboxed programs keep
  converting with the user dictionary and what was learned, as with
  Microsoft's input method and Google Japanese Input. Since #70 every
  reply to a sandboxed connection tells the candidates' texts and their
  order and nothing else: each cost is the candidate's place in the list,
  a candidate's words are one word marked known, and there are no
  suggestions; phrases and reconversion carried texts only already. An
  app can still probe readings for the user's words, and learned choices
  by the order of the candidates, as with those input methods: the
  owner's decision. Tested through a real host: a registered word and a
  learned choice differ from a system word in their texts and places
  only. [ipc-security.md](ipc-security.md#sandboxed-processes).

**O2. The release job that will sign also builds.**

- `release.yml` gives the release job `id-token: write`. In that job, before
  the signing steps, it runs `cargo build -p tsubame-setup` (build scripts
  of dependencies), and later builds cargo-cyclonedx from source.
- Any code that runs in that job can ask GitHub for the job's OIDC token.
  Once `environment: release` is set, Azure trusts that token to sign as
  the publisher. Code that runs after `azure/login` can also use the
  login.
- So one compromised build dependency could sign anything under the
  owner's name. The environment's required reviewer approves the job, not
  what runs in it.
- Recommendation, before signing is switched on:
  - build everything in jobs without `id-token`;
  - sign in a job that only downloads the built files, signs them and
    uploads them;
  - build the installer after signing, in a job without the token.
- This changes how the decided design is laid out in jobs, not the
  decision.

**O3. Linux: an unconfined inference process.**

- `crates/tsubame-ipc/src/worker/unix.rs` accepts a lockdown with no
  restrictions when the kernel has neither Landlock nor seccomp, and the
  host uses the process anyway.
- Text before the cursor, which a web page can choose, then reaches
  llama.cpp's tokenizer in a process with the user's rights.
- Recommendation: the host refuses such a process (the neural lane is off
  and says why), with a development flag to allow it.

**O4. Pipe-name squatting.**

- Anyone can create the pipe name of another user's host before that host
  starts. A same-user process at medium integrity can do it for the
  elevated host's name.
- The host and the text service detect it and refuse to talk (no typing
  leaks), but Japanese input then does not work.
- Documented in [ipc-security.md](ipc-security.md#name-squatting).
- Recommendation: accept it for now. Against other users, a random part in
  the pipe name kept in the user's own profile would stop it.
- **Decided** (2026-12-12): accepted as it is.

**O5. Crash reports.**

- The host does not opt out of Windows Error Reporting. A crash report of
  the host could hold reading fragments, and Windows may send it to
  Microsoft, depending on the machine's diagnostic data settings.
- Documented as a known limit; whether such reports leave the machine
  without the user's consent was not confirmed.
- Recommendation: decide whether "nothing leaves the machine" includes
  crash reports. If it does, the installer excludes the host from error
  reporting (`WerAddExcludedApplication`), at the cost of Windows'
  reports of host crashes.
- **Decided** (2026-12-12): it does. Since #71 the MSI excludes, for all
  users, the programs that hold what is typed or the user's words: the
  engine host, the inference process, the settings program and the
  command-line tool. They are the values `WerAddExcludedApplication`
  writes, in Windows Installer's own tables, so uninstalling removes
  exactly them; CI compares them with what that function writes. The
  crash reports of the applications the text service is loaded into are
  those applications' own, and no input method can exclude them
  ([user-data.md](user-data.md#crash-reports)). S6, whether Windows sends
  such a report, was still not run.

**O6. No memory limit on the inference process.**

- The inference process's job object (`worker/windows.rs:306-309`) limits
  the number of processes, not memory.
- A compromised inference process could exhaust the machine's memory.
  Getting that far needs a memory-safety bug in llama.cpp first.
- Recommendation: `JOB_OBJECT_LIMIT_PROCESS_MEMORY` at the model's working
  set plus a margin, measured on CI.

## The updater: what to change before it is built

[updater.md](updater.md) is a design, and its decisions of 2026-12-12 stand.
These are about how to build it. The updater will be the one program that
runs as the system account and reads what comes from the network, so most
of them are about files and values that users can touch.

1. **The download directory.**
   - Standard users can create folders under `%ProgramData%`. A user who
     creates `%ProgramData%\tsubame` or `...\updates` first, with an
     open access list or as a junction, could swap the installer after
     its hash is checked and before `msiexec` opens it.
   - The installer should create the directory with a protected access
     list (system and administrators).
   - The updater should refuse a directory, or any parent below
     `%ProgramData%`, that is a reparse point or owned by anyone else.
   - It should also open the installer without write sharing from the
     hash check until `msiexec` has it.
   - The same applies to the MSI log written there.
2. **The settings key users may write.**
   - A registry access list cannot limit a key to two values.
   - Give users only `KEY_QUERY_VALUE | KEY_SET_VALUE` on
     `HKLM\SOFTWARE\tsubame\Update` (no subkeys, no links, no access-list
     changes).
   - The updater reads only `Automatic` and `AskedAt` from it, as DWORD or
     QWORD of the expected size, and treats anything else as "not
     answered".
   - Never keep a path, URL or the sequence number there: the remembered
     sequence number belongs in a key only the system account can write.
3. **Verify, then parse.**
   - Check the `SSHSIG` signature over the manifest's exact bytes before
     parsing the JSON.
   - Cap the manifest and signature at a few kilobytes and the installer
     at the size the manifest names, before reading them.
4. **Redirects.** Switch WinHTTP's automatic redirects off and follow them
   by hand, checking scheme (`https` only) and host at every hop. The
   design already restricts hosts; this makes HTTP downgrades impossible
   too.
5. **Check now.**
   - The scheduled task should take no argument a user can set. Users get
     the right to start it, nothing else.
   - The settings program asks it to run and waits; nothing the user
     controls reaches the system account.
6. **Least privilege inside the updater** (optional): the download and
   checks could run under a restricted token or a service account, with
   only the final `msiexec` as the system account. This does not change
   decision 6 (a scheduled task as the system account); it narrows what a
   parser bug would give.
7. **The import check's exception.** Since #63, `check-pe-imports.py` also
   scans bytes. The updater's exception is by file name and covers both
   the import and the scan; nothing else may name a networking DLL.

## Suspicions (not confirmed)

Below confidence 8, or not shown. Each with what would settle it.

| # | Area | Suspicion | Conf. | To settle it |
|---|---|---|---|---|
| S1 | 5 | "Clear learning" and "Clear history" leave set-aside copies (`*.damaged`, `*.before-repair`) of damaged files, which hold typed text | 7 | Decide whether clearing should delete them. Fixing is easy (delete the set-asides on clear); it was left out because it is below the bar and changes what the user can recover |
| S2 | 2 | The password decision is made at focus change only. A program that switches a focused field to a password scope, or disables the keyboard on it, without a focus change keeps "normal" | 5 | A probe window that does each of these, then types |
| S3 | 2 | Window procedures trust the pointer in `GWLP_USERDATA`. A process on the same desktop that may set it could make tsubame's code call through it | 5 | Whether a low-integrity process can call `SetWindowLongPtrW` on an AppContainer program's window; if so, keep the pointer in a per-thread map |
| S4 | 7 | `TSUBAME_SETTINGS_CRASH_NOTE` in `HKCU\Environment` makes an elevated settings program append to a chosen path, if something makes it fault | 5 | A way to make it fault; or ignore the variable when elevated |
| S5 | 7 | Single-instance check: a low-integrity process could pre-create the mutex and a window with the same title, which the real program then brings to the front | 5 | Whether a low-integrity process can create that mutex; check the window's process |
| S6 | 5 | Windows Error Reporting uploads of host crash reports (O5) | 5 | Crash the host on a default Windows 11 and look at the report queue |
| S7 | 3 | Code on the live and neural threads runs outside `catch_unwind`; a panic there stops live display or the neural lane for every connection (ordinary connections only) | 4 | Fuzz edit sequences against `tick` and `pieces` |
| S8 | 2 | The mode-button menu keeps a reference to the button across `TrackPopupMenuEx`; deactivating the service during it could free the button | 4 | Page heap while switching input methods with the menu open |
| S9 | 2 | The elevated host inherits the elevated program's environment, part of which comes from `HKCU\Environment` | 4 | Whether anything in the host reads the environment; else pass a minimal one |
| S10 | 4 | The CPU check of the inference process may run after static initialisers compiled for AVX2 | 4 | Run the package on a processor without AVX2 |
| S11 | 3 | Ordinary-endpoint slots are counted before identification, so a restricted-token process could hold them 2 s each | 3 | Whether such a process can open the ordinary pipe at all |
| S12 | 5 | A failed integrity relabel of an existing data directory is ignored | 3 | A case where relabelling a directory the user owns fails |
| S13 | 2 | The tools that ship in the MSI (`tools\`) include the probe, which writes temp files with fixed names; an elevated run takes `%TEMP%` from the user's environment | 3 | Process Monitor during an elevated probe run; or ship the probe separately |
| S14 | 4 | C++ exceptions can cross the shim's `extern "C"` boundary; nothing found that throws on attacker input, and the effect would be the sandboxed process ending | 2 | Wrap each entry point in `try`/`catch` (hardening) |
| S15 | 4 | The model file can change between its hash check and its use (needs an administrator) | 2 | Open it without write sharing; load from the hashed bytes |

## Refuted during the review

- **llama.cpp closing the shim's file twice**: the pinned loader wraps the
  `FILE*` without owning it.
- **Network code or dynamic backend loading in the pinned llama.cpp**:
  `GGML_BACKEND_DL` is off, the CPU backend is registered statically, and
  nothing that opens a socket is linked.
- **Untrusted text in workflow scripts**: none. Pull-request runs have
  read-only tokens and no secrets, and the release workflow never runs
  for a pull request.
- **The probe loading a DLL by path**: only the same user can run it with
  arguments; no boundary is crossed.
- **Panics on the sandboxed request path**: requests are handled inside
  `catch_unwind`, client indices are checked, and shared locks ignore
  poisoning.
- **Paths from clients**: no request names a file; imports and exports
  happen in the settings program or the command-line tool.

## What was not examined

- **Third-party code**: the crates in `Cargo.lock`. Only `cargo deny`'s
  advisories and licences, and the pins, were checked. llama.cpp and ggml
  beyond file loading, backend registration and a search for network
  code. The model file (pinned by hash).
- **Running it on Windows**, other than CI's jobs: no Process Monitor,
  page heap or Application Verifier runs, and no attack attempted from a
  real AppContainer or low-integrity process. The sandbox findings were
  shown on Linux.
- **Fuzzing** beyond the existing CI targets, which ran on these pull
  requests.
- **Parts sampled, not read**: the macOS and Linux transports (their
  sandboxes were read, in area 4); the command-line tool
  (`crates/tsubame-cli`), except where the host's data flows through it;
  the evaluation and measurement scripts; test code.
- **The release path with signing on**: signing is off, so the signing
  steps were read, not run.
- **Outside the threat model**: administrators, physical access, backups,
  and malware already running as the user at the same integrity (see
  [ipc-security.md](ipc-security.md)).

## Protocol and dependencies

- The protocol is unchanged (version 8). No fix needed a new message or
  field.
- No new dependency. Every action stays pinned by commit, and `cargo deny`
  passes on every pull request of this review.
