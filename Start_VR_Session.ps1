param(
    [switch]$Stop,
    [switch]$ResolveUi,
    [switch]$OpenUi,
    [string]$PhoneAddress = $env:VRFUSION_PHONE_IP,
    [string]$PcAddress = $env:VRFUSION_PC_IP,
    [string]$AdbSerial = $env:VRFUSION_ADB_SERIAL,
    [ValidateSet('h264', 'hevc', 'hevc10', 'hevc_hdr10', 'hevc_hlg', 'hevc_hdr10plus', 'hevc_dovi_p81')][string]$Codec,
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
        Update-ImuSession $imuSession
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
    $octets=$parsed.GetAddressBytes()
    if ($octets[0] -eq 0 -or $octets[0] -ge 224) { throw "Expected a unicast IPv4 address, got '$Address'." }
    return $parsed.ToString()
}

function Get-AdbWifiAddress([string[]]$Lines) {
    $ips=@($Lines | ForEach-Object {
        if ($_ -cmatch '^\s*inet\s+([0-9]{1,3}(?:\.[0-9]{1,3}){3})/(?:[0-9]|[12][0-9]|3[0-2])(?:\s|$)') {
            try { Confirm-IPv4 $matches[1] } catch {}
        }
    } | Sort-Object -Unique)
    if ($ips.Count -eq 1) { return $ips[0] }
}

# Exact selected-phone IMU lease over the driver's loopback command socket.
# Fresh connected UDP sockets prevent accepting a previous request's reply.
function Invoke-ImuSessionCommand([string]$Command,[string]$Expected,[int]$TimeoutMs=400,[switch]$FinishOnStop) {
    if (!$FinishOnStop -and (Test-Cancelled)) { return @{Cancelled=$true;Ok=$false;Reply=$null} }
    $udp=$null
    try {
        $udp=[Net.Sockets.UdpClient]::new([Net.Sockets.AddressFamily]::InterNetwork)
        $udp.Connect([Net.IPAddress]::Loopback,$imuDriverPort)
        $bytes=[Text.Encoding]::ASCII.GetBytes($Command)
        [void]$udp.Send($bytes,$bytes.Length)
        $pending=$udp.ReceiveAsync()
        $clock=[Diagnostics.Stopwatch]::StartNew()
        while (!$pending.IsCompleted -and $clock.ElapsedMilliseconds -lt $TimeoutMs) {
            if (!$FinishOnStop -and (Test-Cancelled)) { return @{Cancelled=$true;Ok=$false;Reply=$null} }
            Start-Sleep -Milliseconds 20
        }
        if (!$pending.IsCompleted) { return @{Cancelled=$false;Ok=$false;Reply=$null} }
        $response=$pending.GetAwaiter().GetResult()
        if ($response.Buffer.Length -gt 128 -or $response.RemoteEndPoint.Address -ne [Net.IPAddress]::Loopback -or
                $response.RemoteEndPoint.Port -ne $imuDriverPort) { return @{Cancelled=$false;Ok=$false;Reply='invalid reply'} }
        $reply=[Text.Encoding]::ASCII.GetString($response.Buffer)
        return @{Cancelled=$false;Ok=($reply -ceq $Expected);Reply=$reply}
    } catch {
        return @{Cancelled=$false;Ok=$false;Reply=$null}
    } finally { if ($udp) { $udp.Dispose() } }
}

function New-ImuSession([string]$Address) {
    return @{Address=(Confirm-IPv4 $Address);Nonce=[Guid]::NewGuid().ToString('N');Attempted=$false;
        Bound=$false;Clock=[Diagnostics.Stopwatch]::StartNew();LastAck=0L}
}

function Bind-ImuSession($Lease) {
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while (!(Test-Cancelled) -and $clock.ElapsedMilliseconds -lt 2500) {
        $Lease.Attempted=$true
        $result=Invoke-ImuSessionCommand "BIND_IMU_SESSION $($Lease.Address) $($Lease.Nonce)" 'OK:IMU_SESSION_BOUND'
        if ($result.Cancelled) { return }
        if ($result.Ok) {
            $Lease.Bound=$true; $Lease.LastAck=$Lease.Clock.ElapsedMilliseconds
            Write-Host "IMU source bound to selected phone $($Lease.Address)."
            return
        }
        if ($null -ne $result.Reply) { throw 'SteamVR driver rejected the selected IMU session binding; no video encoder started.' }
        Start-Sleep -Milliseconds 100
    }
    if (!(Test-Cancelled)) { throw 'SteamVR driver did not acknowledge selected IMU source binding. Update/restart the matching driver; no unbound video stream started.' }
}

function Update-ImuSession($Lease) {
    if (!$Lease -or !$Lease.Bound -or (Test-Cancelled)) { return }
    $elapsed=$Lease.Clock.ElapsedMilliseconds-$Lease.LastAck
    if ($elapsed -lt 1000) { return }
    # Driver TTL=6000ms. Never silently rebind after a stale/expired lease.
    if ($elapsed -ge 5000) { throw 'Selected IMU source lease expired or renewal became unsafe; stopping video session.' }
    for ($i=0;$i -lt 2;$i++) {
        $result=Invoke-ImuSessionCommand "RENEW_IMU_SESSION $($Lease.Nonce)" 'OK:IMU_SESSION_RENEWED'
        if ($result.Cancelled) { return }
        if ($result.Ok) { $Lease.LastAck=$Lease.Clock.ElapsedMilliseconds; return }
        if ($null -ne $result.Reply) { break }
    }
    throw 'SteamVR driver lost or rejected the selected IMU session renewal; stopping video session.'
}

