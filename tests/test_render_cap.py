"""Physical render ceiling and scoped SteamVR setting lease, no real runtime writes."""
from contextlib import contextmanager
import json
import re
import sys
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

# Test fixture only. .NET UTC ticks use the year 0001 epoch; FILETIME uses 1601.
_FILETIME_EPOCH_TICKS=504911232000000000
_WATCHER_STARTUP_SECONDS=45

def _watcher_identity(raw):
    # The producer atomically publishes this complete ASCII record. Never
    # infer ownership from a partial marker, PID alone, or a malformed record.
    if not re.fullmatch(rb"[1-9][0-9]{0,9};[1-9][0-9]{0,18}",raw):
        raise ValueError("invalid fixture watchdog identity")
    pid,ticks=map(int,raw.split(b";"))
    if pid>0xffffffff or not _FILETIME_EPOCH_TICKS<ticks<=3155378975999999999:
        raise ValueError("invalid fixture watchdog identity")
    return pid,ticks

def _open_watcher_handle(kernel,pid,access,last_error):
    # A missing PID is the only OpenProcess failure that proves there is
    # no live process to inspect. Access denied/unknown is cleanup uncertainty.
    handle=kernel.OpenProcess(access,False,pid)
    if handle:return handle
    code=last_error()
    if code==87: # ERROR_INVALID_PARAMETER: non-existent process ID
        return None
    raise OSError(code,"cannot inspect fixture watchdog process")


def _report_cleanup(primary,errors):
    if not errors:return
    detail="fixture cleanup: "+"; ".join(errors)
    if primary is not None:
        primary.add_note(detail)
    else:
        raise AssertionError(detail)

@contextmanager
def _native_fixture_directory():
    temp=tempfile.TemporaryDirectory(prefix="vrfusion native \u0442\u0435\u0441\u0442 ")
    try:
        yield temp.name
    except BaseException as primary:
        try:
            temp.cleanup()
        except OSError as cleanup:
            # Preserve the actual startup/test error. Retained fixture and
            # cleanup failure remain explicit in the runner traceback.
            _report_cleanup(primary,[f"{temp.name}: {cleanup}"])
        raise
    else:
        temp.cleanup()

