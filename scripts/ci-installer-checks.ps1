# CI checks of tsubame's Windows installer (the MSI package, see
# docs/installer.md), run on the Windows runner by windows.yml after the
# package's installation by install.ps1 has been tested and uninstalled, in
# the same simulated fresh Windows (no Visual C++ runtime, a search path of
# Windows' own directories).
#
#   -Step rollback  -Msi <package>  an installation that fails (its text
#                                   service cannot be loaded) fails with
#                                   Windows Installer's error and leaves
#                                   nothing behind
#   -Step install   -Msi <package>  the first installation, silent: the text
#                                   service registered, added to the
#                                   installing user's keyboards, started at
#                                   sign-in, in the Start menu
#   -Step upgrade   -Msi <package>  a newer build over it while a 64-bit and
#                                   a 32-bit program have the text service
#                                   loaded and the engine host runs: no
#                                   program but tsubame's own is stopped, no
#                                   restart is asked for, the held files are
#                                   deleted when Windows next starts
#   -Step installed -Package <dir>  what is installed is the staged package,
#                                   file for file; sandboxed applications
#                                   may read the text service; the
#                                   shortcuts, the sign-in entry, the entry
#                                   in Settings > Apps; diagnose.ps1
#   -Step type                      the probe types through what is
#                                   installed: an ordinary program, an
#                                   AppContainer, low integrity, and a
#                                   32-bit program at low integrity
#   -Step uninstall                 silent uninstallation leaves what the
#                                   uninstallation by uninstall.ps1 must
#                                   leave (the same checks), and no
#                                   directory, no keyboard, no entry
#
# Writes to evidence\installer: for each run of Windows Installer, what
# tsubame's custom actions logged and Windows Installer's result (not the
# whole log, which describes the machine), and the probe's output.
#
# Keep this file ASCII-only (see packaging/windows/install.ps1).

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('rollback', 'install', 'upgrade', 'installed', 'type', 'uninstall')]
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
# adds to the second value when it exists (as on a serviced Windows).
function Get-PendingDeletes {
    $paths = @()
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey('SYSTEM\CurrentControlSet\Control\Session Manager')
    if (-not $key) { return @() }
    try {
        foreach ($name in 'PendingFileRenameOperations', 'PendingFileRenameOperations2') {
            $paths += @(@($key.GetValue($name)) | Where-Object { $_ } | ForEach-Object { "$_" -replace '^\\\?\?\\', '' })
        }
    } finally {
        $key.Close()
    }
    return $paths
}

# For the log: what Windows has for its next start, both values, how many
# strings each has and those that name tsubame; and whether a deletion this
# script schedules itself shows up there (whether they can be read here at
# all). reg.exe is a second reader.
function Show-PendingOperations([string]$When) {
    if (-not ('TsubamePending.Native' -as [type])) {
        Add-Type -Namespace TsubamePending -Name Native -MemberDefinition `
            '[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern bool MoveFileEx(string existing, string replacement, int flags);'
    }
    $probe = Join-Path $env:RUNNER_TEMP ('pending-probe-' + [Guid]::NewGuid().ToString('N') + '.txt')
    Set-Content -LiteralPath $probe -Value 'probe'
    $scheduled = [TsubamePending.Native]::MoveFileEx($probe, $null, 4)
    $code = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    Write-Host "$When, Windows' operations for its next start (a deletion scheduled by this script just now: $scheduled, error $code):"
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey('SYSTEM\CurrentControlSet\Control\Session Manager')
    try {
        foreach ($name in 'PendingFileRenameOperations', 'PendingFileRenameOperations2') {
            $value = $key.GetValue($name)
            if ($null -eq $value) { Write-Host "  ${name}: none"; continue }
            $strings = @($value)
            $named = @($strings | Where-Object { "$_" -like '*tsubame*' -or "$_" -like '*pending-probe*' })
            Write-Host "  ${name}: $($key.GetValueKind($name)), $($strings.Count) string(s), $($named.Count) naming tsubame or the probe"
            foreach ($text in $named) { Write-Host "    $(Get-Plain $text)" }
        }
    } finally {
        $key.Close()
    }
    foreach ($line in @(cmd /c "reg query `"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager`" 2>&1" | Where-Object { "$_" -match 'Pending' })) {
        $plain = Get-Plain "$line"
        Write-Host "  reg.exe: $($plain.Substring(0, [Math]::Min(240, $plain.Length)))"
    }
}

# No installed file is among Windows' deletions at its next start. A removal
# while programs had tsubame loaded (uninstall.ps1, in the steps before)
# leaves deletions at the files' own names, and the installer takes them
# back for the files it puts there.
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

