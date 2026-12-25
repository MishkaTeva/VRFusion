param([Parameter(Mandatory=$true)][string]$OutputDir)
$ErrorActionPreference='Stop'
$header=Join-Path $PSScriptRoot 'third_party\nvEncodeAPI.h'
$expected='4FE4094541EF0F8A13249D97A8692DC5F835A6E9DD42EEADB3E2F7321D54DC7E'
if((Get-FileHash -LiteralPath $header -Algorithm SHA256).Hash -ne $expected){throw 'NVENC SDK header mismatch'}
if(Test-Path -LiteralPath $OutputDir){throw 'OutputDir must not exist; build into new staging folder'}
if(!(Get-Command cl.exe -ErrorAction SilentlyContinue)){throw 'Use Visual Studio x64 Developer PowerShell (no installation performed)'}
$stage=(New-Item -ItemType Directory -Path $OutputDir).FullName
$protocol=(Resolve-Path -LiteralPath "$PSScriptRoot\..\..\driver_vrfusion\src").Path
& cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /utf-8 "/I$protocol" "/I$PSScriptRoot\third_party" "/Fo$stage\consumer.obj" "/Fe$stage\vrfusion_gpu_consumer.exe" "$PSScriptRoot\consumer.cpp" /link d3d11.lib dxgi.lib ws2_32.lib
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /utf-8 "/Fo$stage\test_stream_policy.obj" "/Fe$stage\test_stream_policy.exe" "$PSScriptRoot\test_stream_policy.cpp"
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& "$stage\test_stream_policy.exe";if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /utf-8 "/I$protocol" "/Fo$stage\test_mapping_wait.obj" "/Fe$stage\test_mapping_wait.exe" "$PSScriptRoot\test_mapping_wait.cpp"
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& "$stage\test_mapping_wait.exe";if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
Get-FileHash "$stage\vrfusion_gpu_consumer.exe" -Algorithm SHA256
