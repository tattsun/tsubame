# CI checks of tsubame's Windows installer (the MSI package, see
# docs/installer.md), run on the Windows runner by windows.yml after the
# package's installation by install.ps1 has been tested, in the same
# simulated fresh Windows (no Visual C++ runtime, a search path of Windows'
# own directories).
#
#   -Step script-uninstall          uninstall.ps1 removes install.ps1's
#     -Package <dir>                installation (windows.yml checks the
#                                   rest): the running user's AppContainer
#                                   profile left behind goes, the canary
#                                   (below) stays intact. With a text
#                                   service loaded and another file open it
#                                   asks nothing, deletes the rest and says
#                                   what stays; what a junction in the
#                                   directory leads to stays; run again
#                                   once the file is closed, it finishes
#   -Step rollback  -Msi <package>  an installation that fails (its text
#                                   service cannot be loaded) fails with
#                                   Windows Installer's error and leaves
#                                   nothing behind
#   -Step install   -Msi <package>  the first installation, silent: the text
#                                   service registered, added to the
#                                   installing user's keyboards, started at
#                                   sign-in, in the Start menu; in Program
#                                   Files whatever the command line says
#   -Step upgrade   -Msi <package>  a newer build over it while a 64-bit and
#     -Package <dir>                a 32-bit program have the text service
#                                   loaded and the engine host runs: no
#                                   program but tsubame's own is stopped, no
#                                   restart is asked for, the held files are
#                                   deleted when Windows next starts; the
#                                   two programs (ordinary ones, started
#                                   through the package's probe) are what
#                                   Restart Manager names for the files set
#                                   aside, and the settings window's Updates
#                                   page names them, until they end
#   -Step repair    -Msi <package>  a repair puts back a missing file and
#                                   cleans up nothing
#   -Step installed -Package <dir>  what is installed is the staged package,
#                                   file for file, but for the test probes;
#                                   sandboxed applications may read the
#                                   text service; the shortcuts, the
#                                   sign-in entry, the entry in Settings >
#                                   Apps; tsubame's icon (the swallow) for
#                                   the input profile, the programs, the
#                                   shortcuts and that entry; diagnose.ps1
#   -Step pictures                  pictures of the screen where Windows
#                                   shows tsubame's icon, for a person to
#                                   look at: the settings program's window
#                                   and the taskbar, the list of input
#                                   methods (Win+Space), tsubame's entry in
#                                   Settings > Apps. A picture that cannot
#                                   be taken is reported, not failed.
#   -Step updater                   the updater and its scheduled task: a
#                                   standard user may start the task and
#                                   not delete it; with no answer it touches
#                                   nothing; as the system account, with the
#                                   network blocked, it keeps its log and
#                                   state in a directory of its own and
#                                   takes "Check now"; a check by an
#                                   administrator asks GitHub (the one step
#                                   that goes on the network); a policy of
#                                   no stops it
#   -Step update-page               the settings window's Updates page in
#                                   every state of a run of the updater,
#                                   photographed, light and dark, at two
#                                   scales; then Check now is pressed and
#                                   the real updater, with the network
#                                   blocked, followed to its end
#   -Step type      -Package <dir>  the probe of the staged package (the
#                                   installer has none) types through what
#                                   is installed: an ordinary program, an
#                                   AppContainer, low integrity, and a
#                                   32-bit program at low integrity
#   -Step uninstall                 silent uninstallation leaves what the
#                                   uninstallation by uninstall.ps1 must
#                                   leave (the same checks), and no
#                                   directory, no keyboard, no entry
#   -Step self-update -Msi <package> -Earlier <package>
#                                   an update that replaces the running
#                                   updater, without the network: the
#                                   earlier build installed, the newer one
#                                   installed by the updater's own task as
#                                   the system account (install-file); the
#                                   installer held against writing, the
#                                   running updater set aside, the task
#                                   registered again; then removed
#   -Step stay-open -Msi <package> -Earlier <package> -Broken <package>
#     -OlderSettings <exe>          updates while the settings and word
#                                   registration are open, in a build that
#                                   says it is an older version: one that
#                                   fails and is undone, one that goes
#                                   through, both by the updater's own task.
#                                   The windows stay, with what was typed;
#                                   the settings program's file is the new
#                                   one, and what is left of the old one is
#                                   listed (evidence\installer\
#                                   stay-open-left.txt); the settings opened
#                                   again are the new version's; removing
#                                   tsubame closes the windows
#   -Step pages -Msi <package>      the installer's pages, clicked through
#     -Earlier <package>            with UI Automation as a person would: in
#                                   English (cancelled, then the earlier
#                                   build installed with automatic updates
#                                   off) and in Japanese (the newer build
#                                   over it, updates turned on, then
#                                   removed); each page's texts are the
#                                   package's for the display language, the
#                                   pages are kept as pictures
#
# The key that holds the machine's answer about automatic updates
# (docs/updater.md) has its access list in every step that installs, and
# the answer is kept across an upgrade and a repair (Test-UpdateKey below).
# The updater's scheduled task is there after each of those, with what it
# runs and who may run it, and gone after a failed installation and after
# uninstalling (Test-UpdateTask below).
#
# Windows Error Reporting leaves tsubame's programs out while the package is
# installed (rollback, install, upgrade, repair, uninstall): the values are
# there exactly when they should be and look as Windows' own function makes
# them, and another program's exclusion is never touched (Set-WerCanary
# below).
#
# Around install, upgrade, repair and uninstall (and uninstall.ps1): the
# AppContainer profiles that the installing user's engine hosts left behind
# go (installing, upgrading, uninstalling) or stay (repairing, or while
# their host runs), and a canary planted in other users' profiles, where
# only an installer that acted there as the system account would find it,
# stays intact (Set-Canary below).
#
# Writes to evidence\installer: for each run of Windows Installer, what
# tsubame's custom actions logged and Windows Installer's result (not the
# whole log, which describes the machine), and the probe's output.
#
# Keep this file ASCII-only (see packaging/windows/install.ps1).

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('script-uninstall', 'rollback', 'install', 'upgrade', 'repair', 'installed', 'pictures', 'updater', 'update-page', 'type',
        'uninstall', 'pages', 'self-update', 'stay-open')]
    [string]$Step,
    [string]$Msi = '',
    [string]$Earlier = '',
    [string]$Broken = '',
    [string]$OlderSettings = '',
    [string]$Package = ''
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

# crates/tsubame-tsf/src/guids.rs (packaging/windows/setup checks its own
# copy against it).
$Clsid = '{5D2A4971-57DA-45F1-975C-4A413454E9F7}'
$Tip = '0411:{5D2A4971-57DA-45F1-975C-4A413454E9F7}{3517F251-76BE-44A2-81E0-D582196CAE09}'
$Dir = Join-Path $env:ProgramFiles 'tsubame'
$StartMenu = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\tsubame'
$RunKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run'
$UninstallKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'
$Evidence = Join-Path (Get-Location).Path 'evidence\installer'
$Logs = Join-Path $env:RUNNER_TEMP 'installer-logs'
New-Item -ItemType Directory -Force -Path $Evidence, $Logs | Out-Null
$script:Failures = 0

function Check([bool]$Condition, [string]$Text) {
    if ($Condition) {
        Write-Host "ok: $Text"
    } else {
        Write-Host "FAILED: $Text"
        $script:Failures++
    }
}

function Write-Evidence([string]$Name, [string[]]$Lines) {
    $path = Join-Path $Evidence $Name
    [IO.File]::WriteAllText($path, (($Lines -join "`n") + "`n"), (New-Object System.Text.UTF8Encoding($false)))
}

# The user's profile directory and the machine's name stay out of what is
# printed and kept.
function Get-Plain([string]$Line) {
    $text = $Line
    if ($env:USERPROFILE) { $text = $text.Replace($env:USERPROFILE, '%USERPROFILE%') }
    if ($env:COMPUTERNAME) { $text = $text.Replace($env:COMPUTERNAME, '%COMPUTERNAME%') }
    return $text
}

# Runs msiexec silently with a verbose log in the runner's temporary
# directory, and keeps the lines that say what tsubame's actions did and how
# it ended.
function Invoke-Msiexec([string]$Name, [string[]]$Arguments) {
    $log = Join-Path $Logs "$Name.log"
    if (Test-Path -LiteralPath $log) { Remove-Item -LiteralPath $log -Force }
    $all = @($Arguments) + @('/qn', '/norestart', '/l*v', ('"' + $log + '"'))
    Write-Host "msiexec $($Arguments -join ' ') /qn /norestart"
    $process = Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\msiexec.exe') -ArgumentList $all -Wait -PassThru
    $code = $process.ExitCode
    $kept = @("msiexec exit code: $code")
    if (Test-Path -LiteralPath $log) {
        $pattern = 'tsubame setup:|Return value 3|returned actual error code|Error \d{4}\.|' +
            'Product: tsubame|success or error status|Windows Installer requires a system restart'
        foreach ($line in @(Get-Content -LiteralPath $log)) {
            if ($line -match $pattern) { $kept += (Get-Plain $line) }
        }
    }
    $kept | ForEach-Object { Write-Host "  $_" }
    Write-Evidence "$Name.txt" $kept
    return $code
}

# The rows of a query on a package, each an array of its columns' text.
function Get-MsiRows([string]$Path, [string]$Query, [int]$Columns) {
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $database = $installer.GetType().InvokeMember('OpenDatabase', 'InvokeMethod', $null, $installer, @([string]$Path, 0))
    $view = $database.GetType().InvokeMember('OpenView', 'InvokeMethod', $null, $database, @($Query))
    [void]$view.GetType().InvokeMember('Execute', 'InvokeMethod', $null, $view, $null)
    $rows = @()
    while ($true) {
        $record = $view.GetType().InvokeMember('Fetch', 'InvokeMethod', $null, $view, $null)
        if (-not $record) { break }
        $row = @()
        for ($i = 1; $i -le $Columns; $i++) {
            $row += $record.GetType().InvokeMember('StringData', 'GetProperty', $null, $record, @($i))
        }
        $rows += , $row
    }
    [void]$view.GetType().InvokeMember('Close', 'InvokeMethod', $null, $view, $null)
    [void][Runtime.InteropServices.Marshal]::ReleaseComObject($database)
    [void][Runtime.InteropServices.Marshal]::ReleaseComObject($installer)
    return , $rows
}

function Get-ProductCode([string]$Path) {
    return (Get-MsiRows $Path "SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'ProductCode'" 1)[0][0]
}

# The installed products named tsubame, from Settings > Apps' list. Callers
# wrap it in @(): a function that returns an empty array returns nothing.
function Get-Products {
    return @(Get-ChildItem -LiteralPath $UninstallKey -ErrorAction SilentlyContinue |
        Where-Object { "$($_.GetValue('DisplayName'))" -eq 'tsubame' } |
        ForEach-Object { $_.PSChildName })
}

function Get-Registered([string]$View) {
    $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey('LocalMachine', $View)
    try {
        $classKey = $base.OpenSubKey("SOFTWARE\Classes\CLSID\$Clsid\InprocServer32")
        $profileKey = $base.OpenSubKey("SOFTWARE\Microsoft\CTF\TIP\$Clsid")
        $path = $null
        if ($classKey) { $path = "$($classKey.GetValue(''))"; $classKey.Close() }
        $hasProfile = [bool]$profileKey
        if ($profileKey) { $profileKey.Close() }
        return New-Object PSObject -Property @{ Path = $path; Profile = $hasProfile }
    } finally {
        $base.Close()
    }
}

function Test-Registered([string]$When) {
    foreach ($pair in @(@('Registry64', 'x64'), @('Registry32', 'x86'))) {
        $state = Get-Registered $pair[0]
        $expected = Join-Path $Dir "$($pair[1])\tsubame_tsf.dll"
        Check ($state.Path -and ($state.Path -eq $expected)) "$When, the $($pair[1]) text service is registered at the installed file ($($state.Path))"
        Check $state.Profile "$When, its input profile is registered ($($pair[0]))"
    }
}

function Test-Unregistered([string]$When) {
    foreach ($view in 'Registry64', 'Registry32') {
        $state = Get-Registered $view
        Check (-not $state.Path) "$When, no class is registered ($view)"
        Check (-not $state.Profile) "$When, no input profile is registered ($view)"
    }
}

function Test-Enabled {
    foreach ($language in @(Get-WinUserLanguageList)) {
        if (@($language.InputMethodTips) -contains $Tip) { return $true }
    }
    return $false
}

function Get-RunEntry {
    $run = Get-ItemProperty -LiteralPath $RunKey -Name 'tsubame-host' -ErrorAction SilentlyContinue
    if ($run) { return "$($run.'tsubame-host')" }
    return $null
}

# Files Windows will rename or delete when it next starts. Each value holds
# pairs of source and target (an empty target deletes); how .NET returns
# the empty strings differs between versions, so this returns every path
# named, and the custom actions only ever schedule deletions. MoveFileEx
# adds to the second value when it exists. On the runner the sources look
# like `*1\??\C:\...`: the prefix before the NT form goes too.
function Get-PendingDeletes {
    $paths = @()
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey('SYSTEM\CurrentControlSet\Control\Session Manager')
    if (-not $key) { return @() }
    try {
        foreach ($name in 'PendingFileRenameOperations', 'PendingFileRenameOperations2') {
            $paths += @(@($key.GetValue($name)) | Where-Object { $_ } |
                ForEach-Object { "$_" -replace '^(\*\d+)?!?\\\?\?\\', '' })
        }
    } finally {
        $key.Close()
    }
    return $paths
}

# No installed file is among Windows' deletions at its next start: a
# removal that deleted files in use at their own names (rather than setting
# them aside first, as the installer does) would take the new files with
# it.
function Test-KeptAtRestart([string]$When) {
    $pending = @(Get-PendingDeletes)
    $doomed = @(Get-ChildItem -LiteralPath $Dir -Recurse -File -Force -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -notlike '*.old-*' -and $pending -contains $_.FullName } |
        ForEach-Object { $_.FullName })
    Check ($doomed.Count -eq 0) "$When, no installed file is deleted when Windows next starts ($($doomed -join ', '))"
}

# A program that holds a DLL loaded, as a program a user types in holds the
# text service. Says "loaded <its process id>" in the marker file once it
# does. With -Probe, started through the probe's `ordinary` as an ordinary
# program of this user (medium integrity, not elevated), as the programs
# a user types in run; the process returned is then the probe's, which
# ends when the program does.
function Start-Holder([string]$PowerShell, [string]$Dll, [string]$Marker, [string]$Probe = '') {
    $code = @"
Add-Type -Namespace Hold -Name Native -MemberDefinition '[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern IntPtr LoadLibraryW(string name);'
`$handle = [Hold.Native]::LoadLibraryW('$Dll')
if (`$handle -eq [IntPtr]::Zero) { Set-Content -LiteralPath '$Marker' -Value ('failed: ' + [Runtime.InteropServices.Marshal]::GetLastWin32Error()) }
else { Set-Content -LiteralPath '$Marker' -Value ('loaded ' + `$PID) }
Start-Sleep -Seconds 900
"@
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
    $arguments = @('-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded)
    if ($Probe) {
        return Start-Process -FilePath $Probe -ArgumentList (@('ordinary', $PowerShell) + $arguments) `
            -PassThru -WindowStyle Hidden
    }
    return Start-Process -FilePath $PowerShell -ArgumentList $arguments -PassThru -WindowStyle Hidden
}

# Runs an uninstall.ps1 with a standard input that stays open and never
# says anything, as a console nobody sits at: if the script asks something,
# it waits for ever. (The steps of the workflow have no such input: there a
# question fails at once, and is not noticed.) Returns whether it ended by
# itself, its exit code and its lines.
function Invoke-Uninstall([string]$Script) {
    $start = New-Object Diagnostics.ProcessStartInfo (Join-Path $PSHOME 'powershell.exe')
    $start.Arguments = '-NoProfile -ExecutionPolicy Bypass -File "' + $Script + '"'
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $process = [Diagnostics.Process]::Start($start)
    $output = $process.StandardOutput.ReadToEndAsync()
    $ended = $process.WaitForExit(60000)
    if (-not $ended) { $process.Kill() }
    $lines = @()
    if ($output.Wait(10000)) { $lines = @($output.Result -split "`r?`n" | Where-Object { $_ }) }
    $lines | ForEach-Object { Write-Host "  $(Get-Plain $_)" }
    $code = $null
    if ($ended) { $code = $process.ExitCode }
    return @{ Ended = $ended; Code = $code; Lines = $lines }
}

# The process id in a marker that says "loaded <id>", or 0.
function Get-HolderId([string]$Answer) {
    if ($Answer -match '^loaded (\d+)$') { return [int]$Matches[1] }
    return 0
}

# The programs of this user, in this session, that Restart Manager says
# have a text service set aside by an update loaded, as the settings
# program's checker prints them (`--older-apps`, as an ordinary program,
# as the settings window asks): process id -> name. Written to the
# evidence as older-apps-<When>.txt.
function Get-OlderApps([string]$Checker, [string]$When) {
    $lines = @(& $Checker --older-apps $Dir --integrity medium)
    $code = $LASTEXITCODE
    foreach ($line in $lines) { Write-Host "  $line" }
    Write-Evidence "older-apps-$When.txt" $lines
    Check ($code -eq 0) "$When, Restart Manager answered the settings program's question (exit code $code)"
    $named = @{}
    foreach ($line in $lines) {
        if ($line -match '^older-apps: (\d+) (.+)$') { $named[[int]$Matches[1]] = $Matches[2] }
    }
    return $named
}

# The checker's pictures (BMP) in the evidence, as PNG.
function Convert-Pictures {
    Add-Type -AssemblyName System.Drawing
    foreach ($file in @(Get-ChildItem -LiteralPath $Evidence -Filter '*.bmp' -ErrorAction SilentlyContinue)) {
        $image = [System.Drawing.Image]::FromFile($file.FullName)
        $image.Save(($file.FullName -replace '\.bmp$', '.png'), [System.Drawing.Imaging.ImageFormat]::Png)
        $image.Dispose()
        Remove-Item -LiteralPath $file.FullName
    }
}

# Up to two minutes: the 32-bit Windows PowerShell can take more than half a
# minute on the runner to start and compile the holder.
function Wait-Marker([string]$Marker) {
    for ($i = 0; $i -lt 240; $i++) {
        if (Test-Path -LiteralPath $Marker) {
            $text = "$(Get-Content -LiteralPath $Marker -ErrorAction SilentlyContinue)".Trim()
            if ($text) { return $text }
        }
        Start-Sleep -Milliseconds 500
    }
    return 'no answer'
}

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
}

