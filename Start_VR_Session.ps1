param(
    [switch]$Stop,
    [switch]$ResolveUi,
    [switch]$OpenUi,
    [string]$PhoneAddress = $env:VRFUSION_PHONE_IP,
    [string]$PcAddress = $env:VRFUSION_PC_IP,
    [string]$AdbSerial = $env:VRFUSION_ADB_SERIAL,
    [ValidateSet('h264', 'hevc')][string]$Codec,
    [ValidateScript({ $_ -ge 1 -and $_ -le 240 })][double]$OutputFps,
    [ValidateScript({ $_ -eq 0 -or ($_ -ge 5 -and $_ -le 150) })][int]$BitrateMbps,
    [ValidateRange(1, 240)][int]$SourceFps,
    [switch]$ExperimentalFrameMarker
)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot

function Find-ReleaseExe([string]$Name) {
    # Prefer the source checkout build. A standalone release has only the root exe.
    return @((Join-Path $root "$Name/target/release/$Name.exe"), (Join-Path $root "$Name.exe")) |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
}

function Find-ControlCenter {
    $exe = Find-ReleaseExe 'vrfusion_ui'
    if ($exe) { return $exe }
    $py = Join-Path $root 'VRFusion_Control_Center.py'
    if (Test-Path -LiteralPath $py -PathType Leaf) { return $py }
}

function Open-ControlCenter([string]$Path) {
    if ([IO.Path]::GetExtension($Path) -eq '.exe') {
        Start-Process -FilePath $Path -WorkingDirectory $root
    } else {
        $python = Get-Command pythonw -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if (!$python) {
            $python = Get-Command python -CommandType Application -ErrorAction Stop | Select-Object -First 1
        }
        Start-Process -FilePath $python.Source -ArgumentList ('"{0}"' -f $Path) -WorkingDirectory $root
    }
}

# UI-only modes never acquire the session lock, start SteamVR, or touch ADB.
if ($ResolveUi -or $OpenUi) {
    if ($Stop -or ($ResolveUi -and $OpenUi)) {
        Write-Error 'Choose exactly one of -ResolveUi, -OpenUi or -Stop.' -ErrorAction Continue
        exit 1
    }
    try {
        $uiPath = Find-ControlCenter
        if (!$uiPath) { throw 'Control Center executable and Python source were not found.' }
        if ($ResolveUi) { Write-Output $uiPath }
        else { Open-ControlCenter $uiPath }
        exit 0
    } catch { Write-Error $_ -ErrorAction Continue; exit 1 }
}

$isWindowsHost = [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT
$keyPath = [IO.Path]::GetFullPath($root)
if ($isWindowsHost) { $keyPath = $keyPath.ToUpperInvariant() }
$hash = [Security.Cryptography.SHA256]::Create()
try { $key = [BitConverter]::ToString($hash.ComputeHash([Text.Encoding]::UTF8.GetBytes($keyPath))).Replace('-', '') }
finally { $hash.Dispose() }
function Get-LegacySessionState {
    return [IO.Path]::Combine([IO.Path]::GetTempPath(), "vrfusion-$key.session")
}
$eventPrefix = "Local\VRFusion-Session-$key"
$stopEvent = $null
$stoppedEvent = $null
$failedEvent = $null
$gate = [Threading.Mutex]::new($false, "VRFusion-Gate-$key")
$owner = [Threading.Mutex]::new($false, "VRFusion-Owner-$key")

function Enter-Lock($Mutex, [int]$Timeout) {
    try { return $Mutex.WaitOne($Timeout) }
    catch [Threading.AbandonedMutexException] { return $true }
}

function Open-SessionEvent([string]$Suffix) {
    $event = $null
    if ([Threading.EventWaitHandle]::TryOpenExisting("$eventPrefix-$Suffix", [ref]$event)) { return $event }
    return $null
}

function New-SessionEvent([string]$Suffix) {
    $event = [Threading.EventWaitHandle]::new($false, [Threading.EventResetMode]::ManualReset, "$eventPrefix-$Suffix")
    [void]$event.Reset()
    return $event
}

function Close-SessionEvents {
    foreach ($event in @($stopEvent, $stoppedEvent, $failedEvent)) {
        if ($null -ne $event) { $event.Dispose() }
    }
}

function Request-FileStop {
    # The caller holds the startup gate. The file protocol is only used for
    # non-Windows tests and already-live pre-upgrade launchers in the same TEMP.
    $state = Get-LegacySessionState
    $token = [IO.File]::ReadAllText($state)
    if ($token -notmatch '^[a-f0-9]{32}$') { throw 'Invalid VRFusion session state.' }
    $path = "$state.$token.stop"
    [IO.File]::WriteAllText($path, '')
    return $path
}

function Wait-FileStop([string]$Path) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ([IO.File]::Exists($Path) -and $timer.Elapsed.TotalSeconds -lt 15) {
        Start-Sleep -Milliseconds 100
    }
    return ![IO.File]::Exists($Path)
}

