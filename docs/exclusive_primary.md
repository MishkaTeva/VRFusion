# Exclusive primary admission (experimental)

This is the first production seam for selecting a single primary phone. It is an
explicit **stop, retire, then start** workflow, not a seamless HMD hot-swap. It is
available as the **Start exclusive primary** action on the Control Center Optics tab
(with an explicitly selected ADB phone, H.264/HEVC SDR and no requested audio).
It is a one-session choice, never enabled by saved profiles. The ordinary Start
button stays unchanged. Stop and wait for confirmed retirement before selecting
another phone.

From a PowerShell session, with the matching modern phone app and driver installed:

```powershell
.\Start_VR_Session.ps1 -AdbSerial '<selected-device>' -Codec h264 -ExclusivePrimary
```

HEVC SDR is also allowed. The launcher rejects Direct LAN, companion, view-menu,
HDR, audio/microphone and other experimental modes before starting. The phone must
acknowledge exact owned tracking and advertise the decoder-idle barrier. The
driver's loopback-only `BIND_IMU_SESSION_EXCLUSIVE` accepts a fresh nonzero
authentication nonce and a distinct, independently generated public epoch. It
rejects a live previous ordinary/exclusive owner. A retransmission of the exact
exclusive owner only renews that same owner; normal binds cannot replace it while
its lease remains live.

For an orderly Stop, the launcher stops its owned stream, queries the selected
phone's exact token for decoder-idle without renewal, requires `PC_STOP: STOPPED`
and an exact driver unbind acknowledgement. A stale, denied or missing response
fails the retirement check; cleanup still releases the owned resources and
reports failure, rather than automatically starting a successor. After a successful
Stop the operator may explicitly select another phone and start it. Control Center
keeps the previous owned launcher receipt even after the visible live telemetry is
cleared. It confirms retirement only from the exact per-launch terminal stdout
record, complete pipe EOF and successful process exit. The ordinary Stop result,
a clean exit before exclusive binding, a wrong nonce, a partial or duplicate
record, or disappearance of live telemetry is not sufficient. New Start actions
remain disabled while retirement is pending or uncertain. If confirmation is
missing, manually check that the old phone is stopped, then acknowledge that check
in Control Center; the UI labels this as manual, not automatic evidence. The Android HUD
now also reports local tracking/video ownership or a pending/uncertain state.
Only an inactive tracker, no pending start/stop, no video intent and an empty
non-quarantined decoder gate are shown as inactive locally; this is not a
certificate of PC/driver retirement or physical sensor release. This
in-memory safeguard is separate from the driver's actual lease and is not retained
across Control Center restarts. Do not treat a failed retirement as evidence of safe
handover.

This is not cryptographic source authentication for IMU datagrams: the current
KVRI wire format remains bound by selected IPv4 source, and same-IP replay or a
malicious LAN peer is not addressed here. No microphone grant, automatic
reassignment, pose transform or boundary change is made. Host fixtures test the
actual lease command seam, identity reuse, exact acknowledgements and mock
launcher retirement. Real two-phone/SteamVR handover remains unverified.