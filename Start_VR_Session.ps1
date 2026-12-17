# VRFusion 1-Click VR Launcher & Streamer
# Samsung S21 FE + SteamVR + Kinect 360 FBT + 120Hz NVENC Stereo Stream

$ErrorActionPreference = 'Continue'
$vrDir = $PSScriptRoot
if (!$vrDir) { $vrDir = (Get-Location).Path }
Set-Location $vrDir

try {
    if ($Host.UI.RawUI) {
        $buf = $Host.UI.RawUI.BufferSize
        if ($buf.Width -lt 125) {
            $buf.Width = 125
            $Host.UI.RawUI.BufferSize = $buf
        }
        $win = $Host.UI.RawUI.WindowSize
        if ($win.Width -lt 120) {
            $win.Width = 120
            $Host.UI.RawUI.WindowSize = $win
        }
    }
} catch {}

Write-Host '======================================================' -ForegroundColor Cyan
Write-Host '         VRFUSION UNIFIED VR SYSTEM 1-CLICK           ' -ForegroundColor Green
Write-Host '======================================================' -ForegroundColor Cyan
Write-Host ''

$adb = Join-Path $vrDir 'platform-tools\adb.exe'
$ffmpeg = Join-Path $vrDir 'ffmpeg.exe'
# Stop any orphaned ffmpeg processes from previous sessions
Stop-Process -Name ffmpeg -Force -ErrorAction SilentlyContinue

# Disconnect any stray TV device (192.168.31.124) from ADB
& $adb disconnect 192.168.31.124:5555 2>$null | Out-Null

$defaultPhoneIp = '192.168.31.6'
$phoneWifiIp = $defaultPhoneIp

# Check currently attached ADB devices
$devs = @(& $adb devices | Where-Object { $_ -match "\bdevice\b" -and $_ -notmatch "List of" -and $_ -notmatch "192\.168\.31\.124" })

# Check if there is a physical USB device (serial has no colon or dot)
$usbDev = $devs | Where-Object { $_ -notmatch ":" } | ForEach-Object { ($_ -split '\s+')[0] } | Select-Object -First 1

