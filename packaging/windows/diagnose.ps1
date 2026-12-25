# Prints the state of a tsubame installation. Needs no elevation:
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\diagnose.ps1"
#
# It also works where tsubame is not installed, or only partly: run the copy
# in the extracted package after an installation that failed, and it says
# whether Windows can load the package's files on this machine and why not.
#
# The output contains nothing that was typed: this script reads no document,
# no clipboard and no keyboard state, and of the files tsubame keeps your
# words in it prints sizes and counts only. It does contain the Windows
# version, the file hashes of the installation, the language tags and
# keyboard identifiers of your language list, process identifiers of the
# engine host, how many entries your user dictionary, the learning data and
# the input history have (never the entries), and the path of the folder
# they are in, which normally has your account's name in it. So can the path
# of an extracted package, if you run the copy in it. Read the output before
# you post it anywhere.
#
#     -Trace On | Off    (elevated) switch the text service's debug output
#                        on or off; it carries fixed messages and numbers
#                        only, and is read with a debug-output viewer.
#
# Keep this file ASCII-only (see install.ps1).

[CmdletBinding()]
param(
    [ValidateSet('On', 'Off')]
    [string]$Trace
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Continue'

$Clsid = '{5D2A4971-57DA-45F1-975C-4A413454E9F7}'
$programFiles = $env:ProgramW6432
if (-not $programFiles) { $programFiles = $env:ProgramFiles }
$Dest = Join-Path $programFiles 'tsubame'

if ($Trace) {
    try {
        New-Item -Path 'HKLM:\SOFTWARE\tsubame' -Force -ErrorAction Stop | Out-Null
        $value = 0
        if ($Trace -eq 'On') { $value = 1 }
        Set-ItemProperty -Path 'HKLM:\SOFTWARE\tsubame' -Name 'Trace' -Value $value -Type DWord -ErrorAction Stop
        Write-Host "Trace is $Trace. Programs read the setting when they load tsubame: restart the one you are looking at."
    } catch {
        Write-Host "error: could not change the setting (run elevated): $($_.Exception.Message)" -ForegroundColor Red
        exit 1
    }
    exit 0
}

function Section([string]$Title) {
    Write-Output ''
    Write-Output "== $Title"
}

Section 'System'
$os = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
Write-Output ("Windows:      {0} (build {1}.{2})" -f $os.ProductName, $os.CurrentBuildNumber, $os.UBR)
Write-Output "Architecture: $env:PROCESSOR_ARCHITECTURE"
Write-Output "PowerShell:   $($PSVersionTable.PSVersion)"

Section 'Files'
if (Test-Path -LiteralPath (Join-Path $Dest 'BUILD-INFO.txt')) {
    Get-Content -LiteralPath (Join-Path $Dest 'BUILD-INFO.txt') | ForEach-Object { Write-Output "build: $_" }
}
foreach ($file in @('tsubame-host.exe', 'tsubame.dic', 'x64\tsubame_tsf.dll', 'x86\tsubame_tsf.dll')) {
    $path = Join-Path $Dest $file
    if (Test-Path -LiteralPath $path) {
        $item = Get-Item -LiteralPath $path
        $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.Substring(0, 16)
        # Only programs can be signed; the dictionary is data.
        $signature = 'n/a'
        if ($file -like '*.exe' -or $file -like '*.dll') {
            $signature = (Get-AuthenticodeSignature -LiteralPath $path).Status
        }
        Write-Output ("{0,-22} {1,12} bytes  sha256 {2}...  signature: {3}" -f $file, $item.Length, $hash, $signature)
        # Sandboxed applications (Store applications, the Start menu's
        # search, Settings) load the DLLs only if ALL APPLICATION PACKAGES
        # may read them; install.ps1 makes sure of it.
        if ($file -like '*.dll') {
            $readable = 'no'
            try {
                $acl = [System.IO.File]::GetAccessControl($path, [System.Security.AccessControl.AccessControlSections]::Access)
                $sid = New-Object System.Security.Principal.SecurityIdentifier 'S-1-15-2-1'
                $rights = [System.Security.AccessControl.FileSystemRights]::ReadAndExecute
                foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
                    if ($rule.IdentityReference -eq $sid -and $rule.AccessControlType -eq 'Allow' -and
                            (($rule.FileSystemRights -band $rights) -eq $rights)) {
                        $readable = 'yes'
                    }
                }
            } catch {
                $readable = 'could not be read'
            }
            Write-Output ("{0,-22} readable by sandboxed applications: {1}" -f '', $readable)
        }
    } else {
        Write-Output ("{0,-22} MISSING" -f $file)
    }
}

