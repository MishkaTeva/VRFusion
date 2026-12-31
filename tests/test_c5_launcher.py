"""C5 launcher contracts, no SteamVR, ADB, controller or live UDP."""
import os
from pathlib import Path
import shutil
import subprocess
import unittest
PWSH = shutil.which("pwsh") or shutil.which("powershell")
LAUNCHER = Path(__file__).resolve().parents[1] / "Start_VR_Session.ps1"

@unittest.skipUnless(PWSH,"PowerShell unavailable")
class C5Launcher(unittest.TestCase):
    def test_exact_slot_mapping_and_registered_runtime(self):
        script = r"""
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER,[ref]$null,[ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Test-C5PadReply','Get-C5OverlayArgs','Test-C5OverlayReply')},$true)) { . ([ScriptBlock]::Create($node.Extent.Text)) }
function Assert-Test($value){if(!$value){throw 'C5 fixture failure'}}
$good='PAD:SLOT=2;REQ=2;MASK=0;SWAP=0;LSTK=1;RSTK=2;AXES=0,1,2,3;AINV=1,1,1,1;MAP=8,9,3,4,2,7,0,0,11,12,0,0,0,0,1,6'
Assert-Test (Test-C5PadReply 2 $good)
foreach($bad in @($good.Replace('REQ=2','REQ=-1'),$good.Replace('SLOT=2','SLOT=1'),$good.Replace('7,0,0,11','7,10,5,11'),$good.Replace('7,0,0,11','7,0,5,11'),($good+';EXTRA=1'))){Assert-Test (!(Test-C5PadReply 2 $bad))}
Assert-Test (!(Test-C5PadReply 1 $good))
Assert-Test (Test-C5OverlayReply 'OVERLAY_OK;LIVE=0;C5_MENU=armed')
Assert-Test (Test-C5OverlayReply 'OVERLAY_OK;LIVE=0;T5_READ=ready;C5_MENU=armed' $true)
foreach($m in @('OVERLAY_OK;C5_MENU=armed','OVERLAY_OK;T5_READ=retired;C5_MENU=armed','OVERLAY_OK;T5_READ=ready;T5_READ=ready;C5_MENU=armed')){Assert-Test (!(Test-C5OverlayReply $m $true))}
Assert-Test (!(Test-C5OverlayReply 'OVERLAY_OK;T5_READ=ready;C5_MENU=armed'))
foreach($m in @('OVERLAY_OK;C5_MENU=pending','OVERLAY_OK;C5_MENU=retired','OVERLAY_OK;C5_MENU=armed;C5_MENU=armed','OVERLAY_OK;C5_MENU=armed;X=1','OLD;C5_MENU=armed')){Assert-Test (!(Test-C5OverlayReply $m))}
function Get-L4ProducerIdentity { '123:456' }
$a=@(Get-C5OverlayArgs 2);Assert-Test ($a.Count -eq 4 -and ($a -join '|') -ceq '--view-menu|2|123|456')
$a=@(Get-C5OverlayArgs 2 $true);Assert-Test ($a.Count -eq 4 -and ($a -join '|') -ceq '--view-menu-reading|2|123|456')
$bad=$false;try{$null=Get-C5OverlayArgs -1}catch{$bad=$true};Assert-Test $bad
function Get-L4ProducerIdentity { '123:0' }
$bad=$false;try{$null=Get-C5OverlayArgs 2}catch{$bad=$true};Assert-Test $bad
'PASS'
"""
        result=subprocess.run([PWSH,"-NoProfile","-NonInteractive","-Command",script],env={**os.environ,"VRF_LAUNCHER":str(LAUNCHER)},capture_output=True,text=True,timeout=20)
        self.assertEqual(result.returncode,0,result.stdout+result.stderr)
        self.assertIn("PASS",result.stdout)
    def test_no_default_arm_restart_or_remap(self):
        source=LAUNCHER.read_text(encoding="utf-8")
        self.assertIn("$viewMenuRequested=$PSBoundParameters.ContainsKey('ViewMenuSlot')",source)
        self.assertIn("if (!$viewMenuRequested -and $overlayExe",source)
        branch=source[source.index('    if ($viewMenuRequested) {\n        if (!$isWindowsHost'):]
        branch=branch.split('    Update-PhoneTrackingLease $phoneTrackingLease\n    if (Test-Cancelled)',1)[0]
        self.assertIn('Test-C5PadReady $ViewMenuSlot',branch)
        self.assertIn('Get-C5OverlayArgs $ViewMenuSlot',branch)
        self.assertIn('Test-C5OverlayReady',branch)
        self.assertNotIn('MAP_BTN ',branch)
        self.assertNotIn('Stop-Process',branch)
if __name__=='__main__':unittest.main()
