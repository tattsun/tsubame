# Reads the dumps a check wrote with Microsoft's console debugger (cdb, from
# the Windows SDK) and Microsoft's symbol server. Run by windows.yml's job
# `read-dump` (docs/ci.md, "A program that stops answering"):
#
#   read-dump.ps1 -Evidence <dir> -Package <dir> -Built <dir> -Symbols <dir> -Out <dir>
#
# -Evidence is an unpacked `windows-probe-evidence` artifact: each
# `<name>.dmp` in it (crates/tsubame-settings/src/bin/check/hang.rs) has a
# `<name>-stacks.txt` beside it, whose first thread is the window's thread.
# -Package is the unpacked `tsubame-windows` artifact of the same run: the
# files that were running. -Built is the release directory of the same
# code built again on this runner, for its symbols (the package has none).
# A rebuilt file's symbols are used only if its code is the package's: the
# section `.text` the same byte for byte, or at least the bytes around
# every address of it in the stacks. -Symbols is where symbols are kept
# while the job runs; -Out gets the debugger's text, one file per dump,
# and what was compared.
#
# Windows' own frames are named from the symbol server: the exact symbols
# of the very DLLs in the dump, found by the identity the dump records for
# each module, whichever Windows this runner has.

param(
    [Parameter(Mandatory = $true)] [string] $Evidence,
    [Parameter(Mandatory = $true)] [string] $Package,
    [Parameter(Mandatory = $true)] [string] $Built,
    [Parameter(Mandatory = $true)] [string] $Symbols,
    [Parameter(Mandatory = $true)] [string] $Out
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$server = 'https://msdl.microsoft.com/download/symbols'
# tsubame's x64 files: the name a stack gives, where the package has it,
# and the symbols' name in the build.
$ours = @(
    @{ Module = 'tsubame-settings.exe'; File = 'tsubame-settings.exe'; Pdb = 'tsubame_settings.pdb' },
    @{ Module = 'tsubame_tsf.dll'; File = 'x64\tsubame_tsf.dll'; Pdb = 'tsubame_tsf.pdb' },
    @{ Module = 'tsubame-host.exe'; File = 'tsubame-host.exe'; Pdb = 'tsubame_host.pdb' },
    @{ Module = 'tsubame-update.exe'; File = 'tsubame-update.exe'; Pdb = 'tsubame_update.pdb' }
)

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$utf8 = New-Object System.Text.UTF8Encoding($false)
$report = New-Object System.Collections.Generic.List[string]
function Say([string] $line) {
    Write-Host $line
    $report.Add($line)
}

# A PE file's sections: name, where in memory, where in the file, and a
# hash of what the file holds of it.
function Read-Pe([string] $path) {
    $bytes = [IO.File]::ReadAllBytes($path)
    $pe = [BitConverter]::ToInt32($bytes, 0x3c)
    if ([BitConverter]::ToUInt32($bytes, $pe) -ne 0x4550) { throw "$path is not a PE file" }
    $count = [BitConverter]::ToUInt16($bytes, $pe + 6)
    $optional = [BitConverter]::ToUInt16($bytes, $pe + 20)
    $table = $pe + 24 + $optional
    $sha = [Security.Cryptography.SHA256]::Create()
    $sections = @()
    for ($i = 0; $i -lt $count; $i++) {
        $at = $table + 40 * $i
        $virtualSize = [int64][BitConverter]::ToUInt32($bytes, $at + 8)
        $rawSize = [int64][BitConverter]::ToUInt32($bytes, $at + 16)
        $raw = [int64][BitConverter]::ToUInt32($bytes, $at + 20)
        $held = [Math]::Min($virtualSize, $rawSize)
        $sections += New-Object PSObject -Property @{
            Name = [Text.Encoding]::ASCII.GetString($bytes, $at, 8).TrimEnd([char]0)
            Rva = [int64][BitConverter]::ToUInt32($bytes, $at + 12)
            Size = $virtualSize
            Raw = $raw
            Held = $held
            Hash = ([BitConverter]::ToString($sha.ComputeHash($bytes, [int]$raw, [int]$held)) -replace '-', '')
        }
    }
    New-Object PSObject -Property @{ Bytes = $bytes; Sections = $sections }
}

# The bytes of `$file` from `$before` before the address `$rva` to `$after`
# after it, as far as they lie in one section the file holds; $null if
# the address is in none.
function Bytes-Around($file, [int64] $rva, [int] $before, [int] $after) {
    foreach ($section in $file.Sections) {
        if ($rva -ge $section.Rva -and $rva -lt $section.Rva + $section.Held) {
            $from = [Math]::Max($section.Rva, $rva - $before)
            $to = [Math]::Min($section.Rva + $section.Held, $rva + $after)
            $start = $section.Raw + ($from - $section.Rva)
            $length = [int]($to - $from)
            $slice = New-Object byte[] $length
            [Array]::Copy($file.Bytes, [int]$start, $slice, [int]0, [int]$length)
            return [BitConverter]::ToString($slice)
        }
    }
    return $null
}

$stacks = @(Get-ChildItem -Path $Evidence -Recurse -Filter '*-stacks.txt')
$dumps = @(Get-ChildItem -Path $Evidence -Recurse -Filter '*.dmp')
Say "dumps: $($dumps.Count) ($(@($dumps | ForEach-Object { $_.Name }) -join ', '))"
if ($dumps.Count -eq 0) { Say 'error: no dump in the evidence'; exit 1 }

# Every address the stacks name in a file of ours.
$addresses = @{}
foreach ($stackFile in $stacks) {
    foreach ($match in [regex]::Matches([IO.File]::ReadAllText($stackFile.FullName), '(?m)\s(tsubame[\w.-]*\.(?:exe|dll))\+0x([0-9a-f]+)')) {
        $module = $match.Groups[1].Value
        if (-not $addresses.ContainsKey($module)) { $addresses[$module] = New-Object System.Collections.Generic.List[int64] }
        $addresses[$module].Add([Convert]::ToInt64($match.Groups[2].Value, 16))
    }
}

# Which rebuilt symbols describe the package's code.
$mine = Join-Path $Symbols 'tsubame'
New-Item -ItemType Directory -Force -Path $mine | Out-Null
Say ''
Say 'tsubame''s files, as that run built them and as built here:'
foreach ($file in $ours) {
    $shipped = Join-Path $Package $file.File
    $rebuilt = Join-Path $Built (Split-Path $file.File -Leaf)
    $pdb = Join-Path $Built $file.Pdb
    if (-not (Test-Path $shipped) -or -not (Test-Path $rebuilt) -or -not (Test-Path $pdb)) {
        Say "  $($file.Module): not compared (package: $(Test-Path $shipped), build: $(Test-Path $rebuilt), symbols: $(Test-Path $pdb))"
        continue
    }
    $a = Read-Pe $shipped
    $b = Read-Pe $rebuilt
    $differ = @()
    foreach ($section in $a.Sections) {
        $other = @($b.Sections | Where-Object { $_.Name -eq $section.Name })
        if ($other.Count -ne 1 -or $other[0].Hash -ne $section.Hash -or $other[0].Rva -ne $section.Rva) { $differ += $section.Name }
    }
    $codeSame = -not ($differ -contains '.text')
    $frames = @()
    if ($addresses.ContainsKey($file.Module)) { $frames = @($addresses[$file.Module] | Sort-Object -Unique) }
    $same = @($frames | Where-Object {
        $here = Bytes-Around $a $_ 48 16
        $here -and $here -eq (Bytes-Around $b $_ 48 16)
    })
    $sectionNote = if ($differ.Count) { "sections that differ: $($differ -join ', ')" } else { 'every section the same' }
    Say "  $($file.Module): $sectionNote; the bytes around $($same.Count) of the $($frames.Count) address(es) in the stacks are the same"
    if ($codeSame -or ($frames.Count -gt 0 -and $same.Count -eq $frames.Count)) {
        Copy-Item -Path $pdb -Destination $mine
        Say "    its symbols are used$(if (-not $codeSame) { ' (checked at the stacks'' addresses only)' })"
    } else {
        Say '    its symbols are not used: they would name code that was not running'
    }
}

$cdb = @(
    (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\Debuggers\x64\cdb.exe'),
    (Join-Path $env:ProgramFiles 'Windows Kits\10\Debuggers\x64\cdb.exe')
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $cdb) {
    Say 'error: no cdb.exe (Debugging Tools for Windows) on this runner; Windows Kits has:'
    Get-ChildItem -Path (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10') -ErrorAction SilentlyContinue | ForEach-Object { Say "  $($_.Name)" }
    exit 1
}
Say ''
Say "debugger: $cdb $((Get-Item $cdb).VersionInfo.FileVersion)"
# The symbols of tsubame's files built here are not those of the files that
# ran (another build, so another identity), however equal the code:
# SYMOPT_LOAD_ANYTHING (0x40) lets the debugger take them. Microsoft's come
# from the server by the identity in the dump, so they always match.
$symbolPath = "srv*$(Join-Path $Symbols 'microsoft')*$server;$mine"
$imagePath = "$Package;$(Join-Path $Package 'x64');srv*$(Join-Path $Symbols 'microsoft')*$server"

$failed = $false
foreach ($dump in $dumps) {
    $base = [IO.Path]::GetFileNameWithoutExtension($dump.Name)
    $stack = Join-Path $dump.DirectoryName "$base-stacks.txt"
    $thread = $null
    if (Test-Path $stack) {
        $first = Select-String -Path $stack -Pattern '^thread (\d+) \(the window''s thread\)' | Select-Object -First 1
        if ($first) { $thread = $first.Matches[0].Groups[1].Value }
    }
    $commands = New-Object System.Collections.Generic.List[string]
    $commands.Add('.symopt+ 0x40')
    $commands.Add('.reload')
    $commands.Add('.echo ==== the dump')
    $commands.Add('.time')
    $commands.Add('vertarget')
    $commands.Add('.echo ==== modules')
    foreach ($module in 'tsubame*', 'comctl32*', 'msvcrt', 'user32', 'uxtheme', 'ntdll', 'win32u') { $commands.Add("lmv m $module") }
    $commands.Add('.echo ==== the threads'' times (user, kernel, since each started)')
    $commands.Add('!runaway 7')
    $commands.Add('.echo ==== every thread')
    $commands.Add('~* kn 100')
    if ($thread) {
        $commands.Add(".echo ==== the window's thread ($thread)")
        $commands.Add("~~[0n$thread]s")
        $commands.Add('kn 100')
        $commands.Add('.echo ---- its registers, and the strings the first two arguments point to if the dump has them')
        $commands.Add('r')
        $commands.Add('du @rcx L80')
        $commands.Add('du @rdx L80')
        $commands.Add('.echo ---- its stack memory, with what each word points into')
        $commands.Add('dps @rsp L400')
        for ($frame = 0; $frame -lt 16; $frame++) {
            $commands.Add(".echo ---- frame $frame")
            if ($frame -lt 4) {
                # The innermost functions whole, with the registers at each.
                $commands.Add(".frame /r 0n$frame")
                $commands.Add('uf @$scopeip')
            } else {
                $commands.Add(".frame 0n$frame")
                $commands.Add('uf /c @$scopeip')
            }
        }
    }
    $commands.Add('.echo ==== handles by type')
    $commands.Add('!handle 0 0')
    $commands.Add('.echo ==== the debugger''s own analysis')
    $commands.Add('!analyze -v -hang')
    $commands.Add('q')
    $commandFile = Join-Path $Symbols "$base-commands.txt"
    [IO.File]::WriteAllLines($commandFile, $commands, (New-Object System.Text.ASCIIEncoding))

    $log = Join-Path $Symbols "$base-cdb.log"
    $arguments = @('-z', $dump.FullName, '-y', $symbolPath, '-i', $imagePath, '-lines', '-logo', $log, '-cf', $commandFile) |
        ForEach-Object { '"' + $_ + '"' }
    Say ''
    Say "reading $($dump.Name) (the window's thread: $(if ($thread) { $thread } else { 'not named' }))"
    $process = Start-Process -FilePath $cdb -ArgumentList $arguments -NoNewWindow -PassThru `
        -RedirectStandardOutput (Join-Path $Symbols "$base-stdout.txt") -RedirectStandardError (Join-Path $Symbols "$base-stderr.txt")
    if (-not $process.WaitForExit(20 * 60 * 1000)) {
        $process.Kill()
        Say "  the debugger did not finish within 20 minutes"
        $failed = $true
    }
    if (Test-Path $log) {
        # As UTF-8, like the rest of the job's text.
        $output = [IO.File]::ReadAllText($log, [Text.Encoding]::Default)
        [IO.File]::WriteAllText((Join-Path $Out "$base-cdb.txt"), $output, $utf8)
        Write-Host $output
        $summary = $env:GITHUB_STEP_SUMMARY
        if ($summary) {
            $parts = [regex]::Matches($output, '(?s)(==== the threads'' times.*?)(?=\n[^\n]*==== every thread)|(==== the window''s thread.*?)(?=\n[^\n]*---- its registers)')
            $body = "### $($dump.Name)`n`n``````n" + (@($parts | ForEach-Object { $_.Value.Trim() }) -join "`n`n") + "`n``````n"
            [IO.File]::AppendAllText($summary, $body, $utf8)
        }
    } else {
        Say '  the debugger wrote no log'
        $failed = $true
    }
}

[IO.File]::WriteAllLines((Join-Path $Out 'read-dump.txt'), $report, $utf8)
if ($failed) { exit 1 }
exit 0
