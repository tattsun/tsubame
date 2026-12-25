# Updates

tsubame updates itself from this repository's releases on GitHub. On
Windows the updater is `tsubame-update.exe`
([`crates/tsubame-update`](../crates/tsubame-update)); on macOS it is
`tsubame-update` in the application bundle, on the same design
([macOS](#macos)).

An update is accepted only with a signature by one of the two keys compiled
into the installed program, the main key and the spare, or by the CI key
that a statement signed with one of them names
([Authenticity](#authenticity)). The updater refuses a version that is not
newer, a manifest older than one it has acted on, a trial's manifest,
another product's, and a signature made for anything else. The release
workflow signs and publishes only after the approval of the `release`
environment ([release.md](release.md#the-approval)).

**What the signature carries.** Windows installers have no Authenticode
signature, so on Windows the manifest's signature is the only proof of
where an update comes from: whoever can sign can install anything, as the
system account, on every machine that updates. The updater cannot tell a
release that the project meant from one signed without its consent, and a
machine that installed such an update has to be installed again by hand.
On the Mac the package must also have Apple's Developer ID signature and
notarization, and a person must type an administrator's password.

## One program, the only one on the network

`tsubame-update.exe` is a separate program in the installation directory.
No other installed program of tsubame has network code or links the
updater's code. The settings program reads the updater's two files for it
([below](#what-a-run-is-doing)) and starts its task through Windows.

CI checks this: [`check-pe-imports.py`](../scripts/check-pe-imports.py)
fails any program in the package that imports a networking DLL, or that
contains the name of one, the name of one of Windows' HTTP objects, or the
class id of a COM object that fetches from the network (WinHTTP's, BITS's
and others). The updater alone may name `winhttp`, and import `wintrust`
(Authenticode). `bcrypt` and `crypt32` (hashes, RSA, a signer's name) it
shares with the engine host, which may import the two functions of `crypt32`
that [encrypt the input history's key](user-data.md#encryption) and no
other. The check is a tripwire, not a proof: it cannot see every way of
reaching the network.

The updater uses WinHTTP for TLS, certificates and the system's proxy, and
Windows' cryptography (CNG) for hashes and signatures. Its only dependency
is `windows-sys`, as in the rest of tsubame.

```text
tsubame-update scheduled             the scheduled task's run (the local
                                     system account only): check, download,
                                     install
tsubame-update check                 check only, by anyone: fetch and verify
                                     the manifest and say what would happen.
                                     Nothing is downloaded, logged or
                                     remembered, and what the task remembers
                                     is not known to it
tsubame-update read-manifest <file>  read a manifest (no signature, no
                                     network), for the release workflow
tsubame-update verify-release <directory> <version> [--trial]
                                     what the updater of <version> would do
                                     with a release's files in a directory,
                                     offline: signatures, statement, decision,
                                     each installer's size, SHA-256 and (when
                                     it is checked) Authenticode. It decides
                                     with this updater's keys and rules
tsubame-update install-file <msi>    the local system account only: install a
                                     tsubame installer from a file as an
                                     update does after its checks (no
                                     manifest, no network), for CI's test of
                                     an update that replaces the running
                                     updater
```

`scheduled` and `check` touch the network only when the machine's answer,
or a policy, says yes ([below](#the-question-and-where-the-answer-goes)).

**The scheduled task.** The installer registers `tsubame-update` from
[`update-task.xml`](../packaging/windows/installer/update-task.xml). It
runs `tsubame-update.exe scheduled` as the local system account, once a day
at a random time in the eight hours from 9:00, or as soon as the computer
is on if it was off then; only with a network, never two at once, for at
most two hours. Users may read and run the task, nothing else, and it takes
no argument that a user can set. It runs as the system account because a
per-machine MSI needs an administrator, whom a standard user would
otherwise have to ask at every update. The download, the checks and the
parsers run in that account too.

**Check now.** The settings program's 更新 page sets the value `CheckNow`
beside the answer and starts the task with Windows' `schtasks.exe`. The
value only lets that run go ahead after three failed updates in a row; the
updater deletes it. The page then follows the run
([What a run is doing](#what-a-run-is-doing)); nothing else goes from it to
the updater.

## What it contacts, and what it sends

One project: the GitHub releases of this repository.

| Asked for | At most | When |
|---|---|---|
| `https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update-2.json` and `.sig` | 16 KiB and 8 KiB | every check |
| `tsubame-update-key.json` and `.sig`, the [statement](#the-ci-key), from the same release | 4 KiB and 8 KiB | every check that found a manifest and its signature; a release without a statement is no error |
| `https://github.com/tattsun/tsubame/releases/download/v<version>/tsubame-<version>-<arch>.msi` | the size in the manifest, never above 1 GiB | only for a newer version |

GitHub answers with redirects, to `github.com` and then to
`release-assets.githubusercontent.com`; a firewall must allow both. The
updater follows redirects by hand, five at most. Every address must be
`https` on port 443 at one of those two hosts, with no user name, and at
most 4,096 bytes long when written out in full
([`url.rs`](../crates/tsubame-update/src/url.rs)). It stops reading a body
at its limit.

It sends `GET` requests with `User-Agent: tsubame-update/<version>`. There
are no cookies, no logon, no query of its own, no identifier of the machine
or the user, and nothing about the system. TLS is 1.2 or 1.3, through the
system's proxy settings; it waits 30 seconds for a connection and 60 for
data, and on Windows two minutes in all for the small files of a check. The
installer's download has no such limit but the task's two hours. GitHub
learns the machine's public address, the time, and that
tsubame of that version checked. There is no other telemetry. An
interrupted download starts again from the beginning at the next run.

## Authenticity

Two checks:

1. **A signed manifest.** `tsubame-update-2.json` names the version and,
   for each installer, its address, size and SHA-256.
   `tsubame-update-2.json.sig` is a signature of its exact bytes, made by
   the CI key in the release workflow, or by hand with the main or the
   spare key ([release.md](release.md#owner-signed-releases)). An installer
   is run only if its size and SHA-256 are the manifest's.
2. **The installer's Authenticode signature**, once releases have one
   ([The Authenticode check](#the-authenticode-check)). It is switched off
   while they have none.

An old manifest cannot take a machine back: its version must be higher than
the installed one, and its sequence number no lower than the last one acted
on. Manifests do not expire, so an updater that is shown only old releases
stays on its version and does not know it.

### Verify, then read

The updater checks a signature over the exact bytes, within their limit,
before it reads any of them as JSON; the statement in the same way. The
readers of the signature
([`sshsig.rs`](../crates/tsubame-update/src/sshsig.rs)), the JSON
([`json.rs`](../crates/tsubame-update/src/json.rs)), the manifest
([`manifest.rs`](../crates/tsubame-update/src/manifest.rs)), the statement
([`statement.rs`](../crates/tsubame-update/src/statement.rs)), the
addresses and the Mac's package
([`package.rs`](../crates/tsubame-update/src/package.rs)) are strict, small
and fuzzed ([fuzz/](../fuzz/README.md)). The tests also verify signatures
that `ssh-keygen` makes, with Windows' cryptography and with Apple's.

### The manifest

[`release-manifest.py`](../scripts/release-manifest.py) writes it in the
release workflow:

```json
{
  "format": 1,
  "product": "tsubame",
  "sequence": 1797033600,
  "version": "0.2.0",
  "minimum_version": "0.1.0",
  "installers": [
    {
      "arch": "x64",
      "name": "tsubame-0.2.0-x64.msi",
      "url": "https://github.com/tattsun/tsubame/releases/download/v0.2.0/tsubame-0.2.0-x64.msi",
      "size": 123456789,
      "sha256": "<64 lower-case hex digits>"
    }
  ],
  "authenticode": false,
  "publisher": "",
  "keys": {
    "signing": "SHA256:xWlOaXBk+4ZoxdlQeIsyRh2lU/XtdaZo87K3N4vY78I",
    "spare": "SHA256:2bsOnSEZBv0cKLwokN+elbFmilPMbbXwcfTIXdFZQBg"
  }
}
```

- `product`: `tsubame`. Anything else is refused, a trial's
  `tsubame-trial` included.
- `sequence`: when it was written, in seconds since 1970, so it grows with
  every release. The updater remembers the highest number it has acted on,
  never lower than before and never more than a day past its own clock, so
  that one number far in the future cannot hold back the later releases.
- `version`, `minimum_version`: three numbers, at most 255.255.65535. An
  installation older than `minimum_version` does not update itself and says
  so.
- `installers`: one for each architecture offered (`x64`, `arm64`), named
  `tsubame-<version>-<arch>.msi` at exactly that release's address. Any
  other name or address is refused. `size` is 1 byte to 1 GiB.
- `authenticode`, `publisher`: whether the installer's Authenticode
  signature must be checked, and whose it must be (at most 256 bytes;
  empty exactly when `authenticode` is false in the project's releases).
- `keys`: the fingerprints of the main and the spare key that the offered
  version trusts ([Replacing keys](#replacing-keys)).

Members it does not know are ignored, so that the format can grow.
Duplicate names, numbers that are not whole and non-negative, and more than
16 levels of objects and arrays are refused.

### The CI key

Routine releases are signed in the release workflow with an RSA 4096 key of
their own, which is not compiled into the updater. The **statement**,
`tsubame-update-key.json` in the release, names it:

```json
{
  "format": 1,
  "product": "tsubame",
  "purpose": "update-ci-key",
  "serial": 1,
  "key": "SHA256:<the CI key's fingerprint>",
  "made": 1797500000
}
```

`tsubame-update-key.json.sig` is a signature of its exact bytes by the main
key or the spare. `serial` grows with every statement, an empty `key` names
no CI key, and `made` is when it was made, for people. A maintainer makes
the statement with [`sign-ci-key.ps1`](../scripts/sign-ci-key.ps1) or `.sh`;
it is kept in `packaging/update/ci-key.json`, and the release workflow
attaches it to every release.

The updater refuses a statement whose serial is below the highest it has
seen, or below the one it was built with (`CI_KEY_SERIAL_FLOOR` in
[`keys.rs`](../crates/tsubame-update/src/keys.rs)). Then:

- A manifest signed by the main or the spare key needs no statement. A
  statement beside it that cannot be used is ignored.
- Any other signer must have the fingerprint the statement names and be an
  RSA 4096 key. Without a statement that can be used, the manifest is
  refused before it is read.

**What the CI key may not do.** A manifest it signed must name exactly the
keys compiled into the updater, and it cannot replace a publisher's name
that is built in. It can name any installer, as the main key can.

**Revoking it.** A statement with the next serial names another key or
none, and is added to the latest release. The updater remembers a
statement's serial whenever its signature is good and it is not older,
whoever signed the manifest, and also when the manifest is then refused. So
the old key stops working on a machine with the first check that reads the
new statement, and not before. On Windows a check reads the statement only
beside a manifest with a signature, and a machine that waits after three
failed updates does not check until someone presses *Check now*. After a
change of the main key, the statement must be signed again with a key that
the new updaters trust.

**Trials.** A trial or a rehearsal of the release workflow writes
`"product": "tsubame-trial"`. Every updater refuses that, so its manifest
is useless in a release, whoever signed it. `verify-release --trial` reads
such a manifest, and only such a one, to check its signatures as the
updaters would.

### The algorithm and the format

The keys are RSA with 4096 bits, and the signatures are OpenSSH's file
signatures (`ssh-keygen -Y sign`,
[PROTOCOL.sshsig](https://github.com/openssh/openssh-portable/blob/master/PROTOCOL.sshsig)).
The updater accepts only:

- a public key that it trusts, or that the statement names;
- the namespace of what is signed:

  | Namespace | Signs |
  |---|---|
  | `tsubame-update` | the Windows manifest |
  | `tsubame-update-macos` | the macOS manifest |
  | `tsubame-update-key` | the statement |

  so no signature made for one of them, or for anything else, passes for
  another;
- the hash `sha512` and the signature algorithm `rsa-sha2-512`, not
  `rsa-sha2-256` or `ssh-rsa`.

RSA, because Windows' cryptography can verify it on every supported
Windows. It has no Ed25519, which would need a new dependency in the one
program that handles what comes from the network.

### Replacing keys

The updater trusts the two keys compiled into it. A new version may bring
others:

- the manifest's `keys` then differ from the updater's own, and the main
  key or the spare must have signed it, never the CI key;
- a manifest that names another spare must be signed by the spare it
  replaces.

The updater of the new version trusts the new keys only. The spare is for
such changes: it can replace a main key that is lost or no longer safe. It
helps only the machines that install its update before a harmful one; the
`keys` rule limits what a manifest may say, not what an installer does.

### The Authenticode check

It is built in, and off while releases have no Authenticode signature. When
it is on, `WinVerifyTrust` must accept the installer's signature, the
signature must have a timestamp, and the certificate's name must be exactly
the publisher's name that the updater was built with
(`TSUBAME_PUBLISHER`, from the repository variable `PUBLISHER_NAME`).
Revocation is not looked up, because the updater contacts nothing but
GitHub; a revoked certificate still passes this check.

It is on when either of these says so, and neither can switch the other
off:

- `REQUIRE_AUTHENTICODE` in [`lib.rs`](../crates/tsubame-update/src/lib.rs),
  compiled in. It is switched in the same change as `SIGNING` in the release
  workflow, which fails when the two disagree.
- `"authenticode": true` in the manifest.

The manifest's `publisher` counts only for an updater built without a name,
and when the spare key signed the manifest and it names one. For an updater
built without a name the two checks are therefore not independent. A
manifest that asks for the check when there is no name either way is
refused before anything is downloaded. What to settle before switching it
on is in [release.md](release.md#signing).

### The download directory

`updates` in the installation directory (`C:\Program Files\tsubame\updates`),
where only administrators can create anything; in `%ProgramData%` a user
could make the directory first. At every run the scheduled task makes sure
that it is no link and is owned by the system account or administrators,
and sets its access list again: the system account and administrators,
nobody else, and the same for what is in it. Only one run at a time holds
its lock file.

The installer is downloaded as `<name>.part`, hashed as it arrives, checked
for size and SHA-256, and renamed. It is then opened again without sharing
it for writing or deleting, and hashed once more; that handle is held until
`msiexec` has finished, so the file that was checked is the file that is
installed. Installers and partial downloads are deleted afterwards.

| File | What it has | Who may read it |
|---|---|---|
| `state.txt` | the last manifest's sequence number (`sequence`), the highest statement's serial (`key-serial`), failures in a row (`failures`), and the lines of `status.txt` | the system account, administrators |
| `status.txt` | when the last check ended (`checked`), what it came to in a word (`outcome`) and in a sentence (`result`), the version it is about (`version`), and for a run that came to nothing why, in a word (`reason`), and the number of the error (`code`), where they are known | also users, for the settings program; the updater decides nothing by it |
| `progress.txt` | [what a run is doing](#what-a-run-is-doing) | also users, for the settings program; the updater never reads it |
| `update.log` | a line per step; past 256 KiB it becomes `update.old.log` | the system account, administrators |
| `install.log` | `msiexec`'s log | the system account, administrators |

The state is written once, at the end of a run; a run that cannot write it
logs that, and what it installed stays installed. A `state.txt` that cannot
be read, or that has a wrong number in it, stops the updater (`broken`),
because starting afresh would forget the numbers. An administrator can
delete the file to start afresh. An upgrade leaves the directory alone;
uninstalling removes it.

A download that is refused once it is complete, an installer that is not in
the release, a refused Authenticode signature and a failed installation
count as failures. After three in a row the daily run contacts nobody until
someone presses *Check now*. Trouble with the connection does not count.

### What a run is doing

While it runs, the scheduled task's updater keeps `progress.txt` for the
settings program's 更新 page
([`progress.rs`](../crates/tsubame-update/src/progress.rs)):

```text
started 2026-12-25T01:23:45Z
phase downloading
version 0.5.4
percent 45
end
```

`phase` is `checking`, `downloading`, `installing` or `ended`; `version` and
`percent` are there when they mean something. The file is always 256 bytes
long and written in place, whole.

**State goes one way**, from the updater to whoever may read it. Users
cannot write either file, and the updater never reads `progress.txt` and
decides nothing by `status.txt`. The page takes only the words above, times,
versions and numbers in their forms from them, never a sentence.

**Whether the run still goes on** is not said by the file but by Windows.
The updater holds `progress.txt` open for writing from its start to its end
and lets others only read it meanwhile. The page opens it for a moment
without sharing it for writing: Windows refuses that exactly while the
updater has it open, and closes the updater's handle with its process,
however that ended. So a run that was cut off, by a crash or a power cut, is
never shown as going on; no clock and no process number is needed.

**Nothing that reads the files can hold up an update.** Everything users may
open is written by a thread of its own, which the run does not wait for,
except for five seconds at its very end. The page closes the file at once
each time; the updater tries again for a second and a half when a file is in
use. A program that keeps one of the files open can only make the page say
less: no progress, or the result of the check before.

## Installing while the text service is loaded

The updater runs `msiexec /i <file> /qn /norestart`. Exit codes 0 and 3010
are success; if the installation fails, Windows Installer rolls back to the
version that was there. What happens to programs that have the text service
loaded is the installer's ordinary upgrade
([installer.md](installer.md#upgrading-while-tsubame-is-in-use)): nothing is
stopped but tsubame's own engine host and inference process, no restart is
asked for, and programs that are
open keep the old text service, which talks to the new host, until they are
restarted. The upgrade sets the running `tsubame-update.exe` aside,
and that one writes the result when `msiexec` returns. CI tests such an
update ([installer.md](installer.md#what-ci-checks)).

**The windows stay open.** The settings program is not stopped either: what
is being typed into word registration stays, and so does every other window
of it, in the version before
([`replaced.rs`](../crates/tsubame-settings/src/win/replaced.rs)).

- *While the files are replaced*, the windows do not start the engine host.
  What needs it says that tsubame is being updated.
- *Afterwards* they use the new host. The settings window says that it is of
  the version before, and its button that checks now is 設定を開き直す: it
  starts the program that has this one's name now. The old window closes by
  itself when a settings window of the new version is there, however that was
  opened, but not while a window opened from it is still open. Two of them
  side by side lose nothing: each change is one request to the host, made at
  once, and both windows show what the host has.
- *It never says so too early.* Another file must have the program's name, of
  a newer version, and the installer must be done: it keeps the old engine
  host's file, under another name, for as long as it might have to put it
  back. After an installation that failed, the program has its own name again
  and nothing is said but that it failed; the windows start the engine host,
  which the installer had stopped, again.
- *What stays on the disk* until Windows next starts is the program file the
  open windows run, `tsubame-settings.exe.old-…`, as with every file that was
  in use.

An update from 0.5.2 or before still closes the windows: the older
version's installer is what stops the programs then.

**What the user is told.** The first line of the settings program's 更新
page says what is so now; no message box is shown. While a run goes on,
whoever started it, the page looks at it every second:

| What happens | What the page says |
|---|---|
| *Check now* was pressed, or the updater asks GitHub | 新しいバージョンがあるか確認しています… |
| It downloads | 0.5.4 が見つかりました。ダウンロードしています… 45% |
| It installs | 0.5.4 をインストールしています…, and that this window can stay open |
| It has installed a newer version than this window's | 0.5.4 に更新しました。, that this window is of the version before, and the button 設定を開き直す |
| Checking or downloading has not moved for 30 seconds | also that it takes time |
| No run began within 20 seconds of *Check now*, or Windows refused to start it | 確認を始められませんでした。 |
| The last run was cut off | 前の確認は、途中で止まりました。 |
| None of these | what the last check came to, in the page's own words ([The outcomes](#the-outcomes)), with the number of an error |

*Check now* waits while a run goes on. Under the first line are the
installed version, who decides if an organisation does, and when the last
check ended, by the machine's clock. The updater's own sentence (`result`)
is in English, for its log, and is not shown.

The page also names the programs that still run an older version after an
update. For that it asks Windows' Restart Manager which
programs of this user, in this session, have a text service loaded that an
update set aside. It shows the names from the programs' version
information, never window titles, and leaves out programs run as
administrator, whose user it cannot read. Nothing of this is stored or
sent. The text service itself also says so in an application that runs an
older version than the host
([windows-frontend.md](windows-frontend.md#candidate-window)).

## The question, and where the answer goes

The installer asks on its first page: *Check for updates automatically*
(更新を自動で確認する), ticked, with what it means
([installer.md](installer.md#the-pages)). A silent installation answers with
`msiexec /i tsubame-<version>-x64.msi /qn UPDATES=1` (or `0`).

- **Without an answer the updater does not touch the network.** Nothing
  asks again after a silent installation without `UPDATES`: the 更新 page
  says that nobody has answered, and any user can switch updates on there.
- The answer is the machine's, for all its users: the value `Automatic`
  (DWORD, `1` or `0`) in `HKLM\SOFTWARE\tsubame\Update`. Anything else is no
  answer. Any user can change it on the 更新 page.
- The installer gives that key an access list that inherits nothing: the
  system account and administrators have it all; users may read it and set
  its values, not create subkeys or change the access list. The updater
  reads two values there, `Automatic` and `CheckNow`.
- An upgrade keeps the answer, unless `UPDATES` or the first page gives
  another. Uninstalling removes it.

## Switching it off

- **In the settings**: the switch on the 更新 page. The scheduled task stays
  and exits at once.
- **By policy**: `HKLM\SOFTWARE\Policies\tsubame`, value `Updates` (DWORD),
  `0` off, `1` on. It is read before anything goes on the network and
  overrides the answer; the settings program then shows the switch greyed
  out. There is no ADMX template.
- **At installation**: the box on the first page, or `UPDATES=0`.

## Dictionary, postal codes and the model

All three are part of the installer and change only with a release, so there
is one signed path for everything. An update downloads the whole installer,
the model included. The model is pinned twice, by `models.lock` and by the
inference program, which refuses any other file.

## macOS

The Mac's updater follows the design above, with these differences. It runs
as each logged-in user, in App Sandbox, never as root. It installs nothing
itself: it opens the checked package in macOS's Installer, which asks for an
administrator's password. And it asks Apple's own checks of the package's
signature and notarization after the manifest's.

### One program on the network

`tsubame.app/Contents/MacOS/tsubame-update` is a Swift program over a Rust
core ([`crates/tsubame-update-macos`](../crates/tsubame-update-macos)). Swift
fetches with `URLSession` and opens Installer; when to check, the
signatures, the decision, the package's checks and the state are the
core's. The input method and the engine host, which see what is typed, have
no network code and never start it.

**App Sandbox**
([`tsubame-update.entitlements`](../packaging/macos/tsubame-update.entitlements))
gives it the network as a client, its own container, one domain of
preferences, and Gatekeeper's system service
(`com.apple.security.syspolicy`). It gets none of the user's files, and no
app group, so not the user's data in the engine host's container either
([user-data.md](user-data.md#who-can-read-it)). Its identifier,
`io.github.tattsun.tsubame.updater`, names the container,
`~/Library/Containers/io.github.tattsun.tsubame.updater`.

**The import check**
([`check-macho-imports.py`](../scripts/check-macho-imports.py)) lets this one
program, at its place in the bundle, name `URLSession`, its configuration, a
data task and their delegates, link CFNetwork and Security, and use the one
selector of NSWorkspace that opens a file in a named application. It refuses
it every other way to the network that it knows, as it does to all of
tsubame's programs. It is a tripwire; App Sandbox enforces the rule.

```text
tsubame-update scheduled [--now]   the launchd agent's run: when updates are
                                   on and a check is due, check, download,
                                   verify, and open the package in Installer
                                   once per version. --now (by hand): at
                                   once, also after three refused packages,
                                   and opens the package again
tsubame-update check               by hand: what the latest release offers
                                   and what a scheduled run would do with it.
                                   Nothing is downloaded, remembered or
                                   opened, nothing remembered is used, and it
                                   asks GitHub also when updates are off
tsubame-update verify-release <folder>|- <version> [--trial]
                                   offline: a release's macOS manifest,
                                   statement and package, as the updater of
                                   <version> would take them, with every
                                   check below; from a folder in its
                                   container, or on its standard input (-)
```

A development build has no Team ID to check a package against, so its
`scheduled` asks nobody and ends.

**Its launchd agent** is in `/Library/LaunchAgents`, owned by root
([`agent-plist.sh`](../packaging/macos/agent-plist.sh) `--update`):

| Key | Value | Why |
|---|---|---|
| `ProgramArguments` | `tsubame-update scheduled` | the program in the installed bundle, which only an administrator can change |
| `StartInterval` | 1200 | every 20 minutes, not at login. A check is due 23 hours after the last one, or an hour after one that could not reach GitHub; then one start in six, at random, checks, so the requests come at no set time of day. The other starts end at once |
| `ProcessType`, `LowPriorityIO` | `Background`, true | launchd holds back its processor and disk use |
| `LimitLoadToSessionType` | `Aqua` | graphical sessions only: it opens Installer |

macOS lists it under Login Items & Extensions together with the engine
host's agent. Switching tsubame off there stops the engine host too, so use
the [switch](#switching-the-macs-updater-off) to stop the updater.

### What it contacts, and what it sends, on the Mac

The same hosts and limits [as on Windows](#what-it-contacts-and-what-it-sends),
with `tsubame-update-macos.json` and `.sig` in place of the Windows
manifest, and the package `tsubame-<version>-macos-<arch>.pkg`. The
statement and its signature come first, on every check, whatever else the
release has.

`URLSession` runs in an ephemeral session, with no cookies, cache or stored
credentials, TLS 1.2 or later, macOS's certificate checks and the system's
proxy. A server or proxy that asks for credentials gets none. The core is
asked about every address, and about every redirect before it is followed,
and allows only the two hosts. A body over its limit is refused as soon as
its announced length or its bytes say so; a request ends after 60 seconds
without data, or two hours in all. The headers are the same from every Mac:
`User-Agent: tsubame-update/<version>`, `Accept: */*`, `Accept-Language: en`
and `Accept-Encoding: identity`. GitHub learns what it learns on Windows,
once a day for each logged-in user.

### The checks before Installer opens a package

The statement is read first. Its serial is remembered also when the release
has no macOS manifest. A statement that cannot be fetched ends the check;
one that is signed otherwise, or is older, is not used. Then, in this order,
and the first refusal ends the run
([`macos.rs`](../crates/tsubame-update/src/macos.rs)):

1. **The manifest's signature**, as on Windows, in the macOS manifest's own
   namespace.
2. **The version and the sequence number**, by the same rules
   ([`decide.rs`](../crates/tsubame-update/src/decide.rs)).
3. **The size and SHA-256** of the package.
4. **`pkgutil --check-signature`**: signed with a `Developer ID Installer`
   certificate that Apple issued to the Team ID the updater was built for,
   with a chain up to Apple's root. It runs by its full path, with only
   `PATH` and the home folder in its environment, for at most two minutes.
5. **Gatekeeper's verdict** on installing it, from the Security framework
   (`SecAssessmentCreate`): accepted, "Notarized Developer ID", signed by the
   same team. Where Gatekeeper's assessments are switched off, macOS turns a
   refusal into an approval and keeps the verdict it had come to; the updater
   reads that verdict. Any other override is a check that could not be made.
6. **What the package is**, read from the package itself: tsubame's
   installer package (`io.github.tattsun.tsubame.pkg`), of the version the
   manifest offers. [`package.rs`](../crates/tsubame-update/src/package.rs)
   reads the header, the table of contents and `PackageInfo`, each at most
   1 MiB, never the payload. A person who opens an older package by hand can
   still install it ([macos-installer.md](macos-installer.md)).

Then the SHA-256 once more, and Installer. Each answer is read in one of
three ways:

- **Passed.**
- **Refused**, for a reason this version knows. The package is deleted and
  counts. After three refusals of the same manifest, the daily check still
  reads the statement and the manifest but downloads nothing until the
  manifest changes, or until someone runs `scheduled --now`. Trouble with
  the download does not count: no connection, a package that is not in the
  release, or one longer than the manifest says, where the download stops.
  The next day's check tries again.
- **Could not be checked** (`cannot-check`): an answer from `pkgutil` or
  Gatekeeper, or a package, that this version cannot read. It is never taken
  as passed. The package is kept, unopened, and checked again at the next
  check.

### Opening the package

The updater opens the package in
`/System/Library/CoreServices/Installer.app`, named by its place, behind the
window in use, so that keys being typed do not go to it. The package carries
macOS's quarantine mark, so macOS checks it again as Installer opens it. An
opening that has not finished within a minute is `not-installed`, does not
count, and is tried again at the next check.

Installer asks for an administrator's name and password in macOS's own
window; the updater never sees them. A version is opened once, and then waits
as `offered`; the settings app says so and says how to install it by hand.
After the installation the user logs out and in, and the next check deletes
the package.

When a newer version comes while one waits, it is opened too, and the package
of the one before stays until a version is installed or a third one comes: its
Installer window may still be open. A release that goes back to an earlier
version takes the package away. If the user then installs the older of the
two, or installs it last, the next check opens the newer one again, once.

The updater has no privileged helper, no root process and no service that
another program could call.

### What it keeps

In its container:

- `Library/Application Support/io.github.tattsun.tsubame.updater`:
  `state.txt`, its copy `state.copy.txt`, `update.log` (as on Windows) and
  `lock`. The state has the lines of the Windows updater's `state.txt`, with
  `checked-at` (seconds since 1970), `failed-sequence` (the manifest whose
  packages were refused), `offered` (the version opened in Installer) and
  `offered-to` (the version installed then). An updater ignores lines it does
  not know, as 0.5.2 does `offered-to`.
- `Library/Caches/io.github.tattsun.tsubame.updater`: the package, until it
  is installed, and the one that waited before it.

In `~/Library/Preferences`, the domain `io.github.tattsun.tsubame.update`:
`AutomaticChecks`, the switch, and `LastCheck`, the lines of `status.txt`
and `failing-since` for the settings app. The updater decides nothing by
`LastCheck`. `failing-since`, which the state has too, is when the first
ended of the checks in a row that came to nothing; 0.5.2 skips the line.

The state is each user's own. A user who has not logged in for long checks
with the numbers their account last saw.

The uninstaller package removes the agent, and the preferences and the
container of the users who are logged in. macOS may keep the container from
it; it can be removed in the Finder.

#### The state on the Mac

The numbers the updater has seen must not be forgotten:

- `state.txt` begins with `format 2` and ends with `end <number of lines
  before it>`. A file that is cut short, or has a value that cannot be read,
  is not read at all.
- It is written to a new file, flushed to the disk (`F_FULLFSYNC`, or `fsync`
  where the file system does not know that), and renamed. The copy follows.
  If one is damaged the other holds; if they differ, the higher numbers hold.
- What the manifest and the statement taught is on the disk before the
  package is downloaded, and again before Installer opens it. Where it cannot
  be kept, nothing is downloaded or opened.
- If the state is there and neither file can be read, `scheduled` stops
  (`state-unreadable`), also with `--now`, asks GitHub nothing, and leaves a
  note, `unreadable.txt`. It starts afresh only when tsubame has been installed
  again: the program at `/Library/Input Methods/tsubame.app` is then another
  file or version, owned by root and writable by nobody else. The settings app
  says so.
- If the folder, the lock or the note cannot be used, for example on a full
  disk, the outcome is `broken`; the settings app says to look at the Mac's
  free space, and the next start tries again.

### Switching the Mac's updater off

- **A user**: the switch on the settings app's 更新 page, which is the
  preference `AutomaticChecks`; absent, the updater checks. `defaults write
  io.github.tattsun.tsubame.update AutomaticChecks -bool false` does the
  same. A scheduled run reads it before it goes on the network, with `--now`
  too.
- **An organisation**: the same key in a configuration profile (payload type
  `io.github.tattsun.tsubame.update`), which overrides the user's choice. The
  settings app shows the switch greyed out. A forced value that is not a
  Boolean means off.
- **An administrator, for all users of a Mac**: the same key in
  `/Library/Preferences/io.github.tattsun.tsubame.update.plist` sets the
  default, which a user's own choice overrides.

The page shows what the last check found in the settings app's own words.
The preferences can be written by any program of the user, so it shows a
time and a version only in their exact forms, and nothing else from there.

**When updates have stopped.** While updates are on, the page says so and
points to the site when

- the last check ended two weeks ago or longer: the updater is not started,
  for example because its agent is switched off; or
- the checks still end, but for two weeks none came to anything
  (`failing-since`), whatever the reason. The outcomes that count as
  something are `up-to-date`, `available`, `offered` and `install-by-hand`.

Two weeks is longer than most Macs rest while their user is away. A Mac that
rested longer says it until its next check, a few hours after it wakes.
A Mac whose updater never ended a check says that there was none yet.

### The macOS manifest

`tsubame-update-macos.json` and `.sig` have the form of
[the manifest](#the-manifest), with these differences:

- `installers` names `tsubame-<version>-macos-<arch>.pkg`;
- `authenticode` must be `false` and `publisher` empty: `pkgutil` and
  Gatekeeper check a package's signature;
- the signature's namespace is `tsubame-update-macos`.

It is a file of its own because Windows updaters refuse a manifest that
names anything but their MSI. The keys, the statement and the rules of
[the CI key](#the-ci-key) are the same for both.

The release workflow's job `macos-manifest` writes it, after `macos-sign`
has signed, notarized and stapled the package, which changes its size and
SHA-256 ([release-ci.md](release-ci.md)). A release that is signed by
hand has no macOS manifest. The Mac's updaters read its statement and offer
nothing from it. If it changed the keys, they also refuse the releases that
the CI key signs afterwards, and Mac users have to install a new version by
hand once. The settings app tells them:

- where the new statement is signed by the key that stayed, main or spare,
  from the next release that the CI key signs: the updater can check that
  release, and that it may not take it (`install-by-hand`);
- where a new key signed it, only after two weeks, as for any
  [updates that have stopped](#switching-the-macs-updater-off): the older
  updaters cannot tell that statement from a forged one (`refused`).

### What CI tests of it

Never against the real releases:

- **The core**, on every system, with a fake machine
  ([`macos/tests.rs`](../crates/tsubame-update/src/macos/tests.rs)): every
  refusal, in order, the waiting and the counting, and the state cut short
  at every byte.
- **Apple's cryptography**, on macOS: signatures made by `ssh-keygen`,
  through a statement, and the wrong namespace.
- **The program**, on macOS, in App Sandbox, against a local server
  ([`ci-update.sh`](../packaging/macos/ci-update.sh)): a test build with keys
  made in the test, which `build-bundle.sh` and `check-release.sh` refuse in
  a bundle. `pkgutil` and Gatekeeper, asked from inside the sandbox, refuse
  its unsigned package; with Apple's checks switched off, which only the test
  build can do, Installer opens it.
- **A trial and a release**, in the job `macos-try`: the installed updater,
  switched off, asks nothing, and `verify-release` takes the release's own
  manifest and its signed and notarized package.

An update from one release to the next through Installer, a standard account
and a real configuration profile are not covered by CI; the steps for a
person are in [macos-testing.md](macos-testing.md).

### The threat model

What is to be protected: what Installer installs as root, and the user's
account and data.

- **The network**: TLS, two hosts only, the manifest's signature, then
  Apple's checks of the package. Someone who controls it can keep a Mac from
  updating.
- **Whoever can publish files here but cannot sign**: no updater accepts a
  manifest without a signature it trusts. They can still keep updaters from
  updating, and mislead people who download by hand.
- **Whoever can sign manifests but not packages**, or packages but not
  manifests: neither is enough on the Mac. But the release workflow does both,
  so the two together do not protect against whoever controls that workflow.
- **Other users of the Mac**: each user's updater has its own session, files
  and container.
- **The user's own programs** are not trusted by the updater. It relies on
  macOS to keep them out of its container; a program that the user let
  through macOS's question, or gave Full Disk Access, is not kept out. Any
  program of the user can also switch the updater off, open Installer with a
  package of its own, or show a password window of its own.
- **The updater itself**, if something it reads were to run code in it: App
  Sandbox limits it to the network, its container, its preferences and
  Gatekeeper's service.

## The outcomes

The word `outcome` in `status.txt` and `LastCheck`:

| Outcome | Meaning |
|---|---|
| `up-to-date` | the installed version is the latest |
| `available` | a newer version is there; this run installs nothing |
| `updated` | a newer version was installed (Windows) |
| `offered` | a newer version is open in Installer, or waits to be installed (macOS) |
| `no-release` | the latest release has no manifest for this system |
| `not-signed` | it has a manifest without a signature |
| `check-failed` | GitHub could not be reached, or answered with an error |
| `refused` | the signature or the statement was refused, or the manifest could not be read as a release's |
| `not-installed` | what the manifest offers was not installed: an older manifest than one seen, a change of keys its signer may not make or too old an installation (Windows), no installer for this computer, a refused or interrupted download, a refused check, a state that could not be kept (macOS), Installer that did not open |
| `install-failed` | `msiexec` failed (Windows) |
| `cannot-check` | the package could not be checked; it is kept and checked again (macOS) |
| `waiting` | three failures in a row |
| `broken` | the updater's directory, lock or state cannot be used |
| `state-unreadable` | both state files are unreadable; install tsubame again (macOS) |
| `install-by-hand` | a release that this version may not be updated to: it changes the keys, or this version is older than its `minimum_version` (macOS; `not-installed` on Windows) |

On Windows `check-failed` and `not-installed` come with a `reason` where
there is one:

| Reason | Meaning |
|---|---|
| `unreachable` | no connection to GitHub, or it broke off |
| `timeout` | no answer in time |
| `server` | an answer that is an error, or without what was asked for |
| `disk` | the disk is full |
| `unverified` | what arrived is not what the release signed for |
| `too-old` | the installed version is older than the release updates |

`code` is WinHTTP's or Windows' error, or the server's HTTP status; for
`install-failed`, `msiexec`'s exit code.
