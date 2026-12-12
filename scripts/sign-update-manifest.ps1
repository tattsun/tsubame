# Signs the update manifest of a draft release, by hand, on the owner's
# own machine (docs/release.md, "Signing the update manifest"). The
# updater installs nothing that this signature does not cover
# (docs/updater.md).
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-update-manifest.ps1 -Tag v0.1.0
#
#     -Tag <vX.Y.Z>   the draft release
#     -Spare          sign with the spare key instead of the signing key
#                     (only for a release that changes keys)
#     -Force          replace a signature the draft has already
#
# Needs: gh, signed in with access to the repository; ssh-keygen of
# OpenSSH 8.1 or later (Windows' own, in System32\OpenSSH, if it is
# there); and the SSH agent that holds the key (the password manager's,
# which asks before every use). The private key never passes through
# here: ssh-keygen gets the public key and asks the agent to sign.
#
# Stops at the first problem. In order:
#   1. the release is a draft of this tag; its manifest, installers and
#      SHA256SUMS are downloaded into a new temporary directory;
#   2. the manifest is for this version; every installer it names is in
#      the draft with the manifest's size and SHA-256, and in SHA256SUMS;
#      GitHub's provenance of each installer verifies (gh attestation
#      verify: built by this repository's release workflow for this tag);
#   3. the manifest names the keys of this checkout, and the key to sign
#      with has the fingerprint written next to it;
#   4. the manifest is shown, signed (ssh-keygen -Y sign -n tsubame-update)
#      and the signature verified (ssh-keygen -Y verify);
#   5. tsubame-update.json.sig is uploaded to the draft.
# Publishing the release is left to the owner.
#
# Keep this file ASCII-only (see packaging/windows/install.ps1).

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Tag,
    [switch]$Spare,
    [switch]$Force
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$Repository = 'tattsun/tsubame'
$Namespace = 'tsubame-update'

function Fail([string]$Message) {
    Write-Host "error: $Message" -ForegroundColor Red
    exit 1
}

function Invoke-Tool([string]$File, [string[]]$Arguments) {
    $output = & $File @Arguments 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE -ne 0) { Fail "$File $($Arguments -join ' ') failed: $($output -join ' ')" }
    return $output
}

