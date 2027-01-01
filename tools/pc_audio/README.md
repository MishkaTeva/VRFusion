# VRFusion selected-phone audio (Windows)

This is the user-mode audio transport, not a Windows virtual sound-card driver.
It does not install endpoints, change system defaults, volumes, mute state, or
routing. Voicemeeter is excluded from selection. A real VRFusion Windows
render/capture endpoint pair requires a separately implemented, signed and
explicitly installed virtual audio driver. Receiving PCM alone does **not**
make a microphone visible to SteamVR or Windows applications.

## Explicit session directions

- `-AudioPlaybackEndpoint <exact MMDevice render ID>` opens shared-mode
  WASAPI loopback only on the chosen active render endpoint. It includes the
  audio played on that endpoint (not just one application).
- `-AudioMic` arms selected phone microphone PCM receive. With no destination,
  frames are validated and counted, then discarded; nothing is recorded and
  no Windows capture endpoint is created.
- Optional `-AudioMicRenderEndpoint <exact render ID>` renders received PCM to
  the explicitly chosen independent output. If an independent virtual cable
  already exists, its associated capture endpoint can be selected in Windows
  applications by the user. An ordinary speaker destination remains a speaker,
  not a microphone. The same source/destination ID is rejected to avoid
  direct feedback; the user must avoid feedback in external routing.

Neither direction is enabled by default; the launcher accepts only explicit
Start-session arguments, not legacy saved microphone flags. UI may save the
user's explicit per-phone preference, but must never background-start audio.
The selected modern Android app must confirm duplex readiness and the
authenticated tracking lease. USB adds an owned TCP6005 forward only for
requested audio; wireless ADB uses the selected phone IP directly. Pure
legacy/manual Wi-Fi without a selected ADB tracking token cannot arm audio.

## Wire/lifetime

TCP6005 duplex, selected phone only. The tracking lease token goes through
a private one-shot local pipe, not command line or logs. Both PIDs are checked; raw ASCII is independent of the console code page (including WinPS 5.1 UTF-8 BOM). Legacy direct CLI stdin remains supported. Handshake is VRA1 plus the token and
exact acknowledgement. Frames use a 12-byte VRA1 header, PCM16LE 48 kHz,
stereo PC playback and 1/2-channel phone microphone; up to 480 sample frames.
Desired direction bits are refreshed every 800 ms; actual status is reported
by the phone. PCM sequences are checked in both directions. Audio uses bounded
queues (2880 frames / 60 ms maximum at the PC), an 80 ms local queue-age
limit before serialization or WASAPI render copy, nonblocking socket operations,
500 ms per-packet completion deadline, and 2.5 s phone status timeout. Expired
queue entries consume no outbound sequence number; partially consumed render
entries discard only their unread remainder. The frame ledger distinguishes age
expiry from overflow/clear. A serialized TCP packet is still completed or the
connection fails; already submitted native audio cannot be recalled. The age
limit is local receipt-to-consumption, not measured network or acoustic latency. A stop file,
exact parent PID/creation time and an owner heartbeat event stop the helper;
the 12-second heartbeat timeout also stops audio if the parent is suspended.
No automatic reconnect or restart is attempted after a failed audio lease.
The selected LAN TCP transport is not encrypted; use it only on a trusted
local network or the selected USB forwarding route.

## Optional render-clock observations

The tracking launcher accepts `-AudioRenderClockEvidence` only together with
an explicitly requested `-AudioMic` and `-AudioMicRenderEndpoint`, without
PC playback or capture-clock evidence. It never requests either audio direction
on its own. The helper uses the matching `--render-clock-evidence` flag and
samples `IAudioClock` from that existing WASAPI render client at most once per
250 ms while phone microphone status is active. Every five seconds it emits
`VRAUDIO_RENDER_CLOCK_V1 samples pairs unusable no_delta exact` to the local
launcher console; there is no Control Center display, persistent setting,
raw audio, position, clock frequency, or QPC export. An inactive microphone
status resets the aggregate; an unavailable clock is counted as unusable rather
than interrupting rendering. Counts are observations, not drift, latency,
microphone quality, or evidence that physical sound reached the endpoint.
No resampler or automatic clock correction is enabled by this diagnostic.

## Build and tests

From an x64 Visual Studio Developer PowerShell (no installation performed):

```powershell
.\tools\pc_audio\build.ps1 -OutputDir "$env:TEMP\vrfusion-audio-stage"
python .\tools\pc_audio\test_synthetic_tcp.py --exe "$env:TEMP\vrfusion-audio-stage\vrfusion_audio_bridge.exe"
```

The build stages a native executable plus pure protocol tests without
deploying it. Only a verified executable is expected at
`tools/pc_audio/vrfusion_audio_bridge.exe`.
`--list-endpoints` enumerates active eligible MMDevice render IDs and friendly
names only; it does not initialize an audio stream. Synthetic transport tests
use loopback TCP and deterministic PCM bytes, never host playback, audio
capture, real phone microphones, SteamVR, or recording. Actual selected
WASAPI/device routing and Android AudioTrack/AudioRecord need a separately
explicitly authorized on-device test.
