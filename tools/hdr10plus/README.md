# Experimental VRFusion HDR10+ helper

`stream.py` is the isolated CPU/raw fallback stream process for the existing SDR RGBA8 stereo
pipe and Samsung/other confirmed Main10 + HDR10+ hardware. It must not be used
for a phone unless both its display and HEVC decoder report HDR10+ support.
No dependencies are installed: the current Windows Python 3.11 + NumPy 2.4.6,
repo FFmpeg 9.0.2 with zscale and HEVC NVENC, and NVIDIA GPU were used for QA.
It does not send HDR10+ if dependency, metadata, FFmpeg or transport fails.

## Invocation

From the repo on Windows, for an explicitly selected HDR10+ output mode only:

```powershell
python tools/hdr10plus/stream.py --ffmpeg .\ffmpeg.exe --input '\\.\pipe\vrfusion_stream_sbs2160' --width 2160 --height 1080 --source-fps 120 --fps 60 --bitrate 50 --host 192.0.2.1 --port 6004 --stop-file 'C:\path\to\session.stop'
```

The host above is an example, not the user's address. The launcher must pass
its actual selected phone/ADB-forward endpoint and its session-specific stop
file, and start only one reader of the VRFusion named pipe. For ADB USB forward,
use `--host 127.0.0.1`. Python accepts fractional rates such as `59.94`; the
raw fallback cap is **60 FPS** regardless of display rate. The native GPU path (see [native consumer](../native_nvenc/README.md)) supports up to 120 FPS with a verified compatible helper, handset and codec intent; it does not require this Python helper. If the screen
changes mode, use the existing launcher restart behavior for this child only;
pass `--fps min(actual refresh, source fps, configured ceiling, 60)` without
changing the saved mode or headset refresh. No hardcoded 60/90/120 selection
inside the drop scheduler. Input is still nominally 120 FPS. At a lower output
rate, the helper selects source frames using exact rational phase arithmetic;
no duplicate frames, interpolation, fabricated high rate, or FFmpeg `fps`
filter that could silently decouple metadata from frames. A source below its
nominal rate will produce correspondingly fewer pictures.

`--bitrate 0` selects CQP18; otherwise 5–150 Mbps, as in the main launcher.
Use mutually exclusive `--output FILE` for a new local test file rather than
TCP (exclusive-create to avoid overwriting existing files); never use both.
Exit 0 = finite input cleanly completed (or explicit stop/interrupt); exit 1 =
stream failure, logged to stderr `HDR10PLUS FAILED: ...`; exit 2 = invalid
arguments, including >60 FPS. Progress appears on stderr at approximately one
second of declared output. A failed experimental stream should stop/retry or
report an explicit fallback to ordinary HDR10; never silently label HDR10 as
HDR10+. The launcher can stop via its stop file, wait up to a few seconds, then
terminate this process; on Windows its NVENC child is in a kill-on-close Job,
so hard termination does not leave a stray encoder. No elevation is required.

## What the metadata actually means

The input is ordinary 8-bit SDR. FFmpeg explicitly converts sRGB / BT.709 RGB
to BT.2020 PQ, nominal SDR reference white 203 nits, Main10 P010, limited range,
and HDR10 static mastering/CLL metadata. No clipped native HDR detail can be
restored. The helper computes the dynamic metadata from the actual source frame:
apply the sRGB EOTF, linear BT.709 to linear BT.2020 primary conversion, normalize
relative to 10000 nits (203-nit white in this pipeline). Take deterministic
stratified real samples, one per 12×12 input tile (16,200 samples in 2160×1080).
Estimate MaxSCL per RGB channel, average maxRGB and the measured AppVersion1 distribution fields from actual samples. ST 2094-40:2020 §8.5.4 fixes distribution labels `[1,5,10,25,50,75,90,95,99]`; values for labels 5 and 10 are reserved constants 0 and 255, while label 99 carries the measured 99.98th percentile. The fraction-bright-pixels field is 0 (not calculated, §8.6), not a claim that no pixels are bright. The weighted/smoothed luminance method (§10.4) is not implemented. Sampling may miss isolated extremes.
This is not a full-resolution mastering analysis, certified renderer, HDR10+
Gaming implementation or native game HDR. The same deterministic within-tile
jitter avoids fixed-grid aliasing; edge tiles in nonstandard sizes are slightly
weighted differently. No invented tone mapping curve, display brightness grid,
color saturation map, or constant fake frame statistics is provided. Metadata
uses ST 2094-40 application version 1, one processing window, T.35 registered
user data type 4 carried as a prefix HEVC SEI (NAL 39), immediately before the
first VCL slice. No other SEI type is relabeled as HDR10+.

