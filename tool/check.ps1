# Windows: check the working tree without installing packages or contacting providers.
# Runs independent verification lanes in parallel and enforces warnings-as-errors on
# rust_lib_luna without mutating RUSTFLAGS (preserving shared dependency fingerprints
# across check.ps1 and benchmark.ps1). Compatible with Windows PowerShell 5.1 and 7+.
[CmdletBinding()]
param(
    [switch]$Bridge,
    [switch]$ForceBridge,
    [switch]$Clippy,
    [switch]$Deny,
    [switch]$Shear,
    [switch]$Json,
    [int]$FlutterJobs = 0
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Split-Path $PSScriptRoot)).Path
$totalWatch = [Diagnostics.Stopwatch]::StartNew()
$useThreadJob = [bool](Get-Command Start-ThreadJob -ErrorAction SilentlyContinue)

function Start-LunaLane {
    param([string]$Name, [scriptblock]$ScriptBlock, [object[]]$ArgumentList)
    if ($useThreadJob) {
        Start-ThreadJob -Name $Name -ScriptBlock $ScriptBlock -ArgumentList $ArgumentList
    } else {
        Start-Job -Name $Name -ScriptBlock $ScriptBlock -ArgumentList $ArgumentList
    }
}

$laneSourcesScript = {
    param([string]$Root)
    $ErrorActionPreference = 'Stop'
    Set-Location -LiteralPath $Root
    $stages = [System.Collections.Generic.List[object]]::new()
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $out = (& python -B tool/check_sources.py 2>&1 | Out-String).Trim()
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prev
    }
    $sw.Stop()
    $stages.Add([pscustomobject]@{ Name = 'check_sources'; Seconds = $sw.Elapsed.TotalSeconds; Output = $out })
    if ($code -ne 0) {
        return [pscustomobject]@{ Ok = $false; Error = "Source safety check failed:`n$out"; Stages = $stages }
    }
    $sw.Restart()
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $diffOut = (& git diff --check HEAD 2>&1 | Out-String).Trim()
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prev
    }
    $sw.Stop()
    $stages.Add([pscustomobject]@{ Name = 'git_diff_check'; Seconds = $sw.Elapsed.TotalSeconds; Output = $diffOut })
    if ($code -ne 0) {
        return [pscustomobject]@{ Ok = $false; Error = "Whitespace errors:`n$diffOut"; Stages = $stages }
    }
    return [pscustomobject]@{ Ok = $true; Error = $null; Stages = $stages }
}

$laneBridgeScript = {
    param([string]$Root, [bool]$Force)
    $ErrorActionPreference = 'Stop'
    Set-Location -LiteralPath $Root
    $stages = [System.Collections.Generic.List[object]]::new()
    $argsList = @('-B', 'tool/check_bridge.py')
    if ($Force) { $argsList += '--force' }
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $out = (& python @argsList 2>&1 | Out-String).Trim()
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prev
    }
    $sw.Stop()
    $stages.Add([pscustomobject]@{ Name = 'check_bridge'; Seconds = $sw.Elapsed.TotalSeconds; Output = $out })
    if ($code -ne 0) {
        return [pscustomobject]@{ Ok = $false; Error = "Bridge verification failed:`n$out"; Stages = $stages }
    }
    return [pscustomobject]@{ Ok = $true; Error = $null; Stages = $stages }
}

