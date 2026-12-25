"""Physical render ceiling and scoped SteamVR setting lease, no real runtime writes."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest

ROOT=Path(__file__).resolve().parents[1]
PWSH=shutil.which("powershell.exe") or shutil.which("pwsh")
MODULE=ROOT/"SteamVR_Render_Cap.ps1"
LAUNCHER=ROOT/"Start_VR_Session.ps1"

@unittest.skipUnless(PWSH,"PowerShell unavailable")
class RenderCapTests(unittest.TestCase):
    def run_ps(self, script, directory=None, env=None, timeout=20):
        with tempfile.TemporaryDirectory(prefix="vrfusion render cap pure ") as temp:
            path=Path(temp)/"test.ps1"
            path.write_text("$ErrorActionPreference='Stop'\n"+script,encoding="utf-8-sig")
            result=subprocess.run([PWSH,"-NoProfile","-NonInteractive","-File",str(path)],cwd=directory or ROOT,
                                  env=env or {**os.environ,"VRF_TEST_ROOT":str(ROOT)},capture_output=True,text=True,timeout=timeout)
            self.assertEqual(result.returncode,0,(result.stdout,result.stderr))
            return result.stdout

    def test_strict_display_dimensions_landscape_portrait_and_selected_adb(self):
        self.run_ps(r"""
$launcher=Join-Path $env:VRF_TEST_ROOT 'Start_VR_Session.ps1'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedDisplayDimensions','Get-SquareEyeCap','Get-AdbDisplayCap')},$true)) {
    . ([ScriptBlock]::Create($n.Extent.Text))
}
foreach($case in @(
    @{line='STAT:DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=2400';cap=1080},
    @{line='STAT:DISPLAY_WIDTH=2400;DISPLAY_HEIGHT=1080';cap=1080},
    @{line='STAT:DISPLAY_WIDTH=1920;DISPLAY_HEIGHT=1080';cap=960},
    @{line='STAT:DISPLAY_HEIGHT=1921;DISPLAY_WIDTH=1080';cap=960},
    @{line='STAT:DISPLAY_WIDTH=721;DISPLAY_HEIGHT=1601';cap=720},
    @{line='STAT:DISPLAY_WIDTH=1080';cap=$null},
    @{line='STAT:DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=2400;DISPLAY_HEIGHT=720';cap=$null},
    @{line='STAT:DISPLAY_WIDTH=1080.0;DISPLAY_HEIGHT=2400';cap=$null},
    @{line='STAT:DISPLAY_WIDTH=99999;DISPLAY_HEIGHT=2400';cap=$null},
    @{line='STAT:DISPLAY_WIDTH=0;DISPLAY_HEIGHT=2400';cap=$null},
    @{line='STAT:display_width=1080;DISPLAY_HEIGHT=2400';cap=$null}
)){
    $cap=Get-SquareEyeCap (Get-ReportedDisplayDimensions $case.line)
    if($cap -ne $case.cap){throw "Unexpected cap $cap for $($case.line)"}
}
if((Get-AdbDisplayCap @('Physical size: 1440x2960','Override size: 720x1600')) -ne 720){throw 'narrow override not preserved'}
if((Get-AdbDisplayCap @('Physical size: 721x1601','Override size: 1440x2960')) -ne 720){throw 'must not exceed physical'}
if($null -ne (Get-AdbDisplayCap @('Physical size: 1080x2340','Override size: garbage'))){throw 'malformed override accepted'}
if($null -ne (Get-AdbDisplayCap @('Physical size: 1080x2340','Physical size: 720x1600'))){throw 'duplicate physical accepted'}
""")

    def test_plan_and_restore_preserve_other_settings_and_user_change(self):
        with tempfile.TemporaryDirectory(prefix="vrfusion render lease fixture ") as directory:
            env={**os.environ,"VRF_TEST_ROOT":str(ROOT),"VRF_TEST_TEMP":directory}
            self.run_ps(r"""
