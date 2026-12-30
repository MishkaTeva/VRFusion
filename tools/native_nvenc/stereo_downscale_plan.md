# H2: private-texture SDR downscale contract (offline candidate)

**Not a live feature.** No producer, consumer, launcher, phone, shared mapping ABI,
settings or capability advertisement changes are made. The CPU reference uses
only fictional pixel callbacks; it is not a GPU benchmark or an encoder.

## Why this is not yet a runtime scale setting

- V2 transport source is four exclusive keyed-mutex RGBA8 UNORM textures,
  2160×1080 with square 1080-pixel eyes, one mip, array element and sample.
  Producer copies/clips each eye or publishes black in an odd epoch. Its
  descriptor and ownership protocol must remain unchanged.
- The native consumer currently registers that full texture directly for SDR,
  or full-size private P010 surfaces for Main10. NVENC initialization,
  registration and picture input dimensions all use the same fixed geometry.
- Android `VideoWorker.openDecoder` configures the initial MediaFormat at
  2160×1080, and capability probes/explicit HDR+ and DV logic test that exact
  size. Output crop/visible-size handling is not negotiation or proof that
  other sizes can sustain the requested rate.
- SteamVR's existing per-phone render ceiling is a recommendation, not the
  encoded transport geometry. Do not silently link optical/HMD scale or VRAM
  advisors to this proposed downscale.

## Initial candidate geometry

Owner-selected SDR H.264 or HEVC only, exact current selected-phone intent and
decoder configuration ACK required (not currently available). The trusted
coordinator must bind it to its nonsecret session revision and producer
generation, exact output geometry and rate. The reference refuses HDR/Main10,
HLG, HDR10+, DV and any missing/mismatched evidence. OFF does not create a
private image or run this filter; existing source validation and direct SDR
path remain in charge.

The bounded initial area kernel accepts every even output eye size from 540
through 1078. Geometry stays exactly 2N×N; even N aligns 4:2:0 and the center
eye boundary. N=1080 must use the existing bypass; N below 540 would exceed
the initial 2:1 filter bound and needs a separately measured kernel, not silent
clamping. This is a declared filter constraint, not a handset whitelist.

An output pixel x in one eye spans [x·1080/N,(x+1)·1080/N) in source-eye pixel
coordinates. Exact integer overlap weights sum to 1080 per axis; at most
three source taps per axis. The other eye is never sampled. Accumulate sRGB
RGB in linear light and encode sRGB again before NVENC; alpha is independently
averaged (ABGR encode does not composite it). This reference is not an HDR
conversion or metadata generator. Example 1440×720 output is 44.4% of original
pixel count, not a promised compression ratio, frame rate or latency win.

## Required native integration proof, in order

1. A local explicit per-session selection with a **fresh**, authenticated/scope-
   matched selected-phone ACK of exact codec, size, rate (not old STAT cached
   capability). Have the receiver configure that exact size and confirm
   actual visible geometry on first decoded output. Recheck after reconnect;
   no reuse on another device or epoch. Unknown/rejected proof must leave the
   current 2160×1080 default available, never label the default as downscaled.
2. On the existing same-adapter D3D11 consumer, verify format-support/typed UAV
   and allocate private default-usage RGBA8 GPU textures at 2N×N, without any
   staging/readback in the stream. One private surface per in-flight slot or
   equivalent proven completion fence. Hold the source keyed mutex through
   the copy/compute and safe GPU handoff; simplest first implementation
   retains it until encode event completes. No reuse while NVENC mapped or
   in-flight. Generation/epoch/sequence/heartbeat/key/age checks from
   `consumer.cpp` are authoritative; recheck before submission and TCP send.
3. Set actual NVENC initialization, register resource, input dimensions and
   DAR consistently to 2N×N. Size changes restart private encoder/receiver
   connection, not change shared producer ABI or reuse old codec refs.
   Require new VPS/SPS/PPS+IDR or SPS/PPS+IDR and retain existing
   discard-then-IDR/stale-epoch/partial-TCP rules. Odd epoch black is a real
   fresh frame, not retained prior scene.
4. Either implement identical negotiated geometry for raw fallback or fail
   closed; never silently send 2160×1080 on a downscaled connection. Explicit
   rollback requires new full-size negotiation and encoder/decoder boundary.
   HDR and DV stay unavailable until their complete geometry-specific
   decoder intent, color transfer and statistics from **actual encoded**
   pixels are independently validated.
5. Before any real use: staged GPU fixture with left/right solid colors,
   boundary impulses, checkerboards, fractional footprints and black/wake,
   compare GPU readback **test-only** against this CPU oracle (≤1 UNORM
   step), ffprobe and decoded visible dimensions, both SDR codecs and
   IDRs. Test wrong format, stale epoch, stop, disconnect and resource-failure
   rollback. Compare same-scene/frame-rate native baseline vs opt-in using
   actual GPU timing, ring drops, frame age/latency and encoder/decoder
   throughput at 60/90/120 when supported. Require improvement without
   measured latency/quality regression before considering live opt-in.

