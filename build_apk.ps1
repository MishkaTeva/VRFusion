<#
.SYNOPSIS
Build and verify a debug-signed APK without accessing a device.
.DESCRIPTION
Set -JavaHome or JAVA_HOME to a JDK (or put java, javac and jar on PATH).
Set -SdkRoot, ANDROID_HOME or ANDROID_SDK_ROOT to Android SDK 34 with
Build-Tools 34.0.0. The output defaults to build/VRFusion.apk and must not
already exist. -SkipInstall is retained for compatibility; it is now the
default behavior. To install, explicitly pass -Deploy -DeviceSerial <serial>.
Use -Plan to validate paths and print the plan without executing build tools.
#>
[CmdletBinding()]
param(
    [switch]$SkipInstall,
    [switch]$Deploy,
    [string]$DeviceSerial,
    [string]$JavaHome,
    [string]$SdkRoot,
    [string]$OutputPath,
    [switch]$Plan
)
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
$onWindows = $env:OS -eq 'Windows_NT'
$exe = if ($onWindows) { '.exe' } else { '' }

function Get-FullPath([string]$Path) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
}

function Require-File([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw "Required file not found: $Path"
    }
}

function Invoke-Native([string]$Tool, [string[]]$Arguments, [int]$TimeoutMs = 0) {
    # Resolve an actual native application. On Unix, invoking an arbitrary
    # non-executable path with the call operator can open it in a desktop
    # application (xdg-open), leaving LASTEXITCODE unset.
    $application = Get-Command -Name $Tool -CommandType Application -ErrorAction SilentlyContinue
    if (!$application) { throw "Required native tool is not executable: $Tool" }
    if (!$onWindows -or $TimeoutMs -gt 0) {
        # Start directly through the OS without opening documents or invoking a shell.
        $startInfo=[Diagnostics.ProcessStartInfo]::new()
        $startInfo.FileName=$application.Source
        $startInfo.UseShellExecute=$false
        if (!$onWindows) {
            foreach ($argument in $Arguments) { [void]$startInfo.ArgumentList.Add($argument) }
        } else {
            $startInfo.Arguments=($Arguments | ForEach-Object {
                '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
            }) -join ' '
        }
        $process=$null
        $timedOut=$false
        try {
            $process=[Diagnostics.Process]::Start($startInfo)
            if (!$process) { throw 'No process returned.' }
            if ($TimeoutMs -gt 0) {
                if (!$process.WaitForExit($TimeoutMs)) {
                    $timedOut=$true
                    try { $process.Kill() } catch {}
                    [void]$process.WaitForExit(3000)
                }
            } else {
                $process.WaitForExit()
            }
            if (!$timedOut) { $exitStatus=$process.ExitCode }
        } catch { throw "Required native tool is not executable or could not start: $Tool ($($_.Exception.Message))" }
        finally { if ($process) { $process.Dispose() } }
        if ($timedOut) { throw "$(Split-Path -Leaf $Tool) timed out after $($TimeoutMs) ms." }
    } else {
        & $application @Arguments
        $exitStatus=Get-Variable -Name LASTEXITCODE -ValueOnly -ErrorAction SilentlyContinue
        if ($null -eq $exitStatus) { throw "$(Split-Path -Leaf $Tool) returned no native exit status." }
    }
    if ($exitStatus -ne 0) {
        throw "$(Split-Path -Leaf $Tool) failed (exit code $exitStatus)."
    }
}

function Convert-ClassesToDex([string]$Java, [string]$Jar, [string]$D8, [string]$Classes,
        [string]$ClassArchive, [string]$Dex, [string]$AndroidJar, [string]$MinApi) {
    $classFile = Get-ChildItem -LiteralPath $Classes -File -Recurse -Filter '*.class' | Select-Object -First 1
    if (!$classFile) { throw 'javac produced no class files.' }
    # Keep D8's command line bounded on Windows, where expanding each absolute
    # .class filename eventually exceeds CreateProcess's command-line limit.
    # The archive contains only this build's fresh javac output.
    Invoke-Native $Jar @('cMf', $ClassArchive, '-C', $Classes, '.')
    Invoke-Native $Java @('-cp', $D8, 'com.android.tools.r8.D8', '--min-api', $MinApi,
        '--lib', $AndroidJar, '--output', $Dex, $ClassArchive)
}

