# The MSIX experiment: can tsubame's text service be delivered as an MSIX
# package, and with what limits? docs/msix.md has the question, the answers
# and how they were reached.
#
# Run by .github/workflows/msix-experiment.yml (started by hand only) on a
# Windows runner, one step at a time (-Step <name>), from an elevated Windows
# PowerShell 5.1. It observes and records; a step fails only when it cannot
# make its observation at all. Every observation is a line
#
#     msix: <name>: <what was seen>
#
# in the log and in <evidence>\results.txt (UTF-8). Nothing here is part of
# what tsubame installs.
#
# It makes a self-signed test certificate, trusts it in this machine's
# stores for the length of the job and signs the test packages with it; the
# step "cleanup" removes it from the stores and deletes its files. The
# certificate is made inside the job and never leaves the runner.
#
# Some steps start a program the way an ordinary (not elevated) program
# runs, through the CI probe's "ordinary" command, or inside the package
# (Invoke-CommandInDesktopPackage); those run this script again with an
# "inner-" step and leave their answer in a file.
#
# Keep this file ASCII-only (see packaging/windows/install.ps1).

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Step,
    # The extracted CI package (the artifact tsubame-windows).
    [string]$Package = '',
    # A directory with the model file, if one is to go into the package.
    [string]$Model = '',
    [string]$Evidence = '',
    # For the inner steps: where to write the answer.
    [string]$Out = '',
    [string]$Dll = ''
)

Set-StrictMode -Version 2
# Functions that run programs and read what they write to standard error set
# it to 'Continue' for themselves: with 'Stop', Windows PowerShell 5.1 turns
# the first line a program writes there into an error that ends the script.
$ErrorActionPreference = 'Stop'

$Clsid = '{5D2A4971-57DA-45F1-975C-4A413454E9F7}'
$ProfileGuid = '{3517F251-76BE-44A2-81E0-D582196CAE09}'
$Name = 'tsubame.msix.experiment'
$Publisher = 'CN=tsubame MSIX experiment'
$Work = Join-Path $env:RUNNER_TEMP 'msix'
# Written to by processes inside the package and by ordinary programs; not a
# folder that package virtualization redirects.
$Shared = 'C:\msix-experiment'
$Utf8 = New-Object System.Text.UTF8Encoding($false)
$PowerShellExe = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$Self = $PSCommandPath

if ($Evidence -eq '') { $Evidence = Join-Path (Get-Location) 'evidence\msix' }

function Note([string]$Id, [string]$Text) {
    $line = "msix: ${Id}: $Text"
    Write-Host $line
    if (-not (Test-Path -LiteralPath $Evidence)) { New-Item -ItemType Directory -Force -Path $Evidence | Out-Null }
    [IO.File]::AppendAllText((Join-Path $Evidence 'results.txt'), $line + "`n", $Utf8)
}

function Set-State([string]$Key, [string]$Value) {
    if (-not (Test-Path -LiteralPath $Work)) { New-Item -ItemType Directory -Force -Path $Work | Out-Null }
    [IO.File]::WriteAllText((Join-Path $Work "state-$Key.txt"), $Value, $Utf8)
}

function Get-State([string]$Key) {
    $path = Join-Path $Work "state-$Key.txt"
    if (-not (Test-Path -LiteralPath $path)) { return '' }
    return [IO.File]::ReadAllText($path, $Utf8)
}

