# Benchmarks are synthetic, local and opt-in. Do not treat a host timing as a phone SLA.
[CmdletBinding()]
param([ValidateSet(10000, 20000, 50000)][int]$Rows = 20000)
$ErrorActionPreference = 'Stop'
$originalLibrary = $env:LUNA_SQLITE_BENCH_LIB
Push-Location (Split-Path $PSScriptRoot)
try {
    $target = Join-Path $PWD 'rust/target'
    cargo build --locked --manifest-path rust/Cargo.toml --target-dir $target
    if ($LASTEXITCODE) { throw 'Native build failed' }
    $env:LUNA_SQLITE_BENCH_LIB = (Resolve-Path "$target/debug/rust_lib_luna.dll").Path
    flutter test --no-pub tool/benchmark_chat_storage_test.dart --reporter expanded "--dart-define=LUNA_BENCH_ROWS=$Rows"
    if ($LASTEXITCODE) { throw 'Bridge benchmark failed' }
    cargo test --locked --manifest-path rust/Cargo.toml --target-dir $target -- `
        large_history_pages_only_decode_the_requested_slice `
        dated_open_items_and_boundaries_survive_noise_but_closed_items_never_prompt_checkins `
        feed_paging_mutes_and_cascade --nocapture --test-threads=1
    if ($LASTEXITCODE) { throw 'Storage or recall regression' }
} finally {
    $env:LUNA_SQLITE_BENCH_LIB = $originalLibrary
    Pop-Location
}
