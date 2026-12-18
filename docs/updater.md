# Updates

`tsubame-update.exe` ([`crates/tsubame-update`](../crates/tsubame-update))
updates tsubame from this repository's releases on GitHub. This document
is its design, as built (TSU-65), with the decisions it depends on at the
end, all decided on 2026-12-12. The first release, v0.1.0, was published
on 2026-12-14 with a signed manifest, so installations with automatic
updates on take what that manifest names. Before it, the updater said "no
release offers updates yet". It is for Windows: the first macOS beta has
no updater ([macOS](#macos)).

Fixed by the owner and not reopened here: the installer bundles the model;
the neural lane is on from installation; automatic updates are asked about,
with yes as the default (by the installer since TSU-61); the engine, the
engine host and the text service contain no network code, ever. An
earlier decision that the Store updates Store installations met a fact
found while writing this ([The Store](#the-store)); the owner replaced it
on 2026-12-12: the Store lists the same MSI, and this updater updates it.

**What the first releases check, unsigned** (code signing is postponed,
[release.md](release.md#signing)). The updater installs a release only if:
the manifest's signature verifies with one of the two keys compiled into
it, or (from the bridge release on) with the CI key that a statement
signed by one of them names ([Authenticity](#authenticity),
[The CI key](#the-ci-key)); the manifest offers a higher version
than the installed one and a sequence number no older than the last one
seen; and the downloaded installer has exactly the size and SHA-256 the
manifest names. It does **not** check the installer's Authenticode
signature, because there is none: the installer is unsigned, and Windows
shows "unknown publisher" to a person who opens it. So for these releases
the owner's manifest key is the only thing that stands between GitHub and
every machine with updates on: whoever has that key can install anything,
as the system account, on every machine that checks before the owner
reacts. The spare key recovers from a lost signing key; from a stolen one
only on machines that receive the spare-signed change of keys before they
install anything the thief signed. A machine that installed a thief's
update must be reinstalled by hand: what is installed brings its own
updater, and nothing can constrain what an installer running as the
system account does ([The spare key](#the-spare-key)). A taken-over GitHub
account or repository alone is not enough. The Authenticode check is
built in and switched on together with release signing
([The Authenticode check](#the-authenticode-check)).

## One program, the only one on the network

`tsubame-update.exe`, a separate program in the installation directory.
No other program of tsubame makes a network connection, and none of them
starts the updater or links its code (the settings program reads the
updater's status file itself and starts its task through Windows). CI backs
this up: its import check
([`scripts/check-pe-imports.py`](../scripts/check-pe-imports.py)) fails any
program in the package that imports a networking DLL or contains the name
of one (or of Windows' HTTP objects, or the class id of WinHTTP's or BITS's)
in its bytes, which catches loading one by name at run time too. The
updater's exception is by file name and covers both the import and the
byte scan, for `winhttp` only; it may also import `bcrypt`, `crypt32` and
`wintrust` (hashes and RSA, the Authenticode check), which no other
program may. It is a tripwire, not a proof: a name put together at run
time, a class that is not on its list, or a file path naming a share on
another machine, would pass it (security review of 2026-12-12).

It uses WinHTTP (part of Windows: TLS, certificate validation and the
system's proxy settings are Windows', no TLS library of tsubame's) and
Windows' cryptography (CNG) to check signatures and hashes, so it adds no
dependency for either: the crate uses only `windows-sys`, like the rest of
tsubame.

```text
tsubame-update scheduled             the scheduled task's run (the local
                                     system account only): check, download,
                                     install
tsubame-update check                 check only, by anyone (an administrator,
                                     CI): fetch and verify the manifest and
                                     say what would happen. It touches
                                     neither the download directory nor the
                                     request to check now, even as the system
                                     account: nothing is downloaded, logged or
                                     remembered, and it does not know the
                                     sequence number the task remembered
tsubame-update read-manifest <file>  read a manifest (no signature, no
                                     network): for the release workflow
tsubame-update verify-release <directory> <version> [--trial]
                                     what the updaters would do with a
                                     release's files in a directory, offline:
                                     the updater of <version> (the latest
                                     published) with this updater's keys and
                                     rules, and those before the bridge
                                     release with theirs. Signatures, the
                                     statement, the decision, each
                                     installer's size, SHA-256 and (when it
                                     is checked) Authenticode. For the
                                     release workflow
tsubame-update install-file <msi>    the local system account only: install
                                     a tsubame installer from a file as an
                                     update does once its download has
                                     checked out (no manifest, no network):
                                     for CI's test of an update replacing
                                     the running updater
```

**The scheduled task.** The installer registers `tsubame-update` with
Windows' `schtasks.exe` from
[`update-task.xml`](../packaging/windows/installer/update-task.xml): it
runs `tsubame-update.exe scheduled` as the local system account, once a
day at a time Windows picks at random in an eight-hour window from 9:00
(a different time every day), as soon as the computer is on if it was off
then, only when there is a network, never two at once, for at most two
hours. Its access list gives users the right to read and run it, nothing
else, and it takes no argument a user can set (security review, item 5).
An upgrade registers it again; uninstalling deletes it; a repair puts it
back. It runs as the system account because installing a per-machine MSI
needs an administrator, and a standard user would otherwise be asked for
an administrator's password at every update.

**Check now.** The settings program's *Updates* page sets the value
`CheckNow` in the key of the answer (below) and starts the task
(`schtasks /Run`, as any user may, with Windows' own `schtasks.exe` from
the system directory Windows names, not from the environment). The only
effect of `CheckNow` is to let that run go ahead after three failed
updates in a row; the updater deletes it. Nothing the user controls
reaches the system account.

**Not done (security review, item 6, optional):** running the download
and the checks under a restricted token, with only `msiexec` as the
system account. WinHTTP, CNG and the parsers run in the system account's
process. The parsers are small, strict and fuzzed, and read only what
TLS brought from GitHub (and the manifest only after its signature
checked).

## What it contacts, and what it sends

One project, GitHub Releases of this repository:

1. `https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update-2.json`
   and the same with `.sig` (the manifest and its signature, at most 16 and
   8 KiB: the updater stops reading beyond that). The updaters of v0.1.0
   to v0.4.0 read `tsubame-update.json` instead
   ([The CI key](#the-ci-key));
2. `tsubame-update-key.json` and its `.sig` from the same release (the
   statement naming the CI key, at most 4 and 8 KiB), on every check,
   whoever signed the manifest ([The CI key](#the-ci-key)); a release
   without a statement has neither, and that is no error;
3. only when there is a newer version: the installer the manifest names,
   `https://github.com/tattsun/tsubame/releases/download/v<version>/tsubame-<version>-x64.msi`
   (at most the size the manifest names).

GitHub answers each with a redirect, to a versioned URL on `github.com` and
then to `release-assets.githubusercontent.com` (the host observed on
2026-12-11). So the hosts are `github.com` and
`release-assets.githubusercontent.com`; an organisation's firewall needs
both. WinHTTP's own redirects are off: the updater follows at most five by
hand, and at every hop requires `https` on port 443 to one of those two
hosts, no user name in the address (security review, item 4), and at most
4,096 bytes for the address written out in full.

What it sends: HTTPS `GET` requests with a fixed `User-Agent:
tsubame-update/<version>`, no cookies, no query string of its own (the
asset host's redirect carries GitHub's), no identifier of the machine or
the user, nothing about the system. TLS 1.2 or 1.3; the system's proxy
settings. What GitHub learns: the machine's public IP address, the time,
and that some tsubame of that version checked. There is no other
telemetry. An interrupted download starts again from the beginning at the
next run.

## Authenticity

Two independent checks, either of which alone stops a forged installer
once releases are signed:

1. **A signed manifest.** `tsubame-update-2.json` names the version, the
   oldest version it may be installed over, and for each installer its
   URL, size and SHA-256. `tsubame-update-2.json.sig` is an OpenSSH file
   signature of the manifest's exact bytes, RSA with SHA-512 (below), made
   by the owner by hand ([release.md](release.md#owner-signed-releases)),
   or, once it is set up, by the CI key in the release workflow
   ([The CI key](#the-ci-key)). The owner's two public keys are compiled
   into the updater; the CI key is named by a statement the owner signs. The installer is
   downloaded to a directory only the system account and administrators
   can open, and installed only if its size and SHA-256 are the
   manifest's.
2. **The installer's Authenticode signature**, once there is a
   code-signing certificate ([release.md](release.md#signing)): valid,
   timestamped, and with the publisher's name compiled into the updater
   of every signed release ([below](#the-authenticode-check)), which the
   main key cannot change. Not checked while releases are unsigned (the
   start of this document says what that leaves). The updaters of the
   unsigned versions, built without a name, take it from the signed
   manifest: for them the two checks are not independent until they have
   updated to a signed release.

The manifest's version must be higher than the installed one: an attacker
who can replay an old manifest can at worst keep machines where they are,
not take them back. The manifest carries a sequence number the updater
remembers, so an older manifest is never acted on after a newer one.
Manifests do not expire, so a taken-over account can keep machines where
they are by removing the release or keeping an old signed one as the
latest; an expiry date in the manifest would be the remedy, not built.

### Verify, then read

The updater checks the signature over the manifest's exact bytes before it
reads a byte of them as JSON, and caps both before reading (security
review, item 3). The signature's reader
([`sshsig.rs`](../crates/tsubame-update/src/sshsig.rs)), the strict JSON
reader under the manifest's ([`json.rs`](../crates/tsubame-update/src/json.rs),
[`manifest.rs`](../crates/tsubame-update/src/manifest.rs)) and the reader of
redirect addresses ([`url.rs`](../crates/tsubame-update/src/url.rs)) and
the statement naming the CI key
([`statement.rs`](../crates/tsubame-update/src/statement.rs)) are fuzzed
like the engine's parsers (`update_signature`, `update_manifest`,
`update_address`, `update_statement` in [fuzz/](../fuzz/README.md)). The
signatures are also tested against signatures `ssh-keygen` makes, with
keys made in the test, verified by Windows' cryptography on Windows: a
manifest by either key, and a statement by either key naming a CI key
that signs the manifest. The statement is verified the same way before
it is read.

### The manifest

Written by the release workflow
([`scripts/release-manifest.py`](../scripts/release-manifest.py)), read back
by that release's own updater before the draft is made, signed by the
owner. The release has it under both names, `tsubame-update.json` and
`tsubame-update-2.json`, with the same bytes and one signature uploaded
under both ([The CI key](#the-ci-key)):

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

- `product`: `tsubame`. A trial's or a rehearsal's manifest says
  `tsubame-trial`, which every updater refuses ([The CI key](#the-ci-key),
  "Trials").
- `sequence`: the time the release workflow wrote it, in seconds since
  1970, so it grows with every release. The signing scripts refuse one
  that is not between a day before the release's date on GitHub (the
  date of its tagged commit, which comes before the draft) and now, or not
  above the sequence of the manifest published last. The updater never
  acts on a manifest older than the one it remembers, remembers a number
  never lower than before, and never more than a day past its own clock:
  a manifest with a sequence far in the future (a mistake, or a stolen
  key) is acted on, but cannot hold back the real ones for years.
- `minimum_version`: an older installation does not update itself to this
  one and says so ("install it by hand").
- `installers`: one per architecture (`x64`, later `arm64`), each named
  `tsubame-<version>-<arch>.msi` at exactly that release's address; the
  updater refuses any other name or address, so a signed manifest cannot
  point it anywhere else.
- `authenticode`: whether the installer's Authenticode signature must be
  checked, and `publisher`: by whom ([below](#the-authenticode-check));
  empty, and only empty, while releases are unsigned.
- `keys`: the fingerprints of the keys the offered version trusts
  ([Replacing keys](#replacing-keys-from-the-updaters-first-version)).

Members it does not know are ignored, so a later format can add some;
duplicate names, numbers that are not whole and non-negative, and more
than 16 objects or arrays inside each other are refused.

### The download directory

`updates` in the installation directory (`C:\Program Files\tsubame\updates`),
not `%ProgramData%` as first designed: standard users can create folders
in `%ProgramData%`, so a user who made `%ProgramData%\tsubame\updates`
first, open to all or as a junction, could swap the installer between its
check and its installation (security review, item 1). Nothing but
administrators can create anything in the installation directory. The
updater (as the scheduled task, the system account; a `check` does not
touch the directory) still makes sure, at every run: the directory is no
reparse point, its owner is the system account or administrators, and its
access list is set again, protected, to the system account and
administrators, nothing for anyone else, handed down to what is made in
it. So no user can open, and so hold or lock, any file the updater uses
(review of the updater, finding 3): not the lock, the state, the log, or
an installer. Files it opens there it opens without following links. It
holds a lock file while it runs (a file, not a named object, which anyone
could take first); a lock it cannot take is logged with Windows' error
code.

The installer is downloaded as `<name>.part`, hashed as it arrives, checked
for its size and SHA-256, renamed, then opened again without write or
delete sharing and hashed again; that handle is held until `msiexec` has
finished, so nothing can change the file between the check and the
installation. `msiexec /i <file> /qn /norestart`, with its log in
`updates\install.log` (the same directory, the same protection). The
installer and partial downloads are deleted afterwards.

What the updater keeps there, for the system account and administrators
only: `state.txt` (the last manifest's sequence number, the highest
serial of a statement naming the CI key it has seen, as `key-serial`,
failed updates in a row, when the last check ended and what it found;
versions before the bridge release skip the `key-serial` line) and
`update.log` (a
line per step, started again past 256 KiB). A `state.txt` that is there
but cannot be read whole ends the run as broken (said in the settings):
starting afresh would forget the sequence number and the serial; an administrator
deletes the file to start afresh. The one file users may read is
`status.txt`, written with an access list of its own (system account and
administrators all, users read): when the last check ended, what it found
in a word, the version and the sentence, which the settings program
shows. Nothing the updater decides by is in it, and a user holding it
open stops only its update (logged). The sequence number is kept here and
not in the registry (security review, item 2): `HKLM\SOFTWARE\tsubame`
goes when an upgrade removes the older version, and users may set values
in the key of the answer. An upgrade leaves the directory alone (its files
are not the package's); uninstalling removes it with the installation
directory.

A download that is refused once it is complete (a wrong size or SHA-256,
an installer not in the release, or, once releases are signed, its
Authenticode signature) counts like a failed installation: after three in
a row, the daily run waits for *Check now* instead of downloading the
same installer every day. A connection that fails does not count.

### The Authenticode check

Built in, switched off while releases are unsigned. When on, the
installer must have a valid Authenticode signature (WinVerifyTrust; no
revocation check over the network: the updater connects to nothing but
GitHub), with a timestamp, whose certificate's name (its CN) is exactly
the publisher's name the updater was built with (`TSUBAME_PUBLISHER`):
with signing on, the release workflow builds the updater with the
repository variable `PUBLISHER_NAME` and fails if the updater it releases
does not contain it. So a stolen main key and any valid code-signing
certificate in another name do not pass. The manifest's `publisher`
(which the release workflow writes from the same variable when it signs,
and the manifest's signature covers) counts only:

- for an updater built without a name: the unsigned versions, which
  check the first signed installers against it (for them, that check
  stands or falls with the manifest key);
- when the spare key signed the manifest and it names one: a certificate
  under a new name (another signing service, a renamed organisation),
  which only the key kept apart can bring in.

A manifest that asks for the check with no name either way is refused
before anything is downloaded. Two points to settle before signing is switched on (does
WinVerifyTrust report an RFC 3161 timestamp as the check expects, and
whether to pin more than the name) are in
[release.md](release.md#before-switching-on-the-updaters-authenticode-check).

It is on when either says so, and neither can switch the other off:

- `REQUIRE_AUTHENTICODE` in
  [`lib.rs`](../crates/tsubame-update/src/lib.rs), compiled in: switched
  to `true` by the reviewed change that turns `SIGNING` on in the release
  workflow. The release workflow fails when the two disagree. An updater
  built with it on checks every installer, whatever a manifest says.
- `"authenticode": true` in the manifest, with `publisher`, covered by the
  owner's signature: the release workflow writes them whenever it signs.
  So updaters of the unsigned versions check the signature of the first
  signed installer, and of every one after, against the name the owner
  signed; once updated, against the name built in.

Only a reviewed change of the source, or the owner's key, can turn it off,
and only for versions to come.

### Where the manifest key lives

Decided by the owner (2026-12-12): in
the owner's password manager, used through its SSH agent, by hand on the
owner's own machine at each release, with the password manager asking for
approval every time the key is used. Never in CI, a repository secret or a
cloud service the workflow can reach. When the number of users grows, the
key moves to hardware keys (below, replacing keys). The trade-off accepted
for now: a key in a password manager can be exported, so it is only as
safe as the owner's machine and the vault (its account and recovery, every
device it is unlocked on). Malware on that machine can ask the agent to
sign while the vault is unlocked (the approval prompt is what stands in
the way), and whoever gets the vault gets the key itself; a hardware key
gives neither. It is still far safer than a key the release workflow could
use, which would make a compromised GitHub account enough.

Signing a release: the owner runs
[`scripts/sign-update-manifest.ps1`](../scripts/sign-update-manifest.ps1)
(or `.sh`) on their own machine. It downloads the draft release's
manifest, installers and checksums, checks them against the commit the
owner's own clone has for the tag, which must be checked out (sizes,
SHA-256, `gh attestation verify` of the installers and the manifest
against the release workflow at that commit, from that commit, for the
tag; the keys, minimum version, Authenticode and publisher the manifest
names; its sequence number), shows the manifest with the commit, signs
it with
`ssh-keygen -Y sign -n tsubame-update -f <public key file> tsubame-update.json`
(given the public key, `ssh-keygen` has the agent sign), verifies the
signature and uploads the `.sig`; then the owner publishes the release
([release.md](release.md#owner-signed-releases)). A release without the
signature is not offered by the updater. When the updater of the tag's
commit reads `tsubame-update-2.json` and the commit has no
`packaging/update/bridge.txt` (the bridge release and those before it),
the draft has the manifest under both names, the same bytes: the script
checks that, and uploads the one signature as `tsubame-update.json.sig`
and `tsubame-update-2.json.sig`. With `bridge.txt`, the draft's
`tsubame-update.json` and `.sig` are the bridge release's, frozen: the
script checks them against the SHA-256 it pins, and signs
`tsubame-update-2.json` alone.

**Changed by the owner on 2026-12-17 (TSU-121):** routine releases are to
be signed in CI, by a CI key of their own kept in the `release`
environment's secrets, after the owner's approval of the run
([release-ci.md](release-ci.md)). The main key stays where it is, never in
CI: it signs the statement that names the CI key, and the manifests that
the CI key may not sign (below).

### The CI key

Built into the updater from the bridge release on: v0.5.0, the first
release with this code, published on 2026-12-18 and still signed by the
owner. The owner has made the CI key, and the statement names it
(serial 1). `packaging/update/bridge.txt` pins the bridge release, so the
release workflow signs with the CI key from the next release on
([release-ci.md](release-ci.md#the-order-of-releases)).

**The files.** The updater reads `tsubame-update-2.json`, which has the
form of `tsubame-update.json` (format 1); only the name is new. The
updaters of v0.1.0 to v0.4.0 read `tsubame-update.json` and trust no CI
key. So from the first CI-signed release on, every release carries
v0.5.0's own `tsubame-update.json` and `.sig`, frozen, with the SHA-256
that `bridge.txt` pins: the older updaters install v0.5.0 from it, and
its updater takes the latest release from `tsubame-update-2.json` the
next day. Up to v0.5.0 the two names have the same bytes and the owner's
one signature.

**The statement**, `tsubame-update-key.json` in the release
([`statement.rs`](../crates/tsubame-update/src/statement.rs)):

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

with `tsubame-update-key.json.sig`, an OpenSSH file signature of its exact
bytes by the main key or the spare, in a namespace of its own,
`tsubame-update-key`: a manifest signature (namespace `tsubame-update`)
never passes for a statement, nor a statement's for a manifest. `"key":
""` names no CI key. The owner makes it with
[`scripts/sign-ci-key.ps1`](../scripts/sign-ci-key.ps1) (or `.sh`), which
takes the next serial after the one in `packaging/update/ci-key.json`,
checks that the CI key is RSA 4096 and not one of the owner's two, signs
through the agent and verifies the result. The repository keeps the
statement there (serial 1, signed by the main key on 2026-12-18), and
the release workflow attaches it to every release.

**What the updater does.** On every check it fetches the statement with
the manifest, if the release has one, and verifies its signature with the
two keys (namespace `tsubame-update-key`) before reading it. It refuses
the statement if its serial is below the highest it has seen
(`key-serial` in `state.txt`) or below the serial it was built with
(`CI_KEY_SERIAL_FLOOR` in [`keys.rs`](../crates/tsubame-update/src/keys.rs),
the serial of the repository's statement, checked by the tests).

- If the manifest's signature is by one of the two keys compiled in, the
  manifest is checked as before and needs no statement. A statement
  beside it that verifies and is not older is still remembered. One that
  does not is ignored, since the manifest does not depend on it.
- Otherwise the manifest's signer must have the fingerprint the statement
  names, be an RSA 4096 key, and its signature must verify (namespace
  `tsubame-update`). Only then is the manifest read. Without a statement,
  or with one that is refused, the manifest is refused.

The statement's serial is remembered whenever its signature checked and
it was not older, whoever signed the manifest, and also when the manifest
is then refused. So a statement that revokes a key takes effect with the
first check that sees it, in a release the owner signed as much as in one
the CI key signed, without waiting for a release that raises
`CI_KEY_SERIAL_FLOOR`.

**What the CI key cannot do.** A manifest it signs may not change keys:
its `keys` must be the ones compiled in (refused otherwise: "the manifest
changes keys but was signed by the CI key"). Like the main key, it cannot
replace the publisher's name built in for the Authenticode check; only the
spare can ([The Authenticode check](#the-authenticode-check)). What it
can do is what the main key can do for a routine release: name an
installer, which then runs as the system account. Alone it is useless,
because updaters fetch only from this repository's releases.

**Revoking it.** The owner removes or replaces the CI key in the
`release` environment, and signs a statement with the next serial naming
the new key or none, by hand with the main key. It is committed and
uploaded to the latest release at once, whoever signed that release's
manifest. Every updater from the bridge release on fetches it with its
next check (once a day) and refuses anything the old key signed from then
on, with any statement before it. A machine that installs a
thief's update before it reads the new statement is the thief's, as with
any key. After a change of the main key, the statement must be signed
again by the new one, since the new updaters no longer trust the old.

**Checking a release before it is published:** `tsubame-update
verify-release` runs the release's own updater on the signed files,
offline: the new manifest as the latest published version's updater would
read it, the statement, and the frozen `tsubame-update.json` as the
updaters before the bridge read it. The release workflow runs it before
publishing ([release-ci.md](release-ci.md), `windows-verify`).

**Trials.** A trial or a rehearsal of the release workflow writes its
manifest with `"product": "tsubame-trial"`. Every updater refuses that,
from the first version on (each requires `"product": "tsubame"`), so a
trial's manifest is useless in a release even though the CI key signed
it, and its installer cannot be offered with it. `verify-release
--trial` reads such a manifest, and only such a one: it checks the
trial's statement, CI key and signature as the updaters would, without
the manifest being one they would install from.

### The algorithm and the format

The password manager's agent can sign
with Ed25519 or with RSA (SHA-256 or SHA-512). The updater checks
signatures with Windows' own cryptography (CNG) and no new dependency,
which settles it:

- **RSA, 4096 bits, `rsa-sha2-512`: the one used.** `ssh-keygen -Y sign`
  with an RSA key signs `rsa-sha2-512` over SHA-512 (verified here with
  OpenSSH 10.2 on 2026-12-12: a 4096-bit key, the signature's fields
  decoded; the same through an SSH agent). CNG verifies such a signature
  on every supported Windows: `BCryptVerifySignature` on a
  `BCRYPT_RSA_ALGORITHM` key with PKCS #1 v1.5 padding and SHA-512, run
  by the tests on Windows in CI. The updater accepts `rsa-sha2-512` only, not `rsa-sha2-256`
  or `ssh-rsa` (SHA-1), and RSA keys of 4096 bits only.
- **Ed25519: not used.** CNG has no EdDSA: Microsoft's list of CNG
  algorithm identifiers (read 2026-12-12) has RSA, DSA, ECDSA on the NIST
  curves and ML-DSA for signatures, nothing for Ed25519. The updater
  would have to carry its own Ed25519 code, a new dependency in the one
  program that handles what comes from the network.
- **The format: OpenSSH's file signature** (`SSHSIG`,
  [PROTOCOL.sshsig](https://github.com/openssh/openssh-portable/blob/master/PROTOCOL.sshsig);
  read). The updater reads the blob (`SSHSIG`, version 1, the public key,
  the namespace, a reserved field, the hash algorithm, the signature) and
  requires: the public key to be one it trusts; the namespace
  `tsubame-update`, so that a signature the key made for anything else (a
  git commit, say) is refused; the hash algorithm `sha512`; the signature
  algorithm `rsa-sha2-512`. It then verifies the signature over what
  OpenSSH signs: the `SSHSIG` preamble, the namespace, the reserved field,
  the hash algorithm and the manifest's SHA-512. A small parser of
  untrusted bytes, tested against signatures made by `ssh-keygen` and
  fuzzed like the engine's parsers.

### The spare key

A second RSA key, made apart from the first and never
kept in the same vault: in a different password manager account, or
offline (an encrypted file on a medium in a safe, its passphrase stored
separately). Its public key is compiled into the updater from the first
version. It signs nothing but key changes.

### Replacing keys, from the updater's first version

The first released updater already:

- trusts two public keys, the signing key and the spare, and acts on a
  manifest signed by either;
- reads a `keys` field in the manifest: the public keys the offered
  version trusts. If it differs from the updater's own, the manifest must
  be signed by a key the updater trusts now, and a manifest that names a
  different spare must be signed by the spare. That rule stops a manifest
  from declaring a different spare; it cannot stop what the installer
  installs. A thief with the signing key can sign a manifest that names
  the spare unchanged and offer an installer whose updater trusts other
  keys, or that installs anything at all, as the system account;
- after installing such a version, trusts the new keys only (they come
  compiled into the new updater, and the manifest's `keys` field says the
  same).

A lost signing key: the spare signs an update that brings a new signing
key. A stolen one: the same, as soon as it is known, and it helps on the
machines that receive the spare-signed change before they install
anything the thief signed. Until then the thief can sign updates, which
only the approval prompt and the vault's own protection prevent, the
accepted risk above; a machine that installed a thief's update must be
reinstalled by hand. A thief's manifest can also carry a sequence number
ahead of the real ones; the updater remembers at most a day past its own
clock ([The manifest](#the-manifest)), so the spare-signed manifest that
follows needs only a sequence at least as high as the thief's last
one that machines remembered, which its time of writing gives a day
later. Moving to hardware keys is an
ordinary key change, signed by a key the updaters trust now (the signing
scripts take it from the release published last,
[release.md](release.md#owner-signed-releases)): the current signing key
if the spare stays, the current spare if it moves too. If the hardware keys hold
RSA keys usable through an SSH agent the format stays; otherwise the
updater that brings them also brings their format.

### A compromised release account

Whoever takes over the GitHub account
or the repository can publish a release and, with code signing done by the
release workflow (Azure's signing service signs whatever the workflow
asks), even a correctly signed installer. That is exactly what the
manifest key is for: it is on the owner's machine, never where the
workflow or the repository can reach it, and without its signature no
updater installs anything. They could still offer a forged installer to
people who download it by hand, which is why the release page and
`SHA256SUMS` are not the root of trust for the updater.

Not adopted: verifying GitHub's attestations in the updater. They prove
which workflow built a file, which a compromised repository can also make
true, and checking them would bring Sigstore's client into the updater.

## Installing while the text service is loaded

The updater runs the installer silently (`msiexec /i <file> /qn /norestart`,
with a log in `updates\install.log`). What happens to programs
that have the text service loaded is the installer's ordinary upgrade
([installer.md](installer.md#upgrading-while-tsubame-is-in-use)): nothing is
closed but tsubame's own engine host, no restart is asked for, programs
already running keep the old text service (talking to the new host) until
they are restarted, files still loaded are deleted when Windows next
starts. The updater itself is one of those: the upgrade sets the running
`tsubame-update.exe` aside and puts the new one in its place, and the
running one writes the result when `msiexec` returns. CI tests the upgrade
on every change (with programs holding the text service), and the updater's
task and checks on the installed package; on `main`, for releases and when
started by hand, an update from a file by the installed updater, run by its
own task: the installer held while `msiexec` reads it, the running updater
set aside, the task registered again while it runs
([installer.md](installer.md#what-ci-checks)). That run uses
`tsubame-update.exe install-file <msi>`, which the system account alone
may run and which does what an update does once its download has checked
out; it can do nothing an administrator cannot do with `msiexec`, and the
task never passes it.

What the user is told: the settings program's *Updates* page shows the
installed version, who decides (the answer, a policy, or nobody yet), when
the last check ended and what it found, in Japanese, from the updater's
`status.txt` (which has the outcome as a word for that); after an update
"<version> に更新しました。開いていたプログラムは、起動し直すと新しい
バージョンを使います。" (updated; programs that were open use it after
they are restarted). Under the installed version the page names the
programs that still run an earlier version (TSU-96): 「次のアプリでは前の
バージョンの tsubame が動いています: <names>」 and
「アプリを開き直すと新しいバージョンになります。」. The window asks
Windows' Restart Manager which programs have one of the text services an
update set aside loaded (`x64\` and `x86\tsubame_tsf.dll.old-*`; it asks
nothing when there are none, which is the case until an update and again
after a restart) and keeps only this user's programs in this session (same
session, same user's token, started before the question was asked). A
program run as administrator is left out: an ordinary settings window
cannot read whose it is. The
names are those in the programs' version information (the file's name
without `.exe` where it has none), never window titles, which can show
what the user is working on. Nothing is stored or sent: the page asks
again each time it refreshes (every 2 seconds while the window is open), so
a program the user restarts leaves the list. The text service tells the
user too, without interrupting typing: an application that runs an older
version than the host has two lines under its first list
([windows-frontend.md](windows-frontend.md#candidate-window)). Text
services of v0.1.0 to v0.3.0 were made before that note and show nothing,
so the page is what tells users of those.

If the installation fails, Windows Installer rolls back to the version that
was there; the updater logs the failure, tries again the next day, and
after three failures in a row only on *Check now*.

## The question, and where the answer goes

Asked by the installer, on its first page
([installer.md](installer.md#the-pages)): *Check for updates
automatically* (*更新を自動で確認する*), ticked, under the terms of use, with
what it means: once a day tsubame asks github.com whether there is a newer
version and installs it; nothing that identifies the computer or the user
is sent; it applies to everyone on the computer and can be changed later
in the settings. (The owner moved the question there from the first start,
TSU-61.)

- An administrator who installs silently answers on the command line:
  `msiexec /i tsubame.msi /qn UPDATES=1` (or `0`).
- Only when nobody answered (a silent installation without `UPDATES`)
  does tsubame ask, in the welcome window the text service already opens
  the first time a user types with tsubame: "Update tsubame automatically?
  It checks github.com once a day; nothing else is sent." Yes is selected.
  Closing the window without answering asks again at the next start.
  **Not built yet** (left out of TSU-65): until it is, such an
  installation stays off the network until someone switches updates on in
  the settings, whose *Updates* page says that nobody has answered.
- Until there is an answer, the updater does not touch the network
  (checked by CI: the task, started by a standard user, ends at once and
  makes nothing).
- The answer is the machine's (one installation, one update setting): the
  value `Automatic` (a DWORD, `1` or `0`; absent: no answer) in
  `HKLM\SOFTWARE\tsubame\Update`. The installer creates that key with an
  access list of its own that inherits nothing: the system account and
  administrators have it all; users may read it and set its values, not
  make subkeys or links in it or change the access list (`KEY_READ` and
  `KEY_SET_VALUE`). Reading is `KEY_READ`, not `KEY_QUERY_VALUE` alone as
  the first security review suggested, so that whatever opens the key for
  reading the usual way can read it, the installer's pages included,
  which run as the user even in an elevated installation; the rights
  added only read. Anything but a DWORD of 0 or 1 is no answer. Besides
  `Automatic`, the updater reads one value there, `CheckNow` (a DWORD of
  1: a user pressed *Check now*), which only lets that run go ahead after
  three failed updates, and which it deletes (security review, item
  2: values of the expected kind and size, anything else ignored). (An
  earlier version of this design also kept `AskedAt`; nothing needs it.)
- Upgrades keep it. The older version's removal, inside the upgrade,
  removes `HKLM\SOFTWARE\tsubame`; the new installation reads the answer
  before that and writes it again, unless `UPDATES` or the first page
  gives another. The box on the first page shows the machine's answer.
  Uninstalling removes it. So nothing else the updater keeps may live
  under `HKLM\SOFTWARE\tsubame`: what must survive an upgrade (the last
  manifest's sequence number) is in the download directory
  ([above](#the-download-directory)).
- Any user can change it later in the settings program (*Updates*), which
  writes the value as that user.

## Switching it off

- **In the settings**: *Updates* → off. The scheduled task stays and exits
  at once.
- **By policy**: `HKLM\SOFTWARE\Policies\tsubame\Updates` (DWORD): `0` off,
  `1` on; the settings program shows the switch greyed out and says the
  organisation's policy decides. Read before any network access. An ADMX
  template for Group Policy and Intune is still to come.
- **At installation**: the box on the installer's first page, or
  `UPDATES=0`, as above.

## Dictionary, postal codes and the model

All three are in the installer, and the model is pinned twice (by
`models.lock` and by the inference program, which refuses any other file):

- **The model** changes only with a program release, because the program
  pins it.
- **The dictionary**, including the postal codes (Japan Post publishes a
  new edition every month), changes with a program release too, at first.
  One signed path, and the installer already replaces a dictionary the
  engine host has open.
- Later, if program releases become rarer than monthly, the manifest can
  name a data file (a new `tsubame.dic`) that the updater downloads,
  checks the same way and puts beside the old one, and the host switches
  to at its next start. That needs a change in the host (which file to
  open) and no network code in it.

Every update downloads the whole installer, about 90 MB with the model.
Smaller updates (an installer without the model for machines that have
it, or MSI patches) are possible and not worth their complexity until
there is a reason.

## The Store

[msix.md](msix.md) found that an MSIX package cannot carry a text
service, so a Store listing of tsubame would be the MSI, submitted as a
Win32 application. For those, Microsoft states (2026-08-24): "The Store
allows existing users to install in-app updates through your app, if your
installer supports it. The Store does not provide these updates
automatically or manually to existing users."
([Publish update to your MSI/EXE app](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msi/publish-update-to-your-app-on-store)).
So *Store installations are updated by the Store* could not hold. Decided
instead (2026-12-12): the Store lists the same MSI, and this updater
updates it, with the same question. The difference between the Store
version and the other is only where people find it. (Microsoft's update orchestration platform for Windows 11,
generally available since August 2026, can schedule an application's own
updater but still runs the application's own download.) Store policy also
requires the MSI to be signed with a certificate from Microsoft's Trusted
Root Program and served from a versioned URL whose file never changes;
the release workflow's files meet the second.

## macOS

**The first macOS beta has no updater** (the owner's decision,
2026-12-17, TSU-85). A newer version is installed by opening its package,
`tsubame-<version>-macos-arm64.pkg`, from the release page. It installs
over the older one in `/Library`, keeps every user's words and what was
learned (`~/Library/Application Support/tsubame`), and is used after the
user logs out and in ([macos-installer.md](macos-installer.md)); CI
installs the package over an earlier copy every night. People learn of a
new version from the version under the official site's download button,
from GitHub (Watch → Custom → Releases on the repository, which needs a
GitHub account), and, once the settings app (TSU-84) is in, from its
page that shows the version and how to install a new one. So no program of tsubame on macOS
uses the network: the import check refuses networking in every program
of the bundle ([macos-frontend.md](macos-frontend.md)).

Why the design above was not ported for the beta. A port would need:

* **A program of its own, on the network.** As on Windows, the only one,
  outside the input method and the host. This one uses WinHTTP; on macOS
  that is `URLSession`, so a Swift program in the bundle, with its own
  entry in the import check, the only one allowed to name networking.
* **A manifest of its own.** The updaters already installed on Windows
  refuse a manifest that names any other installer than
  `tsubame-<version>-x64.msi` or `-arm64.msi`
  ([`manifest.rs`](../crates/tsubame-update/src/manifest.rs)), so an entry
  for the Mac package in the Windows manifest would stop every Windows
  update. A second manifest, signed with the same keys, would also be
  written in a different place: the signed package's size and SHA-256
  exist only after `macos-sign` has signed and notarized it, so a job
  after it would write the manifest, and the CI key sign it, in a job
  that builds nothing.
* **Root, to install.** The package installs into `/Library`, as root. On
  Windows the system account's scheduled task installs; on macOS that
  would be a launch daemon running as root, which installs what it
  downloaded. The review that asked for an updater (TSU-85, W4) asked for
  no privileged helper of its own: Sparkle's CVE-2025-10015 and
  CVE-2025-10016 were in such helpers. Asking for an administrator each
  time fails for standard users (decision 6 below).
* **The question.** Installer's pages show text only. A package could
  offer updates only as a choice on its Customize page, which tsubame's
  package does not show, so the question would move to the settings app.
* **A security review of its own**, as this updater had before its first
  release.

What would change this: the follow-up after the beta (proposed in
TSU-85), which ports the design with those parts. Until then a person on
a Mac with an old version keeps it until they install a new one, and
nothing on the Mac tells them that a new one is out.

## Decisions for the owner

All decided by the owner on 2026-12-12: as recommended, except the
manifest key, which starts in a password manager rather than on hardware
keys.

1. **The Store.** Decided: the same MSI is listed in the Store, and this
   updater updates it, asking the same question. This replaces "Store
   installations are updated by the Store".
2. **Where updates come from.** Decided: GitHub Releases of this
   repository (no other service to run or secure). Not chosen: a domain of
   the project in front of it (one host name for firewalls, but another
   account that can be taken over).
3. **The manifest key.** Decided: a key in the owner's password manager,
   signing by hand through its SSH agent with approval every time; hardware
   keys when the number of users grows; never in CI. Above: RSA 4096 with
   `rsa-sha2-512` in OpenSSH's signature format, a spare key kept apart,
   key replacement from the first version. Changed by the owner on
   2026-12-17 for routine releases: they are to be signed in CI by a CI
   key of their own, which a statement by the main key names
   ([The CI key](#the-ci-key)); the main key itself stays out of CI.
4. **Whose answer counts.** Decided: the machine's, from whoever answers
   first (since TSU-61 usually whoever installs), changeable by any user,
   overridden by policy. (Per user does not
   fit a per-machine installation: one user's "no" would not stop another's
   "yes".)
5. **No answer.** Decided: no network until answered, asked again at the
   next start. Later (TSU-61): asked by the installer, so only a silent
   installation without `UPDATES` leaves it unanswered.
6. **How it installs.** Decided: the system account's scheduled task.
   (Asking for an administrator each time fails for standard users and
   teaches people to click through consent prompts.)
7. **Data updates.** Decided: with program releases, at least monthly for
   the postal codes; data-only updates when that becomes a burden.
8. **How often it checks.** Decided: once a day.
