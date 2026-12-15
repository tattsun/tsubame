# Builds tsubame's Windows installer, one MSI package, from a staged
# package directory (dist\tsubame-windows, as CI stages it) and the custom
# actions DLL (packaging/windows/setup). See docs/installer.md.
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-installer.ps1 `
#         -Package dist\tsubame-windows `
#         -SetupDll target\x86_64-pc-windows-msvc\release\tsubame_setup.dll `
#         -Output dist\tsubame.msi
#
#     -Model <file>       the model to include, as models\<name>.gguf; its
#                         size and SHA-256 must be those in models.lock.
#                         Without it the package has no model (test builds).
#     -Version <a.b.c>    default: the workspace version in Cargo.toml
#     -Manufacturer <n>   the publisher shown in Settings > Apps
#     -Compression <l>    none, low, medium, high (default) or mszip
#     -Work <dir>         scratch directory (default: under the output's)
#     -WixPackage <file>  the WiX Toolset package, already downloaded; it
#                         is checked against the pinned SHA-256 all the same
#
# The build tool is WiX Toolset 5.0.2, the NuGet package "wix" (the .NET
# tool), downloaded from nuget.org and checked against the SHA-256 below
# before anything in it runs. It runs here only; nothing of it is in the
# package (no WiX extension is used, and the tables of custom actions and
# binaries are checked at the end for exactly that). Needs the .NET
# runtime 6 or later (GitHub's Windows runners have it).
#
# Keep this file ASCII-only (see packaging/windows/install.ps1).

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Package,
    [Parameter(Mandatory = $true)][string]$SetupDll,
    [Parameter(Mandatory = $true)][string]$Output,
    [string]$Model = '',
    [string]$Version = '',
    [string]$Manufacturer = 'tsubame',
    [ValidateSet('none', 'low', 'medium', 'high', 'mszip')][string]$Compression = 'high',
    [string]$Work = '',
    [string]$WixPackage = ''
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

# The pinned build tool. The SHA-256 is of the .nupkg file as nuget.org
# serves it; nuget.org's own record of the package (its SHA-512, in the
# registration) was compared with the same file when this was pinned. The
# package names its source: github.com/wixtoolset/wix, commit
# aa65968c419420d32e3e1b647aea0082f5ca5b78. License: MS-RL.
$WixVersion = '5.0.2'
$WixUrl = "https://api.nuget.org/v3-flatcontainer/wix/$WixVersion/wix.$WixVersion.nupkg"
$WixSha256 = 'f30ef0c74e2a986126539c5780be93ac24e8136eaf723b1937b26272703ae173'

# What the staged package has that the installer does not install: the
# scripts that install and uninstall without it, the readme that explains
# them, the test probes (CI and testers take them from the staged package:
# a test tool that runs elevated has no place on a daily-use machine,
# second security review, N1), and the ARM64 text service (not supported
# yet). The command-line tool in tools\ is installed.
$NotInstalled = @('install.ps1', 'uninstall.ps1', 'README.txt',
    'tools\tsubame-tsf-probe.exe', 'tools\x86\tsubame-tsf-probe.exe')
$NotInstalledDirs = @('unsupported')

# Files the installer definition refers to by Id.
$KnownIds = @{
    'x64\tsubame_tsf.dll' = 'TipX64'
    'x86\tsubame_tsf.dll' = 'TipX86'
    'tsubame-host.exe'    = 'HostExe'
    'tsubame-settings.exe' = 'SettingsExe'
    'tsubame.dic'         = 'Dictionary'
    'tsubame-update.exe'  = 'UpdateExe'
}

function Fail([string]$Message) {
    Write-Host "error: $Message" -ForegroundColor Red
    exit 1
}

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# A stable identifier for a relative path: the same file gets the same Ids
# in every build.
function Get-Id([string]$Prefix, [string]$Relative) {
    $sha = New-Object System.Security.Cryptography.SHA1Managed
    $bytes = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($Relative.ToLowerInvariant()))
    return $Prefix + (-join ($bytes[0..11] | ForEach-Object { $_.ToString('x2') }))
}

function Get-Xml([string]$Text) {
    return [Security.SecurityElement]::Escape($Text)
}

