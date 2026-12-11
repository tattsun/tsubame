# Installs tsubame on this machine. Run from an elevated Windows PowerShell,
# in the directory this script is in:
#
#     powershell -ExecutionPolicy Bypass -File .\install.ps1
#
# What it does:
#   1. checks that Windows can load tsubame's DLLs and start its host on this
#      machine (check-load.ps1); if not, it says why and changes nothing,
#   2. copies the files to "%ProgramFiles%\tsubame" (writable by
#      administrators only; the text service runs inside other programs,
#      including elevated ones, so its files must not be writable by others),
#   3. makes sure that sandboxed applications (Store applications, the
#      Start menu's search, Settings) can load the text service: they read
#      the two DLLs and nothing else of tsubame,
#   4. registers the text service, 64-bit and 32-bit, with regsvr32,
#   5. makes the engine host start when a user signs in,
#   6. tells Windows Firewall to keep the inference program (the process
#      that runs the optional language model) off the network,
#   7. puts the settings, the dictionary tool and word registration in the
#      Start menu (folder "tsubame", for all users).
#
# It downloads nothing. The language model is optional and is fetched by a
# separate script that you run yourself: fetch-model.ps1.
#
# If a step after the first fails, it removes what it had installed (with
# uninstall.ps1) and says what, if anything, is left.
#
# It does not change any user's keyboard list unless -AddToLanguageList is
# given: see docs\windows-testing.md for how to select tsubame.
#
# Keep this file ASCII-only: Windows PowerShell 5.1 reads a script without a
# byte order mark in the system's legacy code page.

[CmdletBinding()]
param(
    # Also add tsubame to the Japanese keyboards of the user running the
    # script (adding Japanese to the language list if needed).
    [switch]$AddToLanguageList,
    # Do not start the engine host at sign-in; the text service starts it
    # when first used instead.
    [switch]$NoAutostart
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$Clsid = '{5D2A4971-57DA-45F1-975C-4A413454E9F7}'
$ProfileGuid = '{3517F251-76BE-44A2-81E0-D582196CAE09}'
$RunKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run'
$RunName = 'tsubame-host'
$FirewallRules = @('tsubame-infer-out', 'tsubame-infer-in')
# The Start menu folder of all users. Its shortcuts have Japanese names,
# spelled with character codes because this file is ASCII-only.
$StartMenu = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\tsubame'
function Get-Text([int[]]$Codes) { return -join ($Codes | ForEach-Object { [char]$_ }) }
$Shortcuts = @(
    # "tsubame no settei" (the settings)
    @{ Name = 'tsubame ' + (Get-Text @(0x306E, 0x8A2D, 0x5B9A)); Arguments = '' },
    # "tsubame jisho tsuuru" (the dictionary tool)
    @{ Name = 'tsubame ' + (Get-Text @(0x8F9E, 0x66F8, 0x30C4, 0x30FC, 0x30EB)); Arguments = 'dictionary' },
    # "tsubame tango no touroku" (word registration)
    @{ Name = 'tsubame ' + (Get-Text @(0x5358, 0x8A9E, 0x306E, 0x767B, 0x9332)); Arguments = 'word' }
)

function Fail([string]$Message) {
    Write-Host "error: $Message" -ForegroundColor Red
    exit 1
}

$Source = $PSScriptRoot
$Checker = Join-Path $Source 'check-load.ps1'
$PowerShellExe = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'

# Before anything else, because nothing below works in that case: where an
# application control policy is enforced, PowerShell runs unsigned scripts
# in a restricted mode, and Windows does not load unsigned DLLs.
if ([string]$ExecutionContext.SessionState.LanguageMode -ne 'FullLanguage') {
    Write-Host 'error: tsubame cannot be installed on this machine as it is.' -ForegroundColor Red
    if (Test-Path -LiteralPath $Checker) { & $Checker -Policy | ForEach-Object { Write-Host "  $_" } }
    Write-Host 'This build is not signed. Nothing was installed and nothing was changed.'
    Write-Host 'See "If the installation fails" in docs\windows-testing.md.'
    exit 1
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Fail 'this script must be run from an elevated PowerShell ("Run as administrator").'
}
if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    if ($env:PROCESSOR_ARCHITEW6432 -eq 'AMD64') {
        Fail 'run this from the 64-bit PowerShell, not the 32-bit one.'
    }
    Fail "this build is for 64-bit Intel/AMD Windows; this machine reports $env:PROCESSOR_ARCHITECTURE."
}