if ($Deploy -and $SkipInstall) { throw 'Use -Deploy or -SkipInstall, not both.' }
if ($Deploy -and [string]::IsNullOrWhiteSpace($DeviceSerial)) {
    throw '-Deploy requires -DeviceSerial. No device is selected automatically.'
}
if ($DeviceSerial -and -not $Deploy) { throw '-DeviceSerial requires -Deploy.' }

if (-not $OutputPath) { $OutputPath = Join-Path $PSScriptRoot 'build/VRFusion.apk' }
$output = Get-FullPath $OutputPath
if ([IO.Path]::GetExtension($output) -ine '.apk') { throw 'OutputPath must end in .apk.' }
$shippedApk = Join-Path $PSScriptRoot 'VRFusion.apk'
if ($output -ieq $shippedApk -or (Test-Path -LiteralPath $output)) {
    throw "Refusing to overwrite an existing or release APK: $output. Choose another -OutputPath."
}

if (-not $JavaHome) { $JavaHome = $env:JAVA_HOME }
if ($JavaHome) {
    $jdk = Get-FullPath $JavaHome
    $java = Join-Path $jdk "bin/java$exe"
    $javac = Join-Path $jdk "bin/javac$exe"
    $jar = Join-Path $jdk "bin/jar$exe"
    foreach ($tool in @($java, $javac, $jar)) { Require-File $tool }
} else {
    $java = (Get-Command "java$exe" -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1)
    $javac = (Get-Command "javac$exe" -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1)
    $jar = (Get-Command "jar$exe" -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1)
    if (-not ($java -and $javac -and $jar)) {
        throw 'A JDK with java, javac and jar is required. Set -JavaHome or JAVA_HOME.'
    }
    $java = $java.Source
    $javac = $javac.Source
    $jar = $jar.Source
}

if (-not $SdkRoot) {
    $SdkRoot = if ($env:ANDROID_HOME) { $env:ANDROID_HOME }
               elseif ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT }
               else { Join-Path $PSScriptRoot 'sdk' }
}
$sdk = Get-FullPath $SdkRoot
$buildTools = Join-Path $sdk 'build-tools/34.0.0'
$androidJar = Join-Path $sdk 'platforms/android-34/android.jar'
$aapt2 = Join-Path $buildTools "aapt2$exe"
$zipalign = Join-Path $buildTools "zipalign$exe"
# The D8 bundled with Build-Tools 34.0.0 crashes on nested enum classes.
# Prefer R8 from the configured SDK cmdline-tools, then fall back to the repo copy.
$d8Candidates = @(
    (Join-Path $sdk 'cmdline-tools/latest/lib/r8.jar'),
    (Join-Path $sdk 'cmdline-tools/lib/r8.jar'),
    (Join-Path $PSScriptRoot 'sdk/cmdline-tools/lib/r8.jar')
)
$d8 = $d8Candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (-not $d8) { $d8 = $d8Candidates[-1] }
$apksigner = Join-Path $buildTools 'lib/apksigner.jar'
foreach ($tool in @($androidJar, $aapt2, $zipalign, $d8, $apksigner)) { Require-File $tool }

$src = Join-Path $PSScriptRoot 'app_src'
$manifest = Join-Path $src 'AndroidManifest.xml'
$resources = Join-Path $src 'res'
$keystore = Join-Path $PSScriptRoot 'debug.keystore'
Require-File $manifest
Require-File $keystore
$manifestXml = [xml](Get-Content -LiteralPath $manifest -Raw)
$usesSdk = $manifestXml.DocumentElement.SelectSingleNode('uses-sdk')
if (-not $usesSdk) { throw 'AndroidManifest.xml must declare minSdkVersion.' }
$minApi = $usesSdk.GetAttribute('minSdkVersion', 'http://schemas.android.com/apk/res/android')
if ($minApi -notmatch '^[1-9][0-9]*$') { throw 'AndroidManifest.xml minSdkVersion must be numeric.' }
$javaFiles = @(Get-ChildItem -LiteralPath (Join-Path $src 'com/vrfusion/tracker') -File -Recurse -Filter '*.java' |
    Sort-Object FullName | ForEach-Object FullName)
