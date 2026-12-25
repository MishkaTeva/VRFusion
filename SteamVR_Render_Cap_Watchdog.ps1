param([int]$OwnerPid,[string]$OwnerTicks)
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'SteamVR_Render_Cap.ps1')
$owner=@{OwnerPid=$OwnerPid;OwnerTicks=$OwnerTicks}
$paths=Get-RenderCapPaths
$record=Read-RenderCapJournal $paths
if (!$record -or $record.OwnerPid -ne $OwnerPid -or $record.OwnerTicks -cne $OwnerTicks -or !(Test-RenderCapOwner $owner)) { exit 1 }
$ready=Join-Path (Split-Path -Parent $paths.Journal) ("render-cap-watchdog-$OwnerPid-$OwnerTicks.ready")
[IO.File]::WriteAllText($ready,'')
while (Test-RenderCapOwner $owner) { Start-Sleep -Milliseconds 1000 }
# Parent exit may happen during runtime shutdown. Retry briefly, leaving the
# durable journal intact for recovery on the next launch if unavailable.
$clock=[Diagnostics.Stopwatch]::StartNew()
while ($clock.Elapsed.TotalSeconds -lt 30) {
    try {
        $paths=Get-RenderCapPaths
        $record=Read-RenderCapJournal $paths
        if (!$record -or $record.OwnerPid -ne $OwnerPid -or $record.OwnerTicks -cne $OwnerTicks) { exit 0 }
        Recover-RenderCapLease $paths
        exit 0
    } catch { Start-Sleep -Milliseconds 1000 }
}
exit 1