function Write-StopResult([string]$Status, [string]$Detail) {
    Write-Output "VRFUSION_STOP status=$Status"
    if ($Detail) { [Console]::Error.WriteLine($Detail) }
}

if ($Stop) {
    $gateHeld = $false
    try {
        $gateHeld = Enter-Lock $gate 5000
        if (!$gateHeld) {
            Write-StopResult 'timeout' 'Timed out waiting for the VRFusion session startup or another Stop request.'
            exit 2
        }
        if (Enter-Lock $owner 0) {
            $owner.ReleaseMutex()
            Write-StopResult 'idle'
            exit 0
        }
        if ($isWindowsHost) {
            # Include cleanup acknowledgement and protect this generation from
            # a new Start until all Stop-side event handles are closed.
            $stopEvent = Open-SessionEvent 'Stop'
            $stoppedEvent = Open-SessionEvent 'Stopped'
            $failedEvent = Open-SessionEvent 'Failed'
            if ($stopEvent -and $stoppedEvent -and $failedEvent) {
                [void]$stopEvent.Set()
                $wait = [Threading.WaitHandle]::WaitAny([Threading.WaitHandle[]]@($stoppedEvent, $failedEvent), 15000)
                if ($wait -eq 0 -and (Enter-Lock $owner 2000)) {
                    $owner.ReleaseMutex()
                    Write-StopResult 'stopped'
                    exit 0
                }
                if ($wait -eq 1) { throw 'The VRFusion launcher could not finish cleanup. See the launcher output.' }
            } elseif (Enter-Lock $owner 250) {
                $owner.ReleaseMutex()
                Write-StopResult 'idle'
                exit 0
            } elseif (![IO.File]::Exists((Get-LegacySessionState))) {
                throw 'The active VRFusion launcher does not expose a compatible Stop channel. Stop the previous version from the console that launched it.'
            } else {
                $legacyRequest = Request-FileStop
            }
        } else {
            $legacyRequest = Request-FileStop
        }
        if ($legacyRequest) {
            $gate.ReleaseMutex()
            $gateHeld = $false
            if (Wait-FileStop $legacyRequest) {
                Write-StopResult 'stopped'
                exit 0
            }
        }
        Write-StopResult 'timeout' 'Stop requested, but the launcher has not confirmed cleanup.'
        exit 2
    } catch { Write-StopResult 'failed' $_.Exception.Message; exit 1 }
    finally {
        Close-SessionEvents
        if ($gateHeld) { $gate.ReleaseMutex() }
        $owner.Dispose()
        $gate.Dispose()
    }
}

function Test-Cancelled {
    if ($isWindowsHost) { return ($stopEvent -and $stopEvent.WaitOne(0)) }
    return ($request -and [IO.File]::Exists($request))
}

function Wait-Session([int]$Milliseconds) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!(Test-Cancelled) -and $timer.ElapsedMilliseconds -lt $Milliseconds) {
        Start-Sleep -Milliseconds 50
    }
}

function Confirm-IPv4([string]$Address) {
    $parsed = $null
    if ($Address -notmatch '^\d{1,3}(\.\d{1,3}){3}$' -or
        ![Net.IPAddress]::TryParse($Address, [ref]$parsed) -or
        [Net.IPAddress]::IsLoopback($parsed) -or $parsed.Equals([Net.IPAddress]::Any)) {
        throw "Expected a non-loopback IPv4 address, got '$Address'."
    }
    return $parsed.ToString()
}

function Invoke-SessionAdb([string]$Executable, [string[]]$Arguments, [int]$TimeoutMs = 5000,
                          [switch]$FinishOnStop, [switch]$ExitCodeOnly) {
    if (!$FinishOnStop -and (Test-Cancelled)) {
        return [pscustomobject]@{ Code = 124; Lines = @(); Cancelled = $true }
    }
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $Executable
    # Windows PowerShell 5.1 lacks ArgumentList. Quote each native argument,
    # including the single remote shell command, without invoking a PC shell.
    $psi.Arguments = ($Arguments | ForEach-Object {
        '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
    }) -join ' '
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $client = [Diagnostics.Process]::Start($psi)
    try {
        $stdout = $client.StandardOutput.ReadToEndAsync()
        $stderr = $client.StandardError.ReadToEndAsync()
        while ($true) {
            if ($client.HasExited -and ($ExitCodeOnly -or ($stdout.IsCompleted -and $stderr.IsCompleted))) {
                # Once the ADB client exits, forward ownership comes from its
                # exit code; a daemon holding a pipe cannot hide that ACK.
                $lines = if (!$ExitCodeOnly) { @($stdout.GetAwaiter().GetResult() -split '\r?\n') }
                return [pscustomobject]@{ Code = $client.ExitCode; Lines = $lines; Cancelled = $false }
            }
            $cancelled = !$FinishOnStop -and (Test-Cancelled)
            if ($cancelled -or $timer.ElapsedMilliseconds -ge $TimeoutMs) {
                if (!$client.HasExited) {
                    try { $client.Kill() }
                    catch { if (!$client.HasExited) { throw } }
                    if (!$client.WaitForExit(500)) { throw 'The VRFusion ADB client did not exit after cancellation.' }
                }
                if (!$cancelled) { Write-Warning "ADB command timed out after $($TimeoutMs) ms." }
                return [pscustomobject]@{ Code = 124; Lines = @(); Cancelled = $cancelled }
            }
            Start-Sleep -Milliseconds 40
        }
    } finally {
        $client.StandardOutput.Dispose()
        $client.StandardError.Dispose()
        $client.Dispose()
    }
}