# Optional parts: the inference program and a model fetched for it.
$infer = Join-Path $Dest 'tsubame-infer.exe'
if (Test-Path -LiteralPath $infer) {
    $item = Get-Item -LiteralPath $infer
    $hash = (Get-FileHash -LiteralPath $infer -Algorithm SHA256).Hash.Substring(0, 16)
    Write-Output ("{0,-22} {1,12} bytes  sha256 {2}...  signature: {3}" -f 'tsubame-infer.exe', $item.Length, $hash, (Get-AuthenticodeSignature -LiteralPath $infer).Status)
} else {
    Write-Output ("{0,-22} not installed (no neural lane)" -f 'tsubame-infer.exe')
}
$models = @(Get-ChildItem -LiteralPath (Join-Path $Dest 'models') -Filter '*.gguf' -ErrorAction SilentlyContinue)
if ($models.Count -eq 0) { Write-Output ("{0,-22} none (fetch-model.ps1 downloads one)" -f 'models') }
foreach ($model in $models) {
    $hash = (Get-FileHash -LiteralPath $model.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Output ("{0,-22} {1,12} bytes  sha256 {2}" -f ('models\' + $model.Name), $model.Length, $hash)
}

Section 'Can Windows load it'
# What keeps a text service from being loaded at all: a policy that refuses
# unsigned files, a DLL it needs that this Windows lacks, a file made for
# another kind of machine. check-load.ps1 finds out by loading the DLLs.
$system64 = 'System32'
if ($env:PROCESSOR_ARCHITEW6432) { $system64 = 'Sysnative' }   # this is a 32-bit PowerShell
$runtime = @()
foreach ($kind in @(@('64-bit', $system64), @('32-bit', 'SysWOW64'))) {
    $present = Test-Path -LiteralPath (Join-Path $env:SystemRoot (Join-Path $kind[1] 'vcruntime140.dll'))
    $runtime += '{0} {1}' -f $kind[0], $(if ($present) { 'present' } else { 'absent' })
}
# tsubame carries its C runtime inside its own files. A build that did not
# could not be loaded on a new Windows, where these DLLs are absent.
Write-Output ('Visual C++ runtime DLLs (not needed by tsubame): {0}' -f ($runtime -join ', '))
$checker = Join-Path $PSScriptRoot 'check-load.ps1'
if (-not (Test-Path -LiteralPath $checker)) { $checker = Join-Path $Dest 'check-load.ps1' }
if (Test-Path -LiteralPath $checker) {
    & $checker -Policy
    $powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $places = @(, @('installed files', $Dest))
    if ($PSScriptRoot -ne $Dest -and (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'x64\tsubame_tsf.dll'))) {
        $places += , @('files of the package this script is in', $PSScriptRoot)
    }
    foreach ($place in $places) {
        if (-not (Test-Path -LiteralPath $place[1])) {
            Write-Output ('{0}: none ({1} is not there)' -f $place[0], $place[1])
            continue
        }
        Write-Output ('{0}:' -f $place[0])
        # The inference program is optional: looked at where it is present.
        $programs = @((Join-Path $place[1] 'x64\tsubame_tsf.dll'), (Join-Path $place[1] 'tsubame-host.exe'))
        $inferHere = Join-Path $place[1] 'tsubame-infer.exe'
        if (Test-Path -LiteralPath $inferHere) { $programs += $inferHere }
        $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $checker, '-Kind', '64') + $programs
        & $powershell @arguments | ForEach-Object { Write-Output "  $_" }
        & $powershell -NoProfile -ExecutionPolicy Bypass -File $checker -Kind 32 `
            (Join-Path $place[1] 'x86\tsubame_tsf.dll') |
            ForEach-Object { Write-Output "  $_" }
    }
} else {
    Write-Output 'check-load.ps1 is not next to this script: no load check'
}

Section 'Registration'
foreach ($view in @(@('64-bit', 'HKLM:\SOFTWARE'), @('32-bit', 'HKLM:\SOFTWARE\WOW6432Node'))) {
    $server = "$($view[1])\Classes\CLSID\$Clsid\InprocServer32"
    if (Test-Path -LiteralPath $server) {
        $dll = (Get-ItemProperty -LiteralPath $server).'(default)'
        Write-Output ("{0} class:   {1} (file exists: {2})" -f $view[0], $dll, (Test-Path -LiteralPath $dll))
    } else {
        Write-Output ("{0} class:   not registered" -f $view[0])
    }
    $tip = "$($view[1])\Microsoft\CTF\TIP\$Clsid"
    Write-Output ("{0} profile: {1}" -f $view[0], $(if (Test-Path -LiteralPath $tip) { 'registered' } else { 'not registered' }))
    # Without this declaration Windows does not offer the text service in
    # sandboxed applications at all.
    $immersive = "$tip\Category\Category\{13A016DF-560B-46CD-947A-4C3AF1E0E35D}"
    Write-Output ("{0} usable in sandboxed applications (immersive support): {1}" -f $view[0], $(if (Test-Path -LiteralPath $immersive) { 'declared' } else { 'not declared' }))
}

Section 'Keyboards of the current user'
try {
    # Into a variable first: the list arrives as one object, and a foreach
    # over the command itself would see it as a single item.
    $languages = Get-WinUserLanguageList
    foreach ($language in $languages) {
        foreach ($tip in $language.InputMethodTips) {
            $mark = ''
            if ($tip -like "*$Clsid*") { $mark = '   <- tsubame' }
            Write-Output ("{0,-8} {1}{2}" -f $language.LanguageTag, $tip, $mark)
        }
    }
} catch {
    Write-Output "could not read the language list: $($_.Exception.Message)"
}

Section 'Engine host'
$run = Get-ItemProperty -Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run' -Name 'tsubame-host' -ErrorAction SilentlyContinue
if ($run) { Write-Output "starts at sign-in: $($run.'tsubame-host')" } else { Write-Output 'starts at sign-in: no' }
$processes = @(Get-Process -Name 'tsubame-host' -ErrorAction SilentlyContinue)
if ($processes.Count -eq 0) { Write-Output 'running: no' }
foreach ($process in $processes) {
    Write-Output ("running: pid {0}, session {1}, {2:N0} MB" -f $process.Id, $process.SessionId, ($process.WorkingSet64 / 1MB))
}
try {
    # The pipe's name contains the account's identifier, so only the part
    # that says which kind of pipe it is gets printed.
    $pipes = @([System.IO.Directory]::GetFiles('\\.\pipe\') | Where-Object { $_ -like '*tsubame-host-*' })
    foreach ($pipe in $pipes) {
        $kind = 'for ordinary programs'
        if ($pipe.EndsWith('-h')) { $kind = 'for elevated programs' }
        if ($pipe.EndsWith('-s')) { $kind = 'for sandboxed programs' }
        Write-Output "pipe: present ($kind)"
    }
    if ($pipes.Count -eq 0) { Write-Output 'pipe: none' }
} catch {
    Write-Output 'pipe: could not list pipes'
}
$hostExe = Join-Path $Dest 'tsubame-host.exe'
if (Test-Path -LiteralPath $hostExe) {
    # The host has no console window; its output is only visible through a
    # pipe, as here. It answers for the kind of program that asks: run this
    # script from an ordinary (not elevated) PowerShell to see the host that
    # ordinary programs use.
    $answer = & $hostExe status 2>&1 | Out-String
    Write-Output ("status (exit code {0}):" -f $LASTEXITCODE)
    Write-Output $answer.TrimEnd()
}

Section 'User data'
# Sizes and counts only. These files hold the user's own words, which
# conversions they corrected and the phrases they committed; nothing of
# their content is printed.
$data = $null
if ($env:LOCALAPPDATA) { $data = Join-Path $env:LOCALAPPDATA 'tsubame' }
if ($data -and (Test-Path -LiteralPath $data)) {
    Write-Output 'directory: %LOCALAPPDATA%\tsubame (present)'
    foreach ($file in @('user-dictionary.tsv', 'learning.tsv', 'input-history.tsv')) {
        $path = Join-Path $data $file
        if (Test-Path -LiteralPath $path) {
            try {
                # The input history is encrypted, and has no lines to count.
                # Read through .NET: Windows PowerShell and PowerShell 7 ask
                # Get-Content for bytes in different ways.
                $start = New-Object byte[] 8
                $stream = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite, Delete')
                try { $null = $stream.Read($start, 0, 8) } finally { $stream.Dispose() }
                if ([BitConverter]::ToString($start) -eq '89-54-53-42-53-45-41-4C') {
                    Write-Output ("{0,-22} {1,10} bytes, encrypted" -f $file, (Get-Item -LiteralPath $path).Length)
                    continue
                }
                $lines = @(Get-Content -LiteralPath $path -ErrorAction Stop |
                    Where-Object { $_ -and -not $_.StartsWith('#') }).Count
                Write-Output ("{0,-22} {1,10} bytes, {2} entries" -f $file, (Get-Item -LiteralPath $path).Length, $lines)
            } catch {
                Write-Output ("{0,-22} present, could not be read" -f $file)
            }
        } else {
            Write-Output ("{0,-22} none" -f $file)
        }
    }
    if (Test-Path -LiteralPath (Join-Path $data 'learning.off')) {
        Write-Output 'learning: switched off'
    } else {
        Write-Output 'learning: on'
    }
    if (Test-Path -LiteralPath (Join-Path $data 'input-history.unsaved')) {
        Write-Output 'input history: cannot be saved at the moment'
    }
    # The settings hold nothing typed; only whether suggestions are on is
    # shown.
    $settings = Join-Path $data 'settings.tsv'
    if ((Test-Path -LiteralPath $settings) -and
        (Select-String -LiteralPath $settings -Pattern '^suggest\.show\toff\s*$' -Quiet)) {
        Write-Output 'suggestions: switched off'
    } else {
        Write-Output 'suggestions: on'
    }
    $aside = @(Get-ChildItem -LiteralPath $data -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -like '*.damaged' -or $_.Name -like '*.before-repair' }).Count
    Write-Output "files set aside as damaged: $aside"
    Write-Output 'to delete everything: stop tsubame-host.exe, then delete that directory'
} else {
    Write-Output 'directory: %LOCALAPPDATA%\tsubame (not there: nothing has been kept for this account)'
}

Section 'Trace'
# Not named $trace: variable names ignore case, and $Trace is the parameter.
$setting = Get-ItemProperty -Path 'HKLM:\SOFTWARE\tsubame' -Name 'Trace' -ErrorAction SilentlyContinue
if ($setting -and $setting.Trace -eq 1) { Write-Output 'debug output: on' } else { Write-Output 'debug output: off' }
