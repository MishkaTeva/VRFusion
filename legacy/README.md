# Legacy prototypes

These historical experiments are preserved for reference. They are **not** part of the current VRFusion build or supported installation path.

| Directory | Purpose |
| --- | --- |
| `AndroidApp/` | Early Kotlin Android bridge prototype (`com.vrbridge.app`), not the current tracker app. |
| `PCServer/` | Early .NET 6 server project skeleton. |
| `server_src/` | Standalone Windows/Kinect monitor prototype; not the SteamVR driver. |

Do not run the standalone monitor alongside VRFusion: it competes with the driver for Kinect and the IMU port. The production Android tracker lives in [`app_src/`](../app_src/); the current SteamVR driver lives in [`driver_vrfusion/`](../driver_vrfusion/). Follow the [main README](../README.md) for supported setup and builds.

---

Исторические прототипы сохранены для справки, но не входят в актуальную сборку. Не запускайте старый монитор одновременно с драйвером SteamVR: они используют один Kinect и порт IMU. Для установки и сборки используйте [основной README](../README.md).
