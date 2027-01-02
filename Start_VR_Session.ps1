param(
    [switch]$Stop,
    [switch]$CheckSetup,
    [switch]$ResolveUi,
    [switch]$OpenUi,
    [string]$PhoneAddress = $env:VRFUSION_PHONE_IP,
    [string]$PcAddress = $env:VRFUSION_PC_IP,
    [string]$AdbSerial = $env:VRFUSION_ADB_SERIAL,
    [switch]$DirectLan,
    [switch]$ExclusivePrimary,
    [ValidateSet('h264', 'hevc', 'hevc10', 'hevc_hdr10', 'hevc_hlg', 'hevc_hdr10plus', 'hevc_dovi_p81')][string]$Codec,
    [ValidateScript({ $_ -ge 1 -and $_ -le 240 })][double]$OutputFps,
    [ValidateScript({ $_ -eq 0 -or ($_ -ge 5 -and $_ -le 150) })][int]$BitrateMbps,
    [ValidateRange(1, 240)][int]$SourceFps,
    [switch]$ExperimentalFrameMarker,
    [ValidateRange(0,40)][int]$ExperimentalSdrContrastPercent=0,
    [switch]$ExperimentalCenterQp,
    [switch]$ExperimentalHdrPip,
    [ValidateRange(0,3)][int]$ViewMenuSlot,
    [switch]$ViewMenuReadingLock,
    [string]$CompanionSerial,
    [string]$AudioPlaybackEndpoint,
    [switch]$AudioMic,
    [string]$AudioMicRenderEndpoint,
    [switch]$AudioCaptureClockEvidence,
    [switch]$AudioRenderClockEvidence
)

$ErrorActionPreference = 'Stop'
if ($CheckSetup -and ($Stop -or $ResolveUi -or $OpenUi)) { throw 'Choose -CheckSetup without -Stop, -ResolveUi or -OpenUi.' }
$viewMenuRequested=$PSBoundParameters.ContainsKey('ViewMenuSlot')
$companionRequested=$PSBoundParameters.ContainsKey('CompanionSerial')
if($ExclusivePrimary -and (!$AdbSerial -or $AdbSerial -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}\z' -or
    $Stop -or $ResolveUi -or $OpenUi -or $DirectLan -or $companionRequested -or $viewMenuRequested -or
    $AudioPlaybackEndpoint -or $AudioMic -or $AudioMicRenderEndpoint -or $AudioCaptureClockEvidence -or $AudioRenderClockEvidence -or
    $ExperimentalFrameMarker -or $ExperimentalCenterQp -or $ExperimentalHdrPip -or $ExperimentalSdrContrastPercent -gt 0 -or
    ($Codec -cnotin @('h264','hevc')))){
    throw 'Exclusive primary requires an explicit selected ADB phone and ordinary SDR video only.'
}
$companionChallenge=[Environment]::GetEnvironmentVariable('VRFUSION_F1_CHALLENGE','Process')
if($null -ne $companionChallenge){Remove-Item -LiteralPath Env:VRFUSION_F1_CHALLENGE -ErrorAction Stop}
if($companionRequested -and (!$viewMenuRequested -or !$AdbSerial -or $CompanionSerial -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}\z' -or $AdbSerial -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}\z' -or $CompanionSerial -ieq $AdbSerial -or $companionChallenge -cnotmatch '\A[0-9a-f]{32}\z' -or $companionChallenge -ceq '00000000000000000000000000000000')){throw 'Companion pointer needs distinct explicit ADB phones, a view-menu slot, and a fresh local challenge.'}
if(!$companionRequested){$companionChallenge=$null}
if ($ViewMenuReadingLock -and !$viewMenuRequested) { throw 'Reading lock requires an explicit view menu slot.' }
if ($viewMenuRequested -and ($Stop -or $ResolveUi -or $OpenUi -or $DirectLan -or $ExperimentalFrameMarker -or $ExperimentalCenterQp -or $ExperimentalHdrPip -or $ExperimentalSdrContrastPercent -gt 0)) { throw 'View-only menu requires a normal explicit Start and selected gamepad slot 0-3.' }
if ($ExperimentalHdrPip -and ($Stop -or $ResolveUi -or $OpenUi -or $DirectLan -or $ExperimentalFrameMarker -or $ExperimentalCenterQp -or $ExperimentalSdrContrastPercent -gt 0 -or $Codec -cne "hevc_hdr10")) {
    throw "Experimental HDR PiP requires explicit -Codec hevc_hdr10, selected phone and no other previews."
}
if ($ExperimentalCenterQp -and $ExperimentalSdrContrastPercent -gt 0) { throw 'Choose only one experimental video quality mode.' }
if (($ExperimentalSdrContrastPercent -gt 0 -or $ExperimentalCenterQp) -and ($Stop -or $ResolveUi -or $OpenUi -or $ExperimentalFrameMarker)) {
    Write-Error 'SDR contrast is an explicit native streaming request only.' -ErrorAction Continue
    exit 1
}
# One UI invocation's correlation value, never a tracker/audio lease or
# authorization. Consume it before any subprocess can inherit it.
$uiDiagnosticNonce = [Environment]::GetEnvironmentVariable('VRFUSION_UI_DIAG_NONCE','Process')
if ($null -ne $uiDiagnosticNonce) {
    Remove-Item -LiteralPath Env:VRFUSION_UI_DIAG_NONCE -ErrorAction Stop
}
if ($Stop -or $ResolveUi -or $OpenUi -or $CheckSetup -or
        $uiDiagnosticNonce -cnotmatch '\A[0-9a-f]{32}\z' -or
        $uiDiagnosticNonce -ceq '00000000000000000000000000000000') {
    $uiDiagnosticNonce = $null
}
$script:uiDiagnosticCode = 0
$exclusiveRetirementConfirmed = $false
$script:sessionPowerFence=$null
$script:sessionPowerCleanup=$false
$root = $PSScriptRoot

function Test-DirectLanRequest([string]$Address,[string]$Serial,[bool]$Audio,[bool]$OtherMode) {
    if ($Serial -or $Audio -or $OtherMode -or $Address -cnotmatch '^(?:0|[1-9][0-9]{0,2})(?:\.(?:0|[1-9][0-9]{0,2})){3}$') { return $false }
    $parsed=$null
    if (![Net.IPAddress]::TryParse($Address,[ref]$parsed) -or $parsed.ToString() -cne $Address) { return $false }
    $b=$parsed.GetAddressBytes()
    return ($b.Length -eq 4 -and ($b[0] -eq 10 -or ($b[0] -eq 172 -and $b[1] -ge 16 -and $b[1] -le 31) -or ($b[0] -eq 192 -and $b[1] -eq 168)))
}

if ($DirectLan -and !(Test-DirectLanRequest $PhoneAddress $AdbSerial ([bool]($AudioPlaybackEndpoint -or $AudioMic -or $AudioMicRenderEndpoint -or $AudioCaptureClockEvidence -or $AudioRenderClockEvidence)) ([bool]($Stop -or $ResolveUi -or $OpenUi -or $ExperimentalFrameMarker -or $ExperimentalSdrContrastPercent -gt 0 -or $ExperimentalCenterQp -or $ExperimentalHdrPip)))) {
    Write-Error 'LAN-only Start requires a private IPv4 phone address and no ADB, phone audio or experimental mode.' -ErrorAction Continue
    exit 1
}

function Test-CaptureClockRequest([bool]$Enabled,[string]$Playback,[bool]$Mic,[string]$MicRender,[bool]$OtherMode) {
    return (!$Enabled -or (!$OtherMode -and ![string]::IsNullOrWhiteSpace($Playback) -and !$Mic -and !$MicRender))
}
function Test-RenderClockRequest([bool]$Enabled,[string]$Playback,[bool]$Mic,[string]$MicRender,[bool]$OtherMode) {
    return (!$Enabled -or (!$OtherMode -and !$Playback -and $Mic -and ![string]::IsNullOrWhiteSpace($MicRender)))
}
if (!(Test-RenderClockRequest ([bool]$AudioRenderClockEvidence) $AudioPlaybackEndpoint ([bool]$AudioMic) $AudioMicRenderEndpoint ([bool]($Stop -or $ResolveUi -or $OpenUi -or $AudioCaptureClockEvidence)))) {
    Write-Error 'Render clock evidence requires explicit mic render only in a tracking session.' -ErrorAction Continue
    exit 1
}
if (!(Test-CaptureClockRequest ([bool]$AudioCaptureClockEvidence) $AudioPlaybackEndpoint ([bool]$AudioMic) $AudioMicRenderEndpoint ([bool]($Stop -or $ResolveUi -or $OpenUi)))) {
    Write-Error 'Capture clock evidence requires explicit playback only in a tracking session.' -ErrorAction Continue
    exit 1
}

# The saved profile is a small flat object. Reject ambiguous/unknown schema
# before accessing fields; do not silently consume a future profile.
function Read-StreamConfigText([string]$Text) {
    if ($Text.Length -gt 65536) { throw 'Stream config too large.' }
    $outer = [regex]::Match($Text, '\A[ \t\r\n]*\{(?<body>.*)\}[ \t\r\n]*\z', 'Singleline')
    if (!$outer.Success) { throw 'Invalid stream config.' }
    $body = $outer.Groups['body'].Value
    $pos = 0
    $seen = @{}
    $ws = '[ \t\r\n]*'
    $num = '-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?'
    $codec = '"(?:h264|hevc|hevc10|hevc_hdr10|hevc_hlg|hevc_hdr10plus|hevc_dovi_p81)"'
    $field = [regex]::new('\G'+$ws+'"(schema_version|codec|bitrate_mbps|fps)"'+$ws+':'+$ws+'('+ $num +'|'+ $codec +')'+$ws)
    if ($body -notmatch '\A[ \t\r\n]*\z') {
        while ($true) {
            $m = $field.Match($body,$pos)
            if (!$m.Success) { throw 'Invalid or unsupported stream config field.' }
            $key=$m.Groups[1].Value; $value=$m.Groups[2].Value
            if ($seen.ContainsKey($key)) { throw 'Duplicate stream config field.' }
            $seen[$key]=$true
            if (($key -ceq 'schema_version' -and $value -cne '1') -or
                ($key -ceq 'codec' -and !$value.StartsWith('"')) -or
                ($key -cne 'codec' -and $value.StartsWith('"'))) { throw 'Unsupported stream config schema or field.' }
            $pos=$m.Index+$m.Length
            if ($pos -eq $body.Length) { break }
            if ($body[$pos] -ne ',') { throw 'Invalid stream config separator.' }
            $pos++
        }
    }
    return ($Text | ConvertFrom-Json -ErrorAction Stop)
}

function Test-StreamBitrateValue($Value) {
    return ($Value -is [int] -or $Value -is [long]) -and ($Value -eq 0 -or ($Value -ge 5 -and $Value -le 150))
}

function Test-L4Request([string]$Mode,[double]$SourceRate,[bool]$OtherPreview) {
    return $Mode -ceq 'hevc_hdr10' -and $SourceRate -eq 120 -and !$OtherPreview
}

function Test-SdrContrastRequest([int]$Strength,[string]$Mode,[double]$Fps,[int]$Bitrate,[int]$SourceRate,[bool]$FrameMarker) {
    return ($Strength -ge 1 -and $Strength -le 40 -and $Mode -cin @('h264','hevc') -and
        $Fps -ge 1 -and $Fps -le 60 -and $Bitrate -ge 5 -and $Bitrate -le 150 -and
        $SourceRate -eq 120 -and !$FrameMarker)
}

function Confirm-IPv4([string]$Address) {
    $parsed = $null
    if ($Address -cnotmatch '^(?:0|[1-9][0-9]{0,2})(?:\.(?:0|[1-9][0-9]{0,2})){3}$' -or
        ![Net.IPAddress]::TryParse($Address, [ref]$parsed) -or
        [Net.IPAddress]::IsLoopback($parsed) -or $parsed.Equals([Net.IPAddress]::Any)) {
        throw "Expected a non-loopback IPv4 address, got '$Address'."
    }
    $octets=$parsed.GetAddressBytes()
    if ($octets[0] -eq 0 -or $octets[0] -ge 224) { throw "Expected a unicast IPv4 address, got '$Address'." }
    return $parsed.ToString()
}

# Static request constraints are the same in CheckSetup and real Start.
# No live capability, route or device query is implied by passing these.
function Get-LocalSessionRequestError([string]$Mode,$Config,[bool]$ConfigFailed,$Overrides) {
    if ($PhoneAddress) {
        try { $null=Confirm-IPv4 $PhoneAddress } catch { return 'Phone address must be a non-loopback unicast IPv4 address.' }
    }
    if ($PcAddress) {
        try { $null=Confirm-IPv4 $PcAddress } catch { return 'PC address must be a non-loopback unicast IPv4 address.' }
    }
    if ($ExperimentalHdrPip) {
        $source=if ($Overrides.ContainsKey('SourceFps')) { $SourceFps } else { 120 }
        if (!$isWindowsHost -or !(Test-L4Request $Mode $source $false)) {
            return 'Experimental HDR PiP requires the verified native HEVC base HDR10 sender and 120-FPS source. No stream started.'
        }
    }
    if ($ExperimentalSdrContrastPercent -gt 0 -or $ExperimentalCenterQp) {
        $contrastMode=if ($Mode) { $Mode } else { 'h264' }
        $contrastFps=if ($Overrides.ContainsKey('OutputFps')) { $OutputFps } elseif ($Config) { $Config.fps } else { 120.0 }
        $contrastBitrate=if ($Overrides.ContainsKey('BitrateMbps')) { $BitrateMbps } elseif ($Config) { $Config.bitrate_mbps } else { 20 }
        $contrastSource=if ($Overrides.ContainsKey('SourceFps')) { $SourceFps } else { 120 }
        if ($ConfigFailed -or ($ExperimentalCenterQp -and $contrastMode -cne 'h264') -or !(Test-SdrContrastRequest $(if($ExperimentalCenterQp){1}else{$ExperimentalSdrContrastPercent}) $contrastMode $contrastFps $contrastBitrate $contrastSource ([bool]$ExperimentalFrameMarker))) {
            return 'Experimental native quality requires SDR H264/HEVC (center QP: H264 only), 1-60 FPS, 5-150 Mbps CBR and native 120-FPS source. No stream started.'
        }
    }
    if ($Mode -eq 'hevc_dovi_p81') {
        if ($ExperimentalFrameMarker -or ($Overrides.ContainsKey('SourceFps') -and $SourceFps -ne 120)) {
            return 'Dolby Vision P8.1 requires the native 120-FPS GPU source with no frame marker.'
        }
        $bitrate=20
        if ($Config -and (Test-StreamBitrateValue $Config.bitrate_mbps)) { $bitrate=[int]$Config.bitrate_mbps }
        if ($Overrides.ContainsKey('BitrateMbps')) { $bitrate=$BitrateMbps }
        if ($bitrate -lt 5 -or $bitrate -gt 150) {
            return 'Dolby Vision P8.1 requires bounded 5-150 Mbps bitrate, not CQP. No stream started; saved profile unchanged.'
        }
    }
    if ($AudioMicRenderEndpoint -and !$AudioMic) { return 'Phone microphone destination requires explicit microphone opt-in.' }
    if ($AudioPlaybackEndpoint -and $AudioMicRenderEndpoint -and $AudioPlaybackEndpoint -eq $AudioMicRenderEndpoint) {
        return 'Choose separate playback and microphone render endpoints to prevent audio feedback.'
    }
    foreach($endpoint in @($AudioPlaybackEndpoint,$AudioMicRenderEndpoint)) {
        if ($endpoint -and ($endpoint.Length -gt 512 -or $endpoint -match '[\x00-\x1f]')) { return 'Invalid explicit audio endpoint ID.' }
    }
    return $null
}

function Read-SessionStreamConfig {
    $config=$null; $failed=$false
    $path=Join-Path $root 'vrfusion_stream_cfg.json'
    if (Test-Path -LiteralPath $path -PathType Leaf) {
        try {
            if ((Get-Item -LiteralPath $path).Length -gt 65536) { throw 'Stream config too large.' }
            $config=Read-StreamConfigText ([IO.File]::ReadAllText($path,[Text.UTF8Encoding]::new($false,$true)))
        } catch { $failed=$true }
    }
    return @{Config=$config;ReadFailed=$failed}
}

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

