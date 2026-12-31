# A1 / R5: compositor render-timing evidence

The Windows Control Center Dashboard has a read-only **Rendered pose source
evidence** button while an owned session is active, focused and not closing.
This is a diagnostic, not timewarp, an actual display- or render-pose receipt,
or a measurement of motion-to-photon latency.

The vendored OpenVR driver SDK declares
`IVRServerDriverHost::GetFrameTimings(Compositor_FrameTiming*, uint32_t)`,
which reports timing records and `m_HmdPose` (described by Valve as the pose
used by the app to render that frame). The virtual display `PresentInfo_t`
contains a 64-bit frame ID and a vsync time, but **not** a render pose.
The API does not establish that the 64-bit virtual-display frame ID equals
the 32-bit compositor frame index, or that the app's input pose belongs to
the final composited image, especially when reprojection occurs. Even an
exact ID and near-time coincidence are not proof of those relationships.
The phone panel's physical scanout still requires independent measurement.

The explicit loopback-only `GET_RENDER_TIMING_EVIDENCE` query schedules at
most one rate-limited read on the provider's existing RunFrame thread; it
does not call the runtime from the critical Present callback. The bounded
present ring accepts only full metadata from the current phone epoch and
capture cadence generation (up to 32 entries, age <250 ms). The runtime
read requests at most eight oldest-to-newest timing rows. Invalid timestamps,
improper/non-finite/untracked HMD matrices, duplicate matches, stale scope
and excessive query duration cannot provide matching evidence. A failed
query returns unknown; normal capture continues. No raw matrix, position,
frame ID or timestamp leaves the process. The UI expires results and
cancels retries when focus/owned-session scope changes.

`RENDER_TIMING_V1` fields are nine bounded decimal integers:
present count, timing count, valid pose count, uniquely coincident ID count,
uniquely coincident time count (within 1 ms), both for the same pair,
records with nonzero flags, records with multiple presents, and report age
in microseconds. Counts are observational; "flags" does not classify the
specific reprojection reason. Time comparisons are unverified clock-domain
coincidences, not calibrated timing. No settings, physical floor, chaperone,
headset pose, game input, encoder route or GPU rendering changes occur.

The related E2 seated-accessibility preview remains hypothetical: shifting
the driver's global headset pose could also move the perceived safety
boundary. A live virtual game camera offset needs an independently supported
app/camera coordinate path and a proven physical-space boundary. An app
that cannot provide that separation must remain unchanged.

Tests exercise the pure bounded ring, matrix validation, duplicate handling,
request lifetime and actual isolated loopback Rust parser; the Windows driver
is compile-checked against the vendored SDK. No live SteamVR/headset,
display scanout or optical comfort claim is made.