if ($usbDev) {
    $serial = $usbDev
    $isUsbMode = $true
    Write-Host "[+] USB podklyuchenie obnaruzheno: $serial" -ForegroundColor Green

    # Forward ports for USB low latency & 0 packet loss
    Write-Host '[1/5] Probros USB portov (6004, 9550, 9552)...' -ForegroundColor Yellow
    & $adb -s $serial forward tcp:6004 tcp:6004
    & $adb -s $serial forward tcp:9550 tcp:9550
    & $adb -s $serial forward tcp:9552 tcp:9552

    # Query real phone Wi-Fi IP dynamically from device
    try {
        $ipOut = & $adb -s $serial shell "ip -4 addr show wlan0"
        if ($ipOut -match 'inet\s+([0-9]+\.[0-9]+\.[0-9]+\.[0-9]+)') {
            $phoneWifiIp = $matches[1]
        }
    } catch {}
    Write-Host "Wi-Fi IP telefona: $phoneWifiIp" -ForegroundColor Cyan

    # Wake up, unlock and launch app on phone
    Write-Host '[2/5] Zapusk prilozheniya VRFusion na telefone (USB)...' -ForegroundColor Yellow
    & $adb -s $serial shell 'input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard; am start -n com.vrfusion.tracker/.MainActivity; am start-foreground-service -a com.vrfusion.tracker.START -n com.vrfusion.tracker/.VRFusionService --es extra_ip 192.168.31.2'

    $target = 'tcp://127.0.0.1:6004'
    Write-Host "[OK] Rezhim svyazi: USB (127.0.0.1:6004) - 0 poter, 120 FPS!" -ForegroundColor Green
} else {
    $isUsbMode = $false
    Write-Host "[!] USB kabel ne obnaruzhen. Rabotaem v besprovodnom rezhime WI-FI!" -ForegroundColor Yellow

    # Attempt to connect Wireless ADB to phone
    Write-Host "Podklyuchenie Wireless ADB k ${phoneWifiIp}:5555..." -ForegroundColor Cyan
    & $adb connect "${phoneWifiIp}:5555" 2>$null | Out-Null
    Start-Sleep -Milliseconds 400

    $wifiDev = @(& $adb devices | Where-Object { $_ -match [regex]::Escape("${phoneWifiIp}:5555") -and $_ -match "\bdevice\b" })

    # If port 5555 failed (e.g. after phone reboot), discover dynamic Wireless Debugging port via mDNS
    if ($wifiDev.Count -eq 0) {
        $mdnsOut = @(& $adb mdns services 2>$null)
        $mdnsMatch = $mdnsOut | Where-Object { $_ -match '_adb-tls-connect\._tcp' -and $_ -notmatch '192\.168\.31\.124' } | Select-Object -First 1
        if ($mdnsMatch -and $mdnsMatch -match '([0-9]+\.[0-9]+\.[0-9]+\.[0-9]+):([0-9]+)') {
            $phoneWifiIp = $matches[1]
            $tlsEndpoint = "$($matches[1]):$($matches[2])"
            Write-Host "[i] Nayden Wireless Debugging po mDNS ($tlsEndpoint), vklyuchaem tcpip 5555..." -ForegroundColor Cyan
            & $adb connect $tlsEndpoint 2>$null | Out-Null
            Start-Sleep -Milliseconds 500
            $tlsDev = @(& $adb devices | Where-Object { $_ -match [regex]::Escape($tlsEndpoint) -and $_ -match "\bdevice\b" })
            if ($tlsDev.Count -gt 0) {
                & $adb -s $tlsEndpoint tcpip 5555 2>$null | Out-Null
                Start-Sleep -Milliseconds 1500
                & $adb disconnect $tlsEndpoint 2>$null | Out-Null
                & $adb connect "${phoneWifiIp}:5555" 2>$null | Out-Null
                Start-Sleep -Milliseconds 400
                $wifiDev = @(& $adb devices | Where-Object { $_ -match [regex]::Escape("${phoneWifiIp}:5555") -and $_ -match "\bdevice\b" })
                if ($wifiDev.Count -eq 0) {
                    # Fallback: reconnect directly to TLS endpoint if 5555 did not come up
                    & $adb connect $tlsEndpoint 2>$null | Out-Null
                    Start-Sleep -Milliseconds 300
                    $wifiDev = @(& $adb devices | Where-Object { $_ -match [regex]::Escape($tlsEndpoint) -and $_ -match "\bdevice\b" })
                    if ($wifiDev.Count -gt 0) { $serial = $tlsEndpoint }
                }
            }
        }
    }

    if ($wifiDev.Count -gt 0) {
        if (-not $serial) { $serial = "${phoneWifiIp}:5555" }
        Write-Host "[+] Wireless ADB uspeshno podklyuchen: $serial" -ForegroundColor Green

        # Forward command port 9552
        & $adb -s $serial forward tcp:9552 tcp:9552 2>$null

        # Wake up, dismiss lockscreen and launch VRFusion app over Wi-Fi
        Write-Host '[2/5] Zapusk prilozheniya VRFusion na telefone (Wi-Fi ADB)...' -ForegroundColor Yellow
        & $adb -s $serial shell 'input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard; am start -n com.vrfusion.tracker/.MainActivity; am start-foreground-service -a com.vrfusion.tracker.START -n com.vrfusion.tracker/.VRFusionService --es extra_ip 192.168.31.2'
    } else {
        Write-Host "[i] Wireless ADB ne otvetil. Ozhidanie pryamogo Wi-Fi soedineniya..." -ForegroundColor DarkYellow
    }

    $target = "tcp://${phoneWifiIp}:6004"
    Write-Host "[OK] Rezhim svyazi: WI-FI DIRECT ($target) - 120 FPS NVENC Stereo!" -ForegroundColor Green
}

# 3. Stop standalone server to ensure driver_vrfusion.dll has exclusive Kinect 360 & Port 9550 access
Write-Host '[3/5] Podgotovka drayvera VRFusion (Kinect 360 FBT + 120Hz IMU)...' -ForegroundColor Yellow
Stop-Process -Name 'VRFusion_Server' -Force -ErrorAction SilentlyContinue

# 4. Start SteamVR
$steamChap = 'C:\Program Files (x86)\Steam\config\chaperone_info.vrchap'
$repoChap  = Join-Path $PSScriptRoot 'chaperone_info.vrchap'
if ((Test-Path $repoChap) -and !(Test-Path $steamChap)) {
    Copy-Item $repoChap $steamChap -Force -ErrorAction SilentlyContinue
}
Write-Host '[4/5] Zapusk SteamVR...' -ForegroundColor Yellow
$vrProc = Get-Process -Name 'vrcompositor' -ErrorAction SilentlyContinue
if (!$vrProc) {
    Start-Process -FilePath 'C:\Program Files (x86)\Steam\steam.exe' -ArgumentList '-applaunch 250820'
    Write-Host 'Ozhidanie inicializacii SteamVR (6 sek)...' -ForegroundColor Gray
    Start-Sleep -Seconds 6
}