if ($javaFiles.Count -eq 0) { throw "No Java sources found in $src." }

if ($Deploy) {
    $sdkAdb = Join-Path $sdk "platform-tools/adb$exe"
    $repoAdb = Join-Path $PSScriptRoot "platform-tools/adb$exe"
    $adb = if (Test-Path -LiteralPath $sdkAdb -PathType Leaf) { $sdkAdb }
           elseif (Test-Path -LiteralPath $repoAdb -PathType Leaf) { $repoAdb }
           else { $sdkAdb }
    Require-File $adb
}

Write-Host "JDK compiler: $javac"
Write-Host "Android SDK: $sdk"
Write-Host "APK output: $output"
if ($Deploy) { Write-Host "Install target: $DeviceSerial" }
else { Write-Host 'Device install disabled.' }
if ($Plan) { return }

# Each build gets an independent scratch directory, even when builds overlap.
$work = Join-Path ([IO.Path]::GetTempPath()) "vrfusion-apk-$([guid]::NewGuid())"
$null = New-Item -Path $work -ItemType Directory
try {
    $classes = Join-Path $work 'classes'
    $dex = Join-Path $work 'dex'
    $null = New-Item -Path $classes, $dex -ItemType Directory

    $unaligned = Join-Path $work 'unaligned.apk'
    $generated = Join-Path $work 'generated'
    $null = New-Item -Path $generated -ItemType Directory
    $linkArgs = @('link', '--java', $generated, '-I', $androidJar, '--manifest', $manifest, '-o', $unaligned)
    if (Test-Path -LiteralPath $resources -PathType Container) {
        $compiled = Join-Path $work 'resources.zip'
        Invoke-Native $aapt2 @('compile', '--dir', $resources, '-o', $compiled)
        $linkArgs += @('--auto-add-overlay', $compiled)
    }
    Invoke-Native $aapt2 $linkArgs
    $resourceJava = @(Get-ChildItem -LiteralPath $generated -File -Recurse -Filter '*.java' |
        Sort-Object FullName | ForEach-Object FullName)

    Invoke-Native $javac (@('--release', '8', '-cp', $androidJar, '-d', $classes) + $javaFiles + $resourceJava)
    Convert-ClassesToDex $java $jar $d8 $classes (Join-Path $work 'classes.jar') $dex $androidJar $minApi

    $dexFiles = @(Get-ChildItem -LiteralPath $dex -File -Filter '*.dex' | Sort-Object Name | ForEach-Object Name)
    if ($dexFiles.Count -eq 0) { throw 'D8 produced no DEX files.' }
    $jarArgs = @('uf', $unaligned)
    foreach ($entry in $dexFiles) { $jarArgs += @('-C', $dex, $entry) }
    Invoke-Native $jar $jarArgs

    $signed = Join-Path $work 'signed.apk'
    Invoke-Native $zipalign @('-f', '4', $unaligned, $signed)
    Invoke-Native $java @('-jar', $apksigner, 'sign', '--ks', $keystore,
        '--ks-pass', 'pass:android', '--key-pass', 'pass:android', $signed)
    Invoke-Native $java @('-jar', $apksigner, 'verify', $signed)

    $destination = Split-Path -Parent $output
    $null = [IO.Directory]::CreateDirectory($destination)
    $tmpOutput = Join-Path $destination ('.vrfusion-apk-' + [guid]::NewGuid().ToString('N') + '.tmp')
    try {
        [IO.File]::Copy($signed, $tmpOutput, $false)
        if ($output -ieq $shippedApk -or (Test-Path -LiteralPath $output)) {
            throw "Refusing to overwrite an existing or release APK: $output. Choose another -OutputPath."
        }
        [IO.File]::Move($tmpOutput, $output)
    } finally {
        if ([IO.File]::Exists($tmpOutput)) { [IO.File]::Delete($tmpOutput) }
    }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "APK built and signature verified: $output"
if ($Deploy) {
    Invoke-Native $adb @('-s', $DeviceSerial, 'install', '-r', '--user', '0', $output) -TimeoutMs 120000
    Write-Host "APK installed: $DeviceSerial"
}
