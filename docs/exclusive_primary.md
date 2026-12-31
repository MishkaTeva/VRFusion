# Exclusive primary admission (experimental)

This is the first production seam for selecting a single primary phone. It is an
explicit **stop, retire, then start** workflow, not a seamless HMD hot-swap. It is
currently exposed as a launcher argument, not enabled by saved profiles.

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
Stop the operator may explicitly select another phone and start it. Do not treat
a failed retirement as evidence of safe handover: check the previous decoder and
phone are stopped before retrying.

This is not cryptographic source authentication for IMU datagrams: the current
KVRI wire format remains bound by selected IPv4 source, and same-IP replay or a
malicious LAN peer is not addressed here. No microphone grant, automatic
reassignment, pose transform or boundary change is made. Host fixtures test the
actual lease command seam, identity reuse, exact acknowledgements and mock
launcher retirement. Real two-phone/SteamVR handover remains unverified.