Add-Type -Namespace TsubameInstaller -Name Native -MemberDefinition @'
[DllImport("userenv.dll", CharSet = CharSet.Unicode)]
public static extern int CreateAppContainerProfile(string name, string display, string description, IntPtr capabilities, int count, out IntPtr sid);
[DllImport("advapi32.dll")]
public static extern IntPtr FreeSid(IntPtr sid);
[DllImport("userenv.dll", CharSet = CharSet.Unicode)]
public static extern int CreateProfile(string sid, string user, System.Text.StringBuilder path, uint size);
[DllImport("wer.dll", CharSet = CharSet.Unicode)]
public static extern int WerAddExcludedApplication(string exeName, bool allUsers);
[DllImport("wer.dll", CharSet = CharSet.Unicode)]
public static extern int WerRemoveExcludedApplication(string exeName, bool allUsers);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern IntPtr CreateRemoteThread(IntPtr process, IntPtr security, UIntPtr stack, IntPtr start, IntPtr parameter, uint flags, IntPtr id);
[DllImport("kernel32.dll")]
public static extern bool CloseHandle(IntPtr handle);
[DllImport("kernel32.dll")]
public static extern uint SetErrorMode(uint mode);
'@
# HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)
$AlreadyExists = -2147024713
$Mappings = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppContainer\Mappings'

# Leaves an AppContainer profile behind for the user running this, as an
# engine host killed between registering and deleting it does. The names
# are the host's (tsubame.inference.<process id>.<count>); process ids not
# divisible by four are never a real process's.
function New-LeftProfile([string]$Name) {
    $sid = [IntPtr]::Zero
    $hr = [TsubameInstaller.Native]::CreateAppContainerProfile($Name, 'left behind', 'left behind', [IntPtr]::Zero, 0, [ref]$sid)
    if ($hr -ge 0) { [void][TsubameInstaller.Native]::FreeSid($sid) }
    Check ($hr -ge 0 -or $hr -eq $AlreadyExists) ('a profile {0} is left behind (0x{1:x8})' -f $Name, $hr)
}

# Whether anything of such a profile is there: its folder or its
# registration.
function Test-LeftProfile([string]$Name) {
    $folder = Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA "Packages\$Name")
    $registered = @(Get-ChildItem -LiteralPath $Mappings -ErrorAction SilentlyContinue |
        Where-Object { "$($_.GetValue('Moniker'))" -eq $Name }).Count -gt 0
    return ($folder -or $registered)
}

# Windows Error Reporting's list of programs it leaves out for all users,
# where WerAddExcludedApplication writes it with bAllUsers (HKLM, the
# 64-bit view), and the programs the package puts on it: those of tsubame
# that hold what is typed or the user's words (docs/installer.md).
$WerKey = 'SOFTWARE\Microsoft\Windows\Windows Error Reporting\ExcludedApplications'
$Excluded = @('tsubame-host.exe', 'tsubame-infer.exe', 'tsubame-settings.exe', 'tsubame.exe')
# Another program's exclusion, made by Windows' own function before the
# first installation: the installer must leave it alone, and its own values
# must look like it.
$WerCanary = 'tsubame-ci-canary.exe'

# Where Windows Error Reporting keeps its reports, and its settings.
$WerPlaces = @((Join-Path $env:ProgramData 'Microsoft\Windows\WER'), (Join-Path $env:LOCALAPPDATA 'Microsoft\Windows\WER'))
$WerSettings = @('HKLM:\SOFTWARE\Microsoft\Windows\Windows Error Reporting', 'HKCU:\SOFTWARE\Microsoft\Windows\Windows Error Reporting',
    'HKLM:\SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting')

# Has Windows Error Reporting report the programs that this shell starts
# from now on, into the queue of this computer and never to Microsoft, and
# write a small dump of each into $Dumps. What it is told by who started a
# program (the error mode, which a program inherits) comes from the
# runner's programs otherwise. Returns what Disable-CrashReports puts back.
function Enable-CrashReports([string]$Dumps) {
    $before = @{ Mode = [TsubameInstaller.Native]::SetErrorMode(0); Entries = @() }
    # (Consent 4 is what makes a report without asking; the server is this
    # computer, on which none listens.)
    $wanted = @(@($WerSettings[0], 'Disabled', 0), @($WerSettings[0], 'DontShowUI', 1), @($WerSettings[0], 'ForceQueue', 1),
        @($WerSettings[0], 'CorporateWERServer', '127.0.0.1'), @("$($WerSettings[0])\Consent", 'DefaultConsent', 4), @($WerSettings[1], 'Disabled', 0), @("$($WerSettings[0])\LocalDumps", 'DumpFolder', $Dumps), @("$($WerSettings[0])\LocalDumps", 'DumpType', 1))
    foreach ($place in $WerSettings) {
        $said = @(Get-ItemProperty -LiteralPath $place -ErrorAction SilentlyContinue | ForEach-Object { $_.PSObject.Properties } |
            Where-Object { $_.Name -notlike 'PS*' } | ForEach-Object { "$($_.Name)=$($_.Value)" })
        Write-Host "  ${place}: $($said -join ', ')"
    }
    Write-Host "  WerSvc: $((Get-Service -Name WerSvc -ErrorAction SilentlyContinue | ForEach-Object { "$($_.Status), $($_.StartType)" })); error mode: $($before.Mode)"
    if (Get-Command Get-WindowsErrorReporting -ErrorAction SilentlyContinue) {
        Write-Host "  Get-WindowsErrorReporting: $(Get-WindowsErrorReporting -ErrorAction SilentlyContinue)"
        [void](Enable-WindowsErrorReporting -ErrorAction SilentlyContinue)
    }
    New-Item -ItemType Directory -Force -Path $Dumps | Out-Null
    foreach ($one in $wanted) {
        $path, $name, $value = $one
        if (-not (Test-Path -LiteralPath $path)) { New-Item -Path $path -Force | Out-Null }
        $before.Entries += , @($path, $name, (Get-Item -LiteralPath $path).GetValue($name, $null))
        Set-ItemProperty -LiteralPath $path -Name $name -Value $value
    }
    return $before
}

function Disable-CrashReports($Before) {
    foreach ($one in $Before.Entries) {
        $path, $name, $value = $one
        if ($null -eq $value) { Remove-ItemProperty -LiteralPath $path -Name $name -ErrorAction SilentlyContinue }
        else { Set-ItemProperty -LiteralPath $path -Name $name -Value $value }
    }
    [void][TsubameInstaller.Native]::SetErrorMode($Before.Mode)
}

# Makes each of the programs ($Programs, by what it is) crash (a thread that
# starts where no code is) and returns what Windows Error Reporting made of
# it: a line for each report, dump and event, with the program's name in it.
# It waits for the report of a program whose name begins with $Expected.
function Get-CrashReports($Programs, [string]$Expected, [string]$Dumps) {
    $started = Get-Date
    foreach ($what in $Programs.Keys) {
        $process = $Programs[$what]
        $thread = [TsubameInstaller.Native]::CreateRemoteThread($process.Handle, [IntPtr]::Zero, [UIntPtr]::Zero, [IntPtr]16, [IntPtr]::Zero, 0, [IntPtr]::Zero)
        Check ($thread -ne [IntPtr]::Zero) "${what}: made to crash"
        [void][TsubameInstaller.Native]::CloseHandle($thread)
    }
    foreach ($what in $Programs.Keys) {
        $process = $Programs[$what]
        Check ($process.WaitForExit(60000)) "${what}: ended by it"
        Write-Host "  ${what}: process $($process.Id), exit code $('0x{0:x8}' -f $process.ExitCode)"
    }
    $look = {
        foreach ($place in $WerPlaces) {
            Get-ChildItem -LiteralPath $place -Recurse -Directory -Force -ErrorAction SilentlyContinue |
                Where-Object { $_.CreationTime -ge $started -and $_.Name -like '*_*_*' } | ForEach-Object { "report $($_.Name)" }
        }
        Get-ChildItem -LiteralPath $Dumps -File -ErrorAction SilentlyContinue | ForEach-Object { "dump $($_.Name)" }
        Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = $started; Id = 1000, 1001 } -ErrorAction SilentlyContinue |
            ForEach-Object { "event $($_.Id) of $($_.ProviderName): $("$($_.Message)" -replace '\s+', ' ')" }
    }
    $deadline = (Get-Date).AddSeconds(60)
    do {
        Start-Sleep -Seconds 5
        $found = @(& $look)
    } while ((Get-Date) -lt $deadline -and @($found | Where-Object { Test-Reported $_ $Expected }).Count -eq 0)
    # The others have had as long as it, and some more.
    Start-Sleep -Seconds 10
    $found = @(& $look)
    $found | ForEach-Object { Write-Host "  $(Get-Plain $_)" }
    return $found
}

# Whether a line of Get-CrashReports is a report of a program whose name
# begins with $Name (event 1000 is only a note that the program crashed).
function Test-Reported([string]$Line, [string]$Name) {
    return $Line -match "^(report|event 1001).*$([regex]::Escape($Name))"
}

# Every value on that list, as "kind:data" by name.
function Get-Exclusions {
    $values = @{}
    $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey('LocalMachine', 'Registry64')
    try {
        $key = $base.OpenSubKey($WerKey)
        if ($key) {
            try {
                foreach ($name in $key.GetValueNames()) {
                    $values[$name] = "$($key.GetValueKind($name)):$($key.GetValue($name))"
                }
            } finally {
                $key.Close()
            }
        }
    } finally {
        $base.Close()
    }
    return $values
}

function Set-WerCanary {
    if ((Get-Exclusions).ContainsKey($WerCanary)) { return }
    $hr = [TsubameInstaller.Native]::WerAddExcludedApplication($WerCanary, $true)
    Check ($hr -eq 0) ('another program is excluded from error reporting by WerAddExcludedApplication, for all users (0x{0:x8})' -f $hr)
}

function Test-Excluded([string]$When) {
    $values = Get-Exclusions
    $reference = $values[$WerCanary]
    Check ([bool]$reference) "$When, the other program's exclusion is in HKLM\$WerKey ($reference)"
    foreach ($name in $Excluded) {
        Check ($values.ContainsKey($name) -and $values[$name] -eq $reference) `
            "$When, $name is excluded from error reporting as WerAddExcludedApplication excludes a program ($($values[$name]))"
    }
}

function Test-NotExcluded([string]$When) {
    $values = Get-Exclusions
    $left = @($Excluded | Where-Object { $values.ContainsKey($_) })
    Check ($left.Count -eq 0) "$When, no program of tsubame is excluded from error reporting (left: $($left -join ', '))"
    Check ($values.ContainsKey($WerCanary)) "$When, the other program's exclusion is still there"
}

# The machine's answer about automatic updates (docs/updater.md), as
# "kind:data", 'none' without one, 'no key' without the key.
$UpdateKey = 'SOFTWARE\tsubame\Update'
function Get-UpdateAnswer {
    $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey('LocalMachine', 'Registry64')
    try {
        $key = $base.OpenSubKey($UpdateKey)
        if (-not $key) { return 'no key' }
        try {
            $value = $key.GetValue('Automatic')
            if ($null -eq $value) { return 'none' }
            return "$($key.GetValueKind('Automatic')):$value"
        } finally {
            $key.Close()
        }
    } finally {
        $base.Close()
    }
}

function Set-UpdateAnswer([int]$Value) {
    $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey('LocalMachine', 'Registry64')
    try {
        $key = $base.OpenSubKey($UpdateKey, $true)
        $key.SetValue('Automatic', $Value, [Microsoft.Win32.RegistryValueKind]::DWord)
        $key.Close()
    } finally {
        $base.Close()
    }
}

# The answer is as expected, and the key's access list is the package's:
# protected (nothing inherited from HKLM\SOFTWARE), all of it for the
# system account and administrators, reading and setting values (no
# subkeys, no links, no change of the access list) for users.
function Test-UpdateKey([string]$When, [string]$Expected) {
    $answer = Get-UpdateAnswer
    Check ($answer -eq $Expected) "$When, the machine's answer about automatic updates is $Expected ($answer)"
    $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey('LocalMachine', 'Registry64')
    try {
        $key = $base.OpenSubKey($UpdateKey)
        if (-not $key) { Check $false "$When, the update key is there"; return }
        $security = $key.GetAccessControl([Security.AccessControl.AccessControlSections]::Access)
        $key.Close()
    } finally {
        $base.Close()
    }
    $wanted = @{ 'S-1-5-18' = 0xF003F; 'S-1-5-32-544' = 0xF003F; 'S-1-5-32-545' = 0x2001B }
    $rules = @($security.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))
    $seen = @{}
    $wrong = @()
    foreach ($rule in $rules) {
        $sid = $rule.IdentityReference.Value
        $rights = [int]$rule.RegistryRights
        $seen[$sid] = $true
        if ($rule.AccessControlType -ne 'Allow' -or -not $wanted.ContainsKey($sid) -or $wanted[$sid] -ne $rights -or $rule.IsInherited) {
            $wrong += ('{0} {1} 0x{2:x}' -f $rule.AccessControlType, $sid, $rights)
        }
    }
    $absent = @($wanted.Keys | Where-Object { -not $seen.ContainsKey($_) })
    Check ($security.AreAccessRulesProtected -and $wrong.Count -eq 0 -and $absent.Count -eq 0) `
        "$When, the update key's access list is the package's ($($security.GetSecurityDescriptorSddlForm('Access')))"
}

# The updater's scheduled task (packaging/windows/installer/update-task.xml),
# through the task scheduler's own objects; $null when there is none.
$TaskName = 'tsubame-update'
$Schtasks = Join-Path $env:SystemRoot 'System32\schtasks.exe'
function Get-UpdateTask {
    $service = New-Object -ComObject Schedule.Service
    $service.Connect()
    try {
        return $service.GetFolder('\').GetTask($TaskName)
    } catch {
        return $null
    }
}

# File rights that change, delete or take over a task (or a file).
$WriteRights = 0x2 -bor 0x4 -bor 0x10 -bor 0x40 -bor 0x100 -bor 0x10000 -bor 0x40000 -bor 0x80000 -bor 0x10000000 -bor 0x40000000

# There (or not): it runs the installed updater with its one fixed argument
# as the local system account; the system account and administrators have
# it all, users may read and run it and nothing more, nobody else has
# anything.
function Test-UpdateTask([string]$When, [bool]$Present = $true) {
    $task = Get-UpdateTask
    if (-not $Present) {
        Check ($null -eq $task) "$When, the updater's scheduled task is not there"
        return
    }
    if (-not $task) {
        Check $false "$When, the updater's scheduled task is there"
        return
    }
    $definition = [xml]$task.Xml
    $exec = @($definition.Task.Actions.Exec)
    $user = "$($definition.Task.Principals.Principal.UserId)"
    $sid = $user
    if ($user -notmatch '^S-1-') {
        $sid = (New-Object Security.Principal.NTAccount($user)).Translate([Security.Principal.SecurityIdentifier]).Value
    }
    $command = ''
    $arguments = ''
    if ($exec.Count -eq 1) {
        $command = [Environment]::ExpandEnvironmentVariables("$($exec[0].Command)".Trim('"'))
        $arguments = "$($exec[0].Arguments)"
    }
    Check ($exec.Count -eq 1 -and $command -eq (Join-Path $Dir 'tsubame-update.exe') -and $arguments -eq 'scheduled' -and
        $sid -eq 'S-1-5-18') "$When, the updater's task runs the installed updater, 'scheduled', as the local system account ($command $arguments as $user)"
    $sddl = $task.GetSecurityDescriptor(4)
    $descriptor = New-Object Security.AccessControl.RawSecurityDescriptor($sddl)
    $wrong = @()
    $usersRun = $false
    foreach ($ace in @($descriptor.DiscretionaryAcl)) {
        if ($ace.AceType -ne 'AccessAllowed') { continue }
        $who = $ace.SecurityIdentifier.Value
        if ($who -eq 'S-1-5-18' -or $who -eq 'S-1-5-32-544') { continue }
        if ($who -eq 'S-1-5-32-545' -and -not ($ace.AccessMask -band $WriteRights)) {
            if ($ace.AccessMask -band 0x20) { $usersRun = $true }
            continue
        }
        $wrong += ('{0} 0x{1:x}' -f $who, $ace.AccessMask)
    }
    Check ($usersRun -and $wrong.Count -eq 0) "$When, users may run the updater's task and not change it; nobody else has a right ($sddl)"
}

# The rules of an access list that are not exactly $Wanted (who: rights),
# allowed; inherited ones are right only when $Inherited is.
function Get-WrongRules($Acl, [hashtable]$Wanted, [bool]$Inherited) {
    $wrong = @()
    $seen = @{}
    foreach ($entry in @($Acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))) {
        $who = $entry.IdentityReference.Value
        $rights = [int]$entry.FileSystemRights
        if ($entry.AccessControlType -ne 'Allow' -or -not $Wanted.ContainsKey($who) -or $Wanted[$who] -ne $rights -or
            $entry.IsInherited -ne $Inherited) {
            $wrong += ('{0} {1} 0x{2:x}{3}' -f $entry.AccessControlType, $who, $rights, $(if ($entry.IsInherited) { ' inherited' } else { '' }))
        }
        $seen[$who] = $true
    }
    foreach ($who in $Wanted.Keys) { if (-not $seen.ContainsKey($who)) { $wrong += "no $who" } }
    return $wrong
}

# Starts the task and waits until that run has ended; its result, or $null
# if it did not run within two minutes. $Start runs the command that starts
# it (as whoever the caller likes) and returns the command's exit code.
function Invoke-UpdateTask([scriptblock]$Start) {
    $before = (Get-UpdateTask).LastRunTime
    Start-Sleep -Seconds 1
    $code = & $Start
    if ($code -ne 0) { return $null }
    $deadline = (Get-Date).AddMinutes(2)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 500
        $task = Get-UpdateTask
        # 4: running.
        if ($task.State -ne 4 -and $task.LastRunTime -ne $before) { return $task.LastTaskResult }
    }
    return $null
}

