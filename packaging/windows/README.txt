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
  fetch-model.ps1              optional: downloads the language model that
                               checks conversions (74 MB, not in this
                               package), from the address and with the
                               SHA-256 that models.lock pins
  tsubame-host.exe             the engine host (64-bit, no window)
  tsubame-infer.exe            the inference program: runs the model, in a
                               process of its own with reduced rights; does
                               nothing until a model is installed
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

tsubame's programs make no network connections and keep no log of what is
typed. The one thing that uses the network is fetch-model.ps1, when you run
it: it downloads one file and checks it against models.lock.
