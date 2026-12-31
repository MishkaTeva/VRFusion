"""A5 central-quality native route: no hardware needed for CLI & source gates."""
from pathlib import Path
import re
import subprocess
import sys
import unittest
ROOT=Path(__file__).resolve().parents[1]
CANDIDATE=None

def compact(p):return re.sub(r"\s+","",(ROOT/p).read_text(encoding="utf-8"))

class CenterQp(unittest.TestCase):
    def test_explicit_caller_and_no_fallback(self):
        c=compact("tools/native_nvenc/consumer.cpp")
        p=compact("Start_VR_Session.ps1")
        ui=compact("vrfusion_ui/src/main.rs")
        self.assertIn("if(a.centerQp)req(centerGeometry.Open(producer,gen)",c)
        self.assertIn("cfg.rcParams.qpMapMode=NV_ENC_QP_MAP_DELTA",c)
        self.assertIn("BuildHeld(centerGeometry,producer,gen,static_cast<uint32_t>(&sl-slots.data())",c)
        self.assertIn("p.qpDeltaMap=sl.centerMap.data();p.qpDeltaMapSize=",c)
        self.assertIn("req(Load64(&st->epoch)==sl.epoch,\"centerQPepochchanged\")",c)
        self.assertIn("if($ExperimentalCenterQp-and(!$useNative",p)
        self.assertIn("if($ExperimentalCenterQp){throw'ExperimentalcenterQPnativestreamendedunexpectedly.Nofallbackallowed.'}",p)
        self.assertIn("center_qp:center_qp_start",ui)

    def test_native_cli_refusal(self):
        if not CANDIDATE:self.skipTest("requires candidate")
        def run(*a):return subprocess.run([CANDIDATE,*a],cwd=ROOT,stdin=subprocess.DEVNULL,capture_output=True,timeout=4)
        cap=run("--native-center-qp-capabilities")
        self.assertEqual((cap.returncode,cap.stdout.strip()),(0,b"GPU_NATIVE_CENTER_QP_CAPS:V1=1"))
        base=["--host","127.0.0.1","--codec","h264","--hdr","off","--bitrate","30","--fps","60","--stop-file",str(ROOT/"LICENSE")]
        opt=["--experimental-center-qp","1"]
        good=run(*base,*opt)
        self.assertEqual((good.returncode,good.stdout,good.stderr),(0,b"",b""))
        for bad in [base+["--fps","61"]+opt,base+["--bitrate","0"]+opt,
                    base+["--codec","hevc"]+opt,base+opt+opt,base+opt+["--experimental-sdr-contrast-percent","20"],
                    base+opt+["--h2-selected-preview-eye","720","--seconds","25"],base+["--experimental-center-qp","0"]]:
            r=run(*bad)
            self.assertEqual(r.returncode,2,bad)

if __name__=="__main__":
    if len(sys.argv)>=3 and sys.argv[1]=="--candidate":
        CANDIDATE=str(Path(sys.argv[2]).resolve(strict=True))
        del sys.argv[1:3]
    unittest.main()
