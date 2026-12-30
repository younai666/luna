# Preview by default. Close builds first; -Archive is read-only and outside the repo.
[CmdletBinding()]
param(
    [switch]$Apply,
    [ValidateSet('All', 'Build', 'TestCache')]
    [string]$Scope = 'All',
    [string[]]$Archive = @(),
    [switch]$AllowUnarchivedBuildOutputs,
    [switch]$Json
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Split-Path $PSScriptRoot)).Path
$targets = switch ($Scope) {
    'Build' { @('build', '.dart_tool/flutter_build') }
    'TestCache' { @('rust/target', 'build/test_cache', 'tool/__pycache__') }
    default { @('build', 'rust/target', '.dart_tool/flutter_build', 'tool/__pycache__') }
}
$artifacts = @()
$paths = @()
$report = @()
foreach ($relative in $targets) {
    $path = $root
    $missing = $false
    foreach ($component in $relative.Split('/')) {
        $path = Join-Path $path $component
        if (!(Test-Path -LiteralPath $path)) { $missing = $true; break }
        if ((Get-Item -Force -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Linked path: $path"
        }
    }
    if ($missing -or !(Test-Path -LiteralPath $path -PathType Container)) { continue }
    $resolved = (Resolve-Path -LiteralPath $path).Path
    $expected = [IO.Path]::GetFullPath((Join-Path $root $relative))
    if ($resolved -ne $expected) { throw "Unexpected path: $resolved" }
    git -C $root check-ignore -q -- $relative
    if ($LASTEXITCODE) { throw "Not ignored: $relative" }
    $tracked = git -C $root ls-files -- $relative
    if ($LASTEXITCODE -or $tracked) { throw "Cannot establish generated-only path: $relative" }
    $bytes = 0L
    foreach ($entry in (Get-ChildItem -LiteralPath $resolved -Force -Recurse)) {
        if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Linked entry: $($entry.FullName)" }
        if ($entry.PSIsContainer) { continue }
        if ($entry.Name -match '^(\.env(\..*)?|key\.properties|.*\.(jks|p12|pem|keystore|key|luna|db|sqlite3?)(-wal|-shm)?)$') {
            throw "Found protected file: $($entry.FullName)"
        }
        if ($entry.Name -match '\.(apk|aab|symbols)$|^(mapping\.txt|native-debug-symbols\.zip)$') { $artifacts += $entry }
        $bytes += $entry.Length
    }
    $paths += $resolved
    $report += [pscustomobject]@{
        path = $relative
        resolved = $resolved
        bytes = $bytes
        mib = [math]::Round(($bytes / 1MB), 1)
    }
}
if (!$Apply) {
    if ($Json) {
        [pscustomobject]@{
            scope = $Scope
            applied = $false
            total_bytes = ($report | Measure-Object -Property bytes -Sum).Sum
            targets = $report
            artifacts = @($artifacts | ForEach-Object { $_.FullName })
        } | ConvertTo-Json -Depth 4
        return
    }
    foreach ($item in $report) {
        '{0}: {1:N1} MiB' -f $item.resolved, $item.mib
    }
    $artifacts | ForEach-Object { $_.FullName }
    Write-Output 'Preview only. To remove, use -Apply with -Archive directories (or -AllowUnarchivedBuildOutputs for disposable local builds).'
    return
}
if (!$AllowUnarchivedBuildOutputs -and $artifacts.Count -gt 0) {
    $hashes = foreach ($dir in $Archive) {
        $folder = Get-Item -LiteralPath $dir
        if (!$folder.PSIsContainer -or $folder.FullName.StartsWith("$root\", [StringComparison]::OrdinalIgnoreCase) -or
            $folder.FullName -eq $root -or ($folder.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Use a separate archive outside the repository: $dir"
        }
        Get-ChildItem -LiteralPath $folder.FullName -File | Where-Object { !$_.LinkType } | Get-FileHash | ForEach-Object Hash
    }
    foreach ($file in $artifacts) {
        if ((Get-FileHash -LiteralPath $file.FullName).Hash -notin $hashes) { throw "Not archived: $($file.FullName)" }
    }
}
$removed = @()
foreach ($path in $paths) {
    Remove-Item -LiteralPath $path -Recurse -Force
    $removed += $path
    if (!$Json) { Write-Output "Removed $path" }
}
if ($Json) {
    [pscustomobject]@{
        scope = $Scope
        applied = $true
        freed_bytes = ($report | Measure-Object -Property bytes -Sum).Sum
        removed = $removed
    } | ConvertTo-Json -Depth 4
}
