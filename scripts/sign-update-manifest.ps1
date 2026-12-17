# Signs the update manifest of a draft release, by hand, on the owner's
# own machine (docs/release.md, "Owner-signed releases"). The
# updater installs nothing that this signature does not cover
# (docs/updater.md).
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-update-manifest.ps1 -Tag v0.1.0
#
#     -Tag <vX.Y.Z>       the draft release
#     -Spare              sign with the spare key instead of the signing key
#                         (only for a release that changes keys)
#     -KeyFrom <ref>      take the key to sign with from keys.rs at this ref
#                         of your clone, instead of at the release published
#                         last (the keys the installed updaters trust)
#     -Force              replace a signature the draft has already
#     -CheckWorkflow <f>  only read SIGNING and MINIMUM_VERSION from a
#                         release workflow and say what they mean (CI)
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
#      manifest of the release published last, if it has one
#      (tsubame-update-2.json if it has that). If the updater of this
#      commit reads tsubame-update-2.json (MANIFEST_NAME in lib.rs), the
#      draft has the manifest under both names, the same bytes; or, once
#      the commit has packaging/update/bridge.txt, its
#      tsubame-update.json and .sig are the bridge release's, with the
#      SHA-256 bridge.txt pins, and only tsubame-update-2.json is signed;
#   2. the manifest is for this version, with the commit's keys, minimum
#      version (MINIMUM_VERSION) and Authenticode (on whenever SIGNING is
#      not off), a publisher exactly when signing is on, and a sequence
#      number between a day
#      before the draft was made and now, above the published manifest's;
#      every installer it names is in the draft with the manifest's size
#      and SHA-256, and in SHA256SUMS; GitHub's provenance of each
#      installer and of the manifest verifies (gh attestation verify:
#      made by this repository's release workflow as it is at the commit,
#      from the commit, in a run on the tag or on main, on GitHub's own
#      runners);
#   3. the key to sign with comes from keys.rs at the release published
#      last (or -KeyFrom), the keys installed updaters trust, not from this
#      commit, whose keys may be new; a release that names another spare
#      key needs -Spare; the key has the fingerprint written next to it;
#   4. the manifest is shown, signed (ssh-keygen -Y sign -n tsubame-update)
#      and the signature verified (ssh-keygen -Y verify);
#   5. the signature is uploaded to the draft under the name of each
#      manifest signed here (tsubame-update.json.sig, and the same as
#      tsubame-update-2.json.sig if the draft has both; after the bridge
#      release, tsubame-update-2.json.sig alone).
# Publishing the release is left to the owner.
#
# Keep this file ASCII-only (see packaging/windows/install.ps1).

