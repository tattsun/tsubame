# Updates: design

A design, not code. Nothing in tsubame updates itself yet. The decisions
it depends on are listed at the end, all decided on 2026-12-12.

Fixed by the owner and not reopened here: the installer bundles the model;
the neural lane is on from installation; automatic updates are asked about,
with yes as the default (by the installer since TSU-61, and at first start
only when nobody answered there); the engine, the engine host and the text
service contain no network code, ever. An earlier decision that
the Store updates Store installations met a fact found while writing this
([The Store](#the-store)); the owner replaced it on 2026-12-12: the Store
lists the same MSI, and this updater updates it.

## One program, the only one on the network

`tsubame-update.exe`, a separate program in the installation directory.
No other program of tsubame makes a network connection, and none of them
starts the updater or links its code. CI backs this up: its import check
([`scripts/check-pe-imports.py`](../scripts/check-pe-imports.py)) fails any
program in the package that imports a networking DLL or contains the name
of one (or of Windows' HTTP objects, or the class id of WinHTTP's or BITS's)
in its bytes, which catches loading one by name at run time too; the
updater gets an exception for `winhttp` by file name, and only it. It is a
tripwire, not a proof: a name put together at run time, a class that is
not on its list, or a file path naming a share on another machine, would
pass it (security review of 2026-12-12).

It uses WinHTTP (part of Windows: TLS, certificate validation and the
system's proxy settings are Windows', no TLS library of tsubame's) and
Windows' cryptography (CNG) to check signatures, so it adds no dependency
for either.

It runs as a scheduled task of the machine, as the local system account,
once a day at a random minute (a fresh installation waits a day), and when
a user presses *Check now* in the settings program (which asks the task to
run; the settings program itself stays off the network). It runs as the
system account because installing a per-machine MSI needs an
administrator, and a standard user would otherwise be asked for an
administrator's password at every update.

## What it contacts, and what it sends

One project, GitHub Releases of this repository:

1. `https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update.json`
   and the same with `.sig` (the manifest and its signature, a few
   kilobytes);
2. only when there is a newer version: the installer the manifest names,
   `https://github.com/tattsun/tsubame/releases/download/v<version>/tsubame-<version>-x64.msi`.

GitHub answers each with a redirect, to a versioned URL on `github.com` and
then to `release-assets.githubusercontent.com` (the host observed on
2026-12-11). So the hosts are `github.com` and
`release-assets.githubusercontent.com`; an organisation's firewall needs
both. The documentation will list them, and the updater will refuse a
redirect to any other host.

What it sends: HTTPS `GET` requests with a fixed `User-Agent:
tsubame-update/<version>`, no cookies, no query string, no identifier of the
machine or the user, nothing about the system. Resuming an interrupted
download adds a `Range` header. What GitHub learns: the machine's public
IP address, the time, and that some tsubame of that version checked. There
is no other telemetry.

## Authenticity

Two independent checks, either of which alone stops a forged installer:

1. **A signed manifest.** `tsubame-update.json` names the version, the
   oldest version it may be installed over, and for each file its URL,
   size and SHA-256. `tsubame-update.json.sig` is an OpenSSH file
   signature of the manifest's exact bytes, RSA with SHA-512 (below). The
   public keys are compiled into the updater. The installer is downloaded to a directory only the
   system account can write (`%ProgramData%\tsubame\updates`), and installed
   only if its size and SHA-256 are the manifest's.
2. **The installer's Authenticode signature**, once there is a code-signing
   certificate ([release.md](release.md#signing)): valid, timestamped, and
   with the publisher's name the updater was built with.

The manifest's version must be higher than the installed one: an attacker
who can replay an old manifest can at worst keep machines where they are,
not take them back. The manifest carries a sequence number the updater
remembers, so an older manifest is never acted on after a newer one.

**Where the manifest key lives.** Decided by the owner (2026-12-12): in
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

Signing a release: the owner downloads the release files, checks them
(`gh attestation verify`, the checksums), and signs the manifest on their
own machine with
`ssh-keygen -Y sign -n tsubame-update -f <public key file> tsubame-update.json`
(given the public key, `ssh-keygen` has the agent sign), then uploads the
`.sig`. A release without it is not offered by the updater.

**The algorithm and the format.** The password manager's agent can sign
with Ed25519 or with RSA (SHA-256 or SHA-512). The updater checks
signatures with Windows' own cryptography (CNG) and no new dependency,
which settles it:

- **RSA, 4096 bits, `rsa-sha2-512`: the one used.** `ssh-keygen -Y sign`
  with an RSA key signs `rsa-sha2-512` over SHA-512 (verified here with
  OpenSSH 10.2 on 2026-12-12: a 4096-bit key, the signature's fields
  decoded). CNG verifies such a signature on every supported Windows:
  `BCryptVerifySignature` on a `BCRYPT_RSA_ALGORITHM` key with PKCS #1
  v1.5 padding and SHA-512 (Microsoft's documentation; read, not run on
  Windows). The updater accepts `rsa-sha2-512` only, not `rsa-sha2-256`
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

**The spare key.** A second RSA key, made apart from the first and never
kept in the same vault: in a different password manager account, or
offline (an encrypted file on a medium in a safe, its passphrase stored
separately). Its public key is compiled into the updater from the first
version. It signs nothing but key changes.

**Replacing keys, from the updater's first version.** The first released
updater already:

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

**A compromised release account.** Whoever takes over the GitHub account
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
with a log in `%ProgramData%\tsubame\updates`). What happens to programs
that have the text service loaded is the installer's ordinary upgrade
([installer.md](installer.md#upgrading-while-tsubame-is-in-use)): nothing is
closed but tsubame's own engine host, no restart is asked for, programs
already running keep the old text service (talking to the new host) until
they are restarted, files still loaded are deleted when Windows next
starts. CI tests that path on every change.

What the user is told: the settings program's *Updates* page shows the
installed version, when the last check was and what it found, and after an
update "tsubame was updated to <version>; programs that were already open
use it after they are restarted". The text service shows nothing: an
update must not interrupt typing.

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
- Until there is an answer, the updater does not touch the network.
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
  added only read. Anything but a DWORD of 0 or 1 is no answer. (An
  earlier version of this design also kept `AskedAt`; nothing needs it.)
- Upgrades keep it. The older version's removal, inside the upgrade,
  removes `HKLM\SOFTWARE\tsubame`; the new installation reads the answer
  before that and writes it again, unless `UPDATES` or the first page
  gives another. The box on the first page shows the machine's answer.
  Uninstalling removes it. So nothing else the updater keeps may live
  under `HKLM\SOFTWARE\tsubame`: what must survive an upgrade (the last
  manifest's sequence number) goes elsewhere (TSU-65).
- Any user can change it later in the settings program.

## Switching it off

- **In the settings**: *Updates* → off. The scheduled task stays and exits
  at once.
- **By policy**: `HKLM\SOFTWARE\Policies\tsubame\Updates` (DWORD): `0` off,
  `1` on; the settings program shows the switch greyed out with "set by
  your organisation". Read before any network access. An ADMX template for
  Group Policy and Intune comes with it.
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