## Isolated GPU implementation and hardware fixture

`stereo_downscale_gpu.h` now contains the separately tested D3D11 compute
implementation of the exact area footprint, not an encoder integration. It
requires a same-device default RGBA8 SRV source, validated declared plan and
frame evidence, typed UAV capability, a dedicated immediate context and a
private default-usage output texture. No source pixels are copied to CPU in
this implementation. Submission is only an enqueue receipt, not a completion
fence; the future real owner must keep source and destination alive and prevent
reuse until the downstream native encode completion event.

Build `tools/native_nvenc/test_stereo_downscale_gpu.cpp` with x64 MSVC C++17,
`/W4 /WX /O2 /EHsc`; the fixture links D3D11 and D3DCompiler via header pragmas.
It is an explicit hardware test of synthetic textures only, not a default CI
run. The regular Windows CPU-plan test compiles the exact HLSL without opening a
GPU device. The hardware fixture compared 2,691,984 synthetic output pixels
across 1080×540, 1440×720, 1996×998 and 2156×1078 against the independent CPU
reference (max 1 UNORM step); solid red/blue eye isolation and black were exact.
Wrong geometry, changed epoch and missing key evidence were rejected. No
NVENC registration, wire geometry, actual decoder acceptance, real scene,
glass-to-glass latency or performance improvement is claimed.
### Isolated encoder integration fixture (not deployed)

Compile `consumer.cpp` with `/DVRFUSION_TEST_DOWNSCALE` and the normal build
settings, and `tests/test_gpu_stream_native.cpp` as an explicit synthetic
producer. The test-only consumer accepts `--test-downscale-eye 720` exclusively
for five-second localhost 60/90/120 FPS SDR CBR runs. It is not a trusted real peer ACK.
Run `python -B tools/native_nvenc/test_downscale_tcp.py --producer <test_producer.exe> --consumer <diagnostic_consumer.exe> --ffmpeg <ffmpeg.exe> --ffprobe <ffprobe.exe> --isolated-hardware-test` with no live VR/ADB forward on 6004. The actual tests decoded 200 frames in each codec, correct eye colors and black/wake epochs with fresh parameter sets/IDR. Add `--rates 90 120` for the two higher target rates, and optionally `--decoder-fixtures <empty-stage-directory>` to retain only the first 120 fully checked synthetic scene AUs per codec/rate for the independent handset probe. RTX 5060 passed both codecs at both rates; 290 frames per run at 90, 380–381 at 120, zero ring drops, and decoded correct geometry/eye/black/wake/IDR. The displayed progress reports actual scene windows, while whole-run FPS includes the 10 Hz standby. The ordinary consumer still rejects the flag and sends its unchanged full geometry; no real phone, HDR/DV, rollback, actual latency or performance claim.
### Isolated Android decoder fixture (manual hardware test)

`tools/diagnostics/H2DecoderProbe.java` is a standalone, headless, test-only
Android 10+ diagnostic. Compile with the Android SDK 34 `android.jar` and
D8 `--min-api 29` into a jar containing `classes.dex`. It consumes exactly
120 generated AUD-delimited AVC or HEVC access units; it refuses other counts,
overlarge streams, unsupported format/rate, and software-only codecs. Use only
synthetic files, e.g. FFmpeg `testsrc2=size=1440x720:rate=60`, 120 frames,
8-bit yuv420p SDR BT.709, `aud=1:repeat-headers=1:keyint=15:min-keyint=15:scenecut=0:bframes=0`
with libx264 or libx265 and zerolatency. On an explicitly selected authorized
ADB device with the ordinary app stopped, copy the jar and fixture to a new
shell-owned temporary directory; make the jar read-only and invoke
`CLASSPATH=<temporary>/probe.jar timeout 35 app_process /system/bin H2DecoderProbe video/avc <temporary>/avc.h264 surface`
(or `video/hevc` and the HEVC fixture). Append an explicit `90` or `120` argument for matching high-rate AUs exported by the native fixture (default 60 is unchanged). The diagnostic requires vendor-advertised size/rate support before MediaCodec configure, and reports elapsed batch-decode time after start. Remove only those temporary files
and directory afterwards. No root, service, network listener, UI or microphone
is required. The `image` mode is a separate optional ByteBuffer/image path;
it is not equivalent to a passed Surface test.

Actual Redmi Note 11 Pro hardware: AVC and HEVC independently returned 120/120
output frames and 120/120 YUV ImageReader Surface images, exact 1440x720 crop,
120 unique expected presentation timestamps and EOS; the phone remained asleep
and the VRFusion process did not start. This is separate from the NVENC loopback
fixture. A subsequent test used 120 exported actual native downscale AUs for each
of H.264 and HEVC at both 90/120 target rates: 120/120 frames, images, PTS and EOS
in all four cases, elapsed after codec start AVC 870/825 ms and HEVC 792/676 ms.
The phone stayed asleep; no application installation or microphone. This is not
an end-to-end live stream, authenticated capability ACK, physical refresh/
real-game throughput benchmark, or support claim for another device. Production
negotiation remains unchanged/off.
