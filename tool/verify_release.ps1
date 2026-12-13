[CmdletBinding()]
param([Parameter(Mandatory)][string]$Archive)
$ErrorActionPreference = 'Stop'
python -B "$PSScriptRoot/prepare_github_release.py" --verify-archive (Resolve-Path -LiteralPath $Archive).Path
if ($LASTEXITCODE) { throw 'Release archive verification failed' }