$root = Split-Path -Parent $PSScriptRoot
$Package = (Resolve-Path -LiteralPath $Package).Path
$SetupDll = (Resolve-Path -LiteralPath $SetupDll).Path
$Output = [IO.Path]::GetFullPath($Output)
if (-not $Work) { $Work = Join-Path (Split-Path -Parent $Output) 'installer-work' }
$Work = [IO.Path]::GetFullPath($Work)
$definition = Join-Path $root 'packaging\windows\installer\tsubame.wxs'
$pages = Join-Path $root 'packaging\windows\installer\pages.wxs'
# tsubame's icon, for Settings > Apps and the shortcuts (scripts/make-icon.py
# draws it; the programs in the package carry the same).
$icon = Join-Path $root 'packaging\windows\icon\tsubame.ico'
if (-not (Test-Path -LiteralPath $icon)) { Fail 'packaging\windows\icon\tsubame.ico is missing' }

if (-not $Version) {
    $inWorkspace = $false
    foreach ($line in Get-Content -LiteralPath (Join-Path $root 'Cargo.toml')) {
        if ($line -match '^\[') { $inWorkspace = ($line.Trim() -eq '[workspace.package]') }
        if ($inWorkspace -and $line -match '^version\s*=\s*"([^"]+)"') { $Version = $Matches[1]; break }
    }
}
# Windows Installer compares the first three numbers only, each limited.
if ($Version -notmatch '^(\d+)\.(\d+)\.(\d+)$' -or [int]$Matches[1] -gt 255 -or [int]$Matches[2] -gt 255 -or
        [int]$Matches[3] -gt 65535) {
    Fail "not a version Windows Installer can compare: '$Version' (three numbers, at most 255.255.65535)"
}

foreach ($relative in $KnownIds.Keys) {
    if (-not (Test-Path -LiteralPath (Join-Path $Package $relative))) { Fail "the package has no $relative" }
}

