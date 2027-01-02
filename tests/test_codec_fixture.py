#!/usr/bin/env python3
"""Generated sample/oracle and bounded-process tests; optional actual CPU codecs."""
import importlib.util
import json
import io
import tempfile
from unittest import mock
from pathlib import Path
import shutil
import sys
import unittest

PATH = Path(__file__).resolve().parents[1] / "tools" / "diagnostics" / "codec_fixture.py"
SPEC = importlib.util.spec_from_file_location("codec_fixture", PATH)
fixture = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fixture)
sys.path.insert(0, str(PATH.parent))
try:
    import annexb_fixture as annexb
finally:
    sys.path.pop(0)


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

    def test_main10_fixture_preserves_full_range_and_low_bits(self):
        raw = fixture.fixture(10)
        self.assertEqual(len(raw), fixture.FRAME_BYTES * fixture.FRAMES * 2)
        def value_at(sample):
            return int.from_bytes(raw[sample * 2:sample * 2 + 2], "little")
        self.assertEqual(value_at(0), 64)
        self.assertEqual(value_at(32), 182)  # 45*4 + nonzero 2 LSBs
        self.assertEqual(value_at(128 * 32 + 96), 940)
        self.assertEqual(value_at(8192), 64)
        self.assertEqual(value_at(8192 + 48), 960)
        evidence = fixture.validate_decoded(raw, 10)
        self.assertEqual(evidence, {"frames": 5, "checked_samples": fixture.FRAME_BYTES * 5,
                                    "max_abs_error_code": 0, "tolerance_code": 0})
        # Loss of only one low bit at a patch edge must fail, as must an
        # 8-bit round trip masquerading as 10-bit via zero-fill.
        damaged = bytearray(raw)
        damaged[64] ^= 1
        flattened = bytearray(raw)
        for i in range(0, len(flattened), 2):
            flattened[i] &= 0xfc
        frame_bytes = fixture.FRAME_BYTES * 2
        for bad in (damaged, flattened, raw[:-1], raw + b"\x00\x00",
                    raw[frame_bytes:2*frame_bytes] + raw[:frame_bytes] + raw[2*frame_bytes:],
                    b"".join(raw[i:i+2][::-1] for i in range(0,len(raw),2))):
            with self.assertRaises(fixture.FixtureError):
                fixture.validate_decoded(bad, 10)

    def test_main10_metadata_exact_and_legacy_codec_registry(self):
        self.assertEqual(tuple(fixture.CODECS), ("h264", "hevc"))
        base = dict(codec_name="hevc", codec_type="video", profile="Main 10", width=128, height=64,
                    pix_fmt="yuv420p10le", color_range="tv", color_space="bt709",
                    color_transfer="bt709", color_primaries="bt709")
        encode = lambda stream: json.dumps({"streams": [stream]}).encode()
        self.assertEqual(fixture.validate_probe(encode(base), "hevc10"), base)
        for field, value in (("pix_fmt", "yuv420p"), ("profile", "Main"),
                             ("color_range", "pc"), ("color_transfer", "smpte2084"),
                             ("color_primaries", "bt2020"), ("codec_name", "h264")):
            with self.assertRaisesRegex(fixture.FixtureError, "stream_metadata"):
                fixture.validate_probe(encode({**base, field: value}), "hevc10")
        with self.assertRaisesRegex(fixture.FixtureError, "stream_metadata"):
            fixture.validate_probe(encode(base), "hevc")

    def test_main10_encoder_capability_is_exact_and_optional(self):
        for help_text, expected in ((b"    Supported pixel formats: yuv420p yuv420p10le\r\n", True),
                                    (b"    Supported pixel formats: yuv420p yuv420p12le\n", False),
                                    (b"    Supported pixel formats: yuv420p10le_extra\n", False),
                                    (b"no formats\n", False),
                                    (b"Supported pixel formats: yuv420p10le\nSupported pixel formats: yuv420p\n", False)):
            with mock.patch.object(fixture, "run_bounded", return_value=help_text) as run:
                self.assertEqual(fixture.main10_encoder_available("local-ffmpeg"), expected)
                run.assert_called_once_with(("local-ffmpeg", "-hide_banner", "-h", "encoder=libx265"),
                                            b"", fixture.INFO_CAP)
        with mock.patch.object(fixture, "main10_encoder_available", return_value=False), \
                mock.patch.object(fixture, "run_bounded") as run:
            with self.assertRaisesRegex(fixture.FixtureError, "encoder_unavailable"):
                fixture.round_trip("unused", "unused", "hevc10", {b"libx265"})
            run.assert_not_called()

    @unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "local CPU tools unavailable")
    def test_actual_local_cpu_main10_lossless(self):
        encoders = fixture.available_encoders("ffmpeg")
        if b"libx265" not in encoders or not fixture.main10_encoder_available("ffmpeg"):
            self.skipTest("local explicit Main10 encoder unavailable")
        evidence = fixture.round_trip("ffmpeg", "ffprobe", "hevc10", encoders)
        self.assertEqual(evidence["profile"], "Main 10")
        self.assertEqual(evidence["pix_fmt"], "yuv420p10le")
        self.assertEqual(evidence["bit_depth"], 10)
        self.assertEqual(evidence["sample_check"], "all_lossless")
        self.assertEqual(evidence["max_abs_error_code"], 0)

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


