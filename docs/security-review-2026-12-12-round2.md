# Security review of 2026-12-12, round 2

A second, independent review of the whole repository at `b12451d` (main
after pull request #64, the end of [round 1](security-review-2026-12-12.md)),
followed by fixes. Round 1's conclusions were not taken as given: its
"nothing found" claims were derived again, and its fixes were reviewed as
new code.

**An AI model did this review, the fixes and this report. No person has
checked any of them yet.** In particular, no person has:

- read the findings, their severities or the reasoning against the code;
- reviewed the fixes (pull requests #65, #66 and #67, which adds this
  report);
- run any of the Windows-only checks except through CI.

## The answer first: can it go on a daily-use machine?

**The same answer as round 1, with one more condition until #65 is in a
build: yes, on a machine whose users trust each other, installed with the
MSI.** Round 2 found one way across a boundary that round 1 said held (R1
below): while the neural lane runs (the default when the model is
installed, as the MSI does), a program running as the user at ordinary
integrity could read and change the memory of the inference process that
an *elevated* program's host started, and so read what is typed into
elevated programs. That needs malicious code already running as the user,
which can read everything else the user types anyway; what it gains is the
administrator's side of UAC. It does not make the published test builds
unsafe to keep using on a machine where no untrusted program runs. It is
fixed in #65.

Nothing found lets a web page, a document, a Store app, a low-integrity
process or another user run code, read what is typed, or reach the
network through tsubame.

Round 1's conditions stand, in its order (MSI rather than the development
scripts; Store apps can learn dictionary words, O1; only packages traceable
to CI; another user can stop Japanese input, O4; crash reports, O5). The
owner decided O1, O4 and O5 on 2026-12-12: O1 and O4 stay as they are
(since #70 sandboxed replies tell texts and their order only), and since
#71 the MSI keeps tsubame's programs out of Windows' crash reports
([Left for the owner](#left-for-the-owner)). New:

- **Until a build with #65: R1 above.** If you type secrets into elevated
  programs on a machine where programs you do not trust run as you, wait
  for that build.
- **Do not run the test tools in `tools\` elevated** on a daily-use
  machine (R12, fixed in #67). Since #71 the MSI does not install the
  test probes (N1); they stay in the CI package.

## Scope and method

**Scope**: every file in the repository at `b12451d`, in the areas round 1
used, the scripts under `packaging/` and `scripts/` and all seven workflows
included, and whether the documents' claims match the code. Not in scope:
third-party code (see [What was not examined](#what-was-not-examined)); the
updater (TSU-65, not built); O2 (TSU-64), where only what is new is
reported (N6).

**Method**: the `security-review` skill of the AI coding tool, with round
1's project-specific changes to its rules, unchanged: denial of service by
a less privileged party, memory safety at `unsafe` and C++ boundaries,
environment variables an elevated process inherits from the user
(`HKCU\Environment`), and where typed text is stored are in scope; Low
findings at confidence 8 or more are fixed too. The severities are round
1's:

- **High**: reachable by a less privileged party and gives code execution,
  someone else's typing, or the network.
- **Medium**: needs particular conditions, but then gives a lot.
- **Low**: limited gain, or reachable only in unusual set-ups.

Seven sub-agents, each given the skill's full text, a brief with the
product's promises and attackers, and one area, read the code line by line
without reading round 1's report. The reviewer read the inference sandbox,
the worker's Windows set-up, the host's sandboxed endpoint and the
workflows itself, checked every candidate against the code, and showed
what could be shown:

- on CI (Windows), with new tests that ran before the fixes, so that their
  failure is the evidence;
- on Linux, with probes of the inference process's lockdown and with the
  host and engine (memory and time measured on the development machine);
- with self-tests of the two CI checkers that the previous versions fail.

Candidates under confidence 8 that could not be shown are
[suspicions](#suspicions-not-confirmed).

## How each area was read

| Area | How | Files |
|---|---|---|
| 1. Installer, elevated code | Line by line | `packaging/windows/setup/src/*`, `installer/tsubame.wxs`, `install.ps1`, `uninstall.ps1`, `diagnose.ps1`, `check-load.ps1`, `fetch-model.ps1`, `scripts/build-installer.ps1`, `scripts/ci-installer-checks.ps1`, `scripts/msix-experiment.ps1` |
| 2. Text service DLL | Line by line | `crates/tsubame-tsf/src/*`; `bin/probe.rs` for what it runs elevated (sampled otherwise) |
| 3. Host and IPC | Line by line | `crates/tsubame-host/src/*` (with `sandbox.rs`, `conn.rs`, `settings.rs`), `crates/tsubame-ipc/src/{proto,transport,store,settings}` |
| 4. Inference process and sandbox | Line by line | `crates/tsubame-ipc/src/worker/*`, `crates/tsubame-infer` (the C++ shim included), `tsubame-host/src/neural.rs`, the wire and model code of `tsubame-neural`. Sampled: the pinned llama.cpp's model loading and tokenizer |
| 5. What is stored | Line by line | `crates/tsubame-core/src/user/*`, `crates/tsubame-ipc/src/store/*`, `tsubame-host/src/userdata.rs` |
| 6. Parsed files | Line by line | `user/import.rs`, `user/cp932.rs`, `user/dictionary.rs`, the learning and history formats, `romaji.rs`, the key tables |
| 7. Settings program | Line by line, sampled where marked | `crates/tsubame-settings/src/win/{mod,crash,dialog,word,import,welcome}.rs`, `host.rs`. Sampled: `win/dictionary.rs`, `win/settings.rs`. The dialog-template builder was checked against a parser written from Microsoft's documentation, on 20,000 random templates |
| 8. Supply chain and CI | Line by line | All seven workflows, `scripts/check-workflows.py`, `scripts/check-pe-imports.py`, `fetch-*.sh`, `ci-install-rust.sh`, `release-sbom.py`, `deny.toml`, `Cargo.lock` (third-party crates by name and source) |
| 9. Nothing leaves the machine | Line by line | `check-pe-imports.py` against what Windows offers for networking; a search of the repository for networking and library-loading APIs |

## Findings

All are fixed except where marked. The file and line references are to
`b12451d`.

| # | Severity | Area | Finding | Confidence | Fixed in |
|---|---|---|---|---|---|
| R1 | Medium | 4 | A medium-integrity process could open the elevated host's inference process with all rights | 10 (shown on CI) | #65 |
| R2 | Medium | 8 | The MSIX experiment would run a fork's pull-request package elevated, in a job that can write caches | 7 | #66 |
| R3 | Low | 4 | The host used an inference process that could not lock itself down (round 1's O3) | 9 (shown on Linux) | #65 |
| R4 | Low | 4 | The Linux filter let the inference process change files' modes, times and attributes, and other processes' limits and priority | 9 (shown on Linux) | #65 |
| R5 | Low | 4 | No memory limit on the inference process (round 1's O6) | 8 | #65 |
| R6 | Low | 5, 6 | A crafted user dictionary could make the host's index grow by gigabytes, or adding to it quadratic; round 1's F4 fix covered one path | 8 (measured) | #65; imports going on past the limits, #69 |
| R7 | Low | 5 | A host killed while writing left a whole copy of the history or learning data that nothing deleted | 8 | #65 |
| R8 | Low | 5 | Clearing learning or the history left the set-aside copies of damaged files (round 1's S1) | 9 | #65 |
| R9 | Low | 3 | A sandboxed app could tell whether the user had private mode on | 9 (test) | #65 |
| R10 | Low | 2 | Three text-service paths ignored secure mode and closed fields, and a field that closed without a focus change kept its decision (round 1's S2) | 8 | #65 |
| R11 | Low | 7 | An elevated settings program honoured a variable from the user's environment that names a file to write (round 1's S4) | 8 | #65 |
| R12 | Low | 2 | An elevated probe started `msedge.exe` from a path in the user's environment (round 1's S13) | 8 | #67 |
| R13 | Low | 8, 9 | The workflow and import checks missed many forms of what they check | 9 (self-tests) | #66 |
| R14 | Low | 8 | The publisher's name would be printed in every release step's log | 9 | #66 |
| R15 | Low | 7 | Another program could hold the settings program's single-window name and show a window of its title; asking for the settings then brought that window forward and opened none (round 1's S5) | 9 (CI scenario) | #68 |

### R1. A medium-integrity process could open the elevated host's inference process (Medium)

- **Where**: `crates/tsubame-ipc/src/worker/windows.rs`, the
  `CreateProcessW` call, which passed no security attributes.
- **What**: the inference process's process and thread objects took the
  default security of the creating token, which grants the user full
  access. An elevated host's worker is a process of the same user, so any
  program of the user at medium integrity could open it for reading and
  writing its memory, duplicating its handles and changing its access
  list; and its threads for setting their registers. The worker is given
  the readings and the text before the cursor of every composition in
  elevated programs while the neural lane is on.
- **Shown**: the new test `a_less_trusted_process_cannot_open_the_worker`
  (`crates/tsubame-ipc/tests/worker.rs`), pushed before the fix: CI run
  48889115333, job "build + tests (windows-latest)": from medium integrity
  every right on the elevated test's worker was granted. A low-integrity
  process was refused on an ordinary host's worker already (same run), so
  no less privileged party than a medium program gained anything.
- **Fix**: the process and threads are created with
  `D:P(A;;GA;;;SY)(A;;RC;;;OW)` (SYSTEM only; the owner keeps reading the
  access list, not changing it), and the worker's token gets that as its
  default access list before it runs, for whatever it creates. The test
  passed after the fix (run 48890181216), and the Windows neural job, which
  runs the inference process for real, stayed green.

### R2. The MSIX experiment would run a fork's package elevated (Medium)

- **Where**: `.github/workflows/msix-experiment.yml:54-58`.
- **What**: started by hand, it took "the newest successful run of
  `windows.yml` on main" with `gh run list --branch main`, which matches the
  run's head branch *name*. A pull request from a fork whose branch is
  named `main` has that name. The experiment then runs that run's package
  elevated, in a job that later uploads artifacts and so holds the runtime
  token that can write cache entries in the scope the experiment runs in
  (`main`, when it is started from there). The Windows and CI workflows
  restore compiled llama.cpp from such caches into the packages testers
  install. Releases restore no cache and were not affected.
- **Conditions**: a writer starts the experiment while such a run is the
  newest; whether runs of first-time contributors from forks need approval
  could not be read (the setting needs an administrator's token).
- **Fix**: it looks among pushes only, and of whichever run it takes it
  checks that it is of `windows.yml`, successful, and built from this
  repository (`head_repository`). `check-workflows.py` now refuses a
  download of another run's artifact without such a check.

### R3. An inference process that could not lock itself down was used (Low)

- Round 1's O3, which the owner left to this review: Linux's lockdown
  returned success without Landlock or seccomp, and the host only reported
  what the process said. Shown on Linux with the lockdown's parts switched
  off one at a time: without both, the process could open files and
  connect sockets.
- **Fix** (`worker/mod.rs`, `process.rs`, `tsubame-host/src/neural.rs`):
  the process refuses to serve unless files, sockets and process creation
  are all refused (on every platform), and the host refuses a process that
  says otherwise (the lane is off, "no sandbox"). A development flag,
  `--allow-unconfined-inference`, allows it and says so on stderr even with
  `--quiet`. Tests: a stand-in that claims less is refused by the host.

### R4. Gaps in the Linux filter (Low)

- `worker/unix.rs` refused `chmod`, `fchmodat` and others, but not
  `fchmodat2`, `utimensat`, the extended-attribute calls by name, `fchmod`,
  `fchown`, the new mount API, `pidfd_getfd`, `process_madvise`, `kcmp`; and
  `prlimit64`, `setpriority` and `sched_set*` worked on other processes, so
  a compromised inference process could limit the host's open files.
  Landlock does not cover modes, times or attributes. Shown on Linux.
- **Fix**: all denied, and the per-process calls allowed for the process
  itself only. Tests: one probe each, which the filter must refuse, and
  which succeed without it.

### R5. No memory limit on the inference process (Low)

- Round 1's O6. **Fix**: 1 GiB, a job memory limit on Windows that the
  process checks before it reads anything, and `RLIMIT_DATA` on Linux,
  which does not count the read-only mapping of the model. Measured on
  Linux: about 37 MB of private memory and 120 MB resident with the model,
  so the limit leaves a wide margin. Tests: an allocation beyond it fails.

### R6. A crafted user dictionary could exhaust the host (Low)

- **Where**: `crates/tsubame-core/src/user/mod.rs` (`insert_entry`) and
  `user/index.rs`.
- **What**: within the 100,000-entry limit, long distinct readings cost
  about 48 KB of index each (one node per character): 20,000 such entries
  (a 6 MB file) took 920 MiB, at every start of the host. And round 1's F4
  fix made importing linear only through the command-line bench loader:
  the settings program and `ADD_ENTRY` add one entry at a time, which was
  still quadratic under one reading (16,000 entries: 43 s). A dictionary
  file is something a user may be given.
- **Fix**: at most 1,024 words under one reading and 1,000,000 characters
  of readings over the dictionary; an entry beyond them is refused as a
  full dictionary is. The worst case is then about 0.5 GB (at about 480
  bytes a character of reading), what 100,000 ordinary verbs already take,
  instead of about 4.6 GB at every start. Test:
  `many_words_under_one_reading_and_long_readings_have_limits`.
- **What a user sees** (the numbers are the owner's, below): the host
  refuses a word beyond either limit as it refuses one beyond 100,000
  words, with the same error. Until #69, both imports a user runs (the
  dictionary tool, and `tsubame userdict import`) stopped at the first
  such refusal and said that the dictionary was full (100,000 words), so
  a file with more than 1,024 words under one reading, an emoticon
  collection under かお say, added what came before the 1,025th of them
  and nothing after it, under any reading: a regression of this fix.
  Since #69 they count such a word and go on with the next, as the
  benchmarks' loader already did, and say at the end how many words were
  left out at the dictionary's limits, naming the limits; registering one
  word under a full reading names them too. Tests: an import of 1,030
  words under かお followed by words under other readings adds 1,024 of
  them and all the others, through a running host
  (`edits_the_user_dictionary_and_the_learning_of_a_running_host`; it
  stopped at 1,024 before), through the dictionary tool's import
  (`an_import_goes_on_past_words_over_the_limits`) and in the core.

### R7. Copies left by a killed write (Low)

- `crates/tsubame-ipc/src/store/mod.rs` writes `.<name>.<pid>.tmp` and
  renames it; a host killed in between leaves a whole copy of
  `input-history.tsv` or `learning.tsv` that nothing deleted, so what was
  typed outlived "clear history".
- **Fix**: such copies, once a minute old (two hosts of one user may share
  the directory), are deleted when the store opens and after each write.
  Test: `copies_left_by_a_killed_write_are_deleted`.

### R8. Clearing left the set-aside copies (Low)

- Round 1's S1, confirmed. **Fix**: clearing learning deletes
  `learning.tsv.damaged` and `input-history.tsv.damaged`, clearing the
  history the latter. Test:
  `clearing_deletes_the_set_aside_copies_of_what_it_clears`.

### R9. A sandboxed app could tell whether private mode was on (Low)

- **Where**: `crates/tsubame-host/src/conn.rs` (`keeps_nothing`) and
  `settings.rs` (`get`).
- **What**: a sandboxed connection may read three key-table settings, and
  the reply carried the generation of *all* settings, so it learned when
  the user changed any; and private mode changed how its own commits
  behaved (no left context), so it could tell when private mode was on.
  The documents said a sandboxed app could not.
- **Fix**: a sandboxed connection gets a generation of the settings it may
  read only, and private mode does not change what it gets. It teaches and
  records nothing in any case; what changes is that, in private mode, the
  text it committed itself stays as its left context in memory, for that
  connection, as it does outside private mode. Test:
  `a_sandboxed_client_cannot_tell_private_mode` (fails without the fix).

### R10. Text-service paths that ignored secure mode (Low)

- Round 1's S2, confirmed by reading. The decision whether a field may be
  read combines secure mode, "closed to input" (read-only, keyboard
  disabled, a password edit control) and the input scopes; three paths
  (inspecting a field, "add a word" from the selection, and reconversion
  asked for by an application) used the input scopes alone. And the
  decision was made once per focus, so a field that became a password
  field in place kept "normal".
- **Fix**: every path decides through one function, and each key checks
  whether the field has closed; a place disabled only because it was
  closed to input (found so when the focus arrived, or at a key) is
  decided again as a whole, through the same function, at the first key
  after it opens, so secure mode and the input scopes still rule and a
  password field stays closed. A place disabled by its input scopes or by
  secure mode keeps that until the focus moves, as before.
- **Tests**: the decision at a key is `crates/tsubame-tsf/src/closing.rs`,
  tested on every platform: an undecided place is looked at, an open place
  that closes is disabled, a place closed for a while is decided again
  when it opens, and one disabled for another reason stays so without
  being looked at. Reading the field itself (`edit.rs`) is Windows code
  with no automated test: nothing in CI switches a real field in place
  (a follow-up for the probe).

### R11. An elevated settings program honoured the crash-note variable (Low)

- Round 1's S4, confirmed. `TSUBAME_SETTINGS_CRASH_NOTE` (for the CI
  checker) made the program create or append to the file it names. Any
  program of the user can set it in `HKCU\Environment`, which an elevated
  program inherits. **Fix**: honoured by an ordinary (medium) program only.
  Unit test on the decision.

### R12. The elevated probe started Edge from the user's environment (Low)

- Round 1's S13, confirmed and wider: `tsubame-tsf-probe`, installed in
  `tools\` and run elevated by CI and by testers (docs/windows-testing.md),
  found `msedge.exe` under `ProgramFiles(x86)` or `ProgramFiles` from its
  environment, and started it. A program of the user that sets those in
  `HKCU\Environment` would have its own `msedge.exe` started as an
  administrator. Edge's profile directory went to the user's temporary
  directory.
- **Fix**: Edge's path from `App Paths` in HKLM, without expansion; an
  elevated run's profile in a new, randomly named directory under Windows'
  own Temp for SYSTEM and Administrators only. The other temporary files
  of the probe are written only by checks that an elevated run skips. N1
  asks whether the probe belongs in the MSI.

### R13. The workflow and import checks missed many forms (Low)

- `check-workflows.py` read lines, so a quoted key, a space before the
  colon, a flow mapping, a block scalar with an indicator or an expression
  over two lines hid what it checks; it gated only `actions/cache@`, and a
  condition containing the input's name passed even when it was always
  true; it read `*.yml` only, and passed with no file. `check-pe-imports.py`
  knew a short list of networking DLLs, no ProgIDs or functions, and only
  files named `.dll`/`.exe`.
- **Fix**: both widened (see #66); 22 and 16 new self-test cases, each
  passed by the previous version.

### R14. The publisher's name in every step's log (Low)

- `PUBLISHER` was a workflow-level variable in `release.yml`, which GitHub
  prints at the top of every step's log; the comment said it was not
  printed. **Fix**: only the two steps that use it get it, and the docs say
  that those print it (N5).

### R15. Another program's window brought forward instead of the settings (Low)

- Round 1's S5, confirmed on CI. **Where**:
  `crates/tsubame-settings/src/win/mod.rs` (`Single::claim`).
- **What**: the settings program and the dictionary tool claim their one
  window by a mutex name with default security, which another program of
  the user can make first (round 1 counted low-integrity ones; this
  review did not run one). When the name was taken, the program brought
  forward the first dialog window with its title, whoever's it was, and
  opened nothing: a program that made both put its own lookalike window
  where the user asked for the settings. It gains a window the user may
  type into, not data.
- **Fix**: the window brought forward must belong to a process running
  the same program file at no lower integrity level (one whose process
  cannot be read does not count); if none appears within two seconds,
  the program opens its own window. The name can still be taken, so
  such a program can still make each request wait two seconds, and let
  two dictionary tools open at once (`windows-frontend.md`, known
  limits).
- **Test**: the settings checker's `single` scenario holds the name and
  shows a window of the same title, as such a program would, and requires
  the program to open its own window anyway, and a second start of the
  program to bring that one forward and open none. Without the fix it
  fails, and only it: in CI run 48901049990 the program ended without a
  window of its own (`single/impostor/open`).

### Checks added without a finding

- A lower-integrity process cannot open the host's pipes even for
  attributes or the access list only (round 1 assumed it; now tested).
- A pipe server cannot make Windows name another process as its server
  (`SetNamedPipeAttribute` on the server process id; tested).
- `DeleteAppContainerProfile`, which an elevated host and `uninstall.ps1`
  call on profiles whose folders the user's programs can write to, does
  not follow junctions planted at the top of the folder or inside `AC`:
  their target was left whole (new test
  `deleting_a_profile_does_not_follow_links_planted_in_it`, CI run
  48895273963).
- The release job now refuses a commit that `main` does not contain (N3,
  the code half), and `scripts/check-workflows.py` fails CI if the job
  that runs `windows.yml` in a release does not need that check or the
  check is taken out (self-tests; shown refusing a branch ahead of
  `main`, run 48901053819).

## Round 1, derived again

**Its fixes:**

| Fix | Second look |
|---|---|
| F1 (uninstall.ps1 and junctions) | Holds for other users' profiles. Its canary never planted a link inside a profile of the running user, which is what `DeleteAppContainerProfile` deletes; a new test shows that Windows does not follow such links |
| F2, F3 (sandboxed budgets) | Hold per connection. The budget is a quarter of a processor per connection, four per application and 32 in all: eight processors' worth (N4) |
| F4 (quadratic dictionary) | Covered the bench loader only; R6 |
| F5 (PIN scopes) | Complete: the five password and PIN scopes |
| F6 (dialog template) | Sound: 20,000 random templates read back as built |
| F7 (release caches) | Holds for `actions/cache`; other caching actions and `\|\| true` gates passed the check (R13) |
| F8 (cargo-fuzz by hash) | Holds |
| F9 (import check) | Holds for what it lists; R13 widened it |

**Its "nothing found" claims:**

- *No way for another program to read what is typed*: true of less
  privileged programs; not of a medium program against elevated ones (R1).
- *Untrusted text in workflow scripts: none*: still true. R2 is a
  different path: a package, not text.
- *No network code in the pinned llama.cpp*: derived again (no socket
  code linked, backends static); the import check is wider now (R13).
- *Panics on the sandboxed request path*: derived again; requests are
  handled under `catch_unwind`.
- *The probe loading a DLL by path crosses no boundary*: true, but R12 is
  another path through the same tool.

## S1 to S15, settled

| # | Settled | How |
|---|---|---|
| S1 | Confirmed, fixed | R8 |
| S2 | Confirmed, fixed | R10 |
| S3 | Open, Low | Narrowed: UIPI keeps a lower integrity level from setting `GWLP_USERDATA` on tsubame's windows in a program above it, so ordinary and elevated programs are safe. It compares integrity levels only, so whether one low-integrity or AppContainer process can set it on another AppContainer program's window rests on Windows' AppContainer isolation, not shown (T9) |
| S4 | Confirmed, fixed | R11 |
| S5 | Confirmed, fixed | R15 |
| S6 | Part of O5 | Not run |
| S7 | Dismissed | The live thread's inputs are the user's own typing; the neural lane's verification runs under `catch_unwind`; a randomized test exercises the policy |
| S8 | Dismissed as a vulnerability | Only the process itself or the user can deactivate the service while the menu is open. Holding a reference across the menu is hardening |
| S9 | Dismissed | The host reads `TSUBAME_DICT` only without `--dict`, and the text service always passes it; an elevated host keeps no user data. Hardening: pass the worker a fixed environment from `GetSystemWindowsDirectoryW` |
| S10 | Dismissed | Shown on a processor without AVX2: a build for x86-64-v3 started, refused at the check, and ended without an illegal instruction (Linux, GCC; MSVC not run) |
| S11 | Open, Low | A restricted token whose restricting SIDs include the user can open the ordinary pipe and hold a slot for two seconds before it is refused; Chromium-style tokens cannot. Denial of service by a process whose parent could do the same. Recommendation: count connections only once identified. Not a small change: a slot is taken when a pipe instance is accepted, before the client is known, so the accept loop would have to identify first or keep instances aside; proposed as its own issue, TSU-69 (T4) |
| S12 | Dismissed | Nothing a less trusted party controls makes the relabel fail |
| S13 | Confirmed, fixed | R12; N1 |
| S14 | Dismissed | No throw reachable from page text found: special tokens are not parsed, the text is the last 40 characters, ids are checked. An exception would end the sandboxed process, which the host restarts |
| S15 | Dismissed | The model is under Program Files; changing it needs an administrator |

## Left for the owner

Unchanged from round 1, with what this review learned:

- **O1** (sandboxed apps can read the dictionary by probing): unchanged.
  R9's fix keeps sandboxed conversions as they are outside private mode;
  O1's recommendation would also make them the same in and out of it.
  *Decided* (2026-12-12): round 1's smaller step, in #70. Sandboxed
  programs keep converting with the user's words and what was learned, as
  with Microsoft's input method and Google Japanese Input; their replies
  tell the candidates' texts and their order and nothing else. Probing
  stays possible, as with those input methods: the owner's decision.
- **O4** (pipe-name squatting): unchanged. CI showed that the pipes'
  label already refuses lower-integrity opens for attributes only, and
  that a server cannot claim another process id; the squatting itself is
  as described. *Decided* (2026-12-12): accepted as it is.
- **O5** (crash reports): unchanged; nothing was run. *Decided*
  (2026-12-12): the MSI excludes the engine host, the inference process,
  the settings program and the command-line tool from Windows Error
  Reporting for all users, and uninstalling removes exactly those
  exclusions (#71). The crash reports of the applications the text
  service is loaded into are theirs and cannot be excluded.
- **O2** belongs to TSU-64; N6 is new for it.
- **The dictionary's limits** (R6): 1,024 words under one reading and
  1,000,000 characters of readings are this review's numbers; an import
  counts the words beyond them and goes on (#69). The question left is
  whether to raise them. Recommendation: make adding under one reading
  linear (it compares each new word with the others under its reading),
  so that the limit can be well above what an emoticon collection holds
  under one reading. *Decided* (2026-12-12): the limits stay as they are.

New:

| # | Severity | What | Recommendation |
|---|---|---|---|
| N1 | Low | The MSI installs the test probe in `tools\`, which runs elevated in CI and for testers | Leave the probes out of the MSI; keep them in the CI package |
| N2 | Low | The development scripts that run elevated (`install.ps1`, `uninstall.ps1`, `diagnose.ps1`) trust the user's environment and PowerShell profile | Done in #68: the documents say plainly that daily-use machines install with the MSI only, and the documented elevated command lines carry `-NoProfile`. The scripts still read the user's environment; nothing in them can stop that |
| N3 | Low | A tag `v*` on any commit, or a run by hand with `attest=true` from any branch, makes a release attestation | The release job refuses a commit not on main: done in #68. The ruleset for `v*` tags (a repository setting): set by the owner on 2026-12-12 |
| N4 | Low | Sandboxed apps together may take eight processors' worth of the host's time | One budget for all sandboxed connections together |
| N5 | Low | The publisher's name is printed in two release steps' logs once the variable is set | Accept (it is public in every signed file), or keep it as a secret until the first release |
| N6 | Low, with O2 | The job that makes attestations (`id-token: write`) also builds cargo-cyclonedx from source | Make the attestations in their own job, with O2's signing job |

**Decided by the owner on 2026-12-12:**

- **N1**: the probes leave the MSI and stay in the CI package
  `tsubame-windows` (#71). The build fails if a probe is in the MSI,
  CI checks that none was installed, and CI's typing through the MSI
  installation uses the CI package's probes. The command-line tool
  `tools\tsubame.exe` is still installed.
- **N3**: a ruleset for `v*` tags that lets only the repository's
  administrators create, move or delete one. It is a setting of the
  repository; the agent that did the work was not allowed to create it
  (GitHub refused its token), so the owner set it by hand, on
  2026-12-12: [release.md](release.md#protecting-the-release-tags) has
  the steps and the check.
- **N4**: one share of the host for all sandboxed connections together,
  on top of each connection's quarter and each application's four
  connections: one processor's worth (one second of host time per
  second, with one second of burst), in #70. One processor because that
  is what one application could take before; the share keeps several
  applications, or many processes of one sandbox, to that. A processor
  for ordinary typing is left on any machine that runs Windows 11 (two
  cores at least). The price: while one sandboxed application uses the
  whole share, the others' requests wait their turn; ordinary
  connections are not held. Tested in simulated time, and through a real
  host with four sandboxed connections.
  [ipc-security.md](ipc-security.md#sandboxed-processes).
- **N5**: accepted. The publisher's name stays a variable and is printed
  in the two steps' logs once it is set; it is public in every signed
  file.
- N2 was done in #68; N6 goes with O2 (TSU-64).

**N2 in more detail.** An elevated PowerShell started by the user gets the
user's environment (`HKCU\Environment`) and runs the user's profile, which
any program of the user can change. The scripts take paths from
`ProgramW6432`, `SystemRoot` and `ProgramData`, so such a program could
make an elevated `uninstall.ps1` run its `regsvr32.exe`. Changing the
scripts to read the registry would not close this: the profile, and
modules found through `PSModulePath`, run first. The MSI's custom actions
read only HKLM, so the MSI is not affected.

## Suspicions (not confirmed)

| # | Area | Suspicion | Conf. | To settle it |
|---|---|---|---|---|
| T1 | 3 | A sandboxed frontend identifies the host at the sandboxed endpoint by the server's process id; a low-integrity process could create a pipe instance from a short-lived child and hope a medium process reuses its id | 5 | Which process id Windows records for a pipe instance; a design that does not rest on the id (a nonce the host proves) |
| T2 | 3 | Reconversion and lookups by a sandboxed connection do their work before the size check | 5 | Measure the most expensive request within the budget |
| T3 | 7 | S5 above | settled | Confirmed and fixed: R15 |
| T4 | 3 | S11 above | 4 | A restricted token holding ordinary slots on Windows. Proposed issue (TSU-69): count a connection against the limits only once it is identified, with a CI test that holds slots from such a token |
| T5 | 1 | `build-installer.ps1` checks the custom-action table by kinds, not row by row | 5 | Compare the table with an exact list (hardening of a build check) |
| T6 | 5 | Two hosts of one user in two sessions share the data directory; clearing in one can be undone by the other's next write | 4 | Clear in one session while typing in another |
| T7 | 4 | llama.cpp's `std::regex` tokenizer on a long run of punctuation from the user's own reconversion | 3 | Fuzz the shim's tokenizer with long inputs |
| T8 | 6 | On Linux and macOS the host and the command-line tool fall back to `TSUBAME_DICT` and a relative path for the dictionary | 5 | Development platforms only; Windows always passes `--dict` |
| T9 | 2 | S3 above: one sandboxed program setting `GWLP_USERDATA` on tsubame's window in another (code in the other sandboxed program) | 4 | Two AppContainer processes on CI; or keep the pointer in a per-thread map, which needs no answer |

## Refuted during the review

- **A lower-integrity process holding the host's pipe slots with an
  attribute-only open**: the label refuses it (shown on CI, run
  48889115333).
- **A low-integrity process opening an ordinary host's inference
  process**: refused before R1's fix too (same run).
- **A no-execute-up label on the pipes and the data directory**: proposed
  during the review on the premise that attribute-only opens passed; the
  premise was wrong, so the change was dropped.
- **The command-line benchmarks' fixed temporary directory names**: the
  host they start refuses a link in the data directory's place and
  another user's directory, and follows no link inside it (new files are
  created exclusively and renamed into place), so a planted directory
  redirects nothing.
- **`remove_dir_all` following links**: Rust's standard library removes a
  link, not what it points at.

## Documents corrected

- `ipc-security.md`: the pipe label refuses attribute-only opens; who may
  open the worker; the inference process's restrictions, memory limit and
  the host's check; what a sandboxed connection learns of settings and
  private mode.
- `ipc-protocol.md`: the generation on a sandboxed connection.
- `user-data.md`: the dictionary's new limits; leftover temporary files.
- `windows-frontend.md`: the crash note is for ordinary programs only; the
  import check's wider net and its fifteen names (it said ten).
- `release.md`, `ci.md`, workflow comments: what is released is what was
  tested *except* the rebuilt custom-actions DLL; the KNB corpus is trusted
  by a marker, not checked file by file; verifying an attestation against
  the release workflow and the tag; the publisher's name; the trigger
  table lists the release and MSIX workflows.
- `release.md`, `ci.md`: only a commit on `main` is released (#68).
- `windows-testing.md`, `packaging/windows/README.txt` and the scripts'
  own help: `-NoProfile` in the elevated command lines, the install
  directory written out rather than taken from the environment, and that
  a daily-use machine installs with the MSI only (N2, #68).
- `windows-frontend.md`: a field closed for a while is decided again when
  it opens; which window a second request brings forward, and what a
  program holding the name can still do (#68).
- #67 also corrects claims found stale in passing (listed in its
  description).

## What was not examined

- **Third-party code**, as in round 1: the crates in `Cargo.lock` (four
  third-party crates, all from crates.io), llama.cpp beyond loading and
  tokenizing, the model.
- **Windows beyond CI**: no Process Monitor, page heap or real AppContainer
  attack; of the text-service fix (R10), only the decision at a key is
  tested, not a real field switched in place.
- **Whether a pinned action's commit belongs to its repository** (an
  "imposter commit" from a fork has a valid hash): checked once by hand
  against each tag, not by a scheduled check.
- **Outside the threat model**, as in round 1: administrators, physical
  access, and malware running as the user at the same integrity.

## Protocol and dependencies

- The protocol is unchanged (version 8): R9 changes what a reply holds for
  sandboxed connections, not its form.
- No new dependency; every action stays pinned by commit.
