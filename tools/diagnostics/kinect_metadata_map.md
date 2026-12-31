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
