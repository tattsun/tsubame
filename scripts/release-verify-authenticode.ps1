# The Authenticode signatures of a release's MSI, once signing is on
# (release.yml's windows-verify, in a trial or a release; docs/release-ci.md,
# "Authenticode through SignPath (prepared, off)"), on a Windows runner that holds nothing:
#
#     scripts\release-verify-authenticode.ps1 -Msi <signed MSI> -Publisher <name>
#
# 1. The MSI's own signature: valid (Windows' own check, the chain to a
#    root Windows trusts), by the publisher (the signing certificate's
#    common name), with a timestamp.
# 2. Every program and DLL in it, taken out by an administrative
#    installation (msiexec /a, which runs no custom action): each signed
#    the same way. The installer's custom actions DLL lives in the Binary
#    table, which that does not take out: it is not checked here, and the
#    output says so (docs/release-ci.md, "Authenticode through SignPath (prepared, off)").
# 3. The signed MSI installed and removed, quietly, as the updater does.
#
# Windows PowerShell 5.1 and PowerShell 7.

param(
    [Parameter(Mandatory = $true)][string]$Msi,
    [Parameter(Mandatory = $true)][AllowEmptyString()][string]$Publisher
)

$ErrorActionPreference = 'Stop'
$failures = 0

function Problem([string]$Text) {
    Write-Host "PROBLEM: $Text"
    $script:failures++
}

# Valid, by the publisher, timestamped: what the updater will require of
# every installer (docs/updater.md, "The Authenticode check").
function Test-Signature([string]$Path, [string]$Shown) {
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if ($signature.Status -ne 'Valid') {
        Problem "${Shown}: the signature is $($signature.Status) ($($signature.StatusMessage))"
        return
    }
    $name = $signature.SignerCertificate.GetNameInfo([System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false)
    if ($name -ne $Publisher) {
        Problem "${Shown}: signed by '$name', not '$Publisher'"
        return
    }
    if ($null -eq $signature.TimeStamperCertificate) {
        Problem "${Shown}: no timestamp"
        return
    }
    Write-Host "${Shown}: signed by $name, timestamped by $($signature.TimeStamperCertificate.GetNameInfo([System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false))"
}

function Invoke-Msiexec([string[]]$Arguments) {
    $process = Start-Process -FilePath "$env:SystemRoot\System32\msiexec.exe" -ArgumentList $Arguments -Wait -PassThru
    return $process.ExitCode
}

if (-not $Publisher) {
    Write-Host 'PROBLEM: no publisher name (the repository variable PUBLISHER_NAME)'
    exit 1
}
$Msi = (Resolve-Path -LiteralPath $Msi).Path
$work = Join-Path $env:RUNNER_TEMP 'authenticode'
New-Item -ItemType Directory -Force -Path $work | Out-Null

Write-Host '--- the MSI'
Test-Signature $Msi (Split-Path -Leaf $Msi)

Write-Host '--- the programs and DLLs in it'
$extracted = Join-Path $work 'extracted'
$code = Invoke-Msiexec @('/a', "`"$Msi`"", '/qn', "TARGETDIR=`"$extracted`"", '/l*v', "`"$work\extract.log`"")
if ($code -ne 0) {
    Problem "the administrative installation ended with $code (log: $work\extract.log)"
} else {
    # By extension: Windows PowerShell 5.1 ignores -Include beside
    # -LiteralPath.
    $files = @(Get-ChildItem -LiteralPath $extracted -Recurse -File |
        Where-Object { $_.Extension -eq '.exe' -or $_.Extension -eq '.dll' })
    if ($files.Count -eq 0) { Problem 'no program or DLL in the MSI' }
    foreach ($file in $files) {
        Test-Signature $file.FullName $file.FullName.Substring($extracted.Length + 1)
    }
    Write-Host "$($files.Count) programs and DLLs"
}
Write-Host 'not checked here: the custom actions DLL in the Binary table (docs/release-ci.md)'

Write-Host '--- installed and removed'
$code = Invoke-Msiexec @('/i', "`"$Msi`"", '/qn', '/norestart', '/l*v', "`"$work\install.log`"")
if ($code -ne 0 -and $code -ne 3010) {
    Problem "the installation ended with $code (log: $work\install.log)"
} else {
    Write-Host "installed ($code)"
    $code = Invoke-Msiexec @('/x', "`"$Msi`"", '/qn', '/norestart', '/l*v', "`"$work\uninstall.log`"")
    if ($code -ne 0 -and $code -ne 3010) {
        Problem "the removal ended with $code (log: $work\uninstall.log)"
    } else {
        Write-Host "removed ($code)"
    }
}

if ($failures) {
    Write-Host "$failures problems"
    exit 1
}
Write-Host 'every signature checked is valid, by the publisher and timestamped; the signed MSI installs and is removed'
exit 0
