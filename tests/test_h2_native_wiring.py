"""Guard the optional native preview boundary; CPU/TLS tests cover behavior."""
import pathlib
import re
import subprocess
import sys
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
CANDIDATE = None


def compact(path):
    return re.sub(r"\s+", "", (ROOT / path).read_text(encoding="utf-8"))


class NativeH2Wiring(unittest.TestCase):
    def test_explicit_preview_and_source_fence(self):
        native = compact("tools/native_nvenc/consumer.cpp")
        self.assertIn('#ifdefVRFUSION_H2_SELECTED_ADBif(k==L"--h2-selected-preview-eye")', native)
        self.assertIn('if(a.h2PreviewEye&&(a.host!=L"127.0.0.1"||a.hdr!=L"off"||a.bitrate==0', native)
        self.assertIn('pair&&*pair=="H2_PAIR"', native)
        self.assertIn('open&&*open=="H2_OPEN"', native)
        self.assertIn('a.selectedH2->BindSourceFence', native)
        self.assertIn('Load64(&st->epoch)==s.epoch', native)
        self.assertIn('if(selectedSender)req(selectedSender->AllowEncode()', native)
        self.assertLess(native.index('selectedSender->AllowEncode()'), native.index('inti=latest();'))

    def test_configured_before_encoder_and_no_legacy_fallback(self):
        native = compact("tools/native_nvenc/consumer.cpp")
        run = native[native.index('voidrunCore()'):native.index('voidrun(){')]
        self.assertLess(run.index('configureSelectedH2()'), run.index('configureScale()'))
        self.assertLess(run.index('configureScale()'), run.index('initEncoder()'))
        self.assertIn('if(!selectedSender)tcp.connectTo(a);', run)
        self.assertIn('returnselectedSender->SendAu(reinterpret_cast<constuint8_t*>(p),n)', native)
        self.assertIn('if(selectedSender){selectedSender->Stop();selectedSender.reset();}', native)
        self.assertIn('selectedSender->Start()', native)

    def test_parent_explicit_mode_and_pipe_cancellation(self):
        native = compact("tools/native_nvenc/consumer.cpp")
        parent = compact("vrfusion_ui/src/h2_preview.rs")
        ui = compact("vrfusion_ui/src/main.rs")
        self.assertIn("ownedStop=ownedStop||a.h2PreviewEye!=0", native)
        self.assertIn("a.h2PreviewEye&&!vrfusion_native::h2::PreviewPipe{}.Live()", native)
        self.assertIn('Phase::Authenticated', parent)
        self.assertIn('line==b"GPU_H2_VISIBLE"&&*self==Self::Authenticated', parent)
        self.assertIn('selectedSender->State()==vrfusion_native::h2::Phase::Visible', native)
        self.assertIn('b"H2_PAIR\\n"', parent)
        self.assertIn('b"H2_OPEN\\n"', parent)
        self.assertIn("self.h2_preview.reconcile(h2_route.as_ref())", ui)
        self.assertIn("!self.h2_preview.busy()&&!target_locked", ui)
        self.assertIn("drop(self.0.stdin.take())", parent)

    def test_candidate_cli_closed_pipe_never_starts_native_resources(self):
        if CANDIDATE is None:
            self.skipTest("requires explicit compiled Windows candidate")
        args = ["--host", "127.0.0.1", "--port", "6004", "--codec", "h264",
                "--hdr", "off", "--bitrate", "30", "--fps", "60", "--seconds", "25"]
        def run(*a):
            return subprocess.run([CANDIDATE, *a], stdin=subprocess.DEVNULL,
                                  capture_output=True, timeout=3)
        cap = run("--native-h2-preview-capabilities")
        self.assertEqual(cap.returncode, 0)
        self.assertEqual(cap.stdout.strip(), b"GPU_NATIVE_H2_PREVIEW_CAPS:V1=1")
        ordinary = run(*args)
        self.assertEqual(ordinary.returncode, 2)
        self.assertIn(b"GPU_NATIVE_ARGS", ordinary.stderr)
        preview = run("--h2-selected-preview-eye", "720", *args)
        self.assertEqual((preview.returncode, preview.stdout, preview.stderr), (0, b"", b""))
        bad = run("--h2-selected-preview-eye", "720", *args, "--hdr", "hdr10")
        self.assertEqual(bad.returncode, 2)

    def test_direct_service_and_owner(self):
        adb = compact("tools/h2_tls/src/selected_adb.rs")
        self.assertIn('shell,v2,raw:contentcall--uricontent://com.vrfusion.tracker.h2pairing--methodopen_h2_v1--arg{arg}', adb)
        self.assertIn('attempt.request(&stream,&format!("tcp:{phone_port}"))', adb)
        self.assertIn('if!(self.attest)(&socket)', adb)
        self.assertIn('Client::open(', adb)
        self.assertIn('daemon.liveness_epoch()', adb)


if __name__ == "__main__":
    if len(sys.argv) >= 3 and sys.argv[1] == "--candidate":
        CANDIDATE = str(pathlib.Path(sys.argv[2]).resolve(strict=True))
        del sys.argv[1:3]
    unittest.main()
