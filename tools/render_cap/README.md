# Native render-cap watchdog (Windows)

Optional idle watcher for the existing SteamVR recommendation ceiling lease. It validates the launcher PID and exact process creation time, opens a process handle, acknowledges using the existing unique ready marker, then waits on the kernel handle (no process polling). The durable lease journal and compare/restore rules remain with SteamVR_Render_Cap.ps1. Normal release removes the journal and the native watcher exits without starting PowerShell. If the launcher dies with an unresolved journal, the watcher invokes the existing script in recovery-only mode; the script rechecks the exact owner and retries safely for up to 30 seconds.

From a Visual Studio x64 Developer PowerShell, build into a **new staging directory**:
```powershell
./tools/render_cap/build.ps1 -OutputDir "$env:TEMP\vrfusion-watchdog-new"
```
For isolated tests, set VRF_RENDER_WATCHDOG_TEST_EXE to that staged EXE path and run python -B tests/test_render_cap.py. Test fixtures never require a real SteamVR instance. To use the native path in a later authorized release, place the verified EXE at tools/render_cap/vrfusion_render_cap_watchdog.exe beside the compatible project sources (no automatic installation). If the EXE is absent, the old PowerShell watcher is used. If a present native watcher fails startup, the render-cap lease is not activated; a failing helper is not silently replaced. Do not copy the temporary test fixture executable or settings into SteamVR.

The native process intentionally cannot alter SteamVR settings itself, and recovery after an actual power outage still relies on the existing durable journal at next launch.