$NativeSource = @'
using System;
using System.Text;
using System.Runtime.InteropServices;
namespace MsixExperiment {
    [ComImport, Guid("71C6E74C-0F28-11D8-A82A-00065B84435C"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface ITfInputProcessorProfileMgr {
        // Only the slots before RegisterProfile matter: they are never called.
        void ActivateProfile();
        void DeactivateProfile();
        void GetProfile();
        void EnumProfiles();
        void ReleaseInputProcessor();
        [PreserveSig] int RegisterProfile(ref Guid clsid, ushort langid, ref Guid profile,
            [MarshalAs(UnmanagedType.LPWStr)] string desc, uint descLength,
            [MarshalAs(UnmanagedType.LPWStr)] string iconFile, uint iconFileLength, uint iconIndex,
            IntPtr substitute, uint preferredLayout, int enabledByDefault, uint flags);
        [PreserveSig] int UnregisterProfile(ref Guid clsid, ushort langid, ref Guid profile, uint flags);
    }
    public static class Native {
        [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern int GetPackageFullName(IntPtr process, ref uint length, StringBuilder name);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern int GetCurrentPackageFullName(ref uint length, StringBuilder name);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] public static extern IntPtr LoadLibraryW(string path);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandleW(string name);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern uint GetModuleFileNameW(IntPtr module, StringBuilder name, uint size);
        [DllImport("ole32.dll")] static extern int CoInitializeEx(IntPtr reserved, uint model);
        [DllImport("ole32.dll")] static extern int CoCreateInstance(ref Guid clsid, IntPtr outer, uint context, ref Guid iid, out IntPtr result);

        static string Name(int status, uint length, Func<StringBuilder, int> again) {
            if (status == 15700) return "none";
            if (status != 122) return "error " + status;
            StringBuilder name = new StringBuilder((int)length);
            status = again(name);
            return status == 0 ? name.ToString() : "error " + status;
        }

        public static string PackageOf(int pid) {
            IntPtr process = OpenProcess(0x1000, false, pid);
            if (process == IntPtr.Zero) return "the process cannot be opened (" + Marshal.GetLastWin32Error() + ")";
            try {
                uint length = 0;
                int status = GetPackageFullName(process, ref length, null);
                return Name(status, length, delegate(StringBuilder name) { return GetPackageFullName(process, ref length, name); });
            } finally {
                CloseHandle(process);
            }
        }

        public static string OwnPackage() {
            uint length = 0;
            int status = GetCurrentPackageFullName(ref length, null);
            return Name(status, length, delegate(StringBuilder name) { return GetCurrentPackageFullName(ref length, name); });
        }

        public static string LoadedFrom(string module) {
            IntPtr handle = GetModuleHandleW(module);
            if (handle == IntPtr.Zero) return "";
            StringBuilder path = new StringBuilder(1024);
            GetModuleFileNameW(handle, path, 1024);
            return path.ToString();
        }

        // CoCreateInstance, in this process only (CLSCTX_INPROC_SERVER).
        public static string CreateInProcess(string clsid) {
            CoInitializeEx(IntPtr.Zero, 2);
            Guid id = new Guid(clsid);
            Guid unknown = new Guid("00000000-0000-0000-C000-000000000046");
            IntPtr result;
            int hr = CoCreateInstance(ref id, IntPtr.Zero, 1, ref unknown, out result);
            if (hr < 0) return String.Format("failed, 0x{0:x8}", hr);
            Marshal.Release(result);
            string from = LoadedFrom("tsubame_tsf.dll");
            if (from == "") return "created, but tsubame_tsf.dll is not loaded in this process";
            return "created in this process, the DLL loaded from " + from;
        }

        // ITfInputProcessorProfileMgr::RegisterProfile as DllRegisterServer
        // calls it (Japanese, not enabled by default), or UnregisterProfile.
        public static int Profile(bool register) {
            CoInitializeEx(IntPtr.Zero, 2);
            Type type = Type.GetTypeFromCLSID(new Guid("33C53A50-F456-4884-B049-85FD643ECFED"));
            ITfInputProcessorProfileMgr manager = (ITfInputProcessorProfileMgr)Activator.CreateInstance(type);
            Guid clsid = new Guid("5D2A4971-57DA-45F1-975C-4A413454E9F7");
            Guid profile = new Guid("3517F251-76BE-44A2-81E0-D582196CAE09");
            if (!register) return manager.UnregisterProfile(ref clsid, 0x0411, ref profile, 0);
            string name = "tsubame";
            return manager.RegisterProfile(ref clsid, 0x0411, ref profile, name, (uint)name.Length, null, 0, 0, IntPtr.Zero, 0, 0, 0);
        }
    }
}
'@

function Use-Native {
    if (-not ('MsixExperiment.Native' -as [type])) { Add-Type -TypeDefinition $NativeSource }
}

# What of tsubame's registration is in the real registry, in one line.
function Get-Registration {
    $parts = @()
    foreach ($view in '64', '32') {
        $root = if ($view -eq '64') { 'HKLM:\SOFTWARE' } else { 'HKLM:\SOFTWARE\WOW6432Node' }
        $server = "$root\Classes\CLSID\$Clsid\InprocServer32"
        if (Test-Path -LiteralPath $server) {
            $parts += "HKLM class ($view-bit) -> $((Get-Item -LiteralPath $server).GetValue(''))"
        }
        if (Test-Path -LiteralPath "$root\Microsoft\CTF\TIP\$Clsid") { $parts += "HKLM profile ($view-bit)" }
    }
    $userServer = "HKCU:\Software\Classes\CLSID\$Clsid\InprocServer32"
    if (Test-Path -LiteralPath $userServer) { $parts += "HKCU class -> $((Get-Item -LiteralPath $userServer).GetValue(''))" }
    if (Test-Path -LiteralPath "HKCU:\Software\Microsoft\CTF\TIP\$Clsid") { $parts += 'HKCU profile' }
    if ($parts.Count -eq 0) { return 'nothing' }
    return ($parts -join '; ')
}

# Takes every registration of tsubame out of the real registry.
function Clear-Registration {
    foreach ($key in @("HKLM:\SOFTWARE\Classes\CLSID\$Clsid", "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$Clsid",
            "HKLM:\SOFTWARE\WOW6432Node\Classes\CLSID\$Clsid", "HKLM:\SOFTWARE\WOW6432Node\Microsoft\CTF\TIP\$Clsid",
            "HKCU:\Software\Classes\CLSID\$Clsid", "HKCU:\Software\Microsoft\CTF\TIP\$Clsid")) {
        if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key -Recurse -Force }
    }
}

function Invoke-Regsvr32([string]$Kind, [string[]]$Arguments) {
    $exe = if ($Kind -eq '32') { "$env:SystemRoot\SysWOW64\regsvr32.exe" } else { "$env:SystemRoot\System32\regsvr32.exe" }
    $process = Start-Process -FilePath $exe -ArgumentList $Arguments -Wait -PassThru
    return $process.ExitCode
}

# Registers both DLLs of the installed package the way install.ps1 does:
# regsvr32, elevated, from outside the package.
function Register-Classic([string]$Location) {
    $a = Invoke-Regsvr32 '64' @('/s', ('"' + (Join-Path $Location 'x64\tsubame_tsf.dll') + '"'))
    $b = Invoke-Regsvr32 '32' @('/s', ('"' + (Join-Path $Location 'x86\tsubame_tsf.dll') + '"'))
    $text = "regsvr32 64-bit exit $a, 32-bit exit $b"
    if ($a -eq 0 -and $b -eq 0) { return $text }
    # regsvr32 could not load the DLLs from the package's folder. The same
    # registration is made from copies outside the package and then pointed
    # at the package's files, so that the framework tries to load those in
    # every kind of process the probe runs.
    $copy = Join-Path $Work 'registered-copy'
    foreach ($kind in 'x64', 'x86') {
        New-Item -ItemType Directory -Force -Path (Join-Path $copy $kind) | Out-Null
        Copy-Item -LiteralPath (Join-Path $Package "$kind\tsubame_tsf.dll") -Destination (Join-Path $copy $kind) -Force
    }
    $c = Invoke-Regsvr32 '64' @('/s', ('"' + (Join-Path $copy 'x64\tsubame_tsf.dll') + '"'))
    $d = Invoke-Regsvr32 '32' @('/s', ('"' + (Join-Path $copy 'x86\tsubame_tsf.dll') + '"'))
    foreach ($pair in @(@('HKLM:\SOFTWARE', 'x64'), @('HKLM:\SOFTWARE\WOW6432Node', 'x86'))) {
        $server = "$($pair[0])\Classes\CLSID\$Clsid\InprocServer32"
        if (Test-Path -LiteralPath $server) {
            Set-Item -LiteralPath $server -Value (Join-Path $Location "$($pair[1])\tsubame_tsf.dll")
        }
    }
    return "$text; registered from copies outside the package (exit $c, $d) and pointed at the package's files"
}

# Runs a program as an ordinary program (medium integrity, not elevated),
# through the probe's "ordinary" command; returns its output.
function Invoke-Ordinary([string]$Program, [string[]]$Arguments) {
    $ErrorActionPreference = 'Continue'
    $probe = Join-Path $Package 'tools\tsubame-tsf-probe.exe'
    $output = & $probe ordinary $Program @Arguments 2>&1 | Out-String
    return $output
}

# Runs PowerShell commands in a new Windows PowerShell, elevated like this
# one or as an ordinary program. Encoded, because Windows PowerShell 5.1
# passes double quotes inside an argument to a program unescaped.
function Invoke-PowerShell([string]$Command, [switch]$Ordinary) {
    $ErrorActionPreference = 'Continue'
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($Command))
    if ($Ordinary) {
        return Invoke-Ordinary $PowerShellExe @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $encoded)
    }
    return (& $PowerShellExe -NoProfile -ExecutionPolicy Bypass -EncodedCommand $encoded 2>&1 | Out-String)
}

