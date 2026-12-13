# Windows: check the working tree without installing packages or contacting providers.
[CmdletBinding()]
param([switch]$Bridge)
$ErrorActionPreference = 'Stop'
$originalFlags = $env:RUSTFLAGS
Push-Location (Split-Path $PSScriptRoot)
try {
    python -B tool/check_sources.py
    if ($LASTEXITCODE) { throw 'Source safety check failed' }
    git diff --check HEAD
    if ($LASTEXITCODE) { throw 'Whitespace errors' }
    if ($Bridge) {
        python -B tool/check_bridge.py
        if ($LASTEXITCODE) { throw 'Bridge verification failed' }
    }
    $env:RUSTFLAGS = "$originalFlags -D warnings".Trim()
    cargo check --locked --manifest-path rust/Cargo.toml --all-targets
    if ($LASTEXITCODE) { throw 'Rust check failed' }
    cargo test --locked --manifest-path rust/Cargo.toml
    if ($LASTEXITCODE) { throw 'Rust tests failed' }
    flutter analyze --no-pub
    if ($LASTEXITCODE) { throw 'Flutter analysis failed' }
    flutter test --no-pub --reporter expanded
    if ($LASTEXITCODE) { throw 'Flutter tests failed' }
} finally {
    $env:RUSTFLAGS = $originalFlags
    Pop-Location
}
