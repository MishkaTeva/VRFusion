param([int]$OwnerPid,[string]$OwnerTicks,[switch]$RecoveryOnly)
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'SteamVR_Render_Cap.ps1')
$owner=@{OwnerPid=$OwnerPid;OwnerTicks=$OwnerTicks}
if (!$RecoveryOnly) {
    # Path discovery and the initial journal read can fail transiently too.
    # Do not publish readiness or enter recovery without a validated lease.
    $clock=[Diagnostics.Stopwatch]::StartNew()
    $initialRead=$false
    while ($clock.Elapsed.TotalSeconds -lt 30) {
        try {
            $paths=Get-RenderCapPaths
            $record=Read-RenderCapJournal $paths
            $initialRead=$true
            break
        } catch { Start-Sleep -Milliseconds 1000 }
    }
    if (!$initialRead) { exit 1 }
    if (!$record -or $record.OwnerPid -ne $OwnerPid -or $record.OwnerTicks -cne $OwnerTicks -or !(Test-RenderCapOwner $owner)) { exit 1 }
    $ready=Join-Path (Split-Path -Parent $paths.Journal) ("render-cap-watchdog-$OwnerPid-$OwnerTicks.ready")
    [IO.File]::WriteAllText($ready,'')
    while (Test-RenderCapOwner $owner) { Start-Sleep -Milliseconds 1000 }
}
# Parent exit may happen during runtime shutdown. Retry briefly, leaving the
# durable journal intact for recovery on the next launch if unavailable.
$clock=[Diagnostics.Stopwatch]::StartNew()
while ($clock.Elapsed.TotalSeconds -lt 30) {
    try {
        $paths=Get-RenderCapPaths
        $record=Read-RenderCapJournal $paths
        if (!$record -or $record.OwnerPid -ne $OwnerPid -or $record.OwnerTicks -cne $OwnerTicks) { exit 0 }
        # Native recovery-only mode has waited on the pinned process handle;
        # independently reject a live matching owner before touching settings.
        if (Test-RenderCapOwner $owner) { exit 1 }
        # Repeat the exact identity comparison under the recovery mutex;
        # a stale watchdog must not restore a successor's lease.
        Recover-RenderCapLease $paths -ExpectedOwnerPid $OwnerPid -ExpectedOwnerTicks $OwnerTicks
        exit 0
    } catch { Start-Sleep -Milliseconds 1000 }
}
exit 1