$Dest = Join-Path $env:ProgramFiles 'tsubame'
if ($Source -eq $Dest) {
    Fail 'run the install.ps1 of the extracted package, not the copy in the installation directory.'
}
$Files = @(
    'tsubame-host.exe',
    'tsubame.dic',
    'x64\tsubame_tsf.dll',
    'x86\tsubame_tsf.dll'
)
foreach ($file in $Files) {
    if (-not (Test-Path -LiteralPath (Join-Path $Source $file))) {
        Fail "missing file next to this script: $file"
    }
}
if (-not (Test-Path -LiteralPath $Checker)) { Fail 'missing file next to this script: check-load.ps1' }

# Runs check-load.ps1 in a PowerShell of its own (a DLL that cannot be loaded
# must not take this script down with it) and returns its exit code.
function Test-Load([string]$Kind, [string[]]$Paths) {
    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Checker, '-Kind', $Kind) + $Paths
    & $PowerShellExe @arguments | ForEach-Object { Write-Host "  $_" }
    return $LASTEXITCODE
}

# Before anything is copied: can this Windows load these files at all? The
# DLLs are loaded the way regsvr32 will load them. (The first build that a
# person tried could not be loaded on a fresh Windows, and all the script
# had to say was "regsvr32 failed, exit code 3".)
Write-Host 'Checking that Windows can load tsubame on this machine'
$checks = @(
    (Test-Load '64' @((Join-Path $Source 'x64\tsubame_tsf.dll'), (Join-Path $Source 'tsubame-host.exe'))),
    (Test-Load '32' @((Join-Path $Source 'x86\tsubame_tsf.dll')))
)
# Smart App Control's state, whatever the outcome: in evaluation mode it lets
# tsubame load today and may stop doing so later.
& $Checker -Policy | ForEach-Object { Write-Host "  $_" }
if (@($checks | Where-Object { $_ -ne 0 -and $_ -ne 1 }).Count) {
    # Not a reason to stop: regsvr32 will load the DLLs below, and a failure
    # there is explained as well.
    Write-Host '  (the check could not be made completely; going on)'
}
if ($checks -contains 1) {
    Write-Host 'Nothing was installed and nothing on this machine was changed.'
    Write-Host 'See "If the installation fails" in docs\windows-testing.md.'
    Fail 'Windows cannot load tsubame on this machine (the reasons are above).'
}

# What is there before this run changes anything, for the message if it fails.
$hadInstallation = (Test-Path -LiteralPath (Join-Path $Dest 'tsubame-host.exe')) -or
    (Test-Path -LiteralPath "HKLM:\SOFTWARE\Classes\CLSID\$Clsid")

# What of tsubame is on the machine: files, registration, the sign-in entry.
function Get-Installed {
    $found = @()
    if (Test-Path -LiteralPath $Dest) {
        $found += @(Get-ChildItem -LiteralPath $Dest -Recurse -Force |
            Where-Object { -not $_.PSIsContainer } | ForEach-Object { $_.FullName })
    }
    foreach ($view in @('HKLM:\SOFTWARE', 'HKLM:\SOFTWARE\WOW6432Node')) {
        foreach ($key in @("$view\Classes\CLSID\$Clsid", "$view\Microsoft\CTF\TIP\$Clsid")) {
            if (Test-Path -LiteralPath $key) { $found += "registry key $key" }
        }
    }
    if (Get-ItemProperty -Path $RunKey -Name $RunName -ErrorAction SilentlyContinue) {
        $found += "registry value $RunName in $RunKey"
    }
    if (Test-Path -LiteralPath $StartMenu) { $found += "Start menu folder $StartMenu" }
    try {
        foreach ($rule in @(Get-NetFirewallRule -Name $FirewallRules -ErrorAction SilentlyContinue)) {
            $found += "Windows Firewall rule $($rule.Name)"
        }
    } catch { }
    return , $found
}

