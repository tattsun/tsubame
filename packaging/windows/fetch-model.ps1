# Downloads the model of tsubame's neural lane. Optional: without a model
# tsubame converts with its dictionary alone, and says so in
# "tsubame-host.exe status".
#
# Run from an elevated Windows PowerShell (the model is installed next to
# the programs, where only administrators can write):
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\tsubame\fetch-model.ps1"
#
# This script uses the network only when you run it. Of tsubame's programs
# only the updater uses it (tsubame-update.exe, docs/updater.md), and it does
# not fetch the model.
#
# What it does:
#   1. reads models.lock next to this script: for each model one https URL
#      at a pinned upstream revision, the size of the file and its SHA-256,
#   2. downloads that one file to "<this directory>\models\<name>.gguf.part",
#   3. checks its size and its SHA-256 against the lock file, and only then
#      gives it its final name. A file that does not match is deleted.
#
# The inference program checks the SHA-256 again every time it loads the
# file, and refuses any other file. A model that is already there and
# intact is kept.
#
#     -List           print the models in the lock file and exit
#     -Name <name>    another model than the first in the lock file
#     -Destination    another directory than "<this directory>\models"
#
# See licenses\THIRD_PARTY_NOTICES for the license of the model.
#
# Keep this file ASCII-only (see install.ps1).

[CmdletBinding()]
param(
    [string]$Name = '',
    [string]$Destination = '',
    [switch]$List
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

function Fail([string]$Message) {
    Write-Host "error: $Message" -ForegroundColor Red
    exit 1
}

$Lock = Join-Path $PSScriptRoot 'models.lock'
if (-not (Test-Path -LiteralPath $Lock)) {
    Fail "models.lock is not next to this script ($PSScriptRoot)"
}

# Lines of the lock file that describe a model:
#   name  prompt-format  size-in-bytes  sha256  url
$models = @()
foreach ($line in Get-Content -LiteralPath $Lock) {
    $text = $line.Trim()
    if ($text -eq '' -or $text.StartsWith('#')) { continue }
    $fields = @($text -split '\s+')
    if ($fields.Count -ne 5) { Fail "models.lock: not a model line: $text" }
    $models += New-Object PSObject -Property @{
        Name   = $fields[0]
        Format = $fields[1]
        Size   = [int64]$fields[2]
        Sha256 = $fields[3].ToLowerInvariant()
        Url    = $fields[4]
    }
}
if ($models.Count -eq 0) { Fail 'models.lock lists no model' }

if ($List) {
    foreach ($model in $models) {
        Write-Host ("{0}  ({1}, {2} bytes)  {3}" -f $model.Name, $model.Format, $model.Size, $model.Url)
    }
    exit 0
}

if ($Name -eq '') { $Name = $models[0].Name }
$model = $models | Where-Object { $_.Name -eq $Name } | Select-Object -First 1
if (-not $model) { Fail "no model named '$Name' in models.lock (see -List)" }
if ($model.Name -notmatch '^[A-Za-z0-9._-]+$') { Fail 'the name of the model is not a plain file name' }
if (-not $model.Url.StartsWith('https://')) { Fail "the URL of $Name is not https" }
if ($model.Sha256 -notmatch '^[0-9a-f]{64}$') { Fail "the SHA-256 of $Name in models.lock is malformed" }

if ($Destination -eq '') { $Destination = Join-Path $PSScriptRoot 'models' }
$Path = Join-Path $Destination ($model.Name + '.gguf')
$Part = $Path + '.part'

function Get-Sha256([string]$File) {
    return (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant()
}

if ((Test-Path -LiteralPath $Path) -and ((Get-Sha256 $Path) -eq $model.Sha256)) {
    Write-Host "ok       $Path"
} else {
    try {
        New-Item -ItemType Directory -Force -Path $Destination | Out-Null
        # Fails here, before anything is downloaded, if the directory
        # cannot be written to.
        [IO.File]::WriteAllBytes($Part, (New-Object byte[] 0))
    } catch {
        Fail "cannot write to $Destination (run this from an elevated PowerShell): $($_.Exception.Message)"
    }
    Write-Host ("fetching {0} ({1} bytes)" -f $Path, $model.Size)
    Write-Host ("  from   {0}" -f $model.Url)
    # Windows PowerShell 5.1 does not offer TLS 1.2 by itself on older
    # systems, and draws a progress bar that makes the download many times
    # slower.
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $ProgressPreference = 'SilentlyContinue'
    try {
        Invoke-WebRequest -Uri $model.Url -OutFile $Part -UseBasicParsing
    } catch {
        Remove-Item -LiteralPath $Part -Force -ErrorAction SilentlyContinue
        Fail "the download failed: $($_.Exception.Message)"
    }
    $size = (Get-Item -LiteralPath $Part).Length
    if ($size -ne $model.Size) {
        Remove-Item -LiteralPath $Part -Force
        Fail ("the download has {0} bytes, the lock file says {1}" -f $size, $model.Size)
    }
    $got = Get-Sha256 $Part
    if ($got -ne $model.Sha256) {
        Remove-Item -LiteralPath $Part -Force
        Write-Host "  expected $($model.Sha256)"
        Write-Host "  got      $got"
        Fail "checksum mismatch for $($model.Url)"
    }
    if (Test-Path -LiteralPath $Path) { Remove-Item -LiteralPath $Path -Force }
    Move-Item -LiteralPath $Part -Destination $Path
    Write-Host "verified $Path"
}

Write-Host ''
Write-Host 'The engine host does not need to be restarted: it looks for the model when it'
Write-Host 'is asked for its status. From an ordinary (not elevated) PowerShell, twice, a'
Write-Host 'few seconds apart:'
Write-Host ''
Write-Host '    & "$env:ProgramFiles\tsubame\tsubame-host.exe" status | more'
Write-Host ''
Write-Host 'The second answer says "neural lane ready", or why it is not.'
Write-Host 'To go back to the dictionary alone, delete the file above.'
