@echo off
setlocal
if /I "%~1"=="-ResolveUi" (
    powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0Start_VR_Session.ps1" -ResolveUi
    exit /b
)
title VRFusion Control Center
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0Start_VR_Session.ps1" -OpenUi
if errorlevel 1 (
    echo [ERROR] Failed to launch the Control Center.
    pause
    exit /b 1
)
