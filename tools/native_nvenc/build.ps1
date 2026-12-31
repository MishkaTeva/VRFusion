param([Parameter(Mandatory=$true)][string]$OutputDir,[switch]$EnableH2Preview)
$ErrorActionPreference='Stop'
$header=Join-Path $PSScriptRoot 'third_party\nvEncodeAPI.h'
$expected='4FE4094541EF0F8A13249D97A8692DC5F835A6E9DD42EEADB3E2F7321D54DC7E'
if((Get-FileHash -LiteralPath $header -Algorithm SHA256).Hash -ne $expected){throw 'NVENC SDK header mismatch'}
if(Test-Path -LiteralPath $OutputDir){throw 'OutputDir must not exist; build into new staging folder'}
if(!(Get-Command cl.exe -ErrorAction SilentlyContinue)){throw 'Use Visual Studio x64 Developer PowerShell (no installation performed)'}
$stage=(New-Item -ItemType Directory -Path $OutputDir).FullName
$protocol=(Resolve-Path -LiteralPath "$PSScriptRoot\..\..\driver_vrfusion\src").Path
if($EnableH2Preview){
    # Explicit optional candidate, not an automatic runtime mode.
    $previousRustFlags=$env:RUSTFLAGS
    try {
        $env:RUSTFLAGS='-C target-feature=+crt-static'
        & cargo build --release --locked --manifest-path "$PSScriptRoot\..\h2_tls\Cargo.toml" --target-dir "$stage\h2-tls-rust" --lib
        if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
    } finally { $env:RUSTFLAGS=$previousRustFlags }
    & python -B "$PSScriptRoot\..\h2_tls\generate_notices.py" --check --allow-fetch
    if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
    & cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /utf-8 /MT /DVRFUSION_H2_SELECTED_ADB "/I$protocol" "/I$PSScriptRoot\third_party" "/Fo$stage\consumer.obj" "/Fe$stage\vrfusion_gpu_consumer.exe" "$PSScriptRoot\consumer.cpp" /link /WX "$stage\h2-tls-rust\release\vrfusion_h2_tls.lib" d3d11.lib dxgi.lib ws2_32.lib bcrypt.lib advapi32.lib kernel32.lib ntdll.lib userenv.lib dbghelp.lib synchronization.lib iphlpapi.lib
    if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
    Copy-Item -LiteralPath "$PSScriptRoot\H2_THIRD_PARTY_LICENSES.txt" -Destination "$stage\H2_THIRD_PARTY_LICENSES.txt"
} else {
    & cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /utf-8 "/I$protocol" "/I$PSScriptRoot\third_party" "/Fo$stage\consumer.obj" "/Fe$stage\vrfusion_gpu_consumer.exe" "$PSScriptRoot\consumer.cpp" /link d3d11.lib dxgi.lib ws2_32.lib
}

if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /utf-8 "/Fo$stage\test_stream_policy.obj" "/Fe$stage\test_stream_policy.exe" "$PSScriptRoot\test_stream_policy.cpp"
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& "$stage\test_stream_policy.exe";if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /WX /utf-8 "/I$protocol" "/Fo$stage\test_mapping_wait.obj" "/Fe$stage\test_mapping_wait.exe" "$PSScriptRoot\test_mapping_wait.cpp"
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& "$stage\test_mapping_wait.exe";if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
Get-FileHash "$stage\vrfusion_gpu_consumer.exe" -Algorithm SHA256
