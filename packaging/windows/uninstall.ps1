# Removes tsubame from this machine. Run from an elevated Windows PowerShell:
#
#     powershell -ExecutionPolicy Bypass -File "$env:ProgramFiles\tsubame\uninstall.ps1"
#
# It unregisters the text service (64-bit and 32-bit), removes the sign-in
# entry of the engine host, the firewall rules of the inference program and
# the Start menu folder, stops the host and the settings program, removes
# tsubame from the keyboard list of the user running the script, and deletes
# the files, a downloaded model included. Files that running programs still
# have loaded are deleted when Windows restarts.
#
# Each user's own data stays: the user dictionary and what was learned
# (docs/user-data.md says where they are and how to delete them), and the
# mark that the welcome was shown (HKCU\Software\tsubame).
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

try {
    Get-NetFirewallRule -Name 'tsubame-infer-out', 'tsubame-infer-in' -ErrorAction SilentlyContinue | Remove-NetFirewallRule
} catch {
    Write-Host "note: could not remove the firewall rules of the inference program: $($_.Exception.Message)"
}

Get-Process -Name 'tsubame-host', 'tsubame-infer', 'tsubame-settings' -ErrorAction SilentlyContinue | ForEach-Object {
    # Wait until it is really gone: its program file cannot be deleted
    # before that.
    try { $_ | Stop-Process -Force; [void]$_.WaitForExit(5000) } catch { }
}
Start-Sleep -Milliseconds 300

if (Test-Path -LiteralPath $Dest) {
    Add-Type -Namespace Tsubame -Name Native -MemberDefinition @'
[DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
public static extern bool MoveFileEx(string existing, string replacement, int flags);
'@
    $DelayUntilReboot = 4
    $leftOver = $false
    # Files first, deepest first, then the directories.
    $items = @(Get-ChildItem -LiteralPath $Dest -Recurse -Force | Sort-Object { $_.FullName.Length } -Descending)
    $items += Get-Item -LiteralPath $Dest
    foreach ($item in $items) {
        try {
            Remove-Item -LiteralPath $item.FullName -Force -ErrorAction Stop
        } catch {
            # Still loaded into a running program (or a directory that
            # still has such a file in it).
            [void][Tsubame.Native]::MoveFileEx($item.FullName, $null, $DelayUntilReboot)
            $leftOver = $true
        }
    }
    if ($leftOver) {
        Write-Host 'Some files are still in use by running programs; they will be deleted when Windows restarts.'
    }
}

Write-Host 'tsubame is uninstalled. Programs that are running keep it loaded, unused, until they are restarted.'
