"""F1 selected second-device/owned-forward launcher tests, no real ADB or VR."""
import os
from pathlib import Path
import shutil
import subprocess
import unittest
PWSH=shutil.which('pwsh') or shutil.which('powershell')
LAUNCHER=Path(__file__).resolve().parents[1]/'Start_VR_Session.ps1'
@unittest.skipUnless(PWSH,'PowerShell unavailable')
class F1Launcher(unittest.TestCase):
    def test_exact_role_and_owned_forward(self):
        script=r"""
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER,[ref]$null,[ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-F1PhysicalProof','Get-F1PairProof','Get-F1ForwardRows','Open-F1Companion','Close-F1Companion','Get-C5OverlayArgs','Test-C5OverlayReply')},$true)){. ([ScriptBlock]::Create($node.Extent.Text))}
function Assert-Test($ok){if(!$ok){throw 'F1 fixture assertion failed'}}
function Get-AdbDevices($Adb){@('primary','second','alias')}
$script:rows=@();$script:removed=0;$script:claim=0
function Invoke-SessionAdb($Executable,$Arguments,$TimeoutMs,[switch]$Quiet,[switch]$FinishOnStop,[switch]$ExitCodeOnly){
    $s=$Arguments -join '|';$lines=@()
    if($s -ceq '-s|primary|shell|getprop|ro.serialno' -or $s -ceq '-s|alias|shell|getprop|ro.serialno'){$lines=@('fixtureHardwareA')}
    elseif($s -ceq '-s|second|shell|getprop|ro.serialno'){$lines=@('fixtureHardwareB')}
    elseif($s -ceq '-s|second|shell|content|call|--uri|content://com.vrfusion.tracker.companion|--method|open_f1_pointer_v1|--arg|0123456789abcdef0123456789abcdef'){$script:claim++;$lines=@('Result: Bundle[{companion_port=23456}]')}
    elseif($s -ceq 'forward|--list'){$lines=$script:rows}
    elseif($s -cmatch '^\-s\|second\|forward\|--no-rebind\|tcp:([0-9]+)\|tcp:23456$'){$script:rows=@("second tcp:$($matches[1]) tcp:23456")}
    elseif($s -cmatch '^\-s\|second\|forward\|--remove\|tcp:([0-9]+)$'){$script:removed++;$script:rows=@()}
    else{throw 'Unexpected mock command'}
    return [pscustomobject]@{Code=0;Lines=$lines;Cancelled=$false}
}
$proof=Get-F1PairProof 'adb' 'primary' 'second';Assert-Test ($proof.Primary -cne $proof.Companion)
$bad=$false;try{$null=Get-F1PairProof 'adb' 'primary' 'alias'}catch{$bad=$true};Assert-Test $bad
$bad=$false;try{$null=Get-F1PairProof 'adb' 'primary' 'absent'}catch{$bad=$true};Assert-Test $bad
$owned=Open-F1Companion 'adb' 'primary' 'second' '0123456789abcdef0123456789abcdef' $proof
Assert-Test ($owned.Serial -ceq 'second' -and $owned.Remote -eq 23456 -and $owned.Local -gt 0 -and $script:claim -eq 1)
$script:rows=@("elsewhere tcp:$($owned.Local) tcp:23456");$bad=$false;try{Close-F1Companion 'adb' $owned}catch{$bad=$true};Assert-Test ($bad -and $script:removed -eq 0)
$script:rows=@("second tcp:$($owned.Local) tcp:23456");Close-F1Companion 'adb' $owned;Assert-Test ($script:removed -eq 1);Close-F1Companion 'adb' $owned;Assert-Test ($script:removed -eq 1)
function Get-L4ProducerIdentity { '123:456' }
$a=@(Get-C5OverlayArgs 2 $false 2345);Assert-Test (($a -join '|') -ceq '--view-menu|2|123|456|--companion-port|2345')
Assert-Test (Test-C5OverlayReply 'OVERLAY_OK;F1_POINTER=ready;C5_MENU=armed' $false $true)
Assert-Test (Test-C5OverlayReply 'OVERLAY_OK;F1_POINTER=ready;T5_READ=ready;C5_MENU=armed' $true $true)
Assert-Test (!(Test-C5OverlayReply 'OVERLAY_OK;F1_POINTER=retired;C5_MENU=armed' $false $true))
Assert-Test (!(Test-C5OverlayReply 'OVERLAY_OK;C5_MENU=armed' $false $true))
Assert-Test (!(Test-C5OverlayReply 'OVERLAY_OK;F1_POINTER=ready;C5_MENU=armed' $false $false))
'PASS'
"""
        r=subprocess.run([PWSH,'-NoProfile','-NonInteractive','-Command',script],env={**os.environ,'VRF_LAUNCHER':str(LAUNCHER)},capture_output=True,text=True,timeout=20)
        self.assertEqual(r.returncode,0,r.stdout+r.stderr);self.assertIn('PASS',r.stdout)
    def test_no_primary_retarget_or_auto_role(self):
        source=LAUNCHER.read_text(encoding='utf-8');self.assertIn('$companionRequested=$PSBoundParameters.ContainsKey(\'CompanionSerial\')',source)
        self.assertIn('if($companionRequested){$companionProof=Get-F1PairProof $adb $serial $CompanionSerial}',source)
        self.assertIn('Close-F1Companion $adb $companionForward',source)
        branch=source[source.index('function Open-F1Companion'):source.index('function Test-NativeH264Helper')]
        for forbidden in ('PC_START','SET_PAD','am start','--remove-all','IMU_SESSION','AudioMic'):
            self.assertNotIn(forbidden,branch)
    def test_exclusive_primary_admission_and_retirement(self):
        script=r"""
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER,[ref]$null,[ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('New-ImuSession','Bind-ImuSession','Stop-ImuSession','Stop-PhoneTrackingLease','Confirm-ExclusiveVideoRetirement')},$true)){. ([ScriptBlock]::Create($node.Extent.Text))}
function Assert-Test($ok){if(!$ok){throw 'exclusive fixture assertion failed'}}
function Confirm-IPv4($Address){return $Address}
function Test-Cancelled{return $false}
function Assert-SessionPowerLifetime {}
function Update-PhoneTrackingLease($Lease) {}
$script:commands=@();$script:reply='OK:IMU_SESSION_EXCLUSIVE_BOUND'
function Invoke-ImuSessionCommand($Command,$Expected,[switch]$FinishOnStop){
    $script:commands+=@($Command)
    return @{Cancelled=$false;Ok=($script:reply -ceq $Expected);Reply=$script:reply}
}
$lease=New-ImuSession '192.0.2.7' -Exclusive
Bind-ImuSession $lease
Assert-Test ($lease.Bound -and $lease.Exclusive -and $script:commands.Count -eq 1 -and $script:commands[0] -ceq "BIND_IMU_SESSION_EXCLUSIVE 192.0.2.7 $($lease.Nonce)")
$script:reply='ERROR:imu-session-mismatch';$bad=$false;try{Stop-ImuSession $lease}catch{$bad=$true};Assert-Test $bad
$script:reply='OK:IMU_SESSION_UNBOUND';Stop-ImuSession $lease
$legacy=New-ImuSession '192.0.2.8';$script:reply='OK:IMU_SESSION_BOUND';Bind-ImuSession $legacy
Assert-Test ($script:commands[-1] -ceq "BIND_IMU_SESSION 192.0.2.8 $($legacy.Nonce)")
$script:reply='ERROR:imu-session-mismatch';Stop-ImuSession $legacy
$script:reply='OK:IMU_SESSION_BOUND';$bad=$false;$candidate=New-ImuSession '192.0.2.9' -Exclusive
try{Bind-ImuSession $candidate}catch{$bad=$true};Assert-Test ($bad -and !$candidate.Bound)
$phone=@{Address='127.0.0.1';Port=1234;Token=('a'*32);Mode='Owned';VideoIdleSupported=$true;ModernAdvertised=$true}
$script:idle='IDLE';$script:probeClosed=0
function New-RefreshProbe($Address,$Port,$Command,$RequestTimeoutMs){Assert-Test ($Command -ceq "PC_VIDEO_IDLE $($phone.Token)");return @{}}
function Poll-DisplayRefresh($Probe){return @{VideoIdleReply=$script:idle}}
function Close-RefreshProbe($Probe){$script:probeClosed++}
Confirm-ExclusiveVideoRetirement $phone
Assert-Test ($script:probeClosed -eq 1)
$script:idle='DENIED';$bad=$false;try{Confirm-ExclusiveVideoRetirement $phone}catch{$bad=$true}
Assert-Test ($bad -and $script:probeClosed -eq 2)
function Invoke-PhoneTrackingLeaseCommand($Lease,$Verb,$TimeoutMs,[switch]$FinishOnStop){Assert-Test ($Verb -ceq 'PC_STOP' -and $FinishOnStop);return $script:phoneState}
$script:phoneState='STALE';$bad=$false;try{Stop-PhoneTrackingLease $phone -RequireOwnedAck}catch{$bad=$true};Assert-Test $bad
$script:phoneState='STOPPED';Stop-PhoneTrackingLease $phone -RequireOwnedAck
'PASS'
"""
        r=subprocess.run([PWSH,'-NoProfile','-NonInteractive','-Command',script],env={**os.environ,'VRF_LAUNCHER':str(LAUNCHER)},capture_output=True,text=True,timeout=20)
        self.assertEqual(r.returncode,0,r.stdout+r.stderr);self.assertIn('PASS',r.stdout)
        source=LAUNCHER.read_text(encoding='utf-8')
        self.assertIn('Confirm-ExclusiveVideoRetirement $phoneTrackingLease',source)
        self.assertIn("BIND_IMU_SESSION_EXCLUSIVE",source)
        self.assertIn("Exclusive primary requires modern exact phone ownership",source)
        self.assertEqual(source.count('VRFUSION_EXCLUSIVE_RETIRE_V1'),1)
        self.assertLess(source.index('Confirm-ExclusiveVideoRetirement $phoneTrackingLease'),source.index('$exclusiveRetirementConfirmed=($strictRetirement -and $result -eq 0)'))
        self.assertIn('if ($result -eq 0 -and $exclusiveRetirementConfirmed -and $uiDiagnosticNonce)',source)
        self.assertLess(source.index('$exclusiveRetirementConfirmed=($strictRetirement -and $result -eq 0)'),source.index('VRFUSION_EXCLUSIVE_RETIRE_V1'))
if __name__=='__main__':unittest.main()
