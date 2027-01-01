# Kinect v1 metadata-only SDK/USB mapping (H6 / F7 preparation)

This local Windows diagnostic never initializes a sensor or opens a capture
interface for I/O. It only enumerates SDK connection metadata and status, PnP
camera-function devnodes, SetupAPI interface records and Configuration Manager
parent metadata. It is not a Kinect health, bandwidth, camera/frame, or physical
tracking test. Close SteamVR and any application using the sensor before running.

From the repository root in an x64 Visual Studio developer shell with Kinect SDK
1.8 installed, compile to an explicitly chosen scratch directory (not the
portable application binary directory):

```powershell
cl /nologo /W4 /WX /O2 /utf-8 /EHsc /std:c++17 /I"C:\Program Files\Microsoft SDKs\Kinect\v1.8\inc" /Fo"<scratch>\kinect-metadata.obj" /Fe"<scratch>\kinect-metadata.exe" tools\diagnostics\kinect_metadata_map.cpp /link /LIBPATH:"C:\Program Files\Microsoft SDKs\Kinect\v1.8\lib\amd64"
```

The program takes two bounded observations and requires them to agree exactly.
It never prints any connection ID, instance ID, DEVINST, original USB path or
serial. Matching accepts either an exact direct PnP camera/interface metadata
record (kind 1) or the SDK's exact reverse-verified internal USB hub instance
with exactly one independently verified nearest-hub camera branch (kind 2).
It does not guess by slot/index, model name, VID/PID substring or a shared
upstream hub/controller. Unavailable properties, duplicates, conflicting
branches and changed observations fail closed. SDK_INDEX is the current SDK
ordinal; UI_ALIAS uses the driver's exact connection-ID ordering, not a
persistent physical identity. A positive metadata-ready observation means only
SDK ready, exact camera mapping, complete hub/controller trace, known started
camera devnode and no reported PnP problem. Even a single such sensor is not
proof that it is the previously known working physical sensor. The program
always ends with PHYSICAL_HEALTH=UNKNOWN and must not be used by itself to
authorize camera activation, player masks, skeleton acquisition or FBT.

Pure contract tests in `test_kinect_metadata_match.cpp` verify duplicate,
shared-hub, stale, contradictory role/endpoint, unknown problem status,
direct-camera and exact-hub cases on Windows/Linux. The SDK binary can be
built/run only on a compatible local Windows installation. No device metadata
is kept on disk beyond the fixed redacted output.

## Optional C4 microphone endpoint association (`--audio`)

Run the same diagnostic with `--audio` to enumerate metadata for active WASAPI
capture endpoints (never activate an audio client). The native collector finds
only exact Kinect USB audio-root hardware IDs `02AD`/`02BB`, requires the
unique nearest USB hub and matching camera/audio-root physical container,
then follows the reverse-verified whole opaque MMDevice ID through the exact
PnP parent chain to that root. The optional documented `PKEY_Device_InstanceId`,
if present, must independently resolve to the same root. The endpoint's
`PKEY_Device_ContainerId` is the documented implementing-device container,
not the SWD facade's separate devnode container. No IDs are printed or stored.
Both snapshots must agree, including all active capture endpoints and roots.
For a uniquely linked endpoint, the diagnostic may also display its declared
shared-mode format from `PKEY_AudioEngine_DeviceFormat`: channels, rate,
container/valid bits and PCM/float. This is a bounded parse of the endpoint
property, not PCM data or accepted stream format. Unrelated endpoint formats
are not read; unstable formats invalidate the observation. `TOPOLOGY_ONLY`
reports may include declared format but may never authorize automatic capture.

- `MATCHED`: unique full metadata agreement, **not** audio/capture permission.
- `TOPOLOGY_ONLY`: unique exact physical association from the parent chain,
  but endpoint container differs, is unavailable, or shared across cameras; not an eligible route.
- `AMBIGUOUS`, `UNAVAILABLE`, `UNKNOWN`: no route established. The reason is
  a fixed enum identifying the missing or conflicting evidence.

Do not treat any result as physical sensor health, a microphone recording,
multichannel support, steering/AEC, or a handover receipt. The previous
metadata-only report is unchanged when `--audio` is omitted. No settings,
endpoint defaults, or audio/video streams are changed or opened. The Windows
and headless existing `test_kinect_metadata_match.cpp` exercise both the
original policy and the C4 ambiguity/contradiction gates.

API references: [Declared shared-mode format](https://learn.microsoft.com/en-us/windows/win32/coreaudio/pkey-audioengine-deviceformat),
[Core Audio device properties](https://learn.microsoft.com/en-us/windows/win32/coreaudio/device-properties),
[PnP container IDs](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/devpkey-device-containerid).