function Stop-ImuSession($Lease) {
    if (!$Lease -or !$Lease.Attempted) { return }
    # Even an unacknowledged bind may have reached the driver. This exact
    # nonce is ours; stale unbind cannot release a newer lease.
    for ($i=0;$i -lt 2;$i++) {
        $result=Invoke-ImuSessionCommand "UNBIND_IMU_SESSION $($Lease.Nonce)" 'OK:IMU_SESSION_UNBOUND' -FinishOnStop
        if ($result.Ok -or $result.Reply -ceq 'ERROR:imu-session-mismatch') { return }
        if ($null -ne $result.Reply) { break }
    }
    throw 'SteamVR driver did not acknowledge IMU session release; binding will expire by driver TTL.'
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
            try { Update-ImuSession $imuSession } catch {
                # A lease loss while waiting for an owned ADB/helper child
                # must not leave that child running after the session aborts.
                if (!$client.HasExited) { $client.Kill(); [void]$client.WaitForExit(500) }
                throw
            }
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

# Physical Android Display.Mode dimensions are independent of refresh and
# codec capabilities. Accept exactly one positive integer pair; orientation
# is immaterial. The fixed stereo transport remains 2160x1080.
function Get-ReportedDisplayDimensions([string]$Line) {
    if (!$Line.StartsWith('STAT:', [StringComparison]::Ordinal)) { return }
    $fields=$Line.Substring(5) -split ';'
    $width=@($fields | Where-Object { $_.StartsWith('DISPLAY_WIDTH=', [StringComparison]::Ordinal) })
    $height=@($fields | Where-Object { $_.StartsWith('DISPLAY_HEIGHT=', [StringComparison]::Ordinal) })
    if ($width.Count -ne 1 -or $height.Count -ne 1 -or $width[0] -cnotmatch '^DISPLAY_WIDTH=([1-9][0-9]{0,4})$') { return }
    $w=[int]$matches[1]
    if ($height[0] -cnotmatch '^DISPLAY_HEIGHT=([1-9][0-9]{0,4})$') { return }
    $h=[int]$matches[1]
    if ($w -lt 4 -or $h -lt 4 -or $w -gt 16384 -or $h -gt 16384) { return }
    return @{ Width=$w; Height=$h }
}

function Get-SquareEyeCap($Dimensions) {
    if (!$Dimensions) { return }
    $w=[int]$Dimensions.Width; $h=[int]$Dimensions.Height
    if ($w -lt 4 -or $h -lt 4 -or $w -gt 16384 -or $h -gt 16384) { return }
    # Even square pixels, <= half the longer edge and <= shorter edge.
    return [int](2 * [Math]::Floor([Math]::Min(1080.0,[Math]::Min([Math]::Max($w,$h)/2.0,[Math]::Min($w,$h)))/2.0))
}

function Get-AdbDisplayCap([string[]]$Lines) {
    $physical=@($Lines | Where-Object { $_.StartsWith('Physical size:', [StringComparison]::Ordinal) })
    $override=@($Lines | Where-Object { $_.StartsWith('Override size:', [StringComparison]::Ordinal) })
    if ($physical.Count -ne 1 -or $override.Count -gt 1 -or $physical[0] -cnotmatch '^Physical size: ([1-9][0-9]{0,4})x([1-9][0-9]{0,4})$') { return }
    $dims=@{Width=[int]$matches[1];Height=[int]$matches[2]}
    $cap=Get-SquareEyeCap $dims
    if ($null -eq $cap) { return }
    if ($override.Count -eq 1) {
        if ($override[0] -cnotmatch '^Override size: ([1-9][0-9]{0,4})x([1-9][0-9]{0,4})$') { return }
        $overrideCap=Get-SquareEyeCap @{Width=[int]$matches[1];Height=[int]$matches[2]}
        if ($null -eq $overrideCap) { return }
        $cap=[Math]::Min($cap,$overrideCap)
    }
    return $cap
}

# HDR eligibility is based on the selected phone's display AND decoder.
# Missing/ambiguous replies are unknown, not permission to send unsupported video.
function Get-ReportedHdrCapabilities([string]$Line) {
    if (!$Line.StartsWith('STAT:', [StringComparison]::Ordinal)) { return }
    $fields = $Line.Substring(5) -split ';'
    $types = @($fields | Where-Object { $_.StartsWith('HDR_TYPES=', [StringComparison]::Ordinal) })
    $main = @($fields | Where-Object { $_.StartsWith('HEVC_MAIN10=', [StringComparison]::Ordinal) })
    $plus = @($fields | Where-Object { $_.StartsWith('HDR10PLUS_DECODE=', [StringComparison]::Ordinal) })
    $plusAu = @($fields | Where-Object { $_.StartsWith('HDR10PLUS_AU=', [StringComparison]::Ordinal) })
    $plusRequested = @($fields | Where-Object { $_.StartsWith('HDR10PLUS_REQUESTED=', [StringComparison]::Ordinal) })
    $hdr10PlusAu = $null; $hdr10PlusRequested = $null
    $dovi = @($fields | Where-Object { $_.StartsWith('DOVI_P81_DECODE=', [StringComparison]::Ordinal) })
    $doviMax = @($fields | Where-Object { $_.StartsWith('DOVI_P81_MAX_FPS=', [StringComparison]::Ordinal) })
    $doviAu = @($fields | Where-Object { $_.StartsWith('DOVI_P81_AU=', [StringComparison]::Ordinal) })
    $doviRequested = @($fields | Where-Object { $_.StartsWith('DOVI_P81_REQUESTED=', [StringComparison]::Ordinal) })
    $doviLevel = @($fields | Where-Object { $_.StartsWith('DOVI_P81_LEVEL=', [StringComparison]::Ordinal) })
    $doviActive = @($fields | Where-Object { $_.StartsWith('DOVI_P81_ACTIVE=', [StringComparison]::Ordinal) })
    $doviLevelId = $null; $doviDecoderActive = $null
    if ($doviLevel.Count -eq 1 -and $doviLevel[0] -cmatch '^DOVI_P81_LEVEL=([1-9]|1[0-3])$') { $doviLevelId = [int]$matches[1] }
    if ($doviActive.Count -eq 1 -and $doviActive[0] -cmatch '^DOVI_P81_ACTIVE=([01])$') { $doviDecoderActive = $matches[1] -eq '1' }
    $doviDecode = $null; $doviMaxFps = $null; $doviAuReady = $null; $doviIntent = $null
    if ($dovi.Count -eq 1 -and $dovi[0] -cmatch '^DOVI_P81_DECODE=([01])$') { $doviDecode = $matches[1] -eq '1' }
    if ($doviAu.Count -eq 1 -and $doviAu[0] -cmatch '^DOVI_P81_AU=([01])$') { $doviAuReady = $matches[1] -eq '1' }
    if ($doviRequested.Count -eq 1 -and $doviRequested[0] -cmatch '^DOVI_P81_REQUESTED=([01])$') { $doviIntent = $matches[1] -eq '1' }
    if ($doviMax.Count -eq 1 -and $doviMax[0] -cmatch '^DOVI_P81_MAX_FPS=([0-9]{1,4}(?:\.[0-9]{1,16})?)$') {
        $rate = 0.0
        if ([double]::TryParse($matches[1], [Globalization.NumberStyles]::AllowDecimalPoint,
                [Globalization.CultureInfo]::InvariantCulture, [ref]$rate) -and $rate -ge 1 -and $rate -le 1000) {
            $doviMaxFps = $rate
        }
    }
    # Optional ordinary hardware decode properties at 2160x1080. Unknown,
    # malformed or duplicate evidence stays unknown (legacy compatibility).
    $h264 = @($fields | Where-Object { $_.StartsWith('H264_DECODE=', [StringComparison]::Ordinal) })
    $hevc = @($fields | Where-Object { $_.StartsWith('HEVC_DECODE=', [StringComparison]::Ordinal) })
    $h264Decode = $null; $hevcDecode = $null
    $hdr10PlusDecode = $null
    $typeIds = $null
    $main10 = $null
    if ($types.Count -eq 1 -and $types[0] -cmatch '^HDR_TYPES=([1-9][0-9]{0,2}(?:,[1-9][0-9]{0,2})*)?$') {
        $raw = $types[0].Substring(10)
        $typeIds = @()
        if ($raw.Length -gt 0) { $typeIds = @($raw.Split(',') | ForEach-Object { [int]$_ } | Sort-Object -Unique) }
    }
    if ($main.Count -eq 1 -and $main[0] -cmatch '^HEVC_MAIN10=([01])$') { $main10 = $matches[1] -eq '1' }
    if ($plus.Count -eq 1 -and $plus[0] -cmatch '^HDR10PLUS_DECODE=([01])$') { $hdr10PlusDecode = $matches[1] -eq '1' }
    if ($h264.Count -eq 1 -and $h264[0] -cmatch '^H264_DECODE=([01])$') { $h264Decode = $matches[1] -eq '1' }
    if ($hevc.Count -eq 1 -and $hevc[0] -cmatch '^HEVC_DECODE=([01])$') { $hevcDecode = $matches[1] -eq '1' }
    if ($plusAu.Count -eq 1 -and $plusAu[0] -cmatch '^HDR10PLUS_AU=([01])$') { $hdr10PlusAu = $matches[1] -eq '1' }
    if ($plusRequested.Count -eq 1 -and $plusRequested[0] -cmatch '^HDR10PLUS_REQUESTED=([01])$') { $hdr10PlusRequested = $matches[1] -eq '1' }
    return @{ Types = $typeIds; Main10 = $main10; Hdr10PlusDecode = $hdr10PlusDecode; H264Decode = $h264Decode; HevcDecode = $hevcDecode;
        Hdr10PlusAu = $hdr10PlusAu; Hdr10PlusRequested = $hdr10PlusRequested; HdrIntentFieldsPresent = ($plusAu.Count -gt 0 -or $plusRequested.Count -gt 0);
        DoviP81Decode = $doviDecode; DoviP81MaxFps = $doviMaxFps; DoviP81Au = $doviAuReady; DoviP81Requested = $doviIntent;
        DoviP81Level = $doviLevelId; DoviP81Active = $doviDecoderActive; DoviIntentFieldsPresent = ($doviAu.Count -gt 0 -or $doviRequested.Count -gt 0) }
}

# Native owns the real GPU ring on its nominal 120-Hz source. The consumer
# selects latest frames at the requested arbitrary decimal output rate; it
# never invents pictures above the physical source or confirmed phone mode.
# Other source rates, markers and legacy unknown display modes continue on
# established paths. Native H264, Main10 and HDR10+ require independently
# confirmed helper capabilities and phone mode support.
function Test-NativeStreamMode([string]$RequestedMode, [double]$SourceRate, [double]$OutputRate, $ConfirmedHz, [bool]$FrameMarker, [bool]$NativeH264Ready = $false, [bool]$Native10Ready = $false, [bool]$NativeHdr10PlusReady = $false, [bool]$NativeDoviReady = $false) {
    $codecReady = ($RequestedMode -eq 'hevc') -or (($RequestedMode -eq 'h264') -and $NativeH264Ready) -or
        (($RequestedMode -in @('hevc10','hevc_hdr10','hevc_hlg')) -and $Native10Ready) -or
        (($RequestedMode -eq 'hevc_hdr10plus') -and $NativeHdr10PlusReady) -or
        (($RequestedMode -eq 'hevc_dovi_p81') -and $NativeDoviReady)
    if (!$codecReady -or $FrameMarker -or $SourceRate -ne 120 -or $null -eq $ConfirmedHz) { return $false }
    $actual = [double]$ConfirmedHz
    return ($actual -ge 1) -and ($actual -le 1000) -and ($OutputRate -ge 1) -and
        ($OutputRate -le $SourceRate) -and ($OutputRate -le $actual)
}

function Test-NativeH264Helper([string]$Path) {
    # Only a new helper explicitly implementing AVC answers this side-effect
    # free query. Old binaries reject it; HEVC never needs this probe or an
    # additional codec argument. Bound even an unexpected hung old helper.
    try {
        $cap = Invoke-SessionAdb $Path @('--capabilities') -TimeoutMs 5000
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_CAPS:H264=1;HEVC=1')
    } catch { return $false }
}

function Test-Native10BitHelper([string]$Path) {
    # Separate exact probe preserves both the old HEVC default and the
    # already deployed H264 capability grammar. Only tested GPU conversion
    # implementations may opt into these three color modes.
    try {
        $cap = Invoke-SessionAdb $Path @('--native10-capabilities') -TimeoutMs 5000
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_10BIT_CAPS:SDR10=1;HDR10=1;HLG=1')
    } catch { return $false }
}

function Test-NativeHdr10PlusHelper([string]$Path) {
    try {
        $cap = Invoke-SessionAdb $Path @('--native-hdr10plus-capabilities') -TimeoutMs 5000
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_HDR10PLUS_CAPS:HDR10PLUS=1')
    } catch { return $false }
}

function Test-NativeDoviHelper([string]$Path) {
    try {
        $cap = Invoke-SessionAdb $Path @('--native-dovi-capabilities') -TimeoutMs 5000
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_DOVI_CAPS:P81=1')
    } catch { return $false }
}

function Get-NativeDoviRecord([string]$Line) {
    if ($Line -cnotmatch '^GPU_NATIVE_DOVI_CONFIG:([0-9a-fA-F]{48})$') { return }
    $hex = $matches[1].ToLowerInvariant()
    $bytes = [byte[]]::new(24)
    for ($i=0; $i -lt 24; $i++) { $bytes[$i] = [Convert]::ToByte($hex.Substring($i*2,2),16) }
    if ($bytes[0] -ne 1 -or $bytes[1] -ne 0 -or ($bytes[2] -shr 1) -ne 8 -or ($bytes[3] -band 7) -ne 5 -or ($bytes[4] -shr 4) -ne 1) { return }
    $level = (($bytes[2] -band 1) -shl 5) -bor ($bytes[3] -shr 3)
    if ($level -lt 1 -or $level -gt 13) { return }
    return @{ Hex = $hex; Level = $level }
}

function Get-NativeDoviConfig([string]$Path, [double]$Rate, [int]$Bitrate) {
    if ($Bitrate -lt 5 -or $Bitrate -gt 150) { throw 'Dolby Vision P8.1 requires a bounded 5-150 Mbps bitrate, not CQP.' }
    $cap = Invoke-SessionAdb $Path @('--dovi-config', (Format-FrameRate $Rate), [string]$Bitrate) -TimeoutMs 5000
    if ($cap.Cancelled) { return }
    $lines = @($cap.Lines | Where-Object { $_ -ne '' })
    if ($cap.Code -ne 0 -or $lines.Count -ne 1) { throw 'Native Dolby Vision helper did not provide a valid configuration record for this rate and bitrate.' }
    $record = Get-NativeDoviRecord $lines[0]
    if (!$record) { throw 'Native Dolby Vision helper returned an invalid P8.1 configuration record.' }
    return $record
}

function Get-Native10Mode([string]$ColorMode) {
    switch ($ColorMode) {
        'hevc10' { return 'sdr10' }
        'hevc_hdr10' { return 'hdr10' }
        'hevc_hlg' { return 'hlg' }
    }
}

function Test-VerifiedUnsupportedDecoder([string]$Mode, $Capabilities) {
    if (!$Capabilities) { return $false }
    if ($Mode -eq 'h264') { return $Capabilities.H264Decode -eq $false }
    # HEVC_DECODE describes ordinary Main SDR, independently of Main10.
    if ($Mode -eq 'hevc') { return $Capabilities.HevcDecode -eq $false }
    return $false
}

function Assert-PhoneDecoderMode([string]$Mode, $Capabilities) {
    if (Test-VerifiedUnsupportedDecoder $Mode $Capabilities) {
        throw "Selected phone reports no compatible hardware decoder for $Mode at 2160x1080. Choose a supported codec in Control Center; saved profile unchanged."
    }
}

function Test-PhoneColorMode([string]$Mode, $Capabilities) {
    if (Test-VerifiedUnsupportedDecoder $Mode $Capabilities) { return $false }
    if ($Mode -in @('h264','hevc')) { return $true }
    if (!$Capabilities -or $Capabilities.Main10 -ne $true) { return $false }
    if ($Mode -eq 'hevc10') { return $true }
    if ($Mode -eq 'hevc_hdr10') { return $Capabilities.Types -contains 2 }
    if ($Mode -eq 'hevc_hlg') { return $Capabilities.Types -contains 3 }
    if ($Mode -eq 'hevc_hdr10plus') { return ($Capabilities.Types -contains 4) -and $Capabilities.Hdr10PlusDecode -eq $true }
    return $false
}

# Positive Dolby display and positive *specific* P8.1 hardware decoding
# at 2160x1080 are independent. Generic Dolby, HEVC Main10 or HDR10
# claims are insufficient. Advertised level and size/rate ceiling is not
# a proof of sustained decoding; never label a lower/other stream as DV.
function Test-PhoneDolbyP81([double]$OutputRate, $ConfirmedHz, $Capabilities) {
    if (!$Capabilities -or $null -eq $ConfirmedHz -or $OutputRate -lt 1 -or $OutputRate -gt 120) { return $false }
    $hz = [double]$ConfirmedHz
    return ($hz -ge 1 -and $hz -le 1000 -and $OutputRate -le $hz -and
        ($Capabilities.Types -contains 1) -and ($Capabilities.DoviP81Decode -eq $true) -and
        ($null -ne $Capabilities.DoviP81MaxFps) -and ($OutputRate -le $Capabilities.DoviP81MaxFps) -and
        ($Capabilities.DoviP81Au -eq $true))
}

function Get-StreamFpsCeiling([string]$Mode, [double]$InputFps, [double]$ConfiguredMax, [bool]$NativeHdr10PlusReady = $false) {
    $ceiling = [Math]::Min($InputFps, [Math]::Round($ConfiguredMax, 3))
    if ($Mode -eq 'hevc_hdr10plus' -and !$NativeHdr10PlusReady) { $ceiling = [Math]::Min($ceiling, 60.0) }
    return $ceiling
}

# Only the unconfirmed startup limit is conservative. Once the actual
# display rate is known, the full configured/source ceiling is available.
# Never relabel the physical input rate to this startup output limit.
function Get-InitialStreamFps([double]$Ceiling, $ReportedHz) {
    if ($null -eq $ReportedHz) { return [Math]::Min($Ceiling, 60.0) }
    return [Math]::Min($Ceiling, [double]$ReportedHz)
}

function Get-Hdr10PlusRuntime([string]$Root) {
    $helper = Join-Path $Root 'tools/hdr10plus/stream.py'
    if (!(Test-Path -LiteralPath $helper -PathType Leaf)) { throw 'Experimental HDR10+ helper missing. Choose another color mode.' }
    $python = Get-Command python -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (!$python) { throw 'Experimental HDR10+ requires Python 3 and NumPy. No dependency was installed.' }
    # Reuse the bounded, cancellation-aware native process runner; import only,
    # do not install dependencies or start the HDR encoder during preflight.
    $check = Invoke-SessionAdb $python.Source @('-c','import sys, numpy; sys.exit(0 if sys.version_info >= (3, 10) else 1)') -TimeoutMs 3000 -ExitCodeOnly
    if ($check.Cancelled) { return }
    if ($check.Code -ne 0) { throw 'Experimental HDR10+ requires working Python >= 3.10 and NumPy. No dependency was installed.' }
    return @{ Python = $python.Source; Helper = $helper }
}

function Stop-StreamProcess($Process, [string]$StopFile) {
    try {
        if ($Process -and $StopFile -and !$Process.HasExited) {
            # The helper terminates and joins its NVENC child, and owns it in
            # a Windows kill-on-close Job. Hard stop is the bounded fallback.
            try {
                [IO.File]::WriteAllText($StopFile, '')
                [void]$Process.WaitForExit(3000)
            } catch { Write-Warning "Stream helper graceful stop failed: $_" }
        }
        Stop-OwnedProcess $Process
    } finally {
        if ($StopFile) { [IO.File]::Delete($StopFile) }
    }
}

function Format-FrameRate([double]$Rate) {
    return $Rate.ToString('0.###', [Globalization.CultureInfo]::InvariantCulture)
}

function New-RefreshProbe([string]$Address, [int]$Port,
    [ValidateScript({ $_ -cin @('GET_STAT','CODEC H264','CODEC HEVC','CODEC HEVC_HDR10PLUS') -or $_ -cmatch '^CODEC DOVI_P81 [0-9]{1,3}(?:\.[0-9]{1,3})? [0-9a-f]{48}$' })][string]$Command = 'GET_STAT') {
    return @{
        Address = $Address; Port = $Port; Clock = [Diagnostics.Stopwatch]::StartNew()
        Client = $null; Task = $null; Phase = ''; Deadline = 0L; Next = 0L
        Buffer = [byte[]]::new(2048); Used = 0
        Request = [Text.Encoding]::ASCII.GetBytes(($Command + [char]10))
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
                            $statusLine = $text.Substring(0, $newline).TrimEnd([char]13)
                            $hz = Get-ReportedDisplayHz $statusLine
                            $dimensions = Get-ReportedDisplayDimensions $statusLine
                            $hdr = Get-ReportedHdrCapabilities $statusLine
                            Close-RefreshProbe $Probe
                            return @{ Hz = $hz; Dimensions = $dimensions; Hdr = $hdr; StatusReceived = $statusLine.StartsWith('STAT:', [StringComparison]::Ordinal) }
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

function Test-PhoneCodecIntentAck([string]$Mode, $Capabilities, [bool]$RequireModern, [bool]$RequireDoviModern = $false) {
    if (!$Capabilities) { return $false }
    # A Dolby-capable APK must also confirm it cleared stale Dolby intent
    # before any non-Dolby video connection, even HDR10+. Old APKs that
    # never advertised these fields retain the previous intent contract.
    if (($RequireDoviModern -or $Capabilities.DoviIntentFieldsPresent) -and
            $Mode -ne 'hevc_dovi_p81' -and $Capabilities.DoviP81Requested -ne $false) { return $false }
    if ($Mode -eq 'hevc_hdr10plus') {
        return ($Capabilities.Hdr10PlusAu -eq $true) -and ($Capabilities.Hdr10PlusRequested -eq $true)
    }
    if ($Mode -eq 'hevc_dovi_p81') {
        return ($Capabilities.DoviP81Au -eq $true) -and ($Capabilities.DoviP81Requested -eq $true) -and
            ($Capabilities.Hdr10PlusRequested -eq $false)
    }
    # New APKs explicitly confirm that the next peer no longer requests
    # HDR10+ AU processing. Legacy ordinary codecs have no intent fields;
    # a valid old STAT reply remains compatible.
    if ($RequireModern -or $Capabilities.HdrIntentFieldsPresent) {
        return $Capabilities.Hdr10PlusRequested -eq $false
    }
    return $true
}

function Invoke-PhoneCodecIntent([string]$Address, [int]$Port, [string]$Mode, [bool]$RequireModern, [bool]$RequireDoviModern = $false, $DoviConfig = $null, [double]$DoviRate = 0) {
    if ($Mode -eq 'hevc_dovi_p81' -and (!$DoviConfig -or $DoviRate -lt 1 -or $DoviRate -gt 120)) { throw 'Missing verified Dolby Vision configuration.' }
    $command = if ($Mode -eq 'hevc_dovi_p81') { "CODEC DOVI_P81 $(Format-FrameRate $DoviRate) $($DoviConfig.Hex)" }
               elseif ($Mode -eq 'hevc_hdr10plus') { 'CODEC HEVC_HDR10PLUS' }
               elseif ($Mode -eq 'h264') { 'CODEC H264' } else { 'CODEC HEVC' }
    $probe = New-RefreshProbe $Address $Port $command
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $modern = $RequireModern
    $doviModern = $RequireDoviModern
    try {
        # The command and acknowledgement use the same selected TCP endpoint
        # as GET_STAT, including the owned USB forward. No unbounded read or
        # parallel command socket; cancellation is checked between polls.
        while (!(Test-Cancelled) -and $clock.ElapsedMilliseconds -lt 2000) {
            Update-ImuSession $imuSession
            $reply = Poll-DisplayRefresh $probe
            if ($reply -and $reply.StatusReceived) {
                if ($reply.Hdr.HdrIntentFieldsPresent) { $modern = $true }
                if ($reply.Hdr.DoviIntentFieldsPresent) { $doviModern = $true }
                if (Test-PhoneCodecIntentAck $Mode $reply.Hdr $modern $doviModern) {
                    if ($Mode -ne 'hevc_dovi_p81' -or ($reply.Hdr.DoviP81Level -eq $DoviConfig.Level -and
                            $reply.Hdr.DoviP81Active -eq $false -and (Test-PhoneDolbyP81 $DoviRate $DoviRate $reply.Hdr))) { return $reply }
                }
            }
            Start-Sleep -Milliseconds 25
        }
        if (Test-Cancelled) { return }
        if ($Mode -eq 'hevc_dovi_p81') {
            throw 'Phone did not acknowledge exact Dolby Vision P8.1 configuration, rate, level and fresh decoder state. No Dolby Vision stream started.'
        }
        if ($Mode -eq 'hevc_hdr10plus') {
            throw 'Phone did not acknowledge HDR10+ AU intent. Update the phone app or choose another color mode; no HDR10+ stream started.'
        }
        if ($modern -or $doviModern) { throw 'Phone did not acknowledge ordinary codec intent reset. No stream started; try reconnecting the phone app.' }
        Write-Warning 'Phone did not acknowledge the ordinary codec command; continuing legacy-compatible streaming.'
    } finally { Close-RefreshProbe $probe }
}

# Last known good setting survives a transient disconnect, invalid reply or
# an older phone with no DISPLAY_HZ. Require two matching valid readings
# before moving to a different rate, to avoid rapid encoder churn.
function Update-RefreshRate($State, $Reply, [double]$Ceiling) {
    if ($null -eq $Reply) { return $false }
    if ($null -eq $Reply.Hz) {
        $State.Pending = $null; $State.Count = 0
        $State.PendingHz = $null; $State.HzCount = 0
        return $false
    }
    # Confirm actual display Hz independently: output may remain capped even
    # while the display changes. Never select native solely on a default
    # output cap after a legacy/no-telemetry startup.
    if ([double]$Reply.Hz -eq $State.ConfirmedHz) {
        $State.PendingHz = $null; $State.HzCount = 0
    } else {
        if ([double]$Reply.Hz -ne $State.PendingHz) { $State.PendingHz = [double]$Reply.Hz; $State.HzCount = 1 }
        else { $State.HzCount++ }
        if ($State.HzCount -ge 2) {
            $State.ConfirmedHz = [double]$Reply.Hz; $State.PendingHz = $null; $State.HzCount = 0
        }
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
$streamStopFile = $null
$markerSocket = $null
$refreshProbe = $null
$overlayProcess = $null
$renderCapLease = $null
$imuSession = $null
$imuDriverPort = 9555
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

    # Recognize the reserved Dolby mode in both CLI and saved profiles.
    # Reject unsupported native sender configurations before ADB/SteamVR.
    $earlyMode = $Codec
    if (!$PSBoundParameters.ContainsKey('Codec')) {
        $earlyCfg = Join-Path $root 'vrfusion_stream_cfg.json'
        if (Test-Path -LiteralPath $earlyCfg -PathType Leaf) {
            try { $earlyMode = (Get-Content -LiteralPath $earlyCfg -Raw | ConvertFrom-Json).codec } catch {}
        }
    }
    $isDoviRequested = ($earlyMode -eq 'hevc_dovi_p81')
    $doviHelper = Join-Path $root 'tools/native_nvenc/vrfusion_gpu_consumer.exe'
    $doviDll = Join-Path $root 'tools/native_nvenc/vrfusion_dovi_live.dll'
    $nativeDoviSupported = $false
    if ($isDoviRequested) {
        if ($ExperimentalFrameMarker -or ($PSBoundParameters.ContainsKey('SourceFps') -and $SourceFps -ne 120)) {
            throw 'Dolby Vision P8.1 requires the native 120-FPS GPU source with no frame marker.'
        }
        if ($isWindowsHost -and (Test-Path -LiteralPath $doviHelper -PathType Leaf) -and (Test-Path -LiteralPath $doviDll -PathType Leaf)) {
            $nativeDoviSupported = Test-NativeDoviHelper $doviHelper
        }
        if (Test-Cancelled) { exit 0 }
        if (!$nativeDoviSupported) { throw 'Experimental Dolby Vision P8.1 requires the verified native sender and sibling DLL. No stream started; saved profile unchanged.' }
    }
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
    if ($serial) {
        # USB forwards point at loopback; IMU comes from the physical phone.
        # Reject any supplied IP that conflicts with the exact ADB device.
        $selectedWifi = $null
        if ($serial -match '^(\d+\.\d+\.\d+\.\d+):\d+$') {
            $selectedWifi=Confirm-IPv4 $matches[1]
        } else {
            $reply = Invoke-SessionAdb $adb @('-s', $serial, 'shell', 'ip -4 addr show wlan0') -TimeoutMs 2500
            if ($reply.Cancelled) { exit 0 }
            if ($reply.Code -eq 0) { $selectedWifi=Get-AdbWifiAddress $reply.Lines }
        }
        if (!$selectedWifi) { throw 'Selected ADB phone Wi-Fi IPv4 is unavailable or ambiguous. No IMU/video session started.' }
        if ($PhoneAddress -and (Confirm-IPv4 $PhoneAddress) -ne $selectedWifi) {
            throw 'Selected ADB phone Wi-Fi IPv4 does not match the requested phone address. No mixed IMU/video session started.'
        }
        $PhoneAddress=$selectedWifi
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
    if ($isWindowsHost) {
        $renderCapModule=Join-Path $root 'SteamVR_Render_Cap.ps1'
        if (!(Test-Path -LiteralPath $renderCapModule -PathType Leaf)) { throw 'SteamVR render ceiling helper missing; no uncapped stream started.' }
        . $renderCapModule
    }
    $sessionPrerequisites = {
    if ($isWindowsHost) { Prepare-VrfusionRenderCapLease }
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

    if ($isWindowsHost) {
        $renderCapLease=Start-VrfusionRenderCapLease $phoneEyeCap
        if (Test-Cancelled) { exit 0 }
        if (!$renderCapLease) { throw 'SteamVR render recommendation ceiling not established.' }
    }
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

    }
    $sessionPrerequisitesStarted = $false

    $streamCodec = 'h264'
    $streamBitrate = 20
    $maxStreamFps = 120.0
    $cfgPath = Join-Path $root 'vrfusion_stream_cfg.json'
    if (Test-Path -LiteralPath $cfgPath) {
        try {
            $cfg = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json
            if ($cfg.codec -in @('h264','hevc','hevc10','hevc_hdr10','hevc_hlg','hevc_hdr10plus','hevc_dovi_p81')) { $streamCodec = [string]$cfg.codec }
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
    elseif ($isDoviRequested) { $streamCodec = 'hevc_dovi_p81' }
    $colorMode = $streamCodec
    $requestedColorMode = $colorMode
    $streamCodec = if ($colorMode -eq 'h264') { 'h264' } else { 'hevc' }
    $pixelArgs = @('-pix_fmt','yuv420p','-sws_flags','fast_bilinear')
    $colorFilter = $null
    $inputColorArgs = @()
    $encoderColorArgs = @()
    $videoBsf = 'dump_extra=freq=keyframe'
    if ($colorMode -in @('hevc10','hevc_hdr10','hevc_hlg')) {
        $pixelArgs = @('-pix_fmt','p010le','-sws_flags','fast_bilinear')
        $encoderColorArgs = @('-profile:v','main10')
        if ($colorMode -eq 'hevc10') {
            $colorFilter = 'scale=out_color_matrix=bt709:out_range=tv,format=p010le'
            $encoderColorArgs += @('-color_primaries','bt709','-color_trc','iec61966-2-1','-colorspace','bt709','-color_range','tv')
            $videoBsf = 'hevc_metadata=colour_primaries=1:transfer_characteristics=13:matrix_coefficients=1:video_full_range_flag=0,dump_extra=freq=keyframe'
        } else {
            $transfer = if ($colorMode -eq 'hevc_hdr10') { 'smpte2084' } else { 'arib-std-b67' }
            # SteamVR supplies SDR RGBA8: convert sRGB to BT.2020 PQ/HLG, never just relabel SDR.
            # 203-nit nominal SDR white; the conversion cannot restore clipped native HDR detail.
            $colorFilter = "format=gbrp,zscale=pin=709:tin=iec61966-2-1:min=gbr:rin=full:p=2020:t=${transfer}:m=2020_ncl:r=limited:npl=203,format=p010le"
            $encoderColorArgs += @('-color_primaries','bt2020','-color_trc',$transfer,'-colorspace','bt2020nc','-color_range','tv')
            if ($colorMode -eq 'hevc_hdr10') {
                $inputColorArgs = @('-mastering_display','G(8500,39850)B(6550,2300)R(35400,14600)WP(15635,16450)L(2030000,1)','-content_light','203,203')
            }
        }
    }
    if ($PSBoundParameters.ContainsKey('OutputFps')) { $maxStreamFps = $OutputFps }
    if ($PSBoundParameters.ContainsKey('BitrateMbps')) { $streamBitrate = $BitrateMbps }
    if ($PSBoundParameters.ContainsKey('SourceFps')) { $inputFps = $SourceFps }
    # Start with the requested ceiling without the experimental cap. If the
    # capability guard falls back to SDR, the original ceiling still applies.
    $fpsCeiling = Get-StreamFpsCeiling 'hevc' $inputFps $maxStreamFps
    $refreshState = @{ Rate = (Get-InitialStreamFps $fpsCeiling $null); Pending = $null; Count = 0; ConfirmedHz = $null; PendingHz = $null; HzCount = 0 }
    $refreshProbe = New-RefreshProbe $statusAddress $statusPort
    # Phone service/display may take time to report its real refresh. Retry
    # boundedly even if a legacy/incomplete STAT arrives. An unconfirmed
    # 60-Hz phone must never receive a startup 120-FPS burst while its
    # decoder is still initializing. Stop remains cooperative throughout.
    $initial = $null
    $displayDimensions = $null
    $initialClock = [Diagnostics.Stopwatch]::StartNew()
    while (!(Test-Cancelled) -and $initialClock.ElapsedMilliseconds -lt 2000) {
        $sample = Poll-DisplayRefresh $refreshProbe
        if ($null -ne $sample) {
            if ($sample.StatusReceived) { $initial = $sample }
            if ($sample.Dimensions) { $displayDimensions = $sample.Dimensions }
            Assert-PhoneDecoderMode $colorMode $initial.Hdr
            if ($null -ne $sample.Hz) {
                $refreshState.Rate = Get-InitialStreamFps $fpsCeiling $sample.Hz
                $refreshState.ConfirmedHz = [double]$sample.Hz
                if (!$isWindowsHost -or $displayDimensions) { break }
            }
        }
        Start-Sleep -Milliseconds 25
    }
    if (Test-Cancelled) { exit 0 }
    $phoneEyeCap=Get-SquareEyeCap $displayDimensions
    if ($isWindowsHost -and $null -eq $phoneEyeCap -and $serial) {
        # Old APK: exact selected ADB device only, no implicit network/other
        # phone. Read physical and any narrower Android display override.
        $displayReply=Invoke-SessionAdb $adb @('-s',$serial,'shell','wm size') -TimeoutMs 2000
        if (Test-Cancelled) { exit 0 }
        if ($displayReply.Code -eq 0) { $phoneEyeCap=Get-AdbDisplayCap $displayReply.Lines }
        if ($null -ne $phoneEyeCap) { Write-Host "Legacy phone display dimensions verified through selected ADB; ceiling $phoneEyeCap px per eye." }
    }
    if ($isWindowsHost -and $null -eq $phoneEyeCap) {
        throw 'Selected phone display dimensions unavailable. Update VRFusion on the phone or connect the exact ADB device; no uncapped SteamVR stream started.'
    }
    if ($phoneEyeCap) { Write-Host "Selected phone physical stereo square ceiling: $phoneEyeCap px per eye; transport unchanged." }
    if ($null -eq $refreshState.ConfirmedHz) {
        Write-Host ("Phone refresh not confirmed; starting at conservative {0} FPS until measured." -f (Format-FrameRate $refreshState.Rate))
    }
    # Do not silently substitute or send a codec explicitly rejected by the
    # phone. Older firmware omitting the new fields retains existing behavior.
    Assert-PhoneDecoderMode $colorMode $initial.Hdr
    if ($colorMode -eq 'hevc_dovi_p81') {
        if (!$nativeDoviSupported -or !(Test-PhoneDolbyP81 $refreshState.Rate $refreshState.ConfirmedHz $initial.Hdr)) {
            throw 'Phone does not confirm Dolby Vision display and exact hardware P8.1 decoder at the selected 2160x1080 rate. No Dolby Vision stream started.'
        }
        if ($streamBitrate -lt 5 -or $streamBitrate -gt 150) { throw 'Dolby Vision P8.1 requires bounded 5-150 Mbps bitrate, not CQP.' }
    } elseif (!(Test-PhoneColorMode $colorMode $initial.Hdr)) {
        if ($colorMode -eq 'hevc_hdr10plus') {
            throw 'Phone does not confirm HDR10+ display, Main10 and HDR10+ decode support. Choose another color mode; saved profile unchanged.'
        }
        if (Test-VerifiedUnsupportedDecoder 'hevc' $initial.Hdr) {
            throw "Phone does not confirm $colorMode and explicitly rejects HEVC SDR fallback at 2160x1080. Choose a supported codec in Control Center; saved profile unchanged."
        }
        Write-Warning "Phone does not confirm support for $colorMode; using HEVC SDR for this session. Saved profile unchanged."
        $colorMode = 'hevc'; $streamCodec = 'hevc'; $colorFilter = $null
        $pixelArgs = @('-pix_fmt','yuv420p','-sws_flags','fast_bilinear')
        $inputColorArgs = @(); $encoderColorArgs = @(); $videoBsf = 'dump_extra=freq=keyframe'
    }
    if (!$isDoviRequested) {
        . $sessionPrerequisites
        $sessionPrerequisitesStarted = $true
    }
    $hdrRuntime = $null
    if ($colorMode -eq 'hevc_hdr10plus') {
        if ($ExperimentalFrameMarker) { throw 'Experimental HDR10+ and experimental frame markers cannot be combined.' }
        $hdrTarget = [uri]$target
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
    $nativeHelper = Join-Path $root 'tools/native_nvenc/vrfusion_gpu_consumer.exe'
    $nativeAvailable = $isWindowsHost -and (Test-Path -LiteralPath $nativeHelper -PathType Leaf)
    $phoneIntentKnown = ($initial.Hdr.HdrIntentFieldsPresent -eq $true)
    $phoneDoviIntentKnown = ($initial.Hdr.DoviIntentFieldsPresent -eq $true)
    $nativeH264Supported = $false
    $h264PhoneConfirmed = ($initial.Hdr.H264Decode -eq $true)
    if ($requestedColorMode -eq 'h264' -and !$ExperimentalFrameMarker -and $inputFps -eq 120) {
        if ($nativeAvailable) { $nativeH264Supported = Test-NativeH264Helper $nativeHelper }
        if (Test-Cancelled) { exit 0 }
        if (!$nativeH264Supported) { Write-Warning 'Native GPU H264 capability not confirmed by the installed helper; using compatible FFmpeg H264.' }
    }
    $native10Mode = Get-Native10Mode $colorMode
    $native10Supported = $false
    # $colorMode is validated above; an unconfirmed HDR request that fell back
    # to SDR never re-enters a native HDR mode.
    if ($native10Mode -and !$ExperimentalFrameMarker -and $inputFps -eq 120) {
        if ($nativeAvailable) { $native10Supported = Test-Native10BitHelper $nativeHelper }
        if (Test-Cancelled) { exit 0 }
        if (!$native10Supported) { Write-Warning "Native GPU $colorMode capability not confirmed by the installed helper; using compatible FFmpeg Main10." }
    }
    $nativeHdr10PlusSupported = $false
    if ($colorMode -eq 'hevc_hdr10plus') {
        if ($nativeAvailable -and $inputFps -eq 120) {
            $nativeHdr10PlusSupported = Test-NativeHdr10PlusHelper $nativeHelper
        }
        if (Test-Cancelled) { exit 0 }
        $fpsCeiling = Get-StreamFpsCeiling $colorMode $inputFps $maxStreamFps $nativeHdr10PlusSupported
        $refreshState.Rate = [Math]::Min($fpsCeiling, [double]$refreshState.Rate)
        if ($nativeHdr10PlusSupported) {
            Write-Host 'Experimental HDR10+: native GPU SDR-to-PQ conversion and sampled per-picture dynamic metadata.'
        } else {
            Write-Warning 'Native GPU HDR10+ capability unavailable; using experimental raw HDR10+ helper at up to 60 FPS.'
        }
    }
    $nativeFailed = $false
    $nativeMissingLogged = $false
    $nativeTarget = [uri]$target
    Write-Host 'Square stereo (2160x1080) requires the matching SteamVR driver. If no video arrives after an update, restart SteamVR.'
    while (!(Test-Cancelled)) {
        if ($colorMode -eq 'hevc_hdr10plus' -and $nativeFailed) {
            $fpsCeiling = Get-StreamFpsCeiling $colorMode $inputFps $maxStreamFps
            $refreshState.Rate = [Math]::Min($fpsCeiling, [double]$refreshState.Rate)
            $refreshState.Pending = $null; $refreshState.Count = 0
        }
        Update-ImuSession $imuSession
        if ($renderCapLease) { Test-VrfusionRenderCapLease $renderCapLease }
        $reply = Poll-DisplayRefresh $refreshProbe
        if ($null -ne $reply) {
            $newEyeCap=Get-SquareEyeCap $reply.Dimensions
            if ($renderCapLease -and $newEyeCap -and $newEyeCap -lt $renderCapLease.Cap) { throw 'Phone display resolution decreased; restart the session to establish the smaller SteamVR ceiling.' }
            Assert-PhoneDecoderMode $colorMode $reply.Hdr
            if ($reply.Hdr.H264Decode -eq $true) { $h264PhoneConfirmed = $true }
            if ($reply.Hdr.HdrIntentFieldsPresent) { $phoneIntentKnown = $true }
            if ($reply.Hdr.DoviIntentFieldsPresent) { $phoneDoviIntentKnown = $true }
        }
        $null = Update-RefreshRate $refreshState $reply $fpsCeiling
        # A previous owned encoder has been fully stopped by this point.
        # Set the validated mode before any replacement encoder can connect;
        # HDR10+ may need fresh intent for each new TCP peer/rate restart.
        Close-RefreshProbe $refreshProbe
        $doviConfig = $null
        $doviAckRate = $refreshState.Rate
        if ($colorMode -eq 'hevc_dovi_p81') {
            $doviConfig = Get-NativeDoviConfig $nativeHelper $refreshState.Rate $streamBitrate
            if (Test-Cancelled) { exit 0 }
        }
        $intentReply = Invoke-PhoneCodecIntent $statusAddress $statusPort $colorMode $phoneIntentKnown $phoneDoviIntentKnown $doviConfig $refreshState.Rate
        if (Test-Cancelled) { exit 0 }
        if ($null -ne $intentReply) {
            Assert-PhoneDecoderMode $colorMode $intentReply.Hdr
            if ($intentReply.Hdr.H264Decode -eq $true) { $h264PhoneConfirmed = $true }
            if ($intentReply.Hdr.HdrIntentFieldsPresent) { $phoneIntentKnown = $true }
            if ($intentReply.Hdr.DoviIntentFieldsPresent) { $phoneDoviIntentKnown = $true }
            $null = Update-RefreshRate $refreshState $intentReply $fpsCeiling
        }
        if ($colorMode -eq 'hevc_dovi_p81') {
            # The ACK is a fresh status sample; never start at a higher rate
            # than its actual display, or accept a stale decoder capability.
            if ($null -eq $intentReply.Hz) { throw 'Phone refresh unavailable in Dolby Vision P8.1 acknowledgement.' }
            $ackRate = Get-InitialStreamFps $fpsCeiling $intentReply.Hz
            if (!(Test-PhoneDolbyP81 $ackRate $intentReply.Hz $intentReply.Hdr)) { throw 'Phone does not confirm the requested Dolby Vision P8.1 rate.' }
            $refreshState.ConfirmedHz = [double]$intentReply.Hz
            $refreshState.Rate = $ackRate
            # If a refreshed display changed the selected rate during the ACK,
            # renegotiate its exact new record before opening the TCP peer.
            if ($refreshState.Rate -ne $doviAckRate) { continue }
            if (!$sessionPrerequisitesStarted) {
                . $sessionPrerequisites
                $sessionPrerequisitesStarted = $true
                continue
            }
        }
        $streamFps = $refreshState.Rate
        $nativeCompatible = Test-NativeStreamMode $requestedColorMode $inputFps $streamFps $refreshState.ConfirmedHz ([bool]$ExperimentalFrameMarker) ($nativeH264Supported -and $h264PhoneConfirmed) $native10Supported $nativeHdr10PlusSupported $nativeDoviSupported
        $useNative = $nativeAvailable -and !$nativeFailed -and $nativeCompatible
        if ($colorMode -eq 'hevc_dovi_p81' -and !$useNative) { throw 'Native Dolby Vision P8.1 path unavailable; no SDR or HEVC fallback allowed.' }
        if ($nativeCompatible -and !$nativeAvailable -and !$nativeMissingLogged) {
            Write-Warning 'Native GPU HEVC helper unavailable; using compatible FFmpeg raw stream.'
            $nativeMissingLogged = $true
        }
        if ($colorMode -eq 'hevc_hdr10plus' -and !$useNative) {
            # Legacy/unknown refresh and unsupported helpers must never feed
            # raw HDR10+ faster than the validated 60-FPS software path.
            $streamFps = [Math]::Min(60.0, [double]$streamFps)
            if (!$hdrRuntime) { $hdrRuntime = Get-Hdr10PlusRuntime $root }
            if (Test-Cancelled) { exit 0 }
            Write-Host 'Experimental raw HDR10+: SDR converted to PQ and measured sampled dynamic metadata, capped at 60 FPS.'
        }
        $rateText = Format-FrameRate $streamFps
        $sourceText = Format-FrameRate $inputFps
        $filterParts = @()
        if ($inputFps -ne $streamFps) { $filterParts += "fps=$rateText" }
        if ($colorFilter) { $filterParts += $colorFilter }
        $fpsArgs = if ($filterParts.Count -gt 0) { @('-vf', ($filterParts -join ',')) } else { @('-r', $rateText) }
        $gop = [Math]::Max(1, [int][Math]::Round($streamFps / 4))
        $ffArgs = @(
            '-hide_banner', '-nostdin', '-nostats', '-progress', $progressPipe,
            '-f', 'rawvideo', '-pixel_format', 'rgba', '-video_size', '2160x1080',
            '-framerate', $sourceText
        ) + $inputColorArgs + @('-i', '\\.\pipe\vrfusion_stream_sbs2160') + $pixelArgs + @(
            '-c:v', "$($streamCodec)_nvenc",
            '-preset', 'p1', '-tune', 'ull', '-zerolatency', '1'
        ) + $encoderColorArgs + $fpsArgs + $rateArgs + @('-g', [string]$gop, '-forced-idr', '1', '-bsf:v', $videoBsf) + $outputArgs
        if ($useNative) {
            Write-Host "Starting native GPU $colorMode stream to $target ($sourceText FPS source -> $rateText FPS output, $streamBitrate Mbps setting)."
        } else {
            Write-Host "Starting NVENC stream ($colorMode) to $target ($sourceText FPS source -> $rateText FPS output)."
        }
        $psi = [Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $ffmpeg
        $psi.Arguments = $ffArgs -join ' '
        if ($useNative) {
            # Native owns only this process and its shared ring claim. Never
            # run the raw pipe encoder concurrently with this consumer.
            $streamStopFile = Join-Path ([IO.Path]::GetTempPath()) ("vrfusion-native-stream-{0}.stop" -f [Guid]::NewGuid().ToString('N'))
            $nativeArgs = @('--host', $nativeTarget.Host, '--port', [string]$nativeTarget.Port,
                '--fps', $rateText, '--bitrate', [string]$streamBitrate, '--stop-file', $streamStopFile)
            # Keep the original argument list for HEVC, including older
            # installed native helpers. AVC is passed only after the probe.
            if ($requestedColorMode -eq 'h264') { $nativeArgs += @('--codec', 'h264') }
            if ($native10Supported -and $native10Mode) { $nativeArgs += @('--hdr', $native10Mode) }
            if ($colorMode -eq 'hevc_hdr10plus') { $nativeArgs += @('--hdr', 'hdr10plus') }
            if ($colorMode -eq 'hevc_dovi_p81') { $nativeArgs += @('--hdr', 'dovi_p81') }
            $psi.FileName = $nativeHelper
            $psi.Arguments = ($nativeArgs | ForEach-Object {
                '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
            }) -join ' '
        } elseif ($colorMode -eq 'hevc_hdr10plus') {
            # A fresh stop-file per helper ensures planned FPS changes cannot
            # accidentally stop the next process or accept a stale stop token.
            $streamStopFile = Join-Path ([IO.Path]::GetTempPath()) ("vrfusion-hdr10plus-{0}.stop" -f [Guid]::NewGuid().ToString('N'))
            $helperArgs = @($hdrRuntime.Helper, '--ffmpeg', $ffmpeg, '--input', '\\.\pipe\vrfusion_stream_sbs2160',
                '--width', '2160', '--height', '1080', '--source-fps', $sourceText, '--fps', $rateText,
                '--bitrate', [string]$streamBitrate, '--host', $hdrTarget.Host,
                '--port', [string]$hdrTarget.Port, '--stop-file', $streamStopFile)
            $psi.FileName = $hdrRuntime.Python
            # Quote each native argument; paths may contain spaces, and this
            # works with Windows PowerShell 5.1 without invoking any shell.
            $psi.Arguments = ($helperArgs | ForEach-Object {
                '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
            }) -join ' '
        }
        $psi.WorkingDirectory = $root
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.CreateNoWindow = $true

        if (!$imuSession) {
            $imuSession=New-ImuSession $PhoneAddress
            Bind-ImuSession $imuSession
            if (Test-Cancelled) { exit 0 }
            if (!$imuSession.Bound) { throw 'Selected phone IMU binding was not established.' }
        } else { Update-ImuSession $imuSession }
        try { $ffmpegProcess = [Diagnostics.Process]::Start($psi) }
        catch {
            if (!$useNative -or $colorMode -eq 'hevc_dovi_p81') { throw }
            $fallbackName = if ($colorMode -eq 'hevc_hdr10plus') { 'raw HDR10+ helper (up to 60 FPS)' } else { 'FFmpeg' }
            Write-Warning "Native GPU $colorMode could not start: $_. Falling back to $fallbackName for this session."
            $nativeFailed = $true
            if ($streamStopFile) { [IO.File]::Delete($streamStopFile); $streamStopFile = $null }
            continue
        }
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
        $nativeActive = $false
        $nativeStartupTimeout = $false
        $nativeStartupClock = [Diagnostics.Stopwatch]::StartNew()
        $doviReceiverActive = $false
        $doviReceiverLastAck = $null
        while (!(Test-Cancelled) -and (!$ffmpegProcess.HasExited -or $outLine -or $errLine -or ($markerTask -and !$markerTask.IsCompleted))) {
            if ($markerTask -and $markerTask.IsFaulted) { break }
            # Drain both pipes without blocking on an encoder awaiting its input.
            if ($outLine -and $outLine.IsCompleted) {
                $line = $outLine.GetAwaiter().GetResult()
                $outLine = if ($null -ne $line) { $ffmpegProcess.StandardOutput.ReadLineAsync() }
                if ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_ACTIVE(?:\s|$)') {
                    $nativeActive = $true; Write-Host "Native GPU $colorMode active."
                } elseif ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_PROGRESS\b.*\bfps=([0-9.]+)(?:\s|$)') {
                    [Console]::Write(([char]13 + "[VR native] FPS: $($matches[1])    "))
                } elseif ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_FAILED') { $lastError = $line }
                elseif (!$useNative -and $line -match '^fps=([\d.]+)\s*$') { [Console]::Write(([char]13 + "[VR] FPS: $($matches[1])    ")) }
            }
            if ($errLine -and $errLine.IsCompleted) {
                $line = $errLine.GetAwaiter().GetResult()
                $errLine = if ($null -ne $line) { $ffmpegProcess.StandardError.ReadLineAsync() }
                if ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_ACTIVE(?:\s|$)') {
                    $nativeActive = $true; Write-Host "Native GPU $colorMode active."
                } elseif ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_PROGRESS\b.*\bfps=([0-9.]+)(?:\s|$)') {
                    [Console]::Write(([char]13 + "[VR native] FPS: $($matches[1])    "))
                } elseif ($hdrRuntime -and $line -match '^HDR10PLUS frames=[0-9]+ fps=([0-9.]+)\s') {
                    [Console]::Write(([char]13 + "[VR] FPS: $($matches[1])    "))
                } elseif ($ExperimentalFrameMarker -and $line -match '^fps=([\d.]+)\s*$') {
                    [Console]::Write(([char]13 + "[VR] FPS: $($matches[1])    "))
                } elseif ($line -and (!$ExperimentalFrameMarker -or $line -notmatch '^(frame|fps|stream_\d+_\d+_q|bitrate|total_size|out_time(_us|_ms)?|dup_frames|drop_frames|speed|progress)=')) {
                    $lastError = $line
                }
            }
            if ($useNative -and !$nativeActive -and !$ffmpegProcess.HasExited -and $nativeStartupClock.ElapsedMilliseconds -ge 12000) {
                if ($colorMode -eq 'hevc_dovi_p81') { throw 'Native Dolby Vision P8.1 did not activate. No fallback allowed.' }
                $fallbackName = if ($colorMode -eq 'hevc_hdr10plus') { 'raw HDR10+ helper (up to 60 FPS)' } else { 'FFmpeg' }
                Write-Warning "Native GPU $colorMode did not activate within 12 seconds. Falling back to $fallbackName for this session."
                $nativeFailed = $true; $nativeStartupTimeout = $true
                break
            }
            Update-ImuSession $imuSession
            if ($renderCapLease) { Test-VrfusionRenderCapLease $renderCapLease }
            $reply = Poll-DisplayRefresh $refreshProbe
            $newEyeCap=Get-SquareEyeCap $reply.Dimensions
            if ($renderCapLease -and $newEyeCap -and $newEyeCap -lt $renderCapLease.Cap) { throw 'Phone display resolution decreased; restart the session to establish the smaller SteamVR ceiling.' }
            # A late explicit negative must not continue an unsupported
            # stream; cleanup closes only the owned child/forwards. Missing
            # legacy data and transient timeouts are not explicit negatives.
            if ($null -ne $reply) {
                Assert-PhoneDecoderMode $colorMode $reply.Hdr
                if ($reply.Hdr.H264Decode -eq $true) { $h264PhoneConfirmed = $true }
                if ($reply.Hdr.HdrIntentFieldsPresent) { $phoneIntentKnown = $true }
                if ($reply.Hdr.DoviIntentFieldsPresent) { $phoneDoviIntentKnown = $true }
            }
            if ($colorMode -eq 'hevc_dovi_p81') {
                if ($reply -and $reply.StatusReceived) {
                    if (Test-PhoneCodecIntentAck $colorMode $reply.Hdr $true $true) {
                        if ($reply.Hdr.DoviP81Level -ne $doviConfig.Level) { throw 'Phone changed Dolby Vision P8.1 decoder level during streaming.' }
                        if ($reply.Hdr.DoviP81Active -eq $true) {
                            if (!$doviReceiverActive) { Write-Host 'Phone Dolby Vision P8.1 hardware decoder active.' }
                            $doviReceiverActive = $true
                            $doviReceiverLastAck = $nativeStartupClock.ElapsedMilliseconds
                        } elseif ($doviReceiverActive -and $reply.Hdr.DoviP81Active -eq $false) { throw 'Phone Dolby Vision P8.1 decoder stopped unexpectedly.' }
                    } elseif ($reply.Hdr.DoviIntentFieldsPresent) { throw 'Phone revoked Dolby Vision P8.1 intent during streaming.' }
                }
                if (!$doviReceiverActive -and $nativeStartupClock.ElapsedMilliseconds -ge 18000) { throw 'Phone Dolby Vision P8.1 hardware decoder did not activate within 18 seconds; stopping without fallback.' }
                if ($doviReceiverActive -and $nativeStartupClock.ElapsedMilliseconds - $doviReceiverLastAck -ge 8000) { throw 'Phone Dolby Vision P8.1 active decoder status became stale; stopping without fallback.' }
            }
            $rateChanged = Update-RefreshRate $refreshState $reply $fpsCeiling
            $wantNative = $nativeAvailable -and !$nativeFailed -and (Test-NativeStreamMode $requestedColorMode $inputFps $refreshState.Rate $refreshState.ConfirmedHz ([bool]$ExperimentalFrameMarker) ($nativeH264Supported -and $h264PhoneConfirmed) $native10Supported $nativeHdr10PlusSupported $nativeDoviSupported)
            # Even with an unchanged capped output rate, confirmed actual Hz
            # may enter/leave the compatible range. Switch only the
            # owned encoder; never restart the phone or SteamVR. An already
            # exited native helper is an unplanned failure, not a rate switch.
            if (($rateChanged -or ($useNative -ne $wantNative)) -and !($useNative -and $ffmpegProcess.HasExited)) {
                [Console]::WriteLine()
                Write-Host ("Display refresh/stream path changed: {0} -> {1} FPS. Switching only NVENC." -f $rateText, (Format-FrameRate $refreshState.Rate))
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
        if ($nativeStartupTimeout) {
            Stop-StreamProcess $ffmpegProcess $streamStopFile
        } elseif ($plannedRateChange) {
            # Disconnect the old raw pipe reader and TCP stream before a fresh
            # encoder connects; keep SteamVR, ADB, the phone app and overlays.
            Stop-StreamProcess $ffmpegProcess $streamStopFile
        } elseif ($markerTask -and $markerTask.IsFaulted) {
            Write-Warning "Experimental frame marker: $($markerTask.Exception.GetBaseException().Message)"
            Stop-OwnedProcess $ffmpegProcess
        } else {
            if ($useNative) {
                if ($colorMode -eq 'hevc_dovi_p81') { throw "Native Dolby Vision P8.1 exited ($($ffmpegProcess.ExitCode)): $lastError. No fallback allowed." }
                # Unexpected exit (including 0) is not retried blindly. The
                # driver releases direct mode and raw FFmpeg remains supported.
                $fallbackName = if ($colorMode -eq 'hevc_hdr10plus') { 'raw HDR10+ helper (up to 60 FPS)' } else { 'FFmpeg' }
                Write-Warning "Native GPU $colorMode exited ($($ffmpegProcess.ExitCode)): $lastError. Falling back to $fallbackName for this session."
                $nativeFailed = $true
            } elseif ($ffmpegProcess.ExitCode -ne 0) {
                $encoderName = if ($hdrRuntime) { 'HDR10+ helper' } else { 'FFmpeg' }
                Write-Warning "$encoderName exited ($($ffmpegProcess.ExitCode)): $lastError"
            }
            Stop-StreamProcess $ffmpegProcess $streamStopFile
        }
        $streamStopFile = $null
        $ffmpegProcess = $null
        if (!$plannedRateChange -and !$useNative) { Wait-Session 1000 }
    }
} catch {
    Write-Error $_ -ErrorAction Continue
    $result = 1
} finally {
    if ($owned) {
        Close-RefreshProbe $refreshProbe
        if ($markerSocket) { $markerSocket.Dispose() }
        try { Stop-StreamProcess $ffmpegProcess $streamStopFile } catch { Write-Warning $_; $result = 1 }
        try { Stop-ImuSession $imuSession } catch { Write-Warning $_; $result = 1 }
        $imuSession=$null
        try { if ($renderCapLease) { Stop-VrfusionRenderCapLease $renderCapLease } } catch { Write-Warning "SteamVR render ceiling restore pending: $_"; $result = 1 }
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