# Runs this script's inner step in the context of the package (with its
# identity and its virtualization) and waits for its answer.
function Invoke-InPackage([string]$InnerStep, [string]$Tag, [switch]$Ordinary, [string]$DllPath = '') {
    $family = Get-State 'family'
    $answer = Join-Path $Shared "$Tag.txt"
    Remove-Item -LiteralPath $answer -Force -ErrorAction SilentlyContinue
    $arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$Self`" -Step $InnerStep -Out `"$answer`""
    if ($DllPath) { $arguments += " -Dll `"$DllPath`"" }
    $command = "Invoke-CommandInDesktopPackage -PackageFamilyName '$family' -AppId settings -Command '$PowerShellExe' -Args '$($arguments -replace "'", "''")'"
    $launch = Invoke-PowerShell $command -Ordinary:$Ordinary
    foreach ($try in 1..90) {
        if ((Test-Path -LiteralPath $answer) -and ([IO.File]::ReadAllText($answer, $Utf8) -match '(?m)^done$')) { break }
        Start-Sleep -Seconds 1
    }
    return (Read-Answer $answer $launch)
}

# The answer an inner step left in a file, on one line.
function Read-Answer([string]$Path, [string]$Launch = '') {
    if (-not (Test-Path -LiteralPath $Path)) { return "no answer; the launch said: $("$Launch".Trim() -replace '\s*\r?\n\s*', ' | ')" }
    return (([IO.File]::ReadAllText($Path, $Utf8) -replace '(?m)^done\r?\n?', '').Trim() -replace '\r?\n', ' | ')
}

function Write-Answer([string[]]$Lines) {
    [IO.File]::WriteAllText($Out, (($Lines + 'done') -join "`n") + "`n", $Utf8)
}

# The token of this process, in words.
function Get-Token {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    $elevated = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    Use-Native
    return "elevated: $elevated; package: $([MsixExperiment.Native]::OwnPackage())"
}

# The tsubame processes running, with their file, their package identity
# and their user.
function Get-Processes {
    Use-Native
    $lines = @()
    foreach ($process in @(Get-Process -Name 'tsubame-host', 'tsubame-infer', 'tsubame-settings' -IncludeUserName -ErrorAction SilentlyContinue)) {
        $path = '(path not readable)'
        try { $path = $process.Path } catch { }
        $user = "$($process.UserName)" -replace '^.*\\', ''
        $lines += "$($process.Name) pid $($process.Id) user $user file $path package $([MsixExperiment.Native]::PackageOf($process.Id))"
    }
    if ($lines.Count -eq 0) { return @('no tsubame process is running') }
    return $lines
}

function Stop-Hosts {
    Get-Process -Name 'tsubame-host', 'tsubame-infer' -ErrorAction SilentlyContinue | ForEach-Object {
        try { $_ | Stop-Process -Force; [void]$_.WaitForExit(5000) } catch { }
    }
    Start-Sleep -Milliseconds 500
}

# Runs the probe at medium integrity and returns its setup lines and its
# verdict; the whole output goes to the evidence.
function Invoke-Probe([string]$Label, [string[]]$Arguments, [switch]$X86) {
    $ErrorActionPreference = 'Continue'
    $probe = Join-Path $env:ProgramFiles 'tsubame-probe\tsubame-tsf-probe.exe'
    if ($X86) { $probe = Join-Path $env:ProgramFiles 'tsubame-probe\x86\tsubame-tsf-probe.exe' }
    $file = Join-Path $Evidence "probe-$Label.txt"
    $log = New-Object IO.StreamWriter -ArgumentList $file -Property @{ AutoFlush = $true; NewLine = "`n" }
    & $probe @Arguments 2>&1 | ForEach-Object { $log.WriteLine("$_") }
    $code = $LASTEXITCODE
    $log.Close()
    $text = [IO.File]::ReadAllText($file, $Utf8)
    $setup = @([regex]::Matches($text, '(?m)^probe: (ok|FAILED|note) +(setup/[a-z-]+|sandboxed/[a-z/-]+)?.*$') |
        Where-Object { $_.Value -match 'setup/' } | Select-Object -First 6 | ForEach-Object { $_.Value.Trim() })
    $verdict = @([regex]::Matches($text, '(?m)^probe: (all checks passed|\d+ check\(s\) FAILED.*)$') | ForEach-Object { $_.Value.Trim() })
    $profiles = @([regex]::Matches($text, '(?m)^probe: profile .*$') | ForEach-Object { $_.Value.Trim() })
    $failed = @([regex]::Matches($text, '(?m)^probe: FAILED .*$') | Select-Object -First 4 | ForEach-Object { $_.Value.Trim() })
    return @{ Code = $code; Setup = $setup; Verdict = ($verdict -join ' '); Profiles = $profiles; Failed = $failed }
}

function Show-Probe([string]$Id, $Result) {
    foreach ($line in $Result.Setup) { Note $Id $line }
    foreach ($line in $Result.Profiles) { Note $Id $line }
    foreach ($line in $Result.Failed) { if ($Result.Setup -notcontains $line) { Note $Id $line } }
    $verdict = if ($Result.Verdict) { $Result.Verdict } else { "no verdict (exit code $($Result.Code))" }
    Note $Id "verdict: $verdict"
}

function Get-AclText([string]$Path) {
    $ErrorActionPreference = 'Continue'
    try {
        return ("$(icacls $Path 2>&1 | Out-String)".Trim() -replace '\s*\r?\n\s*', ' | ')
    } catch {
        return "icacls failed: $($_.Exception.Message)"
    }
}

function Write-Manifest([string]$Directory, [string]$Version) {
    $manifest = @"
<?xml version="1.0" encoding="utf-8"?>
<Package
  xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  xmlns:com="http://schemas.microsoft.com/appx/manifest/com/windows10"
  IgnorableNamespaces="uap rescap com">
  <Identity Name="$Name" Publisher="$Publisher" Version="$Version" ProcessorArchitecture="x64"/>
  <Properties>
    <DisplayName>tsubame (MSIX experiment)</DisplayName>
    <PublisherDisplayName>tsubame CI</PublisherDisplayName>
    <Logo>assets\store.png</Logo>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0"/>
  </Dependencies>
  <Resources>
    <Resource Language="en-us"/>
  </Resources>
  <Capabilities>
    <rescap:Capability Name="runFullTrust"/>
  </Capabilities>
  <Applications>
    <Application Id="settings" Executable="tsubame-settings.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="tsubame settings" Description="tsubame settings (MSIX experiment)"
        BackgroundColor="transparent" Square150x150Logo="assets\150.png" Square44x44Logo="assets\44.png"/>
      <Extensions>
        <com:Extension Category="windows.comServer">
          <com:ComServer>
            <com:SurrogateServer DisplayName="tsubame text service">
              <com:Class Id="$($Clsid.Trim('{}'))" Path="x64\tsubame_tsf.dll" ThreadingModel="STA"/>
            </com:SurrogateServer>
          </com:ComServer>
        </com:Extension>
      </Extensions>
    </Application>
    <Application Id="host" Executable="tsubame-host.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="tsubame engine host" Description="tsubame engine host (MSIX experiment)"
        BackgroundColor="transparent" Square150x150Logo="assets\150.png" Square44x44Logo="assets\44.png" AppListEntry="none"/>
    </Application>
  </Applications>
</Package>
"@
    [IO.File]::WriteAllText((Join-Path $Directory 'AppxManifest.xml'), $manifest, $Utf8)
}

function New-Png([string]$Path, [int]$Size) {
    Add-Type -AssemblyName System.Drawing
    $bitmap = New-Object System.Drawing.Bitmap($Size, $Size)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.Clear([System.Drawing.Color]::FromArgb(255, 40, 90, 160))
    $graphics.Dispose()
    $bitmap.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
}

# Runs a program, returns what it wrote; its exit code is in $script:ToolCode.
function Invoke-Tool([string]$Program, [string[]]$Arguments) {
    $ErrorActionPreference = 'Continue'
    $output = & $Program @Arguments 2>&1 | Out-String
    $script:ToolCode = $LASTEXITCODE
    return $output
}

function Find-SdkTool([string]$Tool) {
    $found = @(Get-ChildItem -Path "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\$Tool" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending)
    if ($found.Count -eq 0) { throw "$Tool is not on this runner" }
    return $found[0].FullName
}

# Looks the installed experiment package up and keeps what is known of it
# in the state files (location, full, family, version); returns whether it
# is installed. Through the Windows Runtime's package manager, which the
# Appx cmdlets wrap: on the runner, objects returned from Get-AppxPackage
# (and a function returning such an object) arrived without the property
# InstallLocation, so nothing here passes package objects around.
function Find-ExperimentPackage {
    foreach ($key in 'location', 'full', 'family', 'version') { Set-State $key '' }
    try {
        $null = [Windows.Management.Deployment.PackageManager, Windows.Management.Deployment, ContentType = WindowsRuntime]
        $manager = New-Object Windows.Management.Deployment.PackageManager
        foreach ($candidate in $manager.FindPackagesForUser('')) {
            if ($candidate.Id.Name -ne $Name) { continue }
            $version = $candidate.Id.Version
            Set-State 'location' ([string]$candidate.InstalledLocation.Path)
            Set-State 'full' ([string]$candidate.Id.FullName)
            Set-State 'family' ([string]$candidate.Id.FamilyName)
            Set-State 'version' "$($version.Major).$($version.Minor).$($version.Build).$($version.Revision)"
            return $true
        }
        Write-Host 'PackageManager.FindPackagesForUser: not among the packages of this user'
    } catch {
        Write-Host "PackageManager.FindPackagesForUser failed: $($_.Exception.Message)"
    }
    try {
        foreach ($candidate in @(Get-AppxPackage -Name $Name -ErrorAction Stop)) {
            Write-Host "Get-AppxPackage: a $($candidate.GetType().FullName): '$candidate'"
            $location = [string]$candidate.InstallLocation
            if ($location) {
                Set-State 'location' $location
                Set-State 'full' ([string]$candidate.PackageFullName)
                Set-State 'family' ([string]$candidate.PackageFamilyName)
                Set-State 'version' ([string]$candidate.Version)
                return $true
            }
        }
    } catch {
        Write-Host "Get-AppxPackage failed: $($_.Exception.Message)"
    }
    return $false
}

switch ($Step) {

    # --- Inner steps: run inside the package or as an ordinary program ---

    'inner-regsvr32' {
        $lines = @("token: $(Get-Token)")
        try {
            $code = Invoke-Regsvr32 '64' @('/s', ('"' + $Dll + '"'))
            $lines += "regsvr32 exit code $code"
        } catch {
            $lines += "regsvr32 could not be started: $($_.Exception.Message)"
        }
        $lines += "registration seen from here: $(Get-Registration)"
        Write-Answer $lines
        exit 0
    }

    'inner-profile' {
        $lines = @("token: $(Get-Token)")
        try {
            Use-Native
            $hr = [MsixExperiment.Native]::Profile($true)
            $lines += ('RegisterProfile: 0x{0:x8}' -f $hr)
        } catch {
            $lines += "RegisterProfile could not be called: $($_.Exception.Message)"
        }
        $lines += "registration seen from here: $(Get-Registration)"
        Write-Answer $lines
        exit 0
    }

    'inner-create' {
        $lines = @("token: $(Get-Token)")
        try {
            Use-Native
            $lines += "CoCreateInstance in process: $([MsixExperiment.Native]::CreateInProcess($Clsid))"
        } catch {
            $lines += "CoCreateInstance could not be called: $($_.Exception.Message)"
        }
        Write-Answer $lines
        exit 0
    }

    # Loads the DLL and keeps it loaded, as a running application does.
    'inner-hold' {
        Use-Native
        $handle = [MsixExperiment.Native]::LoadLibraryW($Dll)
        if ($handle -eq [IntPtr]::Zero) {
            Write-Answer @("LoadLibrary failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())")
            exit 1
        }
        Write-Answer @("holding $([MsixExperiment.Native]::LoadedFrom('tsubame_tsf.dll')) in pid $PID")
        Start-Sleep -Seconds 1800
        exit 0
    }

    # --- Outer steps, in the order the workflow runs them ---

    'prepare' {
        New-Item -ItemType Directory -Force -Path $Work, $Evidence, $Shared | Out-Null
        # Ordinary programs and the package's processes leave answers here.
        icacls $Shared /grant '*S-1-5-32-545:(OI)(CI)M' | Out-Null
        $makeappx = Find-SdkTool 'makeappx.exe'
        $signtool = Find-SdkTool 'signtool.exe'
        Note 'tools' "makeappx $((Get-Item $makeappx).VersionInfo.FileVersion), signtool $((Get-Item $signtool).VersionInfo.FileVersion) (Windows SDK on the runner)"
        $os = Get-CimInstance Win32_OperatingSystem
        Note 'system' "$($os.Caption) $($os.Version) build $($os.BuildNumber)"

        foreach ($version in '1.0.0.0', '1.0.1.0') {
            $layout = Join-Path $Work "layout-$version"
            if (Test-Path -LiteralPath $layout) { Remove-Item -LiteralPath $layout -Recurse -Force }
            New-Item -ItemType Directory -Force -Path $layout | Out-Null
            Get-ChildItem -LiteralPath $Package -Force | Where-Object { $_.Name -ne 'unsupported' } |
                ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination $layout -Recurse -Force }
            if ($Model -and (Test-Path -LiteralPath $Model)) {
                New-Item -ItemType Directory -Force -Path (Join-Path $layout 'models') | Out-Null
                Copy-Item -Path (Join-Path $Model '*.gguf') -Destination (Join-Path $layout 'models')
            }
            New-Item -ItemType Directory -Force -Path (Join-Path $layout 'assets') | Out-Null
            New-Png (Join-Path $layout 'assets\44.png') 44
            New-Png (Join-Path $layout 'assets\150.png') 150
            New-Png (Join-Path $layout 'assets\store.png') 50
            Write-Manifest $layout $version
            $msix = Join-Path $Work "tsubame-$version.msix"
            $output = Invoke-Tool $makeappx @('pack', '/o', '/d', $layout, '/p', $msix)
            if ($script:ToolCode) { Write-Host $output; throw "makeappx failed for $version" }
            Note 'pack' "$version packed: $([math]::Round((Get-Item $msix).Length / 1MB, 1)) MB, model inside: $([bool]($Model -and (Test-Path -LiteralPath $Model)))"
        }

        # The test certificate: made here, trusted on this machine only, for
        # the length of the job.
        $certificate = New-SelfSignedCertificate -Type Custom -Subject $Publisher -KeyUsage DigitalSignature `
            -FriendlyName 'tsubame MSIX experiment (CI only)' -CertStoreLocation 'Cert:\CurrentUser\My' `
            -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}') -NotAfter (Get-Date).AddDays(1)
        Set-State 'thumbprint' $certificate.Thumbprint
        $public = Join-Path $Work 'test.cer'
        Export-Certificate -Cert $certificate -FilePath $public | Out-Null
        foreach ($store in 'Cert:\LocalMachine\TrustedPeople', 'Cert:\LocalMachine\Root') {
            Import-Certificate -FilePath $public -CertStoreLocation $store | Out-Null
        }
        foreach ($version in '1.0.0.0', '1.0.1.0') {
            $msix = Join-Path $Work "tsubame-$version.msix"
            $output = Invoke-Tool $signtool @('sign', '/fd', 'SHA256', '/sha1', $certificate.Thumbprint, '/s', 'My', $msix)
            if ($script:ToolCode) { Write-Host $output; throw "signtool failed for $version" }
        }
        Note 'sign' 'both packages signed with the job-made test certificate, trusted on this runner only'
        exit 0
    }

    'install' {
        try {
            Add-AppxPackage -Path (Join-Path $Work 'tsubame-1.0.0.0.msix')
            Note 'install' 'Add-AppxPackage 1.0.0.0: installed'
        } catch {
            Note 'install' "Add-AppxPackage 1.0.0.0 failed: $($_.Exception.Message)"
            exit 1
        }
        $found = @(Find-ExperimentPackage)
        Write-Host "the lookup's output: $(($found | ForEach-Object { "[$($_.GetType().Name)] $_" }) -join ' / ')"
        if (-not (Get-State 'location')) {
            Note 'install' 'installed, but neither the package manager nor Get-AppxPackage lists it: nothing below can be observed'
            exit 1
        }
        Note 'install' "location $(Get-State 'location'); family $(Get-State 'family'); version $(Get-State 'version')"
        $location = Get-State 'location'
        Note 'acl/folder' (Get-AclText $location)
        Note 'acl/x64-dll' (Get-AclText (Join-Path $location 'x64\tsubame_tsf.dll'))
        # icacls leaves out the conditions of conditional entries; the SDDL has them.
        Note 'acl/x64-dll-sddl' ((Get-Acl -LiteralPath (Join-Path $location 'x64\tsubame_tsf.dll')).Sddl)
        Note 'acl/x86-dll' (Get-AclText (Join-Path $location 'x86\tsubame_tsf.dll'))
        Note 'acl/host' (Get-AclText (Join-Path $location 'tsubame-host.exe'))
        Note 'acl/infer' (Get-AclText (Join-Path $location 'tsubame-infer.exe'))
        Note 'acl/windowsapps' (Get-AclText (Split-Path $location -Parent))

        # Where the declared COM class went: the real registry, or a catalog
        # of the package's own.
        Note 'com/registry' "after installing, before anything registered: $(Get-Registration)"
        $catalog = "$(cmd /c "reg query HKCR\PackagedCom /s /f $($Clsid.Trim('{}')) 2>&1" | Out-String)".Trim() -replace '\s*\r?\n\s*', ' | '
        Note 'com/catalog' "HKCR\PackagedCom, keys naming the class: $catalog"

        # Can a process outside the package create the declared class in
        # process? Elevated (this shell), and as an ordinary program.
        $answer = Join-Path $Shared 'create-elevated.txt'
        & $PowerShellExe -NoProfile -ExecutionPolicy Bypass -File $Self -Step inner-create -Out $answer | Out-Null
        Note 'com/create-elevated' (Read-Answer $answer)
        $answer = Join-Path $Shared 'create-ordinary.txt'
        $launch = Invoke-Ordinary $PowerShellExe @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Self, '-Step', 'inner-create', '-Out', $answer)
        Note 'com/create-ordinary' (Read-Answer $answer $launch)
        Note 'com/create-in-package' (Invoke-InPackage 'inner-create' 'create-in-package')
        exit 0
    }

    # What code in the package can do to register the text service: what a
    # package installed from the Store could do at its first start.
    'register-inside' {
        $location = Get-State 'location'
        $dll = Join-Path $location 'x64\tsubame_tsf.dll'
        # Whether a command runs inside the package at all: a file written by
        # cmd and by PowerShell, as each application of the package, and
        # what Windows logged about it.
        $since = Get-Date
        $family = Get-State 'family'
        foreach ($case in @(@{ Tag = 'cmd-as-settings'; App = 'settings'; Command = "$env:SystemRoot\System32\cmd.exe"; File = 'inside-cmd-settings.txt' },
                @{ Tag = 'cmd-as-host'; App = 'host'; Command = "$env:SystemRoot\System32\cmd.exe"; File = 'inside-cmd-host.txt' },
                @{ Tag = 'powershell-as-settings'; App = 'settings'; Command = $PowerShellExe; File = 'inside-ps-settings.txt' })) {
            $file = Join-Path $Shared $case.File
            Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue
            if ($case.Command -eq $PowerShellExe) {
                $arguments = "-NoProfile -Command Set-Content -LiteralPath '$file' -Value inside"
            } else {
                $arguments = "/c echo inside> `"$file`""
            }
            $command = "Invoke-CommandInDesktopPackage -PackageFamilyName '$family' -AppId $($case.App) -Command '$($case.Command)' -Args '$($arguments -replace "'", "''")'"
            $launch = Invoke-PowerShell $command
            Start-Sleep -Seconds 5
            Note "inside/$($case.Tag)" "the file written from inside is there: $(Test-Path -LiteralPath $file); the launch said: $("$launch".Trim() -replace '\s*\r?\n\s*', ' | ')"
        }
        foreach ($log in 'Microsoft-Windows-AppModel-Runtime/Admin', 'Microsoft-Windows-AppXDeploymentServer/Operational') {
            $events = @(Get-WinEvent -FilterHashtable @{ LogName = $log; StartTime = $since } -ErrorAction SilentlyContinue |
                Where-Object { $_.Level -le 3 } | Select-Object -First 8)
            foreach ($entry in $events) {
                $message = "$($entry.Message)" -replace '\s+', ' '
                if ($env:COMPUTERNAME) { $message = $message.Replace($env:COMPUTERNAME, '%COMPUTERNAME%') }
                Note 'inside/events' "$($log.Split('-')[2]) $($entry.Id): $message"
            }
            if ($events.Count -eq 0) { Note 'inside/events' "${log}: no warning or error" }
        }
        foreach ($case in @(@{ Tag = 'regsvr32-in-package-ordinary'; Inner = 'inner-regsvr32'; Ordinary = $true },
                @{ Tag = 'profile-in-package-ordinary'; Inner = 'inner-profile'; Ordinary = $true },
                @{ Tag = 'regsvr32-in-package-elevated'; Inner = 'inner-regsvr32'; Ordinary = $false },
                @{ Tag = 'profile-in-package-elevated'; Inner = 'inner-profile'; Ordinary = $false })) {
            Clear-Registration
            $inside = Invoke-InPackage $case.Inner $case.Tag -Ordinary:$case.Ordinary -DllPath $dll
            Note "register/$($case.Tag)" "inside: $inside"
            Note "register/$($case.Tag)" "the real registry afterwards: $(Get-Registration)"
        }
        # The same as an ordinary program outside any package: what any
        # first-run code without elevation could do.
        Clear-Registration
        $answer = Join-Path $Shared 'profile-ordinary.txt'
        $launch = Invoke-Ordinary $PowerShellExe @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Self, '-Step', 'inner-profile', '-Out', $answer)
        Note 'register/profile-ordinary' (Read-Answer $answer $launch)
        Note 'register/profile-ordinary' "the real registry afterwards: $(Get-Registration)"
        Clear-Registration
        exit 0
    }

    # The registration install.ps1 does (elevated regsvr32, from outside
    # the package) pointed at the package's files, so that everything after
    # it can see what loading from the package's folder does.
    'register-classic' {
        $location = Get-State 'location'
        Clear-Registration
        Note 'classic/regsvr32' (Register-Classic $location)
        Note 'classic/registry' (Get-Registration)
        # The probe itself runs from %ProgramFiles%, as in the ordinary CI
        # job, so that an AppContainer can start it: only the text service,
        # the host and the inference program come from the package.
        $probeDir = Join-Path $env:ProgramFiles 'tsubame-probe'
        New-Item -ItemType Directory -Force -Path $probeDir, (Join-Path $probeDir 'x86') | Out-Null
        Copy-Item -Path (Join-Path $Package 'tools\*.exe') -Destination $probeDir -Force
        Copy-Item -Path (Join-Path $Package 'tools\x86\*.exe') -Destination (Join-Path $probeDir 'x86') -Force
        New-Item -Path 'HKCU:\Software\tsubame' -Force | Out-Null
        New-ItemProperty -Path 'HKCU:\Software\tsubame' -Name 'WelcomeShown' -PropertyType DWord -Value 1 -Force | Out-Null
        Stop-Hosts
        exit 0
    }

    # The probe's runs of the ordinary CI job, against the text service,
    # host and inference program in the package's folder: an ordinary
    # program, an AppContainer, low integrity, elevated 64-bit and 32-bit.
    'probes' {
        $location = Get-State 'location'
        $hostExe = Join-Path $location 'tsubame-host.exe'
        foreach ($run in @(@{ Label = 'medium'; Arguments = @('run', '--integrity', 'medium', '--host', $hostExe, '--screenshot', (Join-Path $Evidence 'medium.bmp')) },
                @{ Label = 'appcontainer'; Arguments = @('sandboxed', '--as', 'appcontainer', '--integrity', 'medium', '--host', $hostExe) },
                @{ Label = 'low'; Arguments = @('sandboxed', '--as', 'low', '--integrity', 'medium', '--host', $hostExe) },
                @{ Label = 'x64-elevated'; Arguments = @('run', '--host', $hostExe) },
                @{ Label = 'x86-elevated'; Arguments = @('run', '--host', $hostExe); X86 = $true })) {
            $result = Invoke-Probe $run.Label $run.Arguments -X86:([bool]$run['X86'])
            Show-Probe "probe/$($run.Label)" $result
        }
        exit 0
    }

    # After the probe runs: which processes run from where, with which
    # identity; where the user's data went; whether the inference program
    # runs from the package.
    'after-probes' {
        $location = Get-State 'location'
        $family = Get-State 'family'
        foreach ($line in Get-Processes) { Note 'processes' $line }
        $real = Join-Path $env:LOCALAPPDATA 'tsubame'
        $virtual = Join-Path $env:LOCALAPPDATA "Packages\$family\LocalCache\Local\tsubame"
        foreach ($dir in $real, $virtual) {
            if (Test-Path -LiteralPath $dir) {
                $files = @(Get-ChildItem -LiteralPath $dir -Recurse -File -Force | ForEach-Object { "$($_.Name) $($_.LastWriteTime.ToString('HH:mm:ss'))" })
                Note 'user-data' "$dir exists: $($files -join ', ')"
            } else {
                Note 'user-data' "$dir does not exist"
            }
        }
        $ErrorActionPreference = 'Continue'
        $ready = $false
        $answer = ''
        # Asked as an ordinary program: the host the probe started runs at
        # medium integrity, and an elevated client would look for another.
        foreach ($try in 1..40) {
            $answer = Invoke-Ordinary (Join-Path $location 'tsubame-host.exe') @('status')
            if ($answer -match 'neural lane\s+ready') { $ready = $true; break }
            Start-Sleep -Seconds 1
        }
        $lane = @($answer -split "`r?`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ } | Select-Object -First 25)
        Note 'neural' "ready: $ready; status: $($lane -join ' | ')"
        foreach ($line in Get-Processes) { Note 'processes/after-status' $line }
        exit 0
    }

    # The engine host started as the package's own application (with the
    # package's identity), as a startup task would start it: where does
    # the user's data go then?
    'identity-host' {
        $location = Get-State 'location'
        $family = Get-State 'family'
        Stop-Hosts
        $hostExe = Join-Path $location 'tsubame-host.exe'
        $dict = Join-Path $location 'tsubame.dic'
        $command = "Invoke-CommandInDesktopPackage -PackageFamilyName '$family' -AppId host -Command '$hostExe' -Args 'serve --dict `"$dict`" --quiet'"
        $launch = Invoke-PowerShell $command -Ordinary
        Start-Sleep -Seconds 5
        foreach ($line in Get-Processes) { Note 'identity-host' $line }
        if ("$launch".Trim()) { Note 'identity-host' "launch said: $("$launch".Trim() -replace '\s*\r?\n\s*', ' | ')" }
        # A word added through it, by an ordinary program.
        $reading = -join ([char]0x3066, [char]0x3059, [char]0x3068, [char]0x304F)
        $cli = Join-Path $Package 'tools\tsubame.exe'
        $added = Invoke-Ordinary $cli @('userdict', 'add', $reading, 'msixprobe')
        Note 'identity-host' "userdict add: $("$added".Trim() -replace '\s*\r?\n\s*', ' | ')"
        Start-Sleep -Seconds 2
        $real = Join-Path $env:LOCALAPPDATA 'tsubame'
        $virtual = Join-Path $env:LOCALAPPDATA "Packages\$family\LocalCache\Local\tsubame"
        foreach ($dir in $real, $virtual) {
            if (Test-Path -LiteralPath $dir) {
                $files = @(Get-ChildItem -LiteralPath $dir -Recurse -File -Force | ForEach-Object { "$($_.Name) $($_.LastWriteTime.ToString('HH:mm:ss'))" })
                Note 'identity-host/user-data' "$dir exists: $($files -join ', ')"
            } else {
                Note 'identity-host/user-data' "$dir does not exist"
            }
        }
        $removed = Invoke-Ordinary $cli @('userdict', 'remove', $reading, 'msixprobe')
        Note 'identity-host' "userdict remove: $("$removed".Trim() -replace '\s*\r?\n\s*', ' | ')"
        Stop-Hosts
        exit 0
    }

    # Only the package's own declaration of the COM class, with the text
    # service's profile registered: does the framework find the DLL?
    'com-only' {
        $location = Get-State 'location'
        Clear-Registration
        Note 'com-only/regsvr32' (Register-Classic $location)
        foreach ($key in "HKLM:\SOFTWARE\Classes\CLSID\$Clsid", "HKLM:\SOFTWARE\WOW6432Node\Classes\CLSID\$Clsid") {
            if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key -Recurse -Force }
        }
        Note 'com-only/registry' (Get-Registration)
        Stop-Hosts
        $result = Invoke-Probe 'com-only' @('run', '--integrity', 'medium', '--host', (Join-Path $location 'tsubame-host.exe'))
        Show-Probe 'com-only/probe' $result
        Stop-Hosts
        Clear-Registration
        Note 'com-only/restore' (Register-Classic $location)
        exit 0
    }

    # A registration of the current user's only (HKCU), as code without
    # elevation could write it: does the framework use it?
    'user-only' {
        $location = Get-State 'location'
        Clear-Registration
        [void](Register-Classic $location)
        foreach ($pair in @(@("HKLM\SOFTWARE\Classes\CLSID\$Clsid", "HKCU\Software\Classes\CLSID\$Clsid"),
                @("HKLM\SOFTWARE\Microsoft\CTF\TIP\$Clsid", "HKCU\Software\Microsoft\CTF\TIP\$Clsid"))) {
            $file = Join-Path $Work 'copy.reg'
            Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue
            cmd /c "reg export `"$($pair[0])`" `"$file`" /y /reg:64 >nul 2>&1"
            if (-not (Test-Path -LiteralPath $file)) { Note 'user-only' "nothing to copy at $($pair[0])"; continue }
            $text = [IO.File]::ReadAllText($file)
            $text = [regex]::Replace($text, [regex]::Escape('[HKEY_LOCAL_MACHINE\' + $pair[0].Substring(5)),
                ('[HKEY_CURRENT_USER\' + $pair[1].Substring(5)).Replace('$', '$$'), 'IgnoreCase')
            [IO.File]::WriteAllText($file, $text, [Text.Encoding]::Unicode)
            cmd /c "reg import `"$file`" >nul 2>&1"
        }
        foreach ($key in @("HKLM:\SOFTWARE\Classes\CLSID\$Clsid", "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$Clsid",
                "HKLM:\SOFTWARE\WOW6432Node\Classes\CLSID\$Clsid", "HKLM:\SOFTWARE\WOW6432Node\Microsoft\CTF\TIP\$Clsid")) {
            if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key -Recurse -Force }
        }
        Note 'user-only/registry' (Get-Registration)
        Stop-Hosts
        $result = Invoke-Probe 'user-only' @('run', '--integrity', 'medium', '--host', (Join-Path $location 'tsubame-host.exe'))
        Show-Probe 'user-only/probe' $result
        Stop-Hosts
        Clear-Registration
        Note 'user-only/restore' (Register-Classic $location)
        exit 0
    }

    # An update of the package while a program has the text service's DLL
    # loaded.
    'update' {
        $old = Get-State 'location'
        $oldFull = Get-State 'full'
        $dll = Join-Path $old 'x64\tsubame_tsf.dll'
        $answer = Join-Path $Shared 'hold.txt'
        Remove-Item -LiteralPath $answer -Force -ErrorAction SilentlyContinue
        $holder = Start-Process -FilePath $PowerShellExe -WindowStyle Hidden -PassThru -ArgumentList @(
            '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ('"' + $Self + '"'), '-Step', 'inner-hold',
            '-Out', ('"' + $answer + '"'), '-Dll', ('"' + $dll + '"'))
        foreach ($try in 1..30) { if (Test-Path -LiteralPath $answer) { break }; Start-Sleep -Seconds 1 }
        Note 'update/holder' ((Get-Content -LiteralPath $answer -ErrorAction SilentlyContinue | Select-Object -First 1) -join '')
        Note 'update/before' "registered: $(Get-Registration)"
        # The engine host of the old version runs, started from the
        # package's folder (which gives it the package's identity): the
        # program of the package that holds files of the old version.
        $engine = Start-Process -FilePath (Join-Path $old 'tsubame-host.exe') -PassThru -WindowStyle Hidden `
            -ArgumentList @('serve', '--dict', ('"' + (Join-Path $old 'tsubame.dic') + '"'), '--quiet')
        Start-Sleep -Seconds 3
        foreach ($line in Get-Processes) { Note 'update/before' $line }
        $watch = [Diagnostics.Stopwatch]::StartNew()
        try {
            Add-AppxPackage -Path (Join-Path $Work 'tsubame-1.0.1.0.msix')
            Note 'update/install' "Add-AppxPackage 1.0.1.0 (no options) while the DLL is loaded: installed in $([math]::Round($watch.Elapsed.TotalSeconds, 1)) s"
        } catch {
            Note 'update/install' "Add-AppxPackage 1.0.1.0 (no options) failed after $([math]::Round($watch.Elapsed.TotalSeconds, 1)) s: $($_.Exception.Message -replace '\s*\r?\n\s*', ' | ')"
            try {
                Add-AppxPackage -Path (Join-Path $Work 'tsubame-1.0.1.0.msix') -ForceApplicationShutdown
                Note 'update/install' 'Add-AppxPackage 1.0.1.0 -ForceApplicationShutdown: installed'
            } catch {
                Note 'update/install' "Add-AppxPackage 1.0.1.0 -ForceApplicationShutdown failed: $($_.Exception.Message -replace '\s*\r?\n\s*', ' | ')"
            }
        }
        [void](Find-ExperimentPackage)
        $new = Get-State 'location'
        Note 'update/after' "installed version $(Get-State 'version') at $new"
        Note 'update/after' "the old folder is still there: $(Test-Path -LiteralPath $old); the holder is alive: $(-not $holder.HasExited); the old version's host still runs: $(-not $engine.HasExited)"
        foreach ($line in Get-Processes) { Note 'update/after' $line }
        Note 'update/after' "registered: $(Get-Registration); the file the registration names exists: $(Test-Path -LiteralPath $dll)"
        $catalog = "$(cmd /c "reg query HKCR\PackagedCom /s /f $($Clsid.Trim('{}')) 2>&1" | Out-String)".Trim() -replace '\s*\r?\n\s*', ' | '
        Note 'update/catalog' $catalog
        # A program started after the update.
        Stop-Hosts
        $result = Invoke-Probe 'after-update' @('run', '--integrity', 'medium', '--host', (Join-Path $new 'tsubame-host.exe'))
        Show-Probe 'update/probe' $result
        foreach ($line in Get-Processes) { Note 'update/processes' $line }
        # The holder ends, as the application would be closed.
        try { $holder | Stop-Process -Force; [void]$holder.WaitForExit(5000) } catch { }
        Start-Sleep -Seconds 10
        Note 'update/holder-closed' "the old folder is still there 10 s after the holder ended: $(Test-Path -LiteralPath $old)"
        Stop-Hosts
        Start-Sleep -Seconds 20
        Note 'update/holder-closed' "and 30 s after, with no host running: $(Test-Path -LiteralPath $old)"
        Set-State 'old' $old
        exit 0
    }

    'uninstall' {
        $location = Get-State 'location'
        $family = Get-State 'family'
        $full = Get-State 'full'
        $old = Get-State 'old'
        # A host from the package runs, as it would on a user's machine.
        Clear-Registration
        [void](Register-Classic $location)
        $hostProcess = Start-Process -FilePath (Join-Path $location 'tsubame-host.exe') -ArgumentList @('serve', '--dict', ('"' + (Join-Path $location 'tsubame.dic') + '"'), '--quiet') -PassThru
        Start-Sleep -Seconds 3
        try {
            Remove-AppxPackage -Package $full
            Note 'uninstall' 'Remove-AppxPackage: removed'
        } catch {
            Note 'uninstall' "Remove-AppxPackage failed: $($_.Exception.Message -replace '\s*\r?\n\s*', ' | ')"
        }
        Note 'uninstall' "the host started from the package is still running: $(-not $hostProcess.HasExited)"
        [void](Find-ExperimentPackage)
        Note 'uninstall' "the package is still listed: $([bool](Get-State 'full'))"
        Note 'uninstall/left' "install folder $location there: $(Test-Path -LiteralPath $location); the older version's folder there: $(if ($old) { Test-Path -LiteralPath $old } else { 'n/a' })"
        Note 'uninstall/left' "registration (made by regsvr32, outside the package): $(Get-Registration)"
        $catalog = "$(cmd /c "reg query HKCR\PackagedCom /s /f $($Clsid.Trim('{}')) 2>&1" | Out-String)".Trim() -replace '\s*\r?\n\s*', ' | '
        Note 'uninstall/left' "packaged COM catalog: $catalog"
        Note 'uninstall/left' "%LOCALAPPDATA%\Packages\$family there: $(Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA "Packages\$family"))"
        Note 'uninstall/left' "%LOCALAPPDATA%\tsubame there: $(Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA 'tsubame'))"
        try { $hostProcess | Stop-Process -Force; [void]$hostProcess.WaitForExit(5000) } catch { }
        Stop-Hosts
        Start-Sleep -Seconds 15
        Note 'uninstall/left' "15 s after the host ended: install folder there: $(Test-Path -LiteralPath $location)"
        exit 0
    }

    'cleanup' {
        $thumbprint = Get-State 'thumbprint'
        if ($thumbprint) {
            foreach ($store in 'Cert:\CurrentUser\My', 'Cert:\LocalMachine\TrustedPeople', 'Cert:\LocalMachine\Root') {
                Get-ChildItem $store | Where-Object { $_.Thumbprint -eq $thumbprint } | Remove-Item -Force -ErrorAction SilentlyContinue
            }
        }
        Remove-Item -LiteralPath (Join-Path $Work 'test.cer') -Force -ErrorAction SilentlyContinue
        $left = @(foreach ($store in 'Cert:\CurrentUser\My', 'Cert:\LocalMachine\TrustedPeople', 'Cert:\LocalMachine\Root') {
            Get-ChildItem $store | Where-Object { $_.Subject -eq $Publisher }
        })
        Write-Host "test certificates left in the stores: $($left.Count)"
        [void](Find-ExperimentPackage)
        if (Get-State 'full') { try { Remove-AppxPackage -Package (Get-State 'full') } catch { } }
        Clear-Registration
        exit 0
    }

    default {
        Write-Host "unknown step: $Step"
        exit 2
    }
}
