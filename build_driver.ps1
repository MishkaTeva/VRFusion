param(
    [switch]$NoInstall
)
$ErrorActionPreference = 'Stop'

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vcvars = $null
if (Test-Path -LiteralPath $vswhere) {
    $installPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1
    if ($installPath) {
        $candidate = Join-Path $installPath 'VC\Auxiliary\Build\vcvars64.bat'
        if (Test-Path -LiteralPath $candidate) { $vcvars = $candidate }
    }
}
if (-not $vcvars) {
    foreach ($ed in @('Community', 'Professional', 'Enterprise', 'BuildTools')) {
        $candidate = "C:\Program Files\Microsoft Visual Studio\2022\$ed\VC\Auxiliary\Build\vcvars64.bat"
        if (Test-Path -LiteralPath $candidate) { $vcvars = $candidate; break }
    }
}
if (-not $vcvars) {
    Write-Host 'Could not locate Visual Studio x64 vcvars64.bat' -ForegroundColor Red
    exit 1
}

$kinectInc = 'C:\Program Files\Microsoft SDKs\Kinect\v1.8\inc'
$kinectLib = 'C:\Program Files\Microsoft SDKs\Kinect\v1.8\lib\amd64'
$openvrInc = Join-Path $PSScriptRoot 'driver_vrfusion\openvr'
$src = Join-Path $PSScriptRoot 'driver_vrfusion\src\driver_vrfusion.cpp'
$outDir = Join-Path $PSScriptRoot 'driver_vrfusion\bin\win64'
$objDir = Join-Path $PSScriptRoot 'build'
$steamvrBase = 'C:\Program Files (x86)\Steam\steamapps\common\SteamVR\drivers\vrfusion'
$steamvrBin = Join-Path $steamvrBase 'bin\win64'

if (-not (Test-Path -LiteralPath $outDir)) { New-Item -ItemType Directory -Path $outDir -Force | Out-Null }
if (-not (Test-Path -LiteralPath $objDir)) { New-Item -ItemType Directory -Path $objDir -Force | Out-Null }

$obj = Join-Path $objDir 'driver_vrfusion.obj'
$dll = Join-Path $outDir 'driver_vrfusion.dll'
$lib = Join-Path $outDir 'driver_vrfusion.lib'

$cmd = ('call "{0}" && cl.exe /nologo /LD /O2 /EHsc /std:c++17 /W4 /utf-8 /I"{1}" /I"{2}" /Fo"{3}" "{4}" /link /LIBPATH:"{5}" ws2_32.lib winmm.lib xinput.lib Kinect10.lib d3d11.lib dxgi.lib user32.lib gdi32.lib /OUT:"{6}" /IMPLIB:"{7}"' -f `
    $vcvars, $openvrInc, $kinectInc, $obj, $src, $kinectLib, $dll, $lib)

cmd.exe /c $cmd
if ($LASTEXITCODE -ne 0) {
    Write-Host "Driver compilation FAILED with code $LASTEXITCODE" -ForegroundColor Red
    exit $LASTEXITCODE
}
Write-Host "Driver compiled successfully: $dll" -ForegroundColor Green

if ($NoInstall) {
    Write-Host 'Skipping SteamVR install copy (-NoInstall).' -ForegroundColor Yellow
    exit 0
}

if (-not (Test-Path -LiteralPath $steamvrBin)) { New-Item -ItemType Directory -Path $steamvrBin -Force | Out-Null }
Copy-Item -LiteralPath $dll -Destination (Join-Path $steamvrBin 'driver_vrfusion.dll') -Force

$manifest = Join-Path $PSScriptRoot 'driver_vrfusion\driver.vrdrivermanifest'
if (Test-Path -LiteralPath $manifest) {
    Copy-Item -LiteralPath $manifest -Destination (Join-Path $steamvrBase 'driver.vrdrivermanifest') -Force
}
$vrres = Join-Path $PSScriptRoot 'driver_vrfusion\resources\driver.vrresources'
if (Test-Path -LiteralPath $vrres) {
    $dstRes = Join-Path $steamvrBase 'resources'
    New-Item -ItemType Directory -Path $dstRes -Force | Out-Null
    Copy-Item -LiteralPath $vrres -Destination (Join-Path $dstRes 'driver.vrresources') -Force
}
foreach ($sub in @('input', 'icons', 'settings')) {
    $srcSub = Join-Path $PSScriptRoot "driver_vrfusion\resources\$sub"
    if (Test-Path -LiteralPath $srcSub) {
        $items = Get-ChildItem -LiteralPath $srcSub -File -ErrorAction SilentlyContinue
        if ($items) {
            $dstSub = Join-Path $steamvrBase "resources\$sub"
            New-Item -ItemType Directory -Path $dstSub -Force | Out-Null
            Copy-Item -LiteralPath $items.FullName -Destination $dstSub -Force
        }
    }
}
Write-Host "Copied driver_vrfusion.dll and resources to $steamvrBase" -ForegroundColor Green
exit 0
