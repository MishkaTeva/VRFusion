# Native HEVC/H.264 GPU texture encoder

Production VRFusion fast path, Windows D3D11 only. Requires a compatible NVIDIA
GPU and the system NVENC driver, and the matching VRFusion v2 producer
(`driver_vrfusion/src/gpu_stream_protocol.h`). It is not D3D12. Default SDR HEVC/H.264 is unchanged. Explicit HEVC-only Main10 GPU conversion supports SDR10, SDR-derived HDR10 PQ, HLG and HDR10+. Experimental Dolby Vision P8.1 requires separately verified sibling serializer DLL and positive device gates. Unsupported source formats, camera/IPD compositing, or legacy raw/mirror readers use the established SDR/HDR FFmpeg fallback. Dolby Vision cannot silently become ordinary HDR10 while retaining the Dolby label; a failed dual gate leaves it unavailable. No silent relabeling of SDR as HDR.

## Build and run

From the installed Visual Studio x64 Developer PowerShell:

```powershell
.\tools\native_nvenc\build.ps1 -OutputDir "$env:TEMP\vrfusion-native-new-build"
```

For the explicit experimental H2 Control Center test, add `-EnableH2Preview`.
This builds the pinned static Rust TLS library, checks the exact third-party
notices, and stages the candidate and notices. Normal streaming stays unchanged.

The script verifies the vendored NVIDIA header SHA256, builds the executable and
runs pure epoch/access-unit tests and actual Windows named-mapping wait tests
(1.2-second delayed creation, stopped-generation recreation, duplicate-owner and
incompatible ABI rejection, cancellation/timeout). It creates a new staging folder only, never
installs to the game or rewrites an existing executable. Launcher deploy path
is `tools/native_nvenc/vrfusion_gpu_consumer.exe` (build output must be installed
as part of a versioned release or explicitly placed there from a verified local
build; source checkout does not require the binary, and `*.exe` is ignored
by Git).

```powershell
& .\tools\native_nvenc\vrfusion_gpu_consumer.exe --host 192.0.2.1 --port 6004 --fps 120 --bitrate 50 --codec hevc --stop-file 'C:\path\to\session.stop'
```

Use the selected phone/ADB forward's actual numeric IPv4 address, not the example
address above. Port 6004 is the existing Annex B HEVC or H.264/TCP stream. `--codec hevc`
(default) is HEVC Main; `--codec h264` is H.264 High, both 8-bit yuv420 SDR.
The side-effect-free `--capabilities` command prints `GPU_NATIVE_CAPS:H264=1;HEVC=1`
and exits 0 before opening mapping, GPU or socket; it indicates included helper
implementations, not handset decode support, which launcher must confirm. Default rate 120;
accepted finite decimal rates 1..120. Source frames are latest-only; lower output
rates never create duplicates, interleave or alter tracker/HMD refresh. Bitrate
0 means CQP18; otherwise 5..150 Mbps, CBR with 2 Mbit VBV, same P1 ULL no B/AQ/
lookahead as validated by the direct D3D11 proof. `--seconds` omitted/0 runs
indefinitely until stop-file existence or failure; 5..120 bounds a diagnostic.
Exit 0 = explicit stop/time, 1 = stream/runtime/protocol failure, 2 = invalid
arguments. Unexpected exit (even 0) during an active launcher session should
restore the previous safe transport, not claim success. Status messages:
`GPU_NATIVE_ACTIVE`, `GPU_NATIVE_PROGRESS` (`fps` is scene-only interval rate,
0 when `black=1`), `GPU_NATIVE_EPOCH`, `GPU_NATIVE_RESULT`, `GPU_NATIVE_FAILED`.
The launcher must not let an independent raw encoder own the same stream.

The result statistics keep the last 600 samples per latency metric in fixed-size
windows, with the original session-wide mean and rolling p95 semantics. The
CPU-only `test_consumer_stats.cpp` fixture verifies the result line, percentile
parity and zero ordinary heap allocations for the sample updates and p95 queries;
it does not measure live GPU FPS or latency. Windows CI runs the fixture without
opening NVENC, a video stream, or a phone connection.

