@echo off
setlocal DisableDelayedExpansion
rem Delegate all build and install policy to the single PowerShell entry point.
set "ERRORLEVEL="
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0build_driver.ps1" %*
exit /b %errorlevel%