# Launch Rust VR Safety & Proximity Radar Overlay (vrfusion_overlay.exe)
$overlayExe = Join-Path $PSScriptRoot 'vrfusion_overlay\target\release\vrfusion_overlay.exe'
if ((Test-Path $overlayExe) -and !(Get-Process -Name 'vrfusion_overlay' -ErrorAction SilentlyContinue)) {
    Write-Host '[+] Zapusk Rust VR Overlay (radar prepyatstviy i pol v VR)...' -ForegroundColor Cyan
    Start-Process -FilePath $overlayExe -WorkingDirectory $PSScriptRoot -WindowStyle Hidden
}

# Auto-launch VRFusion Control Center UI (Native Rust GPU UI preferred, fallback to Python)
$uiExe = Join-Path $PSScriptRoot 'vrfusion_ui\target\release\vrfusion_ui.exe'
if (Test-Path $uiExe) {
    if (!(Get-Process -Name 'vrfusion_ui' -ErrorAction SilentlyContinue)) {
        Write-Host '[+] Zapusk novogo Rust UI menyu (vrfusion_ui.exe)...' -ForegroundColor Cyan
        Start-Process -FilePath $uiExe -WorkingDirectory $PSScriptRoot
    }
} else {
    $uiVisible = Get-Process -Name 'python','pythonw' -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -match 'VRFusion' }
    if (!$uiVisible) {
        $ccPy = Join-Path $PSScriptRoot 'VRFusion_Control_Center.py'
        if (Test-Path $ccPy) {
            Write-Host '[+] Zapusk UI menyu upravleniya (VRFusion Control Center)...' -ForegroundColor Cyan
            $pyw = Get-Command pythonw -ErrorAction SilentlyContinue
            if ($pyw) {
                Start-Process -FilePath $pyw.Source -ArgumentList "`"$ccPy`"" -WorkingDirectory $PSScriptRoot
            } else {
                Start-Process -FilePath 'python' -ArgumentList "`"$ccPy`"" -WorkingDirectory $PSScriptRoot -WindowStyle Minimized
            }
        }
    }
}

# 5. Connect to SteamVR Stereo Named Pipe (\\.\pipe\vrfusion_stream)
Write-Host '[5/5] Podklyuchenie k pryamomu stereo-kanalu SteamVR (Named Pipe)...' -ForegroundColor Yellow
$pipePath = '\\.\pipe\vrfusion_stream'

# Wait for phone video receiver port 6004 to be ready (prevents ffmpeg connection drops)
$checkHost = if ($target -match '//([^:]+):') { $matches[1] } else { '127.0.0.1' }
Write-Host "Proverka gotovnosti videopriyomnika ($checkHost : 6004)..." -ForegroundColor Gray
$portReady = $false
for ($i = 0; $i -lt 16; $i++) {
    try {
        $sock = New-Object System.Net.Sockets.TcpClient
        $iar = $sock.BeginConnect($checkHost, 6004, $null, $null)
        if ($iar.AsyncWaitHandle.WaitOne(400, $false) -and $sock.Connected) {
            $sock.EndConnect($iar)
            $sock.Close()
            $portReady = $true
            break
        }
        $sock.Close()
    } catch {}
    Start-Sleep -Milliseconds 400
}

if ($portReady) {
    Write-Host "[OK] Videopriyomnik telefona gotov k priyomu 120 FPS potoka!" -ForegroundColor Green
} else {
    Write-Host "[!] Port 6004 eshche ne otvechaet, popytka pryamogo podklyucheniya..." -ForegroundColor DarkYellow
}

Write-Host ''
Write-Host '======================================================' -ForegroundColor Green
Write-Host ' Translyaciya 120 FPS NVENC Stereo na telefon aktivna!' -ForegroundColor Cyan
Write-Host ' Na telefone vyvoditsya stereo 3D: 2340x1080 (oba glaza).' -ForegroundColor Cyan
Write-Host ' Pervyy zapusk: dlya centrirovaniya nazhmi gromkost +/-' -ForegroundColor Yellow
Write-Host ' Dlya skrytiya interfeysa na telefone kosnis ekrana.' -ForegroundColor Yellow
Write-Host '======================================================' -ForegroundColor Green
Write-Host ''

