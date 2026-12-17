# The Windows installer

tsubame for Windows is installed by one MSI package, `tsubame.msi`: per
machine, offline, silent if asked to be. It replaces `install.ps1` for
everyone who is not developing tsubame; the scripts stay in the package
for development and CI, which tests both ways of installing.

Built by [`scripts/build-installer.ps1`](../scripts/build-installer.ps1)
from [`packaging/windows/installer/tsubame.wxs`](../packaging/windows/installer/tsubame.wxs)
and the custom actions in [`packaging/windows/setup`](../packaging/windows/setup).
Why MSI and not MSIX: [msix.md](msix.md).

## Installing

Double-click `tsubame.msi`: the terms of use and the question about
automatic updates, then Windows asks for an administrator's consent (UAC),
then progress and a last page ([The pages](#the-pages)). The installation
directory is always `tsubame` in Program Files and cannot be changed, not
even from the command line ([why](#what-runs-elevated)).

Silently, from an elevated prompt or by management software:

```
msiexec /i tsubame.msi /qn /l*v install.log
```

| Property | Default | Meaning |
|---|---|---|
| `ENABLEFORUSER` | `1` | Add tsubame to the keyboards of the user who installs it (first installation only). `0` leaves every user's keyboards alone. |
| `NOAUTOSTART` | empty | `1`: do not start the engine host at sign-in; the text service starts it when first used. |
| `UPDATES` | the machine's answer, else empty | `1`: check for updates automatically; `0`: do not. The machine's answer ([updater.md](updater.md#the-question-and-where-the-answer-goes)); the box on the first page sets it. Given nothing, an installation keeps the answer the machine has, and a first installation leaves it unanswered: then nothing goes on the network until someone answers (in the settings, *Updates*; the question at first start is still to come). |

All three are *secure* properties: Windows Installer passes them on when it
elevates an installation started by a user (CI checks the package for
it).

Installed as the local system account (pushed by management software),
no user's keyboards are changed; each user adds tsubame in Settings.

Installed under another account than the one of the person who will type,
the steps done as "the installing user" (6, and the user's part of 7) are
done for that other account. This is the case when a standard user
starts the installation and an administrator approves it by typing their
own name and password into Windows' prompt ("over the shoulder"): Windows
Installer then works with the administrator's account, as designed
([Microsoft's Windows Installer notes](https://learn.microsoft.com/en-us/archive/blogs/rflaming/uac-in-msi-notes-when-general-custom-action-mitigation-fails);
read, not run: CI has one account). tsubame is added to the
administrator's keyboards, not the user's. The user adds it by hand in
that case: Settings > Time & language > Language & region > Japanese >
Language options > Add a keyboard. The same holds for an installation
from a prompt opened as another account.

### The pages

In Japanese when the display language of Windows is Japanese (the user's
choice in Settings > Time & language > Language & region, else the
machine's, else the language Windows was installed in), in English
otherwise. Each page is titled `tsubame`. The setup DLL's `PickLanguage`
reads the user's choice where Settings records it (the first of
`PreferredUILanguages` under `HKCU\Control Panel\Desktop`) and, when there
is none, asks Windows (`GetUserDefaultUILanguage`, which also follows a
policy). Windows Installer's registry search hands a list of languages to
the package as text that starts with a NUL, so a condition cannot read
the choice. Windows applies a new choice when the user next signs in; the
installer follows it at once (which is how CI switches the language: it
cannot sign in again).

- **The terms of use**, first: tsubame's licence (MIT or Apache 2.0, at
  the user's choice) and the notice of the model's licence
  (CC BY-SA 4.0, with its author and a link) in one scrolling text, a box
  to accept them, and the question about updates: *Check for updates
  automatically* (*更新を自動で確認する*), ticked, with what it does (once a
  day, github.com, nothing identifying sent, for everyone on the machine,
  changeable in the settings). The box shows the machine's answer when
  there is one (an upgrade). *Install* (with the administrator shield)
  waits for the terms to be accepted.
- **Progress**: *Installing*, *Updating*, *Removing* or *Repairing
  tsubame*, a bar, and *Cancel*.
- **The last page**, which says what happened: after a first installation,
  that tsubame was added to the user's keyboards, that Windows key + Space
  switches to it, where to add it if it is not listed, and that programs
  already open may need a restart; after an upgrade, that programs already
  open use the new version after they are restarted and type with the
  previous one until then; after a removal, that the user's dictionary,
  learning and settings were kept.
- **Run again when installed**: *Repair* or *Remove*.
- Windows Installer's own: *Cancel the setup?*, its error messages, a page
  for programs in use (offered only when a file being replaced is held by
  a program with a window; *Continue* is the first answer, as the text
  service is set aside, not replaced in place), and the pages after a
  failure and after cancelling.

`msiexec /qn` shows none of them and asks nothing; the properties above
answer instead. The pages are the package's own tables
([`pages.wxs`](../packaging/windows/installer/pages.wxs)), not WiX's
`WixUI` pages, which would put a custom action DLL of WiX's and its
bitmaps into the package ([The tool](#the-tool-and-what-runs-on-users-machines)).
Nothing on them runs code. The licence page's text is made by
`build-installer.ps1` from
[`licence-ja.txt`](../packaging/windows/installer/licence-ja.txt) or
[`licence-en.txt`](../packaging/windows/installer/licence-en.txt) and the
licences the package installs (`licenses\`).

What it does, in order:

1. If an older version is installed, removes it first, in the same
   transaction (below).
2. If files of an installation by `install.ps1` are in
   `C:\Program Files\tsubame`, sets aside those a running program may hold
   and stops tsubame's own programs (the engine host, the inference
   program, the settings program). `install.ps1`, `uninstall.ps1` and the
   readme that explains them are removed.
3. Copies the files to `C:\Program Files\tsubame`: what `install.ps1`
   installs (the programs, both text service DLLs, the dictionary, the
   command-line tool `tools\tsubame.exe`, licences, `diagnose.ps1`,
   `fetch-model.ps1`), but not the two scripts that install and uninstall
   without the installer, their readme, the test probes
   (`tools\tsubame-tsf-probe.exe`, 64-bit and 32-bit), or the ARM64 DLL
   that is not supported yet. The probes are test tools, run elevated by
   CI and by testers, with no use on a machine for daily typing; they stay
   in the CI package `tsubame-windows` (owner's decision on N1 of the
   [second security review](security-review-2026-12-12-round2.md));
   [windows-testing.md](windows-testing.md#diagnostics) says how
   to run them against an installation. A release build also has
   the model, `models\zenz-v3.2-small.gguf`, checked against
   `models.lock` when the package is built; test builds from pull
   requests and `main` have none, and `fetch-model.ps1` is installed with
   them.
4. The engine host's sign-in entry (`HKLM\...\Run`, as `install.ps1`),
   three shortcuts in the Start menu for all users: the settings, the
   dictionary tool, word registration, each with tsubame's icon, the
   swallow; tsubame's programs excluded
   from Windows Error Reporting for all users
   ([below](#no-crash-reports-of-tsubames-programs)); and the key that
   holds the machine's answer about automatic updates,
   `HKLM\SOFTWARE\tsubame\Update`, with the answer when there is one
   (value `Automatic`, a DWORD, 1 or 0). Its access list is the package's
   own and inherits nothing: the system account and administrators have
   it all; users may read it and set its values (anyone may change the
   answer, as decided in [updater.md](updater.md#decisions-for-the-owner)),
   not make subkeys or links in it or change who may. And the updater's
   scheduled task, `tsubame-update`, registered with Windows' own
   `schtasks.exe` from `update-task.xml`, which is installed beside the
   programs (UTF-16, as Windows' task files are): `tsubame-update.exe
   scheduled` once a day as the local system account; users may run it
   (*Check now*) and nothing more ([updater.md](updater.md#one-program-the-only-one-on-the-network)).
   Registered again by an upgrade and a repair; taken back if a first
   installation fails; deleted when tsubame is uninstalled (not when a
   newer version replaces it), and registered again if that uninstallation
   fails.
5. Registers the text service, 64-bit and 32-bit, with `regsvr32`: the
   DLL's own `DllRegisterServer`, which calls
   `ITfInputProcessorProfileMgr::RegisterProfile` as Microsoft's
   requirements for input methods ask. If either fails, the installation
   fails and everything is taken back (Windows Installer's rollback; CI
   checks it with a DLL that cannot be loaded).
6. Adds tsubame to the installing user's keyboards with `InstallLayoutOrTip`
   (`0411:{class}{profile}`), as Microsoft recommends for an input method
   that should be usable at once. Windows adds Japanese to the user's
   languages if it is not there (CI checks this: a user with English only
   gets Japanese with tsubame and, on the runner, the US keyboard layout).
7. Removes what earlier versions can leave behind (installing and
   upgrading; a repair removes nothing): the firewall rules that test
   builds added before the inference process ran in an AppContainer; and,
   as the installing user, that user's own AppContainer profiles of
   inference processes whose engine host was killed at the wrong moment
   (Windows' `DeleteAppContainerProfile`; a profile whose host still runs
   is left alone). Other users' profiles are not the installer's to touch
   ([What runs elevated](#what-runs-elevated)).
8. When the installation has succeeded (a *commit* action, so that a
   failure can still put everything back): deletes the files set aside, or
   has Windows delete them when it next starts if a program still holds
   them.

Settings > Apps shows tsubame with its icon, the swallow (`ARPPRODUCTICON`;
[windows-frontend.md](windows-frontend.md#the-icon) says where the icon
comes from). The package carries `packaging/windows/icon/tsubame.ico` once,
in its `Icon` table; Windows Installer keeps it with its copy of the
package, in `%WINDIR%\Installer\{product code}`, and both the Apps entry
and the three shortcuts take it from there. The programs carry the same
icon themselves.

The files inherit their access list from `C:\Program Files`, which lets
AppContainers (sandboxed applications) read and execute them. `install.ps1`
grants that on the two DLLs explicitly if an administrator has taken it
away; the installer does not, and CI checks the inherited list.

### No crash reports of tsubame's programs

When a program crashes, Windows Error Reporting can send a report to
Microsoft, and a report can carry a dump of the program's memory. The
programs of tsubame that hold what is typed or the user's words are
excluded from it for the whole machine (owner's decision on O5 of the
[security review](security-review-2026-12-12.md)):

| Program | Holds |
|---|---|
| `tsubame-host.exe`, the engine host | the text being composed, the user dictionary, learning, the input history |
| `tsubame-infer.exe`, the inference process | the text it converts |
| `tsubame-settings.exe`, the settings and word registration | the user dictionary while it is shown |
| `tools\tsubame.exe`, the command-line tool | the user dictionary it lists or imports, the text it converts |

`tsubame_setup.dll` (the installer's actions) is not among them: it runs
inside Windows Installer and handles no text. The text service DLL runs
inside the applications the user types in; their crash reports are the
applications' own, which an installer cannot change
([user-data.md](user-data.md#crash-reports)).

How: the exclusion is the one Windows' own
[`WerAddExcludedApplication`](https://learn.microsoft.com/en-us/windows/win32/api/werapi/nf-werapi-weraddexcludedapplication)
makes with `bAllUsers` set, a value named by the program's file name under
`HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\ExcludedApplications`
(Microsoft documents the key in
[WER Settings](https://learn.microsoft.com/en-us/windows/win32/wer/wer-settings)).
The installer writes these four values with Windows Installer's own
Registry table, not with a custom action: they are installed, repaired
and rolled back with the rest, and the uninstallation removes exactly
these four values, not the key and not other programs' values in it. An
installation by `install.ps1` does not add them.

What CI checks: before installing, CI excludes a made-up program name
with `WerAddExcludedApplication` itself; after installing, upgrading and
repairing (with one of the values deleted beforehand), each of tsubame's
four values must be there with the same type and data as the made-up
program's; after uninstalling, and after the installation that fails and
is rolled back, none of them, and the made-up program's value is still
there. Whether Windows then really sends nothing
when one of these programs crashes is not tested: CI crashes no program.

## Upgrading while tsubame is in use

The text service is loaded into every program a user types in, Explorer
included, so an upgrade nearly always meets the DLL in use. What happens:

- Windows Installer's own handling of files in use is off
  (`MSIRESTARTMANAGERCONTROL=Disable`). With it on, Windows Installer
  offers to close every program that has the DLL loaded, and in a silent
  installation it [always closes them](https://learn.microsoft.com/en-us/windows/win32/msi/using-windows-installer-with-restart-manager).
- The older version is removed first, inside the same transaction
  (`RemoveExistingProducts` right after `InstallInitialize`). Its removal
  knows it is part of an upgrade: it stops tsubame's own programs, renames
  the files a program may hold (`.exe`, `.dll`, `.dic`) to
  `<name>.old-<product code>` (a file in use can be renamed, not
  replaced), and leaves the registration and every user's keyboards alone.
- The new files are written under the old names, and registered again.
- After success, the renamed files are deleted; those still loaded are
  deleted when Windows next starts (`MoveFileEx` with
  `MOVEFILE_DELAY_UNTIL_REBOOT`).
- If anything fails, the transaction is rolled back: the renamed files are
  put back and the older version is as it was.

What the user sees: no program is closed except tsubame's own engine host
(and the settings window, if open); no restart is asked for (`msiexec`
ends with 0, not 3010). Programs that were running keep the old text
service until they are restarted; it starts the new engine host when it
next needs one, and the host still speaks the old text service's protocol
version ([ipc-protocol.md](ipc-protocol.md#handshake-and-versions)), so
typing goes on. Programs started after the upgrade load the new DLL. The
last page says so; a silent upgrade (as by the updater,
[updater.md](updater.md)) says nothing itself. Afterwards, a program that
runs a text service of this version or later (not v0.1.0 to v0.3.0) has
two lines under its first list that say it runs the previous version and
that reopening it brings the new one
([windows-frontend.md](windows-frontend.md#candidate-window)), and the
settings program's 更新 page names the programs that still have a file
set aside loaded, whichever version they run
([updater.md](updater.md#installing-while-the-text-service-is-loaded)).
CI checks both: the note with a text service built to say it is 0.1.0,
and the page in the upgrade below, where Restart Manager must name both
programs that hold the earlier build and neither once they have ended.

The machine-wide settings key `HKLM\SOFTWARE\tsubame` (the trace switch of
`diagnose.ps1`) is removed with the older version, so tracing is off again
after an upgrade. The answer about automatic updates in it is kept: the
installation reads it before the older version goes and writes it again
(unless `UPDATES` or the first page gives another).

CI upgrades an earlier build while a 64-bit and a 32-bit program have the
DLL loaded and the engine host runs, and checks each point above (step
"Installer: upgrade while programs have the text service loaded" in
`windows.yml`, [`scripts/ci-installer-checks.ps1`](../scripts/ci-installer-checks.ps1)).
Test builds all carry the source's version; same-version builds replace
each other. A newer version is never replaced by an older one.

## Uninstalling

Settings > Apps > tsubame > Uninstall, or `msiexec /x tsubame.msi /qn`.
It takes tsubame out of the keyboards of the user who uninstalls, removes
the registration (`regsvr32 /u`, then, as `uninstall.ps1` does, the
class's and the text service's keys if anything of them is left; CI found
the latter left after `regsvr32 /u`), stops tsubame's programs, removes the files (those still
loaded when Windows next starts), the Start menu folder, the sign-in entry,
`HKLM\SOFTWARE\tsubame` (with the answer about automatic updates), the four exclusions from Windows Error Reporting
(and no other program's) and the left-overs of step 7 (the uninstalling
user's own profiles, as that user; not other users'). The user's own data
(`%LOCALAPPDATA%\tsubame`: user dictionary, learning, settings) stays, as
with `uninstall.ps1`. Other users' keyboard lists can keep an entry for
the text service, as with `uninstall.ps1`; what Windows shows them for it
was not checked.

CI's bar is the uninstall checks of the `install.ps1` installation, the
same checks, plus: no directory, no keyboard entry, no entry in Settings >
Apps.

## What runs elevated

A per-machine installation runs most of its work as the local system
account. The rule for tsubame's part of it:

> An action that is not impersonated (that runs as the local system
> account) touches only the installation directory, the machine's
> registry (`HKLM`), and processes running from the installation
> directory. Anything in a user's profile or registry is done
> impersonated, as that user, or not at all.

Why: a user's profile folder and registry hive are the user's to change.
An elevated action that follows a path in them can be steered by that
user, with a junction or a link planted where the action looks, or a
folder swapped between the action's check and its use, into deleting or
changing what the user may not. The installation directory gets the same
care: it is fixed to Program Files, where only administrators can write.

| Action | Runs as | Touches |
|---|---|---|
| `SetAsideFiles`, `PutBackFiles` | system | files in the installation directory (renamed) |
| `StopPrograms` | system | tsubame's programs whose image is in the installation directory |
| `regsvr32` (register, unregister) | system | the text service's DLL in the installation directory; its `DllRegisterServer` writes the class and the input profile under `HKLM` |
| `RemoveLeftovers` | system | the firewall rules of early test builds (the machine's firewall policy); uninstalling, the text service's keys under `HKLM` that `regsvr32 /u` left |
| `RemoveOldFiles` | system | files in the installation directory (deleted, or deleted when Windows next starts, which `HKLM` records) |
| `EnableForUser`, `DisableForUser` | the installing user | that user's keyboards (`InstallLayoutOrTip`) |
| `RemoveOwnProfiles` | the installing user | that user's AppContainer profiles named `tsubame.inference.*` whose engine host does not run, removed by Windows (`DeleteAppContainerProfile`) |
| `PickLanguage` | the user who runs the installer, before its first page | nothing: it reads the user's display language (their registry, else `GetUserDefaultUILanguage`) and puts the pages in Japanese when it is Japanese |

Windows Installer's own tables add the files, the sign-in entry (`HKLM`),
the exclusions from Windows Error Reporting (`HKLM`), the Start menu
shortcuts for all users and the entry in Settings > Apps.

**The installation directory cannot be changed.** Its identifier in the
package, `InstallDir`, has lower-case letters, which makes it a private
property: Windows Installer takes no value for it from a command line, and
the same holds for the directories under it and for Program Files itself
(`ProgramFiles64Folder`). The build reads the package back and fails if a
directory could be set from outside (only `TARGETDIR`, the root, is public
by Windows Installer's design, and nothing is installed into it directly).
Each elevated action of `tsubame_setup.dll` also checks the directory it is
given against Program Files as the machine's registry records it
(`ProgramFilesDir`), and does nothing, with a line in the log, if it is
anything but `tsubame` directly in it. CI installs with `InstallDir=` and
`INSTALLFOLDER=` pointing elsewhere and checks that nothing goes there.
The choice of directory that this takes away is the one that the security
of the elevated engine host also depends on
([ipc-security.md](ipc-security.md#sandboxed-and-elevated-processes)).

**Other users' left-overs are not the installer's.** An engine host that
is killed between registering an inference process's AppContainer profile
and deleting it leaves the profile behind: a folder in the user's
`AppData\Local\Packages` and two keys in the user's registry, per kill,
named `tsubame.inference.<process id>.<count>`. The installer removes the
installing user's own, as that user, and no one else's. Another user's
stay until that user's engine host deals with them; a host that later gets
the same process id replaces it already. Proposed (not part of this
change, which leaves the host alone): the engine host removes its own
user's left-over profiles when it starts, as that user, those whose host
process no longer runs. `uninstall.ps1`, the development script, follows
the same rule since the security review of 2026-12-12
([security-review-2026-12-12.md](security-review-2026-12-12.md)): before
it, it deleted the matching folders in every user's profile as an
administrator, following any junction a user had planted there.

**Repairing cleans up nothing.** A repair (Settings > Apps, or
`msiexec /f`) puts back what is missing and registers the text service
again; neither left-over action runs.

**CI's canary.** Before the installation, the upgrade, the repair and the
uninstallation, and before `uninstall.ps1` removes the installation of
`install.ps1`, CI plants junctions where a cleanup acting in other users'
profiles would look, all pointing at a canary folder with files outside
any profile: in another user's `Packages` folder (a user with a profile,
made for the test) a junction named `tsubame.inference.9.0` and a real
folder `tsubame.inference.9.1` with a junction inside; a third user's
`Packages` folder that is itself a junction to a folder outside any
profile holding a real `tsubame.inference.9.3`; and in the installing
user's own `Packages` a junction `tsubame.inference.9.2` that no profile
of the user has. After each step the canary's files and the junctions must
be intact. Separately, profiles left behind for the installing user must
go on installing, upgrading and uninstalling, stay on repairing, and stay
while a program named like the engine host runs with the process id in
their name.

## What CI checks

In the Windows job, on the same simulated fresh Windows (no Visual C++
runtime, a search path of Windows' own directories) after the
`install.ps1` installation has been tested and removed:

| Step | Checks |
|---|---|
| Build | the custom actions DLL passes clippy and the import allow-list (`msi.dll` allowed for it alone); three packages are built from the staged package; each passes Windows Installer's validation (ICE) and contains no custom action or binary but tsubame's DLL, `regsvr32`, Windows' `schtasks.exe` (registering and deleting the updater's task from the installed `update-task.xml`, elevated only) and property settings; tsubame's actions that work in a user's profile run as the user; no directory can be set from a command line; `ENABLEFORUSER`, `NOAUTOSTART` and `UPDATES` are secure; the pages are all there, no control on them starts a custom action, every text has its Japanese, the licence texts are RTF with both licences and the model's notice; the only access list the package sets is the update key's; a model is in a package exactly when one was given |
| A failed installation | a package whose 64-bit DLL needs the Visual C++ runtime fails with 1603 and leaves no file, registration, entry, shortcut, keyboard, scheduled task or exclusion from Windows Error Reporting |
| Install | for a user without Japanese among their languages: silent; in Program Files although the command line names another directory; registered in both views at the installed files; in the installing user's keyboards (what that adds to the user's languages is kept as evidence); sign-in entry; the four exclusions from Windows Error Reporting, each as `WerAddExcludedApplication` writes it; no installed file is to be deleted when Windows next starts; the installing user's profile left behind is removed; the canary is intact; the update key with its access list and no answer (nobody answered); the updater's scheduled task, running the installed updater as the local system account, which users may run and not change |
| Upgrade | as above, the profile of a running host stays, and an answer given since (no) is kept; the scheduled task; a 64-bit and a 32-bit ordinary program that hold the earlier text service keep it, and Restart Manager, asked as the settings window asks it (`tsubame-settings-check --older-apps`, medium integrity), names both for the files set aside; the 更新 page names them, by the description in their version information (Windows PowerShell's), in the light and the dark look (`installer/settings-updates-older*.png`); once they have ended it names neither (`installer/older-apps-*.txt`) |
| Repair | a missing file and a deleted exclusion from Windows Error Reporting are back; no left-over action ran; the installing user's profile left behind stays; registration, keyboard, sign-in entry; the answer about updates; the deleted scheduled task is back; the canary is intact |
| What it installed | every installed file is the staged package's, byte for byte (and `update-task.xml`, in UTF-16), and every file of the package is installed but the test probes and the scripts and readme of `install.ps1` (so the import check and everything tested through `install.ps1` holds for it); AppContainers may read the DLLs and no more; three shortcuts with intact Japanese names opening the right windows; the sign-in entry; Settings > Apps; tsubame's icon as Windows takes it out of each file (`ExtractIconEx`), pixel for pixel the committed `tsubame.ico` at the same size: the input profile's in both registry views (an installed DLL, index -101), every program's and DLL's, the three shortcuts' (from the package's copy of the icon, byte for byte the committed file) and the Apps entry's (the product's `ProductIcon`, the same copy); `diagnose.ps1` |
| Pictures | for a person to look at, nothing failed by them: the screen with the settings program's window (its title bar and taskbar button), the list of input methods opened with Win+Space (tsubame's row shows its icon), and tsubame's entry in Settings > Apps, searched for (`icon-*.png`) |
| Updater | with no answer, a check fetches nothing, and a standard user may start the task (which ends at once, making nothing) and may not delete it; yes and *Check now*, with a firewall rule blocking the updater (so that it can never install a release in CI): the task as the local system account fails its check, keeps the time, the result and a log, takes the request, and makes the download directory with only the system's and administrators' rights, inherited by the state, the log and the lock; `status.txt` alone has users' reading, and a standard user opening each by its full path, as the settings program does, can read it and not `state.txt`; on the network, an administrator's check asks GitHub and says what the latest release offers (it never downloads or installs); an organisation's policy of no stops it. What it said is kept as evidence (`updater.txt`) |
| An update (not on pull requests) | the earlier build installed, then the newer one installed by the installed updater, run by its own task as the local system account (`install-file`, what an update does once its download has checked out): the installer copied into the download directory and impossible to open for writing while `msiexec` has it, the running updater set aside (what is left of it deleted when Windows next starts), the task registered again with its own definition while it ran, no installer left; then removed. What the updater and `msiexec` said is kept as evidence (`self-update.txt`) |
| Type through it | no probe was installed; the CI package's probes, copied into a folder of their own in Program Files for the run (where AppContainers may run them) and removed after it, in an ordinary program (the full run), an AppContainer, at low integrity, and a 32-bit program at low integrity |
| Uninstall | as above, and every profile the steps before left for the installing user is gone; none of the four exclusions from Windows Error Reporting is left and the made-up program's is; the scheduled task is gone; the canary is intact |
| Pages | pressed through with UI Automation, the display language set for the user: in English, *Cancel* asks, *Yes* ends on the cancelled page and nothing is installed (1602); the earlier build installed through its pages (licence text in English with both licences and the model's notice, the updates box ticked, *Install* disabled until the terms are accepted, the box cleared: answer 0), the last page's text; in Japanese, the newer build over it (the box shows no, ticked: answer 1, the last page says it was updated), then run again, *Remove* (removed, the key gone). Each page's texts are the package's for that language and none of the other's. Pictures of the pages and their texts are kept as evidence (`page-*.png`, `page-*.txt`) |

The 64-bit elevated and 32-bit elevated typing runs are not repeated for
the installer: they load the same files through the same registration as
the runs above, and take four minutes.

## The tool, and what runs on users' machines

**What runs elevated on a user's machine during installation:** Windows
Installer (part of Windows), `regsvr32` (part of Windows), `netsh` (part of
Windows, to delete the old firewall rules; found through
`GetSystemDirectoryW`, not the environment), and tsubame's own code: the
text service's `DllRegisterServer` and `tsubame_setup.dll`. Nothing else.
What each may touch: [What runs elevated](#what-runs-elevated).
`tsubame_setup.dll` is Rust with one dependency, Microsoft's `windows-sys`
bindings, the version the workspace already uses; it is stored in the
package and not installed. Its actions never fail the installation: each
one's failure leaves a working tsubame (at worst a file deleted at the
next restart, or a keyboard the user adds by hand), and each logs what it
did into the installation's log (`tsubame setup:` lines).

**The build tool:** WiX Toolset 5.0.2, the .NET tool package `wix` from
nuget.org.

- Source: <https://github.com/wixtoolset/wix>, the package's own
  `nuspec` names commit `aa65968c419420d32e3e1b647aea0082f5ca5b78`.
  Licence MS-RL. A .NET Foundation project; Mozc's Windows installer is
  built with the same version.
- Pinned by SHA-256 in `build-installer.ps1`
  (`f30ef0c74e2a986126539c5780be93ac24e8136eaf723b1937b26272703ae173`),
  checked before anything in the package runs. When it was pinned, the same
  file's SHA-512 was compared with nuget.org's own record of the package.
- It runs on the build machine only. No WiX extension is used, so no code
  of WiX's is in the package (its UI and utility extensions would add
  custom action DLLs: `WixUI_Minimal`'s licence page has a *Print* button
  that runs `WixUIPrintEula` from WiX's `uica.dll`). The installer's pages
  are written in the package's own tables instead ([The pages](#the-pages)). `build-installer.ps1` reads the package's
  `CustomAction` and `Binary` tables back after every build and fails on
  anything else.
- Why not a newer WiX: version 6 introduced the
  [Open Source Maintenance Fee](https://opensourcemaintenancefee.org/) for
  its binary releases, and version 7 (the current one, 7.0.1 of
  2026-10-26) enforces accepting its EULA (`-acceptEula`). The fee applies
  to users of the binary releases "as part of revenue-generating
  activities" with an annual gross revenue of at least US$10,000; it does
  not apply to binaries compiled from source. Version 5.0.2 (2024-10-05)
  has no such terms. The MSI format has not changed since; what a newer
  WiX would add is fixes and new features of the compiler. The owner
  decided to stay on 5.0.2 (below).

**Alternatives considered:**

| | For | Against |
|---|---|---|
| MSI with WiX (chosen) | Windows Installer is part of Windows: the code that runs elevated is Microsoft's and ours. Transactions with rollback, silent installation, logs, repair, upgrade rules; management software (Intune, Group Policy, Configuration Manager) deploys MSI natively. The Microsoft Store accepts MSI. | WiX's licence change above; MSI's file-in-use behaviour needs the custom actions described here. |
| MSIX | The Store's own format; clean uninstallation. | Cannot carry a text service: [msix.md](msix.md). |
| Inno Setup, NSIS (EXE installers) | Simpler scripting; Inno Setup is on GitHub's runners. | Their own installer engine (Pascal Script, NSIS's stub) runs elevated on every user's machine: more code of others in the path that matters. NSIS's had two privilege-escalation CVEs (2023-37378, 2025-43715). No MSI for management software. |
| Writing MSI tables directly (the `msi` Rust crate, `wixl`) | No .NET tool at build time. | Much less used than WiX; cabinet compression, validation and upgrade logic by hand. |

## Signing

Not done yet: there is no certificate. The owner decided (2026-12-12) that
the organization's name may appear in the code-signing certificate, so
the route is Azure Artifact Signing under the organization's identity. The
release workflow ([release.md](release.md#signing)) has the steps in place,
switched off until the signing account exists: it signs the programs and
DLLs before the package is built, so that what the package installs is
signed, and the package after.

## Decisions for the owner

Decided items keep their date; what is still open says so.

1. **The publisher's name** (`Manufacturer`, shown in Settings > Apps; the
   build's default is `tsubame`). It should match the name in the
   code-signing certificate. Decided (2026-12-12): the certificate is the
   organization's, so the publisher is the organization's name as Azure
   Artifact Signing validates it. It is not written in the repository: it
   reaches the build as an argument (`build-installer.ps1 -Manufacturer`)
   from a repository variable. Left to do: set that variable to the exact
   name of the validated certificate profile once validation is done;
   until then test builds say `tsubame`.
2. **WiX 5.0.2 or a current WiX.** Decided (2026-12-12): WiX stays at
   5.0.2. If a fix of a later version is ever needed: pay the maintenance
   fee (if it applies), or build WiX from its tagged source in CI and pin
   that.
3. **A minimal user interface** (a licence page and a last page that says
   programs already running use the new version after they are
   restarted). Decided (2026-12-12): wanted, before the first release,
   with the question about automatic updates on it. Built (TSU-61):
   [The pages](#the-pages). Not with WiX's `WixUI_Minimal`, which this
   document earlier said added no code: its licence page's *Print* button
   runs a custom action DLL of WiX's, and it brings WiX's bitmaps; the
   pages are the package's own tables, and the package still runs no code
   but tsubame's, `regsvr32` and Windows Installer's.
4. **Enabling for the installing user by default** (`ENABLEFORUSER=1`), as
   Mozc does and Microsoft recommends. Open; recommendation: keep.
5. **The upgrade code** `34A2FC1E-0A10-48B1-8FE7-86661EFFA227` identifies
   tsubame to Windows Installer for good; changing it after a release
   would leave two installations side by side. Nothing to decide unless
   the product is renamed.
