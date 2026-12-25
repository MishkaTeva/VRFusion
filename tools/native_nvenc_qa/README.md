# Native D3D11 -> NVENC shared-texture feasibility test (synthetic only)

This isolated C++ proof uses two D3D11 devices on the same NVIDIA adapter, four
NT-handle shared RGBA8 textures, keyed-mutex ownership (producer 0→1, encoder
1→0 after hardware encode completes), and native NVIDIA Video Codec SDK
asynchronous HEVC P1 ultra-low-latency, no B-frames/lookahead/AQ. It renders
known colors entirely on GPU; optional high-motion shader generates a difficult
textured scene with four retained RGB/sequence-gray reference patches. It does
not connect to SteamVR, change driver settings, use the phone, read game images,
install software or modify the production streaming path. Output is a new local
HEVC elementary file only; it refuses to overwrite an existing file.

## Header / license

Use Microsoft's installed D3D11 SDK and Visual Studio x64 Developer PowerShell,
plus **only** the NVIDIA API declaration header from the official FFmpeg
nv-codec-headers project, tag `n13.0.19.1` (annotated tag's commit
`88fee5c37318c991a8762d423530f91681e32e3a`). The NVIDIA header contains a
permissive MIT-style license and NVIDIA 2010–2024 copyright; do not strip it.
The header is not vendored here. Source:
https://raw.githubusercontent.com/FFmpeg/nv-codec-headers/88fee5c37318c991a8762d423530f91681e32e3a/include/ffnvcodec/nvEncodeAPI.h

SHA256 `4FE4094541EF0F8A13249D97A8692DC5F835A6E9DD42EEADB3E2F7321D54DC7E`.
Header declares NVENC API 13.0; test machine driver queried maximum API 13.1.
Native runtime is loaded exclusively from Windows System32 nvEncodeAPI64.dll.
No SDK installer, driver update, third-party binary or CUDA installation needed.

```powershell
# Explicitly fetch only the pinned header, if it is not already present.
$header = Join-Path $env:TEMP 'nvEncodeAPI.h'
Invoke-WebRequest -Uri 'https://raw.githubusercontent.com/FFmpeg/nv-codec-headers/88fee5c37318c991a8762d423530f91681e32e3a/include/ffnvcodec/nvEncodeAPI.h' -OutFile $header
# New output directory (must not exist), from VS x64 Developer PowerShell:
$qa = Join-Path $env:TEMP 'vrfusion-native-qa-new'
.\tools\native_nvenc_qa\build_proof.ps1 -Header $header -OutputDir $qa
# Only while SteamVR and other GPU encoding diagnostics are stopped:
& "$qa\proof.exe" "$qa\stress-paced.hevc" 240 direct paced stress
python tools/native_nvenc_qa/verify.py "$qa\stress-paced.hevc" --ffmpeg .\ffmpeg.exe --stress
```

Modes `direct|copy` (copy = optional extra GPU-only copy before encode),
`paced|unpaced`, optional final `stress`. Fixed proof resolution 2160×1080 at
120 FPS, HEVC Main SDR, limited range BT.709 matrix/primaries and sRGB transfer.
Frames 1..600 bounded. This is diagnostic only; not a production launcher.

## Observed results (RTX 5060)

- 240/240 paced simple pattern: 120.392 fps, capture to compressed output
  mean 1.456 ms, p95 1.974 ms, max 7.986 ms; queue maximum 1.
- 240/240 paced high-motion shader (12,513,407 byte stream, ~50.05 Mbps):
  120.394 fps, mean 1.501 ms, p95 1.935 ms, max 7.841 ms, queue maximum 1.
  GPU render/release .125 ms, acquire/map/submit .196 ms.
- Unpaced high-motion: 775.995 fps, queue max4 (synthetic capacity only,
  not gaming FPS), capture-output p95 6.306 ms.
- FFprobe/FFmpeg CPU decode confirmed all four 240-picture streams, HEVC Main
  2160×1080/120 SDR VUI correct, no B, sequence-coded patch values correct.
  Simple patch max error 2/255, high-motion max 10/255. Paced/unpaced outputs
  byte-identical for each pattern. No CPU raw image readback/upload.

These times are synthetic capture-to-compressed-packet measurements, not glass
-to-glass latency, not live VRChat FPS, and not proof of compositor scheduling
or actual phone performance. The same-process proof opens separate D3D11 device
views of shared surfaces, not a cross-process live integration. Production needs
robust current-user shared-handle protocol, source adapter LUID validation,
bounded latest-frame ring, strict standby/epoch invalidation, feature parity and
real SteamVR A/B. It must not pin or modify compositor priorities globally.

Primary references: https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/nvenc-video-encoder-api-prog-guide/ and https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_resource_misc_flag .
