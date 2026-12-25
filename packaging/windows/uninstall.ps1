# Removes tsubame from this machine. Run from an elevated Windows PowerShell:
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\uninstall.ps1"
#
# It unregisters the text service (64-bit and 32-bit), removes the sign-in
# entry of the engine host (and the firewall rules that early builds added
# for the inference process), the Start menu folder and tsubame's settings of
# the machine (HKLM\SOFTWARE\tsubame), stops the host and the settings
# program, removes tsubame from the keyboard list of the user
# running the script, and deletes the files, a downloaded model included.
# Files that running programs still have loaded are deleted when Windows
# restarts; the script names them. It never asks anything.
#
# Each user's own data stays: the user dictionary and what was learned
# (docs/user-data.md says where they are and how to delete them), and the
# mark that the welcome was shown (HKCU\Software\tsubame).
#
# The inference process's AppContainer leaves nothing behind as a rule: the
# engine host registers a profile for each start of the inference process
# and deletes it before that process runs. A profile is left only if the host
# was killed in between; the script removes such profiles of the user running
# it, through Windows (DeleteAppContainerProfile), as the MSI package does.
# Other users' stay: an elevated script that deleted folders in other users'
# profiles would follow the junctions any user can plant there, and delete
# what only an administrator may (docs/installer.md, "What runs elevated").
#
# It is safe to run more than once, and on a machine where the installation
# is incomplete.
#
# Keep this file ASCII-only (see install.ps1).

[CmdletBinding()]
param()

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$Clsid = '{5D2A4971-57DA-45F1-975C-4A413454E9F7}'
$RunKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run'
$RunName = 'tsubame-host'

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host 'error: this script must be run from an elevated PowerShell ("Run as administrator").' -ForegroundColor Red
    exit 1
}

$programFiles = $env:ProgramW6432
if (-not $programFiles) { $programFiles = $env:ProgramFiles }
$Dest = Join-Path $programFiles 'tsubame'

# The keyboard list first: a list that names a text service that is no longer
# registered is harmless, but there is no reason to leave it.
try {
    $list = Get-WinUserLanguageList
    $changed = $false
    foreach ($language in $list) {
        $tips = @($language.InputMethodTips | Where-Object { $_ -like "*$Clsid*" })
        foreach ($tip in $tips) {
            [void]$language.InputMethodTips.Remove($tip)
            $changed = $true
        }
    }
    if ($changed) {
        Set-WinUserLanguageList -LanguageList $list -Force
        Write-Host 'Removed tsubame from the keyboards of the current user'
    }
} catch {
    Write-Host "note: could not update the keyboard list: $($_.Exception.Message)"
}

function Unregister-Dll([string]$Regsvr32, [string]$Dll) {
    if ((Test-Path -LiteralPath $Regsvr32) -and (Test-Path -LiteralPath $Dll)) {
        $process = Start-Process -FilePath $Regsvr32 -ArgumentList @('/u', '/s', ('"' + $Dll + '"')) -Wait -PassThru
        if ($process.ExitCode -ne 0) {
            Write-Host "note: regsvr32 /u reported exit code $($process.ExitCode) for $Dll"
        }
    }
}

Write-Host 'Unregistering the text service'
Unregister-Dll (Join-Path $env:SystemRoot 'System32\regsvr32.exe') (Join-Path $Dest 'x64\tsubame_tsf.dll')
Unregister-Dll (Join-Path $env:SystemRoot 'SysWOW64\regsvr32.exe') (Join-Path $Dest 'x86\tsubame_tsf.dll')