function Get-AdbDevices([string]$Adb) {
    $reply = Invoke-SessionAdb $Adb @('devices')
    # A slow ADB startup can exceed the first deadline. Re-read once without
    # pairing, reconnecting, or accepting a different configured device.
    if ($reply.Code -eq 124 -and !$reply.Cancelled -and !(Test-Cancelled)) {
        $reply = Invoke-SessionAdb $Adb @('devices')
    }
    if ($reply.Code -eq 0) {
        $reply.Lines | ForEach-Object {
            if ($_ -match '^(\S+)\s+device(?:\s|$)') { $matches[1] }
        }
    }
}

function Find-ConnectedPhone([string[]]$Devices, [string]$Address) {
    $matched = @($Devices | Where-Object { $_ -match ('^{0}:\d{{1,5}}$' -f [regex]::Escape($Address)) } | Select-Object -Unique)
    if ($matched.Count -eq 1) { return $matched[0] }
}

function Find-WirelessDebugService([string[]]$Rows, [string]$Address) {
    $pattern = '^\s*(adb-[a-zA-Z0-9_-]{{1,59}})\.?\s+_adb-tls-connect\._tcp\.?\s+({0}:(\d{{1,5}}))\s*$' -f [regex]::Escape($Address)
    $services = @($Rows | ForEach-Object {
        if ($_ -cmatch $pattern -and [int]$matches[3] -ge 1 -and [int]$matches[3] -le 65535) {
            "$($matches[1])._adb-tls-connect._tcp|$($matches[2])"
        }
    } | Select-Object -Unique)
    if ($services.Count -eq 1) { return ($services[0] -split '\|', 2) }
}

function Stop-OwnedProcess($Process) {
    if ($null -eq $Process) { return }
    try {
        if (!$Process.HasExited) {
            try { $Process.Kill() }
            catch [InvalidOperationException] { if (!$Process.HasExited) { throw } }
        }
        if (!$Process.WaitForExit(3000)) { throw 'A VRFusion child did not exit within three seconds.' }
    } finally { $Process.Dispose() }
}


# Poll the selected phone's existing control endpoint using bounded asynchronous
# socket operations. Never wait here: FFmpeg must drain continuously and Stop
# must work even when a phone is silent or unreachable.
function Get-ReportedDisplayHz([string]$Line) {
    if (!$Line.StartsWith('STAT:', [StringComparison]::Ordinal)) { return }
    $fields = @(($Line.Substring(5) -split ';') | Where-Object { $_.StartsWith('DISPLAY_HZ=', [StringComparison]::Ordinal) })
    if ($fields.Count -ne 1 -or $fields[0] -cnotmatch '^DISPLAY_HZ=([0-9]{1,4}(?:\.[0-9]{1,15})?)$') { return }
    $value = 0.0
    if ([double]::TryParse($matches[1], [Globalization.NumberStyles]::AllowDecimalPoint,
            [Globalization.CultureInfo]::InvariantCulture, [ref]$value) -and $value -ge 1 -and $value -le 1000) {
        # Suppress insignificant device float jitter, not fractional modes
        # such as 59.94 Hz. Do not select from a hard-coded list of rates.
        $rounded = [Math]::Round($value, 3)
        if ($rounded -ge 1) { return $rounded }
    }
}

function Format-FrameRate([double]$Rate) {
    return $Rate.ToString('0.###', [Globalization.CultureInfo]::InvariantCulture)
}

function New-RefreshProbe([string]$Address, [int]$Port) {
    return @{
        Address = $Address; Port = $Port; Clock = [Diagnostics.Stopwatch]::StartNew()
        Client = $null; Task = $null; Phase = ''; Deadline = 0L; Next = 0L
        Buffer = [byte[]]::new(2048); Used = 0
        Request = [Text.Encoding]::ASCII.GetBytes(('GET_STAT' + [char]10))
    }
}

