# Says whether Windows can load tsubame's program files on this machine, and
# if not, why. install.ps1 runs it before it copies anything; diagnose.ps1
# prints its answers. It can be run by hand, without elevation, in the
# directory of the package or of the installation:
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File .\check-load.ps1 .\x64\tsubame_tsf.dll .\tsubame-host.exe
#     powershell -NoProfile -ExecutionPolicy Bypass -File .\check-load.ps1 -Kind 32 .\x86\tsubame_tsf.dll
#     powershell -NoProfile -ExecutionPolicy Bypass -File .\check-load.ps1 -Policy
#
# A DLL is checked by loading it, the way regsvr32 and every program that
# uses tsubame do, in a PowerShell of the DLL's kind (-Kind 64, the default,
# or 32; the script starts the other PowerShell itself). A program (.exe) is
# not started: the DLLs it names are looked for. -Policy prints the state of
# Smart App Control and of PowerShell itself instead.
#
# Exit code: 0 if everything given can be loaded, 1 if something cannot,
# 2 if the check could not be made.
#
# Keep this file ASCII-only (see install.ps1).

# Not positional: everything without a name is a file to check.
[CmdletBinding(PositionalBinding = $false)]
param(
    [switch]$Policy,
    [ValidateSet('64', '32')]
    [string]$Kind = '64',
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$Path
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$languageMode = [string]$ExecutionContext.SessionState.LanguageMode

if ($Policy) {
    # Smart App Control (Windows 11) lets a program or DLL run only if it is
    # signed or known to Microsoft's reputation service. Windows keeps its
    # state in this registry value: 0 off, 1 on, 2 evaluation.
    $state = $null
    try {
        $state = (Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\CI\Policy' `
                -Name 'VerifiedAndReputablePolicyState' -ErrorAction Stop).VerifiedAndReputablePolicyState
    } catch { }
    if ($null -eq $state) {
        Write-Output 'Smart App Control: not present on this Windows (no state in the registry)'
    } elseif ($state -eq 0) {
        Write-Output 'Smart App Control: off (state 0)'
    } elseif ($state -eq 1) {
        Write-Output 'Smart App Control: ON (state 1). It blocks programs and DLLs that are not signed,'
        Write-Output '  and this build is not signed: tsubame cannot work on this machine while it is on.'
        Write-Output '  Do not switch it off on a machine you care about (it cannot be switched on again'
        Write-Output '  without reinstalling Windows). Use a virtual machine instead.'
    } elseif ($state -eq 2) {
        Write-Output 'Smart App Control: evaluation mode (state 2). It blocks nothing now, but Windows may'
        Write-Output '  switch it on by itself, and from then on this unsigned build is not loaded any more.'
    } else {
        Write-Output ('Smart App Control: unknown state {0}' -f $state)
    }
    if ($languageMode -eq 'FullLanguage') {
        Write-Output 'PowerShell language mode: FullLanguage (not restricted)'
    } else {
        Write-Output ('PowerShell language mode: {0}. An application control policy (Smart App Control,' -f $languageMode)
        Write-Output '  App Control for Business, AppLocker) restricts scripts on this machine; such a'
        Write-Output '  policy also keeps Windows from loading unsigned DLLs like those of this build.'
    }
    exit 0
}

if (-not $Path) {
    Write-Output 'usage: check-load.ps1 [-Kind 64|32] <file>...   or   check-load.ps1 -Policy'
    exit 2
}
if ($languageMode -ne 'FullLanguage') {
    Write-Output ('could not check: PowerShell is restricted on this machine (language mode {0})' -f $languageMode)
    exit 2
}
if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64') {
    Write-Output 'could not check: this check does not know ARM64 Windows yet'
    exit 2
}

# The DLL has to be loaded by a process of its own kind.
$ownKind = '32'
if ([IntPtr]::Size -eq 8) { $ownKind = '64' }
if ($Kind -ne $ownKind) {
    # From a 64-bit process the 32-bit PowerShell is under SysWOW64; from a
    # 32-bit one the 64-bit PowerShell is reached through "Sysnative".
    $directory = 'SysWOW64'
    if ($Kind -eq '64') { $directory = 'Sysnative' }
    $other = Join-Path $env:SystemRoot "$directory\WindowsPowerShell\v1.0\powershell.exe"
    if (-not (Test-Path -LiteralPath $other)) {
        Write-Output ('could not check: there is no {0}-bit PowerShell at {1}' -f $Kind, $other)
        exit 2
    }
    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $PSCommandPath, '-Kind', $Kind) + $Path
    & $other @arguments
    exit $LASTEXITCODE
}

