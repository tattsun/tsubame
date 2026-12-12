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
# Run it in your own clone, with the tag you reviewed checked out
# (git checkout v0.1.0): what it signs must have been built from that
# commit. Needs: git; gh, signed in with access to the repository, one
# whose `gh attestation verify` has --source-digest; ssh-keygen of
# OpenSSH 8.1 or later (Windows' own, in System32\OpenSSH, if it is
# there); and the SSH agent that holds the key (the password manager's,
# which asks before every use). The private key never passes through
# here: ssh-keygen gets the public key and asks the agent to sign.
#
# Stops at the first problem. In order:
#   0. this clone has the tag, and HEAD is its commit: keys.rs and
#      release.yml are read from that commit;
#   1. the release is a draft of this tag; its manifest, installers and
#      SHA256SUMS are downloaded into a new temporary directory, with the
#      manifest of the release published last, if it has one;
#   2. the manifest is for this version, with the commit's keys, minimum
#      version (MINIMUM_VERSION) and Authenticode (SIGNING), a publisher
#      exactly when signing is on, and a sequence number between a day
#      before the draft was made and now, above the published manifest's;
#      every installer it names is in the draft with the manifest's size
#      and SHA-256, and in SHA256SUMS; GitHub's provenance of each
#      installer and of the manifest verifies (gh attestation verify:
#      made by this repository's release workflow as it is at the commit,
#      from the commit, for the tag, on GitHub's own runners);
#   3. the key to sign with has the fingerprint written next to it;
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

# A program's output as text, its error output in $script:ErrorOutput, its
# exit code in $LASTEXITCODE. (Windows PowerShell 5.1 makes every line a
# program writes to its error output a terminating error under 'Stop' once
# that output is redirected: hence 'Continue' here, for this function
# alone. The lines of the error output arrive as error records.)
$script:ErrorOutput = @()
function Invoke-Quiet([string]$File, [string[]]$Arguments) {
    $ErrorActionPreference = 'Continue'
    $all = @(& $File @Arguments 2>&1)
    $script:ErrorOutput = @($all | Where-Object { $_ -is [Management.Automation.ErrorRecord] } | ForEach-Object { "$_" })
    return @($all | Where-Object { $_ -isnot [Management.Automation.ErrorRecord] } | ForEach-Object { "$_" })
}