class AnnexBFixtureTest(unittest.TestCase):
    @staticmethod
    def nal(codec, kind, start=b"\0\0\0\1", payload=b"\x80"):
        header = bytes((0x60 | kind,)) if codec == "h264" else bytes((kind << 1, 1))
        return start + header + payload

    @classmethod
    def access_units(cls, codec):
        aud, headers, idr, p = (9, (7, 8), 5, 1) if codec == "h264" else (35, (32, 33, 34), 20, 1)
        return [[cls.nal(codec, k, b"\0\0\1" if k == p else b"\0\0\0\1")
                 for k in ((aud, *headers, idr) if i % 15 == 0 else (aud, p))] for i in range(60)]

    @staticmethod
    def flatten(units):
        return b"".join(b"".join(unit) for unit in units)

    def check_stream(self, codec, units):
        return annexb.validate_annexb(self.flatten(units), codec, "128x64", 60, 1)

    def test_literal_idr_aud_boundaries_and_slice_contract(self):
        for codec in annexb.CODECS:
            units = self.access_units(codec)
            result = self.check_stream(codec, units)
            self.assertEqual(result["aud_access_units"], 60)
            self.assertEqual(result["literal_idr_frames_zero_based"], [0, 15, 30, 45])
            self.assertEqual(result["au_bytes"], [sum(map(len, unit)) for unit in units])
            self.assertEqual(sum(result["au_bytes"]), len(self.flatten(units)))
            for name, mutation in (
                    ("missing_aud", lambda u: u[0].pop(0)),
                    ("multiple_aud", lambda u: u[1].insert(0, u[1][0])),
                    ("missing_vcl", lambda u: u[1].pop()),
                    ("multiple_vcl", lambda u: u[1].append(u[1][-1])),
                    ("missing_header", lambda u: u[15].pop(1)),
                    ("late_header", lambda u: u[15].append(u[15].pop(1))),
                    ("non_slice_start", lambda u: u[1].__setitem__(-1, self.nal(codec, 1, payload=b"\x40"))),
                    ("missing_idr", lambda u: u[15].__setitem__(-1, u[1][-1])),
                    ("unexpected_idr", lambda u: u[1].__setitem__(-1, u[0][-1])),
                    ("short_stream", lambda u: u.pop()),
                    ("extra_au", lambda u: u.append(u[-1][:])),
                    ("empty_nal", lambda u: u[-1].append(b"\0\0\1")),
                    ("invalid_header", lambda u: u[1].__setitem__(-1, b"\0\0\1\xff\xff\x80")),
                    ("too_many_nals", lambda u: u[1].extend([self.nal(codec, 6 if codec == "h264" else 39)] * 16))):
                with self.subTest(codec=codec, mutation=name):
                    bad = self.access_units(codec)
                    mutation(bad)
                    with self.assertRaises(annexb.FixtureError):
                        self.check_stream(codec, bad)

    def test_cra_with_repeated_headers_rejected_even_at_keyframe(self):
        units = self.access_units("hevc")
        # Literal IDR at frame zero; CRA + VPS/SPS/PPS at the next GOP.
        units[15][-1] = self.nal("hevc", 21)
        with self.assertRaisesRegex(annexb.FixtureError, "nal_type"):
            self.check_stream("hevc", units)
        # Both genuine HEVC IDR types are accepted structurally.
        units[15][-1] = self.nal("hevc", 19)
        self.assertEqual(self.check_stream("hevc", units)["literal_idr_frames_zero_based"], [0, 15, 30, 45])

    def test_argument_and_encoded_bounds(self):
        for rate, gop in ((60, 15), (90, 23), (120, 30)):
            self.assertEqual(annexb.parameters("h264", "128x64", rate, 1), (rate, gop))
        for opts in (("unknown", "128x64", 60, 1), ("h264", "1280x720", 60, 1),
                     ("h264", "128x64", 60.0, 1), ("hevc", "128x64", 60, True),
                     ("hevc", "128x64", 120, 7), ([], "128x64", 60, 1)):
            with self.subTest(opts=opts), self.assertRaisesRegex(annexb.FixtureError, "fixture_arguments"):
                annexb.parameters(*opts)
        for raw in (b"", b"x", b"x" * (annexb.ENCODED_CAP + 1),
                    b"x" + self.flatten(self.access_units("h264"))):
            with self.subTest(length=len(raw)), self.assertRaises(annexb.FixtureError):
                annexb.validate_annexb(raw, "h264", "128x64", 60, 1)

    @staticmethod
    def decoded_report():
        stream = dict(codec_name="hevc", codec_type="video", profile="Main", width=128, height=64,
                      pix_fmt="yuv420p", color_range="tv", color_space="bt709",
                      color_transfer="bt709", color_primaries="bt709")
        return {"streams": [stream], "frames": [dict(media_type="video", stream_index=0,
                 key_frame=int(i % 15 == 0), pict_type="I" if i % 15 == 0 else "P",
                 width=128, height=64, pix_fmt="yuv420p") for i in range(60)]}

    def test_decoded_frames_types_and_exact_metadata(self):
        def verify(report):
            return annexb.validate_frames(json.dumps(report).encode(), "hevc", "128x64", 60, 1)
        result = verify(self.decoded_report())
        self.assertEqual(result["software_decoded_frames"], 60)
        self.assertEqual(result["b_frames"], 0)
        for name, mutation in (
                ("b_frame", lambda r: r["frames"][2].update(pict_type="B")),
                ("early_keyframe", lambda r: r["frames"][2].update(pict_type="I", key_frame=1)),
                ("missing_keyframe", lambda r: r["frames"][15].update(pict_type="P", key_frame=0)),
                ("bool_keyframe", lambda r: r["frames"][15].update(key_frame=True)),
                ("wrong_size", lambda r: r["frames"][2].update(width=320)),
                ("wrong_stream", lambda r: r["frames"][2].update(stream_index=1)),
                ("wrong_color", lambda r: r["streams"][0].update(color_transfer="smpte2084")),
                ("short", lambda r: r["frames"].pop()),
                ("extra", lambda r: r["frames"].append(r["frames"][-1])),
                ("duplicate_stream", lambda r: r["streams"].append(r["streams"][0]))):
            with self.subTest(mutation=name):
                bad = self.decoded_report()
                mutation(bad)
                with self.assertRaisesRegex(annexb.FixtureError, "decoded_frame_metadata"):
                    verify(bad)
        for raw in (b"\xff", b"{", b'{"frames":[],"frames":[],"streams":[]}', b"x" * (annexb.INFO_CAP + 1)):
            with self.subTest(length=len(raw)), self.assertRaisesRegex(annexb.FixtureError, "decoded_frame_metadata"):
                annexb.validate_frames(raw, "hevc", "128x64", 60, 1)

    def test_output_exclusive_and_failed_publication_cleanup(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "fixture.hevc"
            target.write_bytes(b"old")
            with self.assertRaisesRegex(annexb.FixtureError, "output_exists"):
                annexb.write_exclusive(target, b"new")
            self.assertEqual(target.read_bytes(), b"old")
            self.assertEqual(list(Path(directory).iterdir()), [target])
            target.unlink()
            with mock.patch.object(annexb.os, "link", side_effect=OSError("private detail")):
                with self.assertRaisesRegex(annexb.FixtureError, "^output_failed$"):
                    annexb.write_exclusive(target, b"data")
            self.assertEqual(list(Path(directory).iterdir()), [])
            annexb.write_exclusive(target, b"data")
            self.assertEqual(target.read_bytes(), b"data")
            self.assertEqual(list(Path(directory).iterdir()), [target])

    def test_write_and_cleanup_failures_before_and_after_link(self):
        real_unlink = Path.unlink
        real_ntf = annexb.tempfile.NamedTemporaryFile

        def fail_temp_unlink(path_obj, *args, **kwargs):
            if path_obj.suffix == ".tmp":
                raise OSError("private cleanup detail")
            return real_unlink(path_obj, *args, **kwargs)

        def make_ntf(write_impl):
            def factory(*args, **kwargs):
                stream = real_ntf(*args, **kwargs)
                orig_write = stream.write
                stream.write = lambda buf: write_impl(orig_write, buf)
                return stream
            return factory

        # Short write before os.link: never links, removes temp, reports output_failed.
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "short.hevc"
            with mock.patch.object(annexb.tempfile, "NamedTemporaryFile",
                                   side_effect=make_ntf(lambda _w, buf: len(buf) - 1)), \
                    mock.patch.object(annexb.os, "link") as link_mock:
                with self.assertRaisesRegex(annexb.FixtureError, "^output_failed$") as caught:
                    annexb.write_exclusive(target, b"data")
            self.assertEqual(caught.exception.report("FAIL"), {"status": "FAIL", "reason": "output_failed"})
            link_mock.assert_not_called()
            self.assertEqual(list(Path(directory).iterdir()), [])

        # Write OSError before os.link: never links, sanitizes detail, cleans temp.
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "write_err.hevc"

            def raise_write(_w, _buf):
                raise OSError("private write detail")

            with mock.patch.object(annexb.tempfile, "NamedTemporaryFile",
                                   side_effect=make_ntf(raise_write)), \
                    mock.patch.object(annexb.os, "link") as link_mock:
                with self.assertRaisesRegex(annexb.FixtureError, "^output_failed$") as caught:
                    annexb.write_exclusive(target, b"data")
            self.assertEqual(caught.exception.report("FAIL"), {"status": "FAIL", "reason": "output_failed"})
            link_mock.assert_not_called()
            self.assertEqual(list(Path(directory).iterdir()), [])

        # fsync OSError before os.link: never links, cleans temp, reports output_failed.
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "fsync_err.hevc"
            with mock.patch.object(annexb.os, "fsync", side_effect=OSError("private fsync detail")), \
                    mock.patch.object(annexb.os, "link") as link_mock:
                with self.assertRaisesRegex(annexb.FixtureError, "^output_failed$") as caught:
                    annexb.write_exclusive(target, b"data")
            self.assertEqual(caught.exception.report("FAIL"), {"status": "FAIL", "reason": "output_failed"})
            link_mock.assert_not_called()
            self.assertEqual(list(Path(directory).iterdir()), [])

        # Cleanup failure after write error: preserves primary_reason=output_failed, never links.
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "write_and_unlink.hevc"

            def raise_write(_w, _buf):
                raise OSError("private write detail")

            with mock.patch.object(annexb.tempfile, "NamedTemporaryFile",
                                   side_effect=make_ntf(raise_write)), \
                    mock.patch.object(annexb.os, "link") as link_mock, \
                    mock.patch.object(Path, "unlink", fail_temp_unlink):
                with self.assertRaisesRegex(annexb.FixtureError, "^output_cleanup_unconfirmed$") as caught:
                    annexb.write_exclusive(target, b"data")
            self.assertEqual(caught.exception.report("FAIL"), {
                "status": "FAIL", "reason": "output_cleanup_unconfirmed", "primary_reason": "output_failed"})
            link_mock.assert_not_called()
            self.assertFalse(target.exists())

        # Cleanup failure after FileExistsError: preserves output_exists and old destination.
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "exists_and_unlink.hevc"
            target.write_bytes(b"old")
            with mock.patch.object(Path, "unlink", fail_temp_unlink):
                with self.assertRaisesRegex(annexb.FixtureError, "^output_cleanup_unconfirmed$") as caught:
                    annexb.write_exclusive(target, b"new")
            self.assertEqual(caught.exception.report("FAIL"), {
                "status": "FAIL", "reason": "output_cleanup_unconfirmed", "primary_reason": "output_exists"})
            self.assertEqual(target.read_bytes(), b"old")

        # Cleanup failure after successful os.link: no primary_reason, published file intact.
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "linked_and_unlink.hevc"
            with mock.patch.object(Path, "unlink", fail_temp_unlink):
                with self.assertRaisesRegex(annexb.FixtureError, "^output_cleanup_unconfirmed$") as caught:
                    annexb.write_exclusive(target, b"data")
            self.assertEqual(caught.exception.report("FAIL"), {
                "status": "FAIL", "reason": "output_cleanup_unconfirmed"})
            self.assertEqual(target.read_bytes(), b"data")

    def test_temp_file_exists_error_is_output_failed_not_output_exists(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "temp_collision.hevc"
            with mock.patch.object(annexb.tempfile, "NamedTemporaryFile",
                                   side_effect=FileExistsError("private temp detail")), \
                    mock.patch.object(annexb.os, "link") as link_mock:
                with self.assertRaisesRegex(annexb.FixtureError, "^output_failed$") as caught:
                    annexb.write_exclusive(target, b"data")
            self.assertEqual(caught.exception.report("FAIL"), {"status": "FAIL", "reason": "output_failed"})
            link_mock.assert_not_called()
            self.assertEqual(list(Path(directory).iterdir()), [])

        # Contrast: destination conflict during os.link remains output_exists.
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "dest_exists.hevc"
            target.write_bytes(b"old")
            with self.assertRaisesRegex(annexb.FixtureError, "^output_exists$") as caught:
                annexb.write_exclusive(target, b"new")
            self.assertEqual(caught.exception.report("FAIL"), {"status": "FAIL", "reason": "output_exists"})
            self.assertEqual(target.read_bytes(), b"old")
            self.assertEqual(list(Path(directory).iterdir()), [target])

    def test_main_output_cleanup_unconfirmed_reports_output_written(self):
        real_unlink = Path.unlink

        def fail_temp_unlink(path_obj, *args, **kwargs):
            if path_obj.suffix == ".tmp":
                raise OSError("private cleanup detail")
            return real_unlink(path_obj, *args, **kwargs)

        # Both cases use real local hard-link staging with mocked CLI/generation (no codecs).
        for exists, expected_written, expected_primary in ((False, True, None), (True, False, "output_exists")):
            with self.subTest(exists=exists), tempfile.TemporaryDirectory() as directory:
                target = Path(directory) / "cli_cleanup.hevc"
                if exists:
                    target.write_bytes(b"old")
                argv = ["annexb_fixture.py", "--codec", "hevc", "--size", "128x64",
                        "--rate", "60", "--seconds", "1", "--output", str(target)]
                stdout = io.StringIO()
                with mock.patch.object(sys, "argv", argv), \
                        mock.patch.object(annexb, "tool_version", return_value="mock-1"), \
                        mock.patch.object(annexb, "available_encoders", return_value={b"libx265"}), \
                        mock.patch.object(annexb, "generate", return_value=(b"published", {"status": "PASS"})), \
                        mock.patch.object(Path, "unlink", fail_temp_unlink), \
                        mock.patch.object(sys, "stdout", stdout):
                    code = annexb.main()
                self.assertEqual(code, 1)
                payload = json.loads(stdout.getvalue())
                expected_result = {"status": "FAIL", "reason": "output_cleanup_unconfirmed",
                                   "output_written": expected_written}
                if expected_primary is not None:
                    expected_result["primary_reason"] = expected_primary
                self.assertEqual(payload["result"], expected_result)
                self.assertEqual(target.read_bytes(), b"old" if exists else b"published")

    def test_invalid_or_unavailable_cannot_publish(self):
        with self.assertRaisesRegex(annexb.FixtureError, "encoder_unavailable"):
            annexb.generate("unused", "unused", "hevc", "128x64", 60, 1, {b"libx264"})

    @unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "local CPU tools unavailable")
    def test_actual_local_annexb_all_rates(self):
        encoders = annexb.available_encoders("ffmpeg")
        for codec, (encoder, _, _) in annexb.CODECS.items():
            for rate in annexb.RATES:
                with self.subTest(codec=codec, rate=rate):
                    if encoder.encode("ascii") not in encoders:
                        self.skipTest("local explicit CPU encoder unavailable")
                    raw, evidence = annexb.generate("ffmpeg", "ffprobe", codec, "128x64", rate, 1, encoders)
                    self.assertEqual(evidence["status"], "PASS")
                    self.assertEqual(evidence["source_frames"], rate)
                    self.assertEqual(evidence["software_decoded_frames"], rate)
                    self.assertEqual(evidence["b_frames"], 0)
                    expected_gop = {60: 15, 90: 23, 120: 30}[rate]
                    self.assertEqual(evidence["gop_frames"], expected_gop)
                    self.assertEqual(evidence["literal_idr_frames_zero_based"], list(range(0, rate, expected_gop)))
                    self.assertEqual(sum(evidence["au_bytes"]), len(raw))
                    self.assertEqual(evidence["nominal_pacing_period_ns"], {"numerator": 1_000_000_000,
                                                                          "denominator": rate})


if __name__ == "__main__":
    unittest.main()
