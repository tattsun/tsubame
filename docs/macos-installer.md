# The macOS installer package

tsubame for macOS is installed by a package that macOS's Installer opens
(`.pkg`), and removed by a second package, the uninstaller.
[`build-pkg.sh`](../packaging/macos/build-pkg.sh) builds both, unsigned;
the release workflow signs and notarizes a release's
([release.md](release.md#macos)). What the bundle inside is:
[macos-frontend.md](macos-frontend.md#the-bundle).

```
build-pkg.sh <tsubame.app> <out.pkg>     the installer
build-pkg.sh --uninstaller <out.pkg>     the uninstaller
```

## What the installer does

| Where | What | Owner, mode |
|---|---|---|
| `/Library/Input Methods/tsubame.app` | the bundle, as it was given (signed before, by `sign-programs.sh`) | root, writable by root only |
| `/Library/LaunchAgents/io.github.tattsun.tsubame.host.plist` | the engine host's launchd agent, as `agent.sh plist` prints it | root, `644` |
| `/Library/LaunchAgents/io.github.tattsun.tsubame.updater.plist` | the updater's launchd agent ([updater.md](updater.md#macos)), as `agent-plist.sh --update` prints it | root, `644` |
| receipt `io.github.tattsun.tsubame.pkg` | what `pkgutil --pkg-info` and `pkgutil --files` show | |

Programs that run as the user cannot change anything in these places.
[`install.sh`](../packaging/macos/install.sh), for trying a development
build by hand, puts the bundle and the host's agent in the same ones.

Its scripts ([`pkg/scripts`](../packaging/macos/pkg/scripts)) run as root,
as every package's do, in every graphical session (a `loginwindow` process
of the user's):

* `preinstall` unloads the agents, which ends the host and an updater's
  run, and ends the input method: no program of tsubame runs while its
  files are replaced.
* `postinstall` removes a per-user copy
  (`~/Library/Input Methods/tsubame.app` and its agent's list), loads both
  agents (`launchctl bootstrap gui/<uid>`) and ends the input method, which
  macOS starts again from the new bundle when it is next needed. It removes
  as the user, not as root, so that a link in the user's folders cannot
  point root's `rm` elsewhere. A failure goes to Installer's log
  (`/var/log/install.log`) and does not fail the installation. A user who
  is not logged in gets the agents at the next login.

Its pages, in Japanese and English
([`pkg/install`](../packaging/macos/pkg/install)), say what is installed,
that tsubame asks github.com once a day for a newer version and how to
switch that off, and what to do next: log out and in, add tsubame in System
Settings (Keyboard → Text Input → Input Sources → Edit… → + → Japanese →
tsubame → Add), and choose ひらがな (tsubame) in the input menu. An update
needs only the first.

Decisions in it:

* **Where it installs.** The Mac's own disk only, Apple silicon only and
  macOS 15 or later; Installer refuses the rest before anything is
  installed
  ([`distribution.xml.in`](../packaging/macos/pkg/install/distribution.xml.in)).
* **The bundle is not relocatable** (`BundleIsRelocatable` false).
  Installer otherwise puts a bundle wherever it finds another copy with the
  same identifier: a build folder, a copy in a user's Library.
* **Installer does not force a logout** (`onConclusion="none"`).
  `RequireLogout` would leave the user only a *Log Out* button at the end,
  with whatever they had open. The pages say to log out instead.
* **It does not enable tsubame.** When a program enables an input method,
  macOS asks whether to allow that program, under the program's name, or
  does not enable it at all. The user adds it in System Settings, as with
  every input method that does not come with macOS.
* **Any version installs over any other** (`BundleOverwriteAction` upgrade,
  `BundleIsVersionChecked` false): going back to an earlier version by hand
  is allowed.

## What the uninstaller does

A package with no files and one script
([`pkg/scripts/uninstall`](../packaging/macos/pkg/scripts/uninstall)), as
root. In every graphical session it unloads the agents, ends the input
method, and removes, as the user, a per-user copy and the updater's
preferences and container. Then it deletes
`/Library/Input Methods/tsubame.app`, both agents' property lists and the
installer's receipt. No Terminal is needed.

It keeps each user's own words and what was learned
([user-data.md](user-data.md#where-it-is)); its pages say so and name the
folder, and say that tsubame may stay listed in System Settings until the
user removes it there and logs out.

[`uninstall.sh`](../packaging/macos/uninstall.sh) does the same for the
current user by hand, whether the copy came from `install.sh` or from the
package.

## What CI checks

[`ci-pkg.sh`](../packaging/macos/ci-pkg.sh), in the `frontend` job of
`macos.yml` on macOS 15 and 26: both packages built from the bundle that
was typed through, and installed with macOS's own `installer` as root, as
Installer runs them.

1. Over what is there: `install.sh`'s copy in `/Library`, and a per-user
   copy with an agent list in the user's Library.
2. The uninstaller.
3. Again where only such a per-user copy is, so that a bundle put anywhere
   but `/Library/Input Methods` would be missed.
4. The uninstaller again.

After each install, the bundle is the one built, its signature verifies,
everything is root's and writable by nobody else, the per-user copies are
gone, launchd has both agents, the host answers through its Mach service,
and the receipt names it. After each removal, none of that is left and the
host does not run.

The signed and notarized packages of a release are tried by the release
workflow ([release-ci.md](release-ci.md#macos)). Not checked by CI:
Installer's own window (its pages, the password, the language) and logging
in after installing.
