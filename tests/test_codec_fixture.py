#!/usr/bin/env python3
"""Generated sample/oracle and bounded-process tests; optional actual CPU codecs."""
import importlib.util
import json
import io
from unittest import mock
from pathlib import Path
import shutil
import sys
import unittest

PATH = Path(__file__).resolve().parents[1] / "tools" / "diagnostics" / "codec_fixture.py"
SPEC = importlib.util.spec_from_file_location("codec_fixture", PATH)
fixture = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fixture)


class FixtureTest(unittest.TestCase):
    def setUp(self):
        self.raw = fixture.fixture()

    def test_sizes_and_independent_known_samples(self):
        self.assertEqual(len(self.raw), 128 * 64 * 3 // 2 * 5)
        self.assertEqual(self.raw[:128], bytes([16]) * 32 + bytes([45]) * 32
                         + bytes([80]) * 32 + bytes([120]) * 32)
        self.assertEqual(self.raw[8192:8192 + 64], bytes([16]) * 16 + bytes([180]) * 16
                         + bytes([90]) * 16 + bytes([240]) * 16)
        self.assertEqual(self.raw[10240:10240 + 64], bytes([230]) * 16 + bytes([32]) * 16
                         + bytes([170]) * 16 + bytes([105]) * 16)
        self.assertEqual(self.raw[fixture.FRAME_BYTES], 45)
        result = fixture.validate_decoded(self.raw)
        self.assertEqual(result["checked_samples"], 5 * 8 * (16 * 16 + 2 * 8 * 8))
        self.assertEqual(result["max_abs_error_code"], 0)

    def test_truncation_extra_or_reordered_frames(self):
        n = fixture.FRAME_BYTES
        for bad in (self.raw[:-1], self.raw + b"x",
                    self.raw[n:2*n] + self.raw[:n] + self.raw[2*n:],
                    self.raw[:n] + self.raw[:n] + self.raw[2*n:]):
            with self.subTest(length=len(bad)), self.assertRaises(fixture.FixtureError):
                fixture.validate_decoded(bad)

    def test_wrong_chroma_and_sample_tolerance(self):
        bad = bytearray(self.raw)
        bad[8192:12288] = self.raw[10240:12288] + self.raw[8192:10240]
        with self.assertRaisesRegex(fixture.FixtureError, "decoded_samples"):
            fixture.validate_decoded(bad)
        center = 8 * 128 + 8
        good = bytearray(self.raw)
        good[center] += fixture.TOLERANCE
        self.assertEqual(fixture.validate_decoded(good)["max_abs_error_code"], fixture.TOLERANCE)
        good[center] += 1
        with self.assertRaisesRegex(fixture.FixtureError, "decoded_samples"):
            fixture.validate_decoded(good)

    def test_metadata_exact_and_failure(self):
        base = dict(codec_name="h264", codec_type="video", profile="Main", width=128, height=64,
                    pix_fmt="yuv420p", color_range="tv", color_space="bt709",
                    color_transfer="bt709", color_primaries="bt709")
        encode = lambda streams: json.dumps({"streams": streams}).encode()
        self.assertEqual(fixture.validate_probe(encode([base]), "h264"), base)
        for key, value in (("width", True), ("height", 65), ("profile", "High"), ("pix_fmt", "yuv420p10le"),
                           ("color_range", "pc"), ("color_space", "bt2020nc"),
                           ("color_transfer", "smpte2084"), ("color_primaries", "bt2020")):
            with self.subTest(key=key), self.assertRaisesRegex(fixture.FixtureError, "stream_metadata"):
                fixture.validate_probe(encode([{**base, key: value}]), "h264")
        for raw in (b"\xff", b"{", encode([]), encode([base, base]), encode([{}]), b'{"streams":[],"streams":[]}'):
            with self.assertRaisesRegex(fixture.FixtureError, "stream_metadata"):
                fixture.validate_probe(raw, "h264")

    def test_bounded_process_success_cap_timeout(self):
        echo = [sys.executable, "-c", "import sys;sys.stdout.buffer.write(sys.stdin.buffer.read())"]
        self.assertEqual(fixture.run_bounded(echo, b"abcd", 4), b"abcd")
        with self.assertRaisesRegex(fixture.FixtureError, "output_cap"):
            fixture.run_bounded(echo, b"abcde", 4)
        with self.assertRaisesRegex(fixture.FixtureError, "tool_timeout"):
            fixture.run_bounded([sys.executable, "-c", "import time;time.sleep(3)"], b"", 4, timeout=.1)
        with self.assertRaisesRegex(fixture.FixtureError, "tool_failed"):
            fixture.run_bounded([sys.executable, "-c", "raise SystemExit(4)"], b"", 4)

    def test_thread_start_failure_sanitized_and_reaped(self):
        real_popen = fixture.subprocess.Popen
        real_start = fixture.threading.Thread.start
        children = []
        starts = []

        def spawn(*args, **kwargs):
            proc = real_popen(*args, **kwargs)
            children.append(proc)
            return proc

        def start(worker):
            starts.append(worker)
            if len(starts) == 2:
                raise RuntimeError("private detail should never escape")
            real_start(worker)

        with mock.patch.object(fixture.subprocess, "Popen", side_effect=spawn), \
                mock.patch.object(fixture.threading.Thread, "start", start):
            with self.assertRaisesRegex(fixture.FixtureError, "^tool_failed$"):
                fixture.run_bounded([sys.executable, "-c", "import time;time.sleep(3)"], b"", 4)
        self.assertEqual(len(children), 1)
        self.assertIsNotNone(children[0].poll())
        self.assertFalse(starts[0].is_alive())
        self.assertTrue(children[0].stdin.closed and children[0].stdout.closed)

    def test_cleanup_uncertainty_fixed_primary_and_no_private_detail(self):
        for primary, wait_error in (("tool_timeout", fixture.subprocess.TimeoutExpired(["private_path"], 1)),
                                    ("tool_failed", OSError("private_path"))):
            process = mock.Mock()
            process.stdin, process.stdout = io.BytesIO(), io.BytesIO()
            process.poll.return_value = None
            process.wait.side_effect = wait_error
            process.kill.side_effect = OSError("private cleanup detail")
            with mock.patch.object(fixture.subprocess, "Popen", return_value=process):
                with self.assertRaisesRegex(fixture.FixtureError, "^tool_cleanup_unconfirmed$") as caught:
                    fixture.run_bounded(["private_path"], b"", 4)
            self.assertEqual(caught.exception.report("FAIL"), {
                "status": "FAIL", "reason": "tool_cleanup_unconfirmed", "primary_reason": primary})
            self.assertTrue(process.stdin.closed and process.stdout.closed)
            process.kill.assert_called_once()

    def test_missing_encoder_is_not_success(self):
        with self.assertRaisesRegex(fixture.FixtureError, "encoder_unavailable"):
            fixture.round_trip("unused", "unused", "hevc", {b"libx264"})

    @unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "local CPU tools unavailable")
    def test_actual_local_cpu_roundtrip(self):
        encoders = fixture.available_encoders("ffmpeg")
        for codec, (encoder, _, _) in fixture.CODECS.items():
            with self.subTest(codec=codec):
                if encoder.encode("ascii") not in encoders:
                    self.skipTest("local explicit CPU encoder unavailable")
                evidence = fixture.round_trip("ffmpeg", "ffprobe", codec, encoders)
                self.assertEqual(evidence["status"], "PASS")
                self.assertEqual(evidence["frames"], 5)
                self.assertEqual(evidence["profile"], "Main")
                self.assertLessEqual(evidence["max_abs_error_code"], fixture.TOLERANCE)


if __name__ == "__main__":
    unittest.main()
