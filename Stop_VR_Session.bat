@echo off
setlocal DisableDelayedExpansion
rem Use CMD's real child exit status, not an inherited ERRORLEVEL variable.
set "ERRORLEVEL="
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0Start_VR_Session.ps1" -Stop
exit /b %errorlevel%
