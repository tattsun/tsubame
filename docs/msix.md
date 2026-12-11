# Can tsubame be an MSIX package?

**No.** An MSIX package can carry the engine host and the settings
program, but not the text service: Windows does not let any process
outside the package load a DLL from the package's folder, and every
program a person types in is outside it. Nothing in MSIX registers a text
service either. And the inference process does not run from a package:
it refuses to, because it is not confined there as the host asks. Microsoft's documentation says the
first two in general terms; the experiment below shows all three for
tsubame, on the CI runner.

So tsubame is installed by an MSI ([installer.md](installer.md)), and a
Microsoft Store listing would be that MSI, which the Store does not update
([updater.md](updater.md#the-store)).

How each claim below is known is marked: **run** (observed on the runner,
in the run linked at the end) or **read** (Microsoft's documentation, with
the date of the page as shown on 2026-12-11). The experiment was written,
and its output and the documentation were read, by an AI model, not by a
person; the run's artifact has the raw observations for checking.

## The experiment

[`scripts/msix-experiment.ps1`](../scripts/msix-experiment.ps1), run by
[`msix-experiment.yml`](../.github/workflows/msix-experiment.yml) (by hand
only), on a GitHub Windows runner (Windows Server 2025, build 26100):

- It packs the `tsubame-windows` package of the newest successful `main`
  run, with the model, into an MSIX package, twice (versions 1.0.0.0 and
  1.0.1.0), with the Windows SDK's `makeappx`.
- It signs both with a certificate made inside the job and trusted on that
  runner only. The certificate is never written to the repository or
  uploaded, and the packages are not uploaded either.
- The manifest has two full-trust applications, the settings program and
  the engine host. The text service's class is declared as packaged COM
  (`com:SurrogateServer` with the DLL), the only in-process COM declaration
  MSIX documents for ordinary packages.
- It installs the package for the runner's user, looks at what Windows
  registered and where, and runs the probe that CI uses for the ordinary
  installation, in the same five kinds of process.
- It updates the package while tsubame runs from it, then uninstalls it
  and looks at what is left.

Every observation is a line of `results.txt` in the run's artifact
`msix-experiment`, also in the run's summary.

## The answers

| Question | Answer | How known |
|---|---|---|
| Does installing register the text service? | **No.** The packaged COM declaration lands in a private catalog (`HKCR\PackagedCom\Package\<package>\Class\{class}`), not in the registry the Text Services Framework reads. Nothing appears under `HKLM\SOFTWARE\Microsoft\CTF\TIP`. MSIX has no manifest extension for input methods. | run; read (*extensions* 2026-09-27, schema reference 2026-06-17) |
| Can a program outside the package create the class from that catalog? | **No.** `CoCreateInstance(CLSCTX_INPROC_SERVER)` fails with `REGDB_E_CLASSNOTREG` (0x80040154), elevated and not. Microsoft: packaged COM "will not work for application extensions that rely upon directly reading the registry", and in-process modules loaded into processes outside the package "isn't permitted". | run; read (*Prepare to package*, 2025-06-10) |
| Can the text service be registered as `install.ps1` does? | **No.** Elevated `regsvr32` cannot load the DLL from the package's folder (exit code 3, both DLLs). `RegisterProfile` from an ordinary program outside the package fails with `E_FAIL` (0x80004005): the profile lives under `HKLM`. | run |
| Registered from inside the package (as the package's own application)? | **Not observed.** Commands do run inside the package (a file written by `cmd` and by PowerShell started as either application appeared), but the experiment's own registration step did not report back within 90 s, four times. Microsoft: in a package, creating an `HKLM` key or opening one for writing "will result in an access-denied failure"; registry writes go to a per-user virtual hive. | run (partly); read (*Prepare to package*; *MSIX containerization overview*, 2026-04-15) |
| Does the DLL load from the install location into an ordinary, an elevated, an AppContainer, a low-integrity process? | **No, into none of them.** With the registration made from copies outside the package and then pointed at the package's DLLs, the probe ran as in CI: ordinary 64-bit, elevated 64-bit, elevated 32-bit, AppContainer, low integrity. In every run tsubame is selected but its DLL is never loaded (*activations: 0*). A plain `LoadLibrary` from an ordinary program fails with `ERROR_ACCESS_DENIED`. | run |
| Why | The package's files are readable by everyone, but executable only by the package's own processes. Their security descriptor has the conditional entry `(XA;ID;0x1200a9;;;BU;(WIN://SYSAPPID Contains "<package family>"))`: read and execute for users only in a process of that package. Other processes get read alone (`FR`). Microsoft says the same of the one in-process COM declaration it has: it "doesn't work for most normal packages due to ACLs on the install location that prevent the package's dlls from being loaded outside the package". | run (`icacls`, SDDL); read (*com4:Extension*, 2026-06-17) |
| Registration only for the current user (`HKCU`), as code without elevation could write it? | **No.** `ActivateProfile` fails with `E_FAIL`; the framework does not take a text service registered under `HKCU` alone. | run |
| Do the host and the inference process start from the package? | The host **yes**: started from the package's folder by any program, it runs with the package's identity. The inference process **no, not usefully**: the packaged host starts it, and it refuses to run because it does not find itself confined as the host asks (a less privileged AppContainer, low integrity, the mitigation policies). The host reports "the inference process could not be confined" and the neural lane stays off. Which of the inference process's checks failed was not looked into. | run |
| Where does the user's data go? | Into the package's private storage, `%LOCALAPPDATA%\Packages\<package family>\LocalCache\Local\tsubame`, not `%LOCALAPPDATA%\tsubame`: a word added through the packaged host with `tsubame userdict add` landed there. | run |
| Does it survive an update while in use? | Not while the DLL is loaded, because no program outside the package can load it. With the package's engine host running, the update fails: `0x80073D02`, "resources it modifies are currently in use … the following apps need to be closed". With `-ForceApplicationShutdown` it succeeds: the host is killed, and the old version's folder is gone at once. A registration made outside the package, as above, then points at that deleted folder; the path changes with every version. Microsoft: "Do not service a package while it's in use". The Store closes a running app to update it. | run; read (*MSIX servicing while in use*, 2026-09-01; *extensions* page) |
| Does uninstalling leave anything behind? | Nothing that the package made: its folders, the packaged COM catalog and the private storage are removed. That includes the user dictionary and learning, which `uninstall.ps1` and the MSI keep. A registration made outside the package stays, pointing at a deleted folder. | run; read (*behind the scenes*, 2026-09-30) |

## What would change the answer

- **Packages with external location** ("sparse packages", `uap10:AllowExternalContent`,
  [*Grant package identity by packaging with external location*](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/grant-identity-to-nonpackaged-apps), 2026-10-03)
  give identity to files installed by another installer. The files stay
  where that installer put them, with its access list, so a text service
  could be loaded. But then the MSI does the work, and the package adds
  only identity, which tsubame does not need. Microsoft also says such a
  package "is not itself Store-submitted" (*choose distribution path*,
  2026-10-07) (read).
- A manifest extension for input methods, or a change to the access list
  on package folders. Neither exists in the documentation read on
  2026-12-11.

## Sources

- Microsoft Learn, *Prepare to package a desktop application*:
  <https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-prepare>
- *com4:Extension*:
  <https://learn.microsoft.com/en-us/uwp/schemas/appxpackage/uapmanifestschema/element-com4-extension>
- *MSIX containerization overview*:
  <https://learn.microsoft.com/en-us/windows/msix/msix-containerization-overview>
- *Behind the scenes of your packaged desktop application*:
  <https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-behind-the-scenes>
- Microsoft's MSIX blog, *MSIX servicing while in use* (2026-09-01).
- *Choose a distribution path*:
  <https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/choose-distribution-path>

The run: <https://github.com/tattsun/tsubame/actions/runs/48795695691>.
An earlier run of the same steps,
<https://github.com/tattsun/tsubame/actions/runs/48792543205>, saw the
same, except that it did not get as far as the inference process.
