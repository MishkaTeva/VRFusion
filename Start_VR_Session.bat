@echo off
chcp 65001 >nul
title VRFusion 1-Click VR Launcher
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0Start_VR_Session.ps1" %*
exit /b %errorlevel%