# A failed installation is taken back: a text service that is half there is
# worse than none. Then say exactly what is left, if anything.
function Undo-Install([string]$Reason) {
    Write-Host "error: $Reason" -ForegroundColor Red
    Write-Host 'The installation failed. Removing what was installed so far:'
    $uninstall = Join-Path $Source 'uninstall.ps1'
    if (Test-Path -LiteralPath $uninstall) {
        try {
            & $PowerShellExe -NoProfile -ExecutionPolicy Bypass -File $uninstall | ForEach-Object { Write-Host "  $_" }
        } catch {
            Write-Host "  uninstall.ps1 could not be run: $($_.Exception.Message)"
        }
    } else {
        Write-Host '  uninstall.ps1 is not next to this script, so nothing was removed.'
    }
    $left = @()
    try { $left = Get-Installed } catch { $left = @("(could not look: $($_.Exception.Message))") }
    if ($left.Count -eq 0) {
        Write-Host 'Nothing of tsubame is left on this machine: no files, no registration, no sign-in entry,'
        Write-Host 'no firewall rule.'
    } else {
        Write-Host 'This is still on the machine:'
        foreach ($item in $left) { Write-Host "  $item" }
        Write-Host 'uninstall.ps1 (next to this script) removes it. Files that running programs still'
        Write-Host 'have loaded are deleted when Windows restarts.'
    }
    if ($hadInstallation) {
        Write-Host 'An earlier installation of tsubame was replaced by this attempt and is removed too.'
        Write-Host 'To get it back, run the install.ps1 of that package.'
    }
    Write-Host 'diagnose.ps1 (next to this script) prints the state of this machine for a report.'
    exit 1
}

function Install-File([string]$Relative) {
    $from = Join-Path $Source $Relative
    $to = Join-Path $Dest $Relative
    if (Test-Path -LiteralPath $to) {
        try {
            Remove-Item -LiteralPath $to -Force
        } catch {
            # In use (a DLL loaded into running programs). A file in use
            # can still be renamed; programs started from now on load the
            # new one.
            $stamp = Get-Date -Format 'yyyyMMddHHmmss'
            Rename-Item -LiteralPath $to -NewName ((Split-Path $to -Leaf) + ".old-$stamp")
            Write-Host "  $Relative is in use; programs that are running keep the old version until restarted"
        }
    }
    Copy-Item -LiteralPath $from -Destination $to -Force
}

# Sandboxed applications load the text service too. An AppContainer process
# reads a file only if the file grants ALL APPLICATION PACKAGES (S-1-15-2-1)
# access; files under %ProgramFiles% inherit read and execute for it from
# the directory, unless an administrator has taken that away. The DLLs need
# it; nothing else does (the engine host runs outside any sandbox and is
# reached through its pipe), so if it is missing it is granted on the two
# DLLs only. Read and execute, nothing more; it goes with the files when
# they are uninstalled. Programs at low integrity need nothing: the files'
# default label lets them read.
function Grant-AppContainers([string]$Dll) {
    $sid = New-Object System.Security.Principal.SecurityIdentifier 'S-1-15-2-1'
    $rights = [System.Security.AccessControl.FileSystemRights]::ReadAndExecute
    $acl = [System.IO.File]::GetAccessControl($Dll, [System.Security.AccessControl.AccessControlSections]::Access)
    foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
        if ($rule.IdentityReference -eq $sid -and $rule.AccessControlType -eq 'Allow' -and
                (($rule.FileSystemRights -band $rights) -eq $rights)) {
            return
        }
    }
    $acl.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($sid, $rights, 'Allow')))
    [System.IO.File]::SetAccessControl($Dll, $acl)
    Write-Host "  $Dll did not let sandboxed applications read it; it does now"
}

