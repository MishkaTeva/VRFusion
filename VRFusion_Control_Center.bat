@echo off
setlocal DisableDelayedExpansion
rem Use CMD's real child exit status, not an inherited ERRORLEVEL variable.
set "ERRORLEVEL="
if /I "%~1"=="-ResolveUi" goto :resolve_ui
title VRFusion Control Center
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0Start_VR_Session.ps1" -OpenUi
if not "%errorlevel%"=="0" (
    echo [ERROR] Failed to launch the Control Center.
    pause
    exit /b 1
)
exit /b 0

:resolve_ui
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0Start_VR_Session.ps1" -ResolveUi
exit /b %errorlevel%
