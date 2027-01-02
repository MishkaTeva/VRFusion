[CmdletBinding(PositionalBinding=$false)]
param(
    [switch]$NoInstall,
    [string]$SteamVrRuntime,
    [switch]$Plan,
    [Parameter(ValueFromRemainingArguments=$true)][string[]]$CompatibilityArgs
)
$ErrorActionPreference = 'Stop'

# Keep the old BAT spellings, but never silently turn an unknown option
# (especially a misspelled no-install switch) into a real installation.
if ($CompatibilityArgs.Count) {
    if ($CompatibilityArgs.Count -ne 1 -or $CompatibilityArgs[0] -notin @('--no-install','/NoInstall') -or $NoInstall) {
        throw 'Unknown or duplicate build_driver argument. Use -NoInstall, -SteamVrRuntime <absolute path>, or -Plan.'
    }
    $NoInstall=$true
}
if ($NoInstall -and $PSBoundParameters.ContainsKey('SteamVrRuntime')) {
    throw '-SteamVrRuntime is only valid for an installation. Use -NoInstall by itself for a build without SteamVR access.'
}

function Get-NormalizedSteamVrPath([string]$Path) {
    if ([string]::IsNullOrWhiteSpace($Path) -or $Path -cnotmatch '\A[A-Za-z]:[\\/]') {
        throw 'SteamVR runtime path must be an absolute Windows drive path.'
    }
    $full=[IO.Path]::GetFullPath($Path)
    # C:\ must not become drive-relative C: when stripping a trailing slash.
    if ($full -ceq [IO.Path]::GetPathRoot($full)) { return $full }
    return $full.TrimEnd('\','/')
}

# ConvertFrom-Json alone silently keeps the last exact duplicate member.
# Count decoded top-level runtime members first, including escaped names.
function Assert-UniqueRuntimeMember([string]$Text) {
    Add-Type -AssemblyName System.Runtime.Serialization
    $bytes=[Text.Encoding]::UTF8.GetBytes($Text)
    $reader=[Runtime.Serialization.Json.JsonReaderWriterFactory]::CreateJsonReader($bytes,[Xml.XmlDictionaryReaderQuotas]::new())
    $count=0
    try {
        while ($reader.Read()) {
            if ($reader.NodeType -ne [Xml.XmlNodeType]::Element -or $reader.Depth -ne 1) { continue }
            $name=if ($reader.NamespaceURI -ceq 'item') { $reader.GetAttribute('item') } else { $reader.LocalName }
            if ($name -ieq 'runtime') {
                $count++
                if ($count -ne 1 -or $name -cne 'runtime') { throw 'Duplicate or noncanonical OpenVR runtime member.' }
            }
        }
        if ($count -ne 1) { throw 'Missing OpenVR runtime member.' }
    } finally { $reader.Dispose() }
}

function Resolve-DriverSteamVrRuntime([string]$ExplicitPath,[bool]$Explicit) {
    if ($Explicit) {
        $runtime=Get-NormalizedSteamVrPath $ExplicitPath
    } else {
        if (!$env:LOCALAPPDATA) { throw 'OpenVR runtime registration unavailable. Specify -SteamVrRuntime explicitly.' }
        $registration=Join-Path $env:LOCALAPPDATA 'openvr/openvrpaths.vrpath'
        if (!(Test-Path -LiteralPath $registration -PathType Leaf)) {
            throw 'OpenVR runtime registration missing. Open SteamVR once or specify -SteamVrRuntime explicitly.'
        }
        try {
            if ((Get-Item -LiteralPath $registration).Length -gt 65536) { throw 'OpenVR runtime registration exceeds size limit.' }
            $text=[IO.File]::ReadAllText($registration,[Text.UTF8Encoding]::new($false,$true))
            Assert-UniqueRuntimeMember $text
            $doc=$text | ConvertFrom-Json
            $entry=$doc.PSObject.Properties['runtime']
            if (!$entry -or $entry.Value -isnot [array] -or !$entry.Value.Count) { throw 'Invalid OpenVR runtime list.' }
            $candidates=@(foreach($row in $entry.Value) {
                if ($row -isnot [string]) { throw 'Invalid OpenVR runtime entry.' }
                Get-NormalizedSteamVrPath $row
            })
            $candidates=@($candidates | Sort-Object -Unique)
        } catch { throw 'Invalid OpenVR runtime registration. Specify -SteamVrRuntime explicitly.' }
        if ($candidates.Count -ne 1) { throw 'Ambiguous OpenVR runtime registration. Specify -SteamVrRuntime explicitly.' }
        $runtime=$candidates[0]
    }
    # Never create a guessed Steam library hierarchy. Only an existing
    # SteamVR installation can receive the VRFusion driver subdirectory.
    if (!(Test-Path -LiteralPath (Join-Path $runtime 'bin/win64/vrserver.exe') -PathType Leaf) -or
        !(Test-Path -LiteralPath (Join-Path $runtime 'drivers') -PathType Container)) {
        throw 'SteamVR runtime is not an existing installation (vrserver.exe/drivers missing). No driver copied.'
    }
    return $runtime
}

$kinectInc = 'C:\Program Files\Microsoft SDKs\Kinect\v1.8\inc'
$kinectLib = 'C:\Program Files\Microsoft SDKs\Kinect\v1.8\lib\amd64'
$openvrInc = Join-Path $PSScriptRoot 'driver_vrfusion\openvr'
$src = Join-Path $PSScriptRoot 'driver_vrfusion\src\driver_vrfusion.cpp'
$outDir = Join-Path $PSScriptRoot 'driver_vrfusion\bin\win64'
$objDir = Join-Path $PSScriptRoot 'build'
$obj = Join-Path $objDir 'driver_vrfusion.obj'
$dll = Join-Path $outDir 'driver_vrfusion.dll'
$lib = Join-Path $outDir 'driver_vrfusion.lib'
$steamvrBase=$null; $steamvrBin=$null
if (!$NoInstall) {
    $runtime=Resolve-DriverSteamVrRuntime $SteamVrRuntime ($PSBoundParameters.ContainsKey('SteamVrRuntime'))
    $steamvrBase=Join-Path $runtime 'drivers/vrfusion'
    $steamvrBin=Join-Path $steamvrBase 'bin/win64'
}
if ($Plan) {
    Write-Output "Driver output: $dll"
    if ($NoInstall) { Write-Output 'SteamVR install: disabled' }
    else {
        Write-Output "SteamVR runtime: $runtime"
        Write-Output "SteamVR driver output: $(Join-Path $steamvrBin 'driver_vrfusion.dll')"
    }
    Write-Output 'Plan only; no compiler or install executed.'
    exit 0
}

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

if (-not (Test-Path -LiteralPath $outDir)) { New-Item -ItemType Directory -Path $outDir -Force | Out-Null }
if (-not (Test-Path -LiteralPath $objDir)) { New-Item -ItemType Directory -Path $objDir -Force | Out-Null }

$cmd = ('call "{0}" && cl.exe /nologo /LD /O2 /EHsc /std:c++17 /W4 /utf-8 /I"{1}" /I"{2}" /Fo"{3}" "{4}" /link /LIBPATH:"{5}" ws2_32.lib winmm.lib xinput.lib Kinect10.lib d3d11.lib dxgi.lib user32.lib gdi32.lib /OUT:"{6}" /IMPLIB:"{7}"' -f `
    $vcvars, $openvrInc, $kinectInc, $obj, $src, $kinectLib, $dll, $lib)

& (Join-Path $env:SystemRoot 'System32/cmd.exe') /d /v:off /c $cmd
if ($LASTEXITCODE -ne 0) {
    Write-Host "Driver compilation FAILED with code $LASTEXITCODE" -ForegroundColor Red
    exit $LASTEXITCODE
}
Write-Host "Driver compiled successfully: $dll" -ForegroundColor Green

if ($NoInstall) {
    Write-Host 'Skipping SteamVR install copy (-NoInstall).' -ForegroundColor Yellow
    exit 0
}

# The compile may take time. Revalidate the exact originally selected
# runtime; do not reread registration and switch installations mid-build.
$null=Resolve-DriverSteamVrRuntime $runtime $true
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
