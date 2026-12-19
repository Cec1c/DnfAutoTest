@echo off
setlocal
set "DAT_ROOT=%~dp0"
if exist "%DAT_ROOT%.venv\Scripts\python.exe" goto :use_venv
where py >nul 2>nul
if %errorlevel%==0 goto :use_py
python "%DAT_ROOT%scripts\dat.py" %*
exit /b %errorlevel%

:use_venv
"%DAT_ROOT%.venv\Scripts\python.exe" "%DAT_ROOT%scripts\dat.py" %*
exit /b %errorlevel%

:use_py
py -3 "%DAT_ROOT%scripts\dat.py" %*
exit /b %errorlevel%
