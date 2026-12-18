# Makes and signs the statement that names the CI key of the update
# manifest, by hand, on the owner's own machine (docs/updater.md, "The CI
# key"). The updaters from the bridge release on accept a manifest signed
# by the CI key only if a statement signed by the owner's main key (or
# the spare) names it.
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-ci-key.ps1 -Key ci-key.pub
#     powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-ci-key.ps1 -Revoke
#
#     -Key <file>   the public half of the new CI key (RSA 4096)
#     -Revoke       name no CI key: updaters that read the statement then
#                   accept only manifests signed by the owner's keys
#     -Spare        sign with the spare key instead of the main key
#
# Run it in your own clone, at main (git switch main; git pull). It writes
# packaging\update\ci-key.json and ci-key.json.sig there, with the serial
# after the one committed. Both are public: hand them to Home, which
# commits them and sets CI_KEY_SERIAL_FLOOR in keys.rs to the new serial
# in the same pull request. Needs git; ssh-keygen of OpenSSH 8.1 or later
# (Windows' own, in System32\OpenSSH, if it is there); and the SSH agent
# that holds the owner's key (the password manager's, which asks before
# every use). No private key passes through here: ssh-keygen gets the
# public key and asks the agent to sign.
#
# Stops at the first problem. In order:
#   0. keys.rs is read from the commit checked out (HEAD), not from the
#      working tree;
#   1. the serial is one more than that of packaging/update/ci-key.json at
#      HEAD (1 if there is none), so that the new statement revokes the
#      CI key the old one named;
#   2. the CI key is RSA 4096 and neither of the owner's two keys;
#   3. the statement is written in the form the updater reads
#      (crates/tsubame-update/src/statement.rs, render): ASCII, LF;
#   4. the key to sign with has the fingerprint written next to it in
#      keys.rs; the statement is shown, signed (ssh-keygen -Y sign -n
#      tsubame-update-key) and the signature verified (ssh-keygen -Y
#      verify);
#   5. both files are copied into packaging\update.
#
# Keep this file ASCII-only (see packaging/windows/install.ps1).