function Get-Sha256([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($Path)
    try {
        return (($sha.ComputeHash($stream) | ForEach-Object { $_.ToString('x2') }) -join '')
    } finally {
        $stream.Dispose()
    }
}

if ($Tag -notmatch '^v(\d+\.\d+\.\d+)$') { Fail "$Tag is not a tag of the form v1.2.3" }
$version = $Matches[1]
$gh = (Get-Command gh -ErrorAction SilentlyContinue)
if (-not $gh) { Fail 'gh (GitHub CLI) is needed' }
$keygen = Join-Path $env:SystemRoot 'System32\OpenSSH\ssh-keygen.exe'
if (-not (Test-Path -LiteralPath $keygen)) {
    $found = Get-Command ssh-keygen -ErrorAction SilentlyContinue
    if (-not $found) { Fail 'ssh-keygen (OpenSSH) is needed' }
    $keygen = $found.Source
}

# 1. The draft and its files.
$draft = Invoke-Tool $gh.Source @('release', 'view', $Tag, '-R', $Repository, '--json', 'isDraft,assets')
$release = ($draft -join "`n") | ConvertFrom-Json
if (-not $release.isDraft) { Fail "$Tag is not a draft: a published release is not signed afterwards" }
$assets = @($release.assets | ForEach-Object { $_.name })
if ($assets -notcontains 'tsubame-update.json') { Fail "the draft $Tag has no tsubame-update.json" }
if ($assets -contains 'tsubame-update.json.sig' -and -not $Force) {
    Fail "the draft $Tag has a signature already (-Force replaces it)"
}
$work = Join-Path ([IO.Path]::GetTempPath()) ("tsubame-sign-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
Write-Host "downloading the draft's files into $work"
Invoke-Tool $gh.Source @('release', 'download', $Tag, '-R', $Repository, '-D', $work,
    '-p', 'tsubame-update.json', '-p', 'SHA256SUMS', '-p', '*.msi') | Out-Null
$manifestPath = Join-Path $work 'tsubame-update.json'
$manifest = [IO.File]::ReadAllText($manifestPath) | ConvertFrom-Json

# 2. The manifest against the draft's files.
if ($manifest.format -ne 1 -or $manifest.product -ne 'tsubame') { Fail 'the manifest is not a tsubame manifest of format 1' }
if ($manifest.version -ne $version) { Fail "the manifest is for $($manifest.version), the tag for $version" }
$sums = @{}
foreach ($line in [IO.File]::ReadAllLines((Join-Path $work 'SHA256SUMS'))) {
    if ($line -match '^([0-9a-f]{64}) [ *](.+)$') { $sums[$Matches[2]] = $Matches[1] }
}
$installers = @($manifest.installers)
if ($installers.Count -lt 1) { Fail 'the manifest names no installer' }
foreach ($installer in $installers) {
    $name = $installer.name
    $url = "https://github.com/$Repository/releases/download/$Tag/$name"
    if ($name -ne "tsubame-$version-$($installer.arch).msi" -or $installer.url -ne $url) {
        Fail "the manifest's installer $name ($($installer.url)) is not named as this release's"
    }
    $path = Join-Path $work $name
    if (-not (Test-Path -LiteralPath $path)) { Fail "the draft has no $name" }
    $size = (Get-Item -LiteralPath $path).Length
    $sum = Get-Sha256 $path
    if ($size -ne [int64]$installer.size) { Fail "$name has $size bytes in the draft, $($installer.size) in the manifest" }
    if ($sum -ne $installer.sha256) { Fail "$name has SHA-256 $sum in the draft, $($installer.sha256) in the manifest" }
    if ($sums[$name] -ne $sum) { Fail "$name is not in SHA256SUMS with its SHA-256" }
    Invoke-Tool $gh.Source @('attestation', 'verify', $path, '--repo', $Repository,
        '--signer-workflow', "$Repository/.github/workflows/release.yml", '--source-ref', "refs/tags/$Tag") | Out-Null
    Write-Host "ok: $name, $size bytes, SHA-256 $sum, built by $Repository's release workflow for $Tag"
}

# 3. The keys: the manifest's, and the one to sign with.
$keys = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\crates\tsubame-update\src\keys.rs'))
function Get-Constant([string]$Name) {
    if ($keys -notmatch "pub const ${Name}: &str = `"([^`"]+)`";") { Fail "no $Name in crates\tsubame-update\src\keys.rs" }
    return $Matches[1]
}
$signingFingerprint = Get-Constant 'SIGNING_FINGERPRINT'
$spareFingerprint = Get-Constant 'SPARE_FINGERPRINT'
if ($manifest.keys.signing -cne $signingFingerprint -or $manifest.keys.spare -cne $spareFingerprint) {
    Fail "the manifest names the keys $($manifest.keys.signing) and $($manifest.keys.spare), this checkout $signingFingerprint and $spareFingerprint"
}
$keyName = 'SIGNING'
$fingerprint = $signingFingerprint
if ($Spare) {
    $keyName = 'SPARE'
    $fingerprint = $spareFingerprint
}
$publicKey = Join-Path $work 'key.pub'
[IO.File]::WriteAllText($publicKey, (Get-Constant $keyName) + "`n", (New-Object System.Text.ASCIIEncoding))
$listed = (Invoke-Tool $keygen @('-l', '-E', 'sha256', '-f', $publicKey)) -join ' '
if (-not $listed.Contains(" $fingerprint ")) { Fail "the $($keyName.ToLower()) key's fingerprint is not $fingerprint ($listed)" }

# 4. Sign and verify.
Write-Host ''
Write-Host ([IO.File]::ReadAllText($manifestPath))
Write-Host "signing with the $($keyName.ToLower()) key $fingerprint; the agent asks for approval"
$signature = "$manifestPath.sig"
Invoke-Tool $keygen @('-Y', 'sign', '-n', $Namespace, '-f', $publicKey, $manifestPath) | Out-Null
if (-not (Test-Path -LiteralPath $signature)) { Fail 'ssh-keygen made no signature' }
$allowed = Join-Path $work 'allowed_signers'
[IO.File]::WriteAllText($allowed, "$Namespace " + (Get-Constant $keyName) + "`n", (New-Object System.Text.ASCIIEncoding))
$check = Start-Process -FilePath $keygen -NoNewWindow -Wait -PassThru -RedirectStandardInput $manifestPath `
    -RedirectStandardOutput (Join-Path $work 'verify.txt') -RedirectStandardError (Join-Path $work 'verify-errors.txt') `
    -ArgumentList @('-Y', 'verify', '-f', ('"' + $allowed + '"'), '-I', $Namespace, '-n', $Namespace, '-s', ('"' + $signature + '"'))
if ($check.ExitCode -ne 0) { Fail "the signature does not verify: $([IO.File]::ReadAllText((Join-Path $work 'verify-errors.txt')))" }
Write-Host "ok: $([IO.File]::ReadAllText((Join-Path $work 'verify.txt')).Trim())"

# 5. Upload.
$upload = @('release', 'upload', $Tag, $signature, '-R', $Repository)
if ($Force) { $upload += '--clobber' }
Invoke-Tool $gh.Source $upload | Out-Null
Write-Host "uploaded tsubame-update.json.sig to the draft $Tag."
Write-Host 'Next: read the draft once more and publish it as the latest release (docs/release.md).'
Remove-Item -LiteralPath $work -Recurse -Force
