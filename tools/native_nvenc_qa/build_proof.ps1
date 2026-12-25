param(
  [Parameter(Mandatory=$true)][string]$Header,
  [Parameter(Mandatory=$true)][string]$OutputDir
)
$ErrorActionPreference='Stop'
$expected='4FE4094541EF0F8A13249D97A8692DC5F835A6E9DD42EEADB3E2F7321D54DC7E'
$hdr=(Resolve-Path -LiteralPath $Header).Path
if((Split-Path -Leaf $hdr) -ne 'nvEncodeAPI.h'){ throw 'Expected nvEncodeAPI.h' }
if((Get-FileHash -LiteralPath $hdr -Algorithm SHA256).Hash -ne $expected){ throw 'Header hash/version mismatch; use pinned SDK 13.0 header' }
if(Test-Path -LiteralPath $OutputDir){ throw 'OutputDir must not exist' }
$stage=(New-Item -ItemType Directory -Path $OutputDir).FullName
if(!(Get-Command cl.exe -ErrorAction SilentlyContinue)){throw 'Run from Visual Studio x64 Developer PowerShell; no tools installed by script'}
& cl.exe /nologo /std:c++17 /EHsc /O2 /W4 /utf-8 "/I$(Split-Path -Parent $hdr)" "/Fo$stage\proof.obj" "/Fe$stage\proof.exe" "$PSScriptRoot\proof.cpp" /link d3d11.lib dxgi.lib d3dcompiler.lib
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
Get-FileHash "$stage\proof.exe" -Algorithm SHA256
