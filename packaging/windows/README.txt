tsubame for Windows - test build
================================

This is an unsigned test build of tsubame, a Japanese input method, made by
the project's CI. It is meant for trying tsubame on a virtual machine or a
spare machine. Read docs\windows-testing.md first: it says how to install,
what to try, how to collect diagnostics, and how to get out if input stops
working.

Contents

  install.ps1, uninstall.ps1   install and remove (elevated PowerShell)
  diagnose.ps1                 prints the state of the installation
  check-load.ps1               says whether Windows can load tsubame on
                               this machine, and if not, why (install.ps1
                               and diagnose.ps1 run it)
  fetch-model.ps1              optional: downloads the language model that
                               checks conversions (74 MB, not in this
                               package), from the address and with the
                               SHA-256 that models.lock pins
  tsubame-host.exe             the engine host (64-bit, no window)
  tsubame-infer.exe            the inference program: runs the model, in a
                               process of its own with reduced rights; does
                               nothing until a model is installed
  tsubame-settings.exe         the settings window, word registration and
                               the dictionary tool (opened from the input
                               indicator's right-click menu, Ctrl+F7, or the
                               Start menu folder "tsubame")
  tsubame-update.exe           the updater; only the MSI installs it (its
                               scheduled task runs it), install.ps1 does
                               not
  tsubame.dic                  the dictionary, compiled from Mozc's
                               open-source dictionary data, Japan
                               Post's postal codes (one edition, named
                               in BUILD-INFO.txt) and names from Wikidata
                               and three other lists (THIRD_PARTY_NOTICES
                               says which); nothing updates it
  x64\tsubame_tsf.dll          the text service for 64-bit programs
  x86\tsubame_tsf.dll          the text service for 32-bit programs
  tools\                       the command-line tool and the test probe
                               (the MSI installs the tool, not the probe)
  unsupported\arm64\           an ARM64 build of the text service: not
                               supported, not tested, not installed
  licenses\                    tsubame's licenses and the notices of the
                               third-party material in this package
  docs\                        the testing guide and the design notes
  BUILD-INFO.txt               the commit this was built from and the
                               edition of the postal codes

On a machine you use every day, install with the MSI (tsubame.msi, the
artifact tsubame-windows-installer; docs/installer.md in the repository),
not with the scripts here: they run elevated with your environment and your
PowerShell settings, which every program you run can change. The scripts
are for development and testing.

Quick start for testing (elevated Windows PowerShell, in this directory):

  powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1

The package needs nothing else installed (no Visual C++ redistributable).
If install.ps1 fails it says why and removes what it had installed;
docs\windows-testing.md, "If the installation fails", says what to do then.

Your own words: the dictionary tool imports them (the import button), and
so does the window that offers it the first time tsubame is used. Or, in
ordinary PowerShell, not elevated (the file is the text file that
Microsoft IME's user dictionary tool or Google Japanese Input's Dictionary
Tool writes when you export, in UTF-16, Shift_JIS or UTF-8;
docs\windows-testing.md, "Your own words", names the menu items):

  & "$env:ProgramFiles\tsubame\tools\tsubame.exe" userdict import exported.txt --dry-run
  & "$env:ProgramFiles\tsubame\tools\tsubame.exe" userdict import exported.txt

Your user dictionary, what tsubame learned from your corrections and the
input history (what you committed, which the suggestions come from) are kept
in %LOCALAPPDATA%\tsubame. To delete them: end tsubame-host.exe in Task
Manager and delete that directory. Uninstalling does not delete it. See
docs\windows-testing.md, "Your own words".

To remove:

  powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\uninstall.ps1"

The programs install.ps1 installs make no network connections, and what
they keep of your typing is in the directory named above. The one thing that
uses the network is fetch-model.ps1, when you run it: it downloads one file
and checks it against models.lock.