# Sets the task to install a package from a file, for one run (install-file:
# what an update does once its download has checked out); the installation
# registers the package's own definition again.
function Set-UpdateTaskFile([string]$Path) {
    $definition = [xml](Get-UpdateTask).Xml
    $definition.Task.Actions.Exec.Arguments = "install-file `"$Path`""
    $xmlFile = Join-Path $Logs 'update-task-file.xml'
    [IO.File]::WriteAllText($xmlFile, $definition.OuterXml, [Text.Encoding]::Unicode)
    & $Schtasks /Create /TN $TaskName /XML $xmlFile /F | Out-Null
    return $LASTEXITCODE -eq 0
}

# Waits until the updater, set aside or not, has ended.
function Wait-UpdaterEnd {
    $deadline = (Get-Date).AddMinutes(8)
    do {
        Start-Sleep -Seconds 2
        $running = @(Get-Process -Name 'tsubame-update*' -ErrorAction SilentlyContinue)
    } while ($running.Count -gt 0 -and (Get-Date) -lt $deadline)
    return $running.Count -eq 0
}

# Runs a program as a standard user of the machine (created here, with a
# password nobody needs or sees); its exit code, and its output in
# $script:AsUserOutput.
function Invoke-AsUser([string]$File, [string[]]$Arguments) {
    $name = 'tsubame-ci-user'
    $bytes = New-Object byte[] 24
    [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $password = ConvertTo-SecureString ([Convert]::ToBase64String($bytes) + 'a1!A') -AsPlainText -Force
    if (Get-LocalUser -Name $name -ErrorAction SilentlyContinue) {
        Set-LocalUser -Name $name -Password $password
    } else {
        New-LocalUser -Name $name -Password $password -Description 'CI: a standard user' | Out-Null
    }
    $credential = New-Object Management.Automation.PSCredential($name, $password)
    $out = Join-Path $Logs 'as-user-out.txt'
    $err = Join-Path $Logs 'as-user-err.txt'
    $process = Start-Process -FilePath $File -ArgumentList $Arguments -Credential $credential -WorkingDirectory $env:SystemRoot `
        -RedirectStandardOutput $out -RedirectStandardError $err -Wait -PassThru
    $script:AsUserOutput = ("$(Get-Content -LiteralPath $out -Raw) $(Get-Content -LiteralPath $err -Raw)" -replace '\s+', ' ').Trim()
    return $process.ExitCode
}

# Opens a file by its full path as the standard user and reads it, as the
# settings program does (no listing of its directory, which `cmd /c type`
# would need: it looks the name up). 0 when it could.
function Read-AsUser([string]$Path) {
    $quoted = $Path -replace "'", "''"
    $command = "try { `$text = [IO.File]::ReadAllText('$quoted'); Write-Output ('read ' + `$text.Length + ' characters'); exit 0 } " +
        "catch { Write-Output `$_.Exception.GetBaseException().Message; exit 1 }"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
    $powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    return Invoke-AsUser $powershell @('-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded)
}

# What progress.txt says the updater is doing, as the settings window finds
# out (crates/tsubame-settings/src/win/updates.rs): the phase, and "(held)"
# while the updater has the file open for writing.
function Get-UpdatePhase {
    $path = Join-Path $Dir 'updates\progress.txt'
    try {
        $stream = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite, Delete')
        try { $text = (New-Object IO.StreamReader($stream)).ReadToEnd() } finally { $stream.Dispose() }
    } catch {
        return "not read: $($_.Exception.GetBaseException().Message)"
    }
    $phase = 'none'
    if ($text -match '(?m)^phase (\w+)') { $phase = $Matches[1] }
    try {
        [IO.File]::Open($path, 'Open', 'Read', 'Read, Delete').Dispose()
        return $phase
    } catch [IO.IOException] {
        return "$phase (held)"
    }
}

# An entry of a directory as it is, without following a junction.
function Test-Junction([string]$Path) {
    try {
        return (([IO.File]::GetAttributes($Path) -band [IO.FileAttributes]::ReparsePoint) -ne 0)
    } catch {
        return $false
    }
}

$CanaryRoot = Join-Path $env:SystemDrive 'tsubame-canary'
$CanaryFiles = @('theirs\a.txt', 'theirs\deep\b.txt', 'inside\c.txt', 'own\d.txt',
    'packages\tsubame.inference.9.3\e.txt')

# A user of the machine with a profile (created here, never signed in);
# returns the profile's directory.
function Get-CanaryHome([string]$Name) {
    $user = Get-LocalUser -Name $Name -ErrorAction SilentlyContinue
    if (-not $user) {
        # A password that nobody needs or sees.
        $bytes = New-Object byte[] 24
        [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
        $password = ConvertTo-SecureString ([Convert]::ToBase64String($bytes) + 'a1!A') -AsPlainText -Force
        $user = New-LocalUser -Name $Name -Password $password -Description 'CI canary of the installer'
    }
    $sid = $user.SID.Value
    $created = New-Object System.Text.StringBuilder 260
    $hr = [TsubameInstaller.Native]::CreateProfile($sid, $Name, $created, 260)
    if ($hr -ne 0 -and $hr -ne $AlreadyExists) { throw ('a canary user''s profile could not be created (0x{0:x8})' -f $hr) }
    return "$((Get-ItemProperty -LiteralPath "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$sid").ProfileImagePath)"
}

# The canary: files that nothing may delete, and junctions to them planted
# where a cleanup of profiles left behind would look. In another user's
# Packages folder: a junction named like an inference process's profile,
# and a real folder of such a name with a junction inside. A third user's
# Packages folder is itself a junction, to a folder outside any profile
# with a real folder of such a name in it. An installer that cleaned up
# other users' profiles as the system account would follow these, and
# would let any user point it at what only the system may delete. In the
# installing user's own Packages folder: a junction of such a name that no
# profile of the user has. Planted again where missing; returns the
# junctions.
function Set-Canary {
    foreach ($file in $CanaryFiles) {
        $path = Join-Path $CanaryRoot $file
        if (-not (Test-Path -LiteralPath $path)) {
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
            [IO.File]::WriteAllText($path, "canary $file")
        }
    }
    $theirs = Join-Path (Get-CanaryHome 'tsubame-canary') 'AppData\Local\Packages'
    $moved = Join-Path (Get-CanaryHome 'tsubame-canary2') 'AppData\Local\Packages'
    $own = Join-Path $env:LOCALAPPDATA 'Packages'
    if ((Test-Path -LiteralPath $moved) -and -not (Test-Junction $moved)) {
        # Moved out of the way, not deleted.
        Rename-Item -LiteralPath $moved -NewName 'Packages-before-canary'
    }
    $links = @(
        , @((Join-Path $theirs 'tsubame.inference.9.0'), (Join-Path $CanaryRoot 'theirs'))
        , @((Join-Path $theirs 'tsubame.inference.9.1\AC'), (Join-Path $CanaryRoot 'inside'))
        , @($moved, (Join-Path $CanaryRoot 'packages'))
        , @((Join-Path $own 'tsubame.inference.9.2'), (Join-Path $CanaryRoot 'own'))
    )
    foreach ($link in $links) {
        if (-not (Test-Junction $link[0])) {
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $link[0]) | Out-Null
            New-Item -ItemType Junction -Path $link[0] -Value $link[1] | Out-Null
        }
    }
    $planted = @($links | Where-Object { Test-Junction $_[0] })
    Check ($planted.Count -eq $links.Count) "the canary is planted: $($planted.Count) junction(s), three in other users' profiles"
    return , $links
}

function Test-Canary([string]$When, $Links) {
    $intact = @($CanaryFiles | Where-Object {
            $path = Join-Path $CanaryRoot $_
            (Test-Path -LiteralPath $path) -and ([IO.File]::ReadAllText($path) -eq "canary $_")
        })
    Check ($intact.Count -eq $CanaryFiles.Count) "$When, the canary's files are intact ($($intact.Count) of $($CanaryFiles.Count))"
    $standing = @($Links | Where-Object { Test-Junction $_[0] })
    Check ($standing.Count -eq $Links.Count) "$When, the junctions planted in Packages folders are there ($($standing.Count) of $($Links.Count))"
}

# A program named as the engine host that runs from elsewhere: a profile
# with its process id must stay, as the profile of a host that runs does.
function Start-OtherHost {
    $dir = Join-Path $env:RUNNER_TEMP 'other-host'
    $exe = Join-Path $dir 'tsubame-host.exe'
    if (-not (Test-Path -LiteralPath $exe)) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        Add-Type -OutputType ConsoleApplication -OutputAssembly $exe `
            -TypeDefinition 'public static class Program { public static void Main() { System.Threading.Thread.Sleep(900000); } }'
    }
    return Start-Process -FilePath $exe -PassThru -WindowStyle Hidden
}

# The installer's pages, through UI Automation (the pages step). Windows
# Installer's pages are ordinary windows of msiexec's process; their
# controls are found by what they say, which is the package's text for
# the display language: the English in the Property table, the Japanese
# in the actions that set the same properties (pages.wxs).
function Get-PageTexts([string]$Path) {
    $texts = @{}
    foreach ($row in (Get-MsiRows $Path 'SELECT `Property`, `Value` FROM `Property`' 2)) {
        if ($row[0] -cmatch '^Tsu[A-Z]') { $texts[$row[0]] = @{ en = $row[1]; ja = $row[1] } }
    }
    foreach ($row in (Get-MsiRows $Path 'SELECT `Action`, `Type`, `Source`, `Target` FROM `CustomAction`' 4)) {
        if ($row[0] -like 'TsuJa*' -and $texts.ContainsKey($row[2])) { $texts[$row[2]].ja = $row[3] }
    }
    return $texts
}

# What a person reads: no accelerator marks, one space between words.
function Get-Plainer([string]$Text) {
    return (($Text -replace '&', '') -replace '\s+', ' ').Trim()
}

$script:Clicks = @()
$script:Recoded = 0
$script:Timeouts = 0

# Text as a person reads it. A window made with Windows' ANSI functions
# holds the package's Japanese as Shift JIS bytes (code page 932, the
# database's), and Windows hands them to a reader converted from this
# machine's ANSI code page (1252 on the runner): Latin letters where the
# Japanese was. Such text is read back as code page 932 when that gives
# Japanese; how the page draws it is in its picture.
$Latin = [Text.Encoding]::GetEncoding(1252)
$ShiftJis = [Text.Encoding]::GetEncoding(932, [Text.EncoderFallback]::ExceptionFallback, [Text.DecoderFallback]::ExceptionFallback)
function Get-Readable([string]$Text) {
    if ($Text -notmatch '[\u0080-\u00ff]' -or $Text -match '[\u3040-\u30ff\u4e00-\u9fff]') { return $Text }
    try {
        $decoded = $ShiftJis.GetString($Latin.GetBytes($Text))
        if ($decoded -match '[\u3040-\u30ff\u4e00-\u9fff]') {
            $script:Recoded++
            return $decoded
        }
    } catch {
        # Not Shift JIS after all.
    }
    return $Text
}

# Text with everything but printable ASCII as \uXXXX: what was read,
# whatever it is.
function Get-Escaped([string]$Text) {
    $out = New-Object System.Text.StringBuilder
    foreach ($c in $Text.ToCharArray()) {
        if ([int]$c -ge 0x20 -and [int]$c -lt 0x7F) { [void]$out.Append($c) } else { [void]$out.AppendFormat('\u{0:X4}', [int]$c) }
    }
    return $out.ToString()
}

# What a control of Windows' own is, from its window class and style:
# UI Automation shows every control of Windows Installer's pages as a pane,
# so the kind is read from the window itself.
function Get-Kind([IntPtr]$Handle, [string]$Fallback) {
    if ($Handle -eq [IntPtr]::Zero) { return $Fallback }
    $name = New-Object System.Text.StringBuilder 64
    [void][TsubamePages.Native]::GetClassName($Handle, $name, 64)
    $class = $name.ToString()
    # GWL_STYLE; the low four bits are a button's kind.
    $style = [TsubamePages.Native]::GetWindowLong($Handle, -16) -band 0xF
    if ($class -eq 'Button') {
        # BS_CHECKBOX, BS_AUTOCHECKBOX, BS_3STATE, BS_AUTO3STATE
        if (@(2, 3, 5, 6) -contains $style) { return 'CheckBox' }
        # BS_RADIOBUTTON, BS_AUTORADIOBUTTON; BS_GROUPBOX
        if (@(4, 9) -contains $style) { return 'RadioButton' }
        if ($style -eq 7) { return 'Group' }
        return 'Button'
    }
    if ($class -like 'RichEdit*' -or $class -eq 'Edit') { return 'Document' }
    if ($class -eq 'Static') { return 'Text' }
    return $Fallback
}

# The visible controls of a window: kind, text, whether enabled, window.
function Get-Controls($Window) {
    $controls = @()
    $all = $Window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($element in $all) {
        try {
            $current = $element.Current
            if ($current.IsOffscreen) { continue }
            $handle = [IntPtr]$current.NativeWindowHandle
            $controls += New-Object PSObject -Property @{
                Type = Get-Kind $handle ($current.ControlType.ProgrammaticName -replace '^ControlType\.', '')
                Name = Get-Plainer (Get-Readable $current.Name)
                Raw = $current.Name
                Enabled = $current.IsEnabled
                Element = $element
                Handle = $handle
            }
        } catch {
            # Gone while being read: the page changed.
        }
    }
    return , $controls
}

# The window of the process that shows the given text (a page's heading),
# waiting for it; $null if none does in time. Pages that may come first
# ($Meanwhile, each: its heading, a name for its picture, the button to
# press or '') are kept as pictures once each, and answered.
function Wait-Page([int]$ProcessId, [string]$Text, [int]$Seconds, $Meanwhile = @()) {
    $wanted = Get-Plainer $Text
    $seen = @{}
    $condition = New-Object System.Windows.Automation.PropertyCondition ($Automation::ProcessIdProperty, $ProcessId)
    $until = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $until) {
        foreach ($window in $Automation::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $condition)) {
            $controls = Get-Controls $window
            $names = @($controls | ForEach-Object { $_.Name })
            $page = New-Object PSObject -Property @{ Window = $window; Controls = $controls }
            if ($names -contains $wanted) { return $page }
            foreach ($other in $Meanwhile) {
                $heading = Get-Plainer $other[0]
                if ($names -contains $heading -and -not $seen.ContainsKey($heading)) {
                    $seen[$heading] = $true
                    Write-Host "on the way: $($other[1])"
                    Write-Page $page $other[1]
                    Save-Page $page $other[1]
                    if ($other[2]) { Invoke-Control (Find-Control $page 'Button' $other[2]) }
                }
            }
        }
        Start-Sleep -Milliseconds 250
    }
    # Not shown in time: what the process shows instead, kept as evidence.
    $script:Timeouts++
    $name = "page-timeout-$($script:Timeouts)"
    $lines = @("waited for: $(Get-Escaped $wanted)")
    foreach ($window in $Automation::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $condition)) {
        $controls = Get-Controls $window
        $lines += "window: $(Get-Escaped $window.Current.Name) ($($window.Current.ClassName))"
        foreach ($control in $controls) { $lines += "  $($control.Type): $(Get-Escaped $control.Raw) -> $(Get-Escaped $control.Name)" }
        Save-Page (New-Object PSObject -Property @{ Window = $window; Controls = $controls }) $name
    }
    $lines | ForEach-Object { Write-Host $_ }
    Write-Evidence "$name.txt" $lines
    return $null
}

function Find-Control($Page, [string]$Type, [string]$Text) {
    $wanted = Get-Plainer $Text
    return @($Page.Controls | Where-Object { $_.Type -eq $Type -and $_.Name -eq $wanted }) | Select-Object -First 1
}

# Clicks a button or a check box: BM_CLICK, posted (a click that opens a
# page of its own, Cancel, is handled only when that page closes), with the
# page brought to the front first, as a click by a person would. Through
# UI Automation for a control without a window of its own, on another
# thread for the same reason.
function Invoke-Control($Control) {
    if (-not $Control) { Check $false 'the control to press is on the page'; return }
    if ($Control.Handle -ne [IntPtr]::Zero) {
        # GA_ROOT: the page.
        [void][TsubamePages.Native]::SetForegroundWindow([TsubamePages.Native]::GetAncestor($Control.Handle, 2))
        # BM_CLICK
        [void][TsubamePages.Native]::PostMessage($Control.Handle, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
        return
    }
    $shell = [PowerShell]::Create()
    [void]$shell.AddScript({
            param($element)
            $pattern = $null
            if ($element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
                $pattern.Invoke()
            } elseif ($element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
                $pattern.Toggle()
            }
        }.ToString()).AddArgument($Control.Element)
    $script:Clicks += , @($shell, $shell.BeginInvoke())
}

function Get-Toggle($Control) {
    if ($Control.Handle -ne [IntPtr]::Zero) {
        $state = [IntPtr]::Zero
        # BM_GETCHECK; SMTO_ABORTIFHUNG
        [void][TsubamePages.Native]::SendMessageTimeout($Control.Handle, 0x00F0, [IntPtr]::Zero, [IntPtr]::Zero, 2, 2000, [ref]$state)
        switch ([int]$state) { 0 { return 'Off' } 1 { return 'On' } default { return 'Indeterminate' } }
    }
    $pattern = $Control.Element.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    return "$($pattern.Current.ToggleState)"
}

# Waits up to a few seconds for a control to be enabled (or not).
function Wait-Enabled($Control, [bool]$Enabled) {
    for ($i = 0; $i -lt 40; $i++) {
        $now = $Control.Element.Current.IsEnabled
        if ($Control.Handle -ne [IntPtr]::Zero) { $now = [TsubamePages.Native]::IsWindowEnabled($Control.Handle) }
        if ($now -eq $Enabled) { return $true }
        Start-Sleep -Milliseconds 250
    }
    return $false
}

function Wait-Toggle($Control, [string]$State) {
    for ($i = 0; $i -lt 40; $i++) {
        if ((Get-Toggle $Control) -eq $State) { return $true }
        Start-Sleep -Milliseconds 250
    }
    return $false
}

# The text of the licence: the rich edit control's, through its text
# pattern (or its value).
function Get-LongText($Control) {
    if ($Control.Handle -ne [IntPtr]::Zero) {
        $length = [IntPtr]::Zero
        # WM_GETTEXTLENGTH, then WM_GETTEXT; SMTO_ABORTIFHUNG
        [void][TsubamePages.Native]::SendMessageTimeout($Control.Handle, 0x000E, [IntPtr]::Zero, [IntPtr]::Zero, 2, 2000, [ref]$length)
        $text = New-Object System.Text.StringBuilder ([int]$length + 1)
        $copied = [IntPtr]::Zero
        [void][TsubamePages.Native]::SendMessageTimeoutText($Control.Handle, 0x000D, [IntPtr]([int]$length + 1), $text, 2, 2000, [ref]$copied)
        return $text.ToString()
    }
    $pattern = $null
    if ($Control.Element.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$pattern)) {
        return $pattern.DocumentRange.GetText(-1)
    }
    if ($Control.Element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
        return $pattern.Current.Value
    }
    return ''
}

# A picture of the page, drawn by the window itself (whatever covers it).
function Save-Page($Page, [string]$Name) {
    try {
        $handle = [IntPtr]$Page.Window.Current.NativeWindowHandle
        $bounds = $Page.Window.Current.BoundingRectangle
        $bitmap = New-Object System.Drawing.Bitmap ([int]$bounds.Width), ([int]$bounds.Height)
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        $hdc = $graphics.GetHdc()
        # PW_RENDERFULLCONTENT
        $drawn = [TsubamePages.Native]::PrintWindow($handle, $hdc, 2)
        $graphics.ReleaseHdc($hdc)
        $graphics.Dispose()
        if ($drawn) { $bitmap.Save((Join-Path $Evidence "$Name.png"), [System.Drawing.Imaging.ImageFormat]::Png) }
        $bitmap.Dispose()
        Write-Host "picture of the page: $Name.png ($drawn)"
    } catch {
        Write-Host "no picture of the page $Name ($($_.Exception.Message))"
    }
}

# What a page says, kept with the pictures.
function Write-Page($Page, [string]$Name) {
    $lines = @($Page.Controls | ForEach-Object {
            $state = ''
            if (-not $_.Enabled) { $state = ' (disabled)' }
            if ($_.Type -eq 'CheckBox') { $state += " [$(Get-Toggle $_)]" }
            "$($_.Type)$state`: $($_.Name)"
        })
    Write-Evidence "$Name.txt" $lines
}

