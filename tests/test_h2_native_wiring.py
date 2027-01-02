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
        self.assertIn('constbooldelivered=selectedSender->SendAu(reinterpret_cast<constuint8_t*>(p),n,sourceAge)', native)
        self.assertIn('if(ageRejected)ageDrops.Note(static_cast<uint64_t>(auEpoch),true);', native)
        selected = compact("tools/native_nvenc/h2_selected_transport.h")
        first = selected[selected.index("WriteFirst("):selected.index("boolFlush()")]
        self.assertIn('if(!Current()||source.Current()!=FrameAge::Fresh)return-1;', first)
        self.assertLess(first.index('source.Current()'), first.index('h2_selected_write('))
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
        # Typed readiness replaced the old inline conjunction. Inspect the
        # actual initializer, not an unrelated H2/status display in main.rs.
        # The Rust exact_old_start_truth_table_and_every_blocker test exercises
        # all 512 combinations of this same nine-input policy.
        gates = re.search(
            r"letreadiness=start_readiness::Readiness::evaluate\(start_readiness::Gates\{([^{}]*)\}\);",
            ui,
        )
        self.assertIsNotNone(gates, "Start must evaluate the typed readiness policy")
        fields = [part.split(":", 1) for part in gates.group(1).rstrip(",").split(",")]
        mapping = {field[0]: field[-1] for field in fields}
        self.assertEqual(len(fields), 9)
        self.assertEqual(mapping, {
            "exclusive_retirement_blocked": "self.exclusive_handoff.blocks_start()",
            "preview": "self.preview",
            "update_in_progress": "update_in_progress",
            "operation_pending": "any_pending",
            "h2_busy": "self.h2_preview.busy()",
            "selection_locked": "target_locked",
            "destination_available": "destination.is_some()",
            "video_mode_available": "selected_mode_available",
            "bitrate_valid": "selected_bitrate_valid",
        })
        policy = compact("vrfusion_ui/src/start_readiness.rs")
        flags = re.search(r"letflags=\[(.*?)\];", policy)
        self.assertIsNotNone(flags, "Typed readiness must evaluate blocker flags")
        pairs = re.findall(r"\((!?g\.[a-z0-9_]+),(Blocker::[A-Za-z0-9_]+)\)", flags.group(1))
        self.assertEqual(len(pairs), 9)
        self.assertEqual(dict(pairs), {
            "g.preview": "Blocker::Preview",
            "g.update_in_progress": "Blocker::Update",
            "g.operation_pending": "Blocker::Operation",
            "g.exclusive_retirement_blocked": "Blocker::ExclusiveRetirement",
            "g.h2_busy": "Blocker::H2",
            "g.selection_locked": "Blocker::Selection",
            "!g.destination_available": "Blocker::Destination",
            "!g.video_mode_available": "Blocker::VideoMode",
            "!g.bitrate_valid": "Blocker::Bitrate",
        })
        self.assertIn("fncan_start(self)->bool{self.0==0}", policy)
        self.assertIn("letresponse=ui.add_enabled(self.can_start(),button);", policy)
        # All existing Start modes consume the readiness decision. Do not let
        # experimental or direct-LAN modes bypass H2/selection ownership.
        controls = ui[gates.end():ui.index("ifordinary_start||contrast_start", gates.end())]
        self.assertIn("letcan_start=readiness.can_start();", controls)
        self.assertIn("letordinary_start=readiness.start_button(ui,en,start_btn).clicked();", controls)
        for start_guard in (
            "letcontrast_start=self.tab==Tab::Optics&&sdr_contrast_ui::draw(ui,en,can_start&&!ordinary_start",
            "letcenter_qp_start=self.tab==Tab::Optics&&crate::sdr_contrast_ui::draw_center_qp(ui,en,can_start&&!ordinary_start",
            "lethdr_pip_start=self.tab==Tab::Optics&&crate::sdr_contrast_ui::draw_hdr_pip(ui,en,can_start&&!ordinary_start",
            "letexclusive_start=self.tab==Tab::Optics&&ui.add_enabled(can_start&&!ordinary_start",
            "letstart=ui.add_enabled(can_start&&!ordinary_start",
            "letreading=ui.add_enabled(can_start&&!ordinary_start",
            "letcan_companion=can_start&&!closing",
            "letcompanion_start=ui.add_enabled(can_companion&&ready.is_some()",
            "letdirect_start=st.lan_selection&&ui.add_enabled(can_start&&!ordinary_start",
        ):
            self.assertIn(start_guard, controls)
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
