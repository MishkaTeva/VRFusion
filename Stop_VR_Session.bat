@echo off
echo Ostanovka vseh processov VRFusion, FFmpeg i SteamVR...
powershell -NoProfile -Command "try { $s = New-Object System.Net.Sockets.UdpClient; $b = [Text.Encoding]::ASCII.GetBytes('SHUTDOWN_KINECT'); $s.Send($b, $b.Length, '127.0.0.1', 9555) | Out-Null; $s.Close() } catch {}" 2>nul
taskkill /IM vrmonitor.exe 2>nul
ping 127.0.0.1 -n 2 >nul
taskkill /F /IM ffmpeg.exe 2>nul
taskkill /F /IM vrfusion_overlay.exe 2>nul
taskkill /F /IM vrcompositor.exe 2>nul
taskkill /F /IM vrmonitor.exe 2>nul
taskkill /F /IM vrserver.exe 2>nul
taskkill /F /IM VRFusion_Server.exe 2>nul
rundll32.exe "C:\Program Files (x86)\Steam\steamapps\common\SteamVR\drivers\vrfusion\bin\win64\driver_vrfusion.dll",ShutdownKinectIR
echo [OK] Vse processy translyacii, VR i IR-podsvetka Kinect uspeshno ostanovleny!
ping 127.0.0.1 -n 2 >nul
