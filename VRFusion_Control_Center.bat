@echo off
setlocal
title VRFusion Control Center
cd /d "%~dp0" || exit /b 1
if exist "%~dp0vrfusion_ui\target\release\vrfusion_ui.exe" (
    start "" "%~dp0vrfusion_ui\target\release\vrfusion_ui.exe"
    exit /b
)
if exist "%~dp0vrfusion_ui.exe" (
    start "" "%~dp0vrfusion_ui.exe"
    exit /b
)
if not exist "%~dp0VRFusion_Control_Center.py" (
    echo [ERROR] Control Center executable and Python source were not found.
    pause
    exit /b 1
)
python "%~dp0VRFusion_Control_Center.py"
if errorlevel 1 (
    echo [ERROR] Failed to launch the Python Control Center.
    pause
    exit /b 1
)