$streamCodec = "h264"
$streamBitrate = 20
$streamFps = 120
$cfgPath = Join-Path $PSScriptRoot "vrfusion_stream_cfg.json"
if (Test-Path $cfgPath) {
    try {
        $cfg = Get-Content $cfgPath -Raw | ConvertFrom-Json
        if ($cfg.codec -eq "hevc") { $streamCodec = "hevc" }
        if ($null -ne $cfg.bitrate_mbps -and ($cfg.bitrate_mbps -eq 0 -or ($cfg.bitrate_mbps -ge 5 -and $cfg.bitrate_mbps -le 150))) { $streamBitrate = [int]$cfg.bitrate_mbps }
        if ($cfg.fps -in @(60, 90, 120)) { $streamFps = [int]$cfg.fps }
    } catch {}
}
$nvencCodec = if ($streamCodec -eq "hevc") { "hevc_nvenc" } else { "h264_nvenc" }
$nvencFmt = if ($streamCodec -eq "hevc") { "hevc" } else { "h264" }

$rateArgs = if ($streamBitrate -eq 0) {
    @('-rc', 'constqp', '-qp', '18')
} else {
    $maxBitrate = [int]([math]::Round($streamBitrate * 1.5))
    @('-b:v', "${streamBitrate}M", '-maxrate', "${maxBitrate}M", '-bufsize', '2M')
}

$nvencArgs = @(
    '-c:v', $nvencCodec,
    '-preset', 'p1',
    '-tune', 'ull',
    '-zerolatency', '1',
    '-r', "$streamFps"
) + $rateArgs + @(
    '-g', '30',
    '-forced-idr', '1',
    '-bsf:v', 'dump_extra=freq=keyframe',
    '-f', $nvencFmt,
    $target
)

try {
    while ($true) {
        Write-Host 'Zapusk pryamoy stereo-translyacii glaz SteamVR (120 FPS NVENC)...' -ForegroundColor Green
        $ffArgs = @(
            '-hide_banner',
            '-nostats',
            '-progress', 'pipe:1',
            '-f', 'rawvideo',
            '-pixel_format', 'rgba',
            '-video_size', '1920x1080',
            '-framerate', "$streamFps",
            '-i', $pipePath,
            '-pix_fmt', 'yuv420p',
            '-sws_flags', 'fast_bilinear'
        ) + $nvencArgs

        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $ffmpeg
        $psi.Arguments = ($ffArgs -join ' ')
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.CreateNoWindow = $true

        $errQueue = [System.Collections.Concurrent.ConcurrentQueue[string]]::new()
        $proc = New-Object System.Diagnostics.Process
        $proc.StartInfo = $psi
        $errSub = Register-ObjectEvent -InputObject $proc -EventName ErrorDataReceived -Action {
            if ($EventArgs.Data) { $Event.MessageData.Enqueue($EventArgs.Data) }
        } -MessageData $errQueue
        [void]$proc.Start()
        $proc.BeginErrorReadLine()
        $reader = $proc.StandardOutput

        $curFrame = "0"
        $curFps = "0"
        $curSpeed = "0"
        $curTime = "00:00:00"

        while (!$proc.HasExited) {
            $line = $reader.ReadLine()
            if ($null -eq $line) { break }
            if ($line -match '^frame=(\d+)') { $curFrame = $matches[1] }
            elseif ($line -match '^fps=([\d\.]+)') { $curFps = $matches[1] }
            elseif ($line -match '^out_time=(\d+:\d+:\d+)') { $curTime = $matches[1] }
            elseif ($line -match '^speed=([\d\.]+x)') { $curSpeed = $matches[1] }
            elseif ($line -eq 'progress=continue') {
                [Console]::Write("`r[VR 120 FPS] Kadr: $curFrame | FPS: $curFps | Vremya: $curTime | Skorost: $curSpeed     ")
            }
        }
        $proc.WaitForExit()
        Unregister-Event -SourceIdentifier $errSub.Name -ErrorAction SilentlyContinue
        Remove-Job -Job $errSub -Force -ErrorAction SilentlyContinue
        [Console]::WriteLine("")

        if ($proc.ExitCode -ne 0) {
            $errLines = @()
            $msg = $null
            while ($errQueue.TryDequeue([ref]$msg)) {
                if ($msg -match "(error|failed|refused|cannot|unable)") { $errLines += $msg }
            }
            if ($errLines.Count -gt 0) {
                Write-Host "[FFmpeg Error] $($errLines[-1])" -ForegroundColor Red
            }
        }

        Write-Host 'Translyaciya perervana. Perezapusk cherez 1 sek...' -ForegroundColor DarkYellow
        Start-Sleep -Seconds 1
    }
} finally {
    Write-Host 'Ostanovka translyacii i FFmpeg...' -ForegroundColor Yellow
    Stop-Process -Name ffmpeg -Force -ErrorAction SilentlyContinue
}