The production launcher policy selects the helper for compatible SDR HEVC/H.264 or opt-in native Main10 modes, no experimental frame markers, nominal input 120 FPS, a confirmed physical
display refresh, and any valid decimal output rate in the range 1..120 FPS at
or below that refresh. It checks the helper file first. HEVC is still the default
(no codec argument required); H.264 uses `--codec h264` only if a bounded
`--capabilities` probe exits successfully with exactly
`GPU_NATIVE_CAPS:H264=1;HEVC=1` and the selected phone confirms
`H264_DECODE=1` for the SDR stream. Unknown/legacy H.264 telemetry or unconfirmed
helper compatibility keeps FFmpeg; explicit ordinary SDR decoder negatives
reject the unsupported mode without changing the saved profile. Unknown refresh,
incompatible parameters or missing binary keep FFmpeg. Startup waits up to two
seconds for valid display telemetry; without it the raw stream starts at the
minimum of configured ceiling, source cadence and 60 FPS. Once valid telemetry
arrives the normal debounce permits the corresponding target and native path,
without changing the persisted ceiling or the nominal source cadence. A planned refresh
change stops only the owned helper and reopens it at the new compatible rate,
or switches to FFmpeg when incompatible; it can return to native when
compatible again. A native startup, resource or transport failure is
reported and latches the FFmpeg fallback for the rest of that session.
Native Main10 is selected only when explicit mode, compatible helper, handset and rate are confirmed. If any capability is unknown, unsupported, or conversion/encode fails, use existing FFmpeg path. Synthetic Main10 SDR10/PQ/HLG transmission is verified at 120 FPS; arbitrary fractional selection is not a blanket hardware/performance guarantee.

## Opt-in Main10 GPU conversion
- HEVC only: pass --hdr sdr10, --hdr hdr10 or --hdr hlg; omitted or off retains the 8-bit path. H.264 + Main10 is rejected. The separate side-effect-free --native10-capabilities reports GPU_NATIVE_10BIT_CAPS:SDR10=1;HDR10=1;HLG=1; the existing --capabilities output is unchanged.
- The existing shared RGBA8 textures are read on the NVIDIA device, compute shaders write separate P010 luma and chroma plane UAVs (10-bit limited range, exact 6-bit packing, vertical 2-pixel left-sited chroma average (H.265 chroma_sample_loc_type = 0)), then register P010 surfaces with Main10 NVENC. No CPU raw frames or CPU upload/readback in the stream. Source key remains acquired until conversion and encode completion.
- SDR10 preserves nonlinear sRGB transfer and BT.709 gamut/matrix. HDR10 and HLG linearize sRGB, convert BT.709 primaries to BT.2020, then apply BT.2100 PQ (203-nit SDR reference white) or HLG (inverse nominal 1000-nit display OOTF, gamma 1.2). These are **SDR-derived outputs**, not recovered original HDR highlights. HDR10 uses static Rec.2020/D65 mastering envelope 0.0001-203 nits and conservative upper-bound MaxCLL/MaxFALL 203; these are transform bounds, not measured display/content values. HLG has only proper VUI and no HDR10 mastering SEI; SDR10 has SDR VUI and no HDR SEI.
- test_native10_tcp.py is an optional hardware fixture (no VR or handset): validates actual 2160-by-1080 Main10 output profile/range/transfer/primaries, SEI presence/values, decoded YUV against independent references, and ordered green to black to blue epochs. Run only with no live VR/ADB forward on TCP 6004: python tools/native_nvenc/test_native10_tcp.py --producer <test_gpu_stream_native.exe> --consumer <vrfusion_gpu_consumer.exe> --output-dir <new temp dir> --ffmpeg <ffmpeg.exe> --ffprobe <ffprobe.exe>.
- D3D11.3 planar UAV and NVENC P010 registration must actually work; otherwise initialization fails before claiming the reader and launcher can fallback. Capability print asserts included implementation, not hardware/handset support.

## Native HDR10+ (SDR-derived, dynamic metadata)

- HEVC Main10/PQ: explicit `--hdr hdr10plus`. Separate probe
  `--native-hdr10plus-capabilities` prints
  `GPU_NATIVE_HDR10PLUS_CAPS:HDR10PLUS=1`; old capability strings are unchanged.