function Close-RefreshProbe($Probe) {
    if ($null -eq $Probe) { return }
    if ($Probe.Client) { $Probe.Client.Dispose() }
    if ($Probe.Task -and $Probe.Task.IsFaulted) { $null = $Probe.Task.Exception }
    $Probe.Client = $null
    $Probe.Task = $null
    $Probe.Phase = ''
    $Probe.Used = 0
    $Probe.Next = $Probe.Clock.ElapsedMilliseconds + 250
}

function Poll-DisplayRefresh($Probe) {
    try {
        $now = $Probe.Clock.ElapsedMilliseconds
        if (!$Probe.Client) {
            if ($now -lt $Probe.Next) { return }
            $Probe.Client = [Net.Sockets.TcpClient]::new([Net.Sockets.AddressFamily]::InterNetwork)
            $Probe.Task = $Probe.Client.ConnectAsync([Net.IPAddress]::Parse($Probe.Address), $Probe.Port)
            $Probe.Phase = 'connect'
            $Probe.Deadline = $now + 500
        }
        if ($now -ge $Probe.Deadline) {
            Close-RefreshProbe $Probe
            return @{ Hz = $null }
        }
        while ($Probe.Task.IsCompleted) {
            switch ($Probe.Phase) {
                'connect' {
                    $null = $Probe.Task.GetAwaiter().GetResult()
                    $Probe.Task = $Probe.Client.GetStream().WriteAsync($Probe.Request, 0, $Probe.Request.Length)
                    $Probe.Phase = 'write'
                }
                'write' {
                    $null = $Probe.Task.GetAwaiter().GetResult()
                    $Probe.Task = $Probe.Client.GetStream().ReadAsync($Probe.Buffer, 0, $Probe.Buffer.Length)
                    $Probe.Phase = 'read'
                }
                'read' {
                    $count = $Probe.Task.GetAwaiter().GetResult()
                    if ($count -gt 0) {
                        $Probe.Used += $count
                        $text = [Text.Encoding]::ASCII.GetString($Probe.Buffer, 0, $Probe.Used)
                        $newline = $text.IndexOf([char]10)
                        if ($newline -ge 0) {
                            $hz = Get-ReportedDisplayHz ($text.Substring(0, $newline).TrimEnd([char]13))
                            Close-RefreshProbe $Probe
                            return @{ Hz = $hz }
                        }
                    }
                    if ($count -le 0 -or $Probe.Used -ge $Probe.Buffer.Length) {
                        Close-RefreshProbe $Probe
                        return @{ Hz = $null }
                    }
                    $Probe.Task = $Probe.Client.GetStream().ReadAsync(
                        $Probe.Buffer, $Probe.Used, $Probe.Buffer.Length - $Probe.Used)
                }
                default { throw 'Unknown display probe phase.' }
            }
            if ($Probe.Clock.ElapsedMilliseconds -ge $Probe.Deadline) {
                Close-RefreshProbe $Probe
                return @{ Hz = $null }
            }
        }
    } catch {
        Close-RefreshProbe $Probe
        return @{ Hz = $null }
    }
}

# Last known good setting survives a transient disconnect, invalid reply or
# an older phone with no DISPLAY_HZ. Require two matching valid readings
# before moving to a different rate, to avoid rapid encoder churn.
function Update-RefreshRate($State, $Reply, [double]$Ceiling) {
    if ($null -eq $Reply) { return $false }
    if ($null -eq $Reply.Hz) {
        $State.Pending = $null; $State.Count = 0
        return $false
    }
    $next = [Math]::Min($Ceiling, [double]$Reply.Hz)
    if ($next -eq $State.Rate) {
        $State.Pending = $null; $State.Count = 0
        return $false
    }
    if ($next -ne $State.Pending) { $State.Pending = $next; $State.Count = 1 }
    else { $State.Count++ }
    if ($State.Count -lt 2) { return $false }
    $State.Rate = $next; $State.Pending = $null; $State.Count = 0
    return $true
}

$owned = $false
$request = $null
$ffmpegProcess = $null
$markerSocket = $null
$refreshProbe = $null
$overlayProcess = $null
$forwards = @()
$serial = $null
$result = 0