$laneRustScript = {
    param([string]$Root, [bool]$RunClippy, [bool]$RunDeny, [bool]$RunShear)
    $ErrorActionPreference = 'Stop'
    Set-Location -LiteralPath $Root
    $manifestPath = Join-Path $Root 'rust/Cargo.toml'
    $manifestNorm = [IO.Path]::GetFullPath($manifestPath).ToLowerInvariant()
    $stages = [System.Collections.Generic.List[object]]::new()

    function Invoke-CargoDenyWarnings {
        param([string[]]$CargoArgs, [string]$Label)
        $swLocal = [Diagnostics.Stopwatch]::StartNew()
        $prev = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try {
            $raw = & cargo @CargoArgs 2>&1
            $code = $LASTEXITCODE
        } finally {
            $ErrorActionPreference = $prev
        }
        $swLocal.Stop()
        $warnings = [System.Collections.Generic.List[string]]::new()
        $errors = [System.Collections.Generic.List[string]]::new()
        $rawTail = [System.Collections.Generic.List[string]]::new()
        foreach ($entry in $raw) {
            if ($entry -is [System.Management.Automation.ErrorRecord]) {
                $rawTail.Add([string]$entry)
                continue
            }
            $line = [string]$entry
            if ($line.StartsWith('{')) {
                try {
                    $msg = $line | ConvertFrom-Json
                    if ($msg.reason -eq 'compiler-message' -and $msg.manifest_path) {
                        $pkgNorm = [IO.Path]::GetFullPath([string]$msg.manifest_path).ToLowerInvariant()
                        if ($pkgNorm -eq $manifestNorm) {
                            if ($msg.message.level -eq 'warning') {
                                $warnings.Add([string]$msg.message.rendered)
                            } elseif ($msg.message.level -eq 'error') {
                                $errors.Add([string]$msg.message.rendered)
                            }
                        }
                    }
                    continue
                } catch {
                }
            }
            if ($line.Trim()) { $rawTail.Add($line) }
        }
        if ($code -ne 0 -or $errors.Count -gt 0) {
            $detail = (($errors + $rawTail) | Where-Object { $_ }) -join "`n"
            return [pscustomobject]@{ Ok = $false; Seconds = $swLocal.Elapsed.TotalSeconds; Error = "$Label failed (exit $code):`n$detail"; Output = '' }
        }
        if ($warnings.Count -gt 0) {
            $detail = $warnings -join "`n"
            return [pscustomobject]@{ Ok = $false; Seconds = $swLocal.Elapsed.TotalSeconds; Error = "$Label emitted warnings (warnings denied):`n$detail"; Output = '' }
        }
        return [pscustomobject]@{ Ok = $true; Seconds = $swLocal.Elapsed.TotalSeconds; Error = $null; Output = '' }
    }

    function Invoke-SimpleTool {
        param([string]$Label, [string]$Exe, [string[]]$ToolArgs)
        $swLocal = [Diagnostics.Stopwatch]::StartNew()
        $prev = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try {
            $out = (& $Exe @ToolArgs 2>&1 | Out-String).Trim()
            $code = $LASTEXITCODE
        } finally {
            $ErrorActionPreference = $prev
        }
        $swLocal.Stop()
        if ($code -ne 0) {
            return [pscustomobject]@{ Ok = $false; Seconds = $swLocal.Elapsed.TotalSeconds; Error = "$Label failed (exit $code):`n$out"; Output = $out }
        }
        return [pscustomobject]@{ Ok = $true; Seconds = $swLocal.Elapsed.TotalSeconds; Error = $null; Output = $out }
    }

    $res = Invoke-CargoDenyWarnings -CargoArgs @('check', '--locked', '--manifest-path', 'rust/Cargo.toml', '--lib', '--message-format=json') -Label 'Rust lib check'
    $stages.Add([pscustomobject]@{ Name = 'cargo_check_lib'; Seconds = $res.Seconds; Output = $res.Output })
    if (-not $res.Ok) { return [pscustomobject]@{ Ok = $false; Error = $res.Error; Stages = $stages } }

    $res = Invoke-CargoDenyWarnings -CargoArgs @('test', '--locked', '--manifest-path', 'rust/Cargo.toml', '--no-run', '--message-format=json') -Label 'Rust test build'
    $stages.Add([pscustomobject]@{ Name = 'cargo_test_build'; Seconds = $res.Seconds; Output = $res.Output })
    if (-not $res.Ok) { return [pscustomobject]@{ Ok = $false; Error = $res.Error; Stages = $stages } }

    if ($RunClippy) {
        $res = Invoke-SimpleTool -Label 'cargo clippy' -Exe 'cargo' -ToolArgs @('clippy', '--locked', '--manifest-path', 'rust/Cargo.toml', '--all-targets', '--', '-D', 'warnings')
        $stages.Add([pscustomobject]@{ Name = 'cargo_clippy'; Seconds = $res.Seconds; Output = $res.Output })
        if (-not $res.Ok) { return [pscustomobject]@{ Ok = $false; Error = $res.Error; Stages = $stages } }
    }
    if ($RunDeny) {
        $res = Invoke-SimpleTool -Label 'cargo deny' -Exe 'cargo' -ToolArgs @('deny', '--manifest-path', 'rust/Cargo.toml', 'check')
        $stages.Add([pscustomobject]@{ Name = 'cargo_deny'; Seconds = $res.Seconds; Output = $res.Output })
        if (-not $res.Ok) { return [pscustomobject]@{ Ok = $false; Error = $res.Error; Stages = $stages } }
    }
    if ($RunShear) {
        $res = Invoke-SimpleTool -Label 'cargo shear' -Exe 'cargo' -ToolArgs @('shear', '--manifest-path', 'rust/Cargo.toml')
        $stages.Add([pscustomobject]@{ Name = 'cargo_shear'; Seconds = $res.Seconds; Output = $res.Output })
        if (-not $res.Ok) { return [pscustomobject]@{ Ok = $false; Error = $res.Error; Stages = $stages } }
    }

    $sw = [Diagnostics.Stopwatch]::StartNew()
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $testOut = (& cargo test --locked --manifest-path rust/Cargo.toml 2>&1 | Out-String).Trim()
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prev
    }
    $sw.Stop()
    $summaryLine = ($testOut -split "`r?`n" | Where-Object { $_ -match '^test result:' } | Select-Object -Last 1)
    $stages.Add([pscustomobject]@{ Name = 'cargo_test_run'; Seconds = $sw.Elapsed.TotalSeconds; Output = [string]$summaryLine })
    if ($code -ne 0) {
        return [pscustomobject]@{ Ok = $false; Error = "Rust tests failed:`n$testOut"; Stages = $stages }
    }
    return [pscustomobject]@{ Ok = $true; Error = $null; Stages = $stages }
}

