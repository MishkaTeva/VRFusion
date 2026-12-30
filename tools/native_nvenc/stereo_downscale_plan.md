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
