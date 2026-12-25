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

    def test_linked_phone_optical_scale_only_lowers_next_session_ceiling(self):
        self.run_ps(r"""
$launcher=Join-Path $env:VRF_TEST_ROOT 'Start_VR_Session.ps1'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedRenderScalePercent','Get-ScaledEyeCap')},$true)) {
    . ([ScriptBlock]::Create($n.Extent.Text))
}
. (Join-Path $env:VRF_TEST_ROOT 'SteamVR_Render_Cap.ps1')
foreach($case in @(
    @{line='STAT:SCALE=0.7;RENDER_SCALE_PERCENT=70';cap=756},
    @{line='STAT:RENDER_SCALE_PERCENT=50';cap=540},
    @{line='STAT:RENDER_SCALE_PERCENT=99';cap=1068},
    @{line='STAT:RENDER_SCALE_PERCENT=100';cap=1080},
    @{line='STAT:SCALE=0.7';cap=1080},
    @{line='STAT:RENDER_SCALE_PERCENT=150';cap=1080},
    @{line='STAT:RENDER_SCALE_PERCENT=49';cap=1080},
    @{line='STAT:RENDER_SCALE_PERCENT=50;RENDER_SCALE_PERCENT=70';cap=1080},
    @{line='STAT:RENDER_SCALE_PERCENT=50.0';cap=1080},
    @{line='STAT:RENDER_SCALE_PERCENT=+50';cap=1080},
    @{line='STAT:render_scale_percent=50';cap=1080},
    @{line='NOTSTAT:RENDER_SCALE_PERCENT=50';cap=1080}
)){
    $cap=Get-ScaledEyeCap 1080 (Get-ReportedRenderScalePercent $case.line)
    if($cap -ne $case.cap){throw "Unexpected linked cap $cap for $($case.line)"}
}
if((Get-ScaledEyeCap 720 70) -ne 504){throw 'scale did not preserve smaller phone physical cap'}
if((Get-ScaledEyeCap 722 77) -ne 554){throw 'scale did not round down to even pixel size'}
if((Get-RenderCapPlan (Get-ScaledEyeCap 1080 70) 600) -ne 600){throw 'linked scale raised lower user cap'}
if((Get-ScaledEyeCap 1080 '70') -ne 1080){throw 'unvalidated scale type accepted'}
""")

    def test_selected_optical_controls_are_strict_and_acknowledged(self):
        self.run_ps(r"""
$ast=[System.Management.Automation.Language.Parser]::ParseFile((Join-Path $env:VRF_TEST_ROOT 'Start_VR_Session.ps1'),[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedOpticalControls','Initialize-SelectedPhoneOpticalControls','Get-ReportedDriverDisplayControls','Get-AppliedCameraMode')},$true)) {
    . ([ScriptBlock]::Create($n.Extent.Text))
}
$script:requests=@()
$script:fail=$false
$script:cameraUnavailable=$false
function Invoke-ImuSessionCommand($Command,$Expected){
    $script:requests+=@($Command,$Expected)
    if($script:cameraUnavailable -and $Command.StartsWith('SET_CAM_MODE ')){return @{Ok=$false;Reply='ERROR:camera-unavailable';Cancelled=$false}}
    return @{Ok=!$script:fail;Cancelled=$false}
}
$controls=Get-ReportedOpticalControls 'STAT:IPD_SHIFT=-25;CAM_MODE=0'
if($controls.Shift -ne -25 -or $controls.Camera -ne 0){throw 'valid selected display settings rejected'}
if((Initialize-SelectedPhoneOpticalControls $controls 'hevc') -ne 0){throw 'wrong returned camera mode'}
if(($script:requests -join '|') -cne 'SET_IPD_SHIFT -25|OK:IPD_SHIFT=-25|SET_CAM_MODE 0|OK:CAM_MODE=0'){throw 'wrong or duplicate driver setting request'}
foreach($line in @(
    'STAT:IPD_SHIFT=-101;CAM_MODE=0',
    'STAT:IPD_SHIFT=0;CAM_MODE=5',
    'STAT:IPD_SHIFT=25;CAM_MODE=0;CAM_MODE=2',
    'STAT:IPD_SHIFT=0;IPD_SHIFT=1;CAM_MODE=0',
    'STAT:IPD_SHIFT=+25;CAM_MODE=3',
    'STAT:IPD_SHIFT=-0;CAM_MODE=0',
    'STAT:IPD_SHIFT=25.0;CAM_MODE=0',
    'STAT:SCALE=1.0;CAM_MODE=0',
    'NOTSTAT:IPD_SHIFT=0;CAM_MODE=0'
)){
    if($null -ne (Get-ReportedOpticalControls $line)){throw "Malformed optical report accepted: $line"}
}
$script:requests=@()
if((Initialize-SelectedPhoneOpticalControls $null 'hevc') -ne 0){throw 'legacy camera not off'}
if($script:requests.Count -ne 0){throw 'legacy phone triggered settings copy'}
$controls=Get-ReportedOpticalControls 'STAT:CAM_MODE=3;IPD_SHIFT=100'
$driver=Get-ReportedDriverDisplayControls 'DISPLAY_CONTROLS:SHIFT=100;CAM_MODE=3;CAM_READY=0'
if($driver.Shift -ne 100 -or $driver.Camera -ne 3 -or $driver.Ready){throw 'applied camera state malformed'}
if((Get-AppliedCameraMode 0 $driver) -ne 3){throw 'applied camera mode ignored'}
if((Get-AppliedCameraMode 3 $null) -ne 3){throw 'poll timeout changed camera path'}
if((Get-AppliedCameraMode 3 @{Camera=5}) -ne 3){throw 'malformed camera mode changed path'}
if((Get-AppliedCameraMode 3 (Get-ReportedDriverDisplayControls 'DISPLAY_CONTROLS:SHIFT=100;CAM_MODE=0;CAM_READY=0')) -ne 0){throw 'camera off did not restore native eligibility'}
if($null -ne (Get-ReportedDriverDisplayControls 'DISPLAY_CONTROLS:SHIFT=0;CAM_MODE=0;CAM_READY=1')){throw 'off camera falsely ready'}
if($null -ne (Get-ReportedDriverDisplayControls 'ERROR:camera-unavailable')){throw 'rejected camera interpreted as applied'}
if($null -ne (Get-ReportedDriverDisplayControls 'DISPLAY_CONTROLS:SHIFT=101;CAM_MODE=1;CAM_READY=1')){throw 'invalid driver shift accepted'}
$rejected=$false
try { Initialize-SelectedPhoneOpticalControls $controls 'hevc_dovi_p81' } catch { $rejected=$true }
if(!$rejected -or $script:requests.Count -ne 0){throw 'DV camera enabled or invalid acknowledgement'}
$script:cameraUnavailable=$true
if((Initialize-SelectedPhoneOpticalControls $controls 'hevc') -ne 0){throw 'unavailable camera unexpectedly selected'}
$script:cameraUnavailable=$false
$script:requests=@()
$script:fail=$true
$rejected=$false
try { Initialize-SelectedPhoneOpticalControls $controls 'hevc' } catch { $rejected=$true }
if(!$rejected -or $script:requests.Count -ne 2){throw 'failed shift acknowledgement continued'}
""")

    def test_startup_render_cap_waits_renew_and_ownership_loss_propagates(self):
        self.run_ps(r"""
. (Join-Path $env:VRF_TEST_ROOT 'SteamVR_Render_Cap.ps1')
$script:beats=0; $script:attempts=0; $script:sizes=0; $script:disposed=$false
function Test-Cancelled { return $false }
function Get-RenderCapPaths { return @{Config='fixture';Journal='fixture'} }
function Recover-RenderCapLease { param($paths,[scriptblock]$Heartbeat) Invoke-RenderCapHeartbeat $Heartbeat }
function Read-RenderCapJournal { return }
function Open-RenderCapApi {
    $script:attempts++
    if($script:attempts -lt 3){return}
    $api=[pscustomobject]@{}
    $api | Add-Member ScriptMethod IsVrfusionHmd { return $true }
    $api | Add-Member ScriptMethod GetCap { return 800 }
    $api | Add-Member ScriptMethod GetRecommendedSize { $script:sizes++; if($script:sizes -lt 3){ return @(900,900) }; return @(800,800) }
    $api | Add-Member ScriptMethod Dispose { $script:disposed=$true }
    return $api
}
$lease=Start-VrfusionRenderCapLease 900 -Heartbeat { $script:beats++ }
if($lease.Cap -ne 800 -or $script:beats -lt 7 -or $script:attempts -ne 3 -or $script:sizes -ne 3){throw 'render wait failed heartbeat or cap semantics'}
$script:attempts=0;$script:beats=0;$failed=$false
try { $null=Start-VrfusionRenderCapLease 900 -Heartbeat { $script:beats++; if($script:beats -eq 3){throw [System.OperationCanceledException]::new('ownership-lost-test')} } }
catch [System.OperationCanceledException] { $failed=$true }
if(!$failed){throw 'render startup swallowed ownership loss'}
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