$laneDartScript = {
    param([string]$Root, [int]$Jobs)
    $ErrorActionPreference = 'Stop'
    Set-Location -LiteralPath $Root
    $stages = [System.Collections.Generic.List[object]]::new()

    $sw = [Diagnostics.Stopwatch]::StartNew()
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $analyzeOut = (& flutter analyze --no-pub 2>&1 | Out-String).Trim()
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prev
    }
    $sw.Stop()
    $stages.Add([pscustomobject]@{ Name = 'flutter_analyze'; Seconds = $sw.Elapsed.TotalSeconds; Output = $analyzeOut })
    if ($code -ne 0) {
        return [pscustomobject]@{ Ok = $false; Error = "Flutter analysis failed:`n$analyzeOut"; Stages = $stages }
    }

    $testArgs = @('test', '--no-pub', '--reporter', 'expanded')
    if ($Jobs -gt 0) {
        $testArgs += @('-j', [string]$Jobs)
    }
    $sw.Restart()
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $testOut = (& flutter @testArgs 2>&1 | Out-String).Trim()
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prev
    }
    $sw.Stop()
    $summaryLine = ($testOut -split "`r?`n" | Where-Object { $_ -match 'All tests passed|Some tests failed' } | Select-Object -Last 1)
    $stages.Add([pscustomobject]@{ Name = 'flutter_test'; Seconds = $sw.Elapsed.TotalSeconds; Output = [string]$summaryLine })
    if ($code -ne 0) {
        return [pscustomobject]@{ Ok = $false; Error = "Flutter tests failed:`n$testOut"; Stages = $stages }
    }
    return [pscustomobject]@{ Ok = $true; Error = $null; Stages = $stages }
}

$jobs = [System.Collections.Generic.List[object]]::new()
$results = [System.Collections.Generic.List[object]]::new()
$failures = [System.Collections.Generic.List[string]]::new()
$bridgeJob = $null