[CmdletBinding()]
param(
    [string]$Key,
    [switch]$Revoke,
    [switch]$Spare
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$Namespace = 'tsubame-update-key'

function Fail([string]$Message) {
    Write-Host "error: $Message" -ForegroundColor Red
    exit 1
}

# A program's output as text, its error output in $script:ErrorOutput, its
# exit code in $LASTEXITCODE ('Continue' for this function alone: see
# sign-update-manifest.ps1).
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

if ($Revoke -and $Key) { Fail 'either -Key <ci-key.pub> or -Revoke, not both' }
if (-not $Revoke -and -not $Key) { Fail 'usage: -Key <ci-key.pub> [-Spare], or -Revoke [-Spare]' }
$git = (Get-Command git -ErrorAction SilentlyContinue)
if (-not $git) { Fail 'git is needed' }
$keygen = Join-Path $env:SystemRoot 'System32\OpenSSH\ssh-keygen.exe'
if (-not (Test-Path -LiteralPath $keygen)) {
    $found = Get-Command ssh-keygen -ErrorAction SilentlyContinue
    if (-not $found) { Fail 'ssh-keygen (OpenSSH) is needed' }
    $keygen = $found.Source
}
$ascii = New-Object System.Text.ASCIIEncoding

# 0. This clone, at the commit checked out.
$root = (Invoke-Tool $git.Source @('-C', $PSScriptRoot, 'rev-parse', '--show-toplevel')) -join ''
$head = (Invoke-Tool $git.Source @('-C', $root, 'rev-parse', '--verify', 'HEAD')) -join ''
$keys = (Invoke-Tool $git.Source @('-C', $root, 'show', 'HEAD:crates/tsubame-update/src/keys.rs')) -join "`n"
function Get-Constant([string]$Name) {
    if ($keys -notmatch "pub const ${Name}: &str = `"([^`"]+)`";") { Fail "no $Name in keys.rs at $head" }
    return $Matches[1]
}
$signingFingerprint = Get-Constant 'SIGNING_FINGERPRINT'
$spareFingerprint = Get-Constant 'SPARE_FINGERPRINT'

# 1. The serial.
$previous = 0
$committed = Invoke-Quiet $git.Source @('-C', $root, 'show', 'HEAD:packaging/update/ci-key.json')
if ($LASTEXITCODE -eq 0) {
    if (($committed -join "`n") -notmatch '(?m)^  "serial": (\d+),$') { Fail "packaging/update/ci-key.json at $head has no serial" }
    $previous = [int64]$Matches[1]
}
$serial = $previous + 1

# 2. The CI key.
$named = ''
if (-not $Revoke) {
    if (-not (Test-Path -LiteralPath $Key -PathType Leaf)) { Fail "no file $Key" }
    # .NET reads relative to the process's directory, not PowerShell's.
    $Key = (Resolve-Path -LiteralPath $Key).Path
    if (-not ([IO.File]::ReadAllText($Key)).StartsWith('ssh-rsa ')) { Fail "$Key is not an RSA public key (ssh-rsa)" }
    $listed = (Invoke-Tool $keygen @('-l', '-E', 'sha256', '-f', $Key)) -join ' '
    $parts = $listed -split ' '
    if ($parts[0] -ne '4096') { Fail "$Key has $($parts[0]) bits; the CI key is RSA 4096" }
    $named = $parts[1]
    if ($named -notmatch '^SHA256:[A-Za-z0-9+/]{43}$') { Fail "no SHA-256 fingerprint for $Key ($listed)" }
    if ($named -ceq $signingFingerprint -or $named -ceq $spareFingerprint) {
        Fail "$Key is one of the owner's keys; the CI key is a key of its own"
    }
}

# 3. The statement.
$made = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$work = Join-Path ([IO.Path]::GetTempPath()) ("tsubame-ci-key-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$statement = Join-Path $work 'ci-key.json'
$text = "{`n  `"format`": 1,`n  `"product`": `"tsubame`",`n  `"purpose`": `"update-ci-key`",`n  `"serial`": $serial,`n  `"key`": `"$named`",`n  `"made`": $made`n}`n"
[IO.File]::WriteAllText($statement, $text, $ascii)

# 4. Sign and verify.
$keyName = 'SIGNING'
$fingerprint = $signingFingerprint
if ($Spare) {
    $keyName = 'SPARE'
    $fingerprint = $spareFingerprint
}
$publicKey = Join-Path $work 'key.pub'
[IO.File]::WriteAllText($publicKey, (Get-Constant $keyName) + "`n", $ascii)
$listed = (Invoke-Tool $keygen @('-l', '-E', 'sha256', '-f', $publicKey)) -join ' '
if (-not $listed.Contains(" $fingerprint ")) { Fail "the $($keyName.ToLower()) key's fingerprint is not $fingerprint ($listed)" }
Write-Host "the statement, serial $serial (the one committed: $previous):"
Write-Host $text
Write-Host "signing with the $($keyName.ToLower()) key $fingerprint, from keys.rs at $head; the agent asks for approval"
$signature = "$statement.sig"
Invoke-Tool $keygen @('-Y', 'sign', '-n', $Namespace, '-f', $publicKey, $statement) | Out-Null
if (-not (Test-Path -LiteralPath $signature)) { Fail 'ssh-keygen made no signature' }
$allowed = Join-Path $work 'allowed_signers'
[IO.File]::WriteAllText($allowed, "owner namespaces=`"$Namespace`" " + (Get-Constant $keyName) + "`n", $ascii)
$check = Start-Process -FilePath $keygen -NoNewWindow -Wait -PassThru -RedirectStandardInput $statement `
    -RedirectStandardOutput (Join-Path $work 'verify.txt') -RedirectStandardError (Join-Path $work 'verify-errors.txt') `
    -ArgumentList @('-Y', 'verify', '-f', ('"' + $allowed + '"'), '-I', 'owner', '-n', $Namespace, '-s', ('"' + $signature + '"'))
if ($check.ExitCode -ne 0) { Fail "the signature does not verify: $([IO.File]::ReadAllText((Join-Path $work 'verify-errors.txt')))" }
Write-Host "ok: $([IO.File]::ReadAllText((Join-Path $work 'verify.txt')).Trim())"

# 5. Into the clone.
$into = Join-Path $root 'packaging\update'
New-Item -ItemType Directory -Force -Path $into | Out-Null
Copy-Item -LiteralPath $statement -Destination (Join-Path $into 'ci-key.json') -Force
Copy-Item -LiteralPath $signature -Destination (Join-Path $into 'ci-key.json.sig') -Force
Remove-Item -LiteralPath $work -Recurse -Force
Write-Host "wrote packaging\update\ci-key.json and ci-key.json.sig (serial $serial)."
Write-Host "Next: hand both files to Home, which commits them with CI_KEY_SERIAL_FLOOR = $serial in keys.rs."
