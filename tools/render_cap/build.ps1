param([Parameter(Mandatory=$true)][string]$OutputDir)
$ErrorActionPreference='Stop'
if(Test-Path -LiteralPath $OutputDir){throw 'OutputDir must not exist; build into new staging folder'}
if(!(Get-Command cl.exe -ErrorAction SilentlyContinue)){throw 'Use Visual Studio x64 Developer PowerShell (no installation performed)'}
$stage=(New-Item -ItemType Directory -Path $OutputDir).FullName
& cl.exe /nologo /std:c++17 /EHsc /O2 /MT /W4 /WX /utf-8 "/Fo$stage\watchdog.obj" "/Fe$stage\vrfusion_render_cap_watchdog.exe" "$PSScriptRoot\watchdog.cpp"
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
$sha=[Security.Cryptography.SHA256]::Create()
try { $stream=[IO.File]::OpenRead("$stage\vrfusion_render_cap_watchdog.exe"); try { [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') } finally { $stream.Dispose() } } finally { $sha.Dispose() }
