# CI checks of tsubame's Windows installer (the MSI package, see
# docs/installer.md), run on the Windows runner by windows.yml after the
# package's installation by install.ps1 has been tested, in the same
# simulated fresh Windows (no Visual C++ runtime, a search path of Windows'
# own directories).
#
#   -Step script-uninstall          uninstall.ps1 removes install.ps1's
#                                   installation (windows.yml checks the
#                                   rest): the running user's AppContainer
#                                   profile left behind goes, the canary
#                                   (below) stays intact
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
#                                   a 32-bit program have the text service
#                                   loaded and the engine host runs: no
#                                   program but tsubame's own is stopped, no
#                                   restart is asked for, the held files are
#                                   deleted when Windows next starts
#   -Step repair    -Msi <package>  a repair puts back a missing file and
#                                   cleans up nothing
#   -Step installed -Package <dir>  what is installed is the staged package,
#                                   file for file, but for the test probes;
#                                   sandboxed applications may read the
#                                   text service; the shortcuts, the
#                                   sign-in entry, the entry in Settings >
#                                   Apps; diagnose.ps1
#   -Step type      -Package <dir>  the probe of the staged package (the
#                                   installer has none) types through what
#                                   is installed: an ordinary program, an
#                                   AppContainer, low integrity, and a
#                                   32-bit program at low integrity
#   -Step uninstall                 silent uninstallation leaves what the
#                                   uninstallation by uninstall.ps1 must
#                                   leave (the same checks), and no
#                                   directory, no keyboard, no entry
#
# Windows Error Reporting leaves tsubame's programs out while the package is
# installed (rollback, install, upgrade, repair, uninstall): the values are
# there exactly when they should be and look as Windows' own function makes
# them, and another program's exclusion is never touched (Set-WerCanary
# below).
#
# Around install, upgrade, repair and uninstall (and uninstall.ps1): the AppContainer profiles
# that the installing user's engine hosts left behind go (installing,
# upgrading, uninstalling) or stay (repairing, or while their host runs),
# and a canary planted in other users' profiles, where only an installer
# that acted there as the system account would find it, stays intact
# (Set-Canary below).
#
# Writes to evidence\installer: for each run of Windows Installer, what
# tsubame's custom actions logged and Windows Installer's result (not the
# whole log, which describes the machine), and the probe's output.
#
# Keep this file ASCII-only (see packaging/windows/install.ps1).

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('script-uninstall', 'rollback', 'install', 'upgrade', 'repair', 'installed', 'type', 'uninstall')]
    [string]$Step,
    [string]$Msi = '',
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

