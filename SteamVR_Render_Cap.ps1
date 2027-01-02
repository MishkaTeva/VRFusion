# Scoped SteamVR recommendation ceiling. The only modified SteamVR setting is
# steamvr.maxRecommendedResolution, via the verified active VRFusion HMD's
# IVRSettings API. No default, per-app, other HMD, transport or user profile edit.
function Get-RenderCapPlan([int]$PhoneEyeCap, [int]$CurrentCap) {
    if ($PhoneEyeCap -lt 2 -or $PhoneEyeCap -gt 1080 -or $CurrentCap -lt 1 -or $CurrentCap -gt 65536) {
        throw 'Invalid SteamVR recommendation ceiling.'
    }
    return [Math]::Min($PhoneEyeCap,$CurrentCap)
}

function Get-RenderCapPaths {
    if (!$env:LOCALAPPDATA) { throw 'OpenVR registration path unavailable.' }
    $reg = Join-Path $env:LOCALAPPDATA 'openvr/openvrpaths.vrpath'
    $paths = [IO.File]::ReadAllText($reg, [Text.UTF8Encoding]::new($false)) | ConvertFrom-Json
    $runtime = @($paths.runtime | Where-Object { $_ -is [string] -and $_ -match '^[A-Za-z]:[\\/]' } |
        ForEach-Object { [IO.Path]::GetFullPath($_).TrimEnd('\','/') } | Sort-Object -Unique)
    $configs = @($paths.config | Where-Object { $_ -is [string] -and $_ -match '^[A-Za-z]:[\\/]' } |
        ForEach-Object { [IO.Path]::GetFullPath($_).TrimEnd('\','/') } | Sort-Object -Unique)
    if ($runtime.Count -ne 1 -or $configs.Count -ne 1) { throw 'Ambiguous OpenVR runtime/config registration; no global setting modified.' }
    $dll = Join-Path $runtime[0] 'bin/win64/openvr_api.dll'
    $config = Join-Path $configs[0] 'steamvr.vrsettings'
    if (!(Test-Path -LiteralPath $dll -PathType Leaf) -or !(Test-Path -LiteralPath $config -PathType Leaf)) {
        throw 'Registered OpenVR API or user settings unavailable.'
    }
    $journal = Join-Path $env:LOCALAPPDATA 'VRFusion/render-cap-lease-v1.json'
    return @{ Dll=$dll; Config=$config; Default=(Join-Path $runtime[0] 'resources/settings/default.vrsettings'); Journal=$journal }
}

function Read-RenderCapFile([string]$Path) {
    $text = [IO.File]::ReadAllText($Path)
    $json = $text | ConvertFrom-Json
    if (!$json -or !$json.steamvr) { throw 'Invalid SteamVR settings; no global setting modified.' }
    $entry = $json.steamvr.PSObject.Properties['maxRecommendedResolution']
    $present = $null -ne $entry
    $value = $null
    if ($present) {
        if (($entry.Value -isnot [int] -and $entry.Value -isnot [long]) -or $entry.Value -lt 1 -or $entry.Value -gt 65536) {
            throw 'Invalid existing SteamVR maxRecommendedResolution; no global setting modified.'
        }
        $value = [int]$entry.Value
    }
    return @{ Json=$json; Text=$text; Present=$present; Value=$value }
}

# Pure managed compilation only. Do this before the short Android lease;
# opening the actual OpenVR runtime remains behind the existing phone gate.
function Initialize-VrfusionRenderCapApiType {
    if (!('VrfusionRenderSettings' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'SteamVR_Render_Settings.cs') }
}

function Open-RenderCapApi($Paths) {
    if (!(Get-Process -Name 'vrserver' -ErrorAction SilentlyContinue)) { return }
    Initialize-VrfusionRenderCapApiType
    return [VrfusionRenderSettings]::new($Paths.Dll)
}

function Invoke-RenderCapHeartbeat([scriptblock]$Heartbeat) {
    if ($Heartbeat) { & $Heartbeat }
}

function Enter-RenderCapMutex([scriptblock]$Heartbeat) {
    $m = [Threading.Mutex]::new($false,'Local\VRFusion-Render-Cap-Lease-v1')
    try {
        $clock=[Diagnostics.Stopwatch]::StartNew(); $held=$false
        while (!$held -and $clock.ElapsedMilliseconds -lt 5000) {
            Invoke-RenderCapHeartbeat $Heartbeat
            try { $held=$m.WaitOne(100) } catch [Threading.AbandonedMutexException] { $held=$true }
        }
        if (!$held) { throw 'SteamVR render ceiling lease busy.' }
        return $m
    } catch { $m.Dispose(); throw }
}

function Test-RenderCapOwner($Record) {
    $p=$null
    try {
        $p=Get-Process -Id ([int]$Record.OwnerPid) -ErrorAction Stop
        return ($p.StartTime.ToUniversalTime().Ticks.ToString() -ceq [string]$Record.OwnerTicks)
    } catch { return $false }
    finally { if ($p) { $p.Dispose() } }
}

function Read-RenderCapJournal($Paths) {
    if (!(Test-Path -LiteralPath $Paths.Journal -PathType Leaf)) { return }
    $r=[IO.File]::ReadAllText($Paths.Journal, [Text.UTF8Encoding]::new($false)) | ConvertFrom-Json
    if (!$r -or $r.Version -ne 1 -or $r.Config -ne $Paths.Config -or
            $r.OriginalPresent -isnot [bool] -or ($r.Applied -isnot [int] -and $r.Applied -isnot [long]) -or $r.Applied -lt 1 -or $r.Applied -gt 1080 -or
            ($r.Original -isnot [int] -and $r.Original -isnot [long]) -or $r.Original -le $r.Applied -or $r.Original -gt 65536 -or
            ($r.OwnerPid -isnot [int] -and $r.OwnerPid -isnot [long]) -or $r.OwnerPid -lt 1 -or $r.OwnerTicks -cnotmatch '^[0-9]{1,19}$') {
        throw 'Invalid or mismatched SteamVR render ceiling lease journal; no setting modified.'
    }
    return $r
}

function Write-RenderCapJournal($Paths,$Record) {
    $dir=Split-Path -Parent $Paths.Journal
    [void][IO.Directory]::CreateDirectory($dir)
    $tmp=Join-Path $dir ('render-cap-'+[Guid]::NewGuid().ToString('N')+'.tmp')
    try {
        [IO.File]::WriteAllText($tmp,($Record | ConvertTo-Json -Compress),[Text.UTF8Encoding]::new($false))
        [IO.File]::Move($tmp,$Paths.Journal)
    } finally { if ([IO.File]::Exists($tmp)) { [IO.File]::Delete($tmp) } }
}

function Restore-RenderCapOffline($Paths,$Record) {
    # Never edit the user settings file while SteamVR could own/rewrite it.
    if (Get-Process -Name 'vrserver','vrcompositor','vrmonitor' -ErrorAction SilentlyContinue) { throw 'SteamVR still running; offline restore deferred.' }
    $snapshot=Read-RenderCapFile $Paths.Config
    if (!$snapshot.Present -or $snapshot.Value -ne $Record.Applied) { return }
    if ($Record.OriginalPresent) { $snapshot.Json.steamvr.maxRecommendedResolution=[int]$Record.Original }
    else { $snapshot.Json.steamvr.PSObject.Properties.Remove('maxRecommendedResolution') }
    $dir=Split-Path -Parent $Paths.Config
    $tmp=Join-Path $dir ('vrfusion-cap-'+[Guid]::NewGuid().ToString('N')+'.tmp')
    $bak=Join-Path $dir ('vrfusion-cap-'+[Guid]::NewGuid().ToString('N')+'.bak')
    try {
        $expected=$snapshot.Json | ConvertTo-Json -Depth 100
        [IO.File]::WriteAllText($tmp,$expected,[Text.UTF8Encoding]::new($false))
        if ([IO.File]::ReadAllText($Paths.Config) -cne $snapshot.Text -or
                (Get-Process -Name 'vrserver','vrcompositor','vrmonitor' -ErrorAction SilentlyContinue)) {
            throw 'SteamVR settings changed during restore; lease retained for retry.'
        }
        [IO.File]::Replace($tmp,$Paths.Config,$bak)
        if ([IO.File]::ReadAllText($bak) -cne $snapshot.Text) {
            # File.Replace captured a concurrent editor's previous content;
            # put it back only if our just-written content is still current.
            if ([IO.File]::ReadAllText($Paths.Config) -ceq $expected) {
                # Windows PowerShell may bind $null to an empty backup
                # path for File.Replace. Use a distinct owned backup and
                # delete it only after confirming we replaced our own write.
                $rollbackBackup=Join-Path $dir ('vrfusion-cap-rollback-'+[Guid]::NewGuid().ToString('N')+'.bak')
                [IO.File]::Replace($bak,$Paths.Config,$rollbackBackup)
                if ([IO.File]::ReadAllText($rollbackBackup) -ceq $expected) {
                    [IO.File]::Delete($rollbackBackup)
                }
                # A second concurrent edit is retained in rollbackBackup,
                # never discarded merely because this rare recovery raced.
            }
            throw 'Concurrent SteamVR settings edit; lease retained, backup preserved if not restored.'
        }
        [IO.File]::Delete($bak)
    } finally { if ([IO.File]::Exists($tmp)) { [IO.File]::Delete($tmp) } }
}

function Restore-RenderCapRecord($Paths,$Record,$Api=$null,[scriptblock]$Heartbeat) {
    # Compare-and-restore only our exact leased value. A user's changed
    # cap is authoritative, even if they lowered it further mid-session.
    $ownedApi=$null
    try {
        Invoke-RenderCapHeartbeat $Heartbeat
        if (!$Api) { $ownedApi=Open-RenderCapApi $Paths; $Api=$ownedApi }
        Invoke-RenderCapHeartbeat $Heartbeat
        if ($Api) {
            if ($Api.GetCap() -eq $Record.Applied) {
                if ($Record.OriginalPresent) { $Api.SetCap([int]$Record.Original) }
                else { $Api.RemoveCap() }
                if ($Api.GetCap() -ne $Record.Original) { throw 'SteamVR render ceiling restore not confirmed.' }
            }
            # Runtime may flush its settings asynchronously. Keep recovery
            # journal if its persisted file still holds the leased value.
            $clock=[Diagnostics.Stopwatch]::StartNew()
            while ($clock.ElapsedMilliseconds -lt 2500) {
                Invoke-RenderCapHeartbeat $Heartbeat
                $saved=Read-RenderCapFile $Paths.Config
                if (!$saved.Present -or $saved.Value -ne $Record.Applied) { return }
                Start-Sleep -Milliseconds 100
            }
            throw 'SteamVR render ceiling runtime restored, but persistent settings still need recovery.'
        } else { Restore-RenderCapOffline $Paths $Record }
    } finally { if ($ownedApi) { $ownedApi.Dispose() } }
}

function Recover-RenderCapLease($Paths, [switch]$CurrentOwner, $Api=$null, [scriptblock]$Heartbeat,
    [int]$ExpectedOwnerPid=0, [string]$ExpectedOwnerTicks) {
    $expected=$PSBoundParameters.ContainsKey('ExpectedOwnerPid') -or $PSBoundParameters.ContainsKey('ExpectedOwnerTicks')
    if ($expected -and ($CurrentOwner -or $ExpectedOwnerPid -lt 1 -or $ExpectedOwnerTicks -cnotmatch '\A[1-9][0-9]{0,18}\z')) {
        throw 'Render ceiling recovery requires one exact expected owner identity.'
    }
    $mutex=Enter-RenderCapMutex $Heartbeat
    try {
        $r=Read-RenderCapJournal $Paths
        if (!$r) { return }
        # A watchdog's outer journal read can race a replacement lease before
        # this mutex is acquired. Recheck both identity fields here, before
        # inspecting the new process, opening OpenVR, or deleting any record.
        if ($expected -and ($r.OwnerPid -ne $ExpectedOwnerPid -or [string]$r.OwnerTicks -cne $ExpectedOwnerTicks)) { return }
        if (!$CurrentOwner -and (Test-RenderCapOwner $r)) { throw 'Another VRFusion render ceiling lease is active.' }
        if ($CurrentOwner -and ($r.OwnerPid -ne $PID -or !(Test-RenderCapOwner $r))) { throw 'Render ceiling lease owner differs; no setting modified.' }
        Restore-RenderCapRecord $Paths $r $Api $Heartbeat
        [IO.File]::Delete($Paths.Journal)
    } finally { $mutex.ReleaseMutex(); $mutex.Dispose() }
}

function Start-RenderCapWatchdog($Paths,[scriptblock]$Heartbeat) {
    $script=Join-Path $PSScriptRoot 'SteamVR_Render_Cap_Watchdog.ps1'
    if (!(Test-Path -LiteralPath $script -PathType Leaf)) { throw 'SteamVR render ceiling recovery watchdog missing.' }
    $self=Get-Process -Id $PID -ErrorAction Stop
    try {
        $shell=$self.Path
        $ticks=$self.StartTime.ToUniversalTime().Ticks
    } finally { $self.Dispose() }
    $native=Join-Path $PSScriptRoot 'tools/render_cap/vrfusion_render_cap_watchdog.exe'
    $watchPath=$shell
    $arguments=@('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',('"' + $script + '"'),'-OwnerPid',[string]$PID,'-OwnerTicks',[string]$ticks)
    if (Test-Path -LiteralPath $native) {
        if (!(Test-Path -LiteralPath $native -PathType Leaf)) { throw 'SteamVR render ceiling native watchdog path is not a file.' }
        # Existing lease mutex is held by the caller. Confirm the exact
        # durable owner record before asking a tiny native watcher to wait.
        $expectedJournal=Join-Path $env:LOCALAPPDATA 'VRFusion/render-cap-lease-v1.json'
        $record=Read-RenderCapJournal $Paths
        if ([IO.Path]::GetFullPath($Paths.Journal) -ne [IO.Path]::GetFullPath($expectedJournal) -or
                !$record -or $record.OwnerPid -ne $PID -or $record.OwnerTicks -cne [string]$ticks) {
            throw 'SteamVR render ceiling recovery watchdog owner mismatch.'
        }
        $watchPath=$native
        $arguments=@('--owner-pid',[string]$PID,'--owner-ticks',[string]$ticks)
    }
    $ready=Join-Path (Split-Path -Parent $Paths.Journal) ("render-cap-watchdog-$PID-$ticks.ready")
    if ([IO.File]::Exists($ready)) { [IO.File]::Delete($ready) }
    $watch=Start-Process -FilePath $watchPath -ArgumentList $arguments -WindowStyle Hidden -PassThru
    if (!$watch) { throw 'Could not start SteamVR render ceiling recovery watchdog.' }
    $readyConfirmed=$false
    $canCancel=[bool](Get-Command Test-Cancelled -ErrorAction SilentlyContinue)
    try {
        $clock=[Diagnostics.Stopwatch]::StartNew()
        while (!($canCancel -and (Test-Cancelled)) -and !$watch.HasExited -and ![IO.File]::Exists($ready) -and $clock.ElapsedMilliseconds -lt 3000) {
            Invoke-RenderCapHeartbeat $Heartbeat
            Start-Sleep -Milliseconds 50
        }
        if ($canCancel -and (Test-Cancelled)) { throw [OperationCanceledException]::new('Render ceiling startup cancelled.') }
        if ($watch.HasExited -or ![IO.File]::Exists($ready)) { throw 'SteamVR render ceiling recovery watchdog did not acknowledge startup.' }
        $readyConfirmed=$true
    } finally {
        try {
            if (!$readyConfirmed -and !$watch.HasExited) {
                try { $watch.Kill() } catch [InvalidOperationException] { if (!$watch.HasExited) { throw } }
                if (!$watch.WaitForExit(2000)) { throw 'Unready render ceiling watchdog did not exit.' }
            }
        } finally {
            try { if ([IO.File]::Exists($ready)) { [IO.File]::Delete($ready) } }
            finally { $watch.Dispose() }
        }
    }
}

function Prepare-VrfusionRenderCapLease([scriptblock]$Heartbeat) {
    # Restore a crashed prior session before SteamVR can load its settings.
    Recover-RenderCapLease (Get-RenderCapPaths) -Heartbeat $Heartbeat
}

function Start-VrfusionRenderCapLease([int]$PhoneEyeCap,[scriptblock]$Heartbeat,$ColdStartupClock=$null) {
    $paths=Get-RenderCapPaths
    # Restore a crashed prior session before touching any new profile.
    Recover-RenderCapLease $paths -Heartbeat $Heartbeat
    $api=$null; $journalWritten=$false; $leaseReturned=$false
    try {
        $clock=[Diagnostics.Stopwatch]::StartNew()
        # A cold Steam launch starts one readiness clock before -applaunch.
        # Waiting for the runtime processes and its exact active HMD shares
        # that budget; a warm session keeps the original short probe window.
        $readinessClock=if($ColdStartupClock){$ColdStartupClock}else{$clock}
        $readinessTimeoutMs=if($ColdStartupClock){45000}else{5000}
        $lastApiError=$null; $ready=$false
        while (!(Test-Cancelled) -and $readinessClock.ElapsedMilliseconds -lt $readinessTimeoutMs) {
            Invoke-RenderCapHeartbeat $Heartbeat
            if ((Test-Cancelled) -or $readinessClock.ElapsedMilliseconds -ge $readinessTimeoutMs) { break }
            try {
                if (!$ColdStartupClock -or ((Get-Process -Name 'vrserver' -ErrorAction SilentlyContinue) -and
                        (Get-Process -Name 'vrcompositor' -ErrorAction SilentlyContinue))) {
                    $api=Open-RenderCapApi $paths
                    if ($api -and $api.IsVrfusionHmd() -and $readinessClock.ElapsedMilliseconds -lt $readinessTimeoutMs) {
                        $ready=$true; break
                    }
                }
            } catch { $lastApiError=$_.Exception.Message }
            if ($api) { $api.Dispose(); $api=$null }
            $remaining=$readinessTimeoutMs-$readinessClock.ElapsedMilliseconds
            if ($remaining -gt 0 -and !(Test-Cancelled)) { Start-Sleep -Milliseconds ([int][Math]::Min(100,$remaining)) }
        }
        Invoke-RenderCapHeartbeat $Heartbeat
        if (Test-Cancelled) { return }
        if (!$ready -or !$api -or !$api.IsVrfusionHmd()) {
            $detail=if ($lastApiError) { " Last error: $lastApiError" } else { '' }
            throw "Active headset is not verified VRFusion; no global SteamVR render setting changed.$detail"
        }
        $mutex=Enter-RenderCapMutex $Heartbeat
        try {
            Invoke-RenderCapHeartbeat $Heartbeat
            if (Test-Cancelled) { return }
            if (Read-RenderCapJournal $paths) { throw 'Another render ceiling lease appeared; no setting changed.' }
            $original=$api.GetCap()
            $cap=Get-RenderCapPlan $PhoneEyeCap $original
            if ($cap -lt $original) {
                $saved=Read-RenderCapFile $paths.Config
                $expected=if($saved.Present){$saved.Value}else{(Read-RenderCapFile $paths.Default).Value}
                if ($expected -ne $original) { throw 'SteamVR cap differs from saved/default settings; refusing to overwrite an untracked change.' }
                $self=Get-Process -Id $PID -ErrorAction Stop
                try { $ownerTicks=$self.StartTime.ToUniversalTime().Ticks.ToString() } finally { $self.Dispose() }
                $r=@{Version=1;Config=$paths.Config;OriginalPresent=$saved.Present;Original=$original;Applied=$cap;
                    OwnerPid=$PID;OwnerTicks=$ownerTicks}
                if (Test-Cancelled) { return }
                Write-RenderCapJournal $paths $r; $journalWritten=$true
                Start-RenderCapWatchdog $paths $Heartbeat
                Invoke-RenderCapHeartbeat $Heartbeat
                if (Test-Cancelled) { throw [OperationCanceledException]::new('Render ceiling startup cancelled.') }
                if (!$api.IsVrfusionHmd() -or $api.GetCap() -ne $original) { throw 'Active HMD or SteamVR cap changed before lease activation.' }
                $api.SetCap($cap)
                if ($api.GetCap() -ne $cap) { throw 'SteamVR render ceiling was not applied.' }
            }
        } finally { $mutex.ReleaseMutex(); $mutex.Dispose() }
        Invoke-RenderCapHeartbeat $Heartbeat
        $clock.Restart(); $size=$api.GetRecommendedSize()
        while (!(Test-Cancelled) -and ($size[0] -gt $cap -or $size[1] -gt $cap) -and $clock.ElapsedMilliseconds -lt 2500) {
            Invoke-RenderCapHeartbeat $Heartbeat
            Start-Sleep -Milliseconds 100; $size=$api.GetRecommendedSize()
        }
        Invoke-RenderCapHeartbeat $Heartbeat
        if (Test-Cancelled) {
            if ($journalWritten) { Recover-RenderCapLease $paths -CurrentOwner -Api $api; $journalWritten=$false }
            return
        }
        if (!$size[0] -or !$size[1] -or $size[0] -gt $cap -or $size[1] -gt $cap) {
            throw "SteamVR runtime recommendation $($size[0])x$($size[1]) exceeds the $cap px per-eye ceiling."
        }
        Write-Host "SteamVR VRFusion recommendation $($size[0])x$($size[1]) per eye (ceiling $cap); stream stays 2160x1080."
        $leaseReturned=$true
        return @{ Paths=$paths; Api=$api; Changed=$journalWritten; Cap=$cap; Clock=[Diagnostics.Stopwatch]::StartNew() }
    } catch {
        $cancelled=($_.Exception -is [OperationCanceledException]) -and (Test-Cancelled)
        if ($journalWritten) {
            try { Recover-RenderCapLease $paths -CurrentOwner -Api $api }
            catch { if ($cancelled) { throw }; Write-Warning $_ }
        }
        if ($cancelled) { return }
        throw
    } finally {
        if (!$leaseReturned -and $api) { $api.Dispose() }
    }
}

function Test-VrfusionRenderCapLease($Lease) {
    if (!$Lease -or $Lease.Clock.ElapsedMilliseconds -lt 2000) { return }
    $Lease.Clock.Restart()
    if (!$Lease.Api.IsVrfusionHmd()) { throw 'VRFusion headset no longer active; releasing session render ceiling.' }
    $current=$Lease.Api.GetCap()
    if ($current -gt $Lease.Cap) { throw 'SteamVR render ceiling changed externally; stopping without overriding user settings.' }
    $size=$Lease.Api.GetRecommendedSize()
    if ($size[0] -gt $Lease.Cap -or $size[1] -gt $Lease.Cap) { throw 'SteamVR recommendation exceeded session ceiling; stopping without altering per-app settings.' }
}

function Stop-VrfusionRenderCapLease($Lease) {
    if (!$Lease) { return }
    try {
        if ($Lease.Changed) {
            try { Recover-RenderCapLease $Lease.Paths -CurrentOwner -Api $Lease.Api }
            catch { Recover-RenderCapLease $Lease.Paths -CurrentOwner }
        }
    } finally { $Lease.Api.Dispose() }
}
