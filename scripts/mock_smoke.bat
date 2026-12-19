@echo off
setlocal
cd /d "%~dp0\.."
if not exist ".venv\Scripts\python.exe" (
    echo [ERROR] Run scripts\setup.bat first.
    exit /b 1
)
set "PYTHONUTF8=1"
set "GAME_DRIVER_LOG=0"
set "CARGO_TARGET_DIR=%CD%\driver\target"
set "GAME_AUTOMATION_DRIVER_MOCK=%CARGO_TARGET_DIR%\debug\driver-mock.exe"
set "GAME_AUTOMATION_TEST_LAUNCHER=%CARGO_TARGET_DIR%\debug\test-launcher.exe"
echo [1/3] Building local mock and authenticated pipe host...
cargo build --locked --manifest-path driver\Cargo.toml -p driver-mock -p test-launcher || exit /b 1
if not exist "%GAME_AUTOMATION_DRIVER_MOCK%" exit /b 1
if not exist "%GAME_AUTOMATION_TEST_LAUNCHER%" exit /b 1
echo [2/3] Checking CLI schemas...
for %%T in (list_targets get_capabilities observe start_behavior) do (
    .venv\Scripts\game-automation.exe %%T --schema >nul || exit /b 1
)
echo [3/3] Testing authenticated open and resume, target isolation, and sandbox safety...
.venv\Scripts\python.exe -m pytest -q -rs framework\tests\test_version_factory.py framework\tests\test_authenticated_mock.py framework\tests\test_multi_instance.py repro-kit\tests
exit /b %errorlevel%
