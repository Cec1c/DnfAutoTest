param(
    [ValidateSet("x86_64-pc-windows-msvc", "i686-pc-windows-msvc")]
    [string]$Target = "x86_64-pc-windows-msvc",
    [ValidateRange(1, 100)]
    [int]$Rounds = 20
)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
$names = 'DNF_AUTOTEST_FIXTURE_SHA256','GAME_AUTOMATION_FIXTURE_HOST','GAME_AUTOMATION_FIXTURE_ROUNDS','GAME_DRIVER_LOG','CARGO_TARGET_DIR','PYTHONUTF8'
$prior = @{}
foreach ($name in $names) { $prior[$name] = [Environment]::GetEnvironmentVariable($name) }
try {
    $env:PYTHONUTF8 = "1"
    $env:GAME_DRIVER_LOG = "0"
    $env:CARGO_TARGET_DIR = Join-Path $PWD 'driver/target/fixture'
    $outDir = Join-Path $env:CARGO_TARGET_DIR "$Target/debug"
    $buildArgs = 'build','--locked','--target',$Target,'--manifest-path','driver/Cargo.toml'
    cargo @buildArgs -p test-host-shim
    if ($LASTEXITCODE) { throw 'Fixture DLL build failed' }
    $env:DNF_AUTOTEST_FIXTURE_SHA256 = (Get-FileHash (Join-Path $outDir 'dnf_autotest_fixture.dll') -Algorithm SHA256).Hash
    cargo @buildArgs -p test-launcher
    if ($LASTEXITCODE) { throw 'Fixture host build failed' }
    Remove-Item Env:DNF_AUTOTEST_FIXTURE_SHA256
    $env:GAME_AUTOMATION_FIXTURE_HOST = Join-Path $outDir 'test-launcher.exe'
    $env:GAME_AUTOMATION_FIXTURE_ROUNDS = "$Rounds"
    & .\.venv\Scripts\python.exe -m pytest -q -rs -s framework/tests/test_authenticated_mock.py -k host_fixture
    if ($LASTEXITCODE) { throw 'Fixture smoke failed' }
} finally {
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $prior[$name]) }
    Pop-Location
}