## Frame matching and failure behavior

Each selected source frame is measured before enqueue and written exactly once
into rawvideo stdin at the declared output rate. NVENC uses no B-frames or
lookahead, fps passthrough, and the tee muxer emits a flushed framecrc record
immediately followed by the corresponding raw HEVC packet on the same pipe
(the existing project already uses this technique for its frame-marker tool).
Check the encoder timebase, duration=1, PTS=DTS=next source sequence (starting
at zero), exact packet size and Adler-32 (seed 0); parse NAL boundaries before
forwarding and require exactly one first slice in a single-layer packet. Reject
existing HDR10+ payloads rather than duplicating them. Missing/reordered frames,
extra/malformed records, incomplete raw or encoded frames, checksum mismatches,
corrupt SEI, encoder failure or metadata queue overflow stop the stream. No
packet is sent until identity and metadata are checked. The FIFO is bounded to
8 descriptors; the helper buffers at most one raw frame at source read and one
encoded AU at consumer, in addition to FFmpeg/NVENC and pipe buffers. TCP has
TCP_NODELAY and a 2s timeout. All frames are separately checked (not TCP
boundaries). Startup and live capture cost must be monitored; game load can
reduce capacity. A socket failure can truncate the last transport packet but
cannot cause later fabricated metadata.

## Offline QA

Pure CPU: `python -m unittest discover -s tools/hdr10plus -p test_stream.py`.
Synthetic actual-size named pipe + NVENC + CPU decoder/pixel checks:

```powershell
python tools/hdr10plus/benchmark.py --ffmpeg .\ffmpeg.exe --out "$env:TEMP\vrfusion-hdr10plus-new-qa" --count 240 --fps 60
```

The benchmark directory must not exist; its named pipe is unique and unrelated
to the game. It creates only synthetic frames (precomputed outside the timer),
original NVENC output and SEI-injected output. The benchmark can additionally
exercise 90/120 FPS internally for capacity measurements; the normal streaming
CLI refuses >60. Verify each decoded picture's dynamic values against the
matching sampled source frame, static HDR metadata and equality of decoded
pixels. Inspect ffprobe JSON for `HDR Dynamic Metadata SMPTE2094-40 (HDR10+)`.
Actual named pipe capacity on this machine: 120 input frames/s → 60 selected
output, 120/120 emitted at 67.9 FPS including startup; 120→120, 240/240 but
only 91.1 FPS including startup. Thus **60 FPS raw fallback limit** is justified;
not a guarantee during gaming. Mean measured time from complete raw frame to
output of the helper+encoder (not additional metadata-only delay, not glass to
glass): ~47 ms for the 60 FPS fixture. Mean measurement ~4.73 ms and SEI relay
~0.28 ms with encoder running, queue high-water 4. Never make this default for
latency-sensitive VR. A first live test on the selected Samsung received a PQ stream, but the helper
achieved only about 45-55 FPS (about 47 FPS mean) with the 60 FPS ceiling.
Subsequent Android diagnostics counted all structurally valid HDR10+ SEI
messages received and queued into MediaCodec. No HDR10+ key surfaced in the
decoder output format; neither the probe nor that output establishes physical
HDR10+ rendering/tone mapping.

## Explicit HDR10+ Android diagnostic mode

