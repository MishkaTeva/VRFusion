# Experimental Dolby Vision profile 8.1: offline proof and gated native sender

**Experimental, not certified; compatible-phone rendering is not established.**
The original CPU-only proof below is not itself a live encoder. It is an
interoperability fixture using synthetic gray SDR patterns; it does not start
VRFusion, SteamVR, ADB, a phone, a network listener or a GPU encoder. This original fixture does not
integrate with the launcher or claim support for any phone; see the separately
gated native sender below.

The fixture assigns a hypothetical 1000-nit BT.2020 reference mastering envelope
(0.0001-nit minimum) and creates SDR grayscale test bars, converts actual sRGB
values to linear 203-nit white, then ST2084/PQ luma (10-bit limited range,
neutral chroma). The current installed FFmpeg/libx265 generates a Main10 HEVC
base with correct PQ/BT.2020 VUI, no B frames, AUD per AU, HRD and level 3.1.
The script measures **decoded** grayscale luma on every pixel, computes actual
min and peak luminance and PQ encoding of linear-light mean luminance (an L1
proxy, *not* Dolby's CM algorithm), plus measured MaxCLL and MaxFALL. The second
encode inserts these static light levels; the exact decoded pixels must match.

The serializer uses `dolby_vision = 3.4.0` with no optional features; it creates
one profile 8.1 RPU for each synthetic picture, CM2.9, with real measured L1 and
L6 light levels. The crate provides its standard P8.1 identity mapping and
other profile defaults. No L2/L8 creative trims are invented. The tool rejects
measured L1 outside the crate's documented CM2.9 envelope rather than silently
clamping it. Many dark or uniform real game frames do not satisfy these bounds;
**this is not an implemented solution for them**. It only demonstrates that
measured synthetic metadata can become parsable Dolby Vision RPU NAL 62 data.

The binary serializes and reparses every RPU with the same crate, checking
exact L1 values. The Python proof inserts each validated NAL after a single VCL
slice in its matching AUD-delimited picture; checks source and output NAL
byte identity except for inserted RPUs; checks frame count and PQ VUI using
independent FFprobe, confirms each decoded frame contains both recognized Dolby
Vision RPU and parsed Dolby Vision metadata, and checks exact decoded base
pixels. Current FFprobe does not print L1 extension values; the libdovi round
trip verifies exact L1 without extrapolating independent CM correctness.

## Reproduction (Windows, repository root)

Rust 1.92+, FFmpeg 9.0.2 with libx265, FFprobe, Python 3.11+ standard library.
No global installation; create a dedicated temporary cache/build directory.
The pinned MIT source crate is from crates.io, SHA-256
`9a5f4ca7214c0353837ad9f9f7ac48df4da212aa0333b1adf5a515f1bae1e171`;
upstream commit `d1abe0e27ff2c7ab3339614d06db9f8a058af6b2`.
Cargo.lock pins all transitives and source hashes. Audit downloaded sources
before compilation; only `anyhow` and `radium` contain build scripts
(their inspected purpose in this lock is compiler feature probing/target atomics).
No downloaded binaries. `cargo fetch` is the only dependency network action.

```powershell
$qa = Join-Path $env:TEMP ('vrfusion-dovi-' + [guid]::NewGuid())
$env:CARGO_HOME = Join-Path $qa 'cargo-home'
$env:CARGO_TARGET_DIR = Join-Path $qa 'target'
$manifest = '.\tools\dolby_vision\Cargo.toml'
cargo fetch --locked --manifest-path $manifest
# Inspect the fetched source and build scripts before continuing.
cargo build --locked --offline --release --manifest-path $manifest
python .\tools\dolby_vision\proof.py --ffmpeg .\ffmpeg.exe --ffprobe (Get-Command ffprobe).Source --serializer (Join-Path $env:CARGO_TARGET_DIR 'release\vrfusion_dovi_poc.exe') --out (Join-Path $qa 'fixture')
```

Expected 4/4 recognized RPU frames, distinct L1, measured MaxCLL 195 and
MaxFALL 107 nits, HDR10 base byte/pixel equality and rejection of out-of-range
L1 with no generated output. The fixture's output directory must be new.
For source-format and L1 validation, these are **test artifacts only**. Never
supply the raw HEVC to production clients based on this test.

## Remaining work / boundaries

- Dolby's own CM Analyze long-play analysis includes proprietary temporal
  filtering and algorithms not reproduced here. A real content-mapping and
  display-quality validation path is not yet demonstrated. Current VRFusion
  captures SDR RGBA8, so no clipped HDR highlight detail is recovered.
- The original CPU fixture has no real-time stream integration. The later
  native sender below provides bounded GPU luminance sampling, frame association,
  decoder configuration and synthetic 2160×1080 at 60/120 FPS; compatible handset
  playback still needs independent validation.
- Android display type1 alone proves no decoder. Verify regular hardware
  `video/dolby-vision` exact profile/level/size/rate and playback with real DV CSD
  and access units. Later capability checks on Redmi and Samsung rejected the
  explicit P8.1 request; no successful physical DV rendering has been demonstrated.
- MIT source-code license does not grant Dolby technology patent/trademark
  licensing or certification. Do not distribute or represent this experiment
  as licensed/certified Dolby Vision until applicable rights and validation
  requirements are resolved. No proprietary SDK or existing protected media
  was downloaded or used.

Sources: [quietvoid generator docs](https://github.com/quietvoid/dovi_tool/blob/main/docs/generator.md),
[crate release metadata](https://crates.io/crates/dolby_vision/3.4.0),
[MIT license](https://github.com/quietvoid/dovi_tool/blob/main/LICENSE),
[Dolby official long-play analysis](https://professionalsupport.dolby.com/s/article/Longplay-analysis),
[Dolby public profile table](https://ott.dolby.com/OnDelKits/Dolby_Vision_Online_Delivery_Kit/v1/Documentation/Specs/Visio_Profiles/help_files/topics/c_dovi_profiles_public.html),
[Android HDR architecture](https://source.android.com/docs/core/display/hdr),
[Dolby licensing notice](https://professional.dolby.com/siteassets/pdfs/dolbyvisioninmpegdashspecification_v2_0_public_20190107.pdf).

## Optional Android playback fixture (offline only)

Append `--mp4-sample` to the proof invocation (use a new output directory).
This performs the same synthetic calculation for 1280x720 at 30 fps, 40 frames
(1.333 s), four distinct grayscale scenes. Memory is bounded to this small
fixture; CPU-only. The MP4 uses FFmpeg's `dovi_rpu=compression=none` BSF to derive
and serialize the DOVI configuration from the actual HEVC stream, not a manually
fabricated record or merely a tag. FFprobe must report `dvh1`, Dolby Vision
version 1.0, profile 8, level 2, compatibility ID 1, RPU/BL present and EL absent;
level 2 is the public Dolby table's 1280x720@30 level. All 40 frames must have
both RPU and parsed Dolby Vision metadata. The proof demuxes the MP4, verifies
its reparsed L1/L6 values against the actual measurements using the serializer's
`--verify` mode, and compares decoded PQ base pixels exactly. An FFmpeg warning
about inferring a config is not treated as validation; the independent checks
must all succeed. The local test output was 17,013 bytes, SHA-256
`c5ea714920738682cc2317391ab306e1cb705c8eabdd9844e4f57a0a3cc1a7d5`.
This verifies syntax and metadata preservation only; it is not Dolby certified,
not native game HDR, and a successful hardware decode has not been demonstrated.
Do not enable VRFusion live DV on the basis of the fixture.

## Experimental real-time metadata ABI (standalone DLL)

`src/lib.rs` builds `vrfusion_dovi_live.dll` using the same pinned upstream
crate, no additional dependencies. This is a **metadata serializer**, not a
certified Dolby Content Mapping engine or a complete live video pipeline.
See `dovi_live.h` (ABI version 1) for the C interface. The API accepts three
actual finite linear-light BT.2020 **luminance proxy** measurements in nits
(`0 <= minimum <= mean <= maximum <= 203`), computed from the exact selected
source frame before PQ encoding. The caller must pass the same frame's
measurements and keep the raw/encoded metadata associated with that frame.
This is not Dolby's proprietary LMS analysis, weighted midtone estimation or
temporal filtering. A sampled GPU measurement must be described as approximate.
It must fail closed on missing measurements, mismatched frame identity, bad
values, epoch transition, missing RPU or insufficient output buffer.

Input values are quantized to full-range PQ12 with the ST2084 equation. The
pinned library's explicit `ExtMetadataBlockLevel1::from_stats_cm_version`
upstream CM2.9 normalization is applied: min capped at12, max floored at2081,
average clamped to [819, max-1]. These are the library's representation limits,
not measured brightness: all-black has actual `0/0/0`, represented
`0/2081/819`; black pixels in the base remain black. A uniform white frame has
actual `2378/2378/2378`, represented `12/2378/2377` because of the same upstream
constraints. `VrfusionDoviStats` returns the exact measured and represented
PQ12 triples separately and flags normalization, so the caller can report it
without claiming the represented extrema were measured. No additional artistic
trims or arbitrary content metadata are inserted. The black behavior is
technically parsable; **actual display mapping behavior is not verified**.

The P8.1 mode uses the hypothetical 1000-nit BT.2020 reference envelope
(0.0001-nit minimum) in L6; MaxCLL and MaxFALL are unknown (`0`) for an ongoing
stream, never made-up sequence measurements. The base encoder must use matching
HDR10 static metadata (if provided), 10-bit PQ BT.2020 limited-range video;
SDR reference white remains 203 nits and source content remains SDR. P8.1
identity mapping and other profile defaults originate from libdovi. The output
is a complete Annex-B start code + RPU NAL 62; not an MP4 configuration record or
an HEVC frame. The caller must append to the matching AU after VCL without
creating extra pictures and separately signal accurate Dolby profile/level/
compatibility/BL/EL/RPU configuration based on actual HEVC settings. A new
stream/epoch requires a fresh decoder-safe IDR and config.

Use the isolated Cargo build instructions above (set CARGO_HOME and
CARGO_TARGET_DIR to a separate TEMP directory). Then:

```powershell
cargo test --locked --offline --release --manifest-path .\tools\dolby_vision\Cargo.toml
cargo build --locked --offline --release --manifest-path .\tools\dolby_vision\Cargo.toml
python .\tools\dolby_vision\test_live.py --dll (Join-Path $env:CARGO_TARGET_DIR 'release\vrfusion_dovi_live.dll') --serializer (Join-Path $env:CARGO_TARGET_DIR 'release\vrfusion_dovi_poc.exe') --ffmpeg .\ffmpeg.exe --ffprobe (Get-Command ffprobe).Source --out (Join-Path $qa 'ffi-fixture')
```

This test loads the actual local DLL using ctypes, constructs seven synthetic
SDR RGB scenes (black, near-black, white, multidimensional colors and dark
gradient), computes their linear BT.2020 luminance and encodes the corresponding
PQ 10-bit base, inserts exactly one DLL-generated RPU in each frame, verifies
independent FFprobe metadata on all 7 frames, then re-parses L1/L6 from the
inserted NALs and checks encoded base bytes/pixels unchanged. It specifically
checks invalid inputs/short buffer leave no output, and makes 2400 calls to
benchmark library serialization alone. Observed 6/6 Rust tests plus 7/7
independently decoded RPU frames, mean3.21us/p95 3.9us DLL serialization; no
native GPU, phone, streaming latency or display certification measured here.

Additional references: [libdovi upstream L1 normalization](https://github.com/quietvoid/dovi_tool/blob/main/dolby_vision/src/rpu/extension_metadata/blocks/level1.rs),
[Dolby metadata semantics](https://professionalsupport.dolby.com/s/article/Dolby-Vision-Metadata-Levels),
[Dolby levels table](https://ott.dolby.com/OnDelKits/Dolby_Vision_Online_Delivery_Kit/v1/Documentation/Specs/Visio_Profiles/help_files/topics/c_dovi_levels.html).

## Gated native P8.1 sender (experimental)

The native D3D11/NVENC helper optionally loads the **sibling** `vrfusion_dovi_live.dll`
(versioned ABI and self-tests) only for `--hdr dovi_p81`. Build the helper using
[its existing staging instructions](../native_nvenc/README.md); build the optional
Rust DLL from this pinned manifest in a separate staging directory as above.
Ordinary SDR, SDR10, HDR10, HLG and HDR10+ neither require nor load this DLL.
When explicitly deploying P8.1, treat the verified helper executable and DLL as
a matching pair in `tools/native_nvenc/`, keep the previous pair for rollback
and restore it if the new pair fails. Do not mix independently built ABI versions.
The local generated DLL and Cargo target directory are ignored by Git; CI compiles
metadata tests from source and does not ship a generated DLL.

The helper's side-effect-free `--native-dovi-capabilities` returns exactly
`GPU_NATIVE_DOVI_CAPS:P81=1` only when the sibling serializer loads and its ABI
and self-tests pass. `--dovi-config <fps> <bitrate>` provides the actual 24-byte
configuration for 2160×1080 from configured FPS and bounded CBR 5–150 Mbps; no CQP
or frame markers. It chooses the minimum public level satisfying width, pixels/s
and high-tier bitrate with margin, and provides Profile 8, compatibility ID 1,
base layer and RPU present, enhancement layer absent. The native source remains
SDR RGBA8; GPU luma statistics sampled from the selected frame are approximate
actual linear BT.2020 nits, not invented constant statistics. SDR reference white
203 nits and the hypothetical 1000-nit reference mastering envelope remain
distinct; unknown real-stream MaxCLL/MaxFALL are zero. Measured vs normalized CM2.9
L1 PQ12 triples are distinct, including black. This is not a proprietary content
mapping engine. Exactly one original-picture RPU is appended after VCL to the
matching AU, and a new epoch requires decoder-safe IDR and config.

The selectable experimental setting is `hevc_dovi_p81`. The Control Center and
PC launcher require all of: selected phone advertises display Dolby Vision
(`HDR_TYPES` includes 1), `DOVI_P81_DECODE=1` at stereo geometry,
`DOVI_P81_AU=1`, `DOVI_P81_MAX_FPS` at least the effective target FPS (min of
actual display, nominal source 120 and user's cap), and exact positive local
helper capability. Unknown/negative flags, missing/wrong DLL or rate/CBR are
blocked without changing the saved profile. The launcher obtains the actual
helper record then sends `CODEC DOVI_P81 <fps> <hex>`. The phone must acknowledge
`DOVI_P81_AU=1;DOVI_P81_REQUESTED=1`, exact `DOVI_P81_LEVEL`,
`DOVI_P81_ACTIVE=0` and `HDR10PLUS_REQUESTED=0` before streaming; the request
is checked before SteamVR launch and again at start/rate switches. `ACTIVE=1`
is a separate decoder-active signal (required within 18 s, stale status 8 s
stops); it is not evidence that the physical panel renders Dolby Vision. The
Android client uses the actual sender configuration and original VPS/SPS/PPS
from an IDR for CSD rather than fabricating a config. Native failure stops the
mode, with no silent HDR10/HEVC fallback or unsupported alias.

**Verified scope:** 6 pure Rust FFI tests; 7/7 CPU synthetic colored/black RPU
frames independently decoded, measured and represented L1 values checked. Native
GPU local TCP synthetic 120 FPS produced 466/466 RPUs and 60 FPS produced 243/243,
matching each picture and independently FFprobe-recognized. The actual 24-byte
dvvC level 8 (120) and level 6 (60) matched FFmpeg. Average native processing
including encode, statistics and local send was 1.47 ms and 1.559 ms respectively
(not end-to-end delay or stable game delivery). No native HDR content capture or
Dolby certification is claimed. The Android `dovi-p81-exp-e34d87a1` client passed
14 JVM tests. Real Redmi 11 Pro reported display DV yes, hardware P8.1 decoder no;
Samsung S21 FE reported both no. Both rejected a valid DOVI request
(`REQUESTED=0`, `ACTIVE=0`); actual launcher runs exited 1 before SteamVR startup
and preserved the saved config. Samsung ordinary HDR10+/HEVC ACK and intent reset
still worked. All 66 Control Center tests passed, including conditional selection
policy. The 709/709 synthetic GPU AUs are bitstream validation, not successful
positive handset decoding. Compatible-phone DV decoder/panel rendering remains
unverified. Regression with the new helper and APK on Samsung ordinary HDR10+
reached 116–120 native FPS and 237/2 s submitted (~118.5 FPS); 910 decoded
metadata PTS matched, zero unmatched, with no Dolby RPU. One initial input
timeout caused 1 AU loss and 25 skipped, then recovered; the next three samples
had zero AU loss/skips. No saved user config was modified.
