"""Read-only AST fixtures for the explicit HDR PiP launch. Never start SteamVR/ADB."""
import os
from pathlib import Path
import shutil
import subprocess
import unittest

PWSH = shutil.which("pwsh") or shutil.which("powershell")
ROOT = Path(__file__).resolve().parents[1]
LAUNCHER = ROOT / "Start_VR_Session.ps1"

@unittest.skipUnless(PWSH, "PowerShell unavailable")
class L4Launcher(unittest.TestCase):
    def run_ast(self, body):
        script = r"""
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER,[ref]$null,[ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
    $n.Name -in @('Test-L4Request','Test-NativeL4Helper','Get-L4ProducerIdentity')},$true)){
    . ([ScriptBlock]::Create($node.Extent.Text))
}
function Assert-Test($value){if(!$value){throw 'L4 fixture assertion failed'}}
""" + body
        result = subprocess.run([PWSH,"-NoProfile","-NonInteractive","-Command",script],
            env={**os.environ,"VRF_LAUNCHER":str(LAUNCHER)},text=True,capture_output=True,timeout=20)
        self.assertEqual(result.returncode,0,result.stdout+"\n"+result.stderr)
        self.assertIn("PASS",result.stdout)

    def test_explicit_mode_and_capability(self):
        self.run_ast(r"""
Assert-Test (Test-L4Request hevc_hdr10 120 $false)
foreach($mode in @('hevc','hevc10','hevc_hlg','hevc_hdr10plus','hevc_dovi_p81','h264')){
    Assert-Test (!(Test-L4Request $mode 120 $false))
}
Assert-Test (!(Test-L4Request hevc_hdr10 60 $false))
Assert-Test (!(Test-L4Request hevc_hdr10 120 $true))
function Invoke-SessionAdb($Path,$Arguments,$TimeoutMs,[switch]$Quiet){
    Assert-Test ($Arguments.Count -eq 1 -and $Arguments[0] -ceq '--native-l4-capabilities' -and $TimeoutMs -eq 5000)
    return $script:result
}
$script:result=@{Code=0;Lines=@('GPU_NATIVE_L4_CAPS:V1=1');Cancelled=$false}
Assert-Test (Test-NativeL4Helper 'fixture')
$script:result.Lines=@('GPU_NATIVE_L4_CAPS:V1=1','GPU_NATIVE_L4_CAPS:V1=1')
Assert-Test (!(Test-NativeL4Helper 'fixture'))
$script:result.Lines=@('GPU_NATIVE_L4_CAPS:V1=0')
Assert-Test (!(Test-NativeL4Helper 'fixture'))
$script:result.Lines=@('GPU_NATIVE_L4_CAPS:V1=1');$script:result.Code=1
Assert-Test (!(Test-NativeL4Helper 'fixture'))
$script:result.Code=0;$script:result.Cancelled=$true
Assert-Test (!(Test-NativeL4Helper 'fixture'))
'PASS'
""")

    def test_exact_runtime_path_identity_and_aba(self):
        self.run_ast(r"""
$base=Join-Path ([IO.Path]::GetTempPath()) 'l4-identity-fixture'
$expected=[IO.Path]::GetFullPath((Join-Path $base 'vrserver.exe'))
$created=[DateTime]::new(2026,1,1,1,1,1,[DateTimeKind]::Utc)
$first=[pscustomobject]@{Id=345;Path=$expected;StartTime=$created;HasExited=$false}
$second=[pscustomobject]@{Id=345;Path=$expected;StartTime=$created;HasExited=$false}
function Get-RenderCapPaths { return @{Dll=(Join-Path $base 'openvr_api.dll')} }
function Test-Path($LiteralPath,$PathType){ return $LiteralPath -ceq $expected }
function Get-Process($Name,$Id){
    if($Name){return $script:processes}
    Assert-Test ($Id -eq 345);return $script:second
}
$script:processes=@($first)
Assert-Test ((Get-L4ProducerIdentity) -ceq ('345:{0}' -f $created.ToFileTimeUtc()))
function Refused {
    $rejected=$false; try{$null=Get-L4ProducerIdentity}catch{$rejected=$true}
    Assert-Test $rejected
}
$script:processes=@($first,$first);Refused
$script:processes=@();Refused
$script:processes=@($first);$first.Path=Join-Path $base 'wrong.exe';Refused
$first.Path=$expected;$second.StartTime=$created.AddTicks(1);Refused
$second.StartTime=$created;$second.HasExited=$true;Refused
'PASS'
""")

    def test_production_no_implicit_fallback_or_camera_activation(self):
        source=LAUNCHER.read_text(encoding="utf-8")
        self.assertIn("if ($ExperimentalHdrPip -and ($Stop -or $ResolveUi",source)
        self.assertIn("if ($ExperimentalHdrPip) { $nativeArgs += @('--experimental-l4-producer',(Get-L4ProducerIdentity)) }",source)
        branch=source[source.index("if ($ExperimentalHdrPip) {\n                # Do not send SET_CAM_MODE"):]
        branch=branch.split("} else {\n                $driverCameraMode=Initialize-SelectedPhoneOpticalControls",1)[0]
        self.assertNotIn("Invoke-ImuSessionCommand 'SET_CAM_MODE",branch)
        self.assertIn("$driverDisplay.Camera -eq 4 -and $driverDisplay.Ready",branch)
        for marker in ("Experimental HDR PiP local native route not ready",
                       "Experimental HDR PiP native stream did not activate",
                       "Experimental HDR PiP selected camera retired",
                       "Experimental HDR PiP scope/rate changed",
                       "Experimental HDR PiP native stream ended unexpectedly"):
            self.assertIn(marker,source)
        self.assertIn("if (!$ExperimentalHdrPip -and $useNative -and $driverDisplayPolling",source)

if __name__ == "__main__":
    unittest.main()
