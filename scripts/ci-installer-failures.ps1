# CI only (.github/workflows/windows.yml): installations that must fail, and
# what the scripts say and leave behind when they do. Run elevated, on a
# machine without tsubame, with the Visual C++ runtime DLLs out of reach.
#
#   -Package       the staged package (dist\tsubame-windows)
#   -NeedsRuntime  a 64-bit DLL that imports VCRUNTIME140.dll, as the DLLs of
#                  the first package a person tried did
#   -NoRegister    a 32-bit DLL that loads anywhere but has no
#                  DllRegisterServer
#
# Keep this file ASCII-only (see packaging\windows\install.ps1).

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Package,
    [Parameter(Mandatory = $true)][string]$NeedsRuntime,
    [Parameter(Mandatory = $true)][string]$NoRegister
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$Clsid = '{5D2A4971-57DA-45F1-975C-4A413454E9F7}'
$Dest = Join-Path $env:ProgramFiles 'tsubame'
$PowerShellExe = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$script:Failures = 0

function Expect([bool]$Condition, [string]$What) {
    if ($Condition) {
        Write-Host "ok: $What"
    } else {
        Write-Host "FAILED: $What"
        $script:Failures++
    }
}

# Runs a script the way a tester does, in a PowerShell of its own, and
# returns its exit code and what it printed. -Restricted: in PowerShell's
# constrained language mode, which is what an enforced application control
# policy gives an unsigned script.
function Invoke-Script([string]$Title, [string]$Script, [string[]]$Arguments = @(), [switch]$Restricted) {
    Write-Host ''
    Write-Host "--- $Title"
    if ($Restricted) {
        $command = '$ExecutionContext.SessionState.LanguageMode = ''ConstrainedLanguage''; & ''' + $Script + '''; exit $LASTEXITCODE'
        $lines = @(& $PowerShellExe -NoProfile -ExecutionPolicy Bypass -Command $command)
    } else {
        $lines = @(& $PowerShellExe -NoProfile -ExecutionPolicy Bypass -File $Script @Arguments)
    }
    $code = $LASTEXITCODE
    foreach ($line in $lines) { Write-Host "    $line" }
    Write-Host "    (exit code $code)"
    return New-Object PSObject -Property @{ Code = $code; Text = ($lines -join "`n") }
}

function Expect-Text($Result, [string[]]$Texts) {
    foreach ($text in $Texts) {
        Expect ($Result.Text.IndexOf($text, [StringComparison]::OrdinalIgnoreCase) -ge 0) "it says: $text"
    }
}

# Nothing of tsubame on the machine: no files, no registration, no sign-in entry.
function Expect-Clean([string]$When) {
    $found = @()
    if (Test-Path -LiteralPath $Dest) { $found += $Dest }
    foreach ($view in @('HKLM:\SOFTWARE', 'HKLM:\SOFTWARE\WOW6432Node')) {
        foreach ($key in @("$view\Classes\CLSID\$Clsid", "$view\Microsoft\CTF\TIP\$Clsid")) {
            if (Test-Path -LiteralPath $key) { $found += $key }
        }
    }
    if (Get-ItemProperty -Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run' -Name 'tsubame-host' -ErrorAction SilentlyContinue) {
        $found += 'the sign-in entry'
    }
    $startMenu = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\tsubame'
    if (Test-Path -LiteralPath $startMenu) { $found += 'the Start menu folder' }
    Expect ($found.Count -eq 0) "nothing of tsubame is on the machine $When $($found -join ', ')"
}

# A copy of the package in which one program file is replaced by another.
$Broken = Join-Path $env:RUNNER_TEMP 'tsubame-broken-package'
function New-BrokenPackage([string]$Relative, [string]$Replacement) {
    if (Test-Path -LiteralPath $Broken) { Remove-Item -LiteralPath $Broken -Recurse -Force }
    Copy-Item -LiteralPath $Package -Destination $Broken -Recurse
    Copy-Item -LiteralPath $Replacement -Destination (Join-Path $Broken $Relative) -Force
    return (Join-Path $Broken 'install.ps1')
}

Expect-Clean 'before the tests'

# 1. The control really is the first tester's case: regsvr32 cannot load it,
#    with the exit code they saw, and the check names the DLL that is missing.
Write-Host ''
Write-Host '--- regsvr32 on a DLL that needs the Visual C++ runtime'
$regsvr32 = Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\regsvr32.exe') `
    -ArgumentList @('/s', ('"' + $NeedsRuntime + '"')) -Wait -PassThru
Write-Host "    (exit code $($regsvr32.ExitCode))"
Expect ($regsvr32.ExitCode -eq 3) 'regsvr32 exits with code 3, as on the first tester''s machine'
$result = Invoke-Script 'check-load.ps1 on that DLL' (Join-Path $Package 'check-load.ps1') @($NeedsRuntime)
Expect ($result.Code -eq 1) 'the check fails'
Expect-Text $result @('CANNOT BE LOADED', 'Windows error 126', 'It needs VCRUNTIME140.dll', 'Visual C++ runtime')

# 2. A package whose 64-bit text service needs the Visual C++ runtime.
$result = Invoke-Script 'install.ps1, the 64-bit DLL needs the Visual C++ runtime' `
    (New-BrokenPackage 'x64\tsubame_tsf.dll' $NeedsRuntime)
Expect ($result.Code -eq 1) 'the installation fails'
Expect-Text $result @('It needs VCRUNTIME140.dll', 'Smart App Control:', 'Nothing was installed')
Expect-Clean 'afterwards'

# 3. A file for the wrong kind of machine: the 64-bit DLL in the 32-bit place.
$result = Invoke-Script 'install.ps1, a 64-bit DLL in the place of the 32-bit one' `
    (New-BrokenPackage 'x86\tsubame_tsf.dll' (Join-Path $Package 'x64\tsubame_tsf.dll'))
Expect ($result.Code -eq 1) 'the installation fails'
Expect-Text $result @('Wrong architecture', 'Nothing was installed')
Expect-Clean 'afterwards'

# 4. Everything loads, the 64-bit DLL is registered, then registering the
#    32-bit one fails: what was installed has to be taken back.
$result = Invoke-Script 'install.ps1, the 32-bit DLL cannot be registered' `
    (New-BrokenPackage 'x86\tsubame_tsf.dll' $NoRegister)
Expect ($result.Code -eq 1) 'the installation fails'
Expect-Text $result @('Registering the text service', 'exit code 4', 'Removing what was installed so far',
    'Nothing of tsubame is left on this machine')
Expect-Clean 'afterwards'

# 5. PowerShell restricted, as under an enforced application control
#    policy. The mode is switched on in the session here; there is no such
#    policy on this machine. So this shows what the scripts do and print
#    in that mode, not what Windows does to the DLLs under a real policy.
#    The package is the one of case 2, so that an installation that went
#    ahead regardless would still not install anything.
$result = Invoke-Script 'install.ps1 in a restricted PowerShell' `
    (New-BrokenPackage 'x64\tsubame_tsf.dll' $NeedsRuntime) -Restricted
Expect ($result.Code -eq 1) 'the installation fails'
Expect-Text $result @('cannot be installed on this machine', 'PowerShell language mode: ConstrainedLanguage', 'Smart App Control:')
Expect ($result.Text.IndexOf('Checking that Windows can load') -lt 0) 'it stops before anything else'
Expect-Clean 'afterwards'
$result = Invoke-Script 'diagnose.ps1 in a restricted PowerShell' (Join-Path $Package 'diagnose.ps1') -Restricted
Expect-Text $result @('PowerShell language mode: ConstrainedLanguage', '== Registration', '== Trace', 'debug output: off')

# 6. diagnose.ps1 from the package, nothing installed: what a tester runs
#    after an installation that failed. An error record in its output is a
#    bug in the script.
Write-Host ''
Write-Host '--- diagnose.ps1 in the package, nothing installed'
$output = & (Join-Path $Package 'diagnose.ps1') 2>&1
$text = ($output | Out-String -Stream) -join "`n"
$text -split "`n" | ForEach-Object { Write-Host "    $_" }
Expect (-not ($output | Where-Object { $_ -is [System.Management.Automation.ErrorRecord] })) 'it raises no error'
$result = New-Object PSObject -Property @{ Code = 0; Text = $text }
Expect-Text $result @(
    'Visual C++ runtime DLLs (not needed by tsubame): 64-bit absent, 32-bit absent',
    'Smart App Control:', 'PowerShell language mode: FullLanguage',
    'installed files: none', 'files of the package this script is in:',
    'x64\tsubame_tsf.dll: can be loaded', 'x86\tsubame_tsf.dll: can be loaded',
    'tsubame-host.exe: the DLLs it needs are here',
    '64-bit class:   not registered', 'starts at sign-in: no')

# 7. A partial installation (some files, no registration): diagnose.ps1 of
#    the installed copy describes it, and uninstall.ps1 removes it.
New-Item -ItemType Directory -Force -Path (Join-Path $Dest 'x64') | Out-Null
Copy-Item -LiteralPath (Join-Path $Package 'x64\tsubame_tsf.dll') -Destination (Join-Path $Dest 'x64')
foreach ($name in 'diagnose.ps1', 'check-load.ps1') {
    Copy-Item -LiteralPath (Join-Path $Package $name) -Destination $Dest
}
Write-Host ''
Write-Host '--- diagnose.ps1 of a partial installation'
$output = & (Join-Path $Dest 'diagnose.ps1') 2>&1
$text = ($output | Out-String -Stream) -join "`n"
$text -split "`n" | ForEach-Object { Write-Host "    $_" }
Expect (-not ($output | Where-Object { $_ -is [System.Management.Automation.ErrorRecord] })) 'it raises no error'
$result = New-Object PSObject -Property @{ Code = 0; Text = $text }
Expect-Text $result @('tsubame-host.exe       MISSING', 'x64\tsubame_tsf.dll: can be loaded',
    'tsubame-host.exe: MISSING', 'x86\tsubame_tsf.dll: MISSING', '64-bit class:   not registered')
$result = Invoke-Script 'uninstall.ps1 on the partial installation' (Join-Path $Package 'uninstall.ps1')
Expect ($result.Code -eq 0) 'uninstall.ps1 succeeds'
Expect-Clean 'afterwards'

Remove-Item -LiteralPath $Broken -Recurse -Force -ErrorAction SilentlyContinue
Write-Host ''
if ($script:Failures) {
    Write-Host "$($script:Failures) check(s) failed"
    exit 1
}
Write-Host 'all checks passed'
exit 0