- On the same keyed source frame, a GPU shader analyzes a deterministic
  12-pixel grid with varying phase: 16,200 samples, 2,031 bins of linear BT.2020
  MaxRGB in 0.1-nit units, channel maxima, Q6 sum and count (8,144-byte
  statistics-only readback, not raw pixels). Measured maxSCL, average MaxRGB
  and percentiles are encoded as a 49-byte ST 2094-40 App 1 T.35 payload.
  Reserved V1/V2 fields are 0/255, the label 99 uses rank 99.98%, and FBP=0
  explicitly denotes not calculated. There is no invented display peak,
  spatial grid, tone curve or artistic trim. Sampling is not a full-image
  HDR mastering analysis.
- NVENC receives per-picture SEI payloadType 4; the exact T.35 bytes are
  independently validated before the matching AU is sent. Any missing,
  duplicate, malformed or mismatched payload fails closed.
- The optional hardware fixtures `test_gpu_hdr10plus.cpp` (144 phases) and
  `test_hdr10plus_tcp.py` (moving green/blue, black, wake) verified actual GPU
  statistics and every 49-byte metadata payload against decoded pixels.
  At 120 FPS synthetic localhost, 464 AUs, one skip, zero ring drops,
  conversion/analysis/encode/send mean 1.465 ms/p95 1.798 ms; publication-to-send
  mean 2.550 ms/p95 3.171 ms. The GPU stats probe alone averaged 0.128 ms.
  Actual Samsung live native HDR10+ at 120 Hz/50 Mbps separately showed
  113–120 source FPS, ~118 submitted FPS on Android, 936 metadata matches and
  zero unmatched or metadata-less buffers. This is reception/decoder evidence,
  not certified panel tone mapping.
- Native polling uses a private high-resolution waitable timer so Windows
  coarse Sleep(1) does not impose a ~60 FPS bottleneck when timer resolution
  is low. No global timer setting is changed.

## Experimental Dolby Vision P8.1 (dual gate)

- `--hdr dovi_p81` is HEVC Main10 High tier, BT.2020/PQ and limited range,
  plus one genuine NAL 62 RPU after the matching base-layer picture; it is
  **not** an HDR10+ SEI, dual-layer stream, or recovered source HDR.
  Only bounded CBR 5–150 Mbps and 1–120 FPS are supported (no CQP).
- The separately built, verified local `vrfusion_dovi_live.dll` must be beside
  the executable. `--native-dovi-capabilities` loads only that sibling DLL,
  checks ABI 1 and black/white serializer self-tests, then prints exactly
  `GPU_NATIVE_DOVI_CAPS:P81=1`; failure returns nonzero. No network, VR, or GPU
  is used by this probe. `--dovi-config <fps> <bitrate>` returns
  `GPU_NATIVE_DOVI_CONFIG:<48 hex characters>`, the 24-byte P8.1 record derived
  from explicit rate/width and high-tier bitrate limits. For 2160×1080 at
  50 Mbps the actual muxed records verified level 8 at 120 FPS and level 6 at
  60 FPS. Do not select this mode without actual Dolby Vision display,
  compatible decoder/rate and receiver AU protocol gates.
- A separate GPU shader calculates a sampled linear BT.2020 luminance proxy
  from the same real SDR-derived source: 16,200 samples, 16-byte min/max/sum/
  count readback in Q6. The actual SDR reference white stays 203 nits. P8.1 L6
  and BL static SEI use the explicitly hypothetical 1000-nit reference
  envelope (minimum 0.0001 nit), with unknown CLL/FALL 0. libdovi applies
  documented CM2.9 L1 normalization; measured versus represented PQ values
  are logged separately. For black, measured (0,0,0) becomes represented
  (0,2081,819), **not measured luminance**. No creative trim is invented.
- The helper validates one AUD, one picture, first-slice/IDR correspondence,
  absence of preexisting RPU/EL and matching NAL 62 before sending. Epoch
  discard/IDR and standby black ownership rules remain in force.
