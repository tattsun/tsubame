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
  tsubame-host.exe             the engine host (64-bit, no window)
  tsubame.dic                  the dictionary, compiled from Mozc's
                               open-source dictionary data
  x64\tsubame_tsf.dll          the text service for 64-bit programs
  x86\tsubame_tsf.dll          the text service for 32-bit programs
  tools\                       the command-line tool and the test probe
  unsupported\arm64\           an ARM64 build of the text service that has
                               never been loaded by anything; not installed
  licenses\                    tsubame's licenses and the notices of the
                               third-party material in this package
  docs\                        the testing guide and the design notes
  BUILD-INFO.txt               the commit this was built from

Quick start (elevated Windows PowerShell, in this directory):

  powershell -ExecutionPolicy Bypass -File .\install.ps1

To remove:

  powershell -ExecutionPolicy Bypass -File "$env:ProgramFiles\tsubame\uninstall.ps1"

tsubame makes no network connections and keeps no log of what is typed.
