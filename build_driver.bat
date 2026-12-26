@echo off
setlocal enabledelayedexpansion

set "NO_INSTALL=0"
if /i "%~1"=="--no-install" set "NO_INSTALL=1"
if /i "%~1"=="/NoInstall" set "NO_INSTALL=1"

set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"

set "VCVARS="
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if exist "%VSWHERE%" (
    for /f "usebackq tokens=*" %%I in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do (
        if exist "%%I\VC\Auxiliary\Build\vcvars64.bat" set "VCVARS=%%I\VC\Auxiliary\Build\vcvars64.bat"
    )
)
if not defined VCVARS (
    for %%E in (Community Professional Enterprise BuildTools) do (
        if not defined VCVARS if exist "C:\Program Files\Microsoft Visual Studio\2022\%%E\VC\Auxiliary\Build\vcvars64.bat" (
            set "VCVARS=C:\Program Files\Microsoft Visual Studio\2022\%%E\VC\Auxiliary\Build\vcvars64.bat"
        )
    )
)
if not defined VCVARS (
    echo [ERROR] Could not locate Visual Studio x64 vcvars64.bat.
    exit /b 1
)

set "KINECT_INC=C:\Program Files\Microsoft SDKs\Kinect\v1.8\inc"
set "KINECT_LIB=C:\Program Files\Microsoft SDKs\Kinect\v1.8\lib\amd64"
set "OPENVR_INC=%ROOT%\driver_vrfusion\openvr"
set "SRC=%ROOT%\driver_vrfusion\src\driver_vrfusion.cpp"
set "OUT_DIR=%ROOT%\driver_vrfusion\bin\win64"
set "OBJ_DIR=%ROOT%\build"
set "STEAMVR_DIR=C:\Program Files (x86)\Steam\steamapps\common\SteamVR\drivers\vrfusion"

if not exist "%OUT_DIR%" mkdir "%OUT_DIR%"
if not exist "%OBJ_DIR%" mkdir "%OBJ_DIR%"

call "%VCVARS%"
if errorlevel 1 (
    echo [ERROR] vcvars64.bat failed!
    exit /b 1
)

cl.exe /nologo /LD /O2 /EHsc /std:c++17 /W4 /utf-8 /I"%OPENVR_INC%" /I"%KINECT_INC%" /Fo"%OBJ_DIR%\driver_vrfusion.obj" "%SRC%" /link /LIBPATH:"%KINECT_LIB%" ws2_32.lib winmm.lib xinput.lib Kinect10.lib d3d11.lib dxgi.lib user32.lib gdi32.lib /OUT:"%OUT_DIR%\driver_vrfusion.dll" /IMPLIB:"%OUT_DIR%\driver_vrfusion.lib"
set "BUILD_ERR=%ERRORLEVEL%"
if %BUILD_ERR% NEQ 0 (
    echo [ERROR] Driver compilation failed with exit code %BUILD_ERR%!
    exit /b %BUILD_ERR%
)
echo [OK] Driver compiled successfully: %OUT_DIR%\driver_vrfusion.dll

if "%NO_INSTALL%"=="1" (
    echo [INFO] Skipping SteamVR install copy.
    exit /b 0
)

if not exist "%STEAMVR_DIR%\bin\win64" mkdir "%STEAMVR_DIR%\bin\win64"
copy /Y "%OUT_DIR%\driver_vrfusion.dll" "%STEAMVR_DIR%\bin\win64\driver_vrfusion.dll"
if errorlevel 1 (
    echo [ERROR] Failed to copy driver_vrfusion.dll to SteamVR!
    exit /b 1
)

if exist "%ROOT%\driver_vrfusion\driver.vrdrivermanifest" (
    copy /Y "%ROOT%\driver_vrfusion\driver.vrdrivermanifest" "%STEAMVR_DIR%\driver.vrdrivermanifest"
    if errorlevel 1 exit /b 1
)
if exist "%ROOT%\driver_vrfusion\resources\driver.vrresources" (
    if not exist "%STEAMVR_DIR%\resources" mkdir "%STEAMVR_DIR%\resources"
    copy /Y "%ROOT%\driver_vrfusion\resources\driver.vrresources" "%STEAMVR_DIR%\resources\driver.vrresources"
    if errorlevel 1 exit /b 1
)
if exist "%ROOT%\driver_vrfusion\resources\input" (
    if not exist "%STEAMVR_DIR%\resources\input" mkdir "%STEAMVR_DIR%\resources\input"
    copy /Y "%ROOT%\driver_vrfusion\resources\input\*.json" "%STEAMVR_DIR%\resources\input\"
    if errorlevel 1 exit /b 1
)
if exist "%ROOT%\driver_vrfusion\resources\icons" (
    if not exist "%STEAMVR_DIR%\resources\icons" mkdir "%STEAMVR_DIR%\resources\icons"
    copy /Y "%ROOT%\driver_vrfusion\resources\icons\*" "%STEAMVR_DIR%\resources\icons\"
    if errorlevel 1 exit /b 1
)
if exist "%ROOT%\driver_vrfusion\resources\settings\*" (
    if not exist "%STEAMVR_DIR%\resources\settings" mkdir "%STEAMVR_DIR%\resources\settings"
    copy /Y "%ROOT%\driver_vrfusion\resources\settings\*" "%STEAMVR_DIR%\resources\settings\"
    if errorlevel 1 exit /b 1
)

echo [OK] Copied driver_vrfusion.dll and resources to SteamVR!
exit /b 0