- Actual native synthetic GPU/TCP verification at 120 and 60 FPS independently
  parsed all 466/243 RPUs against decoded moving-luma L1/L6, compared base
  decoded pixels with RPU removed, and matched FFmpeg-muxed dvvC byte-for-byte
  to the query. At 120 FPS: 240 moving, 20 black, 206 wake frames; zero skips
  or ring drops, mean 1.470 ms/p95 1.892 ms conversion/analysis/encode/send.
  At 60 FPS: 120 moving, 20 black, 103 wake; only expected cadence skips,
  zero ring drops, mean 1.559 ms/p95 2.130 ms. GPU luma probe (144 phases)
  averaged 0.113 ms. These are localhost synthetic tests, **not Dolby
  certification, phone playback, or display certification**.
- Optional tests: `test_gpu_dovi_luma.cpp`, `test_dovi_tcp.py` with producer
  fixture, helper, libdovi serializer verification CLI, FFmpeg and ffprobe.
  No live VR/ADB forward on port 6004 while running. See
  `tools/dolby_vision/README.md` for actual DLL ABI and build instructions.

## Shared resource protocol and lifecycle

- Current-user-only v2 mapped state `Local\VRFusionGpuState`, immutable magic,
  version, geometry, D3D11 adapter LUID, producer PID and random generation.
  The producer exposes four named NT texture handles; consumer opens by exact
  generation and name on the same NVIDIA adapter, verifies 2160×1080 RGBA8 and
  registers once with `NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX`: ABGR word format for
  SDR or separate P010 conversion surfaces for Main10.
- Connect phone only after producer READY / compatible resources and native
  encoder successfully initialized. Startup polls at most five seconds for a
  delayed, stopped or initializing unclaimed mapping, closes stale handles
  between retries so the producer can recreate the generation after raw-reader
  teardown, checks stop-file each poll and rejects incompatible ABI or existing
  reader immediately. Reader exclusively claims PID via CAS and
  sends heartbeat; producer transitions ACTIVE when no legacy readers remain.
  Never use stale mappings or wrong-generation handles.
- Each iteration acquires ready texture key 1 without blocking, reads its guarded
  metadata, keeps latest sequence in current epoch, and releases older slots
  immediately. Actual GPU input stays mapped/in-flight only until the asynchronous
  encode event; unmap and key 0 return **before** sending compressed AU over TCP.
  No CPU-readable raw texture, readback, raw frame copy or upload exists here.
- Frame IDs checked against NVENC output timestamps, every AU is checked for
  Annex B single-picture structure and no B picture. First AU and every epoch
  transition must contain VPS/SPS/PPS followed by IDR for HEVC, or SPS/PPS
  followed by IDR for H.264. If an encoded AU is
  discarded, force a new IDR before subsequent send to avoid invalid references.
- Even epoch is scene; odd epoch is fresh GPU black (~10 fps) supplied by driver.
  Drop wrong-epoch queued surfaces, discard old-epoch encoded pictures, force
  decoder refresh on new current epoch. Consumer stays connected during standby
  and wake. No **new** stale AU begins after observed epoch change; bytes already
  sent to TCP cannot be retracted, and if an epoch changes mid-partial AU, abort
  this connection and trigger safe fallback instead of continuing a corrupt
  bitstream. On any state/address/epoch-generation/validation failure, timeout,
  or incompatible producer stop, explicitly fail closed. 100 ms maximum age
  from publication to start of compressed send; no fresh valid frame for 1s fails.
  TCP connection timeout 2s, send timeout 500ms, heartbeat deadline 1500ms;
  at hardware timeout do not release an in-flight texture, abandon generation.
- All statistics use bounded rolling history rather than growing RAM; one
  compressed AU buffering, no raw pixels in CPU memory. Stop-file is polled
  continuously, cleanup relinquishes claimed PID (only own PID), invalidates
  heartbeat, unmaps completed resources and closes native session/socket.

## Validation scope

A synthetic production D3D11 -> NVENC -> TCP fixture verified transitions
between fresh green, black standby and fresh blue epochs: 120 FPS gave
240 green / 20 black / 240 blue pictures; 60 FPS gave 120 green / 20 black /
90 blue pictures. The first picture of each epoch contained VPS/SPS/PPS and
IDR. The 60 FPS test exercises the helper, not a guarantee of physical panel
output. Hardware fixtures must be launched explicitly; ordinary CI compiles
and runs only the pure C++ epoch/access-unit stream-policy test.

