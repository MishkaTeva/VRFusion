"""Contract tests for the shared native CPU preflight; no compiler/devices launched."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools" / "diagnostics"))
import native_preflight as preflight


class NativePreflight(unittest.TestCase):
    def test_exact_groups_and_gpu_link_only(self):
        self.assertEqual(len(preflight.DETERMINISTIC), 41)
        self.assertEqual(len(preflight.NATIVE), 13)
        self.assertEqual(len(preflight.GROUPS["all"]), 54)
        manual = next(f for f in preflight.DETERMINISTIC if f.source == "tools/diagnostics/test_manual_input.cpp")
        self.assertEqual((manual.flags, manual.includes, manual.libraries, manual.run), (preflight.OPT, (), (), True))
        self.assertEqual({f.source for f in preflight.QUICK}, {
            "tests/test_kvri_parser_properties.cpp",
            "tools/native_nvenc/test_stereo_downscale_session.cpp",
        })
        self.assertEqual({f.source for f in preflight.NATIVE if not f.run}, {
            "tools/native_nvenc/test_focus_zoom_gpu.cpp",
            "tools/native_nvenc/test_h264_qp_nvenc.cpp",
        })
        for fixture in preflight.GROUPS["all"]:
            self.assertTrue((ROOT / fixture.source).is_file())
            self.assertIn("test_", Path(fixture.source).name)
        cfg = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        self.assertIn("native_preflight.py --group native", cfg)
        self.assertIn("native_preflight.py --group deterministic", cfg)
        self.assertIn("test_native_preflight.py", cfg)

    def test_compile_flags_and_exact_output_paths(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            fixture = preflight.QUICK[1]
            cmd, launch = preflight.commands(fixture, "cl.exe", ROOT, out)
            self.assertEqual(cmd[:6], ["cl.exe", "/nologo", "/W4", "/WX", "/EHsc", "/std:c++17"])
            self.assertIn("/DNDEBUG", cmd)
            self.assertIn("/I" + str(ROOT / "tools/native_nvenc/third_party"), cmd)
            self.assertEqual(cmd[-4:], ["/link", "d3d11.lib", "dxgi.lib", "ws2_32.lib"])
            self.assertEqual(launch, [str(out / "test_stereo_downscale_session.exe")])
            self.assertIn("/Fe" + launch[0], cmd)
            self.assertIn(str(ROOT / fixture.source), cmd)
            link_only = next(f for f in preflight.NATIVE if not f.run)
            self.assertIsNone(preflight.commands(link_only, "cl.exe", ROOT, out)[1])

    def test_runner_sequential_and_environment_clean(self):
        captured = []
        def recording(args, **kw):
            captured.append((args, kw))
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, {"CL": "/w", "_LINK_": "bad"}):
            out = Path(temp)
            one = preflight.QUICK[0]
            link_only = next(f for f in preflight.NATIVE if not f.run)
            result = preflight.preflight((one, link_only), "compiler.exe", out, ROOT, recording)
            self.assertEqual(result, (1, 1))
            self.assertEqual(len(captured), 3)
            self.assertEqual(captured[0][0][0], "compiler.exe")
            self.assertEqual(captured[1][0], [str(out / (Path(one.source).stem + ".exe"))])
            self.assertEqual(captured[2][0][0], "compiler.exe")
            self.assertEqual([x[1]["cwd"] for x in captured], [out, ROOT, out])
            for _, kw in captured:
                self.assertEqual(kw["check"], True)
                self.assertNotIn("CL", kw["env"])
                self.assertNotIn("_LINK_", kw["env"])
                self.assertNotIn("shell", kw)
            self.assertEqual([x[1]["timeout"] for x in captured], [180, 120, 180])

    def test_failure_does_not_run_stale_executable_and_duplicates_fail(self):
        calls = []
        def failed(args, **kw):
            calls.append(args)
            raise subprocess.CalledProcessError(1, args)
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            with self.assertRaises(subprocess.CalledProcessError):
                preflight.preflight(preflight.QUICK, "cl.exe", out, ROOT, failed)
            self.assertEqual(len(calls), 1)
            with self.assertRaises(ValueError):
                preflight.preflight((preflight.QUICK[0], preflight.QUICK[0]), "cl.exe", out, ROOT, failed)
            self.assertEqual(len(calls), 1)


if __name__ == "__main__":
    unittest.main()