The HDR10+ test client build ID was `hdr-au-formatlog-b871c3e2`, APK filename
`VRFusion-hdr-au-formatlog-b871c3e2.apk`. The later experimental P8.1 client
uses `BUILD_ID=dovi-p81-exp-e34d87a1` and separate APK filename
`VRFusion-dovi-p81-exp-e34d87a1.apk`, same Android package/version as before. The launcher sends `CODEC HEVC_HDR10PLUS`
to the selected endpoint and requires bounded acknowledgement
`HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=1`. Missing/legacy acknowledgement stops
HDR10+ startup rather than silently treating ordinary HEVC as HDR10+. An ordinary
codec command clears the request; modern clients must confirm this reset while
legacy ordinary-codec paths remain compatible. This is only the requested
preference for the next peer, not proof of successful decoder opening.

The client explicitly selects an advertised hardware Main10HDR10Plus decoder
for 2160×1080, assembles complete access units (bounded 2 MiB) and queues original
in-band SEI; it does not use out-of-band HDR10+ parameter injection into HEVC.
After loss, only an original IDR with complete VPS/SPS/PPS restarts this path.
A bounded 128-entry input PTS/metadata-count tracker correlates decoded pictures;
`hdr10PlusOutputMatchedInputs`, `hdr10PlusOutputUnmatchedInputs`,
`hdr10PlusOutputWithoutInputMetadata`, `hdr10PlusOutputSamples`,
`hdr10PlusOutputNonempty`, `hdr10PlusOutputChanges` and related size/unknown
counters distinguish correlation, nonempty sampled output and changing metadata.
Sampling occurs once per 30 correlated frames; bytes/fingerprints are not logged.
These counters and successful test fixtures cannot establish tone mapping on the
physical display. A subsequent live Samsung hardware-decoder test confirmed
49-byte `hdr10-plus-info` output metadata changing across correlated source
frames, with 406 matched input PTS, zero unmatched, and one output format log. This establishes source-to-decoder-level delivery in that test, not
physical panel tone mapping. The subsequent native GPU launcher session on Samsung at 120 Hz/50 Mbps measured source cadence 113–120 FPS steady and latest Android SurfaceView submissions up to 236/2 s (~118 FPS). It recorded 936 matched decoder PTS, no unmatched or metadata-less input, no AU losses or skips and changing 49-byte output metadata. Startup timing recorded 602 frames, 115 reprojections and zero dropped, so perfect 120 FPS is not asserted. Other phones still require their own validation.

General Dolby Vision diagnostics (separate from the [experimental P8.1 mode](../dolby_vision/README.md)): `DV_HW_DECODE` reports advertised hardware
`video/dolby-vision` decoder presence, `DV_HW_PROFILES` numeric Android profile:level
pairs, `DV_2160X1080_DECODE` and `DV_2160X1080_PROFILES` size/profile capability,
and `DV_2160X1080_MAX_FPS` an advertised format limit, not measured throughput.
Unknown fields are omitted. These are distinct from `HDR_TYPES=1` (display
capability); the connected Redmi 11 Pro advertised display type 1 but `DV_HW_DECODE=0`. Neither screen capability nor offline bitstream proof establishes physical playback or a working Dolby Vision stream.

References: FFmpeg ST2094-40 parser/serializer
https://ffmpeg.org/doxygen/trunk/hdr__dynamic__metadata_8c_source.html ; field
units https://ffmpeg.org/doxygen/trunk/hdr__dynamic__metadata_8h_source.html ;
NVENC registered T.35 support per picture
https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/nvenc-video-encoder-api-prog-guide/ ;
HDR10+ system overview https://hdr10plus.org/wp-content/uploads/2023/11/HDR10_WhitePaper.pdf .
The standard FFmpeg NVENC CLI `extra_sei` is not a dynamic metadata generator;
this checked helper performs explicit registered payload insertion instead.

The optional CPU-only fixture `python tools/hdr10plus/test_metadata_ffprobe.py` uses software libx265/zscale plus FFprobe/NumPy to validate all AppVersion1 wire distribution labels and values, MaxSCL/average/unknown bright fraction, and exact decoded base-frame hashes. It is not a live HDR test. CI runs it only where these dependencies already exist.