Add-Type -Namespace Tsubame -Name LoadCheck -MemberDefinition @'
[DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
static extern IntPtr LoadLibraryExW(string file, IntPtr reserved, uint flags);
[DllImport("kernel32.dll")]
static extern bool FreeLibrary(IntPtr module);
[DllImport("kernel32.dll")]
static extern uint SetErrorMode(uint mode);

// 0 if Windows loads the file (it is released again at once), otherwise the
// Windows error code.
public static int TryLoad(string file, uint flags) {
    SetErrorMode(1);  // no message boxes
    IntPtr module = LoadLibraryExW(file, IntPtr.Zero, flags);
    if (module == IntPtr.Zero) {
        int error = Marshal.GetLastWin32Error();
        return error != 0 ? error : -1;
    }
    FreeLibrary(module);
    return 0;
}
'@
# What regsvr32 passes: the DLLs a file needs are looked for next to it first.
$WithAlteredSearchPath = 8
$SearchSystem32 = 0x800

$MachineNames = @{ 0x14C = '32-bit Intel/AMD programs'; 0x8664 = '64-bit Intel/AMD programs'; 0xAA64 = 'ARM64 programs' }
$ExpectedMachine = 0x8664
if ($Kind -eq '32') { $ExpectedMachine = 0x14C }

# The machine type and the names of the DLLs a program file asks for, read
# from the file itself (nothing in it is run). $null if it is not one.
function Read-ProgramFile([string]$File) {
    try {
        $bytes = [IO.File]::ReadAllBytes($File)
        if ($bytes.Length -lt 0x40 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) { return $null }
        $pe = [BitConverter]::ToInt32($bytes, 0x3C)
        if ($pe -lt 0 -or $pe + 24 -gt $bytes.Length) { return $null }
        if ([BitConverter]::ToUInt32($bytes, $pe) -ne 0x4550) { return $null }
        $machine = [int][BitConverter]::ToUInt16($bytes, $pe + 4)
        $sectionCount = [int][BitConverter]::ToUInt16($bytes, $pe + 6)
        $optional = $pe + 24
        $magic = [int][BitConverter]::ToUInt16($bytes, $optional)
        if ($magic -eq 0x10B) { $directories = $optional + 96 }
        elseif ($magic -eq 0x20B) { $directories = $optional + 112 }
        else { return $null }
        $directoryCount = [long][BitConverter]::ToUInt32($bytes, $directories - 4)
        $sectionTable = $optional + [int][BitConverter]::ToUInt16($bytes, $pe + 20)
        $sections = @()
        for ($i = 0; $i -lt $sectionCount; $i++) {
            $entry = $sectionTable + 40 * $i
            $virtualSize = [long][BitConverter]::ToUInt32($bytes, $entry + 8)
            $address = [long][BitConverter]::ToUInt32($bytes, $entry + 12)
            $rawSize = [long][BitConverter]::ToUInt32($bytes, $entry + 16)
            $rawOffset = [long][BitConverter]::ToUInt32($bytes, $entry + 20)
            $sections += , @($address, [Math]::Max($virtualSize, $rawSize), $rawOffset)
        }
        # Where in the file an address of the loaded image is; -1 if nowhere.
        $offsetOf = {
            param([long]$Address)
            foreach ($section in $sections) {
                if ($Address -ge $section[0] -and $Address -lt $section[0] + $section[1]) {
                    return [int]($Address - $section[0] + $section[2])
                }
            }
            return -1
        }
        $names = @()
        # The import table (index 1: entries of 20 bytes, the name's address
        # at 12) and the delay-load table (index 13: 32 bytes, name at 4).
        foreach ($table in @(@(1, 20, 12), @(13, 32, 4))) {
            if ($table[0] -ge $directoryCount) { continue }
            $address = [long][BitConverter]::ToUInt32($bytes, $directories + 8 * $table[0])
            if ($address -eq 0) { continue }
            $entry = & $offsetOf $address
            while ($entry -ge 0 -and $entry + $table[1] -le $bytes.Length) {
                $nameAddress = [long][BitConverter]::ToUInt32($bytes, $entry + $table[2])
                if ($nameAddress -eq 0) { break }
                $start = & $offsetOf $nameAddress
                if ($start -lt 0) { return $null }
                $end = [Array]::IndexOf($bytes, [byte]0, $start)
                if ($end -lt 0 -or $end - $start -gt 260) { return $null }
                $names += [Text.Encoding]::ASCII.GetString($bytes, $start, $end - $start)
                $entry += $table[1]
            }
        }
        return New-Object PSObject -Property @{ Machine = $machine; Imports = $names }
    } catch {
        return $null
    }
}

# The DLLs a file names that Windows cannot find for it.
function Get-MissingImports([string]$File, $Imports) {
    $directory = Split-Path -Parent $File
    $missing = @()
    foreach ($name in @($Imports | Sort-Object -Unique)) {
        if (Test-Path -LiteralPath (Join-Path $directory $name)) { continue }
        if ([Tsubame.LoadCheck]::TryLoad($name, $SearchSystem32) -ne 0) { $missing += $name }
    }
    return , $missing
}

function Write-MissingImports($Missing) {
    foreach ($name in $Missing) {
        Write-Output ('  It needs {0}, which this Windows does not have.' -f $name)
        if ($name -match '^(vcruntime|msvcp|msvcr|vcomp|concrt|ucrtbase|api-ms-win-crt-)') {
            Write-Output ('  {0} belongs to the Microsoft Visual C++ runtime, which is not part of Windows.' -f $name)
            Write-Output '  tsubame is built not to need it, so this package was built wrongly (or is older'
            Write-Output '  than that fix): please report it, and use a newer package. Installing the'
            Write-Output '  "Microsoft Visual C++ Redistributable" (x64 and x86) also makes this file load.'
        }
    }
}

function Write-LoadError([int]$Code) {
    $message = (New-Object ComponentModel.Win32Exception $Code).Message
    Write-Output ('  Windows error {0}: {1}' -f $Code, $message)
    if ($Code -eq 1260 -or $Code -eq 577 -or ($Code -ge 4550 -and $Code -le 4562)) {
        Write-Output '  That is a policy of this machine refusing the file: Smart App Control, App Control'
        Write-Output '  for Business (WDAC) or AppLocker. This build is not signed, so such a policy blocks it.'
    } elseif ($Code -eq 225 -or $Code -eq 226) {
        Write-Output '  That is the antivirus program refusing the file.'
    } elseif ($Code -eq 5) {
        Write-Output '  Windows refused access to the file: its permissions, or security software.'
    } elseif ($Code -eq 193) {
        Write-Output '  The file is damaged, or not made for this kind of program.'
    } elseif ($Code -eq 127 -or $Code -eq 182) {
        Write-Output '  A DLL of Windows lacks a function the file needs: this Windows is older than'
        Write-Output '  the build expects (Windows 10 or 11 is needed).'
    }
}

$failed = 0
foreach ($given in $Path) {
    if (-not (Test-Path -LiteralPath $given -PathType Leaf)) {
        Write-Output ('{0}: MISSING' -f $given)
        $failed++
        continue
    }
    $file = (Resolve-Path -LiteralPath $given).ProviderPath
    $info = Read-ProgramFile $file
    if ($null -eq $info) {
        Write-Output ('{0}: CANNOT BE LOADED' -f $file)
        Write-Output '  It is not a Windows program file: damaged, or not completely downloaded or extracted.'
        $failed++
        continue
    }
    if ($info.Machine -ne $ExpectedMachine) {
        $made = $MachineNames[$info.Machine]
        if (-not $made) { $made = 'an unknown kind of machine (type 0x{0:X})' -f $info.Machine }
        Write-Output ('{0}: CANNOT BE LOADED' -f $file)
        Write-Output ('  Wrong architecture: the file is made for {0}, and here it has to be one for {1}.' -f $made, $MachineNames[$ExpectedMachine])
        Write-Output '  Extract the package again; the x64 and x86 directories must stay as they are.'
        $failed++
        continue
    }
    if ($file -like '*.dll') {
        $code = [Tsubame.LoadCheck]::TryLoad($file, $WithAlteredSearchPath)
        if ($code -eq 0) {
            Write-Output ('{0}: can be loaded' -f $file)
            continue
        }
        Write-Output ('{0}: CANNOT BE LOADED' -f $file)
        Write-LoadError $code
        # Windows does not say which DLL it missed; look for it.
        Write-MissingImports (Get-MissingImports $file $info.Imports)
        $failed++
    } else {
        $missing = Get-MissingImports $file $info.Imports
        if ($missing.Count -eq 0) {
            Write-Output ('{0}: the DLLs it needs are here (it was not started)' -f $file)
            continue
        }
        Write-Output ('{0}: CANNOT BE STARTED' -f $file)
        Write-MissingImports $missing
        $failed++
    }
}
if ($failed) { exit 1 }
exit 0