. (Join-Path $env:VRF_TEST_ROOT 'SteamVR_Render_Cap.ps1')
if((Get-RenderCapPlan 1080 800) -ne 800){throw 'user lower cap raised'}
if((Get-RenderCapPlan 720 8192) -ne 720){throw 'physical cap ignored'}
$p=Join-Path $env:VRF_TEST_TEMP 'steamvr.vrsettings'
$paths=@{Config=$p;Journal=(Join-Path $env:VRF_TEST_TEMP 'lease.json')}
$record=@{Version=1;Config=$p;OriginalPresent=$false;Original=8192;Applied=720;OwnerPid=999999;OwnerTicks='1'}
# Isolated offline recovery. Never query or modify any actual SteamVR runtime.
function Get-Process { param($Name,$Id,$ErrorAction) }
function Open-RenderCapApi { param($Paths) }
[IO.File]::WriteAllText($p,'{"steamvr":{"maxRecommendedResolution":720,"supersampleScale":2,"supersampleManualOverride":true},"steam.app.123":{"resolutionScale":180},"unrelated":{"keep":"value"}}')
Write-RenderCapJournal $paths $record
Recover-RenderCapLease $paths
$a=Read-RenderCapFile $p
if($a.Present -or $a.Json.steamvr.supersampleScale -ne 2 -or !$a.Json.steamvr.supersampleManualOverride -or $a.Json.'steam.app.123'.resolutionScale -ne 180 -or $a.Json.unrelated.keep -ne 'value' -or [IO.File]::Exists($paths.Journal)){throw 'absent cap restore altered other settings'}
$record.OriginalPresent=$true;$record.Original=900
[IO.File]::WriteAllText($p,'{"steamvr":{"maxRecommendedResolution":720,"supersampleScale":0.7},"other":{"x":1}}')
Write-RenderCapJournal $paths $record
Recover-RenderCapLease $paths
$a=Read-RenderCapFile $p
if(!$a.Present -or $a.Value -ne 900 -or $a.Json.steamvr.supersampleScale -ne 0.7 -or $a.Json.other.x -ne 1){throw 'present cap not restored exactly'}
# A user's mid-session lower setting wins; recovery must not overwrite it.
[IO.File]::WriteAllText($p,'{"steamvr":{"maxRecommendedResolution":600},"other":{"x":2}}')
Write-RenderCapJournal $paths $record
Recover-RenderCapLease $paths
$a=Read-RenderCapFile $p
if($a.Value -ne 600 -or $a.Json.other.x -ne 2){throw 'user change overwritten'}
""",env=env)

    @unittest.skipUnless(os.name=="nt","Windows File.Replace")
    def test_concurrent_restore_uses_nonempty_distinct_backup(self):
        # Exercise the actual rollback branch from the production source,
        # isolated entirely to temporary files. File.Replace's third argument
        # must not be a PowerShell-coerced null/empty path.
        with tempfile.TemporaryDirectory(prefix="vrfusion cap rollback ") as directory:
            self.run_ps(r"""