On a single live test machine in SteamVR Home only, legacy FFmpeg vs native GPU
measured 61.07 -> 119.15 unique scene FPS and 96.52% -> 0.72% of unique timing
records had repeated presents (numFramePresents>1). Native consumer FPS was
118.75. GPU publication-to-send averaged 3.37 ms, p95 4.62 ms; neither is
end-to-end headset latency. A repeat run improved 78.34 -> 119.15 unique FPS.
The Android decoder's 2 ms output poll raised submitted SurfaceView frames
from about 105-112 to 118-119.5 FPS; physical presentation is not measured by
that counter. Game-specific throughput and physical panel output still need
their own validation.

A later Samsung live H.264 test confirmed hardware decoder `c2.qti.avc` and
about 116–119 submitted SurfaceView frames/s after startup; it does not establish
120 FPS throughout the full run or physical panel presentation. Samsung HEVC
also approached 120 FPS. Redmi 11 Pro Wi-Fi HEVC measured about 89–90 FPS at a
90 FPS/50 Mbps target, and about 95–104 FPS at the 120 FPS target. Codec/4K
advertised limits remain distinct from live throughput. The Galaxy Note8 (60 Hz screen)
started native H.264 directly at 60 FPS and 20 Mbps after the startup safety
change, measured about 56–60 FPS steady and a clean live screenshot. Its HEVC
double-buffered test improved to about 50–60 FPS with intermittent dips, but
the user reported orange bands. The legacy Qualcomm OMX HEVC Android path now
assembles complete bounded 2 MiB access units preserving original headers and
SEI, resynchronizing on a real IDR with complete VPS/SPS/PPS after loss. The
modern ordinary HEVC and H.264 paths are unchanged. All 13 JVM tests pass, but the new
Note8 HEVC APK still awaits manual installation and live hardware validation;
clean HEVC playback on Note8 is not established.

## Third-party notice

`third_party/nvEncodeAPI.h` is NVIDIA's permissive MIT-style API declaration
header (NVIDIA 2010–2024 copyright, original notice preserved in situ).
Pinned upstream tag `n13.0.19.1`, verified dereferenced commit
`88fee5c37318c991a8762d423530f91681e32e3a`, official source:
https://raw.githubusercontent.com/FFmpeg/nv-codec-headers/88fee5c37318c991a8762d423530f91681e32e3a/include/ffnvcodec/nvEncodeAPI.h
SHA256 `4FE4094541EF0F8A13249D97A8692DC5F835A6E9DD42EEADB3E2F7321D54DC7E`.
No external binaries vendored or installers invoked. Load System32
`nvEncodeAPI64.dll` only. Runtime queried for API >=13.0.

See `tools/native_nvenc_qa` for measured synthetic proof and verification.
Primary references: https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/nvenc-video-encoder-api-prog-guide/ and https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_resource_misc_flag .

## Production protocol test

With SteamVR and all encoder/ADB-forward processes stopped, compile the synthetic
producer fixture from `tests/test_gpu_stream_native.cpp` (see driver test build),
then invoke:

```powershell
python tools/native_nvenc/test_epoch_tcp.py --producer <fixture.exe> --consumer <staged-consumer.exe> --output-dir <new-temp-directory> --ffmpeg .\ffmpeg.exe
```

This binds localhost-only TCP 6004, starts the actual v2 producer fixture with
synthetic green/black/blue frames, then runs the production consumer at 120 and
60 FPS. Does not launch SteamVR or connect to a phone. CPU decoder checks each
color epoch forms precisely one contiguous run, each starts VPS/SPS/PPS/IDR,
frame count and SDR VUI, no B frames. The 120 test ends by intentional producer
stop (must exit 1); the 60 test ends by explicit stop file (must exit 0).
Measured actual v2 GPU/TCP runs on RTX 5060: at 120, decoded 240 green, 20 black,
240 blue (500 ordered pictures, 0 ring drops); at 60, decoded 120 green, 20 black,
90 blue (230 pictures, clean stop during blue). All three epochs refreshed decoder
with AUD35/VPS32/SPS33/PPS34/IDR19, no stale color frames. Native 60 test mean
encode+TCP send 1.382 ms, p95 2.118 ms; publication→send mean 3.886 ms,
p95 9.575 ms. These are synthetic local TCP, not glass-to-glass latency.