function Register-Dll([string]$Kind, [string]$Regsvr32, [string]$Dll) {
    $process = Start-Process -FilePath $Regsvr32 -ArgumentList @('/s', ('"' + $Dll + '"')) -Wait -PassThru
    $code = $process.ExitCode
    if ($code -eq 0) { return }
    # What regsvr32's exit codes mean.
    $meaning = 'regsvr32 gave no reason'
    if ($code -eq 3) { $meaning = 'Windows could not load the DLL' }
    if ($code -eq 4) { $meaning = 'the DLL was loaded, but it has no DllRegisterServer: it is not the text service' }
    if ($code -eq 5) { $meaning = 'the DLL was loaded, but its DllRegisterServer reported an error' }
    Write-Host "regsvr32 failed for $Dll (exit code ${code}: $meaning)"
    # The check that passed before copying, again, on the installed file.
    [void](Test-Load $Kind @($Dll))
    & $Checker -Policy | ForEach-Object { Write-Host "  $_" }
    throw "the $Kind-bit text service could not be registered (regsvr32 exit code $code)"
}

# The inference program: in the package, but nothing here depends on it.
$infer = Join-Path $Dest 'tsubame-infer.exe'

# From here on the machine is changed; if a step fails, it is taken back.
Write-Host "Installing tsubame to $Dest"
try {
    # A host that is running keeps its files open; its inference process
    # ends with it, and is stopped here in case it has not yet.
    Get-Process -Name 'tsubame-host', 'tsubame-infer' -ErrorAction SilentlyContinue | ForEach-Object {
        try { $_ | Stop-Process -Force } catch { }
    }
    Start-Sleep -Milliseconds 300

    New-Item -ItemType Directory -Force -Path $Dest | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $Dest 'x64') | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $Dest 'x86') | Out-Null

    # Left-overs of earlier upgrades that could not be deleted then.
    Get-ChildItem -LiteralPath $Dest -Recurse -Filter '*.old-*' -ErrorAction SilentlyContinue |
        ForEach-Object { try { Remove-Item -LiteralPath $_.FullName -Force } catch { } }

    foreach ($file in $Files) { Install-File $file }

    # Everything else in the package (the inference program, scripts,
    # notices, tools) is optional. A model that was fetched earlier stays
    # where it is.
    foreach ($extra in @('tsubame-settings.exe', 'tsubame-infer.exe', 'models.lock', 'fetch-model.ps1',
            'install.ps1', 'uninstall.ps1', 'diagnose.ps1', 'check-load.ps1', 'README.txt', 'BUILD-INFO.txt')) {
        if (Test-Path -LiteralPath (Join-Path $Source $extra)) { Install-File $extra }
    }
    foreach ($dir in @('licenses', 'tools', 'docs')) {
        $from = Join-Path $Source $dir
        if (Test-Path -LiteralPath $from) {
            Copy-Item -LiteralPath $from -Destination $Dest -Recurse -Force
        }
    }

    Grant-AppContainers (Join-Path $Dest 'x64\tsubame_tsf.dll')
    Grant-AppContainers (Join-Path $Dest 'x86\tsubame_tsf.dll')

    Write-Host 'Registering the text service (64-bit and 32-bit)'
    Register-Dll '64' (Join-Path $env:SystemRoot 'System32\regsvr32.exe') (Join-Path $Dest 'x64\tsubame_tsf.dll')
    Register-Dll '32' (Join-Path $env:SystemRoot 'SysWOW64\regsvr32.exe') (Join-Path $Dest 'x86\tsubame_tsf.dll')

    if ($NoAutostart) {
        Remove-ItemProperty -Path $RunKey -Name $RunName -ErrorAction SilentlyContinue
    } else {
        $hostExe = Join-Path $Dest 'tsubame-host.exe'
        $dict = Join-Path $Dest 'tsubame.dic'
        $command = '"' + $hostExe + '" serve --dict "' + $dict + '" --quiet'
        Set-ItemProperty -Path $RunKey -Name $RunName -Value $command
        Write-Host 'The engine host will start when a user signs in'
    }

    # The settings program, for all users. It is also opened from the input
    # indicator's menu, and with Ctrl+F7 for word registration, so a failure
    # here is said and is not a reason to take the installation back.
    $settingsExe = Join-Path $Dest 'tsubame-settings.exe'
    if (Test-Path -LiteralPath $settingsExe) {
        try {
            if (Test-Path -LiteralPath $StartMenu) { Remove-Item -LiteralPath $StartMenu -Recurse -Force }
            New-Item -ItemType Directory -Force -Path $StartMenu | Out-Null
            $shell = New-Object -ComObject WScript.Shell
            $number = 0
            foreach ($shortcut in $Shortcuts) {
                # WScript.Shell saves through the ANSI code page, so a
                # Japanese name fails on a Windows whose code page is not
                # Japanese: the shortcut is saved under a plain name and
                # then renamed, which PowerShell does in Unicode.
                $number += 1
                $plain = Join-Path $StartMenu "new-$number.lnk"
                $link = $shell.CreateShortcut($plain)
                $link.TargetPath = $settingsExe
                $link.Arguments = $shortcut.Arguments
                $link.WorkingDirectory = $Dest
                $link.Save()
                Rename-Item -LiteralPath $plain -NewName ($shortcut.Name + '.lnk')
            }
            Write-Host 'The settings, the dictionary tool and word registration are in the Start menu (tsubame)'
        } catch {
            Write-Host "note: could not add tsubame to the Start menu: $($_.Exception.Message)"
        }
    }

    # The inference program only computes. On Windows the restrictions it is
    # started with do not cover sockets, so the firewall is told instead. A
    # failure here is said and is not a reason to take the installation back.
    if (Test-Path -LiteralPath $infer) {
        try {
            Get-NetFirewallRule -Name $FirewallRules -ErrorAction SilentlyContinue | Remove-NetFirewallRule
            New-NetFirewallRule -Name $FirewallRules[0] -DisplayName 'tsubame inference process (no network)' `
                -Direction Outbound -Program $infer -Action Block -Profile Any | Out-Null
            New-NetFirewallRule -Name $FirewallRules[1] -DisplayName 'tsubame inference process (no network)' `
                -Direction Inbound -Program $infer -Action Block -Profile Any | Out-Null
            Write-Host 'Windows Firewall will keep the inference program off the network'
        } catch {
            Write-Host "note: could not add the firewall rules for the inference program: $($_.Exception.Message)"
        }
    }

    if ($AddToLanguageList) {
        $tip = '0411:' + $Clsid + $ProfileGuid
        $list = Get-WinUserLanguageList
        $japanese = $list | Where-Object { $_.LanguageTag -eq 'ja' -or $_.LanguageTag -like 'ja-*' } | Select-Object -First 1
        if (-not $japanese) {
            $list.Add('ja-JP')
            $japanese = $list[$list.Count - 1]
        }
        if (-not ($japanese.InputMethodTips -contains $tip)) {
            $japanese.InputMethodTips.Add($tip)
        }
        Set-WinUserLanguageList -LanguageList $list -Force
        Write-Host 'Added tsubame to the Japanese keyboards of the current user'
    }
} catch {
    Undo-Install $_.Exception.Message
}

Write-Host ''
Write-Host 'Done. Next:'
if (-not $AddToLanguageList) {
    Write-Host '  1. Settings > Time & language > Language & region > Japanese > ... > Language options'
    Write-Host '     > Keyboards > Add a keyboard > tsubame   (add Japanese as a language first if it is not there)'
}
Write-Host '  - Switch input methods with Win+Space; switch back the same way if anything misbehaves.'
Write-Host '  - Programs that were already running pick tsubame up after they are restarted.'
if (Test-Path -LiteralPath $infer) {
    $installed = @(Get-ChildItem -LiteralPath (Join-Path $Dest 'models') -Filter '*.gguf' -ErrorAction SilentlyContinue)
    if ($installed.Count -eq 0) {
        Write-Host '  - Optional: fetch-model.ps1 in the same directory downloads the language model'
        Write-Host '    (74 MB) that checks conversions. Without it tsubame uses its dictionary alone.'
    }
}
Write-Host '  - To remove everything: uninstall.ps1 in the same directory.'
exit 0
