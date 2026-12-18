@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0Start_VR_Session.ps1" -Stop
exit /b %errorlevel%