class RenderCapFixtureTests(unittest.TestCase):
    def test_watchdog_identity_is_exact_and_rejects_partial_or_out_of_range(self):
        ticks=_FILETIME_EPOCH_TICKS+1
        self.assertEqual(_watcher_identity(f"42;{ticks}".encode()),(42,ticks))
        for raw in (b"",b"42",b"42;",b"42;1",b"0;504911232000000001",
                    b"042;504911232000000001",b"4294967296;504911232000000001",
                    b"42;504911232000000001\n",b"42;504911232000000001;3",
                    b"42;3155378976000000000",b"42;504911232000000000"):
            with self.subTest(raw=raw),self.assertRaises(ValueError):
                _watcher_identity(raw)

    def test_open_watcher_handle_distinguishes_absent_from_uninspectable(self):
        from unittest.mock import Mock
        kernel=Mock()
        access=0x00100000|0x1000
        kernel.OpenProcess.return_value=17
        self.assertEqual(_open_watcher_handle(kernel,42,access,lambda:0),17)
        kernel.OpenProcess.assert_called_with(access,False,42)
        kernel.OpenProcess.return_value=None
        self.assertIsNone(_open_watcher_handle(kernel,42,access,lambda:87))
        for code in (0,5,6,123):
            with self.subTest(code=code),self.assertRaises(OSError) as error:
                _open_watcher_handle(kernel,42,access,lambda:code)
            self.assertEqual(error.exception.errno,code)

    def test_cleanup_error_never_masks_primary_or_passes_clean_test(self):
        from unittest.mock import patch
        class LockedDirectory:
            name="isolated fixture"
            def cleanup(self):raise PermissionError("locked staged watcher")
        with patch.object(tempfile,"TemporaryDirectory",return_value=LockedDirectory()):
            with self.assertRaisesRegex(AssertionError,"readiness missing") as result:
                with _native_fixture_directory():raise AssertionError("readiness missing")
            self.assertIn("locked staged watcher",result.exception.__notes__[0])
            # With no primary failure the cleanup error itself must fail the test.
            with self.assertRaisesRegex(PermissionError,"locked staged watcher"):
                with _native_fixture_directory():pass
        with self.assertRaisesRegex(AssertionError,"wait failed"):
            _report_cleanup(None,["wait failed"])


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
$script:events=@()
$script:fail=$false
$script:cameraUnavailable=$false
$phoneTrackingLease='fixture-phone-lease'
$imuSession='fixture-imu-session'
function Update-PhoneTrackingLease($Lease){
    if($Lease -cne $phoneTrackingLease){throw 'wrong phone lease'}
    $script:events+='phone'
}
function Update-ImuSession($Session){
    if($Session -cne $imuSession){throw 'wrong IMU session'}
    $script:events+='imu'
}
function Invoke-ImuSessionCommand($Command,$Expected){
    $script:requests+=@($Command,$Expected)
    $script:events+=$Command
    if($script:cameraUnavailable -and $Command.StartsWith('SET_CAM_MODE ')){return @{Ok=$false;Reply='ERROR:camera-unavailable';Cancelled=$false}}
    return @{Ok=!$script:fail;Cancelled=$false}
}
$controls=Get-ReportedOpticalControls 'STAT:IPD_SHIFT=-25;CAM_MODE=0'
if($controls.Shift -ne -25 -or $controls.Camera -ne 0){throw 'valid selected display settings rejected'}
if((Initialize-SelectedPhoneOpticalControls $controls 'hevc') -ne 0){throw 'wrong returned camera mode'}
if(($script:requests -join '|') -cne 'SET_IPD_SHIFT -25|OK:IPD_SHIFT=-25|SET_CAM_MODE 0|OK:CAM_MODE=0'){throw 'wrong or duplicate driver setting request'}
if(($script:events -join '|') -cne 'phone|imu|SET_IPD_SHIFT -25|phone|imu|SET_CAM_MODE 0'){throw 'settings must follow both ownership heartbeats'}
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
$script:events=@()
if((Initialize-SelectedPhoneOpticalControls $null 'hevc') -ne 0){throw 'legacy camera not off'}
if($script:requests.Count -ne 0 -or $script:events.Count -ne 0){throw 'legacy phone triggered settings copy or heartbeat'}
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
if(!$rejected -or $script:requests.Count -ne 0 -or $script:events.Count -ne 0){throw 'DV camera enabled or invalid acknowledgement'}
$script:cameraUnavailable=$true
if((Initialize-SelectedPhoneOpticalControls $controls 'hevc') -ne 0){throw 'unavailable camera unexpectedly selected'}
if(($script:events -join '|') -cne 'phone|imu|SET_IPD_SHIFT 100|phone|imu|SET_CAM_MODE 3'){throw 'camera failure skipped ownership heartbeat'}
$script:cameraUnavailable=$false
$script:requests=@()
$script:events=@()
$script:fail=$true
$rejected=$false
try { Initialize-SelectedPhoneOpticalControls $controls 'hevc' } catch { $rejected=$true }
if(!$rejected -or $script:requests.Count -ne 2){throw 'failed shift acknowledgement continued'}
if(($script:events -join '|') -cne 'phone|imu|SET_IPD_SHIFT 100'){throw 'failed shift incorrectly continued heartbeat or command'}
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

    def test_cold_launch_one_deadline_keeps_owned_lease_and_exact_hmd_gate(self):
        # Virtual monotonic elapsed time makes delayed process/HMD startup and
        # every terminal path deterministic. No registered OpenVR, process,
        # shared mutex, watchdog, settings file or hardware is touched.
        self.run_ps(r"""
. (Join-Path $env:VRF_TEST_ROOT 'SteamVR_Render_Cap.ps1')
function Get-RenderCapPaths { return @{Config='fixture';Journal='fixture'} }
function Recover-RenderCapLease { param($paths,[scriptblock]$Heartbeat) Invoke-RenderCapHeartbeat $Heartbeat }
function Read-RenderCapJournal { return }
function Enter-RenderCapMutex([scriptblock]$Heartbeat) {
    Invoke-RenderCapHeartbeat $Heartbeat
    return [Threading.Mutex]::new($true)
}
function Write-RenderCapJournal { throw 'Unexpected journal write' }
function Start-RenderCapWatchdog { throw 'Unexpected watchdog launch' }
function Get-Process { param($Name,$ErrorAction)
    if(($Name -ceq 'vrserver' -and $script:clock.ElapsedMilliseconds -ge $script:case.Server) -or
       ($Name -ceq 'vrcompositor' -and $script:clock.ElapsedMilliseconds -ge $script:case.Compositor)) { return 'fixture process' }
}
function Start-Sleep { param([int]$Milliseconds)
    if($Milliseconds -lt 1 -or $Milliseconds -gt 100){throw 'Unbounded readiness sleep'}
    $script:clock.ElapsedMilliseconds+=$Milliseconds
}
function Test-Cancelled { return $script:clock.ElapsedMilliseconds -ge $script:case.Cancel }
function Open-RenderCapApi {
    $script:opens++
    if($script:firstOpen -eq -1){$script:firstOpen=$script:clock.ElapsedMilliseconds}
    if($script:clock.ElapsedMilliseconds -lt [Math]::Max($script:case.Server,$script:case.Compositor)) { $script:earlyOpens++ }
    if($script:case.LateOpen -and $script:clock.ElapsedMilliseconds -ge 44900){$script:clock.ElapsedMilliseconds+=200}
    $api=[pscustomobject]@{}
    $api | Add-Member ScriptMethod IsVrfusionHmd { return $script:clock.ElapsedMilliseconds -ge $script:case.Headset }
    $api | Add-Member ScriptMethod GetCap { $script:capReads++; return 800 }
    $api | Add-Member ScriptMethod SetCap { throw 'Unexpected cap mutation' }
    $api | Add-Member ScriptMethod GetRecommendedSize { return @(800,800) }
    $api | Add-Member ScriptMethod Dispose { $script:disposes++ }
    return $api
}
foreach($case in @(
    @{Name='slow-success';Initial=0;Server=6500;Compositor=8000;Headset=16000;Cancel=99999;Lose=99999;Outcome='ready'},
    @{Name='no-process';Initial=13000;Server=99999;Compositor=99999;Headset=99999;Cancel=99999;Lose=99999;Outcome='timeout'},
    @{Name='wrong-headset';Initial=0;Server=100;Compositor=200;Headset=99999;Cancel=99999;Lose=99999;Outcome='timeout'},
    @{Name='cancel';Initial=0;Server=7000;Compositor=8000;Headset=99999;Cancel=9200;Lose=99999;Outcome='cancel'},
    @{Name='ownership-lost';Initial=0;Server=7000;Compositor=9000;Headset=12000;Cancel=99999;Lose=8000;Outcome='lost'},
    @{Name='late-api';Initial=44900;Server=0;Compositor=0;Headset=44900;Cancel=99999;Lose=99999;LateOpen=$true;Outcome='timeout'}
)) {
    $script:case=$case
    $script:clock=@{ElapsedMilliseconds=[long]$case.Initial}
    $script:opens=0;$script:firstOpen=-1;$script:earlyOpens=0;$script:disposes=0;$script:capReads=0
    $script:beats=0;$script:lastBeat=-1;$script:maxGap=0;$lease=$null;$errorText=''
    try {
        $lease=Start-VrfusionRenderCapLease 900 -ColdStartupClock $script:clock -Heartbeat {
            $now=$script:clock.ElapsedMilliseconds
            if($script:lastBeat -ge 0){$script:maxGap=[Math]::Max($script:maxGap,$now-$script:lastBeat)}
            $script:lastBeat=$now;$script:beats++
            if($now -ge $script:case.Lose){throw [System.OperationCanceledException]::new('synthetic ownership lost')}
        }
    } catch { $errorText=$_.Exception.Message }
    $name=$case.Name
    if($script:earlyOpens){throw "$name opened API before both processes"}
    if($case.Outcome -ceq 'ready') {
        if($errorText -or !$lease -or $lease.Cap -ne 800 -or $script:capReads -ne 1 -or
           $script:clock.ElapsedMilliseconds -ne 16000 -or $script:firstOpen -ne 8000 -or $script:beats -lt 161 -or $script:maxGap -gt 100){throw "$name failed delayed exact readiness: $errorText"}
        Stop-VrfusionRenderCapLease $lease
    } else {
        if($lease -or $script:capReads){throw "$name reached the cap before verified readiness"}
        if($case.Outcome -ceq 'timeout') {
            if($errorText -notlike 'Active headset is not verified VRFusion*'){throw "$name did not time out closed: $errorText"}
            $end=if($case.LateOpen){45100}else{45000}
            if($script:clock.ElapsedMilliseconds -ne $end){throw "$name did not honor the original deadline"}
        } elseif($case.Outcome -ceq 'cancel') {
            if($errorText -or $script:clock.ElapsedMilliseconds -ne 9200){throw "$name did not stop cooperatively: $errorText"}
        } elseif($case.Outcome -ceq 'lost') {
            if($errorText -cne 'synthetic ownership lost' -or $script:clock.ElapsedMilliseconds -ne 8000){throw "$name swallowed ownership loss: $errorText"}
        }
    }
    if($script:opens -ne $script:disposes){throw "$name leaked an unowned/retired API"}
}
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

    def test_utf8_registration_and_journal_paths(self):
        with tempfile.TemporaryDirectory(prefix="vrfusion render utf8 ") as directory:
            base=Path(directory);local=base/"local";runtime=base/"\u0440\u0430\u043d\u0442\u0430\u0439\u043c";config=base/"\u043a\u043e\u043d\u0444\u0438\u0433"
            (local/"openvr").mkdir(parents=True);(runtime/"bin/win64").mkdir(parents=True);config.mkdir()
            (runtime/"bin/win64/openvr_api.dll").touch();target=config/"steamvr.vrsettings"
            target.write_text('{}')
            (local/"openvr/openvrpaths.vrpath").write_text(json.dumps({"runtime":[str(runtime)],"config":[str(config)]},ensure_ascii=False),encoding="utf-8")
            self.run_ps(r"""
. (Join-Path $env:VRF_TEST_ROOT 'SteamVR_Render_Cap.ps1')
$paths=Get-RenderCapPaths
if([IO.Path]::GetFullPath($paths.Config) -cne [IO.Path]::GetFullPath($env:VRF_TEST_CONFIG)){
    throw 'UTF8 registered config path changed'
}
$record=@{Version=1;Config=$paths.Config;OriginalPresent=$true;Original=8192;Applied=720;OwnerPid=1;OwnerTicks='123'}
Write-RenderCapJournal $paths $record
if((Read-RenderCapJournal $paths).Config -cne $paths.Config){throw 'UTF8 journal path changed'}
""",env={**os.environ,"VRF_TEST_ROOT":str(ROOT),"LOCALAPPDATA":str(local),
         "VRF_TEST_CONFIG":str(target.resolve(strict=True))})

    @unittest.skipUnless(os.name=="nt","Windows watchdog and File.Replace")
    def test_watchdog_initial_paths_and_journal_retry(self):
        # Production recovery script/body, with only synthetic registry, settings,
        # owner observations and transient read failures. No real OpenVR lookup,
        # system process scans or shared runtime lease mutex.
        for scenario in ("recovery-dead","normal-dead-after-ready","recovery-other-owner",
                         "normal-other-owner","recovery-live","normal-not-live","recovery-empty",
                         "recovery-superseded-pid","recovery-superseded-ticks","normal-superseded-ticks"):
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory(prefix="vrfusion watchdog retry ") as directory:
                d=Path(directory).resolve(strict=True)
                local=d/"local"; runtime=d/"runtime"; config=d/"config"
                (local/"openvr").mkdir(parents=True)
                (runtime/"bin/win64").mkdir(parents=True)
                (runtime/"bin/win64/openvr_api.dll").touch()
                config.mkdir()
                (local/"openvr/openvrpaths.vrpath").write_text(
                    json.dumps({"runtime":[str(runtime)],"config":[str(config)]}),encoding="utf-8")
                target=config/"steamvr.vrsettings"
                target.write_text(json.dumps({"steamvr":{"maxRecommendedResolution":720,
                                                         "supersampleScale":1.5},
                                              "unrelated":{"fixture":1}}),encoding="utf-8")
                before=target.read_bytes()
                journal=local/"VRFusion/render-cap-lease-v1.json"
                journal.parent.mkdir()
                owner_pid,owner_ticks=1234,"4321"
                record={"Version":1,"Config":str(target),"OriginalPresent":True,
                        "Original":900,"Applied":720,"OwnerPid":owner_pid,
                        "OwnerTicks":"9999" if "other-owner" in scenario else owner_ticks}
                if scenario!="recovery-empty":
                    journal.write_text(json.dumps(record),encoding="utf-8")
                    journal_before=journal.read_bytes()
                ready=journal.parent/f"render-cap-watchdog-{owner_pid}-{owner_ticks}.ready"
                calls=d/"calls.txt"
                successor=d/"successor.json"
                module=d/MODULE.name
                module.write_text(MODULE.read_text(encoding="utf-8-sig")+r"""
$script:originalPaths=${function:Get-RenderCapPaths}
$script:originalJournal=${function:Read-RenderCapJournal}
$script:pathReads=0; $script:journalReads=0; $script:sleeps=0
function Get-RenderCapPaths {
    $script:pathReads++
    [IO.File]::AppendAllText($env:VRF_TEST_CALLS,"paths"+[Environment]::NewLine)
    if($script:pathReads -eq 1){throw 'fixture transient registration read'}
    & $script:originalPaths
}
function Read-RenderCapJournal($Paths) {
    $script:journalReads++
    [IO.File]::AppendAllText($env:VRF_TEST_CALLS,"journal"+[Environment]::NewLine)
    if($script:journalReads -eq 1){throw 'fixture transient journal read'}
    & $script:originalJournal $Paths
}
function Start-Sleep {
    param($Milliseconds,$Seconds)
    $script:sleeps++
    if($script:sleeps -gt 8){throw 'fixture retry did not terminate'}
    if($script:sleeps -le 2 -and [IO.File]::Exists($env:VRF_TEST_READY)){throw 'readiness before validated journal'}
}
function Test-RenderCapOwner($Record) {
    if($env:VRF_TEST_CASE -eq 'recovery-live'){return $true}
    if($env:VRF_TEST_CASE -eq 'normal-dead-after-ready' -or $env:VRF_TEST_CASE -like 'normal-superseded-*'){return ![IO.File]::Exists($env:VRF_TEST_READY)}
    return $false
}
function Enter-RenderCapMutex([scriptblock]$Heartbeat) {
    $mutex=[Threading.Mutex]::new()
    if(!$mutex.WaitOne(0)){throw 'fixture lock not acquired'}
    # Model a successor that published its own lease atomically under the shared
    # lock, after the watchdog's outer owner read but before its acquire.
    # The successor is already dead. Its recovery belongs to its own watcher
    # or explicit startup, not the old owner's recovery-only request.
    if($env:VRF_TEST_CASE -like '*-superseded-*'){
        $fixturePaths=& $script:originalPaths
        $newOwner=& $script:originalJournal $fixturePaths
        if($env:VRF_TEST_CASE.EndsWith('-pid')){$newOwner.OwnerPid=1235}
        else {$newOwner.OwnerTicks='4322'}
        $json=$newOwner | ConvertTo-Json -Compress
        [IO.File]::WriteAllText($fixturePaths.Journal,$json)
        [IO.File]::WriteAllText($env:VRF_TEST_SUCCESSOR,$json)
    }
    return $mutex
}
function Open-RenderCapApi { param($Paths); [IO.File]::AppendAllText($env:VRF_TEST_CALLS,"api"+[Environment]::NewLine) }
function Get-Process { param($Name,$Id,$ErrorAction) }
""",encoding="utf-8-sig")
                watchdog=d/"SteamVR_Render_Cap_Watchdog.ps1"
                shutil.copyfile(ROOT/watchdog.name,watchdog)
                environment={**os.environ,"LOCALAPPDATA":str(local),
                             "VRF_TEST_CASE":scenario,"VRF_TEST_CALLS":str(calls),
                             "VRF_TEST_READY":str(ready),"VRF_TEST_SUCCESSOR":str(successor)}
                command=[PWSH,"-NoProfile","-NonInteractive","-File",str(watchdog),
                         "-OwnerPid",str(owner_pid),"-OwnerTicks",owner_ticks]
                if scenario.startswith("recovery-"):
                    command.append("-RecoveryOnly")
                result=subprocess.run(command,cwd=d,env=environment,capture_output=True,text=True,timeout=12)
                recovered=scenario in ("recovery-dead","normal-dead-after-ready")
                rejected=scenario in ("normal-other-owner","recovery-live","normal-not-live")
                self.assertEqual(result.returncode,1 if rejected else 0,(result.stdout,result.stderr))
                self.assertEqual(calls.read_text().splitlines()[:5],
                                 ["paths","paths","journal","paths","journal"],
                                 "transient initial reads were not retried")
                self.assertEqual(ready.exists(),scenario=="normal-dead-after-ready" or scenario.startswith("normal-superseded-"))
                if "-superseded-" in scenario:
                    self.assertTrue(successor.is_file(),"fixture did not publish successor at lock acquisition")
                    self.assertNotIn("api",calls.read_text().splitlines(),"stale watcher opened runtime API")
                    self.assertEqual(target.read_bytes(),before,"stale watcher restored successor's setting")
                    self.assertTrue(journal.is_file(),"stale watcher removed successor's lease")
                    self.assertEqual(journal.read_bytes(),successor.read_bytes(),"successor lease was changed")
                elif recovered:
                    self.assertFalse(journal.exists())
                    restored=json.loads(target.read_text())
                    self.assertEqual(restored["steamvr"]["maxRecommendedResolution"],900)
                    self.assertEqual(restored["steamvr"]["supersampleScale"],1.5)
                    self.assertEqual(restored["unrelated"]["fixture"],1)
                else:
                    self.assertEqual(target.read_bytes(),before)
                    if scenario=="recovery-empty":
                        self.assertFalse(journal.exists())
                    else:
                        self.assertEqual(journal.read_bytes(),journal_before)

    @unittest.skipUnless(os.name=="nt","Windows watchdog")
    def test_watchdog_directory_is_rejected_without_fallback(self):
        with tempfile.TemporaryDirectory(prefix="vrfusion watchdog directory ") as directory:
            fixture=Path(directory).resolve(strict=True)
            shutil.copyfile(MODULE,fixture/MODULE.name)
            watchdog=ROOT/"SteamVR_Render_Cap_Watchdog.ps1"
            shutil.copyfile(watchdog,fixture/watchdog.name)
            # A present non-file helper must fail closed instead of silently
            # switching implementation. Intercept every attempted process start.
            (fixture/"tools/render_cap/vrfusion_render_cap_watchdog.exe").mkdir(parents=True)
            self.run_ps(r"""
. (Join-Path $env:VRF_TEST_TEMP 'SteamVR_Render_Cap.ps1')
$script:starts=0
function Start-Process { $script:starts++; throw 'unexpected start' }
$rejected=$false
try { Start-RenderCapWatchdog @{Journal=(Join-Path $env:VRF_TEST_TEMP 'lease.json')} }
catch {
    if($_.Exception.Message -notmatch 'native watchdog path is not a file'){throw}
    $rejected=$true
}
if(!$rejected -or $script:starts -ne 0){throw 'non-file native watchdog entered fallback'}
""",directory=fixture,env={**os.environ,"VRF_TEST_TEMP":str(fixture)})

    def test_unready_owned_watchdog_cancelled_or_timeout_is_retired(self):
        for implementation in ("legacy","native"):
            with self.subTest(implementation=implementation), tempfile.TemporaryDirectory(prefix="vrfusion watchdog unready ") as directory:
                fixture=Path(directory).resolve(strict=True)
                shutil.copyfile(MODULE,fixture/MODULE.name)
                watchdog=ROOT/"SteamVR_Render_Cap_Watchdog.ps1"
                shutil.copyfile(watchdog,fixture/watchdog.name)
                native=fixture/"tools/render_cap/vrfusion_render_cap_watchdog.exe"
                if implementation=="native":
                    # No binary is executed in this test: Start-Process below
                    # intercepts the chosen exact helper path.
                    native.parent.mkdir(parents=True);native.touch()
                local=fixture/"local";local.mkdir()
                self.run_ps(r"""
. (Join-Path $env:VRF_TEST_ROOT 'SteamVR_Render_Cap.ps1')
$script:cancelled=$false
function Test-Cancelled { return $script:cancelled }
function Start-Process {
    param($FilePath,$ArgumentList,$WindowStyle,[switch]$PassThru)
    $script:starts++
    $script:startedPath=$FilePath
    $script:watch=[pscustomobject]@{HasExited=$false;Killed=$false;Disposed=$false}
    $script:watch | Add-Member ScriptMethod Kill {$this.HasExited=$true;$this.Killed=$true}
    $script:watch | Add-Member ScriptMethod WaitForExit {param($ms); return $this.HasExited}
    $script:watch | Add-Member ScriptMethod Dispose {$this.Disposed=$true}
    return $script:watch
}
$paths=@{Journal=(Join-Path $env:LOCALAPPDATA 'VRFusion/render-cap-lease-v1.json');Config=(Join-Path $env:VRF_TEST_ROOT 'fixture.vrsettings')}
$native=Join-Path $env:VRF_TEST_ROOT 'tools/render_cap/vrfusion_render_cap_watchdog.exe'
$self=Microsoft.PowerShell.Management\Get-Process -Id $PID
try { $ticks=$self.StartTime.ToUniversalTime().Ticks.ToString();$shell=$self.Path } finally { $self.Dispose() }
$expected=if($env:VRF_TEST_IMPLEMENTATION -eq 'native'){$native}else{$shell}
Write-RenderCapJournal $paths @{Version=1;Config=$paths.Config;OriginalPresent=$false;Original=8192;Applied=720;OwnerPid=$PID;OwnerTicks=$ticks}
foreach($scenario in @('cancel','timeout')){
    $script:cancelled=$false;$failed=$false;$script:watch=$null;$script:starts=0;$script:startedPath=$null
    try { Start-RenderCapWatchdog $paths { if($scenario -eq 'cancel'){$script:cancelled=$true} } } catch {$failed=$true}
    if(!$failed -or $script:starts -ne 1 -or $script:startedPath -ne $expected -or !$script:watch.Killed -or !$script:watch.Disposed){throw 'unready watchdog escaped or wrong implementation selected'}
}
""",directory=fixture,env={**os.environ,"VRF_TEST_ROOT":str(fixture),"LOCALAPPDATA":str(local),"VRF_TEST_IMPLEMENTATION":implementation})


    @unittest.skipUnless(os.name=="nt" and os.environ.get("VRF_RENDER_WATCHDOG_TEST_EXE"),
                         "staged native Windows watchdog not supplied")
    def test_native_watchdog_real_owner_handle_and_recovery_only(self):
        # The staged executable is copied into a private repo-shaped fixture.
        # It executes the production launcher path; only OpenVR/process scans
        # inside the recovery script are mocked. All children are fixture-owned.
        import ctypes
        from ctypes import wintypes
        kernel=ctypes.WinDLL("kernel32",use_last_error=True)
        kernel.OpenProcess.argtypes=[wintypes.DWORD,wintypes.BOOL,wintypes.DWORD]
        kernel.OpenProcess.restype=wintypes.HANDLE
        kernel.QueryFullProcessImageNameW.argtypes=[wintypes.HANDLE,wintypes.DWORD,
                                                   wintypes.LPWSTR,ctypes.POINTER(wintypes.DWORD)]
        kernel.QueryFullProcessImageNameW.restype=wintypes.BOOL
        kernel.WaitForSingleObject.argtypes=[wintypes.HANDLE,wintypes.DWORD]
        kernel.WaitForSingleObject.restype=wintypes.DWORD
        kernel.CloseHandle.argtypes=[wintypes.HANDLE]
        kernel.CloseHandle.restype=wintypes.BOOL
        class MemoryCounters(ctypes.Structure):
            _fields_=[("cb",wintypes.DWORD),("PageFaultCount",wintypes.DWORD)]+[
                (name,ctypes.c_size_t) for name in ("PeakWorkingSetSize","WorkingSetSize",
                 "QuotaPeakPagedPoolUsage","QuotaPagedPoolUsage","QuotaPeakNonPagedPoolUsage",
                 "QuotaNonPagedPoolUsage","PagefileUsage","PeakPagefileUsage","PrivateUsage")]
        psapi=ctypes.WinDLL("psapi",use_last_error=True)
        psapi.GetProcessMemoryInfo.argtypes=[wintypes.HANDLE,ctypes.POINTER(MemoryCounters),wintypes.DWORD]
        psapi.GetProcessMemoryInfo.restype=wintypes.BOOL
        kernel.GetProcessTimes.argtypes=[wintypes.HANDLE]+[ctypes.POINTER(wintypes.FILETIME)]*4
        kernel.GetProcessTimes.restype=wintypes.BOOL
        def working_set(handle):
            data=MemoryCounters();data.cb=ctypes.sizeof(data)
            return data.WorkingSetSize if psapi.GetProcessMemoryInfo(handle,ctypes.byref(data),data.cb) else None
        def cpu_ticks(handle):
            ts=[wintypes.FILETIME() for _ in range(4)]
            if not kernel.GetProcessTimes(handle,*(ctypes.byref(t) for t in ts)):return None
            return sum((t.dwHighDateTime<<32)+t.dwLowDateTime for t in ts[2:])
        def owned_watcher(identity_path,expected,access=0x00100000|0x1000):
            try:
                raw=identity_path.read_bytes()
            except FileNotFoundError:
                return None
            pid,creation_ticks=_watcher_identity(raw)
            handle=_open_watcher_handle(kernel,pid,access,ctypes.get_last_error)
            if not handle:return None # exact PID absent; never wait by PID alone
            try:
                image=ctypes.create_unicode_buffer(32768)
                size=wintypes.DWORD(len(image))
                self.assertTrue(kernel.QueryFullProcessImageNameW(handle,0,image,ctypes.byref(size)),
                                "cannot verify fixture watcher executable")
                self.assertEqual(os.path.normcase(image.value),os.path.normcase(str(expected)),
                                 "fixture watcher executable mismatch")
                ts=[wintypes.FILETIME() for _ in range(4)]
                self.assertTrue(kernel.GetProcessTimes(handle,*(ctypes.byref(t) for t in ts)),
                                "cannot verify fixture watcher creation time")
                observed_ticks=_FILETIME_EPOCH_TICKS+((ts[0].dwHighDateTime<<32)+ts[0].dwLowDateTime)
                self.assertEqual(observed_ticks,creation_ticks,"fixture watcher PID creation mismatch")
                return handle # only a pinned, exact identity may be waited on
            except BaseException:
                kernel.CloseHandle(handle)
                raise
        def working_set_verified(handle,identity_path,expected):
            value=working_set(handle)
            if value is not None:return value
            # Some Windows versions require VM_READ for this advisory metric.
            # Reopen only an independently reverified exact identity; lack of
            # measurement rights cannot weaken the pinned cleanup handle.
            metric_handle=None
            try:
                metric_handle=owned_watcher(identity_path,expected,0x0400|0x0010)
                return working_set(metric_handle) if metric_handle else None
            except (OSError,ValueError,AssertionError):
                return None
            finally:
                if metric_handle and not kernel.CloseHandle(metric_handle):
                    raise AssertionError("verified watcher measurement handle close failed")
        measurements={}
        source=Path(os.environ["VRF_RENDER_WATCHDOG_TEST_EXE"])
        self.assertTrue(source.is_file())
        for scenario in ("crash","graceful","user-change","legacy-crash"):
            with self.subTest(scenario=scenario), _native_fixture_directory() as directory:
                d=Path(directory); local=d/"local"; runtime=d/"runtime"; config=d/"config"
                (local/"openvr").mkdir(parents=True)
                (runtime/"bin/win64").mkdir(parents=True)
                (runtime/"bin/win64/openvr_api.dll").touch()
                config.mkdir()
                (local/"openvr/openvrpaths.vrpath").write_text(json.dumps({"runtime":[str(runtime)],"config":[str(config)]}),encoding="utf-8")
                target=config/"steamvr.vrsettings"
                target.write_text(json.dumps({"steamvr":{"maxRecommendedResolution":720,"supersampleScale":1.5},
                                              "app":{"resolutionScale":80}}))
                journal=local/"VRFusion/render-cap-lease-v1.json"
                native=d/"tools/render_cap/vrfusion_render_cap_watchdog.exe"
                native.parent.mkdir(parents=True)
                if scenario!="legacy-crash":shutil.copyfile(source,native)
                module=d/MODULE.name
                module.write_text(MODULE.read_text(encoding="utf-8-sig")+r"""
function Open-RenderCapApi { param($Paths) }
function Get-Process {
    param($Name,$Id,$ErrorAction)
    if($PSBoundParameters.ContainsKey('Id')){Microsoft.PowerShell.Management\Get-Process -Id $Id -ErrorAction Stop}
}
function Start-Process {
    param($FilePath,$ArgumentList,$WindowStyle,[switch]$PassThru)
    [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'watcher.launching'),'')
    $watch=Microsoft.PowerShell.Management\Start-Process -FilePath $FilePath -ArgumentList $ArgumentList -WindowStyle $WindowStyle -PassThru
    try {
        $identity=('{0};{1}' -f $watch.Id,$watch.StartTime.ToUniversalTime().Ticks)
        $staged=Join-Path $PSScriptRoot 'watcher.identity.new'
        [IO.File]::WriteAllText($staged,$identity,[Text.Encoding]::ASCII)
        [IO.File]::Move($staged,(Join-Path $PSScriptRoot 'watcher.identity'))
    } catch {
        # The wrapper still owns this exact Process when its marker cannot
        # be published; do not leak a child before the real caller sees it.
        $markerError=$_
        $cleanupErrors=@()
        try {
            if (!$watch.HasExited) { $watch.Kill() }
            if (!$watch.WaitForExit(2000)) { throw 'Fixture watcher did not exit after marker failure.' }
        } catch { $cleanupErrors+=($_.Exception.Message) }
        try { $watch.Dispose() } catch { $cleanupErrors+=($_.Exception.Message) }
        if ($cleanupErrors.Count) { Write-Warning ('Fixture watcher marker cleanup: '+($cleanupErrors -join '; ')) -WarningAction Continue }
        throw $markerError
    }
    return $watch
}
""",encoding="utf-8-sig")
                recovery=d/"SteamVR_Render_Cap_Watchdog.ps1"
                recovery_text=(ROOT/recovery.name).read_text(encoding="utf-8-sig")
                original="$ErrorActionPreference='Stop'"
                self.assertIn(original,recovery_text)
                recovery.write_text(recovery_text.replace(original,original+"""