function Get-ProductCode([string]$Path) {
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $database = $installer.GetType().InvokeMember('OpenDatabase', 'InvokeMethod', $null, $installer, @($Path, 0))
    $view = $database.GetType().InvokeMember('OpenView', 'InvokeMethod', $null, $database,
        @("SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'ProductCode'"))
    [void]$view.GetType().InvokeMember('Execute', 'InvokeMethod', $null, $view, $null)
    $record = $view.GetType().InvokeMember('Fetch', 'InvokeMethod', $null, $view, $null)
    $code = $record.GetType().InvokeMember('StringData', 'GetProperty', $null, $record, @(1))
    [void]$view.GetType().InvokeMember('Close', 'InvokeMethod', $null, $view, $null)
    [void][Runtime.InteropServices.Marshal]::ReleaseComObject($database)
    [void][Runtime.InteropServices.Marshal]::ReleaseComObject($installer)
    return $code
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
# text service. Says "loaded" in the marker file once it does.
function Start-Holder([string]$PowerShell, [string]$Dll, [string]$Marker) {
    $code = @"
Add-Type -Namespace Hold -Name Native -MemberDefinition '[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern IntPtr LoadLibraryW(string name);'
`$handle = [Hold.Native]::LoadLibraryW('$Dll')
if (`$handle -eq [IntPtr]::Zero) { Set-Content -LiteralPath '$Marker' -Value ('failed: ' + [Runtime.InteropServices.Marshal]::GetLastWin32Error()) }
else { Set-Content -LiteralPath '$Marker' -Value 'loaded' }
Start-Sleep -Seconds 900
"@
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
    return Start-Process -FilePath $PowerShell -ArgumentList @('-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded) `
        -PassThru -WindowStyle Hidden
}

# Up to two minutes: the 32-bit Windows PowerShell takes 20 to 30 seconds on
# the runner to start and compile the holder (seen 2026-12-11), and 30 were
# not always enough.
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

switch ($Step) {
    'script-uninstall' {
        # The development script runs elevated, as the MSI package's
        # custom actions do, and must keep to the same rule: the running
        # user's own profiles left behind go, through Windows; nothing in
        # another user's profile is touched, and no junction is followed.
        $links = Set-Canary
        New-LeftProfile 'tsubame.inference.1.0'
        & (Join-Path $PSHOME 'powershell.exe') -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Dir 'uninstall.ps1')
        $code = $LASTEXITCODE
        Check ($code -eq 0) "uninstall.ps1 succeeded (exit code $code)"
        Check (-not (Test-LeftProfile 'tsubame.inference.1.0')) "the running user's profile left behind is gone, folder and registration"
        Test-Canary 'after uninstall.ps1' $links
        # A file still in use is renamed aside before its deletion is
        # scheduled: a deletion scheduled under its own name would delete
        # what the next installation puts there (the MSI's install step
        # below checks that too).
        $left = @()
        if (Test-Path -LiteralPath $Dir) {
            $left = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force -File | ForEach-Object { $_.FullName })
        }
        $pending = @(Get-PendingDeletes)
        $wrong = @($left | Where-Object { $_ -notlike '*.old-*' -or $pending -notcontains $_ })
        Check ($wrong.Count -eq 0) "after uninstall.ps1, every file left is renamed aside and deleted when Windows next starts ($($left.Count) left; not so: $($wrong -join ', '))"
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
    }

    'upgrade' {
        $earlier = @(Get-Products)
        $marker64 = Join-Path $env:RUNNER_TEMP 'holder64.txt'
        $marker32 = Join-Path $env:RUNNER_TEMP 'holder32.txt'
        Remove-Item -LiteralPath $marker64, $marker32 -Force -ErrorAction SilentlyContinue
        $holders = @()
        $engine = $null
        $other = $null
        try {
            $links = Set-Canary
            New-LeftProfile 'tsubame.inference.14.0'
            $other = Start-OtherHost
            $running = "tsubame.inference.$($other.Id).0"
            New-LeftProfile $running
            $holders += Start-Holder (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') `
                (Join-Path $Dir 'x64\tsubame_tsf.dll') $marker64
            $holders += Start-Holder (Join-Path $env:SystemRoot 'SysWOW64\WindowsPowerShell\v1.0\powershell.exe') `
                (Join-Path $Dir 'x86\tsubame_tsf.dll') $marker32
            $answer64 = Wait-Marker $marker64
            Check ($answer64 -eq 'loaded') "a 64-bit program has the text service loaded ($answer64)"
            $answer32 = Wait-Marker $marker32
            Check ($answer32 -eq 'loaded') "a 32-bit program has the text service loaded ($answer32)"
            $engine = Start-Process -FilePath (Join-Path $Dir 'tsubame-host.exe') -PassThru -WindowStyle Hidden `
                -ArgumentList @('serve', '--dict', ('"' + (Join-Path $Dir 'tsubame.dic') + '"'), '--quiet')
            Start-Sleep -Seconds 3
            Check (-not $engine.HasExited) 'the engine host runs from the installation'

            $code = Invoke-Msiexec 'upgrade' @('/i', ('"' + $Msi + '"'))
            # 0, not 3010 (success, restart required): nothing asks for a
            # restart.
            Check ($code -eq 0) "the newer build installed over the earlier one silently, asking for no restart (exit code $code)"
            $now = @(Get-Products)
            $expected = Get-ProductCode $Msi
            Check ($now.Count -eq 1 -and $now[0] -eq $expected) "the earlier product ($($earlier -join ', ')) was replaced by the newer ($($now -join ', '))"
            Check (@($holders | Where-Object { $_.HasExited }).Count -eq 0) 'the programs that had the text service loaded still run'
            $engine.Refresh()
            Check $engine.HasExited 'the engine host of the earlier version was stopped'
            Test-Registered 'upgraded'
            Check (Test-Enabled) "tsubame is still among the user's keyboards"
            Check ([bool](Get-RunEntry)) 'the sign-in entry is there'
            Test-Excluded 'upgraded'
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
            Check (-not (Test-LeftProfile 'tsubame.inference.14.0')) "the installing user's profile left behind by an engine host is gone"
            $other.Refresh()
            Check (-not $other.HasExited) 'a program named as the engine host that runs from elsewhere was left alone'
            Check (Test-LeftProfile $running) 'the profile of an engine host that runs is still there'
            Test-Canary 'upgraded' $links
        } finally {
            foreach ($holder in $holders) { try { Stop-Process -Id $holder.Id -Force } catch { } }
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
        $command = '"' + (Join-Path $Dir 'tsubame-host.exe') + '" serve --dict "' + (Join-Path $Dir 'tsubame.dic') + '" --quiet'
        Check ((Get-RunEntry) -eq $command) 'the sign-in entry starts the installed host as install.ps1 has it'

        $products = @(Get-Products)
        if ($products.Count -eq 1) {
            $entry = Get-ItemProperty -LiteralPath (Join-Path $UninstallKey $products[0])
            Write-Host "Settings > Apps: $($entry.DisplayName) $($entry.DisplayVersion), publisher $($entry.Publisher)"
            Check ("$($entry.UninstallString)" -like 'MsiExec.exe /X*') 'uninstalled through Windows Installer'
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
}

if ($script:Failures) {
    Write-Host "$($script:Failures) check(s) failed"
    exit 1
}
exit 0