# The files to install, relative to the package directory.
$files = @()
foreach ($item in @(Get-ChildItem -LiteralPath $Package -Recurse -File -Force)) {
    $relative = $item.FullName.Substring($Package.Length).TrimStart('\')
    $top = $relative.Split('\')[0]
    if ($NotInstalled -contains $relative -or $NotInstalledDirs -contains $top) { continue }
    if ($item.Name -like '*.gguf') { Fail "a model file is in the package: $relative (pass a model with -Model)" }
    $files += New-Object PSObject -Property @{ Relative = $relative; Source = $item.FullName }
}

# The model, checked against the lock file of the package before it goes in.
if ($Model) {
    $Model = (Resolve-Path -LiteralPath $Model).Path
    $lock = Join-Path $Package 'models.lock'
    $entry = $null
    foreach ($line in Get-Content -LiteralPath $lock) {
        $text = $line.Trim()
        if ($text -eq '' -or $text.StartsWith('#')) { continue }
        $fields = @($text -split '\s+')
        if ($fields.Count -eq 5) { $entry = $fields; break }
    }
    if (-not $entry) { Fail "models.lock names no model" }
    $size = (Get-Item -LiteralPath $Model).Length
    if ($size -ne [int64]$entry[2]) { Fail "the model has $size bytes; models.lock says $($entry[2])" }
    $sum = Get-Sha256 $Model
    if ($sum -ne $entry[3].ToLowerInvariant()) { Fail "the model's SHA-256 is $sum; models.lock says $($entry[3])" }
    $files += New-Object PSObject -Property @{ Relative = "models\$($entry[0]).gguf"; Source = $Model }
    Write-Host "model: $($entry[0]) ($size bytes, SHA-256 $sum)"
} else {
    Write-Host 'model: none (the installed tsubame converts with its dictionary until one is fetched)'
}

New-Item -ItemType Directory -Force -Path $Work | Out-Null

# The licence page's text, one RTF file per language: the words in
# packaging\windows\installer\licence-<language>.txt, then the MIT and
# Apache licences as the package installs them. The lines of a paragraph
# are joined (the page wraps them). Every character outside ASCII is an RTF
# \u escape, so the text means the same whatever the package's code page,
# and so are the square brackets, which Windows Installer would otherwise
# take for property names in the control's text.
function Get-Paragraphs([string]$Text) {
    $paragraphs = @()
    $current = @()
    foreach ($line in ($Text -replace "`r", '').Split("`n")) {
        if ($line.Trim() -eq '') {
            if ($current.Count) { $paragraphs += ($current -join ' '); $current = @() }
        } else {
            $current += $line.Trim()
        }
    }
    if ($current.Count) { $paragraphs += ($current -join ' ') }
    return , $paragraphs
}
function ConvertTo-Rtf([string[]]$Paragraphs, [string]$Font) {
    $out = New-Object System.Text.StringBuilder
    [void]$out.Append('{\rtf1\ansi\deff0\uc1{\fonttbl{\f0\fnil ').Append($Font).Append(';}}\f0\fs18 ')
    foreach ($paragraph in $Paragraphs) {
        foreach ($c in $paragraph.ToCharArray()) {
            $code = [int]$c
            if ($c -eq '\' -or $c -eq '{' -or $c -eq '}') {
                [void]$out.Append('\').Append($c)
            } elseif ($code -ge 32 -and $code -lt 127 -and $c -ne '[' -and $c -ne ']') {
                [void]$out.Append($c)
            } else {
                if ($code -gt 32767) { $code -= 65536 }
                [void]$out.Append('\u').Append($code).Append('?')
            }
        }
        [void]$out.Append("\par\par`r`n")
    }
    [void]$out.Append('}')
    return $out.ToString()
}
$licences = @()
foreach ($name in 'LICENSE-MIT', 'LICENSE-APACHE') {
    $path = Join-Path $Package "licenses\$name"
    if (-not (Test-Path -LiteralPath $path)) { Fail "the package has no licenses\$name" }
    $licences += , (Get-Paragraphs ([IO.File]::ReadAllText($path, [Text.Encoding]::UTF8)))
}
$licenceRtf = @{}
foreach ($language in 'ja', 'en') {
    $words = Join-Path $root "packaging\windows\installer\licence-$language.txt"
    $paragraphs = @(Get-Paragraphs ([IO.File]::ReadAllText($words, [Text.Encoding]::UTF8)))
    foreach ($licence in $licences) { $paragraphs += '----------'; $paragraphs += $licence }
    $font = 'Segoe UI'
    if ($language -eq 'ja') { $font = 'Yu Gothic UI' }
    $licenceRtf[$language] = Join-Path $Work "licence-$language.rtf"
    [IO.File]::WriteAllText($licenceRtf[$language], (ConvertTo-Rtf $paragraphs $font), (New-Object System.Text.ASCIIEncoding))
}

# The updater's scheduled task (update-task.xml, registered by the package
# with schtasks.exe): what it runs, as whom and who may run it, checked
# here; then written in UTF-16 with a byte order mark, the encoding of
# Windows' own task files, so that schtasks.exe has no doubt about it. The
# task names the updater by its path in the installation directory.
if (-not (Test-Path -LiteralPath (Join-Path $Package 'tsubame-update.exe'))) { Fail 'the package has no tsubame-update.exe' }
$taskSource = Join-Path $root 'packaging\windows\installer\update-task.xml'
$taskText = [IO.File]::ReadAllText($taskSource, [Text.Encoding]::UTF8)
$task = New-Object Xml.XmlDocument
$task.LoadXml($taskText)
$taskNames = New-Object Xml.XmlNamespaceManager($task.NameTable)
$taskNames.AddNamespace('t', 'http://schemas.microsoft.com/windows/2004/02/mit/task')
$taskExpected = [ordered]@{
    '/t:Task/t:Principals/t:Principal/t:UserId'         = 'S-1-5-18'
    '/t:Task/t:Actions/t:Exec/t:Command'                = '"%ProgramFiles%\tsubame\tsubame-update.exe"'
    '/t:Task/t:Actions/t:Exec/t:Arguments'              = 'scheduled'
    '/t:Task/t:RegistrationInfo/t:SecurityDescriptor'   = 'D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FRFX;;;BU)'
    '/t:Task/t:Settings/t:MultipleInstancesPolicy'      = 'IgnoreNew'
}
foreach ($path in $taskExpected.Keys) {
    $nodes = $task.SelectNodes($path, $taskNames)
    $value = $null
    if ($nodes.Count -eq 1) { $value = $nodes[0].InnerText }
    if ($value -cne $taskExpected[$path]) { Fail "update-task.xml: $path is '$value', not '$($taskExpected[$path])'" }
}
if ($task.SelectNodes('/t:Task/t:Actions/*', $taskNames).Count -ne 1 -or
        $task.SelectNodes('/t:Task/t:Principals/*', $taskNames).Count -ne 1) {
    Fail 'update-task.xml: the task must have one principal and one action'
}
$updateTask = Join-Path $Work 'update-task.xml'
$taskUtf16 = $taskText.Replace('<?xml version="1.0" encoding="UTF-8"?>', '<?xml version="1.0" encoding="UTF-16"?>')
if ($taskUtf16 -ceq $taskText) { Fail 'update-task.xml does not start with the expected XML declaration' }
[IO.File]::WriteAllText($updateTask, $taskUtf16, (New-Object System.Text.UnicodeEncoding($false, $true)))

# The generated fragment: a directory element for each directory, a
# component for each file (the file is the component's key path; WiX
# derives the component's GUID from the directory and the file name).
$dirs = @{}
foreach ($file in $files) {
    $parts = $file.Relative.Split('\')
    for ($i = 1; $i -lt $parts.Count; $i++) { $dirs[($parts[0..($i - 1)] -join '\')] = $true }
}
function Write-Directories([System.Text.StringBuilder]$Out, [string]$Parent, [string]$Indent) {
    foreach ($dir in @($dirs.Keys | Sort-Object)) {
        $parentOf = ''
        if ($dir.Contains('\')) { $parentOf = $dir.Substring(0, $dir.LastIndexOf('\')) }
        if ($parentOf -ne $Parent) { continue }
        $name = Split-Path -Leaf $dir
        [void]$Out.AppendLine("$Indent<Directory Id=`"$(Get-Id 'dir_' $dir)`" Name=`"$(Get-Xml $name)`">")
        Write-Directories $Out $dir ($Indent + '  ')
        [void]$Out.AppendLine("$Indent</Directory>")
    }
}
$xml = New-Object System.Text.StringBuilder
[void]$xml.AppendLine('<?xml version="1.0" encoding="utf-8"?>')
[void]$xml.AppendLine('<!-- Generated by scripts/build-installer.ps1 from the staged package. -->')
[void]$xml.AppendLine('<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs">')
[void]$xml.AppendLine('  <Fragment>')
[void]$xml.AppendLine('    <DirectoryRef Id="InstallDir">')
Write-Directories $xml '' '      '
[void]$xml.AppendLine('    </DirectoryRef>')
[void]$xml.AppendLine('    <ComponentGroup Id="Payload">')
foreach ($file in @($files | Sort-Object Relative)) {
    $relative = $file.Relative
    $directory = 'InstallDir'
    if ($relative.Contains('\')) { $directory = Get-Id 'dir_' ($relative.Substring(0, $relative.LastIndexOf('\'))) }
    $id = $KnownIds[$relative]
    if (-not $id) { $id = Get-Id 'file_' $relative }
    [void]$xml.AppendLine("      <Component Id=`"$(Get-Id 'cmp_' $relative)`" Directory=`"$directory`">")
    [void]$xml.AppendLine("        <File Id=`"$id`" Source=`"$(Get-Xml $file.Source)`" KeyPath=`"yes`" />")
    [void]$xml.AppendLine('      </Component>')
}
[void]$xml.AppendLine('    </ComponentGroup>')
[void]$xml.AppendLine('  </Fragment>')
[void]$xml.AppendLine('</Wix>')
$payload = Join-Path $Work 'payload.wxs'
[IO.File]::WriteAllText($payload, $xml.ToString(), (New-Object System.Text.UTF8Encoding($false)))
Write-Host "$($files.Count) file(s) to install"

# The build tool: downloaded unless given, checked, unpacked into a
# directory of its own.
$tools = Join-Path $Work "wix-$WixVersion"
if (-not $WixPackage) {
    $WixPackage = Join-Path $Work "wix.$WixVersion.nupkg"
    if (-not (Test-Path -LiteralPath $WixPackage)) {
        Write-Host "downloading $WixUrl"
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $part = "$WixPackage.part"
        (New-Object Net.WebClient).DownloadFile($WixUrl, $part)
        Move-Item -LiteralPath $part -Destination $WixPackage -Force
    }
}
$sum = Get-Sha256 $WixPackage
if ($sum -ne $WixSha256) {
    Fail "the WiX Toolset package has SHA-256 $sum, not the pinned $WixSha256"
}
if (Test-Path -LiteralPath $tools) { Remove-Item -LiteralPath $tools -Recurse -Force }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::ExtractToDirectory($WixPackage, $tools)
$wix = Join-Path $tools 'tools\net6.0\any\wix.dll'
if (-not (Test-Path -LiteralPath $wix)) { Fail 'the WiX Toolset package has no tools\net6.0\any\wix.dll' }
$dotnet = Get-Command dotnet -ErrorAction SilentlyContinue
if (-not $dotnet) { Fail 'the .NET runtime (dotnet) is needed to run the WiX Toolset' }

function Invoke-Wix([string[]]$Arguments) {
    $ErrorActionPreference = 'Continue'
    & $dotnet.Source $wix @Arguments 2>&1 | ForEach-Object { "  $_" } | Write-Host
    return $LASTEXITCODE
}

# A plain string: a COM call below rejects the wrapper Join-Path returns.
[string]$built = Join-Path $Work 'tsubame.msi'
if (Test-Path -LiteralPath $built) { Remove-Item -LiteralPath $built -Force }
Write-Host "building tsubame $Version with WiX Toolset $WixVersion"
$code = Invoke-Wix @('build', '-nologo', '-arch', 'x64', '-dcl', $Compression,
    '-d', "Version=$Version", '-d', "SetupDll=$SetupDll", '-d', "Manufacturer=$Manufacturer",
    '-d', "LicenceJa=$($licenceRtf['ja'])", '-d', "LicenceEn=$($licenceRtf['en'])", '-d', "UpdateTask=$updateTask",
    '-d', "Icon=$icon",
    '-intermediatefolder', (Join-Path $Work 'obj'), '-pdb', (Join-Path $Work 'tsubame.wixpdb'),
    '-o', $built, $definition, $pages, $payload)
if ($code) { Fail "wix build failed (exit code $code)" }

# Windows Installer's own consistency checks (ICE), with the rules WiX
# ships (darice.cub). Three are left out: ICE38, ICE43 and ICE57 take the
# Start menu folder for a user's own and want the shortcuts' component keyed
# in HKCU. This package is per machine (ALLUSERS=1), where that folder is
# the all-users Start menu and an HKLM key is right.
$code = Invoke-Wix @('msi', 'validate', '-nologo', '-sice', 'ICE38', '-sice', 'ICE43', '-sice', 'ICE57', $built)
if ($code) { Fail "the package fails Windows Installer's consistency checks (exit code $code)" }

# What the package will run: every custom action and every binary, read
# back from the package. Allowed: tsubame's own DLL, regsvr32 of Windows,
# schtasks of Windows with exactly the commands that register and remove
# the updater's task, and the kinds of custom action that run no code
# (setting a property or a directory, showing an error). tsubame's actions that work in a user's
# profile or registry must run as that user (impersonated); see "What runs
# elevated" in docs/installer.md. Also read back: that the installation
# directory and those under it cannot be set from a command line (their
# Ids are private properties), that the switches meant for the command
# line are secure (passed on when Windows elevates the installation), that
# the pages are there in both languages and start no custom action, and
# the one access list the package sets (the update key's).
$installer = New-Object -ComObject WindowsInstaller.Installer
$database = $installer.GetType().InvokeMember('OpenDatabase', 'InvokeMethod', $null, $installer, @($built, 0))
function Get-Rows([string]$Query, [int]$Columns) {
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
    return , $rows
}
$bad = 0
$asUser = @('EnableForUser', 'DisableForUser', 'RemoveOwnProfiles')
$taskCommands = @(
    '"[System64Folder]schtasks.exe" /Create /TN tsubame-update /XML "[#UpdateTaskXml]" /F',
    '"[System64Folder]schtasks.exe" /Create /TN tsubame-update /XML "[InstallDir]update-task.xml" /F',
    '"[System64Folder]schtasks.exe" /Delete /TN tsubame-update /F')
Write-Host 'Custom actions:'
foreach ($row in (Get-Rows 'SELECT `Action`, `Type`, `Source`, `Target` FROM `CustomAction`' 4)) {
    $action, $type, $source, $target = $row
    $kind = [int]$type -band 0x3F
    # msidbCustomActionTypeNoImpersonate: runs as the local system account.
    $elevated = ([int]$type -band 0x800) -ne 0
    $ok = $false
    if ($kind -eq 1 -and $source -eq 'SetupActions') { $ok = -not ($elevated -and $asUser -contains $target) }
    if ($kind -eq 34 -and ($target -like '"`[System64Folder`]regsvr32.exe" *' -or $target -like '"`[SystemFolder`]regsvr32.exe" *')) { $ok = $true }
    if ($kind -eq 34 -and $source -eq 'System64Folder' -and $taskCommands -ccontains $target) { $ok = $elevated }
    if ($kind -eq 19 -or $kind -eq 35 -or $kind -eq 51) { $ok = $true }
    $mark = 'ok'
    if (-not $ok) { $mark = 'NOT ALLOWED'; $bad++ }
    $context = ''
    if ($kind -eq 1 -or $kind -eq 34) { if ($elevated) { $context = ', elevated' } else { $context = ', as the user' } }
    Write-Host "  $mark  $action (type $type, kind $kind$context) $source $target"
}
Write-Host 'Directories (a public one could be set from a command line):'
foreach ($row in (Get-Rows 'SELECT `Directory`, `Directory_Parent` FROM `Directory`' 2)) {
    $id, $parent = $row
    # A public property's name has no lower-case letter. TARGETDIR, the
    # root, is public by Windows Installer's design; nothing is installed
    # into it directly.
    $mark = 'ok'
    if ($id -cnotmatch '[a-z]' -and $id -ne 'TARGETDIR') { $mark = 'PUBLIC'; $bad++ }
    Write-Host "  $mark  $id (in $parent)"
}
Write-Host 'Secure properties:'
$secure = @((Get-Rows 'SELECT `Value` FROM `Property` WHERE `Property` = ''SecureCustomProperties''' 1) |
    ForEach-Object { $_[0] -split ';' })
foreach ($name in 'ENABLEFORUSER', 'NOAUTOSTART', 'UPDATES') {
    $mark = 'ok'
    if ($secure -notcontains $name) { $mark = 'NOT SECURE'; $bad++ }
    Write-Host "  $mark  $name"
}
Write-Host 'Pages (packaging/windows/installer/pages.wxs):'
$expectedDialogs = @('TsuLicenceDlg', 'TsuMaintenanceDlg', 'TsuProgressDlg', 'TsuExitDlg', 'TsuFatalDlg',
    'TsuUserExitDlg', 'TsuCancelDlg', 'TsuErrorDlg', 'FilesInUse')
$dialogs = @((Get-Rows 'SELECT `Dialog` FROM `Dialog`' 1) | ForEach-Object { $_[0] })
foreach ($name in $expectedDialogs) {
    $mark = 'ok'
    if ($dialogs -notcontains $name) { $mark = 'MISSING'; $bad++ }
    Write-Host "  $mark  dialog $name"
}
foreach ($name in @($dialogs | Where-Object { $expectedDialogs -notcontains $_ })) {
    $bad++
    Write-Host "  NOT EXPECTED  dialog $name"
}
$errorDialog = @((Get-Rows 'SELECT `Value` FROM `Property` WHERE `Property` = ''ErrorDialog''' 1) | ForEach-Object { $_[0] })
$mark = 'ok'
if ($errorDialog -notcontains 'TsuErrorDlg') { $mark = 'WRONG'; $bad++ }
Write-Host "  $mark  ErrorDialog = $($errorDialog -join ', ')"
# A control event that starts a custom action runs code from a page (the
# Print button of WiX's own pages does): none.
$starts = @((Get-Rows 'SELECT `Dialog_`, `Control_`, `Event` FROM `ControlEvent`' 3) | Where-Object { $_[2] -eq 'DoAction' })
foreach ($row in $starts) { Write-Host "  NOT ALLOWED  $($row[0]).$($row[1]) starts a custom action" }
$bad += $starts.Count
Write-Host "  control events that start a custom action: $($starts.Count)"
# Every text has its Japanese: the English is in the Property table, the
# Japanese in an action that sets the same property (kind 51).
$japanese = @{}
foreach ($row in (Get-Rows 'SELECT `Action`, `Type`, `Source`, `Target` FROM `CustomAction`' 4)) {
    if ((([int]$row[1]) -band 0x3F) -eq 51 -and $row[3] -match '[^\x00-\x7F]') { $japanese[$row[2]] = $row[3] }
}
$texts = @((Get-Rows 'SELECT `Property`, `Value` FROM `Property`' 2) |
    Where-Object { $_[0] -cmatch '^Tsu[A-Z]' -and $_[0] -ne 'TsuMode' })
$same = @('TsuOkButton')
$missing = @($texts | Where-Object { -not $japanese.ContainsKey($_[0]) -and $same -notcontains $_[0] } | ForEach-Object { $_[0] })
$mark = 'ok'
if ($texts.Count -lt 40 -or $missing.Count) { $mark = 'MISSING'; $bad++ }
Write-Host "  $mark  $($texts.Count) texts in English, $($japanese.Count) in Japanese; without Japanese: $($missing -join ', ')"
# Get-Rows returns its rows as one array (not @(...)-wrapped again).
$licencePages = Get-Rows 'SELECT `Dialog_`, `Control`, `Text` FROM `Control` WHERE `Type` = ''ScrollableText''' 3
foreach ($row in $licencePages) {
    $text = $row[2]
    $ok = $row[0] -eq 'TsuLicenceDlg' -and $text.StartsWith('{\rtf1') -and $text.Contains('MIT License') -and
        $text.Contains('Apache License') -and $text.Contains('CC BY-SA 4.0') -and -not $text.Contains('[')
    if ($row[1] -eq 'LicenceJa') { $ok = $ok -and $text.Contains('\u') }
    $mark = 'ok'
    if (-not $ok) { $mark = 'WRONG'; $bad++ }
    Write-Host "  $mark  $($row[0]).$($row[1]): $($text.Length) characters of RTF"
}
if ($licencePages.Count -ne 2) { $bad++; Write-Host "  expected two licence texts; found $($licencePages.Count)" }
Write-Host 'Access lists the package sets:'
$locks = Get-Rows 'SELECT `LockObject`, `Table`, `SDDLText` FROM `MsiLockPermissionsEx`' 3
$updateKey = 'D:P(A;CI;KA;;;SY)(A;CI;KA;;;BA)(A;;0x2001b;;;BU)'
foreach ($row in $locks) {
    $mark = 'ok'
    if ($row[1] -ne 'Registry' -or $row[2] -ne $updateKey) { $mark = 'NOT EXPECTED'; $bad++ }
    Write-Host "  $mark  $($row[1]) $($row[0]): $($row[2])"
}
if ($locks.Count -ne 1) { $bad++; Write-Host "  expected one, the update key's; found $($locks.Count)" }
Write-Host 'Binaries:'
foreach ($row in (Get-Rows 'SELECT `Name` FROM `Binary`' 1)) {
    $mark = 'ok'
    if ($row[0] -ne 'SetupActions') { $mark = 'NOT ALLOWED'; $bad++ }
    Write-Host "  $mark  $($row[0])"
}
$probes = @((Get-Rows 'SELECT `FileName` FROM `File`' 1) | Where-Object { $_[0] -like '*tsubame-tsf-probe.exe' })
Write-Host "test probes in the package: $($probes.Count)"
if ($probes.Count -ne 0) { $bad++; Write-Host '  a test probe is in the package' }
$models = @((Get-Rows 'SELECT `FileName` FROM `File`' 1) | Where-Object { $_[0] -like '*.gguf' })
Write-Host "model files in the package: $($models.Count)"
if ($Model -and $models.Count -ne 1) { $bad++; Write-Host '  the model is not in the package' }
if (-not $Model -and $models.Count -ne 0) { $bad++; Write-Host '  a model is in a package built without one' }
[void][Runtime.InteropServices.Marshal]::ReleaseComObject($database)
[void][Runtime.InteropServices.Marshal]::ReleaseComObject($installer)
if ($bad) { Fail "$bad thing(s) in the package that should not be there" }

New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Output) | Out-Null
Copy-Item -LiteralPath $built -Destination $Output -Force
Write-Host "$Output"
Write-Host "  $((Get-Item -LiteralPath $Output).Length) bytes, SHA-256 $(Get-Sha256 $Output)"
exit 0