$dir=$env:VRF_TEST_TEMP
$module=Join-Path $env:VRF_TEST_ROOT 'SteamVR_Render_Cap.ps1'
$text=[IO.File]::ReadAllText($module)
$start=$text.IndexOf("$"+'rollbackBackup=Join-Path')
$end=$text.IndexOf('# A second concurrent edit', $start)
if($start -lt 0 -or $end -lt $start){throw 'production rollback branch missing'}
$branch=[ScriptBlock]::Create($text.Substring($start,$end-$start))
foreach($secondEditor in @($false,$true)){
    $paths=@{Config=(Join-Path $dir 'steamvr.vrsettings')}
    $bak=Join-Path $dir 'captured-editor.bak'
    $expected='our candidate'
    [IO.File]::WriteAllText($bak,'first concurrent editor')
    [IO.File]::WriteAllText($paths.Config, $(if($secondEditor){'second concurrent editor'}else{$expected}))
    . $branch
    if([IO.File]::ReadAllText($paths.Config) -cne 'first concurrent editor'){throw 'first editor snapshot lost'}
    if($secondEditor){
        if(![IO.File]::Exists($rollbackBackup) -or [IO.File]::ReadAllText($rollbackBackup) -cne 'second concurrent editor'){throw 'second editor backup lost'}
        [IO.File]::Delete($rollbackBackup)
    } elseif([IO.File]::Exists($rollbackBackup)){throw 'own overwritten candidate not cleaned'}
}
""",env={**os.environ,"VRF_TEST_ROOT":str(ROOT),"VRF_TEST_TEMP":directory})

    @unittest.skipUnless(os.name=="nt","Windows watchdog")
    def test_watchdog_recovers_after_owner_process_terminates(self):
        with tempfile.TemporaryDirectory(prefix="vrfusion watchdog fixture ") as directory:
            d=Path(directory); local=d/"local"; runtime=d/"runtime"; config=d/"config"
            (local/"openvr").mkdir(parents=True)
            (runtime/"bin/win64").mkdir(parents=True)
            (runtime/"bin/win64/openvr_api.dll").touch()
            config.mkdir()
            (local/"openvr/openvrpaths.vrpath").write_text(json.dumps({"runtime":[str(runtime)],"config":[str(config)]}))
            target=config/"steamvr.vrsettings"
            target.write_text(json.dumps({"steamvr":{"maxRecommendedResolution":720,"supersampleScale":1.5},"app":{"resolutionScale":80}}))
            # Only fixture paths and a fixture runtime lookup; actual owner PID
            # and watchdog process handshake/termination are real.
            module=d/MODULE.name
            module.write_text(MODULE.read_text(encoding="utf-8-sig")+r"""
function Open-RenderCapApi { param($Paths) }
function Get-Process {
    param($Name,$Id,$ErrorAction)
    if($PSBoundParameters.ContainsKey('Id')){Microsoft.PowerShell.Management\Get-Process -Id $Id -ErrorAction Stop}
}
""",encoding="utf-8-sig")
            shutil.copyfile(ROOT/"SteamVR_Render_Cap_Watchdog.ps1",d/"SteamVR_Render_Cap_Watchdog.ps1")
            owner=d/"owner.ps1"
            owner.write_text(r"""
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'SteamVR_Render_Cap.ps1')
$paths=Get-RenderCapPaths
$record=@{Version=1;Config=$paths.Config;OriginalPresent=$false;Original=8192;Applied=720;OwnerPid=$PID;OwnerTicks=(Microsoft.PowerShell.Management\Get-Process -Id $PID).StartTime.ToUniversalTime().Ticks.ToString()}
Write-RenderCapJournal $paths $record
Start-RenderCapWatchdog $paths
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'owner.ready'),'')
while($true){Start-Sleep -Seconds 1}
""",encoding="utf-8-sig")
            proc=subprocess.Popen([PWSH,"-NoProfile","-NonInteractive","-File",str(owner)],env={**os.environ,"LOCALAPPDATA":str(local)},stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True)
            try:
                deadline=time.monotonic()+12
                while not (d/"owner.ready").exists() and time.monotonic()<deadline:
                    if proc.poll() is not None:self.fail(proc.communicate()[0])
                    time.sleep(.05)
                self.assertTrue((d/"owner.ready").exists(),"watchdog readiness handshake missing")
                proc.terminate();proc.wait(timeout=5)
                journal=local/"VRFusion/render-cap-lease-v1.json"
                deadline=time.monotonic()+12
                while journal.exists() and time.monotonic()<deadline: time.sleep(.1)
                self.assertFalse(journal.exists(),"watchdog failed to recover owned setting")
                restored=json.loads(target.read_text())
                self.assertNotIn("maxRecommendedResolution",restored["steamvr"])
                self.assertEqual(restored["steamvr"]["supersampleScale"],1.5)
                self.assertEqual(restored["app"]["resolutionScale"],80)
            finally:
                if proc.poll() is None:proc.terminate();proc.wait(timeout=5)
                proc.stdout.close()

if __name__=="__main__":unittest.main()