try {
    if (!(Enter-Lock $gate 5000)) { throw 'Timed out waiting for session startup.' }
    try {
        if (!(Enter-Lock $owner 0)) {
            Write-Output 'VRFUSION_START status=already_running'
            exit 0
        }
        $owned = $true
        if ($isWindowsHost) {
            $stopEvent = New-SessionEvent 'Stop'
            $stoppedEvent = New-SessionEvent 'Stopped'
            $failedEvent = New-SessionEvent 'Failed'
        } else {
            $state = Get-LegacySessionState
            $token = [Guid]::NewGuid().ToString('N')
            $request = "$state.$token.stop"
            [IO.File]::WriteAllText($state, $token)
        }
        Write-Output 'VRFUSION_START status=accepted'
    } finally { $gate.ReleaseMutex() }

    $ffmpeg = Join-Path $root 'ffmpeg.exe'
    if (!(Test-Path -LiteralPath $ffmpeg -PathType Leaf)) {
        $ffmpegCommand = Get-Command 'ffmpeg.exe' -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if (!$ffmpegCommand) { throw 'FFmpeg with NVENC not found. Put ffmpeg.exe next to the launcher or on PATH.' }
        $ffmpeg = $ffmpegCommand.Source
    }
    if ($ExperimentalFrameMarker -and !('VrfusionFrameMarker' -as [type])) {
        Add-Type -Path (Join-Path $root 'Video_Frame_Marker.cs')
    }
    if (Test-Cancelled) { exit 0 }
    if (Get-Process -Name 'VRFusion_Server' -ErrorAction SilentlyContinue) {
        throw 'Close the standalone VRFusion_Server before starting the SteamVR driver; both use the same Kinect and IMU port.'
    }
    $adb = Join-Path $root 'platform-tools/adb.exe'
    $hasAdb = Test-Path -LiteralPath $adb -PathType Leaf
    $devices = if ($hasAdb) { @(Get-AdbDevices $adb) } else { @() }
    if (Test-Cancelled) { exit 0 }
    if ($AdbSerial) {
        if ($AdbSerial -notin $devices) { throw 'Selected ADB device is not connected/authorized.' }
        $serial = $AdbSerial
    } elseif (!$PhoneAddress) {
        # The old launcher explicitly excluded a known TV. Do not select any
        # network endpoint implicitly; use the phone IP or exact ADB serial.
        $usbDevices = @($devices | Where-Object { $_ -notmatch '[:.]' -and $_ -notmatch '^emulator-' })
        if ($usbDevices.Count -gt 1) { throw 'Multiple ADB devices found. Set VRFUSION_ADB_SERIAL or VRFUSION_PHONE_IP.' }
        if ($usbDevices.Count -eq 1) { $serial = $usbDevices[0] }
    } else {
        $PhoneAddress = Confirm-IPv4 $PhoneAddress
        if ($hasAdb) {
            $serial = Find-ConnectedPhone $devices $PhoneAddress
            $endpoint = $null
            if (!$serial -and !(Test-Cancelled)) {
                $mdns = Invoke-SessionAdb $adb @('mdns', 'services')
                if ($mdns.Code -eq 0) {
                    $service, $endpoint = Find-WirelessDebugService $mdns.Lines $PhoneAddress
                    if ($endpoint) {
                        $devices = @(Get-AdbDevices $adb)
                        if ($service -notin $devices -and $endpoint -notin $devices -and !(Test-Cancelled)) {
                            $null = Invoke-SessionAdb $adb @('connect', $endpoint) -ExitCodeOnly
                            if (!(Test-Cancelled)) { $devices = @(Get-AdbDevices $adb) }
                        }
                        if ($service -cin $devices) { $serial = $service }
                        elseif ($endpoint -cin $devices) { $serial = $endpoint }
                    }
                }
            }
            if (!$serial -and !$endpoint -and !(Test-Cancelled)) {
                $null = Invoke-SessionAdb $adb @('connect', "$($PhoneAddress):5555") -ExitCodeOnly
                if (!(Test-Cancelled)) { $serial = Find-ConnectedPhone @(Get-AdbDevices $adb) $PhoneAddress }
            }
        }
    }
    if (Test-Cancelled) { exit 0 }
    if (!$PhoneAddress -and $serial) {
        if ($serial -match '^(\d+\.\d+\.\d+\.\d+):\d+$') { $PhoneAddress = $matches[1] }
        else {
            $reply = Invoke-SessionAdb $adb @('-s', $serial, 'shell', 'ip -4 addr show wlan0')
            if ($reply.Cancelled) { exit 0 }
            $deviceIp = $reply.Lines -join ' '
            if ($deviceIp -match '\binet\s+(\d+\.\d+\.\d+\.\d+)/') { $PhoneAddress = $matches[1] }
        }
    }
    if (!$PhoneAddress) {
        throw 'No phone Wi-Fi address found. Connect a phone with ADB or set VRFUSION_PHONE_IP and open VRFusion on the phone. USB forwards video/control, but IMU uses the network.'
    }
    $PhoneAddress = Confirm-IPv4 $PhoneAddress
    if ($PcAddress) { $PcAddress = Confirm-IPv4 $PcAddress }
    elseif ($serial) {
        # UDP Connect selects the local route without sending a datagram.
        $route = [Net.Sockets.UdpClient]::new()
        try {
            $route.Connect($PhoneAddress, 9550)
            $PcAddress = Confirm-IPv4 ($route.Client.LocalEndPoint.Address.ToString())
        } finally { $route.Close() }
    }

    $isUsb = $serial -and $serial -notmatch '[:.]' -and $serial -notmatch '^emulator-'
    $target = "tcp://$($PhoneAddress):6004"
    $statusAddress = $PhoneAddress
    $statusPort = 9552
    if ($serial) {
        if ($isUsb) {
            # ADB TCP cannot forward the phone-to-PC UDP IMU channel.
            foreach ($port in @(6004, 9552)) {
                if (Test-Cancelled) { exit 0 }
                # Let a quick in-flight create return its ACK before cleanup.
                # If it times out, never assume ownership of an unconfirmed mapping.
                $reply = Invoke-SessionAdb $adb @('-s', $serial, 'forward', '--no-rebind', "tcp:$port", "tcp:$port") -TimeoutMs 3000 -FinishOnStop -ExitCodeOnly
                if ($reply.Code -eq 124) { throw "ADB did not confirm the TCP forward for port $port; mapping ownership is unknown." }
                if ($reply.Code -ne 0) { throw "Cannot create ADB TCP forward for port $port." }
                $forwards += $port
            }
            $target = 'tcp://127.0.0.1:6004'
            $statusAddress = '127.0.0.1'
        }
        if (Test-Cancelled) { exit 0 }
        $reply = Invoke-SessionAdb $adb @('-s', $serial, 'shell', "input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard; am start --user 0 -n com.vrfusion.tracker/.MainActivity && am start-foreground-service --user 0 -a com.vrfusion.tracker.START -n com.vrfusion.tracker/.VRFusionService --es extra_ip $PcAddress") -ExitCodeOnly
        if ($reply.Cancelled) { exit 0 }
        if ($reply.Code -ne 0) { throw 'ADB could not launch VRFusion on the phone.' }
    } else {
        Write-Host "Using Wi-Fi: open VRFusion on $PhoneAddress and configure the PC address on the phone."
    }

    if (Test-Cancelled) { exit 0 }
    if (!(Get-Process -Name 'vrcompositor' -ErrorAction SilentlyContinue)) {
        $steamPath = $env:VRFUSION_STEAM_EXE
        if (!$steamPath -and $env:OS -eq 'Windows_NT') {
            $steam = Get-ItemProperty -Path 'HKCU:\Software\Valve\Steam' -ErrorAction SilentlyContinue
            if ($steam.SteamExe) { $steamPath = $steam.SteamExe }
            elseif ([Environment]::GetEnvironmentVariable('ProgramFiles(x86)')) {
                $steamPath = Join-Path ([Environment]::GetEnvironmentVariable('ProgramFiles(x86)')) 'Steam/steam.exe'
            }
        }
        if (!$steamPath -or !(Test-Path -LiteralPath $steamPath -PathType Leaf)) {
            throw 'Steam executable not found. Open SteamVR or set VRFUSION_STEAM_EXE.'
        }
        # Room bounds must come from SteamVR Room Setup, not a bundled template.
        Start-Process -FilePath $steamPath -ArgumentList '-applaunch 250820'
        Wait-Session 6000
    }
    if (Test-Cancelled) { exit 0 }

    $overlayExe = Find-ReleaseExe 'vrfusion_overlay'
    if ($overlayExe -and !(Get-Process -Name 'vrfusion_overlay' -ErrorAction SilentlyContinue)) {
        $overlayProcess = Start-Process -FilePath $overlayExe -WorkingDirectory $root -WindowStyle Hidden -PassThru
    }
    $uiPath = Find-ControlCenter
    if ($uiPath) {
        if ([IO.Path]::GetExtension($uiPath) -eq '.exe') {
            if (!(Get-Process -Name 'vrfusion_ui' -ErrorAction SilentlyContinue)) {
                Open-ControlCenter $uiPath
            }
        } else {
            $uiVisible = Get-Process -Name 'python','pythonw' -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -match 'VRFusion' }
            if (!$uiVisible) { Open-ControlCenter $uiPath }
        }
    }

    $streamCodec = 'h264'
    $streamBitrate = 20
    $maxStreamFps = 120.0
    $cfgPath = Join-Path $root 'vrfusion_stream_cfg.json'
    if (Test-Path -LiteralPath $cfgPath) {
        try {
            $cfg = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json
            if ($cfg.codec -eq 'hevc') { $streamCodec = 'hevc' }
            if ($null -ne $cfg.bitrate_mbps -and ($cfg.bitrate_mbps -eq 0 -or ($cfg.bitrate_mbps -ge 5 -and $cfg.bitrate_mbps -le 150))) { $streamBitrate = [int]$cfg.bitrate_mbps }
            if (($cfg.fps -is [int] -or $cfg.fps -is [long] -or $cfg.fps -is [double] -or $cfg.fps -is [decimal]) -and
                    $cfg.fps -ge 1 -and $cfg.fps -le 240) { $maxStreamFps = [double]$cfg.fps }
        } catch { Write-Warning 'Cannot read stream configuration; using defaults for invalid values.' }
    }
    # The current SteamVR driver produces the raw pipe on its nominal
    # 120-Hz clock. Raw video has no timestamps: declaring a lower input
    # rate would slow motion, not drop frames. SourceFps is a bench override.
    $inputFps = 120
    if ($PSBoundParameters.ContainsKey('Codec')) { $streamCodec = $Codec.ToLowerInvariant() }
    if ($PSBoundParameters.ContainsKey('OutputFps')) { $maxStreamFps = $OutputFps }
    if ($PSBoundParameters.ContainsKey('BitrateMbps')) { $streamBitrate = $BitrateMbps }
    if ($PSBoundParameters.ContainsKey('SourceFps')) { $inputFps = $SourceFps }
    $fpsCeiling = [Math]::Min([double]$inputFps, [Math]::Round($maxStreamFps, 3))
    $refreshState = @{ Rate = $fpsCeiling; Pending = $null; Count = 0 }
    $refreshProbe = New-RefreshProbe $statusAddress $statusPort
    # Prefer the actual display mode on first launch, rather than spending a
    # burst at the configured ceiling and immediately reconnecting the phone.
    $initialClock = [Diagnostics.Stopwatch]::StartNew()
    while (!(Test-Cancelled) -and $initialClock.ElapsedMilliseconds -lt 550) {
        $initial = Poll-DisplayRefresh $refreshProbe
        if ($null -ne $initial) {
            if ($null -ne $initial.Hz) { $refreshState.Rate = [Math]::Min($fpsCeiling, [double]$initial.Hz) }
            break
        }
        Start-Sleep -Milliseconds 25
    }
    $rateArgs = if ($streamBitrate -eq 0) {
        @('-rc', 'constqp', '-qp', '18')
    } else {
        $maxBitrate = [int]([math]::Round($streamBitrate * 1.5))
        @('-b:v', "$($streamBitrate)M", '-maxrate', "$($maxBitrate)M", '-bufsize', '2M')
    }
    $progressPipe = 'pipe:1'
    $outputArgs = @('-f', $streamCodec, $target)
    if ($ExperimentalFrameMarker) {
        $progressPipe = 'pipe:2'
        $markerTarget = [uri]$target
        $outputArgs = @('-map', '0:v:0', '-f', 'tee', "[f=framecrc:flush_packets=1]pipe:1|[f=${streamCodec}:flush_packets=1]pipe:1")
    }
    Write-Host 'Square stereo (2160x1080) requires the matching SteamVR driver. If no video arrives after an update, restart SteamVR.'
    while (!(Test-Cancelled)) {
        $null = Update-RefreshRate $refreshState (Poll-DisplayRefresh $refreshProbe) $fpsCeiling
        $streamFps = $refreshState.Rate
        $rateText = Format-FrameRate $streamFps
        $sourceText = Format-FrameRate $inputFps
        $fpsArgs = if ($inputFps -eq $streamFps) { @('-r', $rateText) } else { @('-vf', "fps=$rateText") }
        $gop = [Math]::Max(1, [int][Math]::Round($streamFps / 4))
        $ffArgs = @(
            '-hide_banner', '-nostdin', '-nostats', '-progress', $progressPipe,
            '-f', 'rawvideo', '-pixel_format', 'rgba', '-video_size', '2160x1080',
            '-framerate', $sourceText, '-i', '\\.\pipe\vrfusion_stream_sbs2160',
            '-pix_fmt', 'yuv420p', '-sws_flags', 'fast_bilinear', '-c:v', "$($streamCodec)_nvenc",
            '-preset', 'p1', '-tune', 'ull', '-zerolatency', '1'
        ) + $fpsArgs + $rateArgs + @('-g', [string]$gop, '-forced-idr', '1', '-bsf:v', 'dump_extra=freq=keyframe') + $outputArgs
        Write-Host "Starting NVENC stream to $target ($sourceText FPS source -> $rateText FPS output)."
        $psi = [Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $ffmpeg
        $psi.Arguments = $ffArgs -join ' '
        $psi.WorkingDirectory = $root
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.CreateNoWindow = $true

        $ffmpegProcess = [Diagnostics.Process]::Start($psi)
        $outLine = $null
        $markerTask = $null
        if ($ExperimentalFrameMarker) {
            $markerSocket = [Net.Sockets.TcpClient]::new()
            $markerTask = [VrfusionFrameMarker]::Start($ffmpegProcess.StandardOutput.BaseStream,
                $markerSocket, $markerTarget.Host, $markerTarget.Port, ($streamCodec -eq 'hevc'))
        } else {
            $outLine = $ffmpegProcess.StandardOutput.ReadLineAsync()
        }
        $errLine = $ffmpegProcess.StandardError.ReadLineAsync()
        $lastError = $null
        $plannedRateChange = $false
        while (!(Test-Cancelled) -and (!$ffmpegProcess.HasExited -or $outLine -or $errLine -or ($markerTask -and !$markerTask.IsCompleted))) {
            if ($markerTask -and $markerTask.IsFaulted) { break }
            # Drain both pipes without blocking on an encoder awaiting its input.
            if ($outLine -and $outLine.IsCompleted) {
                $line = $outLine.GetAwaiter().GetResult()
                $outLine = if ($null -ne $line) { $ffmpegProcess.StandardOutput.ReadLineAsync() }
                if ($line -match '^fps=([\d.]+)\s*$') { [Console]::Write(([char]13 + "[VR] FPS: $($matches[1])    ")) }
            }
            if ($errLine -and $errLine.IsCompleted) {
                $line = $errLine.GetAwaiter().GetResult()
                $errLine = if ($null -ne $line) { $ffmpegProcess.StandardError.ReadLineAsync() }
                if ($ExperimentalFrameMarker -and $line -match '^fps=([\d.]+)\s*$') {
                    [Console]::Write(([char]13 + "[VR] FPS: $($matches[1])    "))
                } elseif ($line -and (!$ExperimentalFrameMarker -or $line -notmatch '^(frame|fps|stream_\d+_\d+_q|bitrate|total_size|out_time(_us|_ms)?|dup_frames|drop_frames|speed|progress)=')) {
                    $lastError = $line
                }
            }
            if (Update-RefreshRate $refreshState (Poll-DisplayRefresh $refreshProbe) $fpsCeiling) {
                [Console]::WriteLine()
                Write-Host ("Display refresh changed: {0} -> {1} FPS. Switching only NVENC." -f $rateText, (Format-FrameRate $refreshState.Rate))
                $plannedRateChange = $true
                break
            }
            if ((!$outLine -or !$outLine.IsCompleted) -and (!$errLine -or !$errLine.IsCompleted)) {
                Start-Sleep -Milliseconds 50
            }
        }
        if (Test-Cancelled) { break }
        [Console]::WriteLine()
        if ($markerSocket) { $markerSocket.Dispose(); $markerSocket = $null }
        if ($plannedRateChange) {
            # Disconnect the old raw pipe reader and TCP stream before a fresh
            # encoder connects; keep SteamVR, ADB, the phone app and overlays.
            Stop-OwnedProcess $ffmpegProcess
        } elseif ($markerTask -and $markerTask.IsFaulted) {
            Write-Warning "Experimental frame marker: $($markerTask.Exception.GetBaseException().Message)"
            Stop-OwnedProcess $ffmpegProcess
        } else {
            if ($ffmpegProcess.ExitCode -ne 0) { Write-Warning "FFmpeg exited ($($ffmpegProcess.ExitCode)): $lastError" }
            $ffmpegProcess.Dispose()
        }
        $ffmpegProcess = $null
        if (!$plannedRateChange) { Wait-Session 1000 }
    }
} catch {
    Write-Error $_ -ErrorAction Continue
    $result = 1
} finally {
    if ($owned) {
        Close-RefreshProbe $refreshProbe
        if ($markerSocket) { $markerSocket.Dispose() }
        try { Stop-OwnedProcess $ffmpegProcess } catch { Write-Warning $_; $result = 1 }
        # Leave SteamVR and its driver alone. SHUTDOWN_KINECT stops the driver
        # worker threads until SteamVR is restarted, not just the IR emitter.
        try { Stop-OwnedProcess $overlayProcess } catch { Write-Warning $_; $result = 1 }
        foreach ($port in $forwards) {
            try {
                $reply = Invoke-SessionAdb $adb @('-s', $serial, 'forward', '--remove', "tcp:$port") -TimeoutMs 2000 -FinishOnStop -ExitCodeOnly
                if ($reply.Code -ne 0) { throw "Cannot remove ADB TCP forward for port $port." }
            } catch { Write-Warning "Cannot remove ADB TCP forward for port $($port): $_"; $result = 1 }
        }
        if ($isWindowsHost) {
            # Stop may hold the gate while waiting; cleanup cannot take it.
            try {
                if ($result -eq 0 -and $stoppedEvent) { [void]$stoppedEvent.Set() }
                elseif ($failedEvent) { [void]$failedEvent.Set() }
            } finally { $owner.ReleaseMutex() }
        } elseif (Enter-Lock $gate 5000) {
            try {
                [IO.File]::Delete($state)
                if ($request -and $result -eq 0) { [IO.File]::Delete($request) }
            } finally { $owner.ReleaseMutex(); $gate.ReleaseMutex() }
        } else {
            $owner.ReleaseMutex()
            Write-Warning 'Could not clear VRFusion session state.'
            $result = 1
        }
    }
    Close-SessionEvents
    $owner.Dispose()
    $gate.Dispose()
}
exit $result