function Start-Setup([string]$Name, [string[]]$Arguments) {
    $log = Join-Path $Logs "$Name.log"
    if (Test-Path -LiteralPath $log) { Remove-Item -LiteralPath $log -Force }
    $all = @($Arguments) + @('/l*v', ('"' + $log + '"'))
    Write-Host "msiexec $($Arguments -join ' ') (with its pages)"
    $process = Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\msiexec.exe') -ArgumentList $all -PassThru
    # Read now: Windows PowerShell 5.1 loses the exit code of a process
    # whose handle was never asked for.
    $null = $process.Handle
    return $process
}

# Waits for msiexec to end; its exit code, or 'still running' (then it is
# stopped).
function Wait-Setup($Process, [string]$Name) {
    if ($Process.WaitForExit(120000)) {
        $code = $Process.ExitCode
    } else {
        try { Stop-Process -Id $Process.Id -Force } catch { }
        $code = 'still running'
        Start-Sleep -Seconds 2
    }
    $log = Join-Path $Logs "$Name.log"
    $kept = @("msiexec exit code: $code")
    if (Test-Path -LiteralPath $log) {
        # And which language the pages took (pages.wxs) and which were shown.
        $pattern = 'tsubame setup:|Return value 3|Error \d{4}\.|Product: tsubame|success or error status|TsuJa property|TsuMode property|Dialog created'
        foreach ($line in @(Get-Content -LiteralPath $log)) {
            if ($line -match $pattern) { $kept += (Get-Plain $line) }
        }
    }
    Write-Evidence "$Name.txt" $kept
    return $code
}

# Each heading and text of a page in the language expected, and nothing of
# the other language on it.
function Test-PageSays($Page, [string]$Language, [string[]]$Names, [string]$What) {
    $other = 'en'
    if ($Language -eq 'en') { $other = 'ja' }
    foreach ($name in $Names) {
        $text = $PageTexts[$name].$Language
        $found = @($Page.Controls | Where-Object { $_.Name -eq (Get-Plainer $text) }).Count -gt 0
        Check $found "$What says $name in its language ($Language)"
        $otherText = $PageTexts[$name].$other
        if ($otherText -ne $text) {
            $wrong = @($Page.Controls | Where-Object { $_.Name -eq (Get-Plainer $otherText) }).Count -gt 0
            Check (-not $wrong) "$What does not say $name in the other language ($other)"
        }
    }
}

# tsubame's icon (packaging\windows\icon\tsubame.ico, drawn from the site's
# mark by scripts/make-icon.py), as Windows takes it out of the installed
# files: ExtractIconEx, the shell's function for taking an icon out of a
# file, at the large and small icon sizes, compared pixel for pixel with
# the committed icon file as Windows reads it at the same size (LoadImage).
# Both come from the same images, so they are equal exactly when the file
# holds tsubame's icon.
$IconFile = Join-Path (Split-Path -Parent $PSScriptRoot) 'packaging\windows\icon\tsubame.ico'
function Use-Icons {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class TsubameIcons {
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    static extern uint ExtractIconExW(string file, int index, IntPtr[] large, IntPtr[] small, uint count);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr LoadImageW(IntPtr instance, string name, uint type, int cx, int cy, uint flags);
    [DllImport("user32.dll")]
    static extern bool DestroyIcon(IntPtr icon);
    [DllImport("user32.dll")]
    static extern bool GetIconInfo(IntPtr icon, out IconInfo info);
    [DllImport("user32.dll")]
    static extern IntPtr GetDC(IntPtr window);
    [DllImport("user32.dll")]
    static extern int ReleaseDC(IntPtr window, IntPtr dc);
    [DllImport("gdi32.dll")]
    static extern bool DeleteObject(IntPtr gdiObject);
    [DllImport("gdi32.dll")]
    static extern int GetObjectW(IntPtr gdiObject, int size, out Bitmap bitmap);
    [DllImport("gdi32.dll")]
    static extern int GetDIBits(IntPtr dc, IntPtr bitmap, uint start, uint lines, int[] bits, ref BitmapHeader header, uint usage);
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SHGetFileInfoW(string path, uint attributes, ref FileInfo info, uint size, uint flags);
    [DllImport("msi.dll", CharSet = CharSet.Unicode)]
    static extern uint MsiGetProductInfoW(string product, string property, System.Text.StringBuilder value, ref uint size);

    [StructLayout(LayoutKind.Sequential)]
    struct IconInfo { public bool IsIcon; public int X; public int Y; public IntPtr Mask; public IntPtr Color; }
    [StructLayout(LayoutKind.Sequential)]
    struct Bitmap { public int Type; public int Width; public int Height; public int WidthBytes; public ushort Planes; public ushort BitsPixel; public IntPtr Bits; }
    [StructLayout(LayoutKind.Sequential)]
    struct BitmapHeader { public uint Size; public int Width; public int Height; public ushort Planes; public ushort BitCount; public uint Compression; public uint SizeImage; public int XPelsPerMeter; public int YPelsPerMeter; public uint ClrUsed; public uint ClrImportant; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct FileInfo { public IntPtr Icon; public int IconIndex; public uint Attributes; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string DisplayName; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 80)] public string TypeName; }

    // An icon's colours, 32 bits a pixel, top row first; destroys the icon.
    static int[] Pixels(IntPtr icon, out int size) {
        size = 0;
        if (icon == IntPtr.Zero) return null;
        IconInfo info;
        if (!GetIconInfo(icon, out info)) { DestroyIcon(icon); return null; }
        try {
            if (info.Color == IntPtr.Zero) return null;
            Bitmap bitmap;
            if (GetObjectW(info.Color, Marshal.SizeOf(typeof(Bitmap)), out bitmap) == 0) return null;
            size = bitmap.Width;
            BitmapHeader header = new BitmapHeader();
            header.Size = (uint)Marshal.SizeOf(typeof(BitmapHeader));
            header.Width = bitmap.Width;
            header.Height = -bitmap.Height;
            header.Planes = 1;
            header.BitCount = 32;
            int[] bits = new int[bitmap.Width * bitmap.Height];
            IntPtr dc = GetDC(IntPtr.Zero);
            int lines = GetDIBits(dc, info.Color, 0, (uint)bitmap.Height, bits, ref header, 0);
            ReleaseDC(IntPtr.Zero, dc);
            return lines == bitmap.Height ? bits : null;
        } finally {
            if (info.Color != IntPtr.Zero) DeleteObject(info.Color);
            if (info.Mask != IntPtr.Zero) DeleteObject(info.Mask);
            DestroyIcon(icon);
        }
    }

    // Whether the large and the small icon Windows takes out of the file
    // (index: a position, or minus a resource number) are tsubame's.
    public static bool Same(string file, int index, string reference, out string detail) {
        IntPtr[] large = new IntPtr[1];
        IntPtr[] small = new IntPtr[1];
        ExtractIconExW(file, index, large, small, 1);
        bool same = true;
        detail = "";
        foreach (IntPtr handle in new IntPtr[] { large[0], small[0] }) {
            int size;
            int[] shown = Pixels(handle, out size);
            if (detail != "") detail += ", ";
            if (shown == null) { detail += "no icon"; same = false; continue; }
            int expectedSize;
            // IMAGE_ICON, LR_LOADFROMFILE
            int[] expected = Pixels(LoadImageW(IntPtr.Zero, reference, 1, size, size, 0x10), out expectedSize);
            if (expected == null || expectedSize != size) { detail += size + " px: the icon file cannot be read"; same = false; continue; }
            int differ = 0;
            for (int i = 0; i < shown.Length; i++) if (shown[i] != expected[i]) differ++;
            if (differ == 0) {
                detail += size + " px the same";
            } else {
                detail += size + " px: " + differ + " pixels differ";
                same = false;
            }
        }
        return same;
    }

    // Where the shell takes a file's icon from (for a shortcut, its icon
    // location, or its target's when it has none): the file, and the index.
    public static string IconLocation(string path, out int index) {
        FileInfo info = new FileInfo();
        // SHGFI_ICONLOCATION
        SHGetFileInfoW(path, 0, ref info, (uint)Marshal.SizeOf(typeof(FileInfo)), 0x1000);
        index = info.IconIndex;
        return info.DisplayName;
    }

    // The icon Windows Installer keeps for an installed product
    // (ARPPRODUCTICON), which Settings > Apps shows: its path, or "".
    public static string ProductIcon(string product) {
        uint size = 1024;
        System.Text.StringBuilder value = new System.Text.StringBuilder((int)size);
        return MsiGetProductInfoW(product, "ProductIcon", value, ref size) == 0 ? value.ToString() : "";
    }
}
'@
}

function Test-Icon([string]$What, [string]$File, [int]$Index) {
    $detail = $null
    $same = [TsubameIcons]::Same($File, $Index, $IconFile, [ref]$detail)
    Check $same "$What has tsubame's icon ($detail)"
}

# The input profile's icon (crates/tsubame-tsf/src/register.rs): the DLL's
# own icon group, given as resource number 101 (index -101). The profile's
# key is one for both registry views: whichever DLL registered last, both
# views read its path, and either DLL has the icon.
function Test-ProfileIcon([string]$When) {
    $dlls = @('x64', 'x86' | ForEach-Object { Join-Path $Dir "$_\tsubame_tsf.dll" })
    $profileId = $Tip.Substring($Tip.LastIndexOf('{'))
    foreach ($pair in @(@('Registry64', 'x64'), @('Registry32', 'x86'))) {
        $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey('LocalMachine', $pair[0])
        $file = $null
        $index = $null
        try {
            $languages = $base.OpenSubKey("SOFTWARE\Microsoft\CTF\TIP\$Clsid\LanguageProfile")
            if ($languages) {
                foreach ($language in $languages.GetSubKeyNames()) {
                    $key = $languages.OpenSubKey("$language\$profileId")
                    if (-not $key) { continue }
                    $values = @($key.GetValueNames() | ForEach-Object { "$_ = $($key.GetValue($_))" })
                    Write-Host "  the $($pair[1]) profile (language $language): $($values -join '; ')"
                    $file = $key.GetValue('IconFile')
                    $index = $key.GetValue('IconIndex')
                    $key.Close()
                }
                $languages.Close()
            }
        } finally {
            $base.Close()
        }
        Check ($dlls -contains "$file" -and $index -eq -101) "$When, the $($pair[1]) profile's icon is an installed DLL's icon group ($file, $index)"
        if ($file) { Test-Icon "$When, the $($pair[1]) profile" "$file" ([int]$index) }
    }
}

