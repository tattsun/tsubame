# The Windows installer

tsubame for Windows is installed by one MSI package,
`tsubame-<version>-x64.msi` in a release: for the whole machine, offline,
silent if asked to be.
[`scripts/build-installer.ps1`](../scripts/build-installer.ps1) builds it from
[`tsubame.wxs`](../packaging/windows/installer/tsubame.wxs),
[`pages.wxs`](../packaging/windows/installer/pages.wxs) and the custom actions
in [`packaging/windows/setup`](../packaging/windows/setup). `install.ps1` and
`uninstall.ps1` are for developing tsubame; CI tests both ways of installing.

## Installing

Double-click the MSI: the terms of use and the question about automatic
updates, Windows' prompt for an administrator's consent (UAC), progress, a last
page ([The pages](#the-pages)). The directory is always `tsubame` in Program
Files ([why](#what-runs-elevated)).

Silently, from an elevated prompt or by management software:

```
msiexec /i tsubame-<version>-x64.msi /qn /l*v install.log
```

| Property | Default | Meaning |
|---|---|---|
| `ENABLEFORUSER` | `1` | Add tsubame to the keyboards of the user who installs it (first installation only). `0` leaves every user's keyboards alone. |
| `NOAUTOSTART` | empty | `1`: do not start the engine host at sign-in; the text service starts it when first used. |
| `UPDATES` | the machine's answer, else empty | `1`: check for updates automatically; `0`: do not ([updater.md](updater.md#the-question-and-where-the-answer-goes)). Given nothing, an installation keeps the machine's answer; a first one leaves the question unanswered, and nothing goes on the network until someone answers in the settings (*Updates*). |

All three are *secure* properties: Windows Installer passes them on when it
elevates an installation that a user started.

Whose keyboards get tsubame:

- Installed as the local system account (pushed by management software):
  nobody's. Each user adds tsubame in Settings.
- Installed under another account than the typing person's: that other
  account's. This includes a standard user's installation that an
  administrator approves by typing their own name and password ("over the
  shoulder"): Windows Installer then works with the administrator's account
  ([Microsoft's notes](https://learn.microsoft.com/en-us/archive/blogs/rflaming/uac-in-msi-notes-when-general-custom-action-mitigation-fails);
  not tested, CI has one account). The user adds tsubame by hand: Settings >
  Time & language > Language & region > Japanese > Language options > Add a
  keyboard.

What it does, in order:

1. Removes an older version, in the same transaction
   ([below](#upgrading-while-tsubame-is-in-use)).
2. Sets aside the files of an installation by `install.ps1` that a program may
   hold, stops tsubame's own programs, and removes `install.ps1`,
   `uninstall.ps1` and their readme.
3. Copies the files: the programs, both text service DLLs, the dictionary,
   `tools\tsubame.exe`, the licences, `diagnose.ps1`, `fetch-model.ps1`. Not
   installed: the scripts and readme of step 2, the ARM64 DLL (not supported),
   and the test probes, which are of no use on a machine for daily typing
   ([windows-testing.md](windows-testing.md#diagnostics) says how to run them).
   A release has the model too, `models\zenz-v3.2-small.gguf`, checked against
   `models.lock` when the package is built; test builds have none.
4. Writes the engine host's sign-in entry (`HKLM\...\Run`), three Start menu
   shortcuts for all users (the settings, the dictionary tool, word
   registration), the [crash report exclusions](#no-crash-reports-of-tsubames-programs)
   and the key `HKLM\SOFTWARE\tsubame\Update`, with the answer about updates
   if there is one (`Automatic`, a DWORD, 1 or 0). The key's access list
   inherits nothing: the system account and administrators have full access;
   users may read it and set its values, so anyone on the machine may change
   the answer, but not make subkeys or links in it or change who may.
5. Registers the text service, 64-bit and 32-bit, with `regsvr32` (the DLL's
   `DllRegisterServer`). If either fails, the installation fails and is rolled
   back.
6. Adds tsubame to the installing user's keyboards (`InstallLayoutOrTip`).
   Windows adds Japanese to the user's languages if it is not there.
7. Removes left-overs, but not in a repair: firewall rules that older
   versions added, and, as the installing user, that user's AppContainer
   profiles of inference processes whose engine host was killed.
8. Registers the updater's scheduled task, `tsubame-update`, with Windows'
   `schtasks.exe` from the installed `update-task.xml`: once a day, as the
   local system account. Users may start it (*Check now*), not change it
   ([updater.md](updater.md#one-program-the-only-one-on-the-network)).
9. When everything has succeeded, deletes the files set aside, or has Windows
   delete them when it next starts if a program still holds them.

The files inherit their access list from Program Files, which lets
AppContainers (sandboxed applications) read and execute them; the installer
does not grant it again where an administrator has taken it away. Settings >
Apps and the shortcuts show the icon in the package's own `Icon` table
([windows-frontend.md](windows-frontend.md#the-icon)).

### The pages

In Japanese when the user's display language of Windows is Japanese, in
English otherwise. The setup DLL's `PickLanguage` reads the user's choice (the
first of `PreferredUILanguages` under `HKCU\Control Panel\Desktop`) or, when
there is none, asks Windows (`GetUserDefaultUILanguage`).

- **The terms of use**: tsubame's licence, the notice of the model's licence,
  a box to accept them, and *Check for updates automatically*
  (*更新を自動で確認する*), ticked, with what it does. When the machine has an
  answer, the box shows that. *Install* waits for the terms to be accepted.
- **Progress**, with *Cancel*.
- **The last page** says what happened: after a first installation, how to
  switch to tsubame and that open programs may need a restart; after an
  upgrade, that open programs type with the previous version until they are
  restarted; after a removal, that the user's dictionary, learning and
  settings were kept.
- **Run again when installed**: *Repair* or *Remove*.
- Windows Installer's own: *Cancel the setup?*, errors, programs in use (only
  when one with a window holds a file being replaced), failure, cancelled.

The pages are the package's own tables, not WiX's `WixUI`, which would add
WiX's custom action DLL. No control on them runs code. The licence text is made
by `build-installer.ps1` from
[`licence-ja.txt`](../packaging/windows/installer/licence-ja.txt) or
[`licence-en.txt`](../packaging/windows/installer/licence-en.txt) and the
licences the package installs.

### No crash reports of tsubame's programs

When a program crashes, Windows Error Reporting can send Microsoft a report,
and a report can carry a dump of the program's memory. The programs of tsubame
that hold what is typed or the user's words are excluded for the whole
machine:

| Program | Holds |
|---|---|
| `tsubame-host.exe`, the engine host | the text being composed, the user dictionary, learning, the input history |
| `tsubame-infer.exe`, the inference process | the text it converts |
| `tsubame-settings.exe`, the settings and word registration | the user dictionary while it is shown |
| `tools\tsubame.exe`, the command-line tool | the user dictionary it lists or imports, the text it converts |

The exclusion is what Windows'
[`WerAddExcludedApplication`](https://learn.microsoft.com/en-us/windows/win32/api/werapi/nf-werapi-weraddexcludedapplication)
makes for all users: a value named like the program's file under
`HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\ExcludedApplications`.
The installer writes the four values with its own Registry table, so they are
installed, repaired, rolled back and removed with the rest, and other
programs' values stay.

Limits:

- The text service runs inside the applications the user types in. Their crash
  reports are their own, and an installer cannot change that
  ([user-data.md](user-data.md#crash-reports)).
- `install.ps1` does not add the exclusions.
- CI compares the values with what `WerAddExcludedApplication` writes for a
  made-up program. Whether Windows then sends nothing when one of tsubame's
  programs crashes is not tested.

## Upgrading while tsubame is in use

The text service is loaded into every program a user types in, Explorer
included, so an upgrade nearly always meets the DLL in use.

- Windows Installer's own handling of files in use is off
  (`MSIRESTARTMANAGERCONTROL=Disable`): with it, a silent installation
  [closes every program](https://learn.microsoft.com/en-us/windows/win32/msi/using-windows-installer-with-restart-manager)
  that has the DLL loaded.
- The older version is removed first, inside the same transaction
  (`RemoveExistingProducts` right after `InstallInitialize`). It stops
  the engine hosts and the inference processes, but not the settings program,
  whose windows [stay open](updater.md#installing-while-the-text-service-is-loaded),
  renames the files a program may hold (`.exe`,
  `.dll`, `.dic`) to `<name>.old-<product code>` (a file in use can be
  renamed, not replaced), and leaves the registration and every user's
  keyboards alone.
- The new files are written under the old names and registered again.
- After success the renamed files are deleted; those still loaded, when
  Windows next starts (`MoveFileEx`, `MOVEFILE_DELAY_UNTIL_REBOOT`).
- If anything fails, the renamed files are put back and the older version is
  as it was.

No program is stopped but these two, and no restart is asked for (`msiexec`
ends with 0, not 3010). Running programs keep the old text service until they
are restarted; it starts the new engine host, which still speaks the old
protocol version ([ipc-protocol.md](ipc-protocol.md#handshake-and-versions)).
Such a program shows a note under its first candidate list
([windows-frontend.md](windows-frontend.md#candidate-window)), and the
settings' 更新 page names the programs that still hold a file set aside
([updater.md](updater.md#installing-while-the-text-service-is-loaded)).

The trace switch of `diagnose.ps1` (in `HKLM\SOFTWARE\tsubame`) is off again
after an upgrade. The answer about updates is kept, unless `UPDATES` or the
first page gives another. Builds of the same version replace each other; a
newer version is never replaced by an older one.

## Uninstalling

Settings > Apps > tsubame > Uninstall, or
`msiexec /x tsubame-<version>-x64.msi /qn`. It takes tsubame out of the
uninstalling user's keyboards, removes the registration (`regsvr32 /u`, then
the class's and the text service's keys if any are left), stops tsubame's
programs, the settings with them, and removes the files (those still loaded when Windows next
starts), the shortcuts, the sign-in entry, the scheduled task,
`HKLM\SOFTWARE\tsubame`, the four crash report exclusions and the left-overs
of step 7.

What stays: the user's own data (`%LOCALAPPDATA%\tsubame`: user dictionary,
learning, input history, settings), and possibly an entry for the text service
in other users' keyboard lists. What Windows shows them for it is not checked.

## What runs elevated

A per-machine installation does most of its work as the local system account.
The rule for tsubame's part:

> An action that is not impersonated (that runs as the local system account)
> touches only the installation directory, the machine's own settings (`HKLM`,
> the firewall policy, tsubame's scheduled task), and processes running from
> the installation directory. Anything in a user's profile or registry is done
> impersonated, as that user, or not at all.

Why: a user's profile and registry hive are the user's to change. An elevated
action that follows a path in them can be steered, with a junction, a link or
a folder swapped between check and use, into deleting or changing what the
user may not.

| Action | Runs as | Touches |
|---|---|---|
| `SetAsideFiles`, `PutBackFiles` | system | files in the installation directory (renamed) |
| `StopPrograms` | system | tsubame's programs whose image is in the installation directory; in an upgrade, not the settings program |
| `regsvr32` (register, unregister) | system | the installed text service; its `DllRegisterServer` writes the class and the input profile under `HKLM` |
| `schtasks.exe` | system | the task `tsubame-update` |
| `RemoveLeftovers` | system | the firewall rules of older versions; uninstalling, the text service's keys under `HKLM` that `regsvr32 /u` left |
| `RemoveOldFiles` | system | files in the installation directory (deleted, now or when Windows next starts) |
| `EnableForUser`, `DisableForUser` | the installing user | that user's keyboards |
| `RemoveOwnProfiles` | the installing user | that user's AppContainer profiles `tsubame.inference.*` whose engine host does not run (`DeleteAppContainerProfile`) |
| `PickLanguage` | the user who runs the installer | nothing: it reads the display language |

**The installation directory cannot be changed.** Its identifier,
`InstallDir`, has lower-case letters and is therefore a private property:
Windows Installer takes no value for it from a command line. The same holds
for the directories around it; the build reads the package back and fails if
one but `TARGETDIR`, into which nothing is installed, could be set from
outside. Each elevated action of `tsubame_setup.dll` also compares its
directory with Program Files as `HKLM` records it, and does nothing unless it
is `tsubame` directly in it. The elevated engine host depends on this too
([ipc-security.md](ipc-security.md#sandboxed-and-elevated-processes)).

**Other users' left-overs stay.** An engine host that is killed at the wrong
moment leaves its inference process's AppContainer profile behind, a folder in
`AppData\Local\Packages` and two registry keys. The installer and
`uninstall.ps1` remove the running user's own, as that user, and no one
else's. Another user's stays until an engine host of that user gets the same
process id and replaces it.

**A repair cleans up nothing.** It puts back what is missing and registers the
text service and the task again.

CI plants junctions in other users' profiles, where a careless cleanup would
look, that point at a canary folder; after each step the folder and the
junctions must be intact.

## What CI checks

The Windows job tests the installer after the installation by `install.ps1`,
on a simulated fresh Windows (no Visual C++ runtime, a search path of Windows'
own directories). [`scripts/ci-installer-checks.ps1`](../scripts/ci-installer-checks.ps1)
has the steps:

| Step | Checks |
|---|---|
| Build | Windows Installer's validation (ICE); no custom action or binary but tsubame's DLL, `regsvr32`, `schtasks.exe` and property settings; actions in a user's profile run as the user; no directory can be set from outside; the three properties are secure; no control on the pages runs code, and every text has its Japanese; the only access list set is the update key's; a model is in the package exactly when one was given |
| A failed installation | a package whose DLL cannot be loaded ends with 1603 and leaves nothing behind |
| Install | silent, into Program Files whatever the command line says: registration, keyboard, sign-in entry, exclusions, update key, scheduled task, left-over profiles, canary |
| Upgrade | a 64-bit and a 32-bit program keep the DLL they hold, and the settings name both until they end; the answer about updates is kept |
| Repair | what was deleted is back; nothing is cleaned up |
| What it installed | every file is the staged package's, byte for byte; what AppContainers may read; shortcuts, icons, Settings > Apps, `diagnose.ps1` |
| Pictures | screenshots for a person to look at; they fail nothing |
| Updater | no answer: no network; who may start, change and read what; a failing check; a policy of no; one check on the network, which installs nothing |
| The 更新 page | what it says in every state of the updater, photographed, light and dark, at two scales; the button that checks now, with the real updater offline |
| An update (not on pull requests) | the installed updater installs a newer build through its own task, and says so in the file the settings read |
| An update with the settings and word registration open (not on pull requests) | in a build that says it is an older version: one that fails and is undone, then one that goes through. The windows stay, with what was typed; the page says that tsubame was updated only when it was; the program's file is the new one, and what is left of the old one goes when Windows next starts; the settings opened again are the new version's; windows of both versions side by side lose no change; uninstalling closes them |
| Type through it | the probes in an ordinary program, an AppContainer, and at low integrity in 64-bit and 32-bit programs |
| Uninstall | no directory, registration, keyboard, sign-in entry, task, exclusion, left-over profile or entry in Settings > Apps of tsubame's is left; another program's exclusion is |
| Pages | pressed through with UI Automation in both languages: cancel, install, upgrade, remove |

## The tool, and what runs on users' machines

During an installation run Windows Installer, `regsvr32`, `schtasks.exe` and
`netsh` (to delete the old firewall rules), all parts of Windows, and
tsubame's own code: the text service's `DllRegisterServer` and
`tsubame_setup.dll`. Nothing else. `tsubame_setup.dll` is Rust with one
dependency, Microsoft's `windows-sys` bindings; it is stored in the package and
not installed. A failure of one of its actions does not fail the installation
(at worst a file is deleted at the next restart, or the user adds the keyboard
by hand); each writes what it did into the installation's log (`tsubame
setup:`).

The build tool is [WiX Toolset](https://github.com/wixtoolset/wix) 5.0.2
(licence MS-RL), the .NET tool package `wix` from nuget.org, which names commit
`aa65968c419420d32e3e1b647aea0082f5ca5b78` as its source.
`build-installer.ps1` pins its SHA-256
(`f30ef0c74e2a986126539c5780be93ac24e8136eaf723b1937b26272703ae173`) and checks
it before anything in it runs. It runs on the build machine only, and no WiX
extension is used, so none of WiX's code is in the package; the script reads
the `CustomAction` and `Binary` tables back and fails on anything unexpected.

Why MSI: the installer engine that runs elevated is Windows' own, with
transactions, repair, logs and deployment by management software. An EXE
installer (Inno Setup, NSIS) would run its own engine elevated. An MSIX package
cannot carry the text service: Windows lets no process outside a package load a
DLL from the package's folder, every program a person types in is outside it,
and nothing in MSIX registers a text service. The inference process does not
run from an MSIX package either: it refuses to, because it is not confined
there as the host asks.

The upgrade code, `34A2FC1E-0A10-48B1-8FE7-86661EFFA227`, identifies tsubame to
Windows Installer and must not change: two installations would stand side by
side. The publisher shown in Settings > Apps is `build-installer.ps1
-Manufacturer`, by default `tsubame`.

## Signing

The installer and the programs in it have no Authenticode signature, so
Windows shows an unknown publisher and SmartScreen warns about a downloaded
installer. The updater does not rely on Authenticode: it checks the project's
own signatures before it installs anything
([updater.md](updater.md#authenticity)). The release workflow has Authenticode
signing through SignPath prepared behind the switch `SIGNING` (`off` or
`signpath`), which is off
([release-ci.md](release-ci.md#authenticode-through-signpath-prepared-off)).
