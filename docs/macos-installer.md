# The macOS installer package

tsubame for macOS is installed by a package that macOS's Installer opens
(`.pkg`), and removed by a second package, the uninstaller. Both are built
by [`packaging/macos/build-pkg.sh`](../packaging/macos/build-pkg.sh),
unsigned; a release's are signed and notarized by the owner afterwards
([release.md](release.md)). What the bundle inside is:
[macos-frontend.md](macos-frontend.md#the-bundle).

```
build-pkg.sh <tsubame.app> <out.pkg>     the installer
build-pkg.sh --uninstaller <out.pkg>     the uninstaller
```

## What the installer does

| Where | What | Owner, mode |
|---|---|---|
| `/Library/Input Methods/tsubame.app` | the bundle, as it was given (signed before, by `sign-programs.sh`): the input method, the engine host, the inference program, the dictionary, the model, and any program a later version adds to the bundle | root, writable by root only |
| `/Library/LaunchAgents/io.github.tattsun.tsubame.host.plist` | the engine host's launchd agent, exactly what `agent.sh plist` prints for the host in that bundle | root, `644` |
| receipt `io.github.tattsun.tsubame.pkg` | what `pkgutil --pkg-info` and `pkgutil --files` show | |

The same places as [`install.sh`](../packaging/macos/install.sh), the
script for trying a development build by hand: programs of the user cannot
change anything there (security review of 2026-12-16, M1). Its scripts
([`packaging/macos/pkg/scripts`](../packaging/macos/pkg/scripts)) run as
root, as every package's do:

* **before** the files are put in place (`preinstall`): in every graphical
  session (a `loginwindow` process of the user's), unloads the agent,
  which ends the host, and ends the input method. No program of an earlier
  tsubame runs while its files are replaced.
* **after** (`postinstall`): in every graphical session, removes what an
  earlier tsubame put into the user's own Library
  (`~/Library/Input Methods/tsubame.app`, `~/Library/LaunchAgents/…plist`;
  `install.sh` did before the security review), as the user and not as
  root, so that a link the user made cannot point root's `rm` elsewhere;
  then loads the agent from `/Library/LaunchAgents` into the session
  (`launchctl bootstrap gui/<uid>`) and ends the input method, which macOS
  starts again from the new bundle when it is next needed. A user who is
  not logged in gets the agent at the next login. A failure here goes to
  Installer's log (`/var/log/install.log`, lines starting `tsubame
  postinstall:`) and does not fail the installation.

Its pages, in Japanese and English
([`pkg/install`](../packaging/macos/pkg/install)): what tsubame is, that it
is installed for every user of the Mac with an administrator's password,
Apple silicon with macOS 15 or later, and that macOS reads a new input
source when the user logs in. The last page has the steps: log out and in,
add tsubame in System Settings (Keyboard → Text Input → Input Sources →
Edit… → + → Japanese → tsubame → Add), choose ひらがな (tsubame) in the
input menu. After an update only the first is needed.

Its Distribution
([`distribution.xml.in`](../packaging/macos/pkg/install/distribution.xml.in)):
the Mac's own disk only, nothing to choose, Apple silicon only
(`hostArchitectures="arm64"`) and macOS 15 or later
(`allowed-os-versions`); Installer refuses the rest before anything is
installed.

Decisions in it:

* **The bundle is not relocatable.** Installer otherwise puts a bundle
  wherever it finds another copy with the same identifier: a build folder,
  an earlier copy in a user's Library. The component property list says
  `BundleIsRelocatable` false, and CI checks it (below).
* **Installer does not force a logout** (`onConclusion="none"`).
  `RequireLogout` would leave the user only a *Log Out* button at the end,
  with whatever they had open. The pages say to log out instead.
* **It does not enable tsubame.** Enabling an input method from a program
  makes macOS ask whether to allow that program, under the program's name
  ([parity.md](parity.md#platform-rules-for-third-party-input-methods)),
  and on CI's runners, asked to enable the copy in `/Library`, macOS asked
  nothing and did not enable it
  ([macos-frontend.md](macos-frontend.md#what-ci-checks), `ci-typing.sh`).
  The user adds it in System Settings after logging in again, as with
  every input method that does not come with macOS.
* **Updates replace it.** A newer package installs over an older one in the
  same way (`BundleOverwriteAction` upgrade). An older one installs over a
  newer one too (`BundleIsVersionChecked` false): going back to an earlier
  version by hand is allowed.

## What the uninstaller does

A package with no files and one script
([`pkg/scripts/uninstall`](../packaging/macos/pkg/scripts/uninstall)), as
root: in every graphical session it unloads the agent and ends the input
method, and removes what an earlier tsubame put into the user's Library
(as the user); then it deletes `/Library/Input Methods/tsubame.app`, the
agent's property list, and the installer's receipt. It keeps each user's
own words and what was learned (`~/Library/Application Support/tsubame`,
[user-data.md](user-data.md)); its pages say so, and that tsubame may stay
listed in System Settings until the user removes it there and logs out.
Opened like the installer, with an administrator's password: a person
needs no Terminal to remove tsubame. `uninstall.sh`, for a copy installed
by hand, removes the receipt too if there is one.

## What CI checks

[`ci-pkg.sh`](../packaging/macos/ci-pkg.sh), in the `frontend` job of
`macos.yml` on macOS 15 and 26, after the typing test: both packages built
from the bundle that was typed through, and installed with macOS's own
`installer` as root, as Installer runs them.

1. Over what is there: `install.sh`'s copy in `/Library`, and a per-user
   copy of the bundle with an agent list in the user's Library.
2. The uninstaller.
3. Again where only such a per-user copy is, so that a bundle put anywhere
   but `/Library/Input Methods` would be missed.
4. The uninstaller again.

After each install: the bundle in `/Library/Input Methods` has the same
files as the one built, its signature verifies, everything is owned by
root and writable by nobody else, the agent's property list is
`agent.sh`'s, the per-user copies are gone, launchd has the agent in the
runner's session running the installed host, the host answers through its
Mach service, and the receipt names the host. After each removal: none of
that is left, and the host does not run. The scripts' lines from
Installer's log are in the job's evidence (`pkg-scripts.txt`).

Not checked by CI, and so for a person on a Mac: Installer's own window
(its pages, the administrator's password, Japanese or English), logging in
after installing, and a signed and notarized package.