$isWindowsHost = [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT

# Shared, path-only layer: neither a helper executable nor a device is
# opened here. Normal Start still verifies live capabilities/ownership later.
function Get-LocalSessionPrerequisites([string]$Mode) {
    $checks=[Collections.Generic.List[object]]::new()
    function Add-SetupCheck([string]$Name,[bool]$Present,[bool]$Required,[string]$Missing) {
        [void]$checks.Add(@{Name=$Name;Present=$Present;Required=$Required;Missing=$Missing})
    }
    $renderModule=Join-Path $root 'SteamVR_Render_Cap.ps1'
    $audioHelper=Join-Path $root 'tools/pc_audio/vrfusion_audio_bridge.exe'
    $adb=Join-Path $root 'platform-tools/adb.exe'
    $native=Join-Path $root 'tools/native_nvenc/vrfusion_gpu_consumer.exe'
    $dovi=Join-Path $root 'tools/native_nvenc/vrfusion_dovi_live.dll'
    $audio=[bool]($AudioPlaybackEndpoint -or $AudioMic)
    $nativeOnly=($Mode -eq 'hevc_dovi_p81' -or $ExperimentalHdrPip)
    $nativeRequired=($nativeOnly -or $ExperimentalCenterQp -or $ExperimentalSdrContrastPercent -gt 0)
    $nativeMissing=if ($Mode -eq 'hevc_dovi_p81') { 'Experimental Dolby Vision P8.1 requires the verified native sender and sibling DLL. No stream started; saved profile unchanged.' }
        elseif ($ExperimentalHdrPip) { 'Experimental HDR PiP requires the verified native HEVC base HDR10 sender and 120-FPS source. No stream started.' }
        else { 'Experimental native quality helper unavailable. No fallback allowed.' }
    $adbRequired=(!$DirectLan -and ($AdbSerial -or $audio -or !$PhoneAddress -or $ExperimentalHdrPip -or $companionRequested -or $ExclusivePrimary))
    $ffmpeg=$null
    if (!$nativeOnly) {
        $ffmpeg=Join-Path $root 'ffmpeg.exe'
        if (!(Test-Path -LiteralPath $ffmpeg -PathType Leaf)) {
            $command=Get-Command 'ffmpeg.exe' -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
            $ffmpeg=if ($command) { $command.Source } else { $null }
        }
    }
    Add-SetupCheck 'ffmpeg_fallback' ([bool]$ffmpeg) (!$nativeOnly) 'FFmpeg with NVENC not found. Put ffmpeg.exe next to the launcher or on PATH.'
    Add-SetupCheck 'native_consumer' ($isWindowsHost -and (Test-Path -LiteralPath $native -PathType Leaf)) $nativeRequired $nativeMissing
    Add-SetupCheck 'dovi_dll' ($isWindowsHost -and (Test-Path -LiteralPath $dovi -PathType Leaf)) ($Mode -eq 'hevc_dovi_p81') $nativeMissing
    Add-SetupCheck 'audio_helper' ($isWindowsHost -and (Test-Path -LiteralPath $audioHelper -PathType Leaf)) $audio 'Requested PC audio requires the native Windows audio helper; no audio capture started.'
    Add-SetupCheck 'adb_helper' (!$DirectLan -and (Test-Path -LiteralPath $adb -PathType Leaf)) $adbRequired 'ADB executable missing. Connect a configured phone using platform-tools/adb.exe or select LAN-only for manual video/IMU.'
    Add-SetupCheck 'frame_marker' (Test-Path -LiteralPath (Join-Path $root 'Video_Frame_Marker.cs') -PathType Leaf) ([bool]$ExperimentalFrameMarker) 'Experimental frame marker source is missing.'
    Add-SetupCheck 'overlay' ([bool](Find-ReleaseExe 'vrfusion_overlay')) $viewMenuRequested 'View menu requires the matching VRFusion overlay executable.'
    if ($isWindowsHost) {
        Add-SetupCheck 'power_fence' (Test-Path -LiteralPath (Join-Path $root 'Session_Power_Fence.cs') -PathType Leaf) $true 'Windows session power fence source is missing.'
        Add-SetupCheck 'render_cap' (Test-Path -LiteralPath $renderModule -PathType Leaf) $true 'SteamVR render ceiling helper missing; no uncapped stream started.'
        Add-SetupCheck 'render_settings' (Test-Path -LiteralPath (Join-Path $root 'SteamVR_Render_Settings.cs') -PathType Leaf) $true 'SteamVR render ceiling settings adapter missing.'
        Add-SetupCheck 'render_watchdog' (Test-Path -LiteralPath (Join-Path $root 'SteamVR_Render_Cap_Watchdog.ps1') -PathType Leaf) $true 'SteamVR render ceiling recovery watchdog missing.'
    }
    return @{Checks=$checks.ToArray();Ffmpeg=$ffmpeg;Adb=$adb;AudioHelper=$audioHelper;RenderModule=$renderModule}
}

# Explicit local-only setup check. It exits before session mutexes, device
# discovery, native --capabilities, Add-Type, network or SteamVR startup.
if ($CheckSetup) {
    try {
        $saved=Read-SessionStreamConfig
        $earlyMode=if ($PSBoundParameters.ContainsKey('Codec')) { $Codec }
            elseif ($saved.Config) { $saved.Config.codec } else { $null }
        $mode=if ($earlyMode) { ([string]$earlyMode).ToLowerInvariant() } else { 'h264' }
        $profile=if ($saved.ReadFailed) { 'invalid_defaults' } elseif ($saved.Config) { 'saved' } else { 'defaults' }
        $setup=Get-LocalSessionPrerequisites $mode
        $requestError=Get-LocalSessionRequestError $earlyMode $saved.Config $saved.ReadFailed $PSBoundParameters
        $blocked=[bool]$requestError
        Write-Output "VRFUSION_SETUP_V1 mode=$mode profile=$profile"
        if ($requestError) { Write-Output '  request: invalid'; Write-Output "    $requestError" }
        else { Write-Output '  request: local_constraints_ok' }
        foreach($check in $setup.Checks) {
            $state=if ($check.Present) { 'present' } elseif ($check.Required) { $blocked=$true; 'missing' } else { 'optional_or_not_requested' }
            Write-Output "  $($check.Name): $state"
            if ($check.Required -and !$check.Present) { Write-Output "    $($check.Missing)" }
        }
        if ($isWindowsHost) {
            if (Test-Path -LiteralPath $setup.RenderModule -PathType Leaf) {
                try {
                    . $setup.RenderModule
                    $null=Get-RenderCapPaths
                    Write-Output '  openvr_registration: present'
                } catch {
                    $blocked=$true
                    Write-Output '  openvr_registration: missing_or_invalid (open SteamVR once or repair its runtime/config registration)'
                }
            } else {
                $blocked=$true
                Write-Output '  openvr_registration: not_checked (render helper missing)'
            }
        }
        Write-Output 'Local prerequisites only. Phone/ADB authorization, route, NVENC/decoder capabilities and the active VRFusion headset are unverified; no session started.'
        if ($blocked) { Write-Output 'VRFUSION_SETUP status=blocked'; exit 1 }
        Write-Output 'VRFUSION_SETUP status=local_ready'; exit 0
    } catch { Write-Error $_ -ErrorAction Continue; exit 1 }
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

function Wait-FileStop([string]$Path, [int]$TimeoutMs) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ([IO.File]::Exists($Path) -and $timer.ElapsedMilliseconds -lt $TimeoutMs) {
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
    $legacyRequest = $null
    # Cleanup includes independently bounded child, lease, restore and ADB
    # operations (roughly 40 seconds in the worst supported path). The UI
    # must allow this entire Stop request, not just the initial handshake.
    $stopGateTimeoutMs = 5000
    $stopAckTimeoutMs = 45000
    $stopOwnerTimeoutMs = 2000
    $stopBudgetMs = $stopGateTimeoutMs + $stopAckTimeoutMs + $stopOwnerTimeoutMs
    $stopClock = [Diagnostics.Stopwatch]::StartNew()
    function Get-StopRemaining([int]$LimitMs) {
        return [int][Math]::Max(0, [Math]::Min([long]$LimitMs, $stopBudgetMs - $stopClock.ElapsedMilliseconds))
    }
    try {
        $gateHeld = Enter-Lock $gate (Get-StopRemaining $stopGateTimeoutMs)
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
                $wait = [Threading.WaitHandle]::WaitAny([Threading.WaitHandle[]]@($stoppedEvent, $failedEvent), (Get-StopRemaining $stopAckTimeoutMs))
                if ($wait -eq 0 -and (Enter-Lock $owner (Get-StopRemaining $stopOwnerTimeoutMs))) {
                    $owner.ReleaseMutex()
                    Write-StopResult 'stopped'
                    exit 0
                }
                if ($wait -eq 1) { throw 'The VRFusion launcher could not finish cleanup. See the launcher output.' }
            } elseif (Enter-Lock $owner (Get-StopRemaining 250)) {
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
            if (Wait-FileStop $legacyRequest (Get-StopRemaining $stopAckTimeoutMs)) {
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

# Android service ownership is independent of the SteamVR driver lease.
# Tokens are opaque correlation IDs, never logged or published. The phone
# expires a launcher-owned service after 15 seconds without renewal.
function New-PhoneTrackingLease([string]$Address,[int]$Port) {
    return @{Address=$Address;Port=$Port;Token=[Guid]::NewGuid().ToString('N');Mode='Attempted';AudioRequested=$false;
        Clock=[Diagnostics.Stopwatch]::StartNew();LastAck=0L;LastAttempt=-2000L;Phase="android-start";UnknownRenewals=0;ModernAdvertised=$false;VideoIdleSupported=$false}
}

function Invoke-PhoneTrackingLeaseCommand($Lease,[ValidateSet('PC_RENEW','PC_STOP')][string]$Verb,
        [int]$TimeoutMs=700,[switch]$FinishOnStop) {
    if (!$Lease -or $Lease.Token -cnotmatch '^[0-9a-f]{32}$') { throw 'Invalid Android tracking lease.' }
    if (!$FinishOnStop -and (Test-Cancelled)) { return 'CANCELLED' }
    if (!$FinishOnStop) { Assert-SessionPowerLifetime }
    $probe=New-RefreshProbe $Lease.Address $Lease.Port "$Verb $($Lease.Token)" -RequestTimeoutMs $TimeoutMs
    $clock=[Diagnostics.Stopwatch]::StartNew()
    try {
        while ($clock.ElapsedMilliseconds -lt ($TimeoutMs+150)) {
            if (!$FinishOnStop -and (Test-Cancelled)) { return 'CANCELLED' }
            if (!$FinishOnStop) { Assert-SessionPowerLifetime }
            $reply=Poll-DisplayRefresh $probe
            if (!$FinishOnStop) { Assert-SessionPowerLifetime }
            if ($reply -and $reply.SessionReply) { $Lease.ModernAdvertised=$true; return [string]$reply.SessionReply }
            if ($reply -and $reply.StatusReceived) {
                if ($reply.PcLeaseAdvertised) { $Lease.ModernAdvertised=$true; return 'INVALID' }
                if ($Lease.ModernAdvertised) { return 'INVALID' }
                return 'LEGACY'
            }
            if ($reply -and !$probe.Client) { return 'UNKNOWN' }
            Start-Sleep -Milliseconds 20
        }
        return 'UNKNOWN'
    } finally { Close-RefreshProbe $probe }
}

function Confirm-PhoneTrackingLease($Lease) {
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while (!(Test-Cancelled) -and $clock.ElapsedMilliseconds -lt 2500) {
        $state=Invoke-PhoneTrackingLeaseCommand $Lease 'PC_RENEW'
        if ($state -eq 'CANCELLED') { return }
        if ($state -eq 'OWNED') {
            $Lease.Mode='Owned'; $Lease.LastAck=$Lease.Clock.ElapsedMilliseconds; $Lease.LastAttempt=$Lease.LastAck
            Write-Host 'Android tracking/video service owned by this PC stream; automatic stop and expiry enabled.'
            return
        }
        # Round2 PC_RENEW returns PENDING only for a running independent
        # manual tracker with no audio offer yet. A video-only launcher can
        # borrow that tracker, but an audio request needs an exact MANUAL ACK.
        if ($state -eq 'MANUAL' -or ($state -eq 'PENDING' -and !$Lease.AudioRequested)) {
            $Lease.Mode='Manual'; $Lease.LastAck=$Lease.Clock.ElapsedMilliseconds; $Lease.LastAttempt=$Lease.LastAck
            Write-Host 'Using independent manual Android tracking; stopping this PC stream will preserve that tracker.'
            return
        }
        if ($state -eq 'LEGACY') {
            if ($Lease.ModernAdvertised) { throw 'Modern Android tracker returned conflicting legacy ownership status; no video encoder started.' }
            $Lease.Mode='Legacy'
            Write-Warning 'Legacy Android client cannot prove conditional tracking ownership. Stop tracking on the phone manually or update the APK.'
            return
        }
        if ($state -cin @('STALE','EXPIRED','DENIED','INVALID','STOPPED')) {
            throw 'Selected Android tracker refused this PC ownership lease. Stop the prior tracking session or reconnect the selected phone.'
        }
        Start-Sleep -Milliseconds 100
    }
    # The initial GET_STAT below may still arrive late or identify an old APK.
    # Never start a modern stream while its ownership remains unconfirmed.
    $Lease.Mode='Unconfirmed'
}

# A legacy response is not a permanent permission to skip modern ownership.
# Once any selected-endpoint reply advertises the protocol, never downgrade it
# back to legacy or skip exact-token cleanup. Only the initial status stage
# may re-confirm ownership; an already running legacy stream stops instead.
function Observe-PhoneTrackingLeaseStatus($Lease,$Sample,[switch]$AllowInitialReconfirm) {
    if (!$Lease -or !$Sample) {return}
    if ($Sample.VideoIdleAdvertised) {
        if (!$Sample.VideoIdleSupported -and $Lease.Mode -eq 'Owned') {throw 'Selected phone advertised an invalid video-idle barrier.'}
        if ($Sample.VideoIdleSupported) {$Lease.VideoIdleSupported=$true}
    }
    if (!($Sample.PcLeaseAdvertised -or $Sample.SessionReply)) { return }
    $Lease.ModernAdvertised=$true
    if ($Lease.Mode -eq 'Legacy') {
        $Lease.Mode='Unconfirmed'
        if (!$AllowInitialReconfirm) {
            throw 'Selected Android tracker now advertises modern ownership; restart to confirm its exact token before streaming.'
        }
    }
}

function Confirm-PhoneTrackingLeaseForVideo($Lease,$Initial) {
    Observe-PhoneTrackingLeaseStatus $Lease $Initial -AllowInitialReconfirm
    if (!$Lease -or $Lease.Mode -ne 'Unconfirmed') { return }
    if ($Initial -and $Initial.PcLeaseSupported) {
        Confirm-PhoneTrackingLease $Lease
        if (Test-Cancelled) { return }
        if ($Lease.Mode -notin @('Owned','Manual')) { throw 'Modern Android tracker did not confirm conditional ownership; no video encoder started.' }
    } elseif (!$Lease.ModernAdvertised -and $Initial -and $Initial.StatusReceived -and !$Initial.PcLeaseAdvertised) {
        $Lease.Mode='Legacy'
        Write-Warning 'Legacy Android client cannot prove conditional tracking ownership. Stop tracking on the phone manually or update the APK.'
    } else {
        throw 'Selected Android tracking ownership unavailable. Update VRFusion on the phone or start tracking manually; no video encoder started.'
    }
}

# Modern exact owned sessions can observe retirement of the previous video
# peer without closing it remotely. Legacy/manual sessions retain the old path.
function Wait-OwnedVideoIdle($Lease) {
    if (!$Lease -or $Lease.Mode -ne 'Owned' -or !$Lease.VideoIdleSupported) {return $true}
    $probe=New-RefreshProbe $Lease.Address $Lease.Port "PC_VIDEO_IDLE $($Lease.Token)" -RequestTimeoutMs 350
    $clock=[Diagnostics.Stopwatch]::StartNew()
    try {
        while (!(Test-Cancelled) -and $clock.ElapsedMilliseconds -lt 2500) {
            Update-ImuSession $imuSession
            Update-PhoneTrackingLease $Lease
            Update-PcAudioBridge $pcAudio
            $reply=Poll-DisplayRefresh $probe
            if ($reply -and $reply.VideoIdleReply -ceq 'IDLE' -and $clock.ElapsedMilliseconds -lt 2500) {
                Assert-SessionPowerLifetime
                return (!(Test-Cancelled))
            }
            if ($reply -and $reply.VideoIdleReply -cin @('DENIED','INVALID')) {
                $script:uiDiagnosticCode=206
                throw 'Selected owned video peer-readiness check was refused or invalid; not resuming the stream.'
            }
            Start-Sleep -Milliseconds 20
        }
        if (Test-Cancelled) {return $false}
        $script:uiDiagnosticCode=207
        throw 'Selected phone did not confirm prior video peer retirement in time; not resuming the stream.'
    } finally {Close-RefreshProbe $probe}
}

# Terminal exclusive retirement: query the exact owned decoder without
# renewing tracking or IMU leases and even after the UI Stop was requested.
function Confirm-ExclusiveVideoRetirement($Lease) {
    if(!$Lease -or $Lease.Mode -cne 'Owned' -or !$Lease.VideoIdleSupported){throw 'Exclusive primary has no exact owned decoder to retire.'}
    $probe=New-RefreshProbe $Lease.Address $Lease.Port "PC_VIDEO_IDLE $($Lease.Token)" -RequestTimeoutMs 350
    $clock=[Diagnostics.Stopwatch]::StartNew()
    try {
        while($clock.ElapsedMilliseconds -lt 2500){
            $reply=Poll-DisplayRefresh $probe
            if($reply -and $reply.VideoIdleReply -ceq 'IDLE' -and $clock.ElapsedMilliseconds -lt 2500){return}
            if($reply -and $reply.VideoIdleReply -cin @('DENIED','INVALID')){break}
            Start-Sleep -Milliseconds 20
        }
        throw 'Exclusive primary decoder retirement was not acknowledged; no handover is confirmed.'
    }finally{Close-RefreshProbe $probe}
}

function Initialize-SessionPowerLifetime {
    if (!$isWindowsHost) {return}
    if (!('VrfusionSessionPowerFence' -as [type])) {
        Add-Type -Path (Join-Path $root 'Session_Power_Fence.cs')
    }
    $script:sessionPowerFence=[VrfusionSessionPowerFence]::new()
    Assert-SessionPowerLifetime
}

function Assert-SessionPowerLifetime {
    if (!$script:sessionPowerFence -or $script:sessionPowerCleanup -or (Test-Cancelled)) {return}
    $observation=$script:sessionPowerFence.Check()
    if ($observation -eq [VrfusionSessionPowerObservation]::Stable) {return}
    if ($observation -eq [VrfusionSessionPowerObservation]::SleepBiasIncreased) {
        $script:uiDiagnosticCode=112
        throw [System.OperationCanceledException]::new('Windows sleep bias increased. Session stopped; start a fresh session.')
    }
    $script:uiDiagnosticCode=113
    throw [System.OperationCanceledException]::new('Windows power-clock evidence unavailable or regressed. Session stopped; start a fresh session.')
}

function Update-PhoneTrackingLease($Lease) {
    if ($script:sessionPowerCleanup -or (Test-Cancelled)) { return }
    Assert-SessionPowerLifetime
    if (!$Lease) { return }
    # The independent manual sensor tracker is never claimed by this PC.
    # An explicitly requested audio offer has its own exact-token TTL even
    # when that sensor tracker is manual; only that offer needs renewal.
    $manualAudio=($Lease.Mode -eq 'Manual' -and $Lease.AudioRequested -eq $true)
    if ($Lease.Mode -ne 'Owned' -and !$manualAudio) { return }
    $expected=if($manualAudio){'MANUAL'}else{'OWNED'}
    $now=$Lease.Clock.ElapsedMilliseconds
    if ($now -lt 0 -or $now -lt $Lease.LastAck -or $now -lt $Lease.LastAttempt) {
        throw [System.OperationCanceledException]::new('Selected Android tracking/audio lease clock regressed; stopping the PC stream.')
    }
    if ($now-$Lease.LastAck -ge 8000) { Throw-PhoneTrackingLeaseLost $Lease $now }
    if ($now-$Lease.LastAck -lt 2000 -or $now-$Lease.LastAttempt -lt 500) { return }
    $Lease.LastAttempt=$now
    $state=Invoke-PhoneTrackingLeaseCommand $Lease 'PC_RENEW'
    if ($state -eq 'CANCELLED') { return }
    $now=$Lease.Clock.ElapsedMilliseconds
    if ($state -ne 'UNKNOWN' -and $state -cne $expected) { throw [System.OperationCanceledException]::new('Android tracking/audio ownership changed; stopping the PC stream without touching the newer/manual tracker.') }
    if ($state -eq 'UNKNOWN') { $Lease.UnknownRenewals++ }
    # A late or regressing ACK cannot extend the PC deadline. Cleanup still uses the original token.
    if ($now -lt 0 -or $now -lt $Lease.LastAck -or $now -lt $Lease.LastAttempt) {
        throw [System.OperationCanceledException]::new('Selected Android tracking/audio lease clock regressed; stopping the PC stream.')
    }
    if ($now-$Lease.LastAck -ge 8000) { Throw-PhoneTrackingLeaseLost $Lease $now }
    if ($state -ceq $expected) { $Lease.LastAck=$now; $Lease.UnknownRenewals=0 }
}

function Throw-PhoneTrackingLeaseLost($Lease,[long]$Now) {
    # Controlled phase and monotonic counters only; never print address/token.
    $detail='phase={0}; ack_age_ms={1}; unknown_renewals={2}' -f $Lease.Phase,($Now-$Lease.LastAck),$Lease.UnknownRenewals
    throw [System.OperationCanceledException]::new("Selected Android tracking/audio lease lost; stopping the PC stream before the phone lease expires. ($detail)")
}

function Stop-PhoneTrackingLease($Lease,[switch]$ReleaseAudio,[switch]$RequireOwnedAck) {
    if (!$Lease -or ($Lease.Mode -eq 'Legacy' -and !$Lease.ModernAdvertised) -or ($Lease.Mode -eq 'Manual' -and !$ReleaseAudio)) { return }
    # The exact token is safe even if an interrupted startup command reached
    # the Android service. Never issue broad am stopservice/force-stop.
    $state=Invoke-PhoneTrackingLeaseCommand $Lease 'PC_STOP' -TimeoutMs 1900 -FinishOnStop
    if ($state -eq 'STOPPED') { Write-Host 'Selected Android owned sensor, settings, microphone and video service stopped (acknowledged).'; return }
    if($RequireOwnedAck){throw 'Exclusive primary tracking retirement lacks exact STOPPED acknowledgment.'}
    if ($state -cin @('MANUAL','STALE')) { Write-Host 'Selected Android tracker no longer belongs to this stream; preserved.'; return }
    if ($state -eq 'LEGACY') { Write-Warning 'Legacy Android tracker cannot be stopped conditionally; stop it on the phone.'; return }
    if ($Lease.Mode -eq 'Owned') { throw 'Android owned stop not acknowledged; its 15-second lease watchdog will release tracking when renewals cease.' }
    Write-Warning 'Android startup ownership was not confirmed; a modern partially-started service will expire automatically.'
}

# Audio transport is explicitly armed per launch (never read saved old mic
# flags). The selected tracking token is passed to the owned native helper
# over stdin, not in command line, status, files, or logs.
function Get-ReportedAudioCapabilities([string]$Line) {
    if (!$Line.StartsWith('STAT:', [StringComparison]::Ordinal)) { return }
    $fields=$Line.Substring(5) -split ';'
    $result=@{}
    foreach($key in @('AUDIO_DUPLEX','AUDIO_READY','AUDIO_CONNECTED','AUDIO_PLAYBACK','AUDIO_MIC')) {
        $items=@($fields | Where-Object { $_.StartsWith("$key=", [StringComparison]::Ordinal) })
        if ($items.Count -eq 1 -and $items[0] -cmatch ("^"+[regex]::Escape($key)+"=([01])$")) { $result[$key]=($matches[1] -eq '1') }
        else { $result[$key]=$null }
    }
    return $result
}

function Test-PhoneAudioReady($Capabilities) {
    return ($Capabilities -and $Capabilities.AUDIO_DUPLEX -eq $true -and $Capabilities.AUDIO_READY -eq $true)
}

function Format-NativeArguments([string[]]$Arguments) {
    return ($Arguments | ForEach-Object {
        '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
    }) -join ' '
}

function Wait-AudioLeaseTask($Task,$Process,$Clock) {
    while (!$Task.IsCompleted) {
        if ($Process.HasExited -or (Test-Cancelled) -or $Clock.ElapsedMilliseconds -ge 2000) { throw 'Audio lease pipe transfer interrupted.' }
        Start-Sleep -Milliseconds 10
    }
    $null=$Task.GetAwaiter().GetResult()
}

function Start-PcAudioBridge([string]$Helper,[string]$Address,[string]$Playback,[bool]$Mic,[string]$MicRender,$TrackingLease,[bool]$CaptureClockEvidence=$false,[bool]$RenderClockEvidence=$false) {
    Assert-SessionPowerLifetime
    if (!(Test-CaptureClockRequest $CaptureClockEvidence $Playback $Mic $MicRender $false)) { throw 'Capture clock evidence requires explicit playback only.' }
    if (!(Test-RenderClockRequest $RenderClockEvidence $Playback $Mic $MicRender $CaptureClockEvidence)) { throw 'Render clock evidence requires explicit mic render only.' }
    if (!$TrackingLease -or $TrackingLease.Mode -notin @('Owned','Manual') -or $TrackingLease.Token -cnotmatch '^[0-9a-f]{32}$') {
        throw 'Audio requires an authenticated selected Android PC tracking lease. No microphone or PC audio started.'
    }
    $stop=Join-Path ([IO.Path]::GetTempPath()) ("vrfusion-audio-{0}.stop" -f [Guid]::NewGuid().ToString('N'))
    $parent=Microsoft.PowerShell.Management\Get-Process -Id $PID -ErrorAction Stop
    try { $filetime=$parent.StartTime.ToUniversalTime().ToFileTimeUtc() } finally { $parent.Dispose() }
    $eventName='Local\VRFusion-Audio-'+[Guid]::NewGuid().ToString('N')
    $pipeName='VRFusion-AudioLease-'+[Guid]::NewGuid().ToString('N')
    $heartbeat=$null; $pipe=$null; $proc=$null; $connect=$null; $write=$null; $ackRead=$null; $tokenBytes=$null
    try {
        $created=$false
        $heartbeat=[Threading.EventWaitHandle]::new($true,[Threading.EventResetMode]::AutoReset,$eventName,[ref]$created)
        if (!$created) { throw 'Audio heartbeat identity already exists.' }
        $pipe=[VrfusionAudioLeasePipe]::Create($pipeName)
        $connect=$pipe.WaitForConnectionAsync()
        $args=@('--host',$Address,'--port','6005','--stop-file',$stop,'--parent-pid',[string]$PID,'--parent-filetime',[string]$filetime,'--heartbeat-event',$eventName,'--lease-pipe',$pipeName)
        if ($Playback) { $args+=@('--playback-endpoint',$Playback) }
        if ($Mic) { $args+='--mic' }
        if ($MicRender) { $args+=@('--mic-render-endpoint',$MicRender) }
        if ($CaptureClockEvidence) { $args+='--capture-clock-evidence' }
        if ($RenderClockEvidence) { $args+='--render-clock-evidence' }
        $psi=[Diagnostics.ProcessStartInfo]::new()
        $psi.FileName=$Helper; $psi.Arguments=Format-NativeArguments $args
        $psi.WorkingDirectory=$root; $psi.UseShellExecute=$false; $psi.CreateNoWindow=$true
        $psi.RedirectStandardOutput=$true; $psi.RedirectStandardError=$true
        $proc=[Diagnostics.Process]::Start($psi)
        $clock=[Diagnostics.Stopwatch]::StartNew()
        Wait-AudioLeaseTask $connect $proc $clock
        if ($proc.HasExited -or ![VrfusionAudioLeasePipe]::IsExpectedClient($pipe,[uint32]$proc.Id)) { throw 'Audio lease pipe peer identity mismatch.' }
        $tokenBytes=[Text.Encoding]::ASCII.GetBytes($TrackingLease.Token + [char]10)
        $write=$pipe.WriteAsync($tokenBytes,0,$tokenBytes.Length)
        Wait-AudioLeaseTask $write $proc $clock
        $ack=[byte[]]::new(1);$ackRead=$pipe.ReadAsync($ack,0,1)
        Wait-AudioLeaseTask $ackRead $proc $clock
        if ($ackRead.GetAwaiter().GetResult() -ne 1 -or $ack[0] -ne 1) { throw 'Audio lease pipe acknowledgement missing.' }
        return @{Process=$proc;StopFile=$stop;Heartbeat=$heartbeat;Out=$proc.StandardOutput.ReadLineAsync();
            Err=$proc.StandardError.ReadLineAsync();Active=$false;LastError=$null;CaptureClockEvidence=$CaptureClockEvidence;RenderClockEvidence=$RenderClockEvidence;
            CaptureClockUiEnabled=($CaptureClockEvidence -and [bool]$script:uiDiagnosticNonce);CaptureClockUiRetired=$false;
            AgeUiEnabled=[bool]$script:uiDiagnosticNonce;AgeUiConnected=$false;AgeUiRetired=$false}
    } catch {
        try { if ($proc) { Stop-OwnedProcess $proc } } finally { if ($heartbeat) { $heartbeat.Dispose() } }
        if ([IO.File]::Exists($stop)) { [IO.File]::Delete($stop) }
        throw
    } finally {
        if ($tokenBytes) { [Array]::Clear($tokenBytes,0,$tokenBytes.Length) }
        try { if ($pipe) { $pipe.Dispose() } } finally { foreach($task in @($connect,$write,$ackRead)) { Observe-AbandonedTask $task } }
    }
}

# Separate local opt-in diagnostic; never interpret as transport/ACK status.
function Test-CaptureClockLine([string]$Line) {
    if (!$Line -or $Line.Length -gt 160 -or !($Line -cmatch '^VRAUDIO_CAPTURE_CLOCK_V1 packets=(0|[1-9][0-9]{0,19}) pairs=(0|[1-9][0-9]{0,19}) unusable=(0|[1-9][0-9]{0,19}) no_delta=(0|[1-9][0-9]{0,19}) exact=([01])\z')) { return $false }
    $values=@()
    foreach($index in 1..4) {
        [uint64]$value=0
        if (![uint64]::TryParse($Matches[$index],[Globalization.NumberStyles]::None,[Globalization.CultureInfo]::InvariantCulture,[ref]$value)) { return $false }
        $values+=$value
    }
    # decimal represents the sum of three UInt64 values exactly.
    return ([decimal]$values[0] -eq ([decimal]$values[1]+[decimal]$values[2]+[decimal]$values[3]) -and
        ($Matches[5] -eq '1' -or $values[0] -eq [uint64]::MaxValue))
}

# Render diagnostic is local stdout only, never the outer capture-clock UI protocol.
function Test-RenderClockLine([string]$Line) {
    if (!$Line -or $Line.Length -gt 120 -or !($Line -cmatch '^VRAUDIO_RENDER_CLOCK_V1 (0|[1-9][0-9]{0,19}) (0|[1-9][0-9]{0,19}) (0|[1-9][0-9]{0,19}) (0|[1-9][0-9]{0,19}) ([01])\z')) { return $false }
    $values=@()
    foreach($index in 1..4) {
        [uint64]$value=0
        if (![uint64]::TryParse($Matches[$index],[Globalization.NumberStyles]::None,[Globalization.CultureInfo]::InvariantCulture,[ref]$value)) { return $false }
        $values+=$value
    }
    return ([decimal]$values[0] -eq ([decimal]$values[1]+[decimal]$values[2]+[decimal]$values[3]) -and
        ($Matches[5] -eq '1' -or $values[0] -eq [uint64]::MaxValue))
}

# Native emission time is a same-boot PC clock, not a capture timestamp.
# Keep the already opt-in legacy V1 line unchanged; never forward a raw
# timed line or infer a phone/audio lease from it.
function Get-TimedCaptureClockFields([string]$Line) {
    $prefix='VRAUDIO_CAPTURE_CLOCK_TIMED_V1 '
    if (!$Line -or $Line.Length -gt 160 -or !($Line -cmatch '\AVRAUDIO_CAPTURE_CLOCK_TIMED_V1 ([1-9][0-9]{0,19}) (0|[1-9][0-9]{0,19}) (0|[1-9][0-9]{0,19}) (0|[1-9][0-9]{0,19}) (0|[1-9][0-9]{0,19}) ([01])\z')) { return }
    $values=@()
    foreach($index in 1..5) {
        [uint64]$value=0
        if (![uint64]::TryParse($Matches[$index],[Globalization.NumberStyles]::None,[Globalization.CultureInfo]::InvariantCulture,[ref]$value)) { return }
        $values+=$value
    }
    if ([decimal]$values[1] -ne ([decimal]$values[2]+[decimal]$values[3]+[decimal]$values[4]) -or
        ($Matches[6] -eq '0' -and $values[1] -ne [uint64]::MaxValue) -or
        ($values[2] -ne 0 -and $values[4] -eq 0)) { return }
    return $Line.Substring($prefix.Length)
}

function Clear-CaptureClockUiReport($Audio) {
    if (!$Audio -or !$Audio['CaptureClockUiEnabled'] -or $Audio['CaptureClockUiRetired']) { return }
    # Revoke before any I/O or native cleanup; even a failed output write
    # cannot re-arm this helper. The caller also expires/clears on pipe loss.
    $Audio['CaptureClockUiRetired']=$true
    try {
        [Console]::WriteLine()
        [Console]::WriteLine("VRFUSION_AUDIO_CLOCK_CLEAR_V1 $script:uiDiagnosticNonce")
    } catch { } # diagnostics must not interfere with owned cleanup
}

function Write-CaptureClockUiReport($Audio,[string]$Stream,[string]$Line) {
    if (!$Audio['CaptureClockUiEnabled'] -or $Audio['CaptureClockUiRetired']) { return }
    try {
        $fields=Get-TimedCaptureClockFields $Line
        if ($Stream -cne 'Out' -or !$fields -or !$Audio.Active -or
            $Audio.Process.HasExited -or (Test-Cancelled)) {
            Clear-CaptureClockUiReport $Audio
            return
        }
        # ReadLineAsync can return a final unterminated line at EOF. If
        # the already-scheduled next read proves EOF/failure, retire before
        # forwarding even a complete-looking queued record. No new read.
        $next=$Audio['Out']
        if ($next -and $next.IsCompleted -and $null -eq $next.GetAwaiter().GetResult()) {
            Clear-CaptureClockUiReport $Audio
            return
        }
        [Console]::WriteLine()
        [Console]::WriteLine("VRFUSION_AUDIO_CLOCK_V1 $script:uiDiagnosticNonce $fields")
    } catch { Clear-CaptureClockUiReport $Audio }
}

# Per owned helper, count-only local application queue expiry. No audio data,
# endpoint identifiers, control messages or physical latency inference.
function Get-AudioAgeFields([string]$Line) {
    if (!$Line -or $Line.Length -gt 120 -or !($Line -cmatch '\AVRAUDIO_AGE_V1 ([1-9][0-9]{0,19}) (0|[1-9][0-9]{0,19}) (0|[1-9][0-9]{0,19}) 1 END_AGE\z')) { return }
    foreach($index in 1..3) {
        [uint64]$value=0
        if (![uint64]::TryParse($Matches[$index],[Globalization.NumberStyles]::None,[Globalization.CultureInfo]::InvariantCulture,[ref]$value)) { return }
    }
    return "$($Matches[1]) $($Matches[2]) $($Matches[3]) END_AGE"
}
function Clear-AudioAgeUiReport($Audio) {
    if (!$Audio -or !$Audio['AgeUiEnabled'] -or $Audio['AgeUiRetired']) { return }
    $Audio['AgeUiRetired']=$true
    try {
        [Console]::WriteLine()
        [Console]::WriteLine("VRFUSION_AUDIO_AGE_CLEAR_V1 $script:uiDiagnosticNonce")
    } catch { }
}
function Write-AudioAgeUiReport($Audio,[string]$Stream,[string]$Line) {
    if (!$Audio['AgeUiEnabled'] -or $Audio['AgeUiRetired']) { return }
    try {
        $fields=Get-AudioAgeFields $Line
        if ($Stream -cne 'Out' -or !$fields -or !$Audio['AgeUiConnected'] -or
            $Audio.Process.HasExited -or (Test-Cancelled)) { Clear-AudioAgeUiReport $Audio; return }
        $next=$Audio['Out']
        if ($next -and $next.IsCompleted -and $null -eq $next.GetAwaiter().GetResult()) {
            Clear-AudioAgeUiReport $Audio; return
        }
        [Console]::WriteLine()
        [Console]::WriteLine("VRFUSION_AUDIO_AGE_V1 $script:uiDiagnosticNonce $fields")
    } catch { Clear-AudioAgeUiReport $Audio }
}

function Update-PcAudioBridge($Audio) {
    if (!$Audio) { return }
    if ($script:sessionPowerCleanup -or (Test-Cancelled)) { Clear-CaptureClockUiReport $Audio; if($Audio['AgeUiEnabled']){Clear-AudioAgeUiReport $Audio}; return }
    try {
    Assert-SessionPowerLifetime
    foreach($stream in @('Out','Err')) {
        if (!$Audio[$stream] -or !$Audio[$stream].IsCompleted) { continue }
        $line=$Audio[$stream].GetAwaiter().GetResult()
        if ($null -eq $line) {
            if ($stream -eq 'Out') { Clear-CaptureClockUiReport $Audio; if($Audio['AgeUiEnabled']){Clear-AudioAgeUiReport $Audio} }
            $Audio[$stream]=$null; continue
        }
        $Audio[$stream]=if($stream -eq 'Out'){$Audio.Process.StandardOutput.ReadLineAsync()}else{$Audio.Process.StandardError.ReadLineAsync()}
        if ($line.IndexOf('VRAUDIO_AGE_',[StringComparison]::Ordinal) -ge 0 -or $line.IndexOf('VRFUSION_AUDIO_AGE_',[StringComparison]::Ordinal) -ge 0) {
            if($Audio['AgeUiEnabled']){Write-AudioAgeUiReport $Audio $stream $line}
        } elseif ($line.IndexOf('VRAUDIO_CAPTURE_CLOCK_TIMED_',[StringComparison]::Ordinal) -ge 0 -or
            $line.IndexOf('VRFUSION_AUDIO_CLOCK_',[StringComparison]::Ordinal) -ge 0) {
            # Reserve both namespaces against arbitrary child output. A
            # timed native stdout line alone may become our outer report.
            Write-CaptureClockUiReport $Audio $stream $line
            if ($line.StartsWith('VRAUDIO_FAILED:',[StringComparison]::Ordinal)) { $Audio.LastError='VRAUDIO_FAILED: unclassified audio diagnostic output' }
        } elseif ($line -cmatch '^VRAUDIO_CONNECTED desired_playback=[01] desired_mic=[01] mic_route=(none|explicit-render)$') {
            $Audio.Active=$true
            if($stream -ceq 'Out' -and $Audio['AgeUiEnabled']){$Audio['AgeUiConnected']=$true}
            Write-Host "Audio transport authenticated. $line"
        } elseif ($line -cmatch '^VRAUDIO_STATUS playback_actual=[01] mic_actual=[01] mic_channels=[012] tx_frames=[0-9]+ rx_frames=[0-9]+ dropped=[0-9]+ mic_route=(none|explicit-render)$') {
            Write-Host $line
        } elseif ($stream -eq 'Out' -and $Audio.CaptureClockEvidence -and (Test-CaptureClockLine $line)) {
            Write-Host $line
        } elseif ($stream -eq 'Out' -and $Audio.RenderClockEvidence -and (Test-RenderClockLine $line)) {
            Write-Host $line
        } elseif ($line.StartsWith('VRAUDIO_FAILED:',[StringComparison]::Ordinal)) {
            Clear-CaptureClockUiReport $Audio
            if($Audio['AgeUiEnabled']){Clear-AudioAgeUiReport $Audio}
            $Audio.LastError=$line
        }
    }
    if ($Audio.Process.HasExited) { throw "Requested audio bridge stopped ($($Audio.Process.ExitCode)). $($Audio.LastError) No automatic audio restart." }
    Assert-SessionPowerLifetime
    [void]$Audio.Heartbeat.Set()
    } catch { Clear-CaptureClockUiReport $Audio; if($Audio['AgeUiEnabled']){Clear-AudioAgeUiReport $Audio}; throw }
}

function Stop-PcAudioBridge($Audio) {
    if (!$Audio) { return }
    Clear-CaptureClockUiReport $Audio
    if($Audio['AgeUiEnabled']){Clear-AudioAgeUiReport $Audio}
    $failure=$null
    try {
        if (!$Audio.Process.HasExited) {
            [IO.File]::WriteAllText($Audio.StopFile,'')
            [void]$Audio.Process.WaitForExit(1000)
        }
    } catch { $failure=$_ }
    finally {
        # A failed graceful request must not abandon the owned audio helper.
        # Keep the first failure, attempting every independent cleanup step.
        try { Stop-OwnedProcess $Audio.Process } catch {
            if (!$failure) { $failure=$_ } else { Write-Warning "Audio child cleanup failed: $_" }
        }
        foreach($stream in @('Out','Err')) {
            try {
                $task=$Audio[$stream]
                if ($task) { if ($task.IsCompleted) { if ($task.IsFaulted) { $null=$task.Exception } } else { [VrfusionTaskObserver]::Observe($task) } }
            } catch { if (!$failure) { $failure=$_ } }
            $Audio[$stream]=$null
        }
        try { if ($Audio.Heartbeat) { $Audio.Heartbeat.Dispose() } } catch {
            if (!$failure) { $failure=$_ } else { Write-Warning "Audio heartbeat cleanup failed: $_" }
        }
        try { if ([IO.File]::Exists($Audio.StopFile)) { [IO.File]::Delete($Audio.StopFile) } } catch {
            if (!$failure) { $failure=$_ } else { Write-Warning "Audio stop-file cleanup failed: $_" }
        }
    }
    if ($failure) { throw $failure }
}

function Wait-Session([int]$Milliseconds) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!(Test-Cancelled) -and $timer.ElapsedMilliseconds -lt $Milliseconds) {
        Update-ImuSession $imuSession
        Update-PhoneTrackingLease $phoneTrackingLease
        Update-PcAudioBridge $pcAudio
        Start-Sleep -Milliseconds 50
    }
}

function Get-DirectLanRouteSource([string]$Address) {
    # This is local OS source selection only; UDP Connect sends no datagram.
    $route=[Net.Sockets.UdpClient]::new()
    try {
        $route.Connect($Address,9550)
        return (Confirm-IPv4 ($route.Client.LocalEndPoint.Address.ToString()))
    } finally { $route.Close() }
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
    if (!$FinishOnStop) { Assert-SessionPowerLifetime }
    $udp=$null; $pending=$null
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
    } finally { try { if ($udp) { $udp.Dispose() } } finally { Observe-AbandonedTask $pending } }
}

function New-ImuSession([string]$Address,[switch]$Exclusive) {
    return @{Address=(Confirm-IPv4 $Address);Nonce=[Guid]::NewGuid().ToString('N');Attempted=$false;Exclusive=[bool]$Exclusive;
        Bound=$false;Clock=[Diagnostics.Stopwatch]::StartNew();LastAck=0L}
}

function Bind-ImuSession($Lease) {
    $clock=[Diagnostics.Stopwatch]::StartNew()
    $unknownReplyObserved=$false
    while (!(Test-Cancelled) -and $clock.ElapsedMilliseconds -lt 2500) {
        Update-PhoneTrackingLease $phoneTrackingLease
        $Lease.Attempted=$true
        if($Lease.Exclusive) {
            $result=Invoke-ImuSessionCommand "BIND_IMU_SESSION_EXCLUSIVE $($Lease.Address) $($Lease.Nonce)" 'OK:IMU_SESSION_EXCLUSIVE_BOUND'
        } else {
            $result=Invoke-ImuSessionCommand "BIND_IMU_SESSION $($Lease.Address) $($Lease.Nonce)" 'OK:IMU_SESSION_BOUND'
        }
        if ($result.Cancelled) { return }
        Assert-SessionPowerLifetime
        if ($result.Ok) {
            $Lease.Bound=$true; $Lease.LastAck=$Lease.Clock.ElapsedMilliseconds
            Write-Host "IMU source bound to selected phone $($Lease.Address)."
            return
        }
        if ($null -ne $result.Reply) { throw 'SteamVR driver rejected the selected IMU session binding; no video encoder started.' }
        $unknownReplyObserved=$true
        Start-Sleep -Milliseconds 100
    }
    if (!(Test-Cancelled)) {
        # No matching response, NOT proof of remote lease expiry, denial or
        # transport cause. A definitive unexpected reply takes the other path.
        if ($unknownReplyObserved -and $clock.ElapsedMilliseconds -ge 2500) { $script:uiDiagnosticCode = 100 }
        throw 'SteamVR driver did not acknowledge selected IMU source binding. Update/restart the matching driver; no unbound video stream started.'
    }
}

function Update-ImuSession($Lease) {
    if ($script:sessionPowerCleanup -or (Test-Cancelled)) {return}
    Assert-SessionPowerLifetime
    if (!$Lease -or !$Lease.Bound) { return }
    $now=$Lease.Clock.ElapsedMilliseconds
    if ($now -lt 0 -or $now -lt $Lease.LastAck) { throw [System.OperationCanceledException]::new('Selected IMU source lease expired or renewal became unsafe; stopping video session.') }
    $elapsed=$now-$Lease.LastAck
    if ($elapsed -lt 1000) { return }
    # Driver TTL=6000ms. Never silently rebind after a stale/expired lease.
    for ($i=0;$i -lt 2;$i++) {
        # A previous timeout or scheduling delay must not permit another send
        # past the launcher's stricter five-second acknowledgement deadline.
        $now=$Lease.Clock.ElapsedMilliseconds
        if ($now -lt 0 -or $now -lt $Lease.LastAck -or $now-$Lease.LastAck -ge 5000) { throw [System.OperationCanceledException]::new('Selected IMU source lease expired or renewal became unsafe; stopping video session.') }
        $attemptAt=$now
        $result=Invoke-ImuSessionCommand "RENEW_IMU_SESSION $($Lease.Nonce)" 'OK:IMU_SESSION_RENEWED'
        if ($result.Cancelled) { return }
        Assert-SessionPowerLifetime
        $now=$Lease.Clock.ElapsedMilliseconds
        # Preserve a definitive rejection's existing error classification.
        if (!$result.Ok -and $null -ne $result.Reply) { break }
        # A delayed or regressing successful acknowledgement cannot extend our deadline.
        if ($now -lt $attemptAt -or $now -lt $Lease.LastAck -or $now-$Lease.LastAck -ge 5000) { throw [System.OperationCanceledException]::new('Selected IMU source lease expired or renewal became unsafe; stopping video session.') }
        if ($result.Ok) { $Lease.LastAck=$now; return }
    }
    throw [System.OperationCanceledException]::new('SteamVR driver lost or rejected the selected IMU session renewal; stopping video session.')
}

function Stop-ImuSession($Lease) {
    if (!$Lease -or !$Lease.Attempted) { return }
    # Even an unacknowledged bind may have reached the driver. This exact
    # nonce is ours; stale unbind cannot release a newer lease.
    for ($i=0;$i -lt 2;$i++) {
        $result=Invoke-ImuSessionCommand "UNBIND_IMU_SESSION $($Lease.Nonce)" 'OK:IMU_SESSION_UNBOUND' -FinishOnStop
        if ($result.Ok -or (!$Lease.Exclusive -and $result.Reply -ceq 'ERROR:imu-session-mismatch')) { return }
        if ($null -ne $result.Reply) { break }
    }
    throw 'SteamVR driver did not acknowledge IMU session release; binding will expire by driver TTL.'
}

function Invoke-SessionAdb([string]$Executable, [string[]]$Arguments, [int]$TimeoutMs = 5000,
                          [switch]$FinishOnStop, [switch]$ExitCodeOnly, [switch]$Quiet) {
    if (!$FinishOnStop -and (Test-Cancelled)) {
        return [pscustomobject]@{ Code = 124; Lines = @(); Error = ''; Cancelled = $true }
    }
    Assert-SessionPowerLifetime
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $Executable
    # Windows PowerShell 5.1 lacks ArgumentList. Quote each native argument,
    # including the single remote shell command, without invoking a PC shell.
    $psi.Arguments = Format-NativeArguments $Arguments
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $client = [Diagnostics.Process]::Start($psi)
    $stdout=$null; $stderr=$null
    try {
        # Drain both pipes asynchronously with fixed retention limits. Even a
        # helper printing continuously cannot accumulate an arbitrary string.
        # Exit-code-only transactions discard stdout but must keep draining:
        # a pipe full of diagnostics must not hide a forward creation ACK.
        $stdout = [VrfusionBoundedReader]::Read($client.StandardOutput, $(if ($ExitCodeOnly) { 0 } else { 65536 }))
        $stderr = [VrfusionBoundedReader]::Read($client.StandardError, 4096)
        while ($true) {
            # A bounded forward create must first collect its ACK so cleanup
            # knows exactly which mapping belongs to this session. No lease
            # or power check interruption while that transaction finishes.
            try { if (!$FinishOnStop) { Update-ImuSession $imuSession; Update-PhoneTrackingLease $phoneTrackingLease; Update-PcAudioBridge $pcAudio } } catch {
                # A lease loss while waiting for an owned ADB/helper child
                # must not leave that child running after the session aborts.
                if (!$client.HasExited) {
                    try { $client.Kill() } catch [InvalidOperationException] { if (!$client.HasExited) { throw } }
                    [void]$client.WaitForExit(500)
                }
                throw
            }
            if ($client.HasExited -and ($ExitCodeOnly -or ($stdout.IsCompleted -and $stderr.IsCompleted))) {
                # Once the ADB client exits, forward ownership comes from its
                # exit code; a daemon holding a pipe cannot hide that ACK.
                $lines = $null
                if (!$ExitCodeOnly) {
                    $outcome = $stdout.GetAwaiter().GetResult()
                    if ($outcome.Overflow) {
                        # A partial roster/capability receipt is never usable.
                        if (!$Quiet) { Write-Warning 'ADB/helper output exceeded the 65536-character limit.' }
                        return [pscustomobject]@{ Code = 125; Lines = @(); Error = ''; Cancelled = $false }
                    }
                    $lines = @($outcome.Text -split '\r?\n')
                }
                $errText = ''
                # Diagnostics are optional for exit-code-only forward ACKs;
                # a faulted pipe or oversized stderr must not replace the ACK.
                if (!$ExitCodeOnly -or ($stderr.IsCompleted -and !$stderr.IsFaulted -and !$stderr.IsCanceled)) {
                    $diagnostics = $stderr.GetAwaiter().GetResult()
                    if (!$diagnostics.Overflow) { $errText = $diagnostics.Text.Trim() }
                }
                if ($client.ExitCode -ne 0 -and $errText -and !$Quiet) {
                    $summary = $errText -replace '\s+', ' '
                    if ($summary.Length -gt 240) { $summary = $summary.Substring(0, 240) + '...' }
                    Write-Warning "Command '$([IO.Path]::GetFileName($Executable))' exited $($client.ExitCode): $summary"
                }
                return [pscustomobject]@{ Code = $client.ExitCode; Lines = $lines; Error = $errText; Cancelled = $false }
            }
            $cancelled = !$FinishOnStop -and (Test-Cancelled)
            if ($cancelled -or $timer.ElapsedMilliseconds -ge $TimeoutMs) {
                if (!$client.HasExited) {
                    try { $client.Kill() }
                    catch { if (!$client.HasExited) { throw } }
                    if (!$client.WaitForExit(500)) { throw 'The VRFusion ADB client did not exit after cancellation.' }
                }
                if (!$cancelled) { Write-Warning "ADB command timed out after $($TimeoutMs) ms." }
                return [pscustomobject]@{ Code = 124; Lines = @(); Error = ''; Cancelled = $cancelled }
            }
            if (!$client.HasExited) { [void]$client.WaitForExit(10) }
            else { Start-Sleep -Milliseconds 10 }
        }
    } finally {
        try { $client.StandardOutput.Dispose() }
        finally { try { $client.StandardError.Dispose() } finally { $client.Dispose(); Observe-AbandonedTask $stdout; Observe-AbandonedTask $stderr } }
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

# A creation ACK proves what this launcher claimed, not what another ADB
# client may have rebound since. Check the current tuple immediately before
# each terminal removal. ADB has no mapping generation or compare-and-remove:
# identical-tuple ABA and a race after the list cannot be distinguished.
function Test-PrimaryUsbForwardOwnership([string]$Adb,[string]$Serial,[int]$Port) {
    $reply=Invoke-SessionAdb $Adb @('forward','--list') -TimeoutMs 1000 -FinishOnStop -Quiet
    if ($reply.Code -ne 0 -or $reply.Cancelled -or $null -eq $reply.Lines) { throw 'Cannot verify ADB forward ownership; left intact.' }
    $local="tcp:$Port"; $expected="${Serial} $local $local"; $matching=0
    foreach ($row in $reply.Lines) {
        if ($row -ceq '') { continue }
        $fields=[regex]::Match($row,'\A(\S+) (\S+) (\S+)\z')
        if (!$fields.Success) { throw 'Malformed ADB forward inventory; left intact.' }
        $entry=$fields.Groups[2].Value
        if ($entry.StartsWith('tcp:',[StringComparison]::Ordinal)) {
            # A noncanonical TCP spelling is not proof of absence either.
            if ($entry -cnotmatch '\Atcp:[1-9][0-9]{0,4}\z' -or [int]$entry.Substring(4) -gt 65535) {
                throw 'Malformed ADB TCP forward inventory; left intact.'
            }
        }
        if ($entry -cne $local) { continue }
        $matching++
        if ($matching -ne 1 -or $row -cne $expected) { throw 'ADB forward ownership changed or is ambiguous; left intact.' }
    }
    # No exact local mapping remains, so no remove command is needed.
    return ($matching -eq 1)
}

function Find-ConnectedPhone([string[]]$Devices, [string]$Address) {
    # The configured bare IP is canonical IPv4 at the call site. Only a
    # literal endpoint on that address and a usable TCP port can be a match.
    $pattern = '^{0}:([0-9]{{1,5}})\z' -f [regex]::Escape($Address)
    $matched = @($Devices | Where-Object {
        $_ -cmatch $pattern -and [int]$matches[1] -ge 1 -and [int]$matches[1] -le 65535
    } | Select-Object -Unique)
    if ($matched.Count -eq 1) { return $matched[0] }
}

function Find-WirelessDebugService([string[]]$Rows, [string]$Address) {
    # First parse *all* usable connect records, not only the selected IP.
    # The serial is the mDNS service alias; an identical alias advertised on
    # another IP/interface/port cannot prove which connected device it names.
    # Match the desktop ADB parser, including bracketed IPv6 alias conflicts.
    $pattern = '^\s*(adb-[a-zA-Z0-9_-]{1,59})\.?\s+_adb-tls-connect\._tcp\.?\s+(\S+)\s*\z'
    $services = @($Rows | ForEach-Object {
        if ($_ -cmatch $pattern) {
            $alias = "$($matches[1])._adb-tls-connect._tcp"
            $rawEndpoint = $matches[2]
            $ip = $null
            $endpoint = $null
            if ($rawEndpoint -cmatch '^((?:0|[1-9][0-9]{0,2})(?:\.(?:0|[1-9][0-9]{0,2})){3}):([0-9]{1,5})\z') {
                $rawIp = $matches[1]; $port = [int]$matches[2]
                if ($port -ge 1 -and $port -le 65535 -and [Net.IPAddress]::TryParse($rawIp,[ref]$ip) -and
                        $ip.AddressFamily -eq [Net.Sockets.AddressFamily]::InterNetwork -and $ip.ToString() -ceq $rawIp) {
                    $endpoint = "${rawIp}:$port"
                }
            } elseif ($rawEndpoint -cmatch '^\[([^\[\]]+)\]:([0-9]{1,5})\z') {
                $rawIp = $matches[1]; $port = [int]$matches[2]
                if ($port -ge 1 -and $port -le 65535 -and [Net.IPAddress]::TryParse($rawIp,[ref]$ip) -and
                        $ip.AddressFamily -eq [Net.Sockets.AddressFamily]::InterNetworkV6) {
                    $endpoint = "[$($ip.ToString())]:$port"
                }
            }
            if ($endpoint) { [pscustomobject]@{ Alias=$alias; Address=$ip.ToString(); Endpoint=$endpoint; Key="$alias|$endpoint" } }
        }
    })
    $selected = @($services | Where-Object { $_.Address -ceq $Address } | Select-Object -ExpandProperty Key -Unique)
    if ($selected.Count -ne 1) { return }
    $alias,$endpoint = $selected[0] -split '\|', 2
    if ($services | Where-Object { $_.Alias -ceq $alias -and $_.Endpoint -cne $endpoint }) { return }
    return $alias,$endpoint
}

function Wait-StreamExit($Process, [int]$Milliseconds, [switch]$KeepLeases) {
    if (!$KeepLeases) { return $Process.WaitForExit($Milliseconds) }
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while (!$Process.HasExited -and $clock.ElapsedMilliseconds -lt $Milliseconds) {
        if (!(Test-Cancelled)) {
            Update-ImuSession $imuSession; Update-PhoneTrackingLease $phoneTrackingLease; Update-PcAudioBridge $pcAudio
        }
        if ($Process.WaitForExit([int][Math]::Max(0,[Math]::Min(50,$Milliseconds-$clock.ElapsedMilliseconds)))) { return $true }
    }
    return $Process.HasExited
}

function Stop-OwnedProcess($Process, [switch]$KeepLeases) {
    if ($null -eq $Process) { return }
    try {
        if (!$Process.HasExited) {
            try { $Process.Kill() }
            catch [InvalidOperationException] { if (!$Process.HasExited) { throw } }
        }
        if (!$KeepLeases) { $exited=$Process.WaitForExit(3000) }
        else {
            $waitClock=[Diagnostics.Stopwatch]::StartNew()
            try { $exited=Wait-StreamExit $Process 3000 -KeepLeases }
            catch {
                [void]$Process.WaitForExit([int][Math]::Max(0,3000-$waitClock.ElapsedMilliseconds))
                throw
            }
        }
        if (!$exited) { throw 'A VRFusion child did not exit within three seconds.' }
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

# Modern phones can request a reduced render recommendation at session start.
# Never infer it from old SCALE telemetry or use it to raise the physical cap.
function Get-ReportedRenderScalePercent([string]$Line) {
    if (!$Line.StartsWith('STAT:', [StringComparison]::Ordinal)) { return }
    $values=@($Line.Substring(5) -split ';' | Where-Object { $_.StartsWith('RENDER_SCALE_PERCENT=', [StringComparison]::Ordinal) })
    if ($values.Count -ne 1 -or $values[0] -cnotmatch '^RENDER_SCALE_PERCENT=([5-9][0-9]|100)$') { return }
    return [int]$matches[1]
}

# Modern Android status reports the persisted viewport source shift and
# currently requested (not confirmed physical capture) camera mode.
function Get-ReportedOpticalControls([string]$Line) {
    if (!$Line.StartsWith('STAT:', [StringComparison]::Ordinal)) { return }
    $fields=$Line.Substring(5) -split ';'
    $shifts=@($fields | Where-Object { $_.StartsWith('IPD_SHIFT=', [StringComparison]::Ordinal) })
    $cameras=@($fields | Where-Object { $_.StartsWith('CAM_MODE=', [StringComparison]::Ordinal) })
    if ($shifts.Count -ne 1 -or $cameras.Count -ne 1 -or $shifts[0] -cnotmatch '^IPD_SHIFT=(0|-?(?:[1-9][0-9]?|100))$') { return }
    $shift=[int]$matches[1]
    if ($cameras[0] -cnotmatch '^CAM_MODE=([0-4])$') { return }
    return @{ Shift=$shift; Camera=[int]$matches[1] }
}

# Only actual driver-applied state can trigger camera path changes.
# A phone request or rejected camera command cannot force raw fallback.
function Get-ReportedDriverDisplayControls([string]$Line) {
    if ($Line -cnotmatch '^DISPLAY_CONTROLS:SHIFT=(0|-?(?:[1-9][0-9]?|100));CAM_MODE=([0-4]);CAM_READY=([01])$') { return }
    $mode=[int]$matches[2]
    $ready=$matches[3] -ceq '1'
    if ($mode -eq 0 -and $ready) { return }
    return @{ Shift=[int]$matches[1]; Camera=$mode; Ready=$ready }
}

function Read-DriverDisplayControls {
    $reply=Invoke-ImuSessionCommand 'GET_DISPLAY_CONTROLS' '' -TimeoutMs 180
    if ($reply.Cancelled -or !$reply.Reply) { return }
    return Get-ReportedDriverDisplayControls $reply.Reply
}

function Get-AppliedCameraMode([int]$Previous, $Controls) {
    if (!$Controls) { return $Previous }
    $mode=$Controls.Camera
    if (($mode -isnot [int] -and $mode -isnot [long]) -or $mode -lt 0 -or $mode -gt 4) { return $Previous }
    return [int]$mode
}

function Initialize-SelectedPhoneOpticalControls($Controls, [string]$ColorMode) {
    # Old peers do not report their settings. The matching driver initializes
    # a new binding at zero/off; do not infer settings from another phone.
    if (!$Controls) { return 0 }
    $shift=[int]$Controls.Shift
    $camera=[int]$Controls.Camera
    if ($shift -lt -100 -or $shift -gt 100 -or $camera -lt 0 -or $camera -gt 4) {
        throw 'Invalid selected phone optical control settings.'
    }
    if ($ColorMode -eq 'hevc_dovi_p81' -and $camera -ne 0) {
        throw 'Disable the selected phone camera mode before starting experimental Dolby Vision.'
    }
    # Local loopback after the IMU lease is acknowledged. Explicit values are
    # idempotent and only the active selected phone can modify them thereafter.
    foreach ($setting in @(
        @{Command="SET_IPD_SHIFT $shift"; Ack="OK:IPD_SHIFT=$shift"},
        @{Command="SET_CAM_MODE $camera"; Ack="OK:CAM_MODE=$camera"}
    )) {
        Update-PhoneTrackingLease $phoneTrackingLease
        Update-ImuSession $imuSession
        $result=Invoke-ImuSessionCommand $setting.Command $setting.Ack
        if ($result.Cancelled) { return }
        if (!$result.Ok) {
            if ($setting.Command.StartsWith('SET_CAM_MODE ') -and $result.Reply -ceq 'ERROR:camera-unavailable') {
                Write-Warning 'Selected phone requested a camera mode but Kinect camera is unavailable; camera remains off.'
                $camera=0
                break
            }
            throw 'SteamVR driver did not acknowledge selected phone optical controls. Update the matching driver and reconnect.'
        }
    }
    Write-Host "Selected phone optical settings initialized: shift $shift source pixels per eye; driver camera mode $camera."
    return $camera
}

function Get-ScaledEyeCap([int]$PhysicalCap, $Percent) {
    if ($PhysicalCap -lt 2 -or $PhysicalCap -gt 1080 -or ($PhysicalCap % 2 -ne 0)) { throw 'Invalid physical stereo ceiling.' }
    if ($null -eq $Percent -or ($Percent -isnot [int] -and $Percent -isnot [long]) -or $Percent -lt 50 -or $Percent -gt 100) { return $PhysicalCap }
    return [int][Math]::Max(2, 2 * [Math]::Floor($PhysicalCap * $Percent / 200.0))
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
# Read-only native-child stage channel. No generic stdout, QA, stderr or fallback data.
# One owned native child's stderr only; a matching marker and ordinary reason
# must both be present exactly once. No inference from generic GPU failures.
function New-NativeAdapterEvidence { return @{Marker=0;Reason=0;Invalid=$false} }
function Read-NativeAdapterEvidence($Evidence,[string]$Line) {
    if (!$Line) {return}
    if ($Line.StartsWith('GPU_NATIVE_ADAPTER_', [StringComparison]::Ordinal)) {
        if ($Evidence.Marker -ne 0 -or $Line -cnotmatch '^GPU_NATIVE_ADAPTER_V1 (200|201) END_ADAPTER\z') {
            $Evidence.Invalid=$true;return
        }
        $Evidence.Marker=[int]$Matches[1];return
    }
    if ($Line.StartsWith('GPU_NATIVE_FAILED:', [StringComparison]::Ordinal)) {
        if ($Evidence.Reason -ne 0) {$Evidence.Invalid=$true;return}
        if ($Line -ceq 'GPU_NATIVE_FAILED: matching NVIDIA adapter unavailable [200:NO_NVIDIA_ADAPTER]') {$Evidence.Reason=200}
        elseif ($Line -ceq 'GPU_NATIVE_FAILED: matching NVIDIA adapter unavailable [201:ADAPTER_LUID_MISMATCH]') {$Evidence.Reason=201}
        else {$Evidence.Invalid=$true}
    }
}
function Get-NativeAdapterEvidence($Evidence,[bool]$Exited,[int]$ExitCode,[bool]$Active) {
    if ($Exited -and $ExitCode -eq 1 -and !$Active -and !$Evidence.Invalid -and
        $Evidence.Marker -in @(200,201) -and $Evidence.Marker -eq $Evidence.Reason) {return $Evidence.Marker}
    return 0
}

# Separate terminal evidence for an owned native helper. Both exact stderr
# records are required; startup and active failures share the same stop path.
function New-NativeDeviceLossEvidence { return @{Marker=$false;Reason=$false;Invalid=$false} }
function Read-NativeDeviceLossEvidence($Evidence,[string]$Line) {
    if (!$Line) {return}
    if ($Line.StartsWith('GPU_NATIVE_DEVICE_LOSS_', [StringComparison]::Ordinal)) {
        if ($Evidence.Marker -or $Line -cne 'GPU_NATIVE_DEVICE_LOSS_V1 202 END_DEVICE') {$Evidence.Invalid=$true;return}
        $Evidence.Marker=$true;return
    }
    if ($Line.StartsWith('GPU_NATIVE_FAILED:', [StringComparison]::Ordinal)) {
        if ($Evidence.Reason -or $Line -cne 'GPU_NATIVE_FAILED: GPU device removed or reset [202:DEVICE_REMOVED]') {$Evidence.Invalid=$true;return}
        $Evidence.Reason=$true
    }
}
function Get-NativeDeviceLossEvidence($Evidence,[bool]$Exited,[int]$ExitCode) {
    return ($Exited -and $ExitCode -eq 1 -and !$Evidence.Invalid -and $Evidence.Marker -and $Evidence.Reason)
}

# Separate from device-loss and network evidence. Clock uncertainty or an
# increased sleep bias retires this native attempt; neither proves GPU removal.
function New-NativePowerEvidence { return @{Marker='';Reason='';Invalid=$false} }
function Read-NativePowerEvidence($Evidence,[string]$Line) {
    if (!$Line) {return}
    if ($Line.StartsWith('GPU_NATIVE_POWER_FENCE_', [StringComparison]::Ordinal)) {
        if ($Evidence.Marker -or $Line -cnotmatch '^GPU_NATIVE_POWER_FENCE_V1 (SLEEP_BIAS|CLOCK_UNKNOWN) END_POWER\z') {$Evidence.Invalid=$true;return}
        $Evidence.Marker=$Matches[1];return
    }
    if ($Line.StartsWith('GPU_NATIVE_FAILED:', [StringComparison]::Ordinal)) {
        if ($Evidence.Reason) {$Evidence.Invalid=$true;return}
        if ($Line -ceq 'GPU_NATIVE_FAILED: native Windows sleep bias increased') {$Evidence.Reason='SLEEP_BIAS'}
        elseif ($Line -ceq 'GPU_NATIVE_FAILED: native Windows power-clock evidence unavailable or regressed') {$Evidence.Reason='CLOCK_UNKNOWN'}
        else {$Evidence.Invalid=$true}
    }
}
function Get-NativePowerEvidence($Evidence,[bool]$Exited,[int]$ExitCode) {
    if ($Exited -and $ExitCode -eq 1 -and !$Evidence.Invalid -and $Evidence.Marker -and $Evidence.Marker -ceq $Evidence.Reason) {return $Evidence.Marker}
    return ''
}

function New-NativeStageOwner {
    return @{Generation='';Epoch=[UInt64]0;Seq=[UInt64]0;VramSeq=[UInt64]0;VramEmitted=[UInt64]0;AgeSeq=[UInt64]0;AgeEmitted=[UInt64]0;AgeBefore=[UInt64]0;AgeAfter=[UInt64]0;RateSeq=[UInt64]0;RateEmitted=[UInt64]0}
}
function Read-NativeStageLine($Owner, [string]$Line) {
    if (!$Line -or $Line.Length -gt 256) { return }
    if ($Line -cmatch '^GPU_NATIVE_ACTIVE generation=([0-9a-f]{1,16}) producer=[0-9]+ epoch=([0-9]{1,20}) codec=(?:h264|hevc)$') {
        $gen=$Matches[1];$rawEpoch=$Matches[2];$epoch=[UInt64]0
        if ($Owner.Generation -or $gen -match '^0+$' -or ![UInt64]::TryParse($rawEpoch,[ref]$epoch) -or $epoch -eq 0) {return}
        $Owner.Generation=$gen;$Owner.Epoch=$epoch
        return "VRFUSION_STAGE_OWNER_V1 $gen $epoch"
    }
    if (!$Owner.Generation) {return}
    if ($Line -cmatch '^GPU_NATIVE_EPOCH epoch=([0-9]{1,20}) black=([01])$') {
        $epoch=[UInt64]0;$black=[int]$Matches[2]
        if (![UInt64]::TryParse($Matches[1],[ref]$epoch) -or $epoch -le $Owner.Epoch -or ($epoch%2) -ne $black) {return}
        $Owner.Epoch=$epoch;$Owner.AgeBefore=[UInt64]0;$Owner.AgeAfter=[UInt64]0
        return "VRFUSION_STAGE_EPOCH_V1 $($Owner.Generation) $epoch"
    }
    # V1 has no producer identity/time; an old helper remains usable for video,
    # but unverified VRAM advice is unavailable. Never attach receipt-time ownership.
    # END_VRAM is the protocol completion delimiter: ReadLineAsync can return
    # an unterminated EOF tail, which must not turn a partial record into advice.
    if ($Line -cmatch '^GPU_NATIVE_VRAM_V2 ([0-9a-f]{1,16}) ([0-9]{1,20}) ([0-9]{1,20}) ([0-9]{1,20}) (unknown|normal|elevated|high|over_budget) ([0-9]{1,10}) ([0-9]{1,10}) ([01]) ([01]) END_VRAM\z') {
        $groups=@();for($i=1;$i -le 9;$i++){$groups+=($Matches[$i])}
        if ($groups[0] -cne $Owner.Generation) {return}
        $nums=@();foreach($i in 1,2,3,5,6){$v=[UInt64]0;if(![UInt64]::TryParse($groups[$i],[ref]$v)){return};$nums+=$v}
        # The consumer and Control Center share GetTickCount64; preserve its
        # source timestamp rather than inventing a PS5.1 receipt clock.
        if ($nums[0] -ne $Owner.Epoch -or $nums[1] -le $Owner.VramSeq -or $nums[2] -le $Owner.VramEmitted -or $nums[3] -gt [UInt32]::MaxValue -or $nums[4] -gt 1000) {return}
        $pressure=$groups[4];$suggest=$groups[7];$suppress=$groups[8]
        if (($suggest -eq '1') -ne ($pressure -in @('high','over_budget')) -or ($suppress -eq '1') -ne ($pressure -in @('elevated','high','over_budget'))) {return}
        if ($pressure -eq 'unknown' -and ($nums[3] -ne 0 -or $nums[4] -ne 0)) {return}
        $Owner.VramSeq=$nums[1];$Owner.VramEmitted=$nums[2]
        return "VRFUSION_VRAM_V2 $($groups[0]) $($nums[0]) $($nums[1]) $($nums[2]) $pressure $($nums[3]) $($nums[4]) $suggest $suppress END_VRAM"
    }
    # Rate is a self-contained bounded interval of complete local native AU
    # payload, never inferred from configured CBR or re-stamped at receipt.
    if ($Line -cmatch '^GPU_NATIVE_RATE_V1 ([0-9a-f]{1,16}) ([0-9]{1,20}) ([0-9]{1,20}) ([0-9]{1,20}) ([0-9]{1,4}) ([0-9]{1,4}) ([0-9]{1,12}) END_RATE\z') {
        $groups=@();for($i=1;$i -le 7;$i++){$groups+=($Matches[$i])}
        if($groups[0] -cne $Owner.Generation){return}
        $nums=@();for($i=1;$i -le 6;$i++){$v=[UInt64]0;if(![UInt64]::TryParse($groups[$i],[ref]$v) -or $v.ToString() -cne $groups[$i]){return};$nums+=$v}
        if($nums[0] -ne $Owner.Epoch -or ($nums[0]%2) -ne 0 -or $nums[1] -le $Owner.RateSeq -or $nums[2] -le $Owner.RateEmitted -or $nums[3] -lt 900 -or $nums[3] -gt 2500 -or $nums[2] -lt $nums[3] -or $nums[4] -lt 1 -or $nums[4] -gt 1024 -or $nums[5] -lt (5*$nums[4]) -or $nums[5] -gt (16777216*$nums[4])){return}
        $Owner.RateSeq=$nums[1];$Owner.RateEmitted=$nums[2]
        return "VRFUSION_STAGE_RATE_V1 $($Owner.Generation) $($nums -join ' ') END_RATE"
    }
    # Age counters are cumulative only within the exact scene epoch. The
    # completion delimiter protects an EOF tail from becoming a status report.
    if ($Line -cmatch '^GPU_NATIVE_AGE_DROPS_V1 ([0-9a-f]{1,16}) ([0-9]{1,20}) ([0-9]{1,20}) ([0-9]{1,20}) ([0-9]{1,20}) ([0-9]{1,20}) END_DROPS\z') {
        $groups=@();for($i=1;$i -le 6;$i++){$groups+=($Matches[$i])}
        if($groups[0] -cne $Owner.Generation){return}
        $nums=@();for($i=1;$i -le 5;$i++){$v=[UInt64]0;if(![UInt64]::TryParse($groups[$i],[ref]$v)){return};$nums+=$v}
        if($nums[0] -ne $Owner.Epoch -or ($nums[0]%2) -ne 0 -or $nums[1] -le $Owner.AgeSeq -or $nums[2] -le $Owner.AgeEmitted -or $nums[3] -lt $Owner.AgeBefore -or $nums[4] -lt $Owner.AgeAfter){return}
        $Owner.AgeSeq=$nums[1];$Owner.AgeEmitted=$nums[2];$Owner.AgeBefore=$nums[3];$Owner.AgeAfter=$nums[4]
        return "VRFUSION_STAGE_AGE_DROPS_V1 $($Owner.Generation) $($nums -join ' ') END_DROPS"
    }
    if ($Line -cnotmatch '^GPU_NATIVE_STAGE_V1 ([0-9a-f]{1,16}) ([0-9]{1,20}) ([0-9]{1,20}) ([0-9]{1,3}) ([0-9]{1,20}) ([0-9]{1,8}) ([0-9]{1,8}) ([0-9]{1,8}) ([0-9]{1,8})$') {return}
    $groups=@();for($i=1;$i -le 9;$i++){$groups+=($Matches[$i])}
    if ($groups[0] -cne $Owner.Generation) {return}
    $nums=@();for($i=1;$i -lt 9;$i++){$value=[UInt64]0;if(![UInt64]::TryParse($groups[$i],[ref]$value)){return};$nums+=$value}
    if ($nums[0] -ne $Owner.Epoch -or ($nums[0]%2) -ne 0 -or $nums[1] -le $Owner.Seq -or $nums[2] -lt 1 -or $nums[2] -gt 128 -or $nums[3] -eq 0 -or $nums[7] -gt 10000000 -or $nums[4] -gt $nums[7] -or $nums[5] -gt $nums[7] -or $nums[6] -gt $nums[7]) {return}
    $Owner.Seq=$nums[1]
    return "VRFUSION_STAGE_V1 $($Owner.Generation) $($nums -join ' ')"
}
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

function Test-NativeL4Helper([string]$Path) {
    try {
        $cap = Invoke-SessionAdb $Path @('--native-l4-capabilities') -TimeoutMs 5000 -Quiet
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines=@($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_L4_CAPS:V1=1')
    } catch [System.OperationCanceledException] { throw } catch { return $false }
}

function Get-L4ProducerIdentity {
    # Use the same unique locally registered OpenVR runtime as the render-cap
    # lease. A local UDP response, guessed PID or filename alone is not identity.
    $paths=Get-RenderCapPaths
    $expected=[IO.Path]::GetFullPath((Join-Path (Split-Path -Parent $paths.Dll) 'vrserver.exe'))
    if (!(Test-Path -LiteralPath $expected -PathType Leaf)) { throw 'L4 expected registered vrserver executable unavailable.' }
    $processes=@(Get-Process -Name 'vrserver' -ErrorAction SilentlyContinue)
    if ($processes.Count -ne 1) { throw 'L4 requires exactly one registered vrserver process.' }
    $proc=$processes[0]
    if ($proc.HasExited -or !$proc.Path -or ![string]::Equals([IO.Path]::GetFullPath($proc.Path),$expected,[StringComparison]::OrdinalIgnoreCase)) {
        throw 'L4 registered vrserver process identity unavailable.'
    }
    $id=[UInt32]$proc.Id
    $created=[UInt64]$proc.StartTime.ToUniversalTime().ToFileTimeUtc()
    if (!$id -or !$created) { throw 'L4 invalid vrserver creation identity.' }
    $again=Get-Process -Id $id -ErrorAction Stop
    if ($again.HasExited -or !$again.Path -or ![string]::Equals([IO.Path]::GetFullPath($again.Path),$expected,[StringComparison]::OrdinalIgnoreCase) -or
        [UInt64]$again.StartTime.ToUniversalTime().ToFileTimeUtc() -ne $created) {
        throw 'L4 vrserver process changed before explicit launch.'
    }
    return ('{0}:{1}' -f $id,$created)
}

# Read-only readiness hint, not authorization. The kernel-authenticated C5
# pipe independently verifies the current explicit route and mapping epoch.
function Test-C5PadReply([int]$Slot,[string]$line) {
    if ($Slot -lt 0 -or $Slot -gt 3) { return $false }
        if ($line -cnotmatch ('\APAD:SLOT={0};REQ={0};MASK=[0-9]+;SWAP=[01];LSTK=[0-9]+;RSTK=[0-9]+;AXES=-?[0-9]+,-?[0-9]+,-?[0-9]+,-?[0-9]+;AINV=-?[0-9]+,-?[0-9]+,-?[0-9]+,-?[0-9]+;MAP=([0-9]+(?:,[0-9]+){{15}})\z' -f $Slot)) { return $false }
        $mapping=$matches[1].Split(',')
        return ($mapping.Count -eq 16 -and $mapping[6] -ceq '0' -and $mapping[7] -ceq '0')
}
function Test-C5PadReady([int]$Slot) {
    $udp=$null
    try {
        $udp=[Net.Sockets.UdpClient]::new([Net.Sockets.AddressFamily]::InterNetwork)
        $udp.Connect([Net.IPAddress]::Loopback,$imuDriverPort)
        $udp.Client.ReceiveTimeout=100
        $bytes=[Text.Encoding]::ASCII.GetBytes('GET_PAD')
        [void]$udp.Send($bytes,$bytes.Length)
        $remote=[Net.IPEndPoint]::new([Net.IPAddress]::Any,0)
        $reply=$udp.Receive([ref]$remote)
        if ($reply.Length -gt 256 -or $remote.Address -ne [Net.IPAddress]::Loopback -or $remote.Port -ne $imuDriverPort) { return $false }
        $line=[Text.Encoding]::ASCII.GetString($reply)
        return (Test-C5PadReply $Slot $line)
    } catch { return $false } finally { if ($udp) { $udp.Dispose() } }
}
# Read-only overlay status is a startup hint, not an authorization or proof of
# menu visibility. The actual renderer lease remains the authenticated pipe.
function Test-C5OverlayReply([string]$line,[bool]$ReadingLock=$false,[bool]$Companion=$false) {
    $suffix=if($ReadingLock){';T5_READ=ready;C5_MENU=armed'}else{';C5_MENU=armed'}
    if($Companion){$suffix=';F1_POINTER=ready'+$suffix}
    return ($line.StartsWith('OVERLAY_OK;', [StringComparison]::Ordinal) -and
        $line.EndsWith($suffix,[StringComparison]::Ordinal) -and
        [regex]::Matches($line,'(?:^|;)C5_MENU=').Count -eq 1 -and
        [regex]::Matches($line,'(?:^|;)F1_POINTER=').Count -eq [int]$Companion -and
        $(if ($ReadingLock) { $line.EndsWith(';T5_READ=ready;C5_MENU=armed',[StringComparison]::Ordinal) -and [regex]::Matches($line,'(?:^|;)T5_READ=').Count -eq 1 } else { [regex]::Matches($line,'(?:^|;)T5_READ=').Count -eq 0 }))
}
function Test-C5OverlayReady([bool]$ReadingLock=$false,[bool]$Companion=$false) {
    $udp=$null
    try {
        $udp=[Net.Sockets.UdpClient]::new([Net.Sockets.AddressFamily]::InterNetwork)
        $udp.Connect([Net.IPAddress]::Loopback,9557);$udp.Client.ReceiveTimeout=100
        $bytes=[Text.Encoding]::ASCII.GetBytes('PING');[void]$udp.Send($bytes,$bytes.Length)
        $remote=[Net.IPEndPoint]::new([Net.IPAddress]::Any,0);$reply=$udp.Receive([ref]$remote)
        if($reply.Length -gt 1024 -or $remote.Address -ne [Net.IPAddress]::Loopback -or $remote.Port -ne 9557){return $false}
        return (Test-C5OverlayReply ([Text.Encoding]::ASCII.GetString($reply)) $ReadingLock $Companion)
    } catch {return $false} finally {if($udp){$udp.Dispose()}}
}
function Get-C5OverlayArgs([int]$Slot,[bool]$ReadingLock=$false,[int]$CompanionPort=0) {
    if ($Slot -lt 0 -or $Slot -gt 3) { throw 'View menu needs explicit slot 0-3.' }
    $identity=Get-L4ProducerIdentity
    if ($identity -cnotmatch '\A([1-9][0-9]*):([1-9][0-9]*)\z') { throw 'View menu registered runtime identity unavailable.' }
    $verb=if ($ReadingLock) { '--view-menu-reading' } else { '--view-menu' }
    if($CompanionPort -lt 0 -or $CompanionPort -gt 65535){throw 'Invalid companion port.'}
    $args=@($verb,[string]$Slot,$matches[1],$matches[2]);if($CompanionPort){$args+=@('--companion-port',[string]$CompanionPort)};return $args
}

# Read only the identity needed to disambiguate USB/Wi-Fi aliases. Values
# are compared in memory, never logged, saved, or sent to the overlay.
function Get-F1PhysicalProof([string]$Adb,[string]$Serial) {
    $reply=Invoke-SessionAdb $Adb @('-s',$Serial,'shell','getprop','ro.serialno') -TimeoutMs 2500 -Quiet
    $rows=@($reply.Lines|Where-Object {$_ -ne ''})
    if($reply.Code -ne 0 -or $reply.Cancelled -or $rows.Count -ne 1 -or $rows[0] -cnotmatch '\A[A-Za-z0-9][A-Za-z0-9_.-]{3,127}\z' -or $rows[0] -imatch '\A(?:unknown|none|null|0+)\z'){throw 'Cannot prove distinct physical companion devices.'}
    return $rows[0]
}
function Get-F1PairProof([string]$Adb,[string]$Primary,[string]$Companion) {
    $devices=@(Get-AdbDevices $Adb)
    if(!$Primary -or !$Companion -or $Primary -ieq $Companion -or $Primary -cnotin $devices -or $Companion -cnotin $devices){throw 'Both explicit ADB devices must be authorized.'}
    $a=Get-F1PhysicalProof $Adb $Primary;$b=Get-F1PhysicalProof $Adb $Companion
    if($a -ieq $b){throw 'The companion is another route to the primary phone; refused.'}
    return @{Primary=$a;Companion=$b}
}
function Get-F1ForwardRows([string]$Adb,[int]$Local) {
    $reply=Invoke-SessionAdb $Adb @('forward','--list') -TimeoutMs 2000 -FinishOnStop -Quiet
    if($reply.Code -ne 0){throw 'Cannot prove companion forward ownership.'}
    return @($reply.Lines|Where-Object {$_ -cmatch ('\A\S+ tcp:{0} \S+\z' -f $Local)})
}
function Open-F1Companion([string]$Adb,[string]$Primary,[string]$Companion,[string]$Challenge,$ExpectedProof) {
    $proof=Get-F1PairProof $Adb $Primary $Companion
    if($proof.Primary -cne $ExpectedProof.Primary -or $proof.Companion -cne $ExpectedProof.Companion){throw 'Companion device identity changed.'}
    # The exact token is entered locally on the companion and used only on
    # the selected shell route. No phone app launch or HMD service command.
    $response=Invoke-SessionAdb $Adb @('-s',$Companion,'shell','content','call','--uri','content://com.vrfusion.tracker.companion','--method','open_f1_pointer_v1','--arg',$Challenge) -TimeoutMs 3000 -Quiet
    $rows=@($response.Lines|Where-Object {$_ -ne ''})
    if($response.Code -ne 0 -or $response.Cancelled -or $rows.Count -ne 1 -or $rows[0] -cnotmatch '\AResult: Bundle\[\{companion_port=([1-9][0-9]{0,4})\}\]\z' -or [int]$matches[1] -gt 65535){throw 'Companion local gesture was not accepted. Enter the fresh challenge on the separate phone and retry explicitly.'}
    $remote=[int]$matches[1];$listener=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    try{$listener.Start();$local=[int]$listener.LocalEndpoint.Port}finally{$listener.Stop()}
    if(@(Get-F1ForwardRows $Adb $local).Count){throw 'Companion port already owned; refused.'}
    $result=Invoke-SessionAdb $Adb @('-s',$Companion,'forward','--no-rebind',"tcp:$local","tcp:$remote") -TimeoutMs 2000 -FinishOnStop -ExitCodeOnly -Quiet
    if($result.Code -ne 0){throw 'Cannot create exact companion forward.'}
    $owned=@{Serial=$Companion;Local=$local;Remote=$remote}
    try{
        $actual=@(Get-F1ForwardRows $Adb $local)
        if($actual.Count -ne 1 -or $actual[0] -cne ('{0} tcp:{1} tcp:{2}' -f $Companion,$local,$remote)){throw 'Companion forward ownership is not exact.'}
        return $owned
    }catch{try{Close-F1Companion $Adb $owned}catch{};throw 'Companion forward validation failed.'}
}
function Close-F1Companion([string]$Adb,$Owned) {
    if(!$Owned){return}
    $rows=@(Get-F1ForwardRows $Adb $Owned.Local)
    if($rows.Count -eq 0){return}
    if($rows.Count -ne 1 -or $rows[0] -cne ('{0} tcp:{1} tcp:{2}' -f $Owned.Serial,$Owned.Local,$Owned.Remote)){throw 'Companion forward ownership changed; left intact.'}
    $result=Invoke-SessionAdb $Adb @('-s',$Owned.Serial,'forward','--remove',"tcp:$($Owned.Local)") -TimeoutMs 2000 -FinishOnStop -ExitCodeOnly -Quiet
    if($result.Code -ne 0){throw 'Cannot remove the owned companion forward.'}
}
function Start-F1Overlay([string]$Exe,[string[]]$Arguments,[string]$Challenge) {
    $psi=[Diagnostics.ProcessStartInfo]::new();$psi.FileName=$Exe;$psi.WorkingDirectory=$root
    $psi.Arguments=Format-NativeArguments $Arguments;$psi.UseShellExecute=$false;$psi.CreateNoWindow=$true
    $psi.EnvironmentVariables['VRFUSION_F1_CHALLENGE']=$Challenge
    return [Diagnostics.Process]::Start($psi)
}

function Test-NativeH264Helper([string]$Path) {
    # Only a new helper explicitly implementing AVC answers this side-effect
    # free query. Old binaries reject it; HEVC never needs this probe or an
    # additional codec argument. Bound even an unexpected hung old helper.
    try {
        $cap = Invoke-SessionAdb $Path @('--capabilities') -TimeoutMs 5000 -Quiet
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_CAPS:H264=1;HEVC=1')
    } catch [System.OperationCanceledException] { throw } catch { return $false }
}

function Test-NativeCenterQpHelper([string]$Path) {
    try {
        $cap = Invoke-SessionAdb $Path @('--native-center-qp-capabilities') -TimeoutMs 5000 -Quiet
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_CENTER_QP_CAPS:V1=1')
    } catch [System.OperationCanceledException] { throw } catch { return $false }
}

function Test-NativeSdrContrastHelper([string]$Path) {
    try {
        $cap = Invoke-SessionAdb $Path @('--native-sdr-contrast-capabilities') -TimeoutMs 5000 -Quiet
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_SDR_CONTRAST_CAPS:V1=1')
    } catch [System.OperationCanceledException] { throw } catch { return $false }
}

function Test-Native10BitHelper([string]$Path) {
    # Separate exact probe preserves both the old HEVC default and the
    # already deployed H264 capability grammar. Only tested GPU conversion
    # implementations may opt into these three color modes.
    try {
        $cap = Invoke-SessionAdb $Path @('--native10-capabilities') -TimeoutMs 5000 -Quiet
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_10BIT_CAPS:SDR10=1;HDR10=1;HLG=1')
    } catch [System.OperationCanceledException] { throw } catch { return $false }
}

function Test-NativeHdr10PlusHelper([string]$Path) {
    try {
        $cap = Invoke-SessionAdb $Path @('--native-hdr10plus-capabilities') -TimeoutMs 5000 -Quiet
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_HDR10PLUS_CAPS:HDR10PLUS=1')
    } catch [System.OperationCanceledException] { throw } catch { return $false }
}

function Test-NativeDoviHelper([string]$Path) {
    try {
        $cap = Invoke-SessionAdb $Path @('--native-dovi-capabilities') -TimeoutMs 5000 -Quiet
        if ($cap.Cancelled -or $cap.Code -ne 0) { return $false }
        $lines = @($cap.Lines | Where-Object { $_ -ne '' })
        return ($lines.Count -eq 1) -and ($lines[0] -ceq 'GPU_NATIVE_DOVI_CAPS:P81=1')
    } catch [System.OperationCanceledException] { throw } catch { return $false }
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

# Initial capability selection may deliberately fall back when evidence is
# missing. After selecting a color mode, explicit negative telemetry must
# not keep an incompatible stream alive or silently renegotiate it as SDR.
function Assert-LivePhoneColorMode([string]$Mode, $Capabilities, [switch]$IntentEstablished) {
    if (!$Capabilities) { return }
    $unsupported = $false
    if ($Mode -in @('hevc10','hevc_hdr10','hevc_hlg','hevc_hdr10plus')) {
        $unsupported = ($Capabilities.Main10 -eq $false)
    }
    $types = $Capabilities.Types
    switch ($Mode) {
        'hevc_hdr10' { $unsupported = $unsupported -or ($null -ne $types -and $types -notcontains 2) }
        'hevc_hlg' { $unsupported = $unsupported -or ($null -ne $types -and $types -notcontains 3) }
        'hevc_hdr10plus' {
            $unsupported = $unsupported -or ($null -ne $types -and $types -notcontains 4) -or
                ($Capabilities.Hdr10PlusDecode -eq $false) -or
                ($IntentEstablished -and ($Capabilities.Hdr10PlusAu -eq $false -or $Capabilities.Hdr10PlusRequested -eq $false))
        }
        'hevc_dovi_p81' {
            $unsupported = ($null -ne $types -and $types -notcontains 1) -or ($Capabilities.DoviP81Decode -eq $false)
            # The exact Dolby intent, level and active decoder are checked by
            # the existing Dolby lifecycle guard below.
        }
    }
    if ($unsupported) { throw "Phone revoked support for active $Mode; stopping the owned encoder without fallback." }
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

function Close-StreamReaders($OutputReader,$ErrorReader,$OutputTask,$ErrorTask) {
    # Process.Dispose does not close caller-accessed StandardOutput/Error.
    # These readers belong only to the owned retired encoder, not the marker.
    $failure=$null
    foreach($reader in @($OutputReader,$ErrorReader)) {
        try { if ($reader) { $reader.Dispose() } } catch { if (!$failure) { $failure=$_ } }
    }
    foreach($task in @($OutputTask,$ErrorTask)) {
        try { Observe-AbandonedTask $task } catch { if (!$failure) { $failure=$_ } }
    }
    if ($failure) { throw $failure }
}

function Stop-StreamProcess($Process, [string]$StopFile, [switch]$KeepLeases) {
    $failure=$null
    try {
        if ($Process -and $StopFile -and !$Process.HasExited) {
            # The helper terminates and joins its NVENC child, and owns it in
            # a Windows kill-on-close Job. Hard stop is the bounded fallback.
            try { [IO.File]::WriteAllText($StopFile, '') }
            catch { Write-Warning "Stream helper graceful stop failed: $_" }
            try { [void](Wait-StreamExit $Process 3000 -KeepLeases:$KeepLeases) }
            catch { $failure=$_ }
        }
        try { Stop-OwnedProcess $Process -KeepLeases:($KeepLeases -and !$failure) }
        catch { if (!$failure) { $failure=$_ } else { Write-Warning "Stream child cleanup failed: $_" } }
        if ($failure) { throw $failure }
    } finally {
        if ($StopFile) { [IO.File]::Delete($StopFile) }
    }
}

# Keep the exposed process stdout alive until the marker task has completed.
# Process.Dispose does not necessarily close redirected streams accessed by
# the caller. A timed-out join must not permit a replacement marker/encoder.
function Request-FrameMarkerStop($Socket, $Cancellation) {
    try { if ($Cancellation) { $Cancellation.Cancel() } }
    finally { if ($Socket) { $Socket.Dispose() } }
}

function Complete-FrameMarkerStop($Task, $Source, $Cancellation) {
    if ($Task) {
        try { [void]$Task.Wait(1000) } catch { if (!$Task.IsCompleted) { throw } }
        if (!$Task.IsCompleted) { throw 'Frame marker relay did not stop; refusing to replace the encoder.' }
        if ($Task.IsFaulted) { $null = $Task.Exception }
    }
    try { if ($Source) { $Source.Dispose() } }
    finally { if ($Cancellation) { $Cancellation.Dispose() } }
}

function Format-FrameRate([double]$Rate) {
    return $Rate.ToString('0.###', [Globalization.CultureInfo]::InvariantCulture)
}

function Initialize-RefreshProbeObserver {
    # Native continuation: PowerShell script blocks have no I/O thread runspace.
    if (!('VrfusionTaskObserver' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Threading.Tasks;
using System.IO;
using System.IO.Pipes;
using System.Text;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.ComponentModel;
using Microsoft.Win32.SafeHandles;
public static class VrfusionTaskObserver { public static void Observe(Task task) { task.ContinueWith(t => { var ignored = t.Exception; }, TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously); } }
public sealed class VrfusionBoundedText {
    public readonly string Text;
    public readonly bool Overflow;
    internal VrfusionBoundedText(string text, bool overflow) { Text=text; Overflow=overflow; }
}
public static class VrfusionBoundedReader {
    public static Task<VrfusionBoundedText> Read(StreamReader reader, int limit) {
        if (reader == null || limit < 0 || limit > 65536) throw new ArgumentOutOfRangeException();
        // Start on a worker even for a stream whose reads complete immediately:
        // no sustained synchronous pipe drain on the launcher lease thread.
        return Task.Run(() => Drain(reader, limit));
    }
    static async Task<VrfusionBoundedText> Drain(StreamReader reader, int limit) {
        var retained = new StringBuilder(Math.Min(limit, 4096));
        var buffer = new char[4096];
        bool overflow = false;
        int count;
        while ((count = await reader.ReadAsync(buffer, 0, buffer.Length).ConfigureAwait(false)) != 0) {
            int take = Math.Min(count, limit-retained.Length);
            if (take != 0) retained.Append(buffer, 0, take);
            if (take != count) overflow = true;
            // Continue draining after overflow; transactional helpers still
            // need to deliver their process exit status without filling a pipe.
        }
        return new VrfusionBoundedText(retained.ToString(), overflow);
    }
}
public static class VrfusionAudioLeasePipe {
    [StructLayout(LayoutKind.Sequential)] struct SecurityAttributes { public int Length; public IntPtr Descriptor; public int Inherit; }
    [DllImport("advapi32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern bool ConvertStringSecurityDescriptorToSecurityDescriptor(string s, uint rev, out IntPtr descriptor, IntPtr size);
    [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr p);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern SafePipeHandle CreateNamedPipe(string name, uint open, uint mode, uint max, uint output, uint input, uint timeout, ref SecurityAttributes security);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out uint pid);
    public static NamedPipeServerStream Create(string name) {
        string sid;
        using (var identity = WindowsIdentity.GetCurrent()) sid = identity.User.Value;
        IntPtr descriptor;
        // FILE_GENERIC_READ | FILE_WRITE_DATA; exclude FILE_APPEND_DATA,
        // which aliases FILE_CREATE_PIPE_INSTANCE for named pipes.
        if (!ConvertStringSecurityDescriptorToSecurityDescriptor("D:P(A;;0x0012008B;;;"+sid+")",1,out descriptor,IntPtr.Zero)) throw new Win32Exception(Marshal.GetLastWin32Error());
        SafePipeHandle handle=null;
        try {
            var security=new SecurityAttributes { Length=Marshal.SizeOf(typeof(SecurityAttributes)), Descriptor=descriptor, Inherit=0 };
            handle=CreateNamedPipe(@"\\.\pipe\"+name,0x40080003,8,1,128,128,0,ref security);
            if(handle.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error());
            var stream=new NamedPipeServerStream(PipeDirection.InOut,true,false,handle);
            handle=null;
            return stream;
        } finally { if(handle!=null)handle.Dispose(); LocalFree(descriptor); }
    }
    public static bool IsExpectedClient(NamedPipeServerStream pipe,uint expected) { uint actual; return GetNamedPipeClientProcessId(pipe.SafePipeHandle,out actual) && actual==expected; }
}
'@
    }
}

function Observe-AbandonedTask($Task) {
    if (!$Task) { return }
    if ($Task.IsCompleted) { if ($Task.IsFaulted) { $null=$Task.Exception } }
    else { [VrfusionTaskObserver]::Observe($Task) }
}

function New-RefreshProbe([string]$Address, [int]$Port,
    [ValidateScript({ $_ -cin @('GET_STAT','CODEC H264','CODEC HEVC','CODEC HEVC_HDR10PLUS') -or $_ -cmatch '^CODEC DOVI_P81 [0-9]{1,3}(?:\.[0-9]{1,3})? [0-9a-f]{48}$' -or $_ -cmatch '^PC_(?:RENEW|STOP|VIDEO_IDLE) [0-9a-f]{32}$' })][string]$Command = 'GET_STAT',
    [ValidateRange(100,3000)][int]$RequestTimeoutMs=500) {
    return @{
        Address = $Address; Port = $Port; Clock = [Diagnostics.Stopwatch]::StartNew()
        Client = $null; Task = $null; Phase = ''; Deadline = 0L; Next = 0L; RequestTimeoutMs=$RequestTimeoutMs
        Buffer = [byte[]]::new(4096); Used = 0
        Request = [Text.Encoding]::ASCII.GetBytes(($Command + [char]10))
        ReceiptKind = if ($Command.StartsWith('PC_VIDEO_IDLE ', [StringComparison]::Ordinal)) { 'video-idle' }
            elseif ($Command.StartsWith('PC_RENEW ', [StringComparison]::Ordinal) -or $Command.StartsWith('PC_STOP ', [StringComparison]::Ordinal)) { 'session' } else { 'status' }
    }
}

function Close-RefreshProbe($Probe) {
    if ($null -eq $Probe) { return }
    $client = $Probe.Client
    $task = $Probe.Task
    $failure=$null
    try { if ($client) { $client.Dispose() } } catch { $failure=$_ }
    finally {
        try {
            if ($task) {
                if ($task.IsCompleted) { if ($task.IsFaulted) { $null = $task.Exception } }
                else { [VrfusionTaskObserver]::Observe($task) }
            }
        } catch { if (!$failure) { $failure=$_ } }
        finally {
            $Probe.Client = $null
            $Probe.Task = $null
            $Probe.Phase = ''
            $Probe.Used = 0
            $Probe.Deadline = 0L
            $Probe.Next = $Probe.Clock.ElapsedMilliseconds + 250
        }
    }
    if ($failure) { throw $failure }
}

# Every ownership/retirement query uses the one-shot selected socket. Android
# writes one reply and closes it (not HELLO_V2). A positive first line alone
# is not proof: additional contradictory bytes may be in the next TCP chunk.
# Retain a complete typed line until EOF, within the original request budget.
function Get-RefreshTypedReceipt([string]$Text,[string]$ExpectedKind,[bool]$EndOfStream) {
    $isSession=$Text.StartsWith('PC_SESSION:',[StringComparison]::Ordinal)
    $isIdle=$Text.StartsWith('PC_VIDEO_IDLE:',[StringComparison]::Ordinal)
    if (!$isSession -and !$isIdle) { return }
    $kind=if($isSession){'session'}else{'video-idle'}
    if ($kind -cne $ExpectedKind) {
        $wrong=if($ExpectedKind -ceq 'session'){@{SessionReply='INVALID'}}
            elseif($ExpectedKind -ceq 'video-idle'){@{VideoIdleReply='INVALID'}}
            else {@{StatusReceived=$false;PcLeaseAdvertised=$isSession;VideoIdleAdvertised=$isIdle;VideoIdleSupported=$false}}
        return @{Result=$wrong}
    }
    $pattern=if($isSession){'^PC_SESSION:(OWNED|MANUAL|STALE|EXPIRED|STOPPED|DENIED|INVALID|PENDING)\r?\n\z'}
        else {'^PC_VIDEO_IDLE:(IDLE|BUSY|UNKNOWN|DENIED)\r?\n\z'}
    if ($Text -cmatch $pattern) {
        $state=$Matches[1]
        if (!$EndOfStream) { return @{Pending=$true} }
        $result=if($isSession){@{SessionReply=$state}}else{@{VideoIdleReply=$state}}
        return @{Result=$result}
    }
    if (!$EndOfStream -and $Text.IndexOf([char]10) -lt 0 -and $Text.Length -lt 64) { return @{Pending=$true} }
    $invalid=if($isSession){@{SessionReply='INVALID'}}else{@{VideoIdleReply='INVALID'}}
    return @{Result=$invalid}
}

# Closing a probe resets its stored deadline, so snapshot it before closing.
# A reply consumed/dispatched too late is not a successful fresh observation.
function Complete-RefreshProbe($Probe,$Result) {
    $deadline=$Probe.Deadline
    Close-RefreshProbe $Probe
    if ($Probe.Clock.ElapsedMilliseconds -ge $deadline) { return @{Hz=$null} }
    return $Result
}

function Poll-DisplayRefresh($Probe) {
    try {
        $now = $Probe.Clock.ElapsedMilliseconds
        if (!$Probe.Client) {
            if ($now -lt $Probe.Next) { return }
            $Probe.Client = [Net.Sockets.TcpClient]::new([Net.Sockets.AddressFamily]::InterNetwork)
            $Probe.Task = $Probe.Client.ConnectAsync([Net.IPAddress]::Parse($Probe.Address), $Probe.Port)
            $Probe.Phase = 'connect'
            $Probe.Deadline = $now + $Probe.RequestTimeoutMs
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
                    if ($count -gt 0) { $Probe.Used += $count }
                    if ($Probe.Used -gt 0) {
                        $text = [Text.Encoding]::ASCII.GetString($Probe.Buffer, 0, $Probe.Used)
                        $typed=Get-RefreshTypedReceipt $text $Probe.ReceiptKind ($count -eq 0)
                        if ($typed) {
                            if (!$typed.Pending) { return (Complete-RefreshProbe $Probe $typed.Result) }
                            # A complete valid line may still be followed by extra
                            # bytes; keep reading until close, not a second socket.
                        } elseif ($count -gt 0 -and ($newline = $text.IndexOf([char]10)) -ge 0) {
                            $statusLine = $text.Substring(0, $newline).TrimEnd([char]13)
                            if (!$statusLine.StartsWith('STAT:', [StringComparison]::Ordinal)) {
                                Close-RefreshProbe $Probe
                                return @{ Hz=$null; StatusReceived=$false }
                            }
                            $leaseFields=@($statusLine.Substring(5) -split ';' | Where-Object { $_ -ceq 'PC_SESSION_V1' -or $_.StartsWith('PC_SESSION_V1=',[StringComparison]::Ordinal) })
                            $pcLeaseSupported=($leaseFields.Count -eq 1 -and $leaseFields[0] -ceq 'PC_SESSION_V1=1')
                            $idleFields=@($statusLine.Substring(5) -split ';' | Where-Object { $_ -ceq 'VIDEO_IDLE_V1' -or $_.StartsWith('VIDEO_IDLE_V1=',[StringComparison]::Ordinal) })
                            $videoIdleSupported=($idleFields.Count -eq 1 -and $idleFields[0] -ceq 'VIDEO_IDLE_V1=1')
                            $hz = Get-ReportedDisplayHz $statusLine
                            $dimensions = Get-ReportedDisplayDimensions $statusLine
                            $renderScalePercent = Get-ReportedRenderScalePercent $statusLine
                            $optical = Get-ReportedOpticalControls $statusLine
                            $hdr = Get-ReportedHdrCapabilities $statusLine
                            $audio = Get-ReportedAudioCapabilities $statusLine
                            return (Complete-RefreshProbe $Probe @{ Audio=$audio; Hz = $hz; Dimensions = $dimensions; RenderScalePercent = $renderScalePercent; Optical = $optical; PcLeaseSupported = $pcLeaseSupported; PcLeaseAdvertised = ($leaseFields.Count -gt 0); VideoIdleAdvertised=($idleFields.Count -gt 0); VideoIdleSupported=$videoIdleSupported; Hdr = $hdr; StatusReceived = $statusLine.StartsWith('STAT:', [StringComparison]::Ordinal) })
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

function Test-TransientNativeNetworkError([string]$Message) {
    # Old native binaries emitted separate immediate and SO_ERROR failures.
    return ([string]$Message) -cmatch '^(?:GPU_(?:NATIVE|QA)_FAILED: )?(?:TCP send failed/timeout(?: stage=(?:send|closed) WSA=\d{1,5})?|connect timed out/failed(?: stage=(?:connect|select|deadline|getsockopt|SO_ERROR) WSA=\d{1,5})?|connect failed|connect SO_ERROR)$'
}

function Test-StableNativeInterval($ActiveAtMs, [long]$EndMs) {
    return ($null -ne $ActiveAtMs -and $EndMs -ge [long]$ActiveAtMs -and $EndMs-[long]$ActiveAtMs -ge 20000)
}

function Get-NextStreamFailureStreak([int]$FailureStreak,[long]$RuntimeMs) {
    if ($RuntimeMs -ge 10000) { return 1 }
    return [int][Math]::Min(4,[Math]::Max(0,$FailureStreak)+1)
}

function Get-StreamRetryDelayMs([int]$FailureStreak) {
    if ($FailureStreak -le 1) { return 1000 }
    if ($FailureStreak -eq 2) { return 2000 }
    if ($FailureStreak -eq 3) { return 4000 }
    return 8000
}

function Get-NativeRetryDelayMs([int]$RetryCount) {
    if ($RetryCount -le 0) { return 15000 }
    if ($RetryCount -eq 1) { return 30000 }
    return 60000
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
        while (!(Test-Cancelled) -and $clock.ElapsedMilliseconds -lt 4000) {
            Update-ImuSession $imuSession
            Update-PhoneTrackingLease $phoneTrackingLease
            Update-PcAudioBridge $pcAudio
            $reply = Poll-DisplayRefresh $probe
            Observe-PhoneTrackingLeaseStatus $phoneTrackingLease $reply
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
$outputReader = $null; $errorReader = $null; $outLine = $null; $errLine = $null
$streamStopFile = $null
$markerSocket = $null
$markerTask = $null
$markerCts = $null
$markerInput = $null
$refreshProbe = $null
$overlayProcess = $null
$companionForward=$null; $companionProof=$null
$renderCapLease = $null
$imuSession = $null
$phoneTrackingLease = $null
$pcAudio = $null
$audioRequested = $false
$audioCleanupRequested = $false
$imuDriverPort = 9555
$forwards = @()
$serial = $null
$result = 0

try {
    :SessionBody do {
    if (!(Enter-Lock $gate 5000)) {
        $script:uiDiagnosticCode = 107
        throw 'Timed out waiting for session startup.'
    }
    try {
        if (!(Enter-Lock $owner 0)) {
            Write-Output 'VRFUSION_START status=already_running'
            break SessionBody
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

    # Compile the task observer before resource startup, never from probe
    # cleanup or an owned phone lease's shutdown path.
    Initialize-SessionPowerLifetime
    Initialize-RefreshProbeObserver
    if (Test-Cancelled) { break SessionBody }
    Assert-SessionPowerLifetime

    # Parse saved stream configuration once so preflight and launch agree.
    $savedStreamConfig=Read-SessionStreamConfig
    $streamCfg=$savedStreamConfig.Config
    $streamCfgReadFailed=$savedStreamConfig.ReadFailed
    # Recognize the reserved Dolby mode in both CLI and saved profiles.
    # Reject unsupported native sender configurations before ADB/SteamVR.
    $earlyMode = $Codec
    if (!$PSBoundParameters.ContainsKey('Codec') -and $streamCfg) {
        $earlyMode = $streamCfg.codec
    }
    $requestError=Get-LocalSessionRequestError $earlyMode $streamCfg $streamCfgReadFailed $PSBoundParameters
    if ($requestError) { throw $requestError }
    $isDoviRequested = ($earlyMode -eq 'hevc_dovi_p81')
    $doviHelper = Join-Path $root 'tools/native_nvenc/vrfusion_gpu_consumer.exe'
    $doviDll = Join-Path $root 'tools/native_nvenc/vrfusion_dovi_live.dll'
    if ($ExperimentalHdrPip) {
        if (!(Test-Path -LiteralPath $doviHelper -PathType Leaf) -or !(Test-NativeL4Helper $doviHelper)) {
            throw 'Experimental HDR PiP requires the verified native HEVC base HDR10 sender and 120-FPS source. No stream started.'
        }
        if (Test-Cancelled) { break SessionBody }
    }
    if ($ExperimentalSdrContrastPercent -gt 0 -or $ExperimentalCenterQp) {
        if (!$isWindowsHost -or !(Test-Path -LiteralPath $doviHelper -PathType Leaf) -or ($ExperimentalCenterQp -and !(Test-NativeCenterQpHelper $doviHelper)) -or (!$ExperimentalCenterQp -and !(Test-NativeSdrContrastHelper $doviHelper))) {
            throw 'Experimental native quality helper unavailable. No fallback allowed.'
        }
        if (Test-Cancelled) { break SessionBody }
    }
    $nativeDoviSupported = $false
    if ($isDoviRequested) {
        if ($isWindowsHost -and (Test-Path -LiteralPath $doviHelper -PathType Leaf) -and (Test-Path -LiteralPath $doviDll -PathType Leaf)) {
            $nativeDoviSupported = Test-NativeDoviHelper $doviHelper
        }
        if (Test-Cancelled) { break SessionBody }
        if (!$nativeDoviSupported) { throw 'Experimental Dolby Vision P8.1 requires the verified native sender and sibling DLL. No stream started; saved profile unchanged.' }
    }
    $audioRequested=[bool]($AudioPlaybackEndpoint -or $AudioMic)
    $audioCleanupRequested=$audioRequested
    $audioHelper=Join-Path $root 'tools/pc_audio/vrfusion_audio_bridge.exe'
    $localMode=if ($earlyMode) { $earlyMode } else { 'h264' }
    $setup=Get-LocalSessionPrerequisites $localMode
    foreach($check in $setup.Checks) {
        if ($check.Required -and !$check.Present) {
            if ($check.Name -ceq 'adb_helper' -and $AdbSerial) { $script:uiDiagnosticCode=110 }
            throw $check.Missing
        }
    }
    $ffmpeg=$setup.Ffmpeg
    $audioHelper=$setup.AudioHelper
    # Verify local runtime registration before even discovering/connecting
    # ADB. This reads paths only; no recovery, OpenVR API or global writes.
    if ($isWindowsHost) {
        . $setup.RenderModule
        $null=Get-RenderCapPaths
    }
    if ($ExperimentalFrameMarker -and !('VrfusionFrameMarker' -as [type])) {
        Add-Type -Path (Join-Path $root 'Video_Frame_Marker.cs')
    }
    if (Test-Cancelled) { break SessionBody }
    if (Get-Process -Name 'VRFusion_Server' -ErrorAction SilentlyContinue) {
        throw 'Close the standalone VRFusion_Server before starting the SteamVR driver; both use the same Kinect and IMU port.'
    }
    if ($DirectLan) {
        try {
            $routeSource=Get-DirectLanRouteSource $PhoneAddress
            if (!(Test-DirectLanRequest $routeSource '' $false $false) -or $routeSource -ceq $PhoneAddress -or
                ($PcAddress -and (Confirm-IPv4 $PcAddress) -cne $routeSource)) { throw 'LAN source changed or is not private.' }
            $PcAddress=$routeSource
        } catch {
            $script:uiDiagnosticCode=114
            throw 'LAN-only local route could not be verified. No ADB fallback or session start.'
        }
    }
    $adb=$setup.Adb
    $hasAdb = !$DirectLan -and (Test-Path -LiteralPath $adb -PathType Leaf)
    $devices = if ($hasAdb) { @(Get-AdbDevices $adb) } else { @() }
    if (Test-Cancelled) { break SessionBody }
    if ($AdbSerial) {
        if ($AdbSerial -notin $devices) {
            $script:uiDiagnosticCode = 110
            throw 'Selected ADB device is not connected/authorized.'
        }
        $serial = $AdbSerial
    } elseif (!$PhoneAddress) {
        # The old launcher explicitly excluded a known TV. Do not select any
        # network endpoint implicitly; use the phone IP or exact ADB serial.
        $usbDevices = @($devices | Where-Object { $_ -notmatch '[:.]' -and $_ -notmatch '^emulator-' })
        if ($usbDevices.Count -gt 1) {
            $script:uiDiagnosticCode = 111
            throw 'Multiple ADB devices found. Set VRFUSION_ADB_SERIAL or VRFUSION_PHONE_IP.'
        }
        if ($usbDevices.Count -eq 1) { $serial = $usbDevices[0] }
    } else {
        $PhoneAddress = Confirm-IPv4 $PhoneAddress
        if ($hasAdb) {
            $serial = Find-ConnectedPhone $devices $PhoneAddress
            $service = $null
            $endpoint = $null
            if (!$serial -and !(Test-Cancelled)) {
                $mdns = Invoke-SessionAdb $adb @('mdns', 'services')
                if ($mdns.Code -eq 0) {
                    $service, $endpoint = Find-WirelessDebugService $mdns.Lines $PhoneAddress
                    if ($endpoint) {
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
    if (Test-Cancelled) { break SessionBody }
    if($companionRequested){$companionProof=Get-F1PairProof $adb $serial $CompanionSerial}
    if ($serial) {
        # USB forwards point at loopback; IMU comes from the physical phone.
        # Reject any supplied IP that conflicts with the exact ADB device.
        $selectedWifi = $null
        if ($serial -match '^(\d+\.\d+\.\d+\.\d+):\d+$') {
            $selectedWifi=Confirm-IPv4 $matches[1]
        } elseif ($endpoint -and $service -ceq $serial -and $endpoint -match '^(\d+\.\d+\.\d+\.\d+):\d+$') {
            $selectedWifi=Confirm-IPv4 $matches[1]
        } else {
            $reply = Invoke-SessionAdb $adb @('-s', $serial, 'shell', 'ip -4 addr show wlan0') -TimeoutMs 2500
            if ($reply.Cancelled) { break SessionBody }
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

    # Precompile only the managed render-cap adapter before claiming a short
    # Android lease. Cold Add-Type may block in an otherwise healthy startup.
    # This does not load OpenVR, start SteamVR or alter settings before the
    # existing phone capability and ownership checks (including Dolby Vision).
    if ($ExperimentalHdrPip -and !$serial) { throw 'Experimental HDR PiP requires the exact selected ADB phone. No unowned stream started.' }
    if ($audioRequested -and !$serial) {
        throw 'Requested phone audio requires the selected ADB PC tracking lease (USB or wireless ADB). No audio capture started.'
    }
    if ($isWindowsHost) {
        Initialize-VrfusionRenderCapApiType
    }
    if (Test-Cancelled) { break SessionBody }
    $isUsb = $serial -and $serial -notmatch '[:.]' -and $serial -notmatch '^emulator-'
    $target = "tcp://$($PhoneAddress):6004"
    $statusAddress = $PhoneAddress
    $statusPort = 9552
    if ($serial) {
        if ($isUsb) {
            # ADB TCP cannot forward the phone-to-PC UDP IMU channel.
            $sessionPorts=@(6004,9552)
            if ($audioRequested) { $sessionPorts+=6005 }
            foreach ($port in $sessionPorts) {
                if (Test-Cancelled) { break SessionBody }
                # Let a quick in-flight create return its ACK before cleanup.
                # If it times out, never assume ownership of an unconfirmed mapping.
                $reply = Invoke-SessionAdb $adb @('-s', $serial, 'forward', '--no-rebind', "tcp:$port", "tcp:$port") -TimeoutMs 3000 -FinishOnStop -ExitCodeOnly
                if ($reply.Code -eq 124) { throw "ADB did not confirm the TCP forward for port $port; mapping ownership is unknown." }
                if ($reply.Code -ne 0) { throw "Cannot create ADB TCP forward for port $port." }
                $forwards += $port
                Assert-SessionPowerLifetime
            }
            $target = 'tcp://127.0.0.1:6004'
            $statusAddress = '127.0.0.1'
        }
        if (Test-Cancelled) { break SessionBody }
        $phoneTrackingLease=New-PhoneTrackingLease $statusAddress $statusPort
        $phoneTrackingLease.AudioRequested=$audioRequested
        $reply = Invoke-SessionAdb $adb @('-s', $serial, 'shell', "input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard; am start --user 0 -n com.vrfusion.tracker/.MainActivity && am start-foreground-service --user 0 -a com.vrfusion.tracker.PC_START -p com.vrfusion.tracker --es extra_pc_session $($phoneTrackingLease.Token) --es extra_ip $PcAddress") -ExitCodeOnly
        if ($reply.Cancelled) { break SessionBody }
        # A legacy APK has no package-scoped PC_START action. Do not start
        # its old, unconditional service; an already-running manual tracker
        # is still usable (confirmed by the selected status endpoint).
        if ($reply.Code -ne 0) { Write-Warning 'Android PC-start action unavailable; checking whether independent tracking is already active.' }
        Confirm-PhoneTrackingLease $phoneTrackingLease
    } else {
        if ($DirectLan) { Write-Host "Using LAN only: manually open VRFusion on the phone, enter PC address $PcAddress and start tracking. ADB disabled." }
        else { Write-Host "Using Wi-Fi: open VRFusion on $PhoneAddress and configure the PC address on the phone." }
    }

    if (Test-Cancelled) { break SessionBody }
    if ($audioRequested -and !$phoneTrackingLease) {
        throw 'Requested phone audio requires the selected ADB PC tracking lease (USB or wireless ADB). No audio capture started.'
    }
    $sessionPrerequisites = {
    if ($phoneTrackingLease) { $phoneTrackingLease.Phase='steamvr-prepare' }
    if ($isWindowsHost) { Prepare-VrfusionRenderCapLease -Heartbeat { Update-PhoneTrackingLease $phoneTrackingLease; Update-ImuSession $imuSession } }
    if (Test-Cancelled) { break SessionBody }
    if ($phoneTrackingLease) { $phoneTrackingLease.Phase='steamvr-start' }
    $coldSteamVrClock=$null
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
        if (Test-Cancelled) { break SessionBody }
        if ($isWindowsHost) { $coldSteamVrClock=[Diagnostics.Stopwatch]::StartNew() }
        Start-Process -FilePath $steamPath -ArgumentList '-applaunch 250820'
        if ($isWindowsHost) {
            # Cold Steam startup can outlive a process-only wait. The render
            # cap gate waits for both processes AND the verified active HMD,
            # using this one deadline and the existing owned-lease heartbeat.
            Write-Host 'Waiting up to 45 seconds for SteamVR and the verified VRFusion headset.'
        } else {
            $readyClock = [Diagnostics.Stopwatch]::StartNew()
            while (!(Test-Cancelled) -and $readyClock.ElapsedMilliseconds -lt 6000) {
                if ((Get-Process -Name 'vrserver' -ErrorAction SilentlyContinue) -and
                        (Get-Process -Name 'vrcompositor' -ErrorAction SilentlyContinue)) {
                    break
                }
                Wait-Session 200
            }
        }
    }
    if (Test-Cancelled) { break SessionBody }
    Update-PhoneTrackingLease $phoneTrackingLease

    if ($isWindowsHost) {
        if ($phoneTrackingLease) { $phoneTrackingLease.Phase='steamvr-render-cap' }
        $renderCapLease=Start-VrfusionRenderCapLease $requestedEyeCap -ColdStartupClock $coldSteamVrClock -Heartbeat { Update-PhoneTrackingLease $phoneTrackingLease; Update-ImuSession $imuSession }
        if (Test-Cancelled) { break SessionBody }
        if (!$renderCapLease) { throw 'SteamVR render recommendation ceiling not established.' }
    }
    Update-PhoneTrackingLease $phoneTrackingLease
    if ($phoneTrackingLease) { $phoneTrackingLease.Phase='overlay-start' }
    $overlayExe = Find-ReleaseExe 'vrfusion_overlay'
    if (!$viewMenuRequested -and $overlayExe -and !(Get-Process -Name 'vrfusion_overlay' -ErrorAction SilentlyContinue)) {
        $overlayProcess = Start-Process -FilePath $overlayExe -WorkingDirectory $root -WindowStyle Hidden -PassThru
    }
    Update-PhoneTrackingLease $phoneTrackingLease
    if (Test-Cancelled) { break SessionBody }
    if ($phoneTrackingLease) { $phoneTrackingLease.Phase='control-center-start' }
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
    if ($viewMenuRequested) {
        if (!$isWindowsHost -or !$overlayExe -or (Get-Process -Name 'vrfusion_overlay' -ErrorAction SilentlyContinue)) { throw 'View menu requires one new owned Windows overlay; existing overlay will not be stopped.' }
        # Control Center applies its existing mapping on driver connection. Do
        # not change mappings or select a controller on the user's behalf.
        $menuWait=[Diagnostics.Stopwatch]::StartNew()
        $ready=$false
        while (!(Test-Cancelled) -and $menuWait.ElapsedMilliseconds -lt 3000) {
            Update-PhoneTrackingLease $phoneTrackingLease; Update-ImuSession $imuSession
            if (Test-C5PadReady $ViewMenuSlot) { $ready=$true;break }
            Wait-Session 100
        }
        if (Test-Cancelled) { break SessionBody }
        if (!$ready) { throw 'View menu requires the selected connected slot and explicit unmapped Back/Start. No mapping was changed.' }
        $companionPort=0
        if($companionRequested){$companionForward=Open-F1Companion $adb $serial $CompanionSerial $companionChallenge $companionProof;$companionPort=$companionForward.Local; $companionProof=$null}
        $menuArgs=Get-C5OverlayArgs $ViewMenuSlot ([bool]$ViewMenuReadingLock) $companionPort
        if (Get-Process -Name 'vrfusion_overlay' -ErrorAction SilentlyContinue) { throw 'An existing overlay appeared; view menu refused.' }
        if($companionRequested){$overlayProcess=Start-F1Overlay $overlayExe $menuArgs $companionChallenge;$companionChallenge=$null}
        else{$overlayProcess=Start-Process -FilePath $overlayExe -ArgumentList $menuArgs -WorkingDirectory $root -WindowStyle Hidden -PassThru}
        $menuWait.Restart();$ready=$false
        while (!(Test-Cancelled) -and !$overlayProcess.HasExited -and $menuWait.ElapsedMilliseconds -lt 2500) {
            Update-PhoneTrackingLease $phoneTrackingLease; Update-ImuSession $imuSession
            if(Test-C5OverlayReady ([bool]$ViewMenuReadingLock) $companionRequested){$ready=$true;break}
            Wait-Session 50
        }
        if (Test-Cancelled) { break SessionBody }
        if (!$ready -or $overlayProcess.HasExited) { throw 'View menu did not establish its local owner; explicit Start refused.' }
    }
    Update-PhoneTrackingLease $phoneTrackingLease
    if (Test-Cancelled) { break SessionBody }

    }
    $sessionPrerequisitesStarted = $false

    $streamCodec = 'h264'
    $streamBitrate = 20
    $maxStreamFps = 120.0
    if ($streamCfgReadFailed) {
        Write-Warning 'Cannot read stream configuration; using defaults for invalid values.'
    } elseif ($streamCfg) {
        if ($streamCfg.codec -in @('h264','hevc','hevc10','hevc_hdr10','hevc_hlg','hevc_hdr10plus','hevc_dovi_p81')) { $streamCodec = [string]$streamCfg.codec }
        if (Test-StreamBitrateValue $streamCfg.bitrate_mbps) { $streamBitrate = [int]$streamCfg.bitrate_mbps }
        if (($streamCfg.fps -is [int] -or $streamCfg.fps -is [long] -or $streamCfg.fps -is [double] -or $streamCfg.fps -is [decimal]) -and
                $streamCfg.fps -ge 1 -and $streamCfg.fps -le 240) { $maxStreamFps = [double]$streamCfg.fps }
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
    if ($phoneTrackingLease) { $phoneTrackingLease.Phase='phone-display' }
    $initialClock = [Diagnostics.Stopwatch]::StartNew()
    while (!(Test-Cancelled) -and $initialClock.ElapsedMilliseconds -lt 2000) {
        Update-PhoneTrackingLease $phoneTrackingLease
        $sample = Poll-DisplayRefresh $refreshProbe
        if ($null -ne $sample) {
            Observe-PhoneTrackingLeaseStatus $phoneTrackingLease $sample -AllowInitialReconfirm
            if ($sample.StatusReceived) { $initial = $sample }
            if ($sample.Dimensions) { $displayDimensions = $sample.Dimensions }
            Assert-PhoneDecoderMode $colorMode $initial.Hdr
            if ($null -ne $sample.Hz) {
                $refreshState.Rate = Get-InitialStreamFps $fpsCeiling $sample.Hz
                $refreshState.ConfirmedHz = [double]$sample.Hz
                if ((!$isWindowsHost -or $displayDimensions) -and (!$audioRequested -or (Test-PhoneAudioReady $sample.Audio))) { break }
            }
        }
        Start-Sleep -Milliseconds 25
    }
    if (Test-Cancelled) { break SessionBody }
    Confirm-PhoneTrackingLeaseForVideo $phoneTrackingLease $initial
    if($ExclusivePrimary -and (!$phoneTrackingLease -or $phoneTrackingLease.Mode -cne 'Owned' -or !$phoneTrackingLease.VideoIdleSupported)){
        throw 'Exclusive primary requires modern exact phone ownership and decoder-idle support; no video encoder started.'
    }
    if (Test-Cancelled) { break SessionBody }
    if ($audioRequested -and ($phoneTrackingLease.Mode -notin @('Owned','Manual') -or !(Test-PhoneAudioReady $initial.Audio))) {
        throw 'Selected phone did not confirm authenticated duplex audio readiness. Update VRFusion on the phone; no microphone or PC audio started.'
    }
    $phoneEyeCap=Get-SquareEyeCap $displayDimensions
    if ($isWindowsHost -and $null -eq $phoneEyeCap -and $serial) {
        # Old APK: exact selected ADB device only, no implicit network/other
        # phone. Read physical and any narrower Android display override.
        $displayReply=Invoke-SessionAdb $adb @('-s',$serial,'shell','wm size') -TimeoutMs 2000
        if (Test-Cancelled) { break SessionBody }
        if ($displayReply.Code -eq 0) { $phoneEyeCap=Get-AdbDisplayCap $displayReply.Lines }
        if ($null -ne $phoneEyeCap) { Write-Host "Legacy phone display dimensions verified through selected ADB; ceiling $phoneEyeCap px per eye." }
    }
    if ($isWindowsHost -and $null -eq $phoneEyeCap) {
        throw 'Selected phone display dimensions unavailable. Update VRFusion on the phone or connect the exact ADB device; no uncapped SteamVR stream started.'
    }
    if ($phoneEyeCap) {
        $requestedEyeCap=Get-ScaledEyeCap $phoneEyeCap $initial.RenderScalePercent
        Write-Host "Selected phone physical stereo square ceiling: $phoneEyeCap px per eye; transport unchanged."
        if ($requestedEyeCap -lt $phoneEyeCap) {
            Write-Host "Linked optical scale $($initial.RenderScalePercent)%: requested SteamVR ceiling $requestedEyeCap px per eye for this session."
        }
    }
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
        if ($ExperimentalHdrPip) { throw 'Experimental HDR PiP requires confirmed HDR10 and Main10 support. No fallback allowed.' }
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
    if ($ExperimentalHdrPip -and $null -eq $refreshState.ConfirmedHz) { throw 'Experimental HDR PiP requires confirmed phone refresh. No fallback allowed.' }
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
    if ($phoneTrackingLease) { $phoneTrackingLease.Phase='encoder-capabilities' }
    $nativeHelper = Join-Path $root 'tools/native_nvenc/vrfusion_gpu_consumer.exe'
    $nativeAvailable = $isWindowsHost -and (Test-Path -LiteralPath $nativeHelper -PathType Leaf)
    $phoneIntentKnown = ($initial.Hdr.HdrIntentFieldsPresent -eq $true)
    $phoneDoviIntentKnown = ($initial.Hdr.DoviIntentFieldsPresent -eq $true)
    $nativeH264Supported = $false
    $h264PhoneConfirmed = ($initial.Hdr.H264Decode -eq $true)
    if ($requestedColorMode -eq 'h264' -and !$ExperimentalFrameMarker -and $inputFps -eq 120) {
        if ($nativeAvailable) { $nativeH264Supported = Test-NativeH264Helper $nativeHelper }
        if (Test-Cancelled) { break SessionBody }
        if (!$nativeH264Supported) { Write-Warning 'Native GPU H264 capability not confirmed by the installed helper; using compatible FFmpeg H264.' }
    }
    if ($ExperimentalHdrPip -and $colorMode -cne "hevc_hdr10") { throw "Experimental HDR PiP phone HDR10 capability not established. No fallback allowed." }
    $native10Mode = Get-Native10Mode $colorMode
    $native10Supported = $false
    # $colorMode is validated above; an unconfirmed HDR request that fell back
    # to SDR never re-enters a native HDR mode.
    if ($native10Mode -and !$ExperimentalFrameMarker -and $inputFps -eq 120) {
        if ($nativeAvailable) { $native10Supported = Test-Native10BitHelper $nativeHelper }
        if (Test-Cancelled) { break SessionBody }
        if (!$native10Supported) { Write-Warning "Native GPU $colorMode capability not confirmed by the installed helper; using compatible FFmpeg Main10." }
    }
    $nativeHdr10PlusSupported = $false
    if ($colorMode -eq 'hevc_hdr10plus') {
        if ($nativeAvailable -and $inputFps -eq 120) {
            $nativeHdr10PlusSupported = Test-NativeHdr10PlusHelper $nativeHelper
        }
        if (Test-Cancelled) { break SessionBody }
        $fpsCeiling = Get-StreamFpsCeiling $colorMode $inputFps $maxStreamFps $nativeHdr10PlusSupported
        $refreshState.Rate = [Math]::Min($fpsCeiling, [double]$refreshState.Rate)
        if ($nativeHdr10PlusSupported) {
            Write-Host 'Experimental HDR10+: native GPU SDR-to-PQ conversion and sampled per-picture dynamic metadata.'
        } else {
            Write-Warning 'Native GPU HDR10+ capability unavailable; using experimental raw HDR10+ helper at up to 60 FPS.'
        }
    }
    $nativeFailed = $false
    $nativeAdapterRevision=[UInt64]0
    $nativeNetworkRetryCount = 0
    $nativeRetryClock = $null
    $nativeRetryDelayMs = 0
    $streamFailureStreak = 0
    $hadVideoChild=$false
    $driverCameraMode=0
    $driverDisplayPolling=$false
    $driverDisplayClock=[Diagnostics.Stopwatch]::StartNew()
    $nativeMissingLogged = $false
    $nativeTarget = [uri]$target
    $pendingDoviConfig = $null
    Write-Host 'Square stereo (2160x1080) requires the matching SteamVR driver. If no video arrives after an update, restart SteamVR.'
    while (!(Test-Cancelled)) {
        if ($colorMode -eq 'hevc_hdr10plus' -and $nativeFailed) {
            $fpsCeiling = Get-StreamFpsCeiling $colorMode $inputFps $maxStreamFps
            $refreshState.Rate = [Math]::Min($fpsCeiling, [double]$refreshState.Rate)
            $refreshState.Pending = $null; $refreshState.Count = 0
        }
        Update-ImuSession $imuSession
        Update-PhoneTrackingLease $phoneTrackingLease
        Update-PcAudioBridge $pcAudio
        if ($renderCapLease) { Test-VrfusionRenderCapLease $renderCapLease }
        $reply = Poll-DisplayRefresh $refreshProbe
        if ($null -ne $reply) {
            Observe-PhoneTrackingLeaseStatus $phoneTrackingLease $reply
            $newEyeCap=Get-SquareEyeCap $reply.Dimensions
            if ($renderCapLease -and $newEyeCap -and $newEyeCap -lt $renderCapLease.Cap) { throw 'Phone display resolution decreased; restart the session to establish the smaller SteamVR ceiling.' }
            Assert-PhoneDecoderMode $colorMode $reply.Hdr
            Assert-LivePhoneColorMode $colorMode $reply.Hdr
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
            # Reuse only the same-rate record once after startup prerequisites;
            # still obtain a fresh phone ACK before opening a peer.
            if ($pendingDoviConfig -and $pendingDoviConfig.Rate -eq $refreshState.Rate) { $doviConfig=$pendingDoviConfig.Record }
            else { $doviConfig = Get-NativeDoviConfig $nativeHelper $refreshState.Rate $streamBitrate }
            $pendingDoviConfig=$null
            if (Test-Cancelled) { break SessionBody }
        }
        if ($phoneTrackingLease) { $phoneTrackingLease.Phase='phone-codec' }
        $intentReply = Invoke-PhoneCodecIntent $statusAddress $statusPort $colorMode $phoneIntentKnown $phoneDoviIntentKnown $doviConfig $refreshState.Rate
        if (Test-Cancelled) { break SessionBody }
        if ($null -ne $intentReply) {
            Assert-PhoneDecoderMode $colorMode $intentReply.Hdr
            Assert-LivePhoneColorMode $colorMode $intentReply.Hdr -IntentEstablished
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
                $pendingDoviConfig=@{Rate=$doviAckRate;Record=$doviConfig}
                continue
            }
        }
        # Start requested audio after selected phone/SteamVR preflight but
        # before the short IMU lease: cold Windows process startup can block.
        if ($phoneTrackingLease) { $phoneTrackingLease.Phase='audio-start' }
        if ($audioRequested -and !$pcAudio) {
            Update-PhoneTrackingLease $phoneTrackingLease
            $pcAudio=Start-PcAudioBridge $audioHelper $statusAddress $AudioPlaybackEndpoint ([bool]$AudioMic) $AudioMicRenderEndpoint $phoneTrackingLease ([bool]$AudioCaptureClockEvidence) ([bool]$AudioRenderClockEvidence)
            $audioClock=[Diagnostics.Stopwatch]::StartNew()
            while (!(Test-Cancelled) -and !$pcAudio.Active -and $audioClock.ElapsedMilliseconds -lt 5000) {
                Update-ImuSession $imuSession; Update-PhoneTrackingLease $phoneTrackingLease
                Update-PcAudioBridge $pcAudio
                Start-Sleep -Milliseconds 25
            }
            if (Test-Cancelled) { break SessionBody }
            if (!$pcAudio.Active) { throw 'Requested audio bridge did not authenticate and initialize within five seconds.' }
        }
        if ($phoneTrackingLease) { $phoneTrackingLease.Phase='imu-bind' }
        if (!$imuSession) {
            $imuSession=New-ImuSession $PhoneAddress -Exclusive:$ExclusivePrimary
            Bind-ImuSession $imuSession
            if (Test-Cancelled) { break SessionBody }
            if (!$imuSession.Bound) { throw 'Selected phone IMU binding was not established.' }
            Update-PhoneTrackingLease $phoneTrackingLease
            if ($phoneTrackingLease) { $phoneTrackingLease.Phase='optical-init' }
            $opticalControls=if ($intentReply -and $intentReply.Optical) { $intentReply.Optical } elseif ($initial) { $initial.Optical }
            if ($ExperimentalHdrPip) {
                # Do not send SET_CAM_MODE (or infer a camera mode from saved phone
                # controls). IMU binding may have reset the old selection. Only a
                # new manual selection on the owned phone can make PiP ready.
                Write-Host 'Select PiP manually on the selected phone. Waiting for the actual ready driver mode (no automatic camera activation).'
                $l4Wait=[Diagnostics.Stopwatch]::StartNew()
                $driverDisplay=$null
                while (!(Test-Cancelled) -and $l4Wait.ElapsedMilliseconds -lt 20000) {
                    Update-ImuSession $imuSession
                    Update-PhoneTrackingLease $phoneTrackingLease
                    Update-PcAudioBridge $pcAudio
                    if ($renderCapLease) { Test-VrfusionRenderCapLease $renderCapLease }
                    $driverDisplay=Read-DriverDisplayControls
                    if ($driverDisplay -and $driverDisplay.Camera -eq 4 -and $driverDisplay.Ready) { break }
                    Start-Sleep -Milliseconds 100
                }
                if (Test-Cancelled) { break SessionBody }
                if (!$driverDisplay -or $driverDisplay.Camera -ne 4 -or !$driverDisplay.Ready) { throw 'Explicit HDR PiP requires a manually selected, ready PiP camera. No fallback allowed.' }
                $driverCameraMode=4
            } else {
                $driverCameraMode=Initialize-SelectedPhoneOpticalControls $opticalControls $colorMode
                if (Test-Cancelled) { break SessionBody }
                $driverDisplay=Read-DriverDisplayControls
            }
            $driverDisplayPolling=($null -ne $driverDisplay) -or ($null -ne $opticalControls)
            $driverCameraMode=Get-AppliedCameraMode $driverCameraMode $driverDisplay
            $driverDisplayClock.Restart()
        } else { Update-ImuSession $imuSession }
        Update-PhoneTrackingLease $phoneTrackingLease
        if (Test-Cancelled) { break SessionBody }
        if ($phoneTrackingLease) { $phoneTrackingLease.Phase='encoder-start' }
        $streamFps = $refreshState.Rate
        $nativeCompatible = Test-NativeStreamMode $requestedColorMode $inputFps $streamFps $refreshState.ConfirmedHz ([bool]$ExperimentalFrameMarker) ($nativeH264Supported -and $h264PhoneConfirmed) $native10Supported $nativeHdr10PlusSupported $nativeDoviSupported
        # Kinect camera composition uses the compatible raw path. Switching
        # only the owned encoder for an explicit camera request avoids a
        # native timeout and restores the GPU path when the camera is off.
        $nativeCameraMode=if($ExperimentalHdrPip){4}else{0}
        $useNative = $nativeAvailable -and !$nativeFailed -and $nativeCompatible -and $driverCameraMode -eq $nativeCameraMode
        if ($ExperimentalHdrPip -and (!$useNative -or !$native10Supported -or $colorMode -cne "hevc_hdr10")) { throw "Experimental HDR PiP local native route not ready. No fallback allowed." }
        if ($ExperimentalCenterQp -and (!$useNative -or $colorMode -cne 'h264' -or !(Test-SdrContrastRequest 1 $colorMode $streamFps $streamBitrate $inputFps ([bool]$ExperimentalFrameMarker)))) {
            throw 'Experimental center QP native route incompatible or unavailable. No fallback allowed.'
        }
        if ($ExperimentalSdrContrastPercent -gt 0 -and (!$useNative -or !(Test-SdrContrastRequest $ExperimentalSdrContrastPercent $colorMode $streamFps $streamBitrate $inputFps ([bool]$ExperimentalFrameMarker)))) {
            throw 'Experimental SDR contrast native route incompatible or unavailable. No fallback allowed.'
        }
        if ($driverCameraMode -ne 0 -and !$ExperimentalHdrPip) { Write-Host 'Driver confirmed Kinect camera mode; using compatible stream path while camera is on.' }
        if ($colorMode -eq 'hevc_dovi_p81' -and !$useNative) { throw 'Native Dolby Vision P8.1 path unavailable; no SDR or HEVC fallback allowed.' }
        if ($nativeCompatible -and !$nativeAvailable -and !$nativeMissingLogged -and $driverCameraMode -eq 0) {
            Write-Warning 'Native GPU HEVC helper unavailable; using compatible FFmpeg raw stream.'
            $nativeMissingLogged = $true
        }
        if ($colorMode -eq 'hevc_hdr10plus' -and !$useNative) {
            # Legacy/unknown refresh and unsupported helpers must never feed
            # raw HDR10+ faster than the validated 60-FPS software path.
            $streamFps = [Math]::Min(60.0, [double]$streamFps)
            if (!$hdrRuntime) { $hdrRuntime = Get-Hdr10PlusRuntime $root }
            if (Test-Cancelled) { break SessionBody }
            Write-Host 'Experimental raw HDR10+: SDR converted to PQ and measured sampled dynamic metadata, capped at 60 FPS.'
        }
        $rateText = Format-FrameRate $streamFps
        $sourceText = Format-FrameRate $inputFps
        $filterParts = @()
        if ($inputFps -ne $streamFps) { $filterParts += "fps=$rateText" }
        if ($colorFilter) { $filterParts += $colorFilter }
        $fpsArgs = if ($filterParts.Count -gt 0) { @('-vf', ($filterParts -join ',')) } else { @('-r', $rateText) }
        # Match native lround(fps/4) and the CPU fixture at half-frame ties.
        $gop = [Math]::Max(1, [int][Math]::Round($streamFps / 4, [MidpointRounding]::AwayFromZero))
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
            if ($ExperimentalHdrPip) { $nativeArgs += @('--experimental-l4-producer',(Get-L4ProducerIdentity)) }
            if ($ExperimentalCenterQp) { $nativeArgs += @('--experimental-center-qp','1') }
            if ($ExperimentalSdrContrastPercent -gt 0) {
                $nativeArgs += @('--experimental-sdr-contrast-percent', [string]$ExperimentalSdrContrastPercent)
            }
            $psi.FileName = $nativeHelper
            $psi.Arguments = Format-NativeArguments $nativeArgs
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
            $psi.Arguments = Format-NativeArguments $helperArgs
        } else {
            $psi.FileName = $ffmpeg
            $psi.Arguments = Format-NativeArguments $ffArgs
        }
        $psi.WorkingDirectory = $root
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.CreateNoWindow = $true

        $nativeStageOwner=New-NativeStageOwner
        $nativeAdapterEvidence=New-NativeAdapterEvidence
        $nativeDeviceLossEvidence=New-NativeDeviceLossEvidence
        $nativePowerEvidence=New-NativePowerEvidence
        [Console]::WriteLine()
        [Console]::WriteLine('VRFUSION_STAGE_CLEAR_V1')
        if ($useNative) {
            $nativeAdapterRevision++
            [Console]::WriteLine("VRFUSION_ADAPTER_V1 $nativeAdapterRevision 0 END_ADAPTER")
        }
        Update-PhoneTrackingLease $phoneTrackingLease
        if (Test-Cancelled) { break SessionBody }
        if ($hadVideoChild -and !(Wait-OwnedVideoIdle $phoneTrackingLease)) {break SessionBody}
        if (Test-Cancelled) { break SessionBody }
        try { $ffmpegProcess = [Diagnostics.Process]::Start($psi);$hadVideoChild=$true }
        catch {
            if ($ExperimentalCenterQp -or $ExperimentalHdrPip) { throw }
            if (!$useNative -or $colorMode -eq 'hevc_dovi_p81' -or $ExperimentalSdrContrastPercent -gt 0) { throw }
            $fallbackName = if ($colorMode -eq 'hevc_hdr10plus') { 'raw HDR10+ helper (up to 60 FPS)' } else { 'FFmpeg' }
            Write-Warning "Native GPU $colorMode could not start: $_. Falling back to $fallbackName for this session."
            $nativeFailed = $true
            if ($streamStopFile) { [IO.File]::Delete($streamStopFile); $streamStopFile = $null }
            continue
        }
        $outLine = $null; $errLine = $null
        $outputReader = $null; $errorReader = $null
        $markerTask = $null
        $markerCts = $null
        $markerInput = $null
        if ($ExperimentalFrameMarker) {
            $markerSocket = [Net.Sockets.TcpClient]::new()
            $markerCts = [Threading.CancellationTokenSource]::new()
            $markerInput = $ffmpegProcess.StandardOutput.BaseStream
            $markerTask = [VrfusionFrameMarker]::StartProcessOutput($markerInput,
                $markerSocket, $markerTarget.Host, $markerTarget.Port, ($streamCodec -eq 'hevc'), $markerCts.Token)
        } else {
            $outputReader = $ffmpegProcess.StandardOutput
            $outLine = $outputReader.ReadLineAsync()
        }
        $errorReader = $ffmpegProcess.StandardError
        $errLine = $errorReader.ReadLineAsync()
        $lastError = $null; $nativeFailureText = $null
        $plannedRateChange = $false
        $nativeActive = $false
        $nativeActiveAtMs = $null
        $streamExitAtMs = $null
        $nativeStartupTimeout = $false
        if ($phoneTrackingLease) { $phoneTrackingLease.Phase='streaming' }
        $nativeStartupClock = [Diagnostics.Stopwatch]::StartNew()
        $exitDrainClock = $null
        $doviReceiverActive = $false
        $doviReceiverLastAck = $null
        while (!(Test-Cancelled)) {
            Assert-SessionPowerLifetime
            if ($markerTask -and $markerTask.IsFaulted) { break }
            # Drain both pipes without blocking on an encoder awaiting its input.
            if ($outLine -and $outLine.IsCompleted) {
                $line = $outLine.GetAwaiter().GetResult()
                $outLine = if ($null -ne $line) { $outputReader.ReadLineAsync() }
                if ($useNative -and !$ffmpegProcess.HasExited) {
                    $stageLine=Read-NativeStageLine $nativeStageOwner $line
                    if($stageLine){[Console]::WriteLine();[Console]::WriteLine($stageLine)}
                }
                if ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_ACTIVE(?:\s|$)') {
                    if (!$nativeActive) { $nativeActiveAtMs = $nativeStartupClock.ElapsedMilliseconds }
                    $nativeActive = $true; Write-Host "Native GPU $colorMode active."
                } elseif ($useNative -and $ExperimentalCenterQp -and $line -ceq 'GPU_NATIVE_CENTER_QP_ACTIVE') {
                    Write-Host 'Experimental center QP: first weighted scene frame sent.'
                } elseif ($useNative -and $ExperimentalSdrContrastPercent -gt 0 -and
                    $line -ceq "GPU_NATIVE_SDR_CONTRAST_ACTIVE percent=$ExperimentalSdrContrastPercent") {
                    Write-Output ("VRFUSION_CONTRAST_V1 {0}" -f $ExperimentalSdrContrastPercent)
                    Write-Host "Experimental SDR contrast: first enhanced scene frame sent (strength $ExperimentalSdrContrastPercent%)."
                } elseif ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_PROGRESS\b.*\bfps=([0-9.]+)(?:\s|$)') {
                    [Console]::Write(([char]13 + "[VR native] FPS: $($matches[1])    "))
                } elseif ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_FAILED') { $lastError = $line; $nativeFailureText = $line }
                elseif (!$useNative -and $line -match '^fps=([\d.]+)\s*$') { [Console]::Write(([char]13 + "[VR] FPS: $($matches[1])    ")) }
            }
            if ($errLine -and $errLine.IsCompleted) {
                $line = $errLine.GetAwaiter().GetResult()
                $errLine = if ($null -ne $line) { $errorReader.ReadLineAsync() }
                if ($useNative) {Read-NativeAdapterEvidence $nativeAdapterEvidence $line;Read-NativeDeviceLossEvidence $nativeDeviceLossEvidence $line;Read-NativePowerEvidence $nativePowerEvidence $line}
                if ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_ACTIVE(?:\s|$)') {
                    if (!$nativeActive) { $nativeActiveAtMs = $nativeStartupClock.ElapsedMilliseconds }
                    $nativeActive = $true; Write-Host "Native GPU $colorMode active."
                } elseif ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_PROGRESS\b.*\bfps=([0-9.]+)(?:\s|$)') {
                    [Console]::Write(([char]13 + "[VR native] FPS: $($matches[1])    "))
                } elseif ($useNative -and $line -match '^GPU_(?:NATIVE|QA)_FAILED') {
                    $lastError = $line; $nativeFailureText = $line
                } elseif ($hdrRuntime -and $line -match '^HDR10PLUS frames=[0-9]+ fps=([0-9.]+)\s') {
                    [Console]::Write(([char]13 + "[VR] FPS: $($matches[1])    "))
                } elseif ($ExperimentalFrameMarker -and $line -match '^fps=([\d.]+)\s*$') {
                    [Console]::Write(([char]13 + "[VR] FPS: $($matches[1])    "))
                } elseif ($line -and (!$ExperimentalFrameMarker -or $line -notmatch '^(frame|fps|stream_\d+_\d+_q|bitrate|total_size|out_time(_us|_ms)?|dup_frames|drop_frames|speed|progress)=')) {
                    $lastError = $line
                }
            }
            if ($ffmpegProcess.HasExited) {
                if (!$exitDrainClock) {
                    $streamExitAtMs = $nativeStartupClock.ElapsedMilliseconds
                    $exitDrainClock = [Diagnostics.Stopwatch]::StartNew()
                }
                # Bound post-exit pipe draining so a grandchild inheriting stdout/stderr cannot hang shutdown.
                if ((!$outLine -and !$errLine -and (!$markerTask -or $markerTask.IsCompleted)) -or
                        $exitDrainClock.ElapsedMilliseconds -ge 500) {
                    break
                }
                if ((!$outLine -or !$outLine.IsCompleted) -and (!$errLine -or !$errLine.IsCompleted)) {
                    Start-Sleep -Milliseconds 15
                }
                continue
            }
            if ($useNative -and !$nativeActive -and !$ffmpegProcess.HasExited -and $nativeStartupClock.ElapsedMilliseconds -ge 12000) {
                if ($colorMode -eq 'hevc_dovi_p81') { throw 'Native Dolby Vision P8.1 did not activate. No fallback allowed.' }
                if ($ExperimentalSdrContrastPercent -gt 0) { throw 'Experimental SDR contrast native stream did not activate. No fallback allowed.' }
                if ($ExperimentalCenterQp) { throw 'Experimental center QP native stream did not activate. No fallback allowed.' }
                if ($ExperimentalHdrPip) { throw 'Experimental HDR PiP native stream did not activate. No fallback allowed.' }
                $fallbackName = if ($colorMode -eq 'hevc_hdr10plus') { 'raw HDR10+ helper (up to 60 FPS)' } else { 'FFmpeg' }
                Write-Warning "Native GPU $colorMode did not activate within 12 seconds. Falling back to $fallbackName for this session."
                $nativeFailed = $true; $nativeStartupTimeout = $true
                break
            }
            Update-ImuSession $imuSession
            Update-PhoneTrackingLease $phoneTrackingLease
            Update-PcAudioBridge $pcAudio
            if ($renderCapLease) { Test-VrfusionRenderCapLease $renderCapLease }
            $reply = Poll-DisplayRefresh $refreshProbe
            Observe-PhoneTrackingLeaseStatus $phoneTrackingLease $reply
            $cameraPathChanged=$false
            if ($driverDisplayPolling -and $driverDisplayClock.ElapsedMilliseconds -ge 250) {
                $driverDisplayClock.Restart()
                $nextDriverDisplay=Read-DriverDisplayControls
                $nextCameraMode=Get-AppliedCameraMode $driverCameraMode $nextDriverDisplay
                if ($ExperimentalHdrPip -and $nextDriverDisplay -and ($nextCameraMode -ne 4 -or !$nextDriverDisplay.Ready)) { throw 'Experimental HDR PiP selected camera retired. No fallback allowed.' }
                if ($colorMode -eq 'hevc_dovi_p81' -and $nextCameraMode -ne 0) { throw 'Camera mode is incompatible with native Dolby Vision; stopping without SDR fallback.' }
                $cameraPathChanged=($nextCameraMode -eq 0) -ne ($driverCameraMode -eq 0)
                $driverCameraMode=$nextCameraMode
            }
            $newEyeCap=Get-SquareEyeCap $reply.Dimensions
            if ($renderCapLease -and $newEyeCap -and $newEyeCap -lt $renderCapLease.Cap) { throw 'Phone display resolution decreased; restart the session to establish the smaller SteamVR ceiling.' }
            # A late explicit negative must not continue an unsupported
            # stream; cleanup closes only the owned child/forwards. Missing
            # legacy data and transient timeouts are not explicit negatives.
            if ($null -ne $reply) {
                Assert-PhoneDecoderMode $colorMode $reply.Hdr
                Assert-LivePhoneColorMode $colorMode $reply.Hdr -IntentEstablished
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
            $nativeRecovered = $false
            if ($useNative -and (Test-StableNativeInterval $nativeActiveAtMs $nativeStartupClock.ElapsedMilliseconds)) {
                $nativeNetworkRetryCount = 0
            }
            if (!$useNative -and $nativeFailed -and $nativeRetryClock -and $colorMode -ne 'hevc_hdr10plus' -and $colorMode -ne 'hevc_dovi_p81' -and $reply -and $reply.StatusReceived -and $nativeStartupClock.ElapsedMilliseconds -ge 5000 -and $nativeRetryClock.ElapsedMilliseconds -ge $nativeRetryDelayMs) {
                $nativeFailed = $false
                $nativeRetryClock = $null
                $nativeRetryDelayMs = 0
                $nativeRecovered = $true
            }
            $wantNative = $nativeAvailable -and !$nativeFailed -and $driverCameraMode -eq $nativeCameraMode -and (Test-NativeStreamMode $requestedColorMode $inputFps $refreshState.Rate $refreshState.ConfirmedHz ([bool]$ExperimentalFrameMarker) ($nativeH264Supported -and $h264PhoneConfirmed) $native10Supported $nativeHdr10PlusSupported $nativeDoviSupported)
            if ($ExperimentalSdrContrastPercent -gt 0 -and !$wantNative) { throw 'Experimental SDR contrast lost the compatible native route. No fallback allowed.' }
            if ($ExperimentalCenterQp -and !$wantNative) { throw 'Experimental center QP lost the compatible native route. No fallback allowed.' }
            if ($ExperimentalHdrPip -and (!$wantNative -or $rateChanged)) { throw 'Experimental HDR PiP scope/rate changed; start a fresh explicit session. No fallback allowed.' }
            # Even with an unchanged capped output rate, confirmed actual Hz
            # may enter/leave the compatible range. Switch only the
            # owned encoder; never restart the phone or SteamVR. An already
            # exited native helper is an unplanned failure, not a rate switch.
            if (($rateChanged -or ($useNative -ne $wantNative)) -and !($useNative -and $ffmpegProcess.HasExited)) {
                [Console]::WriteLine()
                if ($cameraPathChanged) {
                    Write-Host ("Selected phone camera path changed (mode {0}). Switching only the owned encoder." -f $driverCameraMode)
                } elseif ($nativeRecovered -and $wantNative -and !$rateChanged) {
                    Write-Host "Phone connection recovered; retrying native GPU $colorMode."
                } else {
                    Write-Host ("Display refresh/stream path changed: {0} -> {1} FPS. Switching only NVENC." -f $rateText, (Format-FrameRate $refreshState.Rate))
                }
                $plannedRateChange = $true
                break
            }
            if ((!$outLine -or !$outLine.IsCompleted) -and (!$errLine -or !$errLine.IsCompleted)) {
                Start-Sleep -Milliseconds 50
            }
        }
        [Console]::WriteLine()
        [Console]::WriteLine('VRFUSION_STAGE_CLEAR_V1')
        if (Test-Cancelled) { break }
        Assert-SessionPowerLifetime
        # Snapshot runtime before stopping/draining readers or joining children.
        if ($null -eq $streamExitAtMs) { $streamExitAtMs = $nativeStartupClock.ElapsedMilliseconds }
        if ($useNative -and (Test-StableNativeInterval $nativeActiveAtMs $streamExitAtMs)) { $nativeNetworkRetryCount = 0 }
        # The driver may retire the native mapping immediately when a
        # camera is enabled, before the next 250 ms poll. An applied mode is
        # sufficient to classify this exit as a planned camera path change.
        if (!$ExperimentalHdrPip -and $useNative -and $driverDisplayPolling -and !$plannedRateChange -and !$nativeStartupTimeout) {
            $driverCameraMode=Get-AppliedCameraMode $driverCameraMode (Read-DriverDisplayControls)
            if ($driverCameraMode -ne 0) {
                if ($colorMode -eq 'hevc_dovi_p81') { throw 'Camera mode is incompatible with native Dolby Vision; stopping without SDR fallback.' }
                if ($ExperimentalSdrContrastPercent -gt 0) { throw 'Camera mode is incompatible with experimental SDR contrast; stopping without fallback.' }
                if ($ExperimentalCenterQp) { throw 'Camera mode is incompatible with experimental center QP; stopping without fallback.' }
                Write-Host 'Driver confirmed camera mode during native retirement; switching to compatible stream path.'
                $plannedRateChange=$true
            }
        }
        [Console]::WriteLine()
        $markerError = if ($markerTask -and $markerTask.IsFaulted) { $markerTask.Exception.GetBaseException().Message } else { $null }
        Request-FrameMarkerStop $markerSocket $markerCts
        $markerSocket = $null
        if ($nativeStartupTimeout) {
            Stop-StreamProcess $ffmpegProcess $streamStopFile -KeepLeases
        } elseif ($plannedRateChange) {
            # Disconnect the old raw pipe reader and TCP stream before a fresh
            # encoder connects; keep SteamVR, ADB, the phone app and overlays.
            Stop-StreamProcess $ffmpegProcess $streamStopFile -KeepLeases
        } elseif ($markerError) {
            Write-Warning "Experimental frame marker: $markerError"
            Stop-OwnedProcess $ffmpegProcess
        } else {
            if ($useNative) {
                $nativeExitError=if ($nativeFailureText) { $nativeFailureText } else { $lastError }
                if ($ffmpegProcess.HasExited -and !$errLine) {
                    if (Get-NativeDeviceLossEvidence $nativeDeviceLossEvidence $true $ffmpegProcess.ExitCode) {
                        # Device loss is terminal; no fallback or blind retry of a dead GPU generation.
                        $script:uiDiagnosticCode=202
                        throw 'Confirmed native GPU device loss. Video session stopped; clean reinitialization required.'
                    }
                    $powerReason=Get-NativePowerEvidence $nativePowerEvidence $true $ffmpegProcess.ExitCode
                    if ($powerReason) {
                        # Never re-arm audio or retry from a retired Windows clock lifetime.
                        if ($powerReason -ceq 'SLEEP_BIAS') {$script:uiDiagnosticCode=112;throw 'Native Windows sleep bias increased. Video session stopped; start a fresh session.'}
                        $script:uiDiagnosticCode=113
                        throw 'Native Windows power-clock evidence unavailable or regressed. Video session stopped; start a fresh session.'
                    }
                    $adapterCode=Get-NativeAdapterEvidence $nativeAdapterEvidence $true $ffmpegProcess.ExitCode $nativeActive
                    if ($adapterCode) {
                        $nativeAdapterRevision++
                        [Console]::WriteLine("VRFUSION_ADAPTER_V1 $nativeAdapterRevision $adapterCode END_ADAPTER")
                    }
                }
                if ($colorMode -eq 'hevc_dovi_p81') { throw "Native Dolby Vision P8.1 exited ($($ffmpegProcess.ExitCode)): $nativeExitError. No fallback allowed." }
                if ($ExperimentalSdrContrastPercent -gt 0) { throw 'Experimental SDR contrast native stream ended unexpectedly. No fallback allowed.' }
                if ($ExperimentalCenterQp) { throw 'Experimental center QP native stream ended unexpectedly. No fallback allowed.' }
                if ($ExperimentalHdrPip) { throw 'Experimental HDR PiP native stream ended unexpectedly. No fallback allowed.' }
                $transientNativeNetwork = Test-TransientNativeNetworkError $nativeExitError
                # An epoch change after a partial AU aborts TCP. Disarm audio
                # across that reconnect without authorizing a native retry.
                $partialEpochAbort = [string]::Equals($nativeExitError,
                    'GPU_NATIVE_FAILED: epoch changed mid-TCP access unit; restart transport', [StringComparison]::Ordinal)
                # A confirmed typed video transport failure crosses the reconnect
                # boundary, even if the independent audio socket still responds.
                # Stop the owned audio bridge before fallback/retry. Do not silently
                # re-arm either direction in this session; keep original cleanup
                # intent so the final exact-token stop can release a manual offer.
                if ($audioRequested -and ($transientNativeNetwork -or $partialEpochAbort)) {
                    Clear-CaptureClockUiReport $pcAudio
                    $audioRequested=$false
                    if ($phoneTrackingLease) { $phoneTrackingLease.AudioRequested=$false }
                    Stop-PcAudioBridge $pcAudio
                    $pcAudio=$null
                    Write-Warning 'Audio disabled for this session after video transport failure. To enable audio again, explicitly start a new session.'
                }
                # Unexpected exit (including 0) is not retried blindly. The
                # driver releases direct mode and raw FFmpeg remains supported.
                $fallbackName = if ($colorMode -eq 'hevc_hdr10plus') { 'raw HDR10+ helper (up to 60 FPS)' } else { 'FFmpeg' }
                if ($colorMode -ne 'hevc_hdr10plus' -and $nativeNetworkRetryCount -lt 3 -and $transientNativeNetwork) {
                    $nativeRetryDelayMs = Get-NativeRetryDelayMs $nativeNetworkRetryCount
                    $nativeNetworkRetryCount++
                    $nativeRetryClock = [Diagnostics.Stopwatch]::StartNew()
                    Write-Warning "Native GPU $colorMode hit a transient network error ($nativeExitError). Falling back to $fallbackName temporarily; will retry native after $([int]($nativeRetryDelayMs / 1000))s once the phone responds."
                } else {
                    $nativeRetryClock = $null
                    $nativeRetryDelayMs = 0
                    Write-Warning "Native GPU $colorMode exited ($($ffmpegProcess.ExitCode)): $nativeExitError. Falling back to $fallbackName for this session."
                }
                $nativeFailed = $true
            } elseif ($ffmpegProcess.ExitCode -ne 0) {
                $encoderName = if ($hdrRuntime) { 'HDR10+ helper' } else { 'FFmpeg' }
                Write-Warning "$encoderName exited ($($ffmpegProcess.ExitCode)): $lastError"
            }
            Stop-StreamProcess $ffmpegProcess $streamStopFile -KeepLeases
        }
        $streamStopFile = $null
        $ffmpegProcess = $null
        Close-StreamReaders $outputReader $errorReader $outLine $errLine
        $outputReader = $null; $errorReader = $null; $outLine = $null; $errLine = $null
        Complete-FrameMarkerStop $markerTask $markerInput $markerCts
        $markerTask = $null
        $markerInput = $null
        $markerCts = $null
        if ($plannedRateChange) {
            $streamFailureStreak = 0
        } elseif (!$useNative) {
            $streamFailureStreak = Get-NextStreamFailureStreak $streamFailureStreak $streamExitAtMs
            Wait-Session (Get-StreamRetryDelayMs $streamFailureStreak)
        }
    }
    } while ($false)
} catch {
    Write-Error $_ -ErrorAction Continue
    $result = 1
} finally {
    # Terminal cleanup must never renew an old phone/IMU/audio lifetime; exact
    # STOP/UNBIND/removal commands still use their original owned tokens.
    $script:sessionPowerCleanup=$true
    Clear-CaptureClockUiReport $pcAudio
    # Cancelled cleanup must not produce a typed failure marker. A concurrent
    # cancellation can become visible during the existing cleanup as well.
    if ($script:uiDiagnosticCode -ne 0) {
        try { if (Test-Cancelled) { $script:uiDiagnosticCode = 0 } }
        catch { $script:uiDiagnosticCode = 0 }
    }
    if ($owned) {
        try { Close-RefreshProbe $refreshProbe } catch { Write-Warning $_; $result = 1 }
        try { Request-FrameMarkerStop $markerSocket $markerCts; $markerSocket = $null } catch { Write-Warning $_; $result = 1 }
        try { Stop-PcAudioBridge $pcAudio } catch { Write-Warning $_; $result = 1 }
        $pcAudio=$null
        try { Stop-StreamProcess $ffmpegProcess $streamStopFile } catch { Write-Warning $_; $result = 1 }
        try { Close-StreamReaders $outputReader $errorReader $outLine $errLine } catch { Write-Warning $_; $result = 1 }
        $outputReader = $null; $errorReader = $null; $outLine = $null; $errLine = $null
        try {
            Complete-FrameMarkerStop $markerTask $markerInput $markerCts
            $markerTask = $null; $markerInput = $null; $markerCts = $null
        } catch { Write-Warning $_; $result = 1 }
        # The selected status endpoint/ADB forward still exists at this point.
        $strictRetirement=($ExclusivePrimary -and $imuSession -and $imuSession.Bound)
        if($strictRetirement){
            try { Confirm-ExclusiveVideoRetirement $phoneTrackingLease } catch { Write-Warning $_; $result=1 }
        }
        try { Stop-PhoneTrackingLease $phoneTrackingLease -ReleaseAudio:$audioCleanupRequested -RequireOwnedAck:$strictRetirement } catch { Write-Warning $_; $result = 1 }
        $phoneTrackingLease=$null
        try { Stop-ImuSession $imuSession } catch { Write-Warning $_; $result = 1 }
        $imuSession=$null
        try { if ($renderCapLease) { Stop-VrfusionRenderCapLease $renderCapLease } } catch { Write-Warning "SteamVR render ceiling restore pending: $_"; $result = 1 }
        # Leave SteamVR and its driver alone. SHUTDOWN_KINECT stops the driver
        # worker threads until SteamVR is restarted, not just the IR emitter.
        try { Stop-OwnedProcess $overlayProcess } catch { Write-Warning $_; $result = 1 }
        try { Close-F1Companion $adb $companionForward } catch { Write-Warning $_; $result=1 }
        $companionForward=$null; $companionChallenge=$null; $companionProof=$null
        foreach ($port in $forwards) {
            try {
                if (!(Test-PrimaryUsbForwardOwnership $adb $serial $port)) { continue }
                $reply = Invoke-SessionAdb $adb @('-s', $serial, 'forward', '--remove', "tcp:$port") -TimeoutMs 2000 -FinishOnStop -ExitCodeOnly
                if ($reply.Code -ne 0) { throw "Cannot remove ADB TCP forward for port $port." }
            } catch { Write-Warning "Cannot remove ADB TCP forward for port $($port): $_"; $result = 1 }
        }
        $exclusiveRetirementConfirmed=($strictRetirement -and $result -eq 0)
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
    if ($script:uiDiagnosticCode -ne 0) {
        try { if (Test-Cancelled) { $script:uiDiagnosticCode = 0 } }
        catch { $script:uiDiagnosticCode = 0 }
    }
    Close-SessionEvents
    $owner.Dispose()
    $gate.Dispose()
}
# Only the outer launcher emits this terminal record. Existing ACKs, exit
# codes and cleanup remain authoritative; older callers get no new output.
if ($result -ne 0 -and $uiDiagnosticNonce -and $script:uiDiagnosticCode -in @(100,107,110,111,112,113,114,202,206,207)) {
    [Console]::WriteLine()
    [Console]::WriteLine("VRFUSION_DIAG_V1 $uiDiagnosticNonce START $script:uiDiagnosticCode")
}
if ($result -eq 0 -and $exclusiveRetirementConfirmed -and $uiDiagnosticNonce) {
    # Only the owned outer launcher can attest exact decoder/PC/driver cleanup.
    [Console]::WriteLine()
    [Console]::WriteLine("VRFUSION_EXCLUSIVE_RETIRE_V1 $uiDiagnosticNonce OK")
}
exit $result