# In case the DLLs were already gone: remove what regsvr32 would have.
foreach ($view in @('HKLM:\SOFTWARE', 'HKLM:\SOFTWARE\WOW6432Node')) {
    foreach ($key in @("$view\Classes\CLSID\$Clsid", "$view\Microsoft\CTF\TIP\$Clsid")) {
        if (Test-Path -LiteralPath $key) {
            Remove-Item -LiteralPath $key -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

Remove-ItemProperty -Path $RunKey -Name $RunName -ErrorAction SilentlyContinue
$StartMenu = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\tsubame'
if (Test-Path -LiteralPath $StartMenu) {
    Remove-Item -LiteralPath $StartMenu -Recurse -Force -ErrorAction SilentlyContinue
}
if (Test-Path -LiteralPath 'HKLM:\SOFTWARE\tsubame') {
    Remove-Item -LiteralPath 'HKLM:\SOFTWARE\tsubame' -Recurse -Force -ErrorAction SilentlyContinue
}

# Added by early builds; tsubame itself adds no firewall rule.
try {
    Get-NetFirewallRule -Name 'tsubame-infer-out', 'tsubame-infer-in' -ErrorAction SilentlyContinue | Remove-NetFirewallRule
} catch {
    Write-Host "note: could not remove the firewall rules of an earlier version: $($_.Exception.Message)"
}

Get-Process -Name 'tsubame-host', 'tsubame-infer', 'tsubame-settings' -ErrorAction SilentlyContinue | ForEach-Object {
    # Wait until it is really gone: its program file cannot be deleted
    # before that.
    try { $_ | Stop-Process -Force; [void]$_.WaitForExit(5000) } catch { }
}
Start-Sleep -Milliseconds 300

# AppContainer profiles that an engine host of this user left behind (see
# the top). Named "tsubame.inference.<the host's process id>.<count>" and
# registered in the user's own registry; Windows removes a profile of the
# user it runs as by name, its folder included, and touches nothing else.
# No folder is deleted here: one named like a profile but not registered may
# be a junction.
Add-Type -Namespace Tsubame -Name Native -MemberDefinition @'
[DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
public static extern bool MoveFileEx(string existing, string replacement, int flags);
[DllImport("userenv.dll", CharSet = CharSet.Unicode)]
public static extern int DeleteAppContainerProfile(string name);
'@
$ProfilePrefix = 'tsubame.inference.'
$Mappings = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppContainer\Mappings'
$removedProfiles = 0
foreach ($mapping in @(Get-ChildItem -LiteralPath $Mappings -ErrorAction SilentlyContinue)) {
    $moniker = "$($mapping.GetValue('Moniker'))"
    if (-not $moniker.StartsWith($ProfilePrefix, [StringComparison]::OrdinalIgnoreCase)) { continue }
    $hr = [Tsubame.Native]::DeleteAppContainerProfile($moniker)
    if ($hr -ge 0) {
        $removedProfiles += 1
    } else {
        Write-Host ('note: the AppContainer profile {0} could not be removed (0x{1:x8})' -f $moniker, $hr)
    }
}
if ($removedProfiles -gt 0) {
    Write-Host "Removed $removedProfiles AppContainer profile(s) of the inference process that an engine host had left behind"
}

# What is in a directory, everything in a directory before the directory,
# and the directory itself last. A link or a junction is one entry, as a file
# is: nothing behind it is listed, so nothing behind it is deleted.
# (Get-ChildItem -Recurse of Windows PowerShell goes through junctions.)
function Get-Entries([string]$Directory) {
    try {
        foreach ($entry in [IO.Directory]::GetFileSystemEntries($Directory)) {
            $attributes = [IO.File]::GetAttributes($entry)
            if (($attributes -band [IO.FileAttributes]::Directory) -and
                    -not ($attributes -band [IO.FileAttributes]::ReparsePoint)) {
                Get-Entries $entry
            } else {
                $entry
            }
        }
    } catch {
        # Cannot be listed: it then cannot be deleted either, and is named
        # below.
    }
    $Directory
}

# Deletes a file, a link (not what it leads to) or an empty directory, or
# throws. Not with Remove-Item: that asks before it deletes a directory with
# something left in it, also with -Force, and waits for the answer.
function Remove-Entry([string]$Path) {
    $attributes = [IO.File]::GetAttributes($Path)
    if (($attributes -band [IO.FileAttributes]::ReadOnly) -and
            -not ($attributes -band [IO.FileAttributes]::ReparsePoint)) {
        [IO.File]::SetAttributes($Path, $attributes -bxor [IO.FileAttributes]::ReadOnly)
    }
    if ($attributes -band [IO.FileAttributes]::Directory) {
        [IO.Directory]::Delete($Path, $false)
    } else {
        [IO.File]::Delete($Path)
    }
}

if (Test-Path -LiteralPath $Dest) {
    $DelayUntilReboot = 4
    $stamp = Get-Date -Format 'yyyyMMddHHmmss'
    $later = @()
    $stuck = @()
    foreach ($entry in @(Get-Entries $Dest)) {
        try {
            Remove-Entry $entry
            continue
        } catch { }
        $isFile = [IO.File]::Exists($entry)
        if (-not $isFile -and -not [IO.Directory]::Exists($entry)) { continue }
        $path = $entry
        if ($isFile -and (Split-Path -Leaf $entry) -notlike '*.old-*') {
            # Still loaded into a running program. Windows lets a loaded
            # file be renamed: set it aside first, as install.ps1 and the
            # MSI package do, so that the deletion at the next start of
            # Windows cannot hit a file that a later installation puts at
            # the same path.
            $path = "$entry.old-$stamp"
            try {
                [IO.File]::Move($entry, $path)
            } catch {
                # A program has it open and lets nobody rename it: left as
                # it is, for that same reason.
                $stuck += $entry
                continue
            }
        }
        # A directory is deleted then only if it is empty.
        # [NullString]::Value: $null would reach the function as an empty
        # string, and Windows would schedule nothing.
        $scheduled = [Tsubame.Native]::MoveFileEx($path, [NullString]::Value, $DelayUntilReboot)
        # A directory that stays for what is in it is not named again.
        if (-not $isFile -and @($later + $stuck | Where-Object {
                    $_.StartsWith("$entry\", [StringComparison]::OrdinalIgnoreCase) }).Count -gt 0) {
            continue
        }
        if ($scheduled) { $later += $entry } else { $stuck += $entry }
    }
    if ($later.Count -gt 0) {
        Write-Host 'Still in use, deleted when Windows restarts:'
        $later | ForEach-Object { Write-Host "  $_" }
    }
    if ($stuck.Count -gt 0) {
        Write-Host 'Not deleted, also not when Windows restarts, because a program has it open:'
        $stuck | ForEach-Object { Write-Host "  $_" }
        Write-Host 'Close that program and run uninstall.ps1 again.'
    }
}

Write-Host 'tsubame is uninstalled. Programs that are running keep it loaded, unused, until they are restarted.'