### Native H.264 validation

Run the same `test_epoch_tcp.py` fixture with `--codec h264`. Two actual synthetic
v2 D3D11→NVENC→TCP runs confirmed H.264 High, yuv420p SDR VUI BT.709/sRGB/tv, no
B pictures and exact SPS timing at 120 and 60 FPS. At 120 decoded exactly 500
frames (240 green,20 black,240 blue), no ring drops or skipped frames; at 60
exactly 230 (120 green,20 black,90 blue), intentional lower-rate skips, no ring
drops, clean stop. Each epoch's first access unit contains AUD9/SPS7/PPS8/IDR5;
colors remained contiguous across standby/wake. H.264 raw stream FFmpeg
heuristics can report the field rate (2x true rate) or default to 25fps; test
uses passthrough decode and verifies frame rate directly from SPS `time_scale /
(2*num_units_in_tick)` without dropping pictures. Mean H.264 60 synthetic
encode+local TCP send 1.485ms, p95 1.815ms. These are fixture measurements, not
real headset or glass-to-glass performance. HEVC default retains the same
configuration and actual 500-picture HEVC Annex-B fixture policy test passes.

## Optional R8 isolated dynamic-bitrate hardware fixture

This diagnostic uses the same native encoder path but a separately compiled
`consumer.cpp` with `/DVRFUSION_TEST_RECONFIGURE`. Do not deploy that executable.
The ordinary build does not accept `--test-reconfigure-bitrate`. No launcher or
phone-side live bitrate control is exposed by this fixture. On a PC with no live
VR producer or ADB forward on TCP 6004, build `tests/test_gpu_stream_native.cpp`
and the diagnostic consumer using the normal x64 compiler/link settings from
`build.ps1`, adding the macro only to the diagnostic consumer. Run:

```powershell
python -B tools/native_nvenc/test_reconfigure_tcp.py --producer <test_producer.exe> --consumer <diagnostic_consumer.exe> --ffprobe <ffprobe.exe> --isolated-hardware-test
```

The fixture exclusively binds localhost before it starts a synthetic producer,
queries the actual encoder's dynamic bitrate capability, requests one CBR
change after 60 sent frames, and verifies a new IDR with parameter sets and
complete decoding before and after the boundary. It checks H.264 High SDR
12→24 Mbps and HEVC Main SDR 24→12 Mbps at 2160×1080/60 fps, same epoch, 5 s each.
It cleans only its own child processes and temporary stop-path directory.
Bitrate configuration success on synthetic content is not measured target
throughput, actual Android decoder acceptance, live SteamVR continuity, HDR/DV
compatibility, persistent settings, or transaction rollback proof.
## Experimental one-way pressure bitrate reduction (R8/B4, default OFF)

The native consumer accepts `--experimental-pressure-bitrate N` only for an
eligible ordinary SDR CBR H.264/HEVC direct TCP session (2160×1080, 30–120 Hz),
with a lower integer target in 5–149 Mbps. It is not enabled by the launcher or
phone. H2, HDR/10-bit, L4, scaling, center-QP, contrast, CQP and diagnostic modes
are not eligible. Missing capability means unsupported and leaves the original
CBR unchanged. Two consecutive same-epoch windows with complete access units
and sustained successful send-call pressure are required; gaps, standby or
ownership/epoch changes discard evidence. At most one transition is attempted,
with idle slots, owner/epoch checks around NVENC, forced headers and IDR, and
complete local TCP write before reporting `local_idr_sent`. The 1-second
confirmation bound cannot interrupt a blocking driver call. Uncertain changes
terminate this consumer rather than claiming success or retrying blindly.
Independent CPU fixtures cover normal and H2 builds. This is **not** a decoder
ACK, measured target bitrate, seamless physical SteamVR/Android recovery or
proven live pressure adaptation; the existing isolated hardware test above
is a separate reconfiguration fixture. No automatic increase or persistent
settings are introduced.

## Device loss and generation ownership

