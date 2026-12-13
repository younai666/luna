# Preview by default. Close builds first; -Archive is read-only and outside the repo.
[CmdletBinding()]
param([switch]$Apply, [string[]]$Archive = @())
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Split-Path $PSScriptRoot)).Path
$targets = @('build', 'rust/target', '.dart_tool/flutter_build')
$artifacts = @()
$paths = @()
foreach ($relative in $targets) {
    $path = $root
    foreach ($component in $relative.Split('/')) {
        $path = Join-Path $path $component
        if (!(Test-Path -LiteralPath $path)) { break }
        if ((Get-Item -Force -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Linked path: $path"
        }
    }
    if (!(Test-Path -LiteralPath $path -PathType Container)) { continue }
    $resolved = (Resolve-Path -LiteralPath $path).Path
    if ($resolved -ne [IO.Path]::GetFullPath((Join-Path $root $relative))) { throw "Unexpected path: $resolved" }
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
    '{0}: {1:N1} MiB' -f $resolved, ($bytes / 1MB)
}
if (!$Apply) {
    $artifacts | ForEach-Object { $_.FullName }
    Write-Output 'Preview only. To remove, use -Apply and supply -Archive directories with matching copies.'
    return
}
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
foreach ($path in $paths) {
    Remove-Item -LiteralPath $path -Recurse -Force
    Write-Output "Removed $path"
}
