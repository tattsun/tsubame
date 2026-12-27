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

* `preinstall` deletes an installed bundle that is not as a package leaves
  it ([below](#updating-without-logging-out)), and unloads the agents,
  which ends the host and an updater's run. The input method goes on until
  the new files are there.
* `postinstall` deletes the files that only an earlier version had
  ([below](#updating-without-logging-out)), removes a per-user copy
  (`~/Library/Input Methods/tsubame.app` and its agent's list), loads both
  agents (`launchctl bootstrap gui/<uid>`), waits up to ten seconds for the
  host to answer that it is ready, and ends the input method, once; macOS
  starts it again from the new files when an application next needs it. It
  removes the per-user copy, and asks the host, as the user, not as root: a
  link in the user's folders cannot point root's `rm` elsewhere, and
  nothing of the user's runs as root. A failure goes to Installer's log
  (`/var/log/install.log`) and does not fail the installation, but for one:
  a bundle that `preinstall` has to delete and cannot. A user who is not
  logged in gets the agents at the next login.

Its pages, in Japanese and English
([`pkg/install`](../packaging/macos/pkg/install)), say what is installed,
that tsubame asks github.com once a day for a newer version and how to
switch that off, and what to do next after a first installation: log out
and in, add tsubame in System Settings (Keyboard → Text Input → Input
Sources → Edit… → + → Japanese → tsubame → Add), and choose ひらがな
(tsubame) in the input menu. macOS looks for new input methods at login,
and there is no way around that. An update needs none of it, only that the
user waits with typing until it is installed.

Decisions in it:

* **Where it installs.** The Mac's own disk only, Apple silicon only and
  macOS 15 or later; Installer refuses the rest before anything is
  installed
  ([`distribution.xml.in`](../packaging/macos/pkg/install/distribution.xml.in)).
* **The bundle is plain files and folders to Installer**, not a bundle (the
  component list names none): so that an update needs no logout
  ([below](#updating-without-logging-out)). Installer also puts a bundle
  wherever it finds another copy with the same identifier, a build folder
  or a copy in a user's Library, unless told not to; files go where the
  package says.
* **Installer does not force a logout** (`onConclusion="none"`).
  `RequireLogout` would leave the user only a *Log Out* button at the end,
  with whatever they had open. The pages say to log out after a first
  installation instead.
* **It does not enable tsubame.** When a program enables an input method,
  macOS asks whether to allow that program, under the program's name, or
  does not enable it at all. The user adds it in System Settings, as with
  every input method that does not come with macOS.
* **Any version installs over any other**: Installer compares the versions
  of bundles only, and there is none. Going back to an earlier version by
  hand is allowed, but a package made before this one (0.5.4 and earlier)
  replaces the folder, and needs a logout.

## Updating without logging out

After an update the user goes on typing, with the new version: in the
applications that are open and in new ones, with tsubame still selected.

It takes that `/Library/Input Methods/tsubame.app`, the folder, never goes
away. When a package's component list names a bundle, Installer moves the
installed folder away and the new one into its place. For some hundredths
of a second there is none, and macOS, which watches the folders input
methods are in, writes its list of input sources anew at that moment,
without tsubame: it selects another input source, and the agent that starts
input methods (`imklaunchagent`) refuses to start tsubame
(`LaunchInputMethod() Error, status=-50`), for open and new applications
alike. It looks again two seconds later and does not take tsubame back; the
next login does. Whether the input method ran, or was ended before or
after, made no difference, and none of these brought typing back in the
applications that were open (measured on macOS 15 and 26): waiting, going
to another application, telling macOS of the input method again
(`TISRegisterInputSource`), or starting `imklaunchagent` again, which its
manual page says not to do.

So the package holds files and folders, which Installer puts into the
folder that is there, one by one. That leaves four things to the package's
scripts:

* **What only an earlier version had stays behind**, and one file too many
  breaks the bundle's signature. `build-pkg.sh` writes a list of the new
  bundle's files and folders into the package, and `postinstall` deletes
  what is not in it.
* **For a moment the bundle is partly new and partly old.** The input method
  that is running keeps the program it was started from. It is ended only
  once, when all files are in place, so that macOS does not start a bundle
  that is half replaced. If the installation is cut off in between (the
  power goes), the bundle's signature does not verify, and the package has
  to be installed again.
* **The new engine host takes a second or two to start** from files that
  were never read. An input method that starts before it answers waits a
  second, then two, before it asks again, and lets keys through unconverted
  meanwhile. So the host has to be ready before the input method ends.
* **Installer leaves the folders that are there as they are.** So they have
  to be as a package leaves them: root's, for nobody else to write, without
  access control lists, links or names of more than one line. If anything in
  the bundle is not, `preinstall` deletes the whole bundle and Installer
  puts a new one there; if it cannot be deleted (a file is locked), nothing
  is installed, and Installer's log says why. That concerns a copy put there
  by hand, whose user logs out and in once. After a package nothing is
  touched.

macOS counts how often an input method ends: at the eleventh update in one
login session, all within three minutes, it did not start tsubame any more.
Its manual page speaks of "a short timespan" (`man imklaunchagent`), so
updates days apart should not add up; how long it remembers was not
measured.

Nothing can be converted while the package is being installed: the host is
stopped. A word that is being typed is put into its application when the
user goes to Installer's window, as with any other. For one who goes back
to an application and types there until the end: what was typed so far
stays on screen when the input method ends, the next key takes the place of
the word that was not finished, and the first letters after it arrive as
typed, until the new input method runs (macOS starts it at the first key).
Nothing goes into another application. Installer's first page says to wait
with typing.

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

1. What the scripts do to the installed folder, on small stand-ins.
2. Over a copy in `/Library` that is not as a package leaves it: refused
   while a file in it is locked, then replaced as a whole. A per-user copy
   with an agent list is in the user's Library.
3. Over that, with files added that only an earlier version would have: they
   go, and the folder stays the same one.
4. The uninstaller.
5. Again where only such a per-user copy is, so that a bundle put anywhere
   but `/Library/Input Methods` would be missed.
6. The uninstaller again.

After each install, the bundle is the one built, its signature verifies,
everything is root's and writable by nobody else, the per-user copies are
gone, launchd has both agents, the host answers through its Mach service as
soon as the installer has ended, and the receipt names it. After each
removal, none of that is left and the host does not run.

Before that, [`ci-typing.sh`](../packaging/macos/ci-typing.sh) ends with an
update: the package is installed over the tsubame that was typed through,
and `nihongo`, Space, Return must give 日本語 in two applications that were
open and in a new one, without logging out, through the program just
installed, with tsubame still selected. `package-typed` and the release
workflow's `macos-try` do the same with their packages.

The signed and notarized packages of a release are tried by the release
workflow ([release-ci.md](release-ci.md#macos)). Not checked by CI:
Installer's own window (its pages, the password, the language) and logging
in after installing.
