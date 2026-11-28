@echo off
title VRFusion Control Center
cd /d "%~dp0"
if exist "%~dp0vrfusion_ui\target\release\vrfusion_ui.exe" (
    start "" "%~dp0vrfusion_ui\target\release\vrfusion_ui.exe"
) else (
    python VRFusion_Control_Center.py
    if %ERRORLEVEL% NEQ 0 (
        echo [ERROR] Ne udalos zapustit Control Center
        pause
    )
)
