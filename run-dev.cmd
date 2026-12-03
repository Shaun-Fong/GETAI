@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\run-local.ps1" -Channel dev
if errorlevel 1 (
    echo.
    echo Dev build failed. Press any key to close.
    pause >nul
)
endlocal
