# Updates: design

A design, not code. Nothing in tsubame updates itself yet. The decisions
it depends on are listed at the end, each with a recommendation.

Fixed by the owner and not reopened here: the installer bundles the model;
the neural lane is on from installation; automatic updates are asked about
at first start, with yes as the default; the engine, the engine host and
the text service contain no network code, ever. The last decision about
the Store (that the Store updates Store installations) meets a fact found
while writing this, under [The Store](#the-store).

## One program, the only one on the network

`tsubame-update.exe`, a separate program in the installation directory.
No other program of tsubame makes a network connection, and none of them
starts the updater or links its code. This is checked, not promised: CI's
import check ([`scripts/check-pe-imports.py`](../scripts/check-pe-imports.py))
already fails any program in the package that imports a networking DLL;
the updater gets an exception for `winhttp.dll` by file name, and only it.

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
   size and SHA-256. `tsubame-update.json.sig` is an ECDSA P-256 / SHA-256
   signature of the manifest's exact bytes. The public keys are compiled
   into the updater. The installer is downloaded to a directory only the
   system account can write (`%ProgramData%\tsubame\updates`), and installed
   only if its size and SHA-256 are the manifest's.
2. **The installer's Authenticode signature**, once there is a code-signing
   certificate ([release.md](release.md#signing)): valid, timestamped, and
   with the publisher's name the updater was built with.

The manifest's version must be higher than the installed one: an attacker
who can replay an old manifest can at worst keep machines where they are,
not take them back. The manifest carries a sequence number the updater
remembers, so an older manifest is never acted on after a newer one.

**Where the manifest key lives.** Offline, with the owner: on a hardware
key (a YubiKey's PIV applet does ECDSA P-256 on the device, the key cannot
be copied off it), with a second key on a second device kept apart, for
replacing the first. It is never in CI, a repository secret or a cloud
service. Signing is a manual step of a release: the owner downloads the
release files, checks them (`gh attestation verify`, the checksums), signs
the manifest on their own machine and uploads the `.sig`. A release without
it is simply not offered by the updater.

**A compromised release account.** Whoever takes over the GitHub account
or the repository can publish a release and, with code signing done by the
release workflow (Azure's signing service signs whatever the workflow
asks), even a correctly signed installer. That is exactly what the offline
manifest key is for: without it no updater installs anything. They could
still offer a forged installer to people who download it by hand, which is
why the release page and `SHA256SUMS` are not the root of trust for the
updater. Keys are replaced by an update signed with the old key that
carries the new one; if the old one is lost or stolen, the second key
(compiled in from the start) signs that update.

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

## The question at first start, and where the answer goes

Asked in the welcome window, which the text service already opens the
first time a user types with tsubame: "Update tsubame automatically? It
checks github.com once a day; nothing else is sent." Yes is selected.

- Until someone answers, the updater does not touch the network. Closing
  the window without answering asks again at the next start.
- The answer is the machine's (one installation, one update setting). It
  is stored in `HKLM\SOFTWARE\tsubame\Update` (`Automatic`, `AskedAt`), a
  key the installer creates with an access list that lets users set those
  values and nothing else, and keeps across upgrades. (Today the installer
  removes `HKLM\SOFTWARE\tsubame` with the older version on every upgrade;
  the change that adds the updater has to make that uninstall-only.)
- An administrator who installs silently answers in advance:
  `msiexec /i tsubame.msi /qn UPDATES=1` (or `0`). Then nobody is asked.
- Any user can change it later in the settings program.

## Switching it off

- **In the settings**: *Updates* → off. The scheduled task stays and exits
  at once.
- **By policy**: `HKLM\SOFTWARE\Policies\tsubame\Updates` (DWORD): `0` off,
  `1` on; the settings program shows the switch greyed out with "set by
  your organisation". Read before any network access. An ADMX template for
  Group Policy and Intune comes with it.
- **At installation**: `UPDATES=0`, as above.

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
So *Store installations are updated by the Store* cannot hold as decided.
The difference between the Store version and the other would then be only
where people find it; both would be updated by this updater, with the same
question. (Microsoft's update orchestration platform for Windows 11,
generally available since August 2026, can schedule an application's own
updater but still runs the application's own download.) Store policy also
requires the MSI to be signed with a certificate from Microsoft's Trusted
Root Program and served from a versioned URL whose file never changes;
the release workflow's files meet the second.

## Decisions for the owner

1. **The Store** (above). Recommendation: if tsubame is listed in the
   Store, list the same MSI and let this updater update it, asking the same
   question; replace the decision "Store installations are updated by the
   Store" with that.
2. **Where updates come from.** GitHub Releases of this repository
   (recommended: no other service to run or secure), or a domain of the
   project in front of it (one host name for firewalls, but another account
   that can be taken over).
3. **The manifest key.** Recommendation: an offline hardware key held by the
   owner, a second one stored apart, and signing by hand at each release.
   The alternative, a key the release workflow can use, makes releasing
   one step shorter and makes a compromised GitHub account enough to push
   an update to every machine.
4. **Whose answer counts.** Recommendation: the machine's, from whoever
   answers first, changeable by any user, overridden by policy. The
   alternative, per user, does not fit a per-machine installation (one
   user's "no" would not stop another's "yes").
5. **No answer.** Recommendation: no network until answered, asked again at
   the next start.
6. **How it installs.** Recommendation: the system account's scheduled
   task. The alternative, asking for an administrator each time, fails for
   standard users and teaches people to click through consent prompts.
7. **Data updates.** Recommendation: with program releases only, a release
   at least monthly for the postal codes; data-only updates when that
   becomes a burden.
8. **How often it checks.** Recommendation: once a day.
