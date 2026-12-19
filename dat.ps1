#!/usr/bin/env pwsh
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$venvPy = Join-Path $root ".venv\Scripts\python.exe"
if (Test-Path $venvPy) {
    & $venvPy (Join-Path $root "scripts\dat.py") @args
    exit $LASTEXITCODE
}
& python (Join-Path $root "scripts\dat.py") @args
exit $LASTEXITCODE