if($RecoveryOnly){[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'recovery.invoked'),'')}
""",1),encoding="utf-8-sig")
                owner=d/"owner.ps1"
                owner.write_text(r"""
$ErrorActionPreference='Stop'
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'owner.entered'),'')
. (Join-Path $PSScriptRoot 'SteamVR_Render_Cap.ps1')
$paths=Get-RenderCapPaths
$record=@{Version=1;Config=$paths.Config;OriginalPresent=$false;Original=8192;Applied=720;OwnerPid=$PID;OwnerTicks=(Microsoft.PowerShell.Management\Get-Process -Id $PID).StartTime.ToUniversalTime().Ticks.ToString()}
Write-RenderCapJournal $paths $record
Start-RenderCapWatchdog $paths
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'owner.ready'),'')
while(!(Test-Path -LiteralPath (Join-Path $PSScriptRoot 'owner.release'))){Start-Sleep -Milliseconds 50}
Recover-RenderCapLease $paths -CurrentOwner
""",encoding="utf-8-sig")
                environment={**os.environ,"LOCALAPPDATA":str(local)}
                # The exact staged copy must execute, not a local fallback.
                watcher=None
                identity=d/"watcher.identity"
                expected=Path(PWSH).resolve() if scenario=="legacy-crash" else native.resolve()
                log_path=d/"owner.log"
                with log_path.open("w+b") as owner_log:
                    proc=subprocess.Popen([PWSH,"-NoProfile","-NonInteractive","-File",str(owner)],
                                          env=environment,stdout=owner_log,stderr=subprocess.STDOUT)
                    def startup_detail(reason):
                        markers={name:(d/name).exists() for name in
                                 ("owner.entered","watcher.launching","watcher.identity","owner.ready","recovery.invoked")}
                        # Read with an independent file handle; never seek a
                        # redirected handle while the child is still writing.
                        try:
                            with log_path.open("rb") as log:
                                length=log.seek(0,os.SEEK_END);log.seek(max(0,length-8192))
                                tail=log.read(8192).decode(errors="replace")
                        except OSError as error:tail=f"cannot read owner log: {error}"
                        return (f"{reason}; owner returncode={proc.poll()}, markers={markers}, "
                                f"verified watcher handle={bool(watcher)}, journal={journal.exists()}\nowner.log:\n{tail}")
                    def acquire_watcher():
                        try:return owned_watcher(identity,expected)
                        except (OSError,ValueError,AssertionError) as error:
                            raise AssertionError(startup_detail(f"watcher identity rejected: {error}")) from error
                    try:
                        # Outer fixture budget includes a cold PowerShell
                        # startup/runner scheduling, not the production 3s ACK.
                        deadline=time.monotonic()+_WATCHER_STARTUP_SECONDS
                        while not (d/"owner.ready").exists() and time.monotonic()<deadline:
                            if watcher is None:watcher=acquire_watcher()
                            if proc.poll() is not None:
                                self.fail(startup_detail("owner exited before watchdog readiness"))
                            time.sleep(.05)
                        if not (d/"owner.ready").exists():
                            self.fail(startup_detail("native watchdog readiness missing"))
                        if watcher is None:watcher=acquire_watcher()
                        if not watcher:self.fail(startup_detail("watcher is not alive or identity unavailable"))
                        self.assertEqual(kernel.WaitForSingleObject(watcher,0),0x102)
                        self.assertFalse((d/"recovery.invoked").exists(),"recovery started before owner exit")
                        if scenario in ("crash","legacy-crash"):
                            # Compare idle resources on the actual owned watcher,
                            # not a system-wide process list or SteamVR runtime.
                            cpu_before=cpu_ticks(watcher);time.sleep(1.2);cpu_after=cpu_ticks(watcher)
                            measurements[scenario]={"working_set_bytes":working_set_verified(watcher,identity,expected),
                                "cpu_100ns_delta":cpu_after-cpu_before if cpu_before is not None and cpu_after is not None else None}
                        if scenario!="legacy-crash":
                            # Wrong creation time must never acknowledge or restore.
                            bad=subprocess.run([str(native),"--owner-pid",str(proc.pid),"--owner-ticks","1"],
                                               env=environment,capture_output=True,timeout=5)
                            self.assertNotEqual(bad.returncode,0)
                            self.assertFalse((journal.parent/f"render-cap-watchdog-{proc.pid}-1.ready").exists())
                        self.assertTrue(journal.exists())
                        if scenario=="graceful":
                            (d/"owner.release").touch()
                            self.assertEqual(proc.wait(timeout=8),0)
                        else:
                            if scenario=="user-change":
                                target.write_text(json.dumps({"steamvr":{"maxRecommendedResolution":600,
                                                                       "supersampleScale":1.5},
                                                               "app":{"resolutionScale":80}}))
                            proc.terminate();proc.wait(timeout=5)
                        self.assertEqual(kernel.WaitForSingleObject(watcher,16000),0,"native process did not exit")
                        self.assertFalse(journal.exists(),"owned journal was not recovered")
                        self.assertEqual((d/"recovery.invoked").exists(),scenario in ("crash","user-change"))
                        restored=json.loads(target.read_text())
                        if scenario=="user-change":
                            self.assertEqual(restored["steamvr"]["maxRecommendedResolution"],600)
                        else:
                            self.assertNotIn("maxRecommendedResolution",restored["steamvr"])
                        self.assertEqual(restored["steamvr"]["supersampleScale"],1.5)
                        self.assertEqual(restored["app"]["resolutionScale"],80)
                    finally:
                        primary=sys.exc_info()[1]
                        errors=[]
                        try:
                            if proc.poll() is None:proc.terminate();proc.wait(timeout=10)
                        except (OSError,subprocess.TimeoutExpired) as error:
                            errors.append(f"owner cleanup failed: {error}")
                        try:
                            # A failure before owner.ready still owns the
                            # watcher if its exact identity was published.
                            if watcher is None:watcher=owned_watcher(identity,expected)
                            if watcher:
                                result=kernel.WaitForSingleObject(watcher,45000)
                                if result!=0:errors.append(f"verified watcher cleanup wait failed: {result}")
                            elif (d/"watcher.launching").exists() and not identity.exists():
                                errors.append("watcher identity not published; no unverified process was touched")
                        except (OSError,ValueError,AssertionError) as error:
                            errors.append(f"watcher cleanup identity unavailable: {error}")
                        finally:
                            if watcher and not kernel.CloseHandle(watcher):
                                errors.append("verified watcher handle close failed")
                        _report_cleanup(primary,errors)
        print("WATCHDOG_IDLE_MEASUREMENTS",json.dumps(measurements,sort_keys=True))

if __name__=="__main__":unittest.main()
