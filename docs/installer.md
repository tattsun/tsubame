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

Double-click `tsubame.msi`. Windows asks for an administrator's consent
(UAC); a progress window follows and closes by itself. The package has no
dialogs of its own yet: no licence page, no choice of directory, no final
message (see [Decisions](#decisions-for-the-owner)).

Silently, from an elevated prompt or by management software:

```
msiexec /i tsubame.msi /qn /l*v install.log
```

| Property | Default | Meaning |
|---|---|---|
| `ENABLEFORUSER` | `1` | Add tsubame to the keyboards of the user who installs it (first installation only). `0` leaves every user's keyboards alone. |
| `NOAUTOSTART` | empty | `1`: do not start the engine host at sign-in; the text service starts it when first used. |

Installed as the local system account (pushed by management software),
no user's keyboards are changed; each user adds tsubame in Settings.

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
   tools, licences, `diagnose.ps1`, `fetch-model.ps1`), but not the two
   scripts that install and uninstall without the installer, their readme,
   or the ARM64 DLL that is not supported yet. A release build also has
   the model, `models\zenz-v3.2-small.gguf`, checked against
   `models.lock` when the package is built; test builds from pull
   requests and `main` have none, and `fetch-model.ps1` is installed with
   them.
4. The engine host's sign-in entry (`HKLM\...\Run`, as `install.ps1`), and
   three shortcuts in the Start menu for all users: the settings, the
   dictionary tool, word registration.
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
7. Removes what earlier versions can leave behind: AppContainer profiles
   of inference processes whose engine host was killed at the wrong
   moment, for every user of the machine, and the firewall rules that test
   builds added before the inference process ran in an AppContainer.
8. When the installation has succeeded (a *commit* action, so that a
   failure can still put everything back): deletes the files set aside, or
   has Windows delete them when it next starts if a program still holds
   them. It also takes back the deletions at the next start that name a
   file it has just installed: `uninstall.ps1`, run while programs had
   tsubame loaded, leaves such deletions at the files' own names, and
   Windows would otherwise delete the new files when it restarts.

The files inherit their access list from `C:\Program Files`, which lets
AppContainers (sandboxed applications) read and execute them. `install.ps1`
grants that on the two DLLs explicitly if an administrator has taken it
away; the installer does not, and CI checks the inherited list.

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
installer says none of this, because it has no dialogs; the release notes
and the updater should.

The machine-wide settings key `HKLM\SOFTWARE\tsubame` (the trace switch of
`diagnose.ps1`) is removed with the older version, so tracing is off again
after an upgrade.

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
`HKLM\SOFTWARE\tsubame` and the left-overs of step 7. The user's own data
(`%LOCALAPPDATA%\tsubame`: user dictionary, learning, settings) stays, as
with `uninstall.ps1`. Other users' keyboard lists can keep an entry for
the text service, as with `uninstall.ps1`; what Windows shows them for it
was not checked.

CI's bar is the uninstall checks of the `install.ps1` installation, the
same checks, plus: no directory, no keyboard entry, no entry in Settings >
Apps.

## What CI checks

In the Windows job, on the same simulated fresh Windows (no Visual C++
runtime, a search path of Windows' own directories) after the
`install.ps1` installation has been tested and removed:

| Step | Checks |
|---|---|
| Build | the custom actions DLL passes clippy and the import allow-list; three packages are built from the staged package; each passes Windows Installer's validation (ICE) and contains no custom action or binary but tsubame's DLL, `regsvr32` and property settings; a model is in a package exactly when one was given |
| A failed installation | a package whose 64-bit DLL needs the Visual C++ runtime fails with 1603 and leaves no file, registration, entry, shortcut or keyboard |
| Install | for a user without Japanese among their languages: silent; registered in both views at the installed files; in the installing user's keyboards (what that adds to the user's languages is kept as evidence); sign-in entry; no installed file is to be deleted at the next start (the `install.ps1` removal before leaves such deletions) |
| Upgrade | as above |
| What it installed | every installed file is the staged package's, byte for byte (so the import check and everything tested through `install.ps1` holds for it); AppContainers may read the DLLs and no more; three shortcuts with intact Japanese names opening the right windows; the sign-in entry; Settings > Apps; `diagnose.ps1` |
| Type through it | the probe in an ordinary program (the full run), an AppContainer, at low integrity, and a 32-bit program at low integrity |
| Uninstall | as above |

The 64-bit elevated and 32-bit elevated typing runs are not repeated for
the installer: they load the same files through the same registration as
the runs above, and take four minutes.

## The tool, and what runs on users' machines

**What runs elevated on a user's machine during installation:** Windows
Installer (part of Windows), `regsvr32` (part of Windows), `netsh` (part of
Windows, to delete the old firewall rules), and tsubame's own code: the
text service's `DllRegisterServer` and `tsubame_setup.dll`. Nothing else.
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
  custom action DLLs). `build-installer.ps1` reads the package's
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
  WiX would add is fixes and new features of the compiler. A decision for
  the owner, below.

**Alternatives considered:**

| | For | Against |
|---|---|---|
| MSI with WiX (chosen) | Windows Installer is part of Windows: the code that runs elevated is Microsoft's and ours. Transactions with rollback, silent installation, logs, repair, upgrade rules; management software (Intune, Group Policy, Configuration Manager) deploys MSI natively. The Microsoft Store accepts MSI. | WiX's licence change above; MSI's file-in-use behaviour needs the custom actions described here. |
| MSIX | The Store's own format; clean uninstallation. | Cannot carry a text service: [msix.md](msix.md). |
| Inno Setup, NSIS (EXE installers) | Simpler scripting; Inno Setup is on GitHub's runners. | Their own installer engine (Pascal Script, NSIS's stub) runs elevated on every user's machine: more code of others in the path that matters. NSIS's had two privilege-escalation CVEs (2023-37378, 2025-43715). No MSI for management software. |
| Writing MSI tables directly (the `msi` Rust crate, `wixl`) | No .NET tool at build time. | Much less used than WiX; cabinet compression, validation and upgrade logic by hand. |

## Signing

Not done yet: there is no certificate. The release workflow (a separate
change) is to sign the programs and DLLs before the package is built, so
that what the package installs is signed, and the package after.

## Decisions for the owner

1. **The publisher's name** (`Manufacturer`, shown in Settings > Apps; the
   build's default is `tsubame`). It should match the name in the
   code-signing certificate, which is not decided. Recommendation: decide
   it with the certificate; until then `tsubame`.
2. **WiX 5.0.2 or a current WiX.** Recommendation: stay on 5.0.2 while it
   builds what is needed; if a fix of a later version is needed, either
   pay the maintenance fee (if it applies) or build WiX from its tagged
   source in CI and pin that.
3. **A minimal user interface** (a licence page and a last page that says
   programs already running use the new version after they are
   restarted). WiX's `WixUI_Minimal` adds no custom action code to the
   package but needs WiX's UI extension at build time, a second pinned
   package. Recommendation: add it, before the first release.
4. **Enabling for the installing user by default** (`ENABLEFORUSER=1`), as
   Mozc does and Microsoft recommends. Recommendation: keep.
5. **The upgrade code** `34A2FC1E-0A10-48B1-8FE7-86661EFFA227` identifies
   tsubame to Windows Installer for good; changing it after a release
   would leave two installations side by side. Nothing to decide unless
   the product is renamed.