[CmdletBinding()]
param(
    [string]$Tag,
    [switch]$Spare,
    [string]$KeyFrom,
    [switch]$Force,
    [string]$CheckWorkflow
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

# SIGNING and MINIMUM_VERSION of a release workflow's text ($Where says
# which): the Authenticode check is on whenever signing is not off.
function Read-Workflow([string]$Text, [string]$Where) {
    $found = @([regex]::Matches($Text, '(?m)^  SIGNING: "([a-z0-9-]+)"\r?$'))
    if ($found.Count -ne 1) { Fail "release.yml $Where has no SIGNING (or more than one)" }
    $mode = $found[0].Groups[1].Value
    $minimumFound = @([regex]::Matches($Text, '(?m)^  MINIMUM_VERSION: "([0-9.]+)"\r?$'))
    if ($minimumFound.Count -ne 1) { Fail "release.yml $Where has no MINIMUM_VERSION (or more than one)" }
    if ($mode -ceq 'off') { $on = $false }
    elseif ($mode -ceq 'signpath') { $on = $true }
    else { Fail "release.yml $Where has SIGNING `"$mode`", which this script does not know (off, signpath)" }
    return @{ Mode = $mode; Authenticode = $on; Minimum = $minimumFound[0].Groups[1].Value }
}

if ($CheckWorkflow) {
    $read = Read-Workflow ([IO.File]::ReadAllText($CheckWorkflow)) "($CheckWorkflow)"
    Write-Host "signing $($read.Mode), authenticode $($read.Authenticode.ToString().ToLower()), minimum version $($read.Minimum)"
    exit 0
}
if (-not $Tag) { Fail 'usage: -Tag v1.2.3 [-Spare] [-KeyFrom <ref>] [-Force], or -CheckWorkflow <release.yml>' }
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
# The name the updater of this commit reads (lib.rs, MANIFEST_NAME), if
# it is not tsubame-update.json. Then, before the bridge release, the
# draft has the manifest under both names, the same bytes, and the one
# signature goes up under both; after it (packaging/update/bridge.txt at
# this commit), its tsubame-update.json is the bridge release's, signed
# and frozen, and only tsubame-update-2.json is signed here.
$library = (Invoke-Tool $git.Source @('-C', $root, 'show', "${commit}:crates/tsubame-update/src/lib.rs")) -join "`n"
$second = ''
if ($library -match '(?m)^pub const MANIFEST_NAME: &str = "([^"]*)";$') {
    $second = $Matches[1]
    if ($second -ceq 'tsubame-update.json') { $second = '' }
    elseif ($second -cne 'tsubame-update-2.json') { Fail "lib.rs at $commit names the manifest $second, which this script does not know" }
}
$names = @('tsubame-update.json')
if ($second) { $names += $second }
$bridgeText = ''
if ($second) {
    $bridgeLines = Invoke-Quiet $git.Source @('-C', $root, 'show', "${commit}:packaging/update/bridge.txt")
    if ($LASTEXITCODE -eq 0) { $bridgeText = $bridgeLines -join "`n" }
}
$frozen = [bool]$bridgeText
$signs = $names
if ($frozen) { $signs = @($second) }
$read = Read-Workflow $workflow "at $commit"
$signingMode = $read.Mode
$authenticode = $read.Authenticode
$minimum = $read.Minimum
Write-Host "the tag $Tag is commit $commit (checked out); signing in its release workflow: $signingMode"

# 1. The draft and its files.
$draft = Invoke-Tool $gh.Source @('release', 'view', $Tag, '-R', $Repository, '--json', 'isDraft,assets')
$release = ($draft -join "`n") | ConvertFrom-Json
if (-not $release.isDraft) { Fail "$Tag is not a draft: a published release is not signed afterwards" }
$assets = @($release.assets | ForEach-Object { $_.name })
foreach ($name in $names) {
    if ($assets -notcontains $name) { Fail "the draft $Tag has no $name" }
}
foreach ($name in $signs) {
    if ($assets -contains "$name.sig" -and -not $Force) {
        Fail "the draft $Tag has a signature already ($name.sig; -Force replaces it)"
    }
}
$work = Join-Path ([IO.Path]::GetTempPath()) ("tsubame-sign-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
Write-Host "downloading the draft's files into $work"
$download = @('release', 'download', $Tag, '-R', $Repository, '-D', $work, '-p', 'SHA256SUMS', '-p', '*.msi')
foreach ($name in $names) { $download += @('-p', $name) }
if ($frozen) { $download += @('-p', 'tsubame-update.json.sig') }
Invoke-Tool $gh.Source $download | Out-Null
$manifestPath = Join-Path $work 'tsubame-update.json'
if ($frozen) {
    $bridgeTag = ''
    if ($bridgeText -match '(?m)^tag (v[0-9.]+)$') { $bridgeTag = $Matches[1] }
    foreach ($name in @('tsubame-update.json', 'tsubame-update.json.sig')) {
        if ($bridgeText -notmatch ('(?m)^sha256 ([0-9a-f]{64}) ' + [regex]::Escape($name) + '$')) { Fail "bridge.txt at $commit has no SHA-256 for $name" }
        $want = $Matches[1]
        $got = Get-Sha256 (Join-Path $work $name)
        if ($got -ne $want) { Fail "the draft's $name is not the bridge release's (${bridgeTag}): SHA-256 $got, bridge.txt $want" }
    }
    Write-Host "ok: the draft's tsubame-update.json is the bridge release's ($bridgeTag), as bridge.txt pins it: it stays as it is"
    $manifestPath = Join-Path $work $second
} elseif ($second) {
    if ((Get-Sha256 $manifestPath) -ne (Get-Sha256 (Join-Path $work $second))) {
        Fail "the draft's $second is not the same bytes as its tsubame-update.json"
    }
}
$manifest = [IO.File]::ReadAllText($manifestPath) | ConvertFrom-Json
$createdText = (Invoke-Tool $gh.Source @('release', 'view', $Tag, '-R', $Repository, '--json', 'createdAt', '--jq', '.createdAt')) -join ''
$created = [DateTimeOffset]::Parse($createdText, [Globalization.CultureInfo]::InvariantCulture).ToUnixTimeSeconds()
# The release published last (none only if GitHub says so: its keys sign
# below) and its manifest, if it has one: tsubame-update-2.json when it
# has that, since its tsubame-update.json may be the bridge release's,
# frozen (docs/release-ci.md).
$published = $null
$latest = (Invoke-Quiet $gh.Source @('release', 'view', '-R', $Repository, '--json', 'tagName', '--jq', '.tagName')) -join ''
if ($LASTEXITCODE -ne 0) {
    $why = $script:ErrorOutput -join ' '
    if ($why -notmatch 'not found') { Fail "GitHub did not say which release was published last: $why" }
    $latest = ''
}
if ($latest) {
    $before = Join-Path $work 'published'
    New-Item -ItemType Directory -Path $before | Out-Null
    $latestAssets = (Invoke-Tool $gh.Source @('release', 'view', $latest, '-R', $Repository, '--json', 'assets')) -join "`n" | ConvertFrom-Json
    $latestNames = @($latestAssets.assets | ForEach-Object { $_.name })
    foreach ($name in @('tsubame-update-2.json', 'tsubame-update.json')) {
        if ($latestNames -contains $name) {
            Invoke-Tool $gh.Source @('release', 'download', $latest, '-R', $Repository, '-D', $before, '-p', $name) | Out-Null
            $published = [IO.File]::ReadAllText((Join-Path $before $name)) | ConvertFrom-Json
            break
        }
    }
}

# 2. The manifest against this commit, the draft's date, the published
# manifest, and the draft's files.
function Get-Constant([string]$Name, [string]$From = $keys, [string]$Where = "keys.rs at $commit") {
    if ($From -notmatch "pub const ${Name}: &str = `"([^`"]+)`";") { Fail "no $Name in $Where" }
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
if (-not ($manifest.authenticode -is [bool]) -or $manifest.authenticode -ne $authenticode) {
    Fail "the manifest's authenticode is $($manifest.authenticode), but signing is $signingMode at this commit"
}
$publisher = $manifest.publisher
if (-not ($publisher -is [string]) -or (($publisher -ne '') -ne $authenticode)) {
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
# is at this commit, from this commit, on GitHub's runners, in a run on
# this tag or on main (a release started on main makes the tag itself;
# docs/release-ci.md).
function Test-Provenance([string]$Path) {
    $why = @()
    foreach ($ref in @("refs/tags/$Tag", 'refs/heads/main')) {
        $output = Invoke-Quiet $gh.Source @('attestation', 'verify', $Path, '--repo', $Repository,
            '--signer-workflow', "$Repository/.github/workflows/release.yml", '--source-ref', $ref,
            '--source-digest', $commit, '--signer-digest', $commit, '--deny-self-hosted-runners')
        if ($LASTEXITCODE -eq 0) { return }
        $why += "${ref}: $(($output + $script:ErrorOutput) -join ' ')"
    }
    Fail "$(Split-Path -Leaf $Path) was not made by the release workflow of commit $commit, in a run on $Tag or main: $($why -join '; ')"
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
Write-Host "ok: $(Split-Path -Leaf $manifestPath) was written by the release workflow from $commit"

# 3. The key to sign with: one the installed updaters trust, so from
# keys.rs at the release published last (or at -KeyFrom), not at this
# commit, whose keys may be new. A release that names another spare key
# is signed by the spare they trust (docs/updater.md, "Replacing keys").
if ($KeyFrom) {
    $keyCommit = (Invoke-Quiet $git.Source @('-C', $root, 'rev-parse', '--verify', '--quiet', "$KeyFrom^{commit}")) -join ''
    if ($LASTEXITCODE -ne 0 -or $keyCommit -notmatch '^[0-9a-f]{40}$') { Fail "this clone has no $KeyFrom (-KeyFrom)" }
    $keySource = "$KeyFrom ($keyCommit)"
} elseif ($latest) {
    $keyCommit = (Invoke-Quiet $git.Source @('-C', $root, 'rev-parse', '--verify', '--quiet', "refs/tags/$latest^{commit}")) -join ''
    if ($LASTEXITCODE -ne 0 -or $keyCommit -notmatch '^[0-9a-f]{40}$') {
        Fail "this clone has no tag $latest, the release published last: fetch the tags, or name the trusted keys' commit with -KeyFrom"
    }
    $keySource = "$latest, the release published last ($keyCommit)"
} else {
    $keyCommit = $commit
    $keySource = "$Tag itself (no release published yet)"
}
$trusted = (Invoke-Tool $git.Source @('-C', $root, 'show', "${keyCommit}:crates/tsubame-update/src/keys.rs")) -join "`n"
$trustedWhere = "keys.rs at $keyCommit"
$trustedSigning = Get-Constant 'SIGNING_FINGERPRINT' $trusted $trustedWhere
$trustedSpare = Get-Constant 'SPARE_FINGERPRINT' $trusted $trustedWhere
if ($trustedSpare -cne $spareFingerprint -and -not $Spare) {
    Fail "this release names the spare key $spareFingerprint, the updaters of $keySource trust ${trustedSpare}: sign with -Spare"
}
if ($trustedSigning -cne $signingFingerprint -or $trustedSpare -cne $spareFingerprint) {
    Write-Host "this release changes keys: it is signed with a key the updaters of $keySource trust"
}
$keyName = 'SIGNING'
$fingerprint = $trustedSigning
if ($Spare) {
    $keyName = 'SPARE'
    $fingerprint = $trustedSpare
}
$publicKey = Join-Path $work 'key.pub'
[IO.File]::WriteAllText($publicKey, (Get-Constant $keyName $trusted $trustedWhere) + "`n", (New-Object System.Text.ASCIIEncoding))
$listed = (Invoke-Tool $keygen @('-l', '-E', 'sha256', '-f', $publicKey)) -join ' '
if (-not $listed.Contains(" $fingerprint ")) { Fail "the $($keyName.ToLower()) key's fingerprint is not $fingerprint ($listed)" }

# 4. Sign and verify.
Write-Host ''
Write-Host "the manifest, made from commit $commit (${Tag}):"
Write-Host ([IO.File]::ReadAllText($manifestPath))
Write-Host "signing with the $($keyName.ToLower()) key $fingerprint, from keys.rs at $keySource; the agent asks for approval"
$signature = "$manifestPath.sig"
Invoke-Tool $keygen @('-Y', 'sign', '-n', $Namespace, '-f', $publicKey, $manifestPath) | Out-Null
if (-not (Test-Path -LiteralPath $signature)) { Fail 'ssh-keygen made no signature' }
$allowed = Join-Path $work 'allowed_signers'
[IO.File]::WriteAllText($allowed, "$Namespace " + (Get-Constant $keyName $trusted $trustedWhere) + "`n", (New-Object System.Text.ASCIIEncoding))
$check = Start-Process -FilePath $keygen -NoNewWindow -Wait -PassThru -RedirectStandardInput $manifestPath `
    -RedirectStandardOutput (Join-Path $work 'verify.txt') -RedirectStandardError (Join-Path $work 'verify-errors.txt') `
    -ArgumentList @('-Y', 'verify', '-f', ('"' + $allowed + '"'), '-I', $Namespace, '-n', $Namespace, '-s', ('"' + $signature + '"'))
if ($check.ExitCode -ne 0) { Fail "the signature does not verify: $([IO.File]::ReadAllText((Join-Path $work 'verify-errors.txt')))" }
Write-Host "ok: $([IO.File]::ReadAllText((Join-Path $work 'verify.txt')).Trim())"

# 5. Upload: under both names, if the draft has both (the same bytes);
# only tsubame-update-2.json's after the bridge release.
$upload = @('release', 'upload', $Tag, $signature)
$uploaded = "$(Split-Path -Leaf $manifestPath).sig"
if ($second -and -not $frozen) {
    $copy = Join-Path $work "$second.sig"
    Copy-Item -LiteralPath $signature -Destination $copy
    $upload += $copy
    $uploaded += " and $second.sig"
}
$upload += @('-R', $Repository)
if ($Force) { $upload += '--clobber' }
Invoke-Tool $gh.Source $upload | Out-Null
Write-Host "uploaded $uploaded to the draft $Tag."
Write-Host 'Next: read the draft once more and publish it as the latest release (docs/release.md).'
Remove-Item -LiteralPath $work -Recurse -Force
