param([Parameter(Mandatory=$true)][string]$OutputDir)
$ErrorActionPreference='Stop'
if(Test-Path -LiteralPath $OutputDir){throw 'OutputDir must not exist; build into new staging folder'}
if(!(Get-Command cl.exe -ErrorAction SilentlyContinue)){throw 'Use Visual Studio x64 Developer PowerShell (no installation performed)'}
$stage=(New-Item -ItemType Directory -Path $OutputDir).FullName
& cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /utf-8 "/Fo$stage\audio.obj" "/Fe$stage\vrfusion_audio_bridge.exe" "$PSScriptRoot\vrfusion_audio_bridge.cpp" /link ole32.lib propsys.lib uuid.lib ws2_32.lib winmm.lib
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /utf-8 "/Fo$stage\protocol.obj" "/Fe$stage\test_audio_protocol.exe" "$PSScriptRoot\test_audio_protocol.cpp"
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& "$stage\test_audio_protocol.exe";if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /DNDEBUG /utf-8 "/Fo$stage\protocol-release.obj" "/Fe$stage\test_audio_protocol_release.exe" "$PSScriptRoot\test_audio_protocol.cpp"
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& "$stage\test_audio_protocol_release.exe";if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
$sha=[Security.Cryptography.SHA256]::Create()
try { $stream=[IO.File]::OpenRead("$stage\vrfusion_audio_bridge.exe"); try { [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') } finally { $stream.Dispose() } } finally { $sha.Dispose() }