A real D3D removal/hung/reset HRESULT (including the removal reason queried
from the actual owned D3D device after a failed operation) is terminal. The
consumer emits the fixed 202 marker and matching canonical failure reason only
for that evidence; NVENC failures and wait timeouts alone do not qualify.
A failed or ambiguous keyed-mutex operation abandons the generation rather
than returning an unsafe texture. Cleanup retires only the exact owned claim,
does not return mapped or in-flight resources, and skips per-resource
operations after abandonment. The launcher stops instead of falling back to
the same dead device. A fresh explicit session is required; no system GPU
reset, GPU preference change or automatic hardware recovery is performed.

## Experimental SDR text contrast (P5)

Normal Start VR and ordinary native arguments leave contrast off. The Control
Center Optics tab has a different **Start with SDR contrast** action with a
1–40% strength slider. Use an SDR H.264 or HEVC profile with a 1–60 FPS cap,
5–150 Mbps CBR and the ordinary 120-FPS native source. The option is one
launcher invocation only; it is not saved in the stream profile. CLI equivalent:

```powershell
.\Start_VR_Session.ps1 -Codec h264 -OutputFps 60 -BitrateMbps 30 -ExperimentalSdrContrastPercent 20
```

The launcher proves capability before starting the phone or SteamVR and
refuses incompatible native paths or runtime fallback (including a camera
route change). This is separate from the H2 protected preview, HDR, and
other native fixtures. The helper capability command exits without GPU
initialization. A dedicated private RGBA8 output per keyed source slot is
registered for encoding; standby stays exact-copy, ownership/freshness
loss ends the experimental route, no source texture is modified. The UI
first-frame status means an enhanced scene access unit was sent by this
owned launcher, not a decoded/displayed frame or a measured quality gain.
Isolated shader parity was previously verified on one RTX device; live
NVENC cost, VBV, real optical A/B and runtime interoperability remain unverified.

## Experimental central quality weighting (A5/D5)

In Control Center → Optics choose **Start with central quality**. This is
a separate one-session experiment, not eye tracking, physical lens
calibration, or a permanent setting. It requires H.264 SDR, 1–60 output FPS,
5–150 Mbps CBR and the native 120-FPS source. It cannot combine with SDR
contrast, H2, HDR or downscale. CLI:

```powershell
.\Start_VR_Session.ps1 -Codec h264 -OutputFps 60 -BitrateMbps 30 -ExperimentalCenterQp
```

The producer's optional VGM1 per-generation sidecar carries the actual
clamped shift and virtual render projection centre, matched to a current
keyed slot by generation, epoch, sequence and QPC. The 135×68 signed MB map
is held per slot through NVENC completion. Standby uses a neutral map.
Missing or stale scene geometry, incompatible codec, driver/native helper,
or runtime route failure refuses the requested experiment without raw or
ordinary fallback. The real encoder initialization with DELTA map mode is
the support gate, not a proxy capability. The isolated RTX test previously
showed improved central synthetic PSNR at similar bytes; live optics,
VBV, encoder load and phone presentation remain unverified.

### Experimental L4 owned HDR10 PiP transport

VGL1 is a separate experimental same-user Windows IPC route. The capture-side coordinator, native HEVC Main10 encoder and explicit Windows launcher option are wired. They are experimental, never the default. Use the separate HDR10 PiP start button in Control Center Optics, or start the selected phone session with `Start_VR_Session.ps1 -Codec hevc_hdr10 -ExperimentalHdrPip` plus its usual exact ADB selection; manually select PiP when prompted. A ready camera, confirmed HDR10/Main10 and refresh, exact registered vrserver process creation identity, and a matching native sender are required. No camera selection is applied automatically, and a changed scope or stream failure stops rather than falling back. The authorized launcher/driver must independently agree on both process creation identities, a fresh 128-bit nonce, capture generation, and already-selected PiP-mode camera generation. VGS2 map, texture names, slot layout and routing are unchanged. VGL1 does not discover owners, start a camera, apply preferences or fall back to scene-only video. It is not a security boundary against arbitrary processes running as the same Windows user.