try {
    $bridgeNeedsRegen = $false
    if ($Bridge -or $ForceBridge) {
        if ($ForceBridge) {
            $bridgeNeedsRegen = $true
        } else {
            $swStamp = [Diagnostics.Stopwatch]::StartNew()
            $prev = $ErrorActionPreference
            $ErrorActionPreference = 'Continue'
            try {
                $stampOut = (& python -B tool/check_bridge.py --check-stamp 2>&1 | Out-String).Trim()
                $stampCode = $LASTEXITCODE
            } finally {
                $ErrorActionPreference = $prev
            }
            $swStamp.Stop()
            if ($stampCode -eq 0) {
                $results.Add([pscustomobject]@{
                    Ok = $true
                    Error = $null
                    Stages = @([pscustomobject]@{ Name = 'check_bridge'; Seconds = $swStamp.Elapsed.TotalSeconds; Output = $stampOut })
                })
            } elseif ($stampCode -eq 2) {
                $global:LASTEXITCODE = 0
                $bridgeNeedsRegen = $true
            } else {
                $results.Add([pscustomobject]@{
                    Ok = $false
                    Error = "Bridge stamp check failed:`n$stampOut"
                    Stages = @([pscustomobject]@{ Name = 'check_bridge'; Seconds = $swStamp.Elapsed.TotalSeconds; Output = $stampOut })
                })
                $failures.Add("Bridge stamp check failed:`n$stampOut")
            }
        }
    }

    if ($failures.Count -eq 0) {
        $sourcesJob = Start-LunaLane -Name 'sources' -ScriptBlock $laneSourcesScript -ArgumentList @($root)
        $jobs.Add($sourcesJob)

        if ($bridgeNeedsRegen) {
            $bridgeJob = Start-LunaLane -Name 'bridge' -ScriptBlock $laneBridgeScript -ArgumentList @($root, ([bool]$ForceBridge))
            $jobs.Add($bridgeJob)
            Wait-Job -Job $bridgeJob | Out-Null
            $bridgeRes = Receive-Job -Job $bridgeJob
            $results.Add($bridgeRes)
            if (-not $bridgeRes.Ok) {
                $failures.Add([string]$bridgeRes.Error)
            }
        }

        if ($failures.Count -eq 0) {
            $rustJob = Start-LunaLane -Name 'rust' -ScriptBlock $laneRustScript -ArgumentList @($root, ([bool]$Clippy), ([bool]$Deny), ([bool]$Shear))
            $jobs.Add($rustJob)
            $dartJob = Start-LunaLane -Name 'dart' -ScriptBlock $laneDartScript -ArgumentList @($root, $FlutterJobs)
            $jobs.Add($dartJob)
        }

        $remaining = @($jobs | Where-Object { $_ -ne $bridgeJob })
        if ($remaining.Count -gt 0) {
            Wait-Job -Job $remaining | Out-Null
        }
        foreach ($job in $remaining) {
            $res = Receive-Job -Job $job
            if ($null -eq $res) {
                $failures.Add("Lane '$($job.Name)' terminated without a result.")
                continue
            }
            $results.Add($res)
            if (-not $res.Ok) {
                $failures.Add([string]$res.Error)
            }
        }
    }
} finally {
    $totalWatch.Stop()
    foreach ($job in $jobs) {
        Remove-Job -Job $job -Force -ErrorAction SilentlyContinue
    }
}

if ($Json) {
    $stageList = @(foreach ($res in $results) {
        foreach ($stage in $res.Stages) {
            [pscustomobject]@{
                name = $stage.Name
                seconds = [math]::Round($stage.Seconds, 2)
                output = $stage.Output
            }
        }
    })
    [pscustomobject]@{
        ok = ($failures.Count -eq 0)
        total_seconds = [math]::Round($totalWatch.Elapsed.TotalSeconds, 2)
        stages = $stageList
        errors = @($failures)
    } | ConvertTo-Json -Depth 5
    if ($failures.Count -gt 0) { exit 1 }
    $global:LASTEXITCODE = 0
    return
}

foreach ($res in $results) {
    foreach ($stage in $res.Stages) {
        Write-Host ('[{0}] {1:F2}s' -f $stage.Name, $stage.Seconds)
        if ($stage.Output -and $stage.Name -in @('check_sources', 'check_bridge', 'cargo_test_run', 'flutter_test', 'cargo_clippy', 'cargo_deny', 'cargo_shear')) {
            Write-Host "  $($stage.Output)"
        }
    }
}
Write-Host ('[TOTAL] {0:F2}s' -f $totalWatch.Elapsed.TotalSeconds)

if ($failures.Count -gt 0) {
    throw ($failures -join "`n`n")
}
$global:LASTEXITCODE = 0
