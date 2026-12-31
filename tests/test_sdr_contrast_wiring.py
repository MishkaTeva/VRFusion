"""P5 explicit experimental route and hardware-free native CLI/launcher checks."""
from pathlib import Path
import re
import shutil
import subprocess
import sys
import unittest

ROOT=Path(__file__).resolve().parents[1]
CANDIDATE=None

def compact(name):
    return re.sub(r"\s+", "", (ROOT/name).read_text(encoding="utf-8"))

class ContrastWiring(unittest.TestCase):
    def test_native_private_surface_and_completion(self):
        c=compact("tools/native_nvenc/consumer.cpp")
        gpu=compact("tools/native_nvenc/sdr_contrast_runtime.h")
        self.assertIn("unsignedcontrastPercent=0",c)
        self.assertIn("a.hdr!=L\"off\"||a.bitrate==0",c)
        self.assertIn("incompatible=incompatible||a.h2PreviewEye!=0",c)
        self.assertIn("sl.contrastSurface=contrast->CreateSurface(sl.texture.Get());encodeTexture=sl.contrastSurface.Output()",c)
        self.assertIn("abandoned=true;req(contrast->Dispatch",c)
        self.assertIn("if(contrast)checkContrastFrame(sl,vrfusion_native::sdr_luma_contrast::Stage::Submit);",c)
        self.assertIn("if(sl.scaled||contrast)abandoned=false;",c)
        self.assertIn("s.source_.Get()==s.output_.Get()",gpu)
        self.assertIn("ctx->CopyResource(s.output_.Get(),s.source_.Get())",gpu)
        self.assertIn("ctx->CSSetUnorderedAccessViews(0,1,&uav,nullptr)",gpu)
        self.assertNotIn("D3D11_USAGE_STAGING",gpu)

    def test_launcher_refuses_fallback_and_ui_normal_is_off(self):
        p=compact("Start_VR_Session.ps1")
        ui=compact("vrfusion_ui/src/main.rs")
        owner=compact("vrfusion_ui/src/session_control.rs")
        self.assertIn("if($ExperimentalSdrContrastPercent-gt0-and(!$useNative",p)
        self.assertIn("NativeDolbyVisionP8.1didnotactivate.Nofallbackallowed.",p)
        self.assertIn("ExperimentalSDRcontrastnativestreamdidnotactivate.Nofallbackallowed.",p)
        self.assertIn("ExperimentalSDRcontrastnativestreamendedunexpectedly.Nofallbackallowed.",p)
        self.assertIn("if(!$useNative-or$colorMode-eq'hevc_dovi_p81'-or$ExperimentalSdrContrastPercent-gt0)",p)
        self.assertIn("contrast_percent:ifcontrast_start{self.contrast_percent}else{0}",ui)
        self.assertIn("ifcontrast_percent>0{command.arg(\"-ExperimentalSdrContrastPercent\")",owner)

    @unittest.skipUnless(shutil.which("pwsh") or shutil.which("powershell"),"PowerShell unavailable")
    def test_actual_launcher_pure_policy_and_exact_capability(self):
        shell=shutil.which("pwsh") or shutil.which("powershell")
        script=r'''
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile((Join-Path (Get-Location) 'Start_VR_Session.ps1'),[ref]$null,[ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Test-SdrContrastRequest','Test-NativeSdrContrastHelper')},$true)){. ([ScriptBlock]::Create($node.Extent.Text))}
if (!(Test-SdrContrastRequest 20 h264 60 30 120 $false)){throw 'valid'}
if (!(Test-SdrContrastRequest 40 hevc 59.94 5 120 $false)){throw 'valid hevc'}
foreach($mode in @('hevc10','hevc_hdr10','hevc_hlg','H264','')){if(Test-SdrContrastRequest 20 $mode 60 30 120 $false){throw 'bad mode'}}
foreach($fps in @(0,60.01,120,[double]::NaN,[double]::PositiveInfinity)){if(Test-SdrContrastRequest 20 h264 $fps 30 120 $false){throw 'bad fps'}}
foreach($bitrate in @(0,4,151)){if(Test-SdrContrastRequest 20 h264 60 $bitrate 120 $false){throw 'bad rate'}}
foreach($pct in @(0,41)){if(Test-SdrContrastRequest $pct h264 60 30 120 $false){throw 'bad strength'}}
if ((Test-SdrContrastRequest 20 h264 60 30 119 $false) -or (Test-SdrContrastRequest 20 h264 60 30 120 $true)){throw 'bad source'}
function Invoke-SessionAdb($Path,$Arguments,$TimeoutMs,[switch]$Quiet){
  if($Arguments.Count -ne 1 -or $Arguments[0] -cne '--native-sdr-contrast-capabilities'){throw 'wrong probe'}
  return $script:fixture
}
$script:fixture=@{Cancelled=$false;Code=0;Lines=@('GPU_NATIVE_SDR_CONTRAST_CAPS:V1=1')}
if(!(Test-NativeSdrContrastHelper 'fixture')){throw 'valid probe'}
foreach($lines in @(@('GPU_NATIVE_SDR_CONTRAST_CAPS:V1=0'),@('GPU_NATIVE_SDR_CONTRAST_CAPS:V1=1','extra'),@('gpu_native_sdr_contrast_caps:V1=1'))){
  $script:fixture.Lines=@($lines);if(Test-NativeSdrContrastHelper 'fixture'){throw 'bad probe'}
}
'P5 launcher constraints PASS'
'''
        proc=subprocess.run([shell,"-NoProfile","-NonInteractive","-Command",script],cwd=ROOT,text=True,capture_output=True,timeout=20)
        self.assertEqual(proc.returncode,0,proc.stdout+proc.stderr)

    def test_actual_native_cli_rejects_bad_modes_before_resources(self):
        if not CANDIDATE:self.skipTest("requires native candidate")
        def run(*a):
            return subprocess.run([CANDIDATE,*a],cwd=ROOT,stdin=subprocess.DEVNULL,capture_output=True,timeout=3)
        cap=run("--native-sdr-contrast-capabilities")
        self.assertEqual((cap.returncode,cap.stdout.strip()),(0,b"GPU_NATIVE_SDR_CONTRAST_CAPS:V1=1"))
        # Existing LICENSE is a read-only stop-file sentinel: even the legal
        # invocation returns before opening mapping, GPU, ADB or TCP.
        base=["--host","127.0.0.1","--codec","h264","--hdr","off","--bitrate","30","--fps","60","--stop-file",str(ROOT/"LICENSE")]
        opt=["--experimental-sdr-contrast-percent","20"]
        good=run(*base,*opt)
        self.assertEqual((good.returncode,good.stdout,good.stderr),(0,b"",b""))
        for bad in [base+["--fps","60.01"]+opt,base+["--bitrate","0"]+opt,
                    base+["--codec","hevc","--hdr","hdr10"]+opt,base+["--experimental-sdr-contrast-percent","0"],
                    base+["--experimental-sdr-contrast-percent","41"],base+opt+opt,
                    base+opt+["--h2-selected-preview-eye","720","--seconds","25"]]:
            out=run(*bad)
            self.assertEqual(out.returncode,2,bad)
            self.assertIn(b"GPU_NATIVE_ARGS",out.stderr)

if __name__=="__main__":
    if len(sys.argv)>=3 and sys.argv[1]=="--candidate":
        CANDIDATE=str(Path(sys.argv[2]).resolve(strict=True))
        del sys.argv[1:3]
    unittest.main()