function Invoke-Tool([string]$File, [string[]]$Arguments) {
    $output = Invoke-Quiet $File $Arguments
    if ($LASTEXITCODE -ne 0) { Fail "$File $($Arguments -join ' ') failed: $(($output + $script:ErrorOutput) -join ' ')" }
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
$git = (Get-Command git -ErrorAction SilentlyContinue)
if (-not $git) { Fail 'git is needed' }
$keygen = Join-Path $env:SystemRoot 'System32\OpenSSH\ssh-keygen.exe'
if (-not (Test-Path -LiteralPath $keygen)) {
    $found = Get-Command ssh-keygen -ErrorAction SilentlyContinue
    if (-not $found) { Fail 'ssh-keygen (OpenSSH) is needed' }
    $keygen = $found.Source
}

# 0. This clone: the tag's commit, checked out. The tag is read here, not
# on GitHub, and everything below must come from this commit.
$root = (Invoke-Tool $git.Source @('-C', $PSScriptRoot, 'rev-parse', '--show-toplevel')) -join ''
$commit = (Invoke-Quiet $git.Source @('-C', $root, 'rev-parse', '--verify', '--quiet', "refs/tags/$Tag^{commit}")) -join ''
if ($LASTEXITCODE -ne 0 -or $commit -notmatch '^[0-9a-f]{40}$') { Fail "this clone has no tag $Tag (fetch it, or tag the commit you reviewed)" }
$head = (Invoke-Tool $git.Source @('-C', $root, 'rev-parse', '--verify', 'HEAD')) -join ''
if ($head -ne $commit) { Fail "HEAD is $head, the tag $Tag is ${commit}: check the tag out first (git checkout $Tag)" }
$help = Invoke-Quiet $gh.Source @('attestation', 'verify', '--help')
$help = ($help + $script:ErrorOutput) -join "`n"
if (-not $help.Contains('--source-digest')) { Fail 'this gh cannot check which commit built a file (no --source-digest): update gh' }
$keys = (Invoke-Tool $git.Source @('-C', $root, 'show', "${commit}:crates/tsubame-update/src/keys.rs")) -join "`n"
$workflow = (Invoke-Tool $git.Source @('-C', $root, 'show', "${commit}:.github/workflows/release.yml")) -join "`n"
if ($workflow -notmatch '(?m)^  SIGNING: "(on|off)"\r?$') { Fail "release.yml at $commit has no SIGNING" }
$signingOn = $Matches[1]
if ($workflow -notmatch '(?m)^  MINIMUM_VERSION: "([0-9.]+)"\r?$') { Fail "release.yml at $commit has no MINIMUM_VERSION" }
$minimum = $Matches[1]
Write-Host "the tag $Tag is commit $commit (checked out); signing in its release workflow: $signingOn"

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
$createdText = (Invoke-Tool $gh.Source @('release', 'view', $Tag, '-R', $Repository, '--json', 'createdAt', '--jq', '.createdAt')) -join ''
$created = [DateTimeOffset]::Parse($createdText, [Globalization.CultureInfo]::InvariantCulture).ToUnixTimeSeconds()
# The manifest of the release published last, if it has one.
$published = $null
$latest = (Invoke-Quiet $gh.Source @('release', 'view', '-R', $Repository, '--json', 'tagName', '--jq', '.tagName')) -join ''
if ($LASTEXITCODE -eq 0 -and $latest) {
    $before = Join-Path $work 'published'
    New-Item -ItemType Directory -Path $before | Out-Null
    Invoke-Quiet $gh.Source @('release', 'download', $latest, '-R', $Repository, '-D', $before, '-p', 'tsubame-update.json') | Out-Null
    if ($LASTEXITCODE -eq 0) { $published = [IO.File]::ReadAllText((Join-Path $before 'tsubame-update.json')) | ConvertFrom-Json }
}

# 2. The manifest against this commit, the draft's date, the published
# manifest, and the draft's files.
function Get-Constant([string]$Name) {
    if ($keys -notmatch "pub const ${Name}: &str = `"([^`"]+)`";") { Fail "no $Name in keys.rs at $commit" }
    return $Matches[1]
}
$signingFingerprint = Get-Constant 'SIGNING_FINGERPRINT'
$spareFingerprint = Get-Constant 'SPARE_FINGERPRINT'
if ($manifest.format -ne 1 -or $manifest.product -ne 'tsubame') { Fail 'the manifest is not a tsubame manifest of format 1' }
if ($manifest.version -ne $version) { Fail "the manifest is for $($manifest.version), the tag for $version" }
if ($manifest.keys.signing -cne $signingFingerprint -or $manifest.keys.spare -cne $spareFingerprint) {
    Fail "the manifest names the keys $($manifest.keys.signing) and $($manifest.keys.spare), this commit $signingFingerprint and $spareFingerprint"
}
if ($manifest.minimum_version -cne $minimum) { Fail "the manifest's minimum version is $($manifest.minimum_version), the release workflow's $minimum" }
if (-not ($manifest.authenticode -is [bool]) -or $manifest.authenticode -ne ($signingOn -eq 'on')) {
    Fail "the manifest's authenticode is $($manifest.authenticode), but signing is $signingOn at this commit"
}
$publisher = $manifest.publisher
if (-not ($publisher -is [string]) -or (($publisher -ne '') -ne ($signingOn -eq 'on'))) {
    Fail "the manifest's publisher is '$publisher': a name exactly when signing is on"
}
$sequence = [int64]$manifest.sequence
$now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
if ($sequence -lt ($created - 86400) -or $sequence -gt ($now + 300)) {
    Fail "the manifest's sequence $sequence is not a time between a day before the draft ($createdText) and now"
}
if ($published) {
    if ($sequence -le [int64]$published.sequence) { Fail "the manifest's sequence $sequence is not above the published manifest's ($($published.sequence))" }
    Write-Host "ok: sequence $sequence, above the published manifest's $($published.sequence)"
} else {
    Write-Host "ok: sequence $sequence (no published manifest yet)"
}
if ($publisher) { Write-Host "the manifest names the publisher '$publisher': is that the name in the certificate?" }
# GitHub's provenance: made by this repository's release workflow, as it
# is at this commit, from this commit, for this tag, on GitHub's runners.
function Test-Provenance([string]$Path) {
    $output = Invoke-Quiet $gh.Source @('attestation', 'verify', $Path, '--repo', $Repository,
        '--signer-workflow', "$Repository/.github/workflows/release.yml", '--source-ref', "refs/tags/$Tag",
        '--source-digest', $commit, '--signer-digest', $commit, '--deny-self-hosted-runners')
    if ($LASTEXITCODE -ne 0) {
        Fail "$(Split-Path -Leaf $Path) was not made by the release workflow of commit $commit for ${Tag}: $(($output + $script:ErrorOutput) -join ' ')"
    }
}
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
    Test-Provenance $path
    Write-Host "ok: $name, $size bytes, SHA-256 $sum, built by the release workflow from $commit"
}
Test-Provenance $manifestPath
Write-Host "ok: tsubame-update.json was written by the release workflow from $commit"

# 3. The key to sign with.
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
Write-Host "the manifest, made from commit $commit (${Tag}):"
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
