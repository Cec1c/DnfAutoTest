@echo off
setlocal
cd /d "%~dp0\.."

echo === DnfAutoTest (dat): One-Click Local Setup ===

set "PY_CMD="
where uv >nul 2>nul
if %errorlevel%==0 (
    if not exist ".venv\Scripts\python.exe" (
        echo [1/3] Creating .venv with uv for Python 3.12...
        uv venv .venv --python 3.12 || uv venv .venv --python 3.11 || exit /b 1
    )
    if exist ".venv\Scripts\python.exe" set "PY_CMD=.venv\Scripts\python.exe"
)

if "%PY_CMD%"=="" (
    for %%V in (3.12 3.11 3.13 3.14) do (
        if "%PY_CMD%"=="" (
            py -%%V -c "import sys; assert sys.version_info >= (3,11)" >nul 2>nul && set "PY_CMD=py -%%V"
        )
    )
)

if "%PY_CMD%"=="" (
    python -c "import sys; assert sys.version_info >= (3,11)" >nul 2>nul && set "PY_CMD=python"
)

if "%PY_CMD%"=="" (
    echo [ERROR] Python 3.11+ is required. Please install Python 3.11 or 3.12 first.
    exit /b 1
)

if not exist ".venv\Scripts\python.exe" (
    echo [1/3] Creating .venv via %PY_CMD%...
    %PY_CMD% -m venv .venv || exit /b 1
)

echo [2/3] Installing game-automation-framework (editable) into .venv...
where uv >nul 2>nul
if not errorlevel 1 (
    uv pip install --python ".venv\Scripts\python.exe" -e ".\framework[test]" || exit /b 1
) else (
    .venv\Scripts\python.exe -m ensurepip --upgrade || exit /b 1
    .venv\Scripts\python.exe -m pip install -e ".\framework[test]" || exit /b 1
)

echo [3/3] Running environment doctor...
.venv\Scripts\python.exe scripts\doctor.py
exit /b %errorlevel%
