# Updates

`tsubame-update.exe` ([`crates/tsubame-update`](../crates/tsubame-update))
updates tsubame from this repository's releases on GitHub. This document
is its design, as built (TSU-65), with the decisions it depends on at the
end, all decided on 2026-12-12. No release has been published yet, so it
has nothing to update to: until the first one with a signed manifest it
says "no release offers updates yet".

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
it ([Authenticity](#authenticity)); the manifest offers a higher version
than the installed one and a sequence number no older than the last one
seen; and the downloaded installer has exactly the size and SHA-256 the
manifest names. It does **not** check the installer's Authenticode
signature, because there is none: the installer is unsigned, and Windows
shows "unknown publisher" to a person who opens it. So for these releases
the owner's manifest key is the only thing that stands between GitHub and
every machine with updates on: whoever has that key can install anything,
as the system account, until the spare key replaces it
([The spare key](#the-spare-key)). A taken-over GitHub account or
repository alone is not enough. The Authenticode check is built in and
switched on together with release signing
([The Authenticode check](#the-authenticode-check)).

## One program, the only one on the network

`tsubame-update.exe`, a separate program in the installation directory.
No other program of tsubame makes a network connection, and none of them
starts the updater or links its code (the settings program reads the
updater's state file itself and starts its task through Windows). CI backs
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
tsubame-update check                 check only, by an administrator or for
                                     CI: fetch and verify the manifest and say
                                     what would happen; nothing is downloaded
                                     or remembered
tsubame-update read-manifest <file>  read a manifest (no signature, no
                                     network): for the release workflow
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
(`schtasks /Run`, as any user may). The only effect of `CheckNow` is to
let that run go ahead after three failed installations in a row; the
updater deletes it. Nothing the user controls reaches the system account.

**Not done (security review, item 6, optional):** running the download
and the checks under a restricted token, with only `msiexec` as the
system account. WinHTTP, CNG and the parsers run in the system account's
process. The parsers are small, strict and fuzzed, and read only what
TLS brought from GitHub (and the manifest only after its signature
checked).

## What it contacts, and what it sends

One project, GitHub Releases of this repository:

1. `https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update.json`
   and the same with `.sig` (the manifest and its signature, at most 16 and
   8 KiB: the updater stops reading beyond that);
2. only when there is a newer version: the installer the manifest names,
   `https://github.com/tattsun/tsubame/releases/download/v<version>/tsubame-<version>-x64.msi`
   (at most the size the manifest names).

GitHub answers each with a redirect, to a versioned URL on `github.com` and
then to `release-assets.githubusercontent.com` (the host observed on
2026-12-11). So the hosts are `github.com` and
`release-assets.githubusercontent.com`; an organisation's firewall needs
both. WinHTTP's own redirects are off: the updater follows at most five by
hand, and at every hop requires `https` on port 443 to one of those two
hosts, no user name in the address (security review, item 4).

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

1. **A signed manifest.** `tsubame-update.json` names the version, the
   oldest version it may be installed over, and for each installer its
   URL, size and SHA-256. `tsubame-update.json.sig` is an OpenSSH file
   signature of the manifest's exact bytes, RSA with SHA-512 (below), made
   by the owner by hand ([release.md](release.md#publishing-a-release)).
   The public keys are compiled into the updater. The installer is
   downloaded to a directory only the system account and administrators
   can write, and installed only if its size and SHA-256 are the
   manifest's.
2. **The installer's Authenticode signature**, once there is a
   code-signing certificate ([release.md](release.md#signing)): valid,
   timestamped, and with the publisher's name the updater was built with
   ([below](#the-authenticode-check)). Not checked while releases are
   unsigned (the start of this document says what that leaves).

The manifest's version must be higher than the installed one: an attacker
who can replay an old manifest can at worst keep machines where they are,
not take them back. The manifest carries a sequence number the updater
remembers, so an older manifest is never acted on after a newer one.

### Verify, then read

The updater checks the signature over the manifest's exact bytes before it
reads a byte of them as JSON, and caps both before reading (security
review, item 3). The signature's reader
([`sshsig.rs`](../crates/tsubame-update/src/sshsig.rs)), the strict JSON
reader under the manifest's ([`json.rs`](../crates/tsubame-update/src/json.rs),
[`manifest.rs`](../crates/tsubame-update/src/manifest.rs)) and the reader of
redirect addresses ([`url.rs`](../crates/tsubame-update/src/url.rs)) are
fuzzed like the engine's parsers (`update_signature`, `update_manifest`,
`update_address` in [fuzz/](../fuzz/README.md)). The signature is also
tested against signatures `ssh-keygen` makes, with keys made in the test,
verified by Windows' cryptography on Windows.

### The manifest

Written by the release workflow
([`scripts/release-manifest.py`](../scripts/release-manifest.py)), read back
by that release's own updater before the draft is made, signed by the
owner:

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
  "keys": {
    "signing": "SHA256:xWlOaXBk+4ZoxdlQeIsyRh2lU/XtdaZo87K3N4vY78I",
    "spare": "SHA256:2bsOnSEZBv0cKLwokN+elbFmilPMbbXwcfTIXdFZQBg"
  }
}
```

- `sequence`: grows with every manifest (the time it was written, in
  seconds).
- `minimum_version`: an older installation does not update itself to this
  one and says so ("install it by hand").
- `installers`: one per architecture (`x64`, later `arm64`), each named
  `tsubame-<version>-<arch>.msi` at exactly that release's address; the
  updater refuses any other name or address, so a signed manifest cannot
  point it anywhere else.
- `authenticode`: whether the installer's Authenticode signature must be
  checked ([below](#the-authenticode-check)).
- `keys`: the fingerprints of the keys the offered version trusts
  ([Replacing keys](#replacing-keys-from-the-updaters-first-version)).

Members it does not know are ignored, so a later format can add some;
duplicate names, numbers that are not whole and non-negative, and deeper
nesting than 16 levels are refused.

### The download directory

`updates` in the installation directory (`C:\Program Files\tsubame\updates`),
not `%ProgramData%` as first designed: standard users can create folders
in `%ProgramData%`, so a user who made `%ProgramData%\tsubame\updates`
first, open to all or as a junction, could swap the installer between its
check and its installation (security review, item 1). Nothing but
administrators can create anything in the installation directory. The
updater (as the system account) still makes sure, at every run: the
directory is no reparse point, its owner is the system account or
administrators, and its access list is set again, protected, to the system
account and administrators (all) and users (read). Files it opens there it
opens without following links. It holds a lock file while it runs.

The installer is downloaded as `<name>.part`, hashed as it arrives, checked
for its size and SHA-256, renamed, then opened again without write or
delete sharing and hashed again; that handle is held until `msiexec` has
finished, so nothing can change the file between the check and the
installation. `msiexec /i <file> /qn /norestart`, with its log in
`updates\install.log` (the same directory, the same protection). The
installer and partial downloads are deleted afterwards.

What the updater keeps there, readable by users: `state.txt` (the last
manifest's sequence number, failed installations in a row, when the last
check ended and what it found) and `update.log` (a line per step, started
again past 256 KiB). The sequence number is kept here and not in the
registry (security review, item 2): `HKLM\SOFTWARE\tsubame` goes when an
upgrade removes the older version, and users may set values in the key of
the answer. An upgrade leaves the directory alone (its files are not the
package's); uninstalling removes it with the installation directory.

### The Authenticode check

Built in, switched off while releases are unsigned. When on, the
installer must have a valid Authenticode signature (WinVerifyTrust; no
revocation check over the network: the updater connects to nothing but
GitHub), with a timestamp, by exactly the publisher's name the updater was
built with (`TSUBAME_PUBLISHER` at build time; the repository variable
`PUBLISHER_NAME`, which is not written in the repository).

It is on when either says so, and neither can switch the other off:

- `REQUIRE_AUTHENTICODE` in
  [`lib.rs`](../crates/tsubame-update/src/lib.rs), compiled in: switched
  to `true` by the reviewed change that turns `SIGNING` on in the release
  workflow. The release workflow fails when the two disagree, and when a
  signed release's updater was built without the publisher's name. An
  updater built with it on checks every installer, whatever a manifest
  says.
- `"authenticode": true` in the manifest, covered by the owner's signature:
  the release workflow writes it whenever it signs. So updaters of the
  unsigned versions check the signature of the first signed installer,
  and of every one after.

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
manifest, installers and checksums, checks them (sizes, SHA-256,
`gh attestation verify` against the release workflow and the tag, the
keys the manifest names), signs the manifest with
`ssh-keygen -Y sign -n tsubame-update -f <public key file> tsubame-update.json`
(given the public key, `ssh-keygen` has the agent sign), verifies the
signature and uploads the `.sig`; then the owner publishes the release
([release.md](release.md#publishing-a-release)). A release without the
signature is not offered by the updater.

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
  be signed by a key the updater trusts now, and a change that drops or
  replaces the spare must be signed by the spare. So a stolen signing key
  cannot remove the way back;
- after installing such a version, trusts the new keys only (they come
  compiled into the new updater, and the manifest's `keys` field says the
  same).

A lost signing key: the spare signs an update that brings a new signing
key. A stolen one: the same, as soon as it is known; until then the thief
can sign updates, which only the approval prompt and the vault's own
protection prevent, the accepted risk above. Moving to hardware keys is an
ordinary key change, signed by the current key: if the hardware keys hold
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
running one writes the result when `msiexec` returns. CI tests that path
on every change (with programs holding the text service), and the updater's
task and checks on the installed package ([installer.md](installer.md#what-ci-checks)).

What the user is told: the settings program's *Updates* page shows the
installed version, who decides (the answer, a policy, or nobody yet), when
the last check ended and what it found, in Japanese, from the updater's
`state.txt` (which has the outcome as a word for that); after an update
"<version> に更新しました。開いていたプログラムは、起動し直すと新しい
バージョンを使います。" (updated; programs that were open use it after
they are restarted). The text service shows nothing: an update must not
interrupt typing.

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
  three failed installations, and which it deletes (security review, item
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

Every update downloads the whole installer, about 120 MB with the model.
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
   key replacement from the first version.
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
