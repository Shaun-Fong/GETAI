@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\run-local.ps1" -Channel stable
if errorlevel 1 (
    echo.
    echo Stable build failed. Press any key to close.
    pause >nul
)
endlocal