The producer owns four 2160x1560 keyed atlases. Every atlas carries its exact held frame receipt; the consumer must open every matching resource on the same adapter before its sticky claim. The peer process handle and bounded heartbeat retire stale generations. An epoch change rejects old receipts, including old awake pixels during standby. A consumer callback can convert to base HDR10 P010 only while holding the atlas; it must not encode/send until a successful return and its independent current-epoch check. Device or ambiguous key failure retires the route. An exact declared legacy SDR/sRGB interpretation is an assumption, not measured physical HDR.

The local rendezvous uses a same-user message pipe with remote clients rejected, OS-verified peer PID and creation identity, bounded request/reply, explicit base HDR10 mode, fresh challenge, and a producer-generated nonce. The client must be given the independently identified exact vrserver creation identity. No UDP command arms this route; the existing camera mode must already be PiP. Camera selection/selected-sensor/standby/raw-reader transitions retire before changing scope; a fresh explicit session is required rather than migrating an old camera owner. The Windows fixture `test_l4_session_gpu.cpp` uses two actual processes and separate D3D11 devices, private inherited pipes for the test parent identity, and the actual local message pipe for the offer. Its coordinator mode exercises the real capture reservation, missing-camera drop and selection-generation retirement. It checks wrong nonce, process-creation identity, camera selection, duplicate claim, named shared textures, both eyes, and standby P010. CI builds the GPU fixture without running it on hosted hardware; the pure contract test runs on Windows/Linux. The separate `test_l4_native_tcp.py` hardware fixture launches the actual native sender with a synthetic local producer and listens only on 127.0.0.1:6004. It verifies Main10/PQ VUI and static mastering/CLL, decoded base and both PiP regions, normal stop and terminal selection retirement. This is not a deployed VR, real camera or phone/display end-to-end proof. No HDR10+, Dolby Vision or H2 combination is supported.

## Experimental finite-GOP recovery (A2/D2, B4/K2)

The native consumer accepts the explicit CLI option `--experimental-gop-recovery baseline|long` for ordinary TCP H.264/HEVC SDR CBR (5–150 Mbps, 30–120 FPS). It is off by default, not exposed by the launcher or automatically enabled, and rejects other preview/pressure/H2/HDR/DV/diagnostic modes. `baseline` retains the ordinary quarter-rate GOP; `long` uses a finite `floor(fps)` frame interval (15 vs 60 frames at 60 FPS). Neither uses B-frames or promises an exact wall-clock IDR interval.

Both modes require the first fresh AU after at least 500 ms since the last complete local send in the same scene to contain IDR plus codec parameters before any bytes are sent. A partial failed AU is never retried. Epoch changes retain the normal recovery policy. An optional `GPU_NATIVE_GOP_V1` local report covers up to 600 successful current-epoch AUs, including encoder IDR count, idle recovery count, p95/p99 AU sizes and local publication-to-complete-send age (when valid). A local send is not a decoder ACK, network throughput measurement, phone display measurement or quality improvement claim. Boundary, ownership, header and partial write tests are synthetic; a real controlled A/B is still required.

## Allocation-free native metadata validation

The Annex-B start-code scan now skips nonzero runs with a bounded search while preserving the original 3/4-byte start offsets, zero-run handling and emulation-prevention semantics. HDR10+ T.35 verification consumes escaped SEI bytes using bounded readers instead of building a temporary RBSP vector; unrelated metadata and malformed payloads retain the existing acceptance policy. The emitted access units, encoder profile, codec parameters and wire bytes are unchanged.

The pure native test executables expose opt-in `--benchmark-annexb` and `--benchmark-t35` measurements (not CI timing gates). On one local Windows x64 synthetic test, sparse 64/256 KiB scans were about 7–9× faster and dense/zero-heavy cases were not slower; T.35 verification eliminated allocations in the tested multi-SEI and large unrelated-SEI cases. Differential and guard-page fixtures verify equivalence, not end-to-end video latency, measured VR FPS, or encoder quality.

The selected H2 sender also re-observes the source-frame age after blocking C++ admission probes and at the final C++ boundary before the first ABI write. An expired frame can be discarded without spending an ordinal only before admission and while the same owner remains current; after admission a failed first-write fence retires the route, and a partial AU completes or retires without an age-based cut. This is a C++ pre-ABI observation, not a bound on the nested Rust/TLS/socket first-byte time or headset presentation. The deterministic owner, age and short-write tests do not activate a GPU, network or phone.