function Wait-Marker([string]$Marker) {
    for ($i = 0; $i -lt 60; $i++) {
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

switch ($Step) {
    'rollback' {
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
        $code = Invoke-Msiexec 'install' @('/i', ('"' + $Msi + '"'))
        Check ($code -eq 0) "installed silently (exit code $code)"
        Check (@(Get-Products).Count -eq 1) 'one product named tsubame is installed'
        Test-Registered 'installed'
        $after = @(Get-WinUserLanguageList | ForEach-Object { "$($_.LanguageTag) [$(@($_.InputMethodTips) -join ' ')]" })
        Write-Host "the user's languages after: $($after -join ', ')"
        Write-Evidence 'languages.txt' (@('before: ' + ($before -join ', ')) + @($after | ForEach-Object { "after: $_" }))
        Check (Test-Enabled) "tsubame is among the installing user's keyboards ($Tip)"
        Check ([bool](Get-RunEntry)) 'the engine host starts when a user signs in'
        Test-KeptAtRestart 'installed'
    }

    'upgrade' {
        $earlier = @(Get-Products)
        $marker64 = Join-Path $env:RUNNER_TEMP 'holder64.txt'
        $marker32 = Join-Path $env:RUNNER_TEMP 'holder32.txt'
        Remove-Item -LiteralPath $marker64, $marker32 -Force -ErrorAction SilentlyContinue
        $holders = @()
        $engine = $null
        try {
            $holders += Start-Holder (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') `
                (Join-Path $Dir 'x64\tsubame_tsf.dll') $marker64
            $holders += Start-Holder (Join-Path $env:SystemRoot 'SysWOW64\WindowsPowerShell\v1.0\powershell.exe') `
                (Join-Path $Dir 'x86\tsubame_tsf.dll') $marker32
            Check ((Wait-Marker $marker64) -eq 'loaded') 'a 64-bit program has the text service loaded'
            Check ((Wait-Marker $marker32) -eq 'loaded') 'a 32-bit program has the text service loaded'
            $engine = Start-Process -FilePath (Join-Path $Dir 'tsubame-host.exe') -PassThru -WindowStyle Hidden `
                -ArgumentList @('serve', '--dict', ('"' + (Join-Path $Dir 'tsubame.dic') + '"'), '--quiet')
            Start-Sleep -Seconds 3
            Check (-not $engine.HasExited) 'the engine host runs from the installation'

            $code = Invoke-Msiexec 'upgrade' @('/i', ('"' + $Msi + '"'))
            # 0, not 3010 (success, restart required): nothing asks for a
            # restart.
            Check ($code -eq 0) "the newer build installed over the earlier one silently, asking for no restart (exit code $code)"
            Show-PendingOperations 'upgraded'
            $now = @(Get-Products)
            $expected = Get-ProductCode $Msi
            Check ($now.Count -eq 1 -and $now[0] -eq $expected) "the earlier product ($($earlier -join ', ')) was replaced by the newer ($($now -join ', '))"
            Check (@($holders | Where-Object { $_.HasExited }).Count -eq 0) 'the programs that had the text service loaded still run'
            $engine.Refresh()
            Check $engine.HasExited 'the engine host of the earlier version was stopped'
            Test-Registered 'upgraded'
            Check (Test-Enabled) "tsubame is still among the user's keyboards"
            Check ([bool](Get-RunEntry)) 'the sign-in entry is there'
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
        } finally {
            foreach ($holder in $holders) { try { Stop-Process -Id $holder.Id -Force } catch { } }
            if ($engine) { try { Stop-Process -Id $engine.Id -Force -ErrorAction SilentlyContinue } catch { } }
        }
    }

    'installed' {
        # File for file: what the installer installs is the package that was
        # tested above through install.ps1 (and checked for its imports).
        $notInstalled = @('install.ps1', 'uninstall.ps1', 'README.txt')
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

        $shell = New-Object -ComObject WScript.Shell
        $links = @(Get-ChildItem -LiteralPath $StartMenu -Filter '*.lnk' -ErrorAction SilentlyContinue)
        Check ($links.Count -eq 3 -and @($links | Where-Object { $_.Name -match '\?' }).Count -eq 0) `
            "three shortcuts in the Start menu, their names intact ($($links.Count))"
        $settings = Join-Path $Dir 'tsubame-settings.exe'
        $arguments = @($links | ForEach-Object {
            $link = $shell.CreateShortcut($_.FullName)
            if ($link.TargetPath -ne $settings) { "wrong target: $($link.TargetPath)" } else { $link.Arguments }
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
                'no model installed', 'readable by sandboxed applications: yes',
                '64-bit usable in sandboxed applications (immersive support): declared',
                '32-bit usable in sandboxed applications (immersive support): declared') {
            Check (@($text | Where-Object { $_.Contains($expected) }).Count -gt 0) "diagnose.ps1 says: $expected"
        }
    }

    'type' {
        $hostExe = Join-Path $Dir 'tsubame-host.exe'
        $runs = @(
            @('medium', (Join-Path $Dir 'tools\tsubame-tsf-probe.exe'), @('run', '--integrity', 'medium', '--host', $hostExe)),
            @('appcontainer', (Join-Path $Dir 'tools\tsubame-tsf-probe.exe'),
                @('sandboxed', '--as', 'appcontainer', '--integrity', 'medium', '--host', $hostExe)),
            @('low', (Join-Path $Dir 'tools\tsubame-tsf-probe.exe'), @('sandboxed', '--as', 'low', '--integrity', 'medium', '--host', $hostExe)),
            @('x86-low', (Join-Path $Dir 'tools\x86\tsubame-tsf-probe.exe'),
                @('sandboxed', '--as', 'low', '--integrity', 'medium', '--host', $hostExe))
        )
        foreach ($run in $runs) {
            $name, $probe, $arguments = $run
            Write-Host "== probe: $name"
            $log = New-Object IO.StreamWriter -ArgumentList (Join-Path $Evidence "probe-$name.txt") -Property @{ AutoFlush = $true; NewLine = "`n" }
            & $probe @arguments | ForEach-Object { $log.WriteLine($_); $_ }
            $code = $LASTEXITCODE
            $log.Close()
            Check ($code -eq 0) "the probe typed through what the installer installed: $name (exit code $code)"
        }
    }

    'uninstall' {
        # As the uninstall step of install.ps1's installation: a profile of
        # the inference process that a killed host left behind must go too.
        Add-Type -Namespace TsubameInstaller -Name Profiles -MemberDefinition @'
[DllImport("userenv.dll", CharSet = CharSet.Unicode)]
public static extern int CreateAppContainerProfile(string name, string display, string description, IntPtr capabilities, int count, out IntPtr sid);
[DllImport("advapi32.dll")]
public static extern IntPtr FreeSid(IntPtr sid);
'@
        $sid = [IntPtr]::Zero
        $hr = [TsubameInstaller.Profiles]::CreateAppContainerProfile('tsubame.inference.2.0', 'left behind', 'left behind', [IntPtr]::Zero, 0, [ref]$sid)
        Check ($hr -ge 0) ('a profile is left behind to be removed (0x{0:x8})' -f $hr)
        if ($hr -ge 0) { [void][TsubameInstaller.Profiles]::FreeSid($sid) }
        $folder = Join-Path $env:LOCALAPPDATA 'Packages\tsubame.inference.2.0'
        $mappings = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppContainer\Mappings'

        $products = @(Get-Products)
        Check ($products.Count -eq 1) "one product to uninstall ($($products.Count))"
        foreach ($product in $products) {
            $code = Invoke-Msiexec 'uninstall' @('/x', $product)
            Check ($code -eq 0) "uninstalled silently (exit code $code)"
            Show-PendingOperations 'uninstalled'
        }
        Check (@(Get-Products).Count -eq 0) 'nothing named tsubame is in Settings > Apps'
        Check (-not (Test-Path -LiteralPath $folder)) 'the folder of the profile left behind is gone'
        $registered = @(Get-ChildItem -LiteralPath $mappings -ErrorAction SilentlyContinue |
            Where-Object { "$($_.GetValue('Moniker'))" -like 'tsubame.inference.*' })
        Check ($registered.Count -eq 0) 'no profile of the inference process is registered'
        Test-Unregistered 'uninstalled'
        Check (-not (Test-Enabled)) "tsubame is no longer among the user's keyboards"
        Check (-not (Get-RunEntry)) 'the sign-in entry is gone'
        Check (-not (Get-Process -Name 'tsubame-host', 'tsubame-infer', 'tsubame-settings' -ErrorAction SilentlyContinue)) `
            'no program of tsubame runs'
        Check (-not (Get-NetFirewallRule -Name 'tsubame-infer-out', 'tsubame-infer-in' -ErrorAction SilentlyContinue)) `
            'no firewall rule of an earlier version'
        Check (-not (Test-Path -LiteralPath $StartMenu)) 'the Start menu folder is gone'
        Check (-not (Test-Path -LiteralPath 'HKLM:\SOFTWARE\tsubame')) "the machine's settings key is gone"
        $left = @()
        if (Test-Path -LiteralPath $Dir) {
            $left = @(Get-ChildItem -LiteralPath $Dir -Recurse -Force -File | ForEach-Object { $_.FullName })
        }
        $pending = @(Get-PendingDeletes)
        $kept = @($left | Where-Object { $pending -notcontains $_ })
        Check ($kept.Count -eq 0) "no file is left in the installation directory but for deletion when Windows next starts ($($left.Count) left, $($kept.Count) not to be deleted)"
        Check (-not (Test-Path -LiteralPath $Dir) -or $left.Count -gt 0) 'the installation directory is gone unless files in use are'
    }
}

if ($script:Failures) {
    Write-Host "$($script:Failures) check(s) failed"
    exit 1
}
exit 0
