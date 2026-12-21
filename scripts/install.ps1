# Install or upgrade with -Tag vX.Y.Z [-ArchiveDir DIR], or remove with -Uninstall.
[CmdletBinding(DefaultParameterSetName = 'Install')]
param(
    [Parameter(ParameterSetName = 'Install', Position = 0)] [string]$Tag,
    [Parameter(ParameterSetName = 'Install')] [ValidateNotNullOrEmpty()] [string]$ArchiveDir,
    [Parameter(ParameterSetName = 'Remove', Mandatory)] [switch]$Uninstall
)
$ErrorActionPreference = 'Stop'
if (!$Uninstall -and $Tag -cnotmatch '\Av[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?\z') {
    throw 'Usage: .\scripts\install.ps1 -Tag vX.Y.Z [-ArchiveDir DIR] | -Uninstall'
}
$arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
if ([Environment]::OSVersion.Platform -ne 'Win32NT' -or $arch -ne 'AMD64') {
    throw 'Requires Windows x86-64.'
}
if (![IO.Path]::IsPathRooted($env:LOCALAPPDATA)) { throw 'LOCALAPPDATA must be an absolute path.' }
$prefix = Join-Path $env:LOCALAPPDATA 'Programs\LazyDefra'
$files = @('bin\lazydefra.exe', 'share\man\man1\lazydefra.1', 'share\man\man5\lazydefra.5')
$members = @('lazydefra.exe', 'man/lazydefra.1', 'man/lazydefra.5')
if ($Tag -notin 'v0.2.0-rc.1', 'v0.2.0-rc.2') {
    foreach ($name in 'LICENSE-MIT', 'LICENSE-APACHE', 'THIRD-PARTY-NOTICES.txt', 'COPYRIGHT-library.html') {
        $files += "share\lazydefra\$name"
        $members += $name
    }
}
$receipt = Join-Path $prefix 'install.sha256'

function Test-RegularFile($item) {
    return !$item.PSIsContainer -and !($item.Attributes -band [IO.FileAttributes]::ReparsePoint)
}

# The receipt records hashes, never authoritative destination paths.
$recorded = @{}
if (Test-Path -LiteralPath $receipt) {
    if (!(Test-RegularFile (Get-Item -Force -LiteralPath $receipt))) { throw "Invalid receipt: $receipt" }
    $lines = [IO.File]::ReadAllLines($receipt)
    if ($lines.Count -notin 3, $files.Count) { throw "Invalid receipt: $receipt" }
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $pattern = '^([0-9a-fA-F]{64})  ' + [regex]::Escape($files[$i]) + '$'
        if ($lines[$i] -cnotmatch $pattern) { throw "Invalid receipt: $receipt" }
        $recorded[$files[$i]] = $Matches[1]
    }
} elseif ($Uninstall) {
    Write-Output 'No script installation found.'
    return
}
foreach ($file in $files) {
    $path = Join-Path $prefix $file
    if (!(Test-Path -LiteralPath $path)) { continue }
    if (!$recorded[$file] -or !(Test-RegularFile (Get-Item -Force -LiteralPath $path)) -or
        (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $recorded[$file]) {
        if (!$Uninstall) { throw "Refusing to replace unmanaged or modified file: $path" }
        Write-Warning "Keeping modified file: $path"
    } elseif ($Uninstall) {
        Remove-Item -LiteralPath $path
    }
}
if ($Uninstall) {
    Remove-Item -LiteralPath $receipt
    Write-Output 'Removed script-managed LazyDefra files.'
    return
}

$work = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
$null = New-Item -ItemType Directory -Path $work
try {
    $archive = "lazydefra-$Tag-x86_64-pc-windows-msvc.tar.gz"
    foreach ($name in 'SHA256SUMS', $archive) {
        $out = Join-Path $work $name
        if ($ArchiveDir) {
            Copy-Item -LiteralPath (Join-Path $ArchiveDir $name) -Destination $out
        } else {
            $url = "https://github.com/sourcenetwork/lazydefra/releases/download/$Tag/$name"
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $out
        }
    }
    $pattern = '^([0-9a-fA-F]{64}) [ *]' + [regex]::Escape($archive) + '$'
    $expected = @(foreach ($line in [IO.File]::ReadAllLines("$work\SHA256SUMS")) {
        if ($line -cmatch $pattern) { $Matches[1] }
    })
    if ($expected.Count -ne 1) { throw "Expected one SHA256SUMS entry for $archive" }
    if ((Get-FileHash -LiteralPath "$work\$archive" -Algorithm SHA256).Hash -ne $expected[0]) {
        throw "SHA256 mismatch for $archive"
    }

    # Use Windows tar, not Git Bash's tar which can interpret drive letters as remote hosts.
    & "$env:SystemRoot\System32\tar.exe" -xzf "$work\$archive" -C $work @members
    if ($LASTEXITCODE -ne 0) { throw "Could not extract $archive" }
    $sources = foreach ($member in $members) { Join-Path $work $member }
    [string[]]$lines = for ($i = 0; $i -lt $files.Count; $i++) {
        $item = Get-Item -Force -LiteralPath $sources[$i]
        if (!(Test-RegularFile $item) -or !$item.Length) { throw "Invalid archive member: $item" }
        $digest = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash
        "$digest  $($files[$i])"
    }
    for ($i = 0; $i -lt $files.Count; $i++) {
        $path = Join-Path $prefix $files[$i]
        $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
        Move-Item -LiteralPath $sources[$i] -Destination $path -Force
    }
    [IO.File]::WriteAllLines($receipt, $lines)
    Write-Output "Installed LazyDefra $Tag in $prefix\bin. Ensure this directory is on PATH."
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}