switch ($Step) {
    'script-uninstall' {
        # The development script runs elevated, as the MSI package's
        # custom actions do, and must keep to the same rule: the running
        # user's own profiles left behind go, through Windows; nothing in
        # another user's profile is touched, and no junction is followed.
        if (-not $Package) { throw '-Step script-uninstall needs -Package' }
        $links = Set-Canary
        New-LeftProfile 'tsubame.inference.1.0'

        # In use meanwhile: the text service, which a program has loaded
        # (Windows lets such a file be renamed), and a file that this
        # script has open and lets nobody rename or delete.
        $dll = Join-Path $Dir 'x64\tsubame_tsf.dll'
        $marker = Join-Path $Logs 'uninstall-holder.txt'
        Remove-Item -LiteralPath $marker -Force -ErrorAction SilentlyContinue
        $holder = Start-Holder (Join-Path $PSHOME 'powershell.exe') $dll $marker
        $answer = Wait-Marker $marker
        Check ((Get-HolderId $answer) -ne 0) "a program has the text service loaded ($answer)"
        $busy = @(Get-ChildItem -LiteralPath (Join-Path $Dir 'docs') -File)[0].FullName
        $open = [IO.File]::Open($busy, 'Open', 'Read', 'Read')
        # And a junction in the directory that leads out of it.
        $beyond = Join-Path $CanaryRoot 'beyond'
        New-Item -ItemType Directory -Force -Path (Join-Path $beyond 'deep') | Out-Null
        [IO.File]::WriteAllText((Join-Path $beyond 'deep\f.txt'), 'canary beyond')
        $junction = Join-Path $Dir 'x64\beyond'
        New-Item -ItemType Junction -Path $junction -Value $beyond | Out-Null

        try {
            $run = Invoke-Uninstall (Join-Path $Dir 'uninstall.ps1')
            Check $run.Ended 'uninstall.ps1 asked nothing while files were in use: it ended by itself'
            Check ($run.Code -eq 0) "uninstall.ps1 succeeded (exit code $($run.Code))"
            Check (-not (Test-LeftProfile 'tsubame.inference.1.0')) "the running user's profile left behind is gone, folder and registration"
            Test-Canary 'after uninstall.ps1' $links
            Check (-not (Test-Junction $junction)) 'the junction in the directory is gone'
            $intact = Join-Path $beyond 'deep\f.txt'
            Check ((Test-Path -LiteralPath $intact) -and ([IO.File]::ReadAllText($intact) -eq 'canary beyond')) `
                'what the junction leads to is intact'

            # What it says stays: each under the line that says how long.
            $restart = [array]::IndexOf($run.Lines, 'Still in use, deleted when Windows restarts:')
            $not = [array]::IndexOf($run.Lines, 'Not deleted, also not when Windows restarts, because a program has it open:')
            Check ($restart -ge 0 -and [array]::IndexOf($run.Lines, "  $dll") -gt $restart -and [array]::IndexOf($run.Lines, "  $dll") -lt $not) `
                'it said that the loaded text service is deleted when Windows restarts'
            Check ($not -ge 0 -and [array]::IndexOf($run.Lines, "  $busy") -gt $not) 'it said that the open file stays'

            # A file still in use is renamed aside before its deletion is
            # scheduled: a deletion scheduled under its own name would delete
            # what the next installation puts there (the MSI's install step
            # below checks that too). So the open file, which cannot be
            # renamed, is not scheduled at all.
            $left = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force -File | ForEach-Object { $_.FullName })
            $pending = @(Get-PendingDeletes)
            Check ($left -contains $busy -and $pending -notcontains $busy) 'the open file is there, and not deleted when Windows next starts'
            Check (@($left | Where-Object { $_ -like "$dll.old-*" }).Count -ge 1) 'the loaded text service is renamed aside'
            $wrong = @($left | Where-Object { $_ -ne $busy -and ($_ -notlike '*.old-*' -or $pending -notcontains $_) })
            Check ($wrong.Count -eq 0) "after uninstall.ps1, every other file left is renamed aside and deleted when Windows next starts ($($left.Count - 1) left; not so: $($wrong -join ', '))"
        } finally {
            $open.Dispose()
            try { $holder | Stop-Process -Force; [void]$holder.WaitForExit(5000) } catch { }
        }

        # Nothing of this script's is in use any more: the package's copy of
        # uninstall.ps1 finishes. Programs of the steps before may still
        # have a text service loaded.
        $run = Invoke-Uninstall (Join-Path $Package 'uninstall.ps1')
        Check ($run.Ended -and $run.Code -eq 0) "run again, uninstall.ps1 succeeded (exit code $($run.Code))"
        $left = @()
        if (Test-Path -LiteralPath $Dir) {
            $left = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force -File | ForEach-Object { $_.FullName })
        }
        $pending = @(Get-PendingDeletes)
        $wrong = @($left | Where-Object { $_ -notlike '*.old-*' -or $pending -notcontains $_ })
        Check ($wrong.Count -eq 0) "run again, it left only what programs still have loaded ($($left.Count) left; not so: $($wrong -join ', '))"
        Remove-Item -LiteralPath (Join-Path $beyond 'deep\f.txt') -Force
    }

    'rollback' {
        Set-WerCanary
        $before = @()
        if (Test-Path -LiteralPath $Dir) {
            $before = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force | ForEach-Object { $_.FullName })
        }
        $code = Invoke-Msiexec 'rollback' @('/i', ('"' + $Msi + '"'))
        # 1603: a fatal error during installation.
        Check ($code -eq 1603) "the installation failed with Windows Installer's error (exit code $code)"
        $log = "$(Get-Content -LiteralPath (Join-Path $Evidence 'rollback.txt') -Raw)"
        Check ($log -match 'Register64') 'what failed was registering the 64-bit text service'
        Check (@(Get-Products).Count -eq 0) 'no product named tsubame is installed'
        Test-Unregistered 'after the failure'
        Check (-not (Get-RunEntry)) 'no sign-in entry'
        Check (-not (Test-Path -LiteralPath $StartMenu)) 'no Start menu folder'
        Check (-not (Test-Path -LiteralPath 'HKLM:\SOFTWARE\tsubame')) 'no machine settings key'
        Check (-not (Test-Enabled)) "not among the user's keyboards"
        Test-NotExcluded 'after the failure'
        Test-UpdateTask 'after the failure' $false
        $after = @()
        if (Test-Path -LiteralPath $Dir) {
            $after = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force | ForEach-Object { $_.FullName })
        }
        $new = @($after | Where-Object { $before -notcontains $_ })
        Check ($new.Count -eq 0) "no file left in the installation directory ($($new.Count) new: $($new -join ', '))"
    }

    'install' {
        Check (@(Get-Products).Count -eq 0) 'nothing named tsubame was installed before'
        # Japanese out of the user's languages first (install.ps1's test
        # added it), to see what enabling tsubame does for a user who has
        # none. The list must keep one language.
        $list = Get-WinUserLanguageList
        $japanese = @($list | Where-Object { $_.LanguageTag -eq 'ja' -or $_.LanguageTag -like 'ja-*' })
        if ($japanese.Count -gt 0 -and $list.Count -gt $japanese.Count) {
            foreach ($language in $japanese) { [void]$list.Remove($language) }
            Set-WinUserLanguageList -LanguageList $list -Force
        }
        $before = @(Get-WinUserLanguageList | ForEach-Object { $_.LanguageTag })
        Write-Host "the user's languages before: $($before -join ', ')"
        $links = Set-Canary
        Set-WerCanary
        New-LeftProfile 'tsubame.inference.10.0'
        # The installation directory cannot be changed: neither its own
        # (private) name nor the usual public one moves it.
        $elsewhere = Join-Path $env:SystemDrive 'tsubame-elsewhere'
        $code = Invoke-Msiexec 'install' @('/i', ('"' + $Msi + '"'), "InstallDir=$elsewhere", "INSTALLFOLDER=$elsewhere")
        Check ($code -eq 0) "installed silently (exit code $code)"
        Check (@(Get-Products).Count -eq 1) 'one product named tsubame is installed'
        Check (-not (Test-Path -LiteralPath $elsewhere)) 'a directory given on the command line was not taken'
        Test-Registered 'installed'
        Check (-not (Test-LeftProfile 'tsubame.inference.10.0')) "the installing user's profile left behind by an engine host is gone"
        Test-Canary 'installed' $links
        $after = @(Get-WinUserLanguageList | ForEach-Object { "$($_.LanguageTag) [$(@($_.InputMethodTips) -join ' ')]" })
        Write-Host "the user's languages after: $($after -join ', ')"
        Write-Evidence 'languages.txt' (@('before: ' + ($before -join ', ')) + @($after | ForEach-Object { "after: $_" }))
        Check (Test-Enabled) "tsubame is among the installing user's keyboards ($Tip)"
        Check ([bool](Get-RunEntry)) 'the engine host starts when a user signs in'
        Test-Excluded 'installed'
        Test-KeptAtRestart 'installed'
        # Silent and without UPDATES: nobody answered.
        Test-UpdateKey 'installed silently without UPDATES' 'none'
        Test-UpdateTask 'installed'
    }

    'upgrade' {
        if (-not $Package) { throw '-Step upgrade needs -Package' }
        # The settings program's checker writes UTF-8.
        [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
        $earlier = @(Get-Products)
        # In the user's own profile: the holders run as ordinary programs,
        # which may not write where this elevated script may.
        $markers = Join-Path $env:LOCALAPPDATA 'tsubame-ci-holders'
        New-Item -ItemType Directory -Force -Path $markers | Out-Null
        $marker64 = Join-Path $markers 'holder64.txt'
        $marker32 = Join-Path $markers 'holder32.txt'
        Remove-Item -LiteralPath $marker64, $marker32 -Force -ErrorAction SilentlyContinue
        $probe = Join-Path $Package 'tools\tsubame-tsf-probe.exe'
        # The settings program's checker, built beside the package
        # (crates/tsubame-settings/src/bin/check.rs).
        $checker = Join-Path (Get-Location).Path 'target\x86_64-pc-windows-msvc\release\tsubame-settings-check.exe'
        $holders = @()
        $holding = @()
        $engine = $null
        $other = $null
        try {
            $links = Set-Canary
            New-LeftProfile 'tsubame.inference.14.0'
            $other = Start-OtherHost
            $running = "tsubame.inference.$($other.Id).0"
            New-LeftProfile $running
            $holders += Start-Holder (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') `
                (Join-Path $Dir 'x64\tsubame_tsf.dll') $marker64 $probe
            $holders += Start-Holder (Join-Path $env:SystemRoot 'SysWOW64\WindowsPowerShell\v1.0\powershell.exe') `
                (Join-Path $Dir 'x86\tsubame_tsf.dll') $marker32 $probe
            $answer64 = Wait-Marker $marker64
            $id64 = Get-HolderId $answer64
            Check ($id64 -ne 0) "a 64-bit ordinary program has the text service loaded ($answer64)"
            $answer32 = Wait-Marker $marker32
            $id32 = Get-HolderId $answer32
            Check ($id32 -ne 0) "a 32-bit ordinary program has the text service loaded ($answer32)"
            $holding = @($id64, $id32 | Where-Object { $_ -ne 0 })
            $engine = Start-Process -FilePath (Join-Path $Dir 'tsubame-host.exe') -PassThru -WindowStyle Hidden `
                -ArgumentList @('serve', '--dict', ('"' + (Join-Path $Dir 'tsubame.dic') + '"'), '--quiet')
            Start-Sleep -Seconds 3
            Check (-not $engine.HasExited) 'the engine host runs from the installation'

            # A user answered no since (as in the settings program): the
            # upgrade, given no UPDATES, keeps that.
            Set-UpdateAnswer 0
            $code = Invoke-Msiexec 'upgrade' @('/i', ('"' + $Msi + '"'))
            # 0, not 3010 (success, restart required): nothing asks for a
            # restart.
            Check ($code -eq 0) "the newer build installed over the earlier one silently, asking for no restart (exit code $code)"
            $now = @(Get-Products)
            $expected = Get-ProductCode $Msi
            Check ($now.Count -eq 1 -and $now[0] -eq $expected) "the earlier product ($($earlier -join ', ')) was replaced by the newer ($($now -join ', '))"
            Check (@($holders | Where-Object { $_.HasExited }).Count -eq 0 -and
                @($holding | Where-Object { -not (Get-Process -Id $_ -ErrorAction SilentlyContinue) }).Count -eq 0) `
                'the programs that had the text service loaded still run'
            $engine.Refresh()
            Check $engine.HasExited 'the engine host of the earlier version was stopped'
            Test-Registered 'upgraded'
            Check (Test-Enabled) "tsubame is still among the user's keyboards"
            Check ([bool](Get-RunEntry)) 'the sign-in entry is there'
            Test-Excluded 'upgraded'
            Test-UpdateKey 'upgraded' 'DWord:0'
            Test-UpdateTask 'upgraded'
            foreach ($kind in 'x64', 'x86') {
                $installed = Join-Path $Dir "$kind\tsubame_tsf.dll"
                Check (Test-Path -LiteralPath $installed) "a new $kind text service is in place"
                # One from the earlier build, which the program above holds;
                # more if programs of the steps before still hold one that
                # install.ps1 installed.
                $aside = @(Get-ChildItem -LiteralPath (Join-Path $Dir $kind) -Filter 'tsubame_tsf.dll.old-*' -Force)
                Check ($aside.Count -ge 1) "the $kind text service that is still loaded was set aside ($($aside.Count) file(s))"
                $pending = @(Get-PendingDeletes)
                foreach ($file in $aside) {
                    Check ($pending -contains $file.FullName) "$($file.Name) is deleted when Windows next starts"
                }
            }
            $others = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force -File |
                Where-Object { $_.Name -like '*.old-*' -and $_.Name -notlike 'tsubame_tsf.dll.old-*' })
            Check ($others.Count -eq 0) "no other file set aside is left ($(($others | ForEach-Object { $_.Name }) -join ', '))"
            Test-KeptAtRestart 'upgraded'

            # What the settings window tells the user: Restart Manager names
            # the two programs for the files set aside, and the Updates page
            # shows their name (the description in their version information,
            # Windows PowerShell's), in the light and the dark look
            # (settings-updates-older*.png).
            $named = Get-OlderApps $checker 'upgraded'
            $both = $id64 -ne 0 -and $id32 -ne 0 -and $named.ContainsKey($id64) -and $named.ContainsKey($id32)
            Check $both "Restart Manager names both programs that have the earlier text service loaded ($id64, $id32 among: $(@($named.Keys) -join ', '))"
            $holderName = if ($both) { $named[$id64] } else { 'Windows PowerShell' }
            $page = @(& $checker --integrity medium --program (Join-Path $Dir 'tsubame-settings.exe') --out $Evidence `
                --updates-page $holderName)
            $code = $LASTEXITCODE
            foreach ($line in $page) { Write-Host "  $line" }
            Write-Evidence 'updates-page.txt' $page
            Check ($code -eq 0) "the settings window's Updates page names them (exit code $code)"
            Convert-Pictures
            # Once they have ended, they are named no more.
            foreach ($id in $holding) { try { Stop-Process -Id $id -Force } catch { } }
            foreach ($holder in $holders) { $holder.WaitForExit(10000) | Out-Null }
            $named = Get-OlderApps $checker 'after-holders-ended'
            Check (@($holding | Where-Object { $named.ContainsKey($_) }).Count -eq 0) `
                "once the programs ended, Restart Manager names neither of them (named: $(@($named.Keys) -join ', '))"

            Check (-not (Test-LeftProfile 'tsubame.inference.14.0')) "the installing user's profile left behind by an engine host is gone"
            $other.Refresh()
            Check (-not $other.HasExited) 'a program named as the engine host that runs from elsewhere was left alone'
            Check (Test-LeftProfile $running) 'the profile of an engine host that runs is still there'
            Test-Canary 'upgraded' $links
        } finally {
            foreach ($id in $holding) { try { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue } catch { } }
            foreach ($holder in $holders) { try { Stop-Process -Id $holder.Id -Force -ErrorAction SilentlyContinue } catch { } }
            Remove-Item -LiteralPath $markers -Recurse -Force -ErrorAction SilentlyContinue
            if ($engine) { try { Stop-Process -Id $engine.Id -Force -ErrorAction SilentlyContinue } catch { } }
            if ($other) { try { Stop-Process -Id $other.Id -Force -ErrorAction SilentlyContinue } catch { } }
        }
    }

    'repair' {
        # As Settings > Apps' "Repair" (the default reinstall mode, omus):
        # a missing file comes back; nothing is cleaned up, not even the
        # installing user's own profile left behind.
        $links = Set-Canary
        New-LeftProfile 'tsubame.inference.6.0'
        $products = @(Get-Products)
        Check ($products.Count -eq 1) "one product to repair ($($products.Count))"
        $missing = Join-Path $Dir 'diagnose.ps1'
        Remove-Item -LiteralPath $missing -Force
        # An exclusion gone too: a repair writes the machine's registry
        # entries again (the m of omus).
        Remove-ItemProperty -LiteralPath "HKLM:\$WerKey" -Name 'tsubame.exe'
        # And the updater's task: a repair registers it again.
        & $Schtasks /Delete /TN $TaskName /F | Out-Null
        Check ($LASTEXITCODE -eq 0 -and -not (Get-UpdateTask)) "the updater's task was deleted before the repair"
        $code = Invoke-Msiexec 'repair' @('/fomus', ('"' + $Msi + '"'))
        Check ($code -eq 0) "repaired silently (exit code $code)"
        Check (Test-Path -LiteralPath $missing) 'the missing file is back'
        $log = "$(Get-Content -LiteralPath (Join-Path $Evidence 'repair.txt') -Raw)"
        Check ($log -notmatch 'tsubame setup: (RemoveLeftovers|RemoveOwnProfiles)') 'no left-overs are cleaned up on a repair'
        Check (Test-LeftProfile 'tsubame.inference.6.0') "the installing user's profile left behind is still there"
        Test-Registered 'repaired'
        Check (Test-Enabled) "tsubame is still among the user's keyboards"
        Check ([bool](Get-RunEntry)) 'the sign-in entry is there'
        Test-Excluded 'repaired'
        Test-UpdateKey 'repaired' 'DWord:0'
        Test-UpdateTask 'repaired'
        Test-KeptAtRestart 'repaired'
        Test-Canary 'repaired' $links
    }

    'installed' {
        # File for file: what the installer installs is the package that was
        # tested above through install.ps1 (and checked for its imports).
        $notInstalled = @('install.ps1', 'uninstall.ps1', 'README.txt',
            'tools\tsubame-tsf-probe.exe', 'tools\x86\tsubame-tsf-probe.exe')
        $expected = @{}
        foreach ($item in @(Get-ChildItem -LiteralPath $Package -Recurse -File -Force)) {
            $relative = $item.FullName.Substring($Package.Length).TrimStart('\')
            if ($notInstalled -contains $relative -or $relative -like 'unsupported\*') { continue }
            $expected[$relative] = Get-Sha256 $item.FullName
        }
        # And the one file the installer adds: the updater's task, for the
        # rollback of an uninstallation (tsubame.wxs).
        $taskFile = Join-Path $Dir 'update-task.xml'
        $taskBytes = [IO.File]::ReadAllBytes($taskFile)
        Check ($taskBytes.Length -gt 2 -and $taskBytes[0] -eq 0xFF -and $taskBytes[1] -eq 0xFE) 'update-task.xml is installed, in UTF-16'
        $expected['update-task.xml'] = Get-Sha256 $taskFile
        $found = @{}
        foreach ($item in @(Get-ChildItem -LiteralPath $Dir -Recurse -File -Force)) {
            $relative = $item.FullName.Substring($Dir.Length).TrimStart('\')
            if ($item.Name -like '*.old-*') { continue }
            $found[$relative] = Get-Sha256 $item.FullName
        }
        $missing = @($expected.Keys | Where-Object { -not $found.ContainsKey($_) })
        $extra = @($found.Keys | Where-Object { -not $expected.ContainsKey($_) })
        $differ = @($expected.Keys | Where-Object { $found.ContainsKey($_) -and $found[$_] -ne $expected[$_] })
        Check ($missing.Count -eq 0) "every file of the package is installed ($($expected.Count); missing: $($missing -join ', '))"
        Check ($extra.Count -eq 0) "nothing else is installed (extra: $($extra -join ', '))"
        Check ($differ.Count -eq 0) "each installed file is the package's (different: $($differ -join ', '))"

        # As the step after install.ps1 checks it: read and execute for
        # AppContainers (inherited from Program Files here), nothing more.
        $sid = New-Object System.Security.Principal.SecurityIdentifier 'S-1-15-2-1'
        foreach ($file in 'x64\tsubame_tsf.dll', 'x86\tsubame_tsf.dll') {
            $acl = [IO.File]::GetAccessControl((Join-Path $Dir $file), [Security.AccessControl.AccessControlSections]::Access)
            $granted = 0
            foreach ($rule in @($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]) |
                    Where-Object { $_.IdentityReference -eq $sid -and $_.AccessControlType -eq 'Allow' })) {
                $granted = $granted -bor [int]$rule.FileSystemRights
            }
            Check ((($granted -band 0x1200a9) -eq 0x1200a9) -and -not ($granted -band 0x000d0156)) `
                ("$file is readable by AppContainers and no more (0x{0:x})" -f $granted)
        }

        $links = @(Get-ChildItem -LiteralPath $StartMenu -Filter '*.lnk' -ErrorAction SilentlyContinue)
        Check ($links.Count -eq 3 -and @($links | Where-Object { $_.Name -match '\?' }).Count -eq 0) `
            "three shortcuts in the Start menu, their names intact ($($links.Count))"
        $settings = Join-Path $Dir 'tsubame-settings.exe'
        # Through the shell's own objects: WScript.Shell cannot open a link
        # whose name is not in the system's code page (Japanese, here).
        $folder = (New-Object -ComObject Shell.Application).Namespace($StartMenu)
        $arguments = @($links | ForEach-Object {
            $link = $folder.ParseName($_.Name).GetLink
            if ($link.Path -ne $settings) { "wrong target: $($link.Path)" } else { $link.Arguments }
        } | Sort-Object)
        Check (($arguments -join ',') -eq ',dictionary,word') "they open the settings, the dictionary tool and word registration ($($arguments -join ','))"

        # tsubame's icon wherever Windows shows one for tsubame: the input
        # profile, every program and DLL, the shortcuts (the package's copy
        # of the icon file, which Windows Installer keeps with the package)
        # and, below, the entry in Settings > Apps.
        Use-Icons
        Test-ProfileIcon 'installed'
        foreach ($file in 'x64\tsubame_tsf.dll', 'x86\tsubame_tsf.dll', 'tsubame-settings.exe', 'tsubame-host.exe',
                'tsubame-infer.exe', 'tsubame-update.exe', 'tools\tsubame.exe') {
            Test-Icon $file (Join-Path $Dir $file) 0
        }
        $number = 0
        foreach ($link in $links) {
            $number++
            $index = 0
            $location = [TsubameIcons]::IconLocation($link.FullName, [ref]$index)
            Write-Host "  shortcut $number of $($links.Count): its icon is $location, $index"
            $copy = $location -and (Split-Path -Leaf $location) -eq 'tsubame.ico' -and (Test-Path -LiteralPath $location) -and
                (Get-Sha256 $location) -eq (Get-Sha256 $IconFile)
            Check $copy "shortcut $number of $($links.Count) takes its icon from the package's copy of tsubame.ico"
            if ($location) { Test-Icon "shortcut $number of $($links.Count)" $location $index }
        }
        $command = '"' + (Join-Path $Dir 'tsubame-host.exe') + '" serve --dict "' + (Join-Path $Dir 'tsubame.dic') + '" --quiet'
        Check ((Get-RunEntry) -eq $command) 'the sign-in entry starts the installed host as install.ps1 has it'

        $products = @(Get-Products)
        if ($products.Count -eq 1) {
            $entry = Get-ItemProperty -LiteralPath (Join-Path $UninstallKey $products[0])
            Write-Host "Settings > Apps: $($entry.DisplayName) $($entry.DisplayVersion), publisher $($entry.Publisher)"
            Check ("$($entry.UninstallString)" -like 'MsiExec.exe /X*') 'uninstalled through Windows Installer'
            # ARPPRODUCTICON: Windows Installer keeps the icon with the
            # package and gives its path as the product's ProductIcon (not
            # DisplayIcon, which it does not write).
            $display = [TsubameIcons]::ProductIcon($products[0])
            Write-Host "  its icon: $display"
            Check ($display -and (Test-Path -LiteralPath $display) -and (Get-Sha256 $display) -eq (Get-Sha256 $IconFile)) `
                'the entry in Settings > Apps shows the package''s copy of tsubame.ico'
            if ($display -and (Test-Path -LiteralPath $display)) { Test-Icon 'the entry in Settings > Apps' $display 0 }
        } else {
            Check $false "one entry in Settings > Apps ($($products.Count))"
        }

        $output = & (Join-Path $Dir 'diagnose.ps1') 2>&1
        $text = @($output | Out-String -Stream | ForEach-Object { Get-Plain $_ })
        Write-Evidence 'diagnose.txt' $text
        Check (-not ($output | Where-Object { $_ -is [Management.Automation.ErrorRecord] })) 'diagnose.ps1 runs without an error'
        foreach ($expected in 'x64\tsubame_tsf.dll: can be loaded', 'x86\tsubame_tsf.dll: can be loaded',
                'tsubame-host.exe: the DLLs it needs are here', 'tsubame-infer.exe: the DLLs it needs are here',
                'none (fetch-model.ps1 downloads one)', 'readable by sandboxed applications: yes',
                '64-bit usable in sandboxed applications (immersive support): declared',
                '32-bit usable in sandboxed applications (immersive support): declared') {
            Check (@($text | Where-Object { $_.Contains($expected) }).Count -gt 0) "diagnose.ps1 says: $expected"
        }
    }

    'pictures' {
        # For a person to look at; the icons themselves are checked in the
        # step 'installed'. Each picture is reported and kept if it could be
        # taken; none fails the step.
        Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
        Add-Type -Namespace TsubamePictures -Name Native -MemberDefinition @'
[DllImport("user32.dll")]
public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
[DllImport("user32.dll")]
public static extern bool SetForegroundWindow(IntPtr hwnd);
[DllImport("user32.dll")]
public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "GetClassNameW")]
public static extern int GetClassName(IntPtr hwnd, System.Text.StringBuilder name, int count);
'@
        $Automation = [System.Windows.Automation.AutomationElement]
        # The screen, or a part of it, as the user sees it.
        function Save-Screen([string]$Name, $Area = $null) {
            try {
                if (-not $Area) { $Area = [System.Windows.Forms.SystemInformation]::VirtualScreen }
                $bitmap = New-Object System.Drawing.Bitmap ([int]$Area.Width), ([int]$Area.Height)
                $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
                $graphics.CopyFromScreen([int]$Area.X, [int]$Area.Y, 0, 0, $bitmap.Size)
                $graphics.Dispose()
                $bitmap.Save((Join-Path $Evidence "$Name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
                $bitmap.Dispose()
                Write-Host "picture: installer\$Name.png ($([int]$Area.Width) x $([int]$Area.Height))"
            } catch {
                Write-Host "no picture $Name ($($_.Exception.Message))"
            }
        }
        function Get-Foreground {
            $window = [TsubamePictures.Native]::GetForegroundWindow()
            $class = New-Object System.Text.StringBuilder 256
            [void][TsubamePictures.Native]::GetClassName($window, $class, 256)
            return $class.ToString()
        }
        # Win+Space, Win held down: the list stays while it is.
        function Send-WinSpace([bool]$Hold) {
            [TsubamePictures.Native]::keybd_event(0x5B, 0, 1, [UIntPtr]::Zero)
            Start-Sleep -Milliseconds 150
            [TsubamePictures.Native]::keybd_event(0x20, 0, 0, [UIntPtr]::Zero)
            [TsubamePictures.Native]::keybd_event(0x20, 0, 2, [UIntPtr]::Zero)
            if (-not $Hold) { Release-Win }
        }
        function Release-Win {
            Start-Sleep -Milliseconds 150
            [TsubamePictures.Native]::keybd_event(0x5B, 0, 3, [UIntPtr]::Zero)
        }

        # The settings program's window: its title bar and its button in
        # the taskbar.
        $settings = Start-Process -FilePath (Join-Path $Dir 'tsubame-settings.exe') -PassThru
        $window = [IntPtr]::Zero
        for ($i = 0; $i -lt 40 -and $window -eq [IntPtr]::Zero; $i++) {
            Start-Sleep -Milliseconds 500
            $settings.Refresh()
            $window = $settings.MainWindowHandle
        }
        if ($window -ne [IntPtr]::Zero) {
            [void][TsubamePictures.Native]::SetForegroundWindow($window)
            Start-Sleep -Seconds 2
            Save-Screen 'icon-settings'
        } else {
            Write-Host 'no picture icon-settings (the settings program showed no window)'
        }

        # The list of input methods, Win+Space, over the settings window;
        # then Win+Space again, back to the input method it was.
        Send-WinSpace $true
        Start-Sleep -Milliseconds 1500
        Write-Host "in front while Win is held: $(Get-Foreground)"
        Save-Screen 'icon-win-space'
        Release-Win
        Start-Sleep -Seconds 1
        Send-WinSpace $false
        Start-Sleep -Seconds 1
        if (-not $settings.HasExited) {
            [void]$settings.CloseMainWindow()
            if (-not $settings.WaitForExit(5000)) { Stop-Process -Id $settings.Id -Force -ErrorAction SilentlyContinue }
        }

        # Settings > Apps > Installed apps, the list searched for tsubame;
        # the picture is of tsubame's entry and what is around it (not the
        # whole window, whose side shows the account).
        Start-Process 'ms-settings:appsfeatures'
        $frame = $null
        $condition = New-Object System.Windows.Automation.PropertyCondition($Automation::ClassNameProperty, 'ApplicationFrameWindow')
        for ($i = 0; $i -lt 40 -and -not $frame; $i++) {
            Start-Sleep -Milliseconds 500
            $frame = @($Automation::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $condition) |
                Where-Object { $_.Current.Name -like '*Settings*' }) | Select-Object -First 1
        }
        if (-not $frame) {
            Write-Host 'no picture icon-apps (Settings did not open)'
            Save-Screen 'icon-apps-screen'
        } else {
            [void][TsubamePictures.Native]::SetForegroundWindow([IntPtr]$frame.Current.NativeWindowHandle)
            Start-Sleep -Seconds 3
            $edit = New-Object System.Windows.Automation.PropertyCondition($Automation::ControlTypeProperty,
                [System.Windows.Automation.ControlType]::Edit)
            $boxes = @($frame.FindAll([System.Windows.Automation.TreeScope]::Descendants, $edit))
            foreach ($box in $boxes) { Write-Host "  a text box: '$($box.Current.Name)' ($($box.Current.AutomationId))" }
            $search = @($boxes | Where-Object { $_.Current.Name -match 'app|list' -and $_.Current.Name -notmatch 'setting' }) |
                Select-Object -First 1
            if (-not $search -and $boxes.Count -gt 1) { $search = $boxes[$boxes.Count - 1] }
            $pattern = $null
            if ($search -and $search.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
                $pattern.SetValue('tsubame')
                Write-Host "searched the list for tsubame in '$($search.Current.Name)'"
            } else {
                Write-Host 'found no search box for the list of apps'
            }
            Start-Sleep -Seconds 4
            $named = New-Object System.Windows.Automation.PropertyCondition($Automation::NameProperty, 'tsubame')
            $item = $null
            for ($i = 0; $i -lt 20 -and -not $item; $i++) {
                $item = $frame.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $named)
                if (-not $item) { Start-Sleep -Milliseconds 500 }
            }
            if ($item) {
                # The entry's row: up to the first ancestor as wide as the list.
                $row = $item
                $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
                $parent = $walker.GetParent($row)
                while ($parent -and $parent.Current.ControlType -ne [System.Windows.Automation.ControlType]::Window -and
                        $row.Current.BoundingRectangle.Width -lt 400) {
                    $row = $parent
                    $parent = $walker.GetParent($row)
                }
                $box = $row.Current.BoundingRectangle
                Write-Host "tsubame's entry: $($row.Current.ControlType.ProgrammaticName) '$($row.Current.Name)'"
                $area = New-Object System.Drawing.Rectangle ([int]$box.X - 24), ([int]$box.Y - 24), ([int]$box.Width + 48), ([int]$box.Height + 48)
                Save-Screen 'icon-apps' $area
            } else {
                Write-Host 'no picture icon-apps (no entry named tsubame in the list)'
                $bounds = $frame.Current.BoundingRectangle
                Save-Screen 'icon-apps-window' (New-Object System.Drawing.Rectangle ([int]$bounds.X), ([int]$bounds.Y), ([int]$bounds.Width), ([int]$bounds.Height))
            }
            Get-Process -Name 'SystemSettings' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        }
    }

    'updater' {
        $exe = Join-Path $Dir 'tsubame-update.exe'
        $updates = Join-Path $Dir 'updates'
        $policy = 'HKLM:\SOFTWARE\Policies\tsubame'
        $rule = 'tsubame-ci-updater-offline'
        $lines = @()
        Test-UpdateTask 'before the updater runs'
        Check (-not (Test-Path -LiteralPath $updates)) 'nothing has made the download directory yet'
        $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey('LocalMachine', 'Registry64')
        $key = $base.OpenSubKey($UpdateKey, $true)
        $firewall = @(Get-NetFirewallProfile | Where-Object { -not $_.Enabled } | ForEach-Object { $_.Name })
        try {
            # Nobody answered: neither a check nor the task touches anything.
            $key.DeleteValue('Automatic', $false)
            $output = @(& $exe check 2>&1 | ForEach-Object { "$_" })
            $code = $LASTEXITCODE
            $lines += 'no answer, check:'
            $lines += $output
            Check ($code -eq 0 -and ($output -join ' ') -match 'nobody has answered') "with no answer, a check fetches nothing (exit code ${code}: $($output -join ' '))"

            # A standard user may start the task ("Check now" in the
            # settings program) and may not delete it.
            $result = Invoke-UpdateTask { Invoke-AsUser $Schtasks @('/Run', '/TN', $TaskName) }
            $lines += "no answer, the task started by a standard user: $result ($script:AsUserOutput)"
            Check ($result -eq 0) "a standard user started the task, which ended at once with no answer (result $result; $script:AsUserOutput)"
            Check (-not (Test-Path -LiteralPath $updates)) 'with no answer, the task made no download directory'
            $code = Invoke-AsUser $Schtasks @('/Delete', '/TN', $TaskName, '/F')
            $lines += "a standard user deleting the task: exit code $code ($script:AsUserOutput)"
            Check ($code -ne 0 -and (Get-UpdateTask)) "a standard user cannot delete the task (exit code $code; $script:AsUserOutput)"

            # Yes, and "Check now": the task as the system account, with the
            # network blocked for the updater (so that it can never install a
            # release here, whatever GitHub offers), makes its directory,
            # keeps its log and state there, and takes the request.
            if ($firewall.Count) { Set-NetFirewallProfile -Name $firewall -Enabled True }
            New-NetFirewallRule -Name $rule -DisplayName $rule -Direction Outbound -Program $exe -Action Block | Out-Null
            $key.SetValue('Automatic', 1, [Microsoft.Win32.RegistryValueKind]::DWord)
            $key.SetValue('CheckNow', 1, [Microsoft.Win32.RegistryValueKind]::DWord)
            $result = Invoke-UpdateTask { & $Schtasks /Run /TN $TaskName | Out-Null; $LASTEXITCODE }
            $state = ''
            $log = ''
            if (Test-Path -LiteralPath (Join-Path $updates 'state.txt')) { $state = Get-Content -LiteralPath (Join-Path $updates 'state.txt') -Raw }
            if (Test-Path -LiteralPath (Join-Path $updates 'update.log')) { $log = Get-Content -LiteralPath (Join-Path $updates 'update.log') -Raw }
            $lines += "offline, the task as the system account: $result"
            $lines += 'state.txt:'
            $lines += $state
            $lines += 'update.log:'
            $lines += $log
            Check ($result -eq 1) "offline, the task ran and failed its check (result $result)"
            Check ($state -match '(?m)^checked \d{4}-\d\d-\d\dT' -and $state -match '(?m)^result the check failed' -and
                $state -notmatch '(?m)^failures [1-9]') "it kept the time and the result, and a failed check is no failed installation: $($state -replace '\s+', ' ')"
            Check ($log -match 'checks for updates' -and $log -match 'the check failed') 'it kept a log'
            Check ($null -eq $key.GetValue('CheckNow')) "it took the request to check now (the value is gone)"
            # The directory and what is in it: the system's and the
            # administrators' alone, but for status.txt, which users read.
            $all = @{ 'S-1-5-18' = 0x1F01FF; 'S-1-5-32-544' = 0x1F01FF }
            $acl = [IO.Directory]::GetAccessControl($updates)
            $wrong = @(Get-WrongRules $acl $all $false)
            $owner = $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value
            Check ($acl.AreAccessRulesProtected -and $wrong.Count -eq 0 -and ($owner -eq 'S-1-5-18' -or $owner -eq 'S-1-5-32-544')) `
                "the download directory is the system's and administrators', nobody else's, nothing inherited ($($acl.GetSecurityDescriptorSddlForm('Owner, Access')))"
            foreach ($name in 'state.txt', 'update.log', 'lock') {
                $path = Join-Path $updates $name
                $wrong = @('missing')
                if (Test-Path -LiteralPath $path) { $wrong = @(Get-WrongRules ([IO.File]::GetAccessControl($path)) $all $true) }
                Check ($wrong.Count -eq 0) "$name is the system's and administrators' alone ($($wrong -join '; '))"
            }
            $statusFile = Join-Path $updates 'status.txt'
            $status = ''
            $wrong = @('missing')
            if (Test-Path -LiteralPath $statusFile) {
                $status = Get-Content -LiteralPath $statusFile -Raw
                $acl = [IO.File]::GetAccessControl($statusFile)
                $wrong = @(Get-WrongRules $acl (@{ 'S-1-5-18' = 0x1F01FF; 'S-1-5-32-544' = 0x1F01FF; 'S-1-5-32-545' = 0x120089 }) $false)
                if (-not $acl.AreAccessRulesProtected) { $wrong += 'inherits' }
            }
            $lines += 'status.txt:'
            $lines += $status
            Check ($wrong.Count -eq 0) "status.txt has its own access list: users read it ($($wrong -join '; '))"
            Check ($status -match '(?m)^checked \d{4}-' -and $status -match '(?m)^outcome check-failed' -and
                $status -match '(?m)^reason (unreachable|timeout)' -and $status -match '(?m)^code \d+' -and
                $status -notmatch '(?m)^(sequence|failures) ') "status.txt says what the settings show, and nothing the updater decides by: $($status -replace '\s+', ' ')"
            # By full path, as the settings program opens it; users may
            # not list the directory.
            $code = Read-AsUser $statusFile
            $lines += "a standard user reading status.txt: exit code $code; $script:AsUserOutput"
            Check ($code -eq 0) "a standard user can read status.txt (exit code $code; $script:AsUserOutput)"
            # What the run was doing, for the same window: users read it,
            # nobody else writes it, and it ends with the run.
            $progressFile = Join-Path $updates 'progress.txt'
            $progress = ''
            $wrong = @('missing')
            if (Test-Path -LiteralPath $progressFile) {
                $progress = Get-Content -LiteralPath $progressFile -Raw
                $acl = [IO.File]::GetAccessControl($progressFile)
                $wrong = @(Get-WrongRules $acl (@{ 'S-1-5-18' = 0x1F01FF; 'S-1-5-32-544' = 0x1F01FF; 'S-1-5-32-545' = 0x120089 }) $false)
                if (-not $acl.AreAccessRulesProtected) { $wrong += 'inherits' }
            }
            $lines += 'progress.txt:'
            $lines += $progress.TrimEnd()
            Check ($wrong.Count -eq 0) "progress.txt has its own access list: users read it ($($wrong -join '; '))"
            Check ($progress -match '(?m)^started \d{4}-\d\d-\d\dT[\d:]{8}Z$' -and $progress -match '(?m)^phase ended$') `
                "progress.txt says that the run ended: $($progress -replace '\s+', ' ')"
            $code = Read-AsUser $progressFile
            $lines += "a standard user reading progress.txt: exit code $code; $script:AsUserOutput"
            Check ($code -eq 0) "a standard user can read progress.txt (exit code $code; $script:AsUserOutput)"
            $code = Read-AsUser (Join-Path $updates 'state.txt')
            $lines += "a standard user reading state.txt: exit code $code; $script:AsUserOutput"
            Check ($code -ne 0 -and $script:AsUserOutput -match 'denied') "a standard user cannot read state.txt (exit code $code; $script:AsUserOutput)"
            Remove-NetFirewallRule -Name $rule
            if ($firewall.Count) { Set-NetFirewallProfile -Name $firewall -Enabled False; $firewall = @() }

            # An administrator's check, on the network: what GitHub's latest
            # release offers, verified; nothing is downloaded or installed.
            $output = @(& $exe check 2>&1 | ForEach-Object { "$_" })
            $code = $LASTEXITCODE
            $lines += 'yes, check on the network:'
            $lines += $output
            $said = $output -join ' '
            Check ($code -eq 0 -and $said -match 'no release offers updates yet|is not signed|up to date|is available') `
                "a check asks GitHub and says what it found (exit code ${code}: $said)"

            # An organisation's policy of no comes first.
            New-Item -Path $policy -Force | Out-Null
            New-ItemProperty -Path $policy -Name 'Updates' -PropertyType DWord -Value 0 -Force | Out-Null
            $output = @(& $exe check 2>&1 | ForEach-Object { "$_" })
            $code = $LASTEXITCODE
            $lines += 'policy no, check:'
            $lines += $output
            Check ($code -eq 0 -and ($output -join ' ') -match "organisation's policy") "a policy of no stops it (exit code ${code}: $($output -join ' '))"
        } finally {
            Remove-NetFirewallRule -Name $rule -ErrorAction SilentlyContinue
            if ($firewall.Count) { Set-NetFirewallProfile -Name $firewall -Enabled False }
            Remove-Item -LiteralPath $policy -Recurse -Force -ErrorAction SilentlyContinue
            $key.SetValue('Automatic', 0, [Microsoft.Win32.RegistryValueKind]::DWord)
            $key.DeleteValue('CheckNow', $false)
            $key.Close()
            $base.Close()
            Remove-LocalUser -Name 'tsubame-ci-user' -ErrorAction SilentlyContinue
        }
        Write-Evidence 'updater.txt' @($lines | ForEach-Object { Get-Plain "$_" })
    }

    'update-page' {
        # The checker shows what is to be seen and says which files the
        # page is to find; only an administrator can write them, so this
        # shell, which is one, puts them there as the updater makes them
        # (crates/tsubame-update/src/win/files.rs), in a job of its own. The
        # checker runs as an ordinary program (medium integrity).
        $checker = Join-Path (Get-Location).Path 'target\x86_64-pc-windows-msvc\release\tsubame-settings-check.exe'
        $updates = Join-Path $Dir 'updates'
        $asked = Join-Path $Evidence 'update-states'
        $rule = 'tsubame-ci-update-page-offline'
        $server = $null
        $firewall = @(Get-NetFirewallProfile | Where-Object { -not $_.Enabled } | ForEach-Object { $_.Name })
        New-Item -ItemType Directory -Force -Path $asked, $updates | Out-Null
        try {
            # As in the updater's step: it never reaches GitHub from here.
            if ($firewall.Count) { Set-NetFirewallProfile -Name $firewall -Enabled True }
            New-NetFirewallRule -Name $rule -DisplayName $rule -Direction Outbound -Program (Join-Path $Dir 'tsubame-update.exe') `
                -Action Block | Out-Null
            Set-UpdateAnswer 1
            $server = Start-Job -ArgumentList $updates, $asked -ScriptBlock {
                param([string]$Updates, [string]$Asked)
                $security = New-Object Security.AccessControl.FileSecurity
                $security.SetSecurityDescriptorSddlForm('D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;BU)')
                $request = Join-Path $Asked 'request.txt'
                $held = $null
                $done = ''
                while ($true) {
                    Start-Sleep -Milliseconds 100
                    try { $text = [IO.File]::ReadAllText($request) } catch { continue }
                    if ($text -eq $done) { continue }
                    # held or closed, the lines of status.txt, those of
                    # progress.txt.
                    $parts = @($text -split "`n")
                    if ($held) { $held.Dispose(); $held = $null }
                    try {
                        $files = @(@('status.txt', $parts[1]), @('progress.txt', $parts[2]))
                        foreach ($file in $files) {
                            $path = Join-Path $Updates $file[0]
                            [IO.File]::Delete($path)
                            if (-not $file[1]) { continue }
                            $bytes = [Text.Encoding]::ASCII.GetBytes(($file[1] -replace ';', "`n") + "`n")
                            $stream = New-Object IO.FileStream($path, [IO.FileMode]::CreateNew,
                                [Security.AccessControl.FileSystemRights]::Write, [IO.FileShare]::Read, 4096,
                                [IO.FileOptions]::None, $security)
                            $stream.Write($bytes, 0, $bytes.Length)
                            $stream.Flush($true)
                            if ($file[0] -eq 'progress.txt' -and $parts[0] -eq 'held') { $held = $stream } else { $stream.Dispose() }
                        }
                        $done = $text
                        "put in place: $($text -replace "`n", ' | ')"
                    } catch {
                        # The window had one of them open for a moment.
                        "again: $($_.Exception.Message)"
                    }
                }
            }
            $page = @(& $checker --integrity medium --program (Join-Path $Dir 'tsubame-settings.exe') --out $Evidence `
                --scale 200 --update-states $asked)
            $code = $LASTEXITCODE
            foreach ($line in $page) { Write-Host "  $line" }
            Check ($code -eq 0) "the settings window's Updates page shows what the updater does (exit code $code)"
            Write-Evidence 'update-page.txt' $page
            Convert-Pictures
        } finally {
            if ($server) {
                Stop-Job $server
                Write-Evidence 'update-page-files.txt' @(Receive-Job $server -ErrorAction SilentlyContinue | ForEach-Object { "$_" })
                Remove-Job $server -Force
            }
            Remove-NetFirewallRule -Name $rule -ErrorAction SilentlyContinue
            if ($firewall.Count) { Set-NetFirewallProfile -Name $firewall -Enabled False }
            Set-UpdateAnswer 0
            Remove-Item -LiteralPath $asked -Recurse -Force -ErrorAction SilentlyContinue
        }
    }

    'type' {
        # The installer installs no probe (a test tool that runs elevated
        # has no place on a daily-use machine). The staged package's tools
        # are copied where Program Files' access list lets AppContainers
        # read and run them, as the installed ones could, and removed
        # afterwards; the probe finds the command-line tool next to it.
        Check (-not (Test-Path -LiteralPath (Join-Path $Dir 'tools\tsubame-tsf-probe.exe'))) 'the installer installed no 64-bit probe'
        Check (-not (Test-Path -LiteralPath (Join-Path $Dir 'tools\x86'))) 'the installer installed no 32-bit probe'
        $tools = Join-Path $env:ProgramFiles 'tsubame-ci-probe'
        if (Test-Path -LiteralPath $tools) { Remove-Item -LiteralPath $tools -Recurse -Force }
        Copy-Item -LiteralPath (Join-Path $Package 'tools') -Destination $tools -Recurse
        $hostExe = Join-Path $Dir 'tsubame-host.exe'
        $runs = @(
            @('medium', (Join-Path $tools 'tsubame-tsf-probe.exe'), @('run', '--integrity', 'medium', '--host', $hostExe)),
            @('appcontainer', (Join-Path $tools 'tsubame-tsf-probe.exe'),
                @('sandboxed', '--as', 'appcontainer', '--integrity', 'medium', '--host', $hostExe)),
            @('low', (Join-Path $tools 'tsubame-tsf-probe.exe'), @('sandboxed', '--as', 'low', '--integrity', 'medium', '--host', $hostExe)),
            @('x86-low', (Join-Path $tools 'x86\tsubame-tsf-probe.exe'),
                @('sandboxed', '--as', 'low', '--integrity', 'medium', '--host', $hostExe))
        )
        try {
            foreach ($run in $runs) {
                $name, $probe, $arguments = $run
                Write-Host "== probe: $name"
                $log = New-Object IO.StreamWriter -ArgumentList (Join-Path $Evidence "probe-$name.txt") -Property @{ AutoFlush = $true; NewLine = "`n" }
                & $probe @arguments | ForEach-Object { $log.WriteLine($_); $_ }
                $code = $LASTEXITCODE
                $log.Close()
                Check ($code -eq 0) "the probe typed through what the installer installed: $name (exit code $code)"
            }
        } finally {
            Remove-Item -LiteralPath $tools -Recurse -Force -ErrorAction SilentlyContinue
        }
    }

    'self-update' {
        # An update that replaces the running updater, without the network:
        # the earlier build installed, then the newer one installed by the
        # installed updater, run by its own scheduled task as the system
        # account (install-file: what an update does once its download has
        # checked out). So the upgrade sets the running updater aside and
        # registers the task again (/F) while that task runs, and msiexec
        # reads the installer while the updater holds it open for reading
        # only.
        foreach ($product in @(Get-Products)) { [void](Invoke-Msiexec 'self-update-before' @('/x', $product)) }
        Check (@(Get-Products).Count -eq 0) 'nothing named tsubame is installed before the update is tried'
        $earlierCode = Get-ProductCode $Earlier
        $newerCode = Get-ProductCode $Msi
        Check ($earlierCode -ne $newerCode) "the two builds are two products ($earlierCode, $newerCode)"
        $code = Invoke-Msiexec 'self-update-earlier' @('/i', ('"' + $Earlier + '"'), 'UPDATES=0')
        Check ($code -eq 0) "the earlier build is installed (exit code $code)"
        Check (-not (Test-Path -LiteralPath (Join-Path $Dir 'updates'))) 'no download directory yet'
        $exe = Join-Path $Dir 'tsubame-update.exe'
        $updates = Join-Path $Dir 'updates'
        $folder = Join-Path $env:SystemDrive 'tsubame-ci-self-update'
        $lines = @()
        try {
            New-Item -ItemType Directory -Force -Path $folder | Out-Null
            $source = Join-Path $folder 'tsubame.msi'
            Copy-Item -LiteralPath $Msi -Destination $source -Force
            Check (Set-UpdateTaskFile $source) 'the task is set to install the newer build from a file, for one run'
            $logFile = Join-Path $updates 'update.log'
            if (Test-Path -LiteralPath $logFile) { Remove-Item -LiteralPath $logFile -Force }

            & $Schtasks /Run /TN $TaskName | Out-Null
            Check ($LASTEXITCODE -eq 0) 'the task was started'
            # While msiexec runs (its log is there; the download directory
            # was made by this run): the installer is in the download
            # directory and cannot be opened for writing, even by an
            # administrator.
            $installLog = Join-Path $updates 'install.log'
            $deadline = (Get-Date).AddMinutes(1)
            $seen = $false
            $blocked = $null
            $phase = ''
            while ((Get-Date) -lt $deadline -and $null -eq $blocked) {
                $held = @(Get-ChildItem -LiteralPath $updates -Filter '*.msi' -File -ErrorAction SilentlyContinue)
                if ($held.Count -eq 1 -and (Test-Path -LiteralPath $installLog)) {
                    $seen = $true
                    # What the settings window is told meanwhile.
                    if (-not $phase) { $phase = Get-UpdatePhase }
                    try {
                        $stream = [IO.File]::Open($held[0].FullName, 'Open', 'ReadWrite', 'ReadWrite')
                        $stream.Dispose()
                        $blocked = $false
                    } catch [IO.IOException] {
                        $blocked = $true
                    } catch {
                        $blocked = $null
                    }
                }
                Start-Sleep -Milliseconds 200
            }
            Check $seen 'the updater copied the installer into its download directory'
            Check ($blocked -eq $true) "while it was held, the installer could not be opened for writing ($blocked)"
            Check (Wait-UpdaterEnd) 'the updater ended within eight minutes'
            Check ($phase -eq 'installing (held)') "while it installed, progress.txt said so and was held open ($phase)"
            $phase = Get-UpdatePhase
            Check ($phase -eq 'ended') "then it says that the run ended, and nobody holds it ($phase)"
            $status = Get-Content -LiteralPath (Join-Path $updates 'status.txt') -Raw -ErrorAction SilentlyContinue
            Check ("$status" -match '(?m)^outcome updated') "status.txt says what it came to: $("$status" -replace '\s+', ' ')"

            $log = ''
            if (Test-Path -LiteralPath $logFile) { $log = Get-Content -LiteralPath $logFile -Raw }
            $lines += 'update.log:'
            $lines += $log
            Check ($log -match 'installs .*tsubame\.msi from a file' -and $log -match 'installed \(msiexec (0|3010)\)') "the updater installed it: $($log -replace '\s+', ' ')"
            $products = @(Get-Products)
            Check ($products.Count -eq 1 -and $products[0] -eq $newerCode) "the newer build replaced the earlier ($($products -join ', '))"
            $install = ''
            if (Test-Path -LiteralPath $installLog) {
                $install = @(Get-Content -LiteralPath $installLog | Where-Object { $_ -match 'tsubame setup:|schtasks|Return value 3|success or error status' }) -join "`n"
            }
            $lines += 'install.log (in part):'
            $lines += $install
            Check ($install -match 'renamed .*tsubame-update\.exe -> .*tsubame-update\.exe\.old-') 'the upgrade set the running updater aside'
            Check (Test-Path -LiteralPath $exe) 'the new updater is in its place'
            $aside = @(Get-ChildItem -LiteralPath $Dir -Filter 'tsubame-update.exe.old-*' -File -ErrorAction SilentlyContinue)
            $pending = @(Get-PendingDeletes)
            Check (@($aside | Where-Object { $pending -notcontains $_.FullName }).Count -eq 0) `
                "what is left of the set-aside updater is deleted when Windows next starts ($(@($aside | ForEach-Object { $_.Name }) -join ', '))"
            Test-UpdateTask 'after the update'
            Check (@(Get-ChildItem -LiteralPath $updates -File -ErrorAction SilentlyContinue |
                    Where-Object { $_.Name -like '*.msi' -or $_.Name -like '*.part' }).Count -eq 0) 'no installer is left in the download directory'
        } finally {
            Remove-Item -LiteralPath $folder -Recurse -Force -ErrorAction SilentlyContinue
            Write-Evidence 'self-update.txt' @($lines | ForEach-Object { Get-Plain "$_" })
            foreach ($product in @(Get-Products)) { [void](Invoke-Msiexec 'self-update-remove' @('/x', $product)) }
        }
        Check (@(Get-Products).Count -eq 0) 'removed again'
    }

    'stay-open' {
        # The checker, an ordinary program (medium integrity), has the
        # windows open and asks for what only an administrator can do: this
        # shell, which is one, does it (check/across.rs).
        foreach ($product in @(Get-Products)) { [void](Invoke-Msiexec 'stay-open-before' @('/x', $product)) }
        $earlierCode = Get-ProductCode $Earlier
        $newerCode = Get-ProductCode $Msi
        $code = Invoke-Msiexec 'stay-open-earlier' @('/i', ('"' + $Earlier + '"'), 'UPDATES=0')
        Check ($code -eq 0) "the earlier build is installed (exit code $code)"
        $checker = Join-Path (Get-Location).Path 'target\x86_64-pc-windows-msvc\release\tsubame-settings-check.exe'
        $settings = Join-Path $Dir 'tsubame-settings.exe'
        $updates = Join-Path $Dir 'updates'
        $folder = Join-Path $env:SystemDrive 'tsubame-ci-stay-open'
        $asked = Join-Path $Evidence 'stay-open'
        $output = Join-Path $Logs 'stay-open.txt'
        # The packages hold the same settings program; the installed one
        # becomes the build that says it is an older version.
        $newHash = Get-Sha256 $settings
        Copy-Item -LiteralPath $OlderSettings -Destination $settings -Force
        $oldHash = Get-Sha256 $settings
        Check ($newHash -ne $oldHash) 'the installed settings program is of an older version'
        $left = @()
        $process = $null
        $doomed = $null
        $dumps = Join-Path $folder 'dumps'
        $reporting = $null
        # What the steps before left, which programs of the runner still hold.
        $older = @(Get-ChildItem -LiteralPath $Dir -Recurse -File -Force | Where-Object { $_.Name -like '*.old-*' } | ForEach-Object { $_.FullName })
        try {
            New-Item -ItemType Directory -Force -Path $folder, $asked | Out-Null
            Copy-Item -LiteralPath $Broken -Destination (Join-Path $folder 'broken.msi') -Force
            Copy-Item -LiteralPath $Msi -Destination (Join-Path $folder 'good.msi') -Force
            # Updates on, so that the page says what one came to; the task
            # has the package here to install before, never a release.
            Check (Set-UpdateTaskFile (Join-Path $folder 'broken.msi')) 'the task is set to install a package from here'
            Set-UpdateAnswer 1
            # For the crash reports, below: one that is to be set aside.
            $reporting = Enable-CrashReports $dumps
            $doomed = Start-Process -FilePath $settings -ArgumentList 'word' -PassThru
            [void]$doomed.Handle
            $process = Start-Process -FilePath $checker -PassThru -NoNewWindow -RedirectStandardOutput $output -ArgumentList @(
                '--integrity', 'medium', '--program', ('"' + $settings + '"'), '--out', ('"' + $Evidence + '"'),
                '--across-update', ('"' + $asked + '"'))
            # Kept, so that the exit code is known at the end.
            [void]$process.Handle
            $request = Join-Path $asked 'request.txt'
            $answered = @()
            $deadline = (Get-Date).AddMinutes(15)
            while (-not $process.HasExited -and (Get-Date) -lt $deadline) {
                Start-Sleep -Milliseconds 200
                try { $what = [IO.File]::ReadAllText($request).Trim() } catch { continue }
                if ($answered -contains $what) { continue }
                Write-Host "== asked for: $what"
                if ($what -eq 'uninstall') {
                    $code = Invoke-Msiexec 'stay-open-remove' @('/x', $newerCode)
                    Check ($code -eq 0) "uninstalled with the windows open (exit code $code)"
                    $log = Get-Content -LiteralPath (Join-Path $Evidence 'stay-open-remove.txt') -Raw
                    Check ($log -match 'tsubame-settings\.exe \(pid \d+, [^)]*\): stopped') 'uninstalling stopped the settings program'
                } elseif ($what -eq 'broken' -or $what -eq 'good') {
                    Check (Set-UpdateTaskFile (Join-Path $folder "$what.msi")) "the task is set to install the $what package"
                    & $Schtasks /Run /TN $TaskName | Out-Null
                    Check ($LASTEXITCODE -eq 0) 'the task was started'
                    # The updater itself is there a moment later.
                    Start-Sleep -Seconds 3
                    Check (Wait-UpdaterEnd) 'the updater ended within eight minutes'
                    $status = "$(Get-Content -LiteralPath (Join-Path $updates 'status.txt') -Raw -ErrorAction SilentlyContinue)"
                    $install = @(Get-Content -LiteralPath (Join-Path $updates 'install.log') -ErrorAction SilentlyContinue |
                        Where-Object { $_ -match 'tsubame setup:|Return value 3|success or error status' } | ForEach-Object { Get-Plain "$_" })
                    Write-Evidence "stay-open-$what.txt" $install
                    Check (@($install | Where-Object { $_ -match 'tsubame-settings\.exe \(pid \d+\) stays open' }).Count -gt 0) `
                        "the $what package left the settings program running"
                    Check (@($install | Where-Object { $_ -match 'tsubame-settings\.exe[^:]*: stopped' }).Count -eq 0) 'and stopped none'
                    $products = @(Get-Products)
                    $hash = Get-Sha256 $settings
                    $aside = @(Get-ChildItem -LiteralPath $Dir -Recurse -File -Force |
                        Where-Object { $_.Name -like '*.old-*' -and $older -notcontains $_.FullName })
                    $pending = @(Get-PendingDeletes)
                    $left += "after the $what package:"
                    $left += @($aside | ForEach-Object {
                            "  $($_.FullName.Substring($Dir.Length + 1)) ($($_.Length) bytes), deleted when Windows next starts: $($pending -contains $_.FullName)"
                        })
                    if ($what -eq 'broken') {
                        Check ($status -match '(?m)^outcome install-failed') "the update failed, as it should: $($status -replace '\s+', ' ')"
                        Check ($products.Count -eq 1 -and $products[0] -eq $earlierCode) "the earlier build is installed again ($($products -join ', '))"
                        Check ($hash -eq $oldHash) 'the settings program of the older version is back in its place'
                        Check ($aside.Count -eq 0) "nothing that was set aside is left ($(@($aside | ForEach-Object { $_.Name }) -join ', '))"
                    } else {
                        Check ($status -match '(?m)^outcome updated') "the update went through: $($status -replace '\s+', ' ')"
                        Check ($products.Count -eq 1 -and $products[0] -eq $newerCode) "the newer build replaced the earlier ($($products -join ', '))"
                        Check ($hash -eq $newHash) 'the settings program in its place is the new one, with the windows still open'
                        Check (@($aside | Where-Object { $_.Name -like 'tsubame-settings.exe.old-*' }).Count -eq 1) 'the one that runs was set aside'
                        # Windows Error Reporting leaves the settings program
                        # out by its file's name, which the one set aside
                        # does not have any more. A copy with another name
                        # and a program of Windows' show that it records
                        # crashes here at all; the new settings program, in
                        # its place, shows which records it leaves out.
                        $copy = Join-Path $folder 'reported.exe'
                        Copy-Item -LiteralPath $OlderSettings -Destination $copy -Force
                        $other = Join-Path $folder 'reported-too.exe'
                        Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\cmd.exe') -Destination $other -Force
                        $programs = [ordered]@{
                            'a copy with another name' = Start-Process -FilePath $copy -ArgumentList 'word' -PassThru
                            'a program of Windows' = Start-Process -FilePath $other -ArgumentList '/k' -PassThru
                            'the settings program in its place' = Start-Process -FilePath $settings -ArgumentList 'word' -PassThru
                            'the settings program set aside' = $doomed
                        }
                        foreach ($one in $programs.Values) { [void]$one.Handle }
                        Start-Sleep -Seconds 3
                        $found = @(Get-CrashReports $programs 'reported' $dumps)
                        # (A report's name may have only the start of a long one.)
                        $reports = @($found | Where-Object { Test-Reported $_ 'reported' }).Count
                        $named = @($found | Where-Object { Test-Reported $_ 'tsubame-se' }).Count
                        $dumped = @{}
                        foreach ($what in $programs.Keys) {
                            $dumped[$what] = @($found | Where-Object { $_ -like "dump *.$($programs[$what].Id).dmp" }).Count
                            Write-Host "  ${what}: $($dumped[$what]) dump(s)"
                        }
                        $byDump = $dumped['a copy with another name'] -gt 0 -and $dumped['the settings program in its place'] -eq 0
                        Check ($reports -gt 0 -or $byDump) "this can tell what is left out: $reports report(s) of the programs that are not; dumps tell it: $byDump"
                        Check ($named -eq 0) "no crash of a settings program is reported ($named)"
                        Check (-not $byDump -or $dumped['the settings program set aside'] -eq 0) 'the settings program set aside is left out as the one in its place is'
                        Check (@($aside | Where-Object { $_.Name -like 'tsubame-host.exe.old-*' }).Count -eq 0) 'nothing is left of the engine host before'
                        Check (@($aside | Where-Object { $pending -notcontains $_.FullName }).Count -eq 0) 'what is left is deleted when Windows next starts'
                        Test-KeptAtRestart 'after the update'
                    }
                } else {
                    Check $false "nobody knows what this is: $what"
                }
                $answered += $what
                [IO.File]::WriteAllText((Join-Path $asked "$what.done"), 'done')
            }
            Check $process.HasExited 'the checker ended within fifteen minutes'
            Check (($answered -join ' ') -eq 'broken good uninstall') "it asked for: $($answered -join ' ')"
            if ($process.HasExited) { Check ($process.ExitCode -eq 0) "the windows stay open while tsubame is updated (exit code $($process.ExitCode))" }
            Check (@(Get-Products).Count -eq 0) 'nothing named tsubame is installed'
            Check (@(Get-Process -Name 'tsubame-settings', 'tsubame-settings.exe*' -ErrorAction SilentlyContinue).Count -eq 0) 'no settings program runs'
            $rest = @(Get-ChildItem -LiteralPath $Dir -Recurse -File -Force -ErrorAction SilentlyContinue)
            $pending = @(Get-PendingDeletes)
            $left += 'after uninstalling:'
            $left += @($rest | ForEach-Object {
                    "  $($_.FullName.Substring($Dir.Length + 1)), deleted when Windows next starts: $($pending -contains $_.FullName)"
                })
            Check (@($rest | Where-Object { $pending -notcontains $_.FullName }).Count -eq 0) 'no file stays after Windows next starts'
        } finally {
            if ($reporting) { Disable-CrashReports $reporting }
            foreach ($one in $process, $doomed) {
                if ($one -and -not $one.HasExited) { Stop-Process -Id $one.Id -Force -ErrorAction SilentlyContinue }
            }
            $said = @(Get-Content -LiteralPath $output -Encoding UTF8 -ErrorAction SilentlyContinue)
            foreach ($line in $said) { Write-Host "  $line" }
            Write-Evidence 'stay-open.txt' $said
            foreach ($line in $left) { Write-Host $line }
            Write-Evidence 'stay-open-left.txt' $left
            Convert-Pictures
            Remove-Item -LiteralPath $folder, $asked -Recurse -Force -ErrorAction SilentlyContinue
            foreach ($product in @(Get-Products)) { [void](Invoke-Msiexec 'stay-open-remove' @('/x', $product)) }
        }
    }

    'uninstall' {
        # As the uninstall step of install.ps1's installation: a profile of
        # the inference process that a killed host left behind must go too,
        # with those the steps before left (the repair's, the one of the
        # host that ran then).
        $links = Set-Canary
        New-LeftProfile 'tsubame.inference.2.0'

        $products = @(Get-Products)
        Check ($products.Count -eq 1) "one product to uninstall ($($products.Count))"
        foreach ($product in $products) {
            $code = Invoke-Msiexec 'uninstall' @('/x', $product)
            Check ($code -eq 0) "uninstalled silently (exit code $code)"
        }
        Check (@(Get-Products).Count -eq 0) 'nothing named tsubame is in Settings > Apps'
        Check (-not (Test-LeftProfile 'tsubame.inference.2.0')) 'the profile left behind is gone'
        $registered = @(Get-ChildItem -LiteralPath $Mappings -ErrorAction SilentlyContinue |
            Where-Object { "$($_.GetValue('Moniker'))" -like 'tsubame.inference.*' })
        Check ($registered.Count -eq 0) "no profile of the inference process is registered for the user ($($registered.Count))"
        Test-Unregistered 'uninstalled'
        Check (-not (Test-Enabled)) "tsubame is no longer among the user's keyboards"
        Check (-not (Get-RunEntry)) 'the sign-in entry is gone'
        Check (-not (Get-Process -Name 'tsubame-host', 'tsubame-infer', 'tsubame-settings' -ErrorAction SilentlyContinue)) `
            'no program of tsubame runs'
        Check (-not (Get-NetFirewallRule -Name 'tsubame-infer-out', 'tsubame-infer-in' -ErrorAction SilentlyContinue)) `
            'no firewall rule of an earlier version'
        Check (-not (Test-Path -LiteralPath $StartMenu)) 'the Start menu folder is gone'
        Check (-not (Test-Path -LiteralPath 'HKLM:\SOFTWARE\tsubame')) "the machine's settings key is gone"
        Test-NotExcluded 'uninstalled'
        Test-UpdateTask 'uninstalled' $false
        # The other program's exclusion goes as it came, through Windows.
        $hr = [TsubameInstaller.Native]::WerRemoveExcludedApplication($WerCanary, $true)
        Check ($hr -eq 0 -and -not (Get-Exclusions).ContainsKey($WerCanary)) ('the other program''s exclusion is removed by WerRemoveExcludedApplication (0x{0:x8})' -f $hr)
        $left = @()
        if (Test-Path -LiteralPath $Dir) {
            $left = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force -File | ForEach-Object { $_.FullName })
        }
        $pending = @(Get-PendingDeletes)
        $kept = @($left | Where-Object { $pending -notcontains $_ })
        Check ($kept.Count -eq 0) "no file is left in the installation directory but for deletion when Windows next starts ($($left.Count) left, $($kept.Count) not to be deleted)"
        Check (-not (Test-Path -LiteralPath $Dir) -or $left.Count -gt 0) 'the installation directory is gone unless files in use are'
        Test-Canary 'uninstalled' $links
    }

    'pages' {
        Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
        Add-Type -Namespace TsubamePages -Name Native -MemberDefinition @'
[DllImport("user32.dll")]
public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
[DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "GetClassNameW")]
public static extern int GetClassName(IntPtr hwnd, System.Text.StringBuilder name, int count);
[DllImport("user32.dll", EntryPoint = "GetWindowLongW")]
public static extern int GetWindowLong(IntPtr hwnd, int index);
[DllImport("user32.dll")]
public static extern bool IsWindowEnabled(IntPtr hwnd);
[DllImport("user32.dll")]
public static extern bool SetForegroundWindow(IntPtr hwnd);
[DllImport("user32.dll")]
public static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
[DllImport("user32.dll", EntryPoint = "PostMessageW")]
public static extern bool PostMessage(IntPtr hwnd, uint message, IntPtr w, IntPtr l);
[DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW")]
public static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint message, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);
[DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageTimeoutW")]
public static extern IntPtr SendMessageTimeoutText(IntPtr hwnd, uint message, IntPtr w, System.Text.StringBuilder l, uint flags, uint timeout, out IntPtr result);
'@
        $Automation = [System.Windows.Automation.AutomationElement]
        $PageTexts = Get-PageTexts $Msi
        # Nothing of tsubame installed, as the uninstall step leaves it
        # (if that step failed, what is left goes first).
        foreach ($product in @(Get-Products)) { [void](Invoke-Msiexec 'pages-before' @('/x', $product)) }
        Check (@(Get-Products).Count -eq 0) 'nothing named tsubame is installed before the pages are tried'
        # The display language the pages go by is the user's (Settings >
        # Time & language > Language > Windows display language), set here
        # for each run and put back at the end.
        $desktop = 'HKCU:\Control Panel\Desktop'
        $saved = (Get-ItemProperty -LiteralPath $desktop -Name 'PreferredUILanguages' -ErrorAction SilentlyContinue)
        if ($saved) { $saved = @($saved.PreferredUILanguages) }
        try {
            # English: cancelled on the first page.
            Set-ItemProperty -LiteralPath $desktop -Name 'PreferredUILanguages' -Value @('en-US') -Type MultiString
            $setup = Start-Setup 'pages-cancel' @('/i', ('"' + $Earlier + '"'))
            $page = Wait-Page $setup.Id $PageTexts.TsuLicenceHead.en 120
            Check ([bool]$page) 'the first page is shown (English)'
            if ($page) {
                Invoke-Control (Find-Control $page 'Button' $PageTexts.TsuCancelButton.en)
                $question = Wait-Page $setup.Id $PageTexts.TsuCancelQuestion.en 30
                Check ([bool]$question) 'Cancel asks whether to cancel'
                if ($question) {
                    Save-Page $question 'page-en-cancel'
                    Invoke-Control (Find-Control $question 'Button' $PageTexts.TsuYesButton.en)
                    $page = Wait-Page $setup.Id $PageTexts.TsuCancelledHead.en 60
                    Check ([bool]$page) 'Yes ends on the page that says it was cancelled'
                    if ($page) {
                        Test-PageSays $page 'en' @('TsuCancelledHead', 'TsuCancelledText') 'the cancelled page'
                        Invoke-Control (Find-Control $page 'Button' $PageTexts.TsuFinishButton.en)
                    }
                }
            }
            $code = Wait-Setup $setup 'pages-cancel'
            # 1602: the user cancelled the installation.
            Check ($code -eq 1602) "a cancelled setup ends as cancelled (exit code $code)"
            Check (@(Get-Products).Count -eq 0) 'nothing is installed after cancelling'

            # English: the earlier build installed, automatic updates off.
            $setup = Start-Setup 'pages-install' @('/i', ('"' + $Earlier + '"'))
            $page = Wait-Page $setup.Id $PageTexts.TsuLicenceHead.en 120
            Check ([bool]$page) 'the first page is shown again (English)'
            if ($page) {
                Write-Page $page 'page-en-licence'
                Test-PageSays $page 'en' @('TsuLicenceHead', 'TsuLicenceIntro', 'TsuUpdatesNote') 'the first page'
                $licence = @($page.Controls | Where-Object { $_.Type -eq 'Document' -or $_.Type -eq 'Edit' })
                $text = ''
                if ($licence.Count -eq 1) { $text = Get-LongText $licence[0] }
                Check ($licence.Count -eq 1 -and $text.Contains('MIT License') -and $text.Contains('CC BY-SA 4.0') -and
                    $text -notmatch '[\u3040-\u30ff]') "one licence text is shown, in English ($($licence.Count) shown, $($text.Length) characters)"
                $accept = Find-Control $page 'CheckBox' $PageTexts.TsuAccept.en
                $updates = Find-Control $page 'CheckBox' $PageTexts.TsuUpdatesLabel.en
                $install = Find-Control $page 'Button' $PageTexts.TsuInstallButton.en
                Check ([bool]$accept -and [bool]$updates -and [bool]$install) 'it has the two boxes and Install'
                if ($accept -and $updates -and $install) {
                    Check ((Get-Toggle $updates) -eq 'On') "automatic updates are ticked when nobody answered yet ($(Get-Toggle $updates))"
                    Check (-not $install.Element.Current.IsEnabled) 'Install waits for the terms to be accepted'
                    Save-Page $page 'page-en-licence'
                    Invoke-Control $accept
                    Check (Wait-Toggle $accept 'On') 'the terms are accepted'
                    Check (Wait-Enabled $install $true) 'then Install can be pressed'
                    Invoke-Control $updates
                    Check (Wait-Toggle $updates 'Off') 'automatic updates are cleared'
                    Invoke-Control $install
                    $page = Wait-Page $setup.Id $PageTexts.TsuDoneInstall.en 300 @(
                        , @($PageTexts.TsuProgressInstall.en, 'page-en-progress', ''))
                    Check ([bool]$page) 'the last page is shown'
                    if ($page) {
                        Write-Page $page 'page-en-installed'
                        Save-Page $page 'page-en-installed'
                        Test-PageSays $page 'en' @('TsuDoneInstall', 'TsuDoneInstallText') 'the last page'
                        Invoke-Control (Find-Control $page 'Button' $PageTexts.TsuFinishButton.en)
                    }
                }
            }
            $code = Wait-Setup $setup 'pages-install'
            Check ($code -eq 0) "installed through its pages (exit code $code)"
            Check (@(Get-Products).Count -eq 1) 'one product named tsubame is installed'
            Check (Test-Enabled) "tsubame is among the user's keyboards"
            Test-UpdateKey 'installed with automatic updates cleared on the first page' 'DWord:0'

            # Japanese: the newer build over it, automatic updates turned
            # on (the box shows the machine's answer, no), then removed.
            Set-ItemProperty -LiteralPath $desktop -Name 'PreferredUILanguages' -Value @('ja-JP') -Type MultiString
            $setup = Start-Setup 'pages-update' @('/i', ('"' + $Msi + '"'))
            $page = Wait-Page $setup.Id $PageTexts.TsuLicenceHead.ja 120
            Check ([bool]$page) 'the first page is shown in Japanese'
            if ($page) {
                Write-Page $page 'page-ja-licence'
                Test-PageSays $page 'ja' @('TsuLicenceHead', 'TsuLicenceIntro', 'TsuUpdatesNote') 'the first page'
                $licence = @($page.Controls | Where-Object { $_.Type -eq 'Document' -or $_.Type -eq 'Edit' })
                $text = ''
                if ($licence.Count -eq 1) { $text = Get-LongText $licence[0] }
                Check ($licence.Count -eq 1 -and $text.Contains('MIT License') -and $text.Contains('CC BY-SA 4.0') -and
                    $text -match '[\u3040-\u30ff]') "one licence text is shown, in Japanese ($($licence.Count) shown, $($text.Length) characters)"
                $accept = Find-Control $page 'CheckBox' $PageTexts.TsuAccept.ja
                $updates = Find-Control $page 'CheckBox' $PageTexts.TsuUpdatesLabel.ja
                $install = Find-Control $page 'Button' $PageTexts.TsuInstallButton.ja
                Check ([bool]$accept -and [bool]$updates -and [bool]$install) 'it has the two boxes and Install, in Japanese'
                if ($accept -and $updates -and $install) {
                    Check ((Get-Toggle $updates) -eq 'Off') "the box shows the machine's answer, no ($(Get-Toggle $updates))"
                    Save-Page $page 'page-ja-licence'
                    Invoke-Control $accept
                    Check (Wait-Enabled $install $true) 'Install can be pressed once the terms are accepted'
                    Invoke-Control $updates
                    Check (Wait-Toggle $updates 'On') 'automatic updates are ticked'
                    Invoke-Control $install
                    # A program with a window that has the text service
                    # loaded brings the page of programs in use: Continue.
                    $page = Wait-Page $setup.Id $PageTexts.TsuDoneUpdate.ja 300 @(
                        @($PageTexts.TsuProgressUpdate.ja, 'page-ja-progress', ''),
                        @($PageTexts.TsuInUseHead.ja, 'page-ja-in-use', $PageTexts.TsuContinueButton.ja))
                    Check ([bool]$page) 'the last page says tsubame is updated'
                    if ($page) {
                        Write-Page $page 'page-ja-updated'
                        Save-Page $page 'page-ja-updated'
                        Test-PageSays $page 'ja' @('TsuDoneUpdate', 'TsuDoneUpdateText') 'the last page'
                        Invoke-Control (Find-Control $page 'Button' $PageTexts.TsuFinishButton.ja)
                    }
                }
            }
            $code = Wait-Setup $setup 'pages-update'
            Check ($code -eq 0) "updated through its pages (exit code $code)"
            $now = @(Get-Products)
            Check ($now.Count -eq 1 -and $now[0] -eq (Get-ProductCode $Msi)) "the newer build replaced the earlier ($($now -join ', '))"
            Test-UpdateKey 'updated with automatic updates ticked on the first page' 'DWord:1'

            $setup = Start-Setup 'pages-remove' @('/i', ('"' + $Msi + '"'))
            $page = Wait-Page $setup.Id $PageTexts.TsuMaintHead.ja 120
            Check ([bool]$page) 'run again, it offers to repair or remove (Japanese)'
            if ($page) {
                Write-Page $page 'page-ja-maintenance'
                Save-Page $page 'page-ja-maintenance'
                Test-PageSays $page 'ja' @('TsuMaintHead', 'TsuMaintText') 'the maintenance page'
                Invoke-Control (Find-Control $page 'Button' $PageTexts.TsuRemoveButton.ja)
                $page = Wait-Page $setup.Id $PageTexts.TsuDoneRemove.ja 300 @(
                    @($PageTexts.TsuProgressRemove.ja, 'page-ja-progress-remove', ''),
                    @($PageTexts.TsuInUseHead.ja, 'page-ja-in-use-remove', $PageTexts.TsuContinueButton.ja))
                Check ([bool]$page) 'the last page says tsubame is removed'
                if ($page) {
                    Write-Page $page 'page-ja-removed'
                    Save-Page $page 'page-ja-removed'
                    Test-PageSays $page 'ja' @('TsuDoneRemove', 'TsuDoneRemoveText') 'the last page'
                    Invoke-Control (Find-Control $page 'Button' $PageTexts.TsuFinishButton.ja)
                }
            }
            $code = Wait-Setup $setup 'pages-remove'
            Check ($code -eq 0) "removed through its pages (exit code $code)"
            Check (@(Get-Products).Count -eq 0) 'nothing named tsubame is installed'
            Check (-not (Test-Path -LiteralPath 'HKLM:\SOFTWARE\tsubame')) "the machine's settings key is gone, the update answer with it"
            Write-Host "texts read from code page 1252 back as 932 (Get-Readable): $($script:Recoded)"
        } finally {
            if ($saved) {
                Set-ItemProperty -LiteralPath $desktop -Name 'PreferredUILanguages' -Value $saved -Type MultiString
            } else {
                Remove-ItemProperty -LiteralPath $desktop -Name 'PreferredUILanguages' -ErrorAction SilentlyContinue
            }
            Get-Process -Name 'msiexec' -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero } |
                ForEach-Object { try { Stop-Process -Id $_.Id -Force } catch { } }
            foreach ($click in $script:Clicks) { try { $click[0].Dispose() } catch { } }
        }
    }
}

if ($script:Failures) {
    Write-Host "$($script:Failures) check(s) failed"
    exit 1
}
exit 0
