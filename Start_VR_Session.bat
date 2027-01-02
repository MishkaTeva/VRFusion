@echo off
setlocal DisableDelayedExpansion
rem Use CMD's real child exit status, not an inherited ERRORLEVEL variable.
set "ERRORLEVEL="
chcp 65001 >nul
title VRFusion 1-Click VR Launcher
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0Start_VR_Session.ps1" %*
exit /b %errorlevel%
