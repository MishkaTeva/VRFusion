#!/usr/bin/env python3
"""Synthetic metadata/patch and bounded child tests; no NVENC, media or hardware."""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

PATH = Path(__file__).resolve().parents[1] / "tools" / "native_nvenc_qa" / "verify.py"
SPEC = importlib.util.spec_from_file_location("native_verify", PATH)
verify = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(verify)


def report(count):
    # Independent constant oracle, not the production EXPECTED dictionary.
    return {"streams": [{"index": 0, "codec_name": "hevc", "codec_type": "video", "profile": "Main",
                         "width": 2160, "height": 1080, "pix_fmt": "yuv420p", "color_range": "tv",
                         "color_space": "bt709", "color_transfer": "iec61966-2-1", "color_primaries": "bt709",
                         "r_frame_rate": "120/1", "has_b_frames": 0}],
            "frames": [{"media_type": "video", "stream_index": 0, "pict_type": "I" if i == 0 else "P"}
                       for i in range(count)]}


def pixels(count):
    shades = (26, 51, 77, 102, 128, 153, 179, 204)
    return b"".join(bytes((255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255, 0,
                            0, 0, 255, 0, 0, 255, g, g, g, g, g, g)) * 2
                    for g in (shades[i % 8] for i in range(count)))


class VerifyTests(unittest.TestCase):
    def test_strict_metadata_and_frame_types(self):
        verify.validate_probe(json.dumps(report(600)).encode(), 600)
        for key, value in (("index", 1), ("codec_type", "audio"), ("codec_name", "h264"),
                           ("profile", "Main 10"), ("width", 2161), ("height", 1081),
                           ("pix_fmt", "yuv420p10le"), ("color_range", "pc"), ("color_space", "bt2020nc"),
                           ("color_transfer", "smpte2084"), ("color_primaries", "bt2020"),
                           ("r_frame_rate", "60/1"), ("has_b_frames", False), ("has_b_frames", 1)):
            data = report(1)
            data["streams"][0][key] = value
            with self.subTest(key=key), self.assertRaisesRegex(verify.VerificationError, "^stream_metadata$"):
                verify.validate_probe(json.dumps(data).encode(), 1)
        for key, value in (("stream_index", True), ("stream_index", 1), ("media_type", "audio"), ("pict_type", "B")):
            data = report(1)
            data["frames"][0][key] = value
            with self.subTest(key=key), self.assertRaisesRegex(verify.VerificationError, "^frame_type$"):
                verify.validate_probe(json.dumps(data).encode(), 1)
        for bad in (b"\xff", b"{", b'{"streams":[],"streams":[],"frames":[]}'):
            with self.assertRaisesRegex(verify.VerificationError, "^stream_metadata$"):
                verify.validate_probe(bad, 1)
        data = report(1)
        data["streams"].append(data["streams"][0])
        with self.assertRaisesRegex(verify.VerificationError, "^stream_metadata$"):
            verify.validate_probe(json.dumps(data).encode(), 1)
        for n in (0, 2):
            with self.assertRaisesRegex(verify.VerificationError, "^frame_count$"):
                verify.validate_probe(json.dumps(report(n)).encode(), 1)
        with self.assertRaisesRegex(verify.VerificationError, "^probe_extent$"):
            verify.validate_probe(b" " * (verify.PROBE_CAP + 1), 1)

    def test_original_patch_extent_order_and_tolerance(self):
        raw = pixels(600)
        self.assertEqual(len(raw), 600*48)
        self.assertEqual(verify.validate_patches(raw, 600, False), (0, 0))
        for bad in (raw[:-1], raw + b"x"):
            with self.assertRaisesRegex(verify.VerificationError, "^decoded_extent$"):
                verify.validate_patches(bad, 600, False)
        for bad in (raw[48:96] + raw[:48] + raw[96:], raw[:48] * 600):
            with self.assertRaisesRegex(verify.VerificationError, "^decoded_samples$"):
                verify.validate_patches(bad, 600, False)
        for tolerance, stress in ((15, False), (20, True)):
            data = bytearray(pixels(1)); data[0] -= tolerance
            self.assertEqual(verify.validate_patches(data, 1, stress), (tolerance, tolerance))
            data[0] -= 1
            with self.assertRaisesRegex(verify.VerificationError, "^decoded_samples$"):
                verify.validate_patches(data, 1, stress)

    def test_count_rejected_before_path_or_tools(self):
        with mock.patch.object(verify, "run_tool") as run:
            for count in (0, -1, 601, 10**30, True, 1.0):
                with self.assertRaisesRegex(verify.VerificationError, "^frame_count$"):
                    verify.verify(mock.Mock(), "decode", "probe", count, False)
            run.assert_not_called()

    def test_exact_bounded_commands_and_no_fallback(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "generated.hevc"
            path.write_bytes(b"not media; mocked tools only")
            with mock.patch.object(verify._runner, "run_bounded", side_effect=[json.dumps(report(600)).encode(), pixels(600)]) as run, contextlib.redirect_stdout(io.StringIO()) as out:
                verify.verify(path, "decode", "probe", 600, False)
            self.assertIn("PASS generated.hevc: 600 ordered pictures, correct SDR VUI, no B, RGB reference patches mean error 0.00, max 0 /255;", out.getvalue())
            self.assertEqual(run.call_count, 2)
            probe, empty, cap = run.call_args_list[0].args
            self.assertEqual((probe[0], empty, cap), ("probe", b"", 1024*1024))
            self.assertEqual(probe[-1], str(path.resolve()))
            self.assertIn("file,pipe", probe)
            self.assertIn("hevc", probe)
            self.assertIn("-show_frames", probe)
            decode, empty, cap = run.call_args_list[1].args
            self.assertEqual((decode[0], empty, cap), ("decode", b"", 600*48))
            self.assertEqual(decode[decode.index("-hwaccel")+1], "none")
            self.assertEqual(decode[decode.index("-vsync")+1], "0")
            self.assertNotIn("-frames:v", decode)
            self.assertEqual(decode[-3:], ("-f", "rawvideo", "-"))
            for item in ("crop=2:2:100:100", "crop=2:2:1180:100", "crop=2:2:100:640", "crop=2:2:1180:640"):
                self.assertIn(item, decode[decode.index("-filter_complex")+1])
            with mock.patch.object(verify._runner, "run_bounded", return_value=b"{}") as run:
                with self.assertRaisesRegex(verify.VerificationError, "^stream_metadata$"):
                    verify.verify(path, "decode", "probe", 1, False)
                run.assert_called_once()

    def test_real_bounded_child_cap_timeout_and_cleanup(self):
        self.assertEqual(verify.run_tool((sys.executable, "-B", "-c", "import sys;sys.stdout.buffer.write(b'abcd')"), 4), b"abcd")
        with self.assertRaisesRegex(verify.VerificationError, "^output_cap$"):
            verify.run_tool((sys.executable, "-B", "-c", "import sys;sys.stdout.buffer.write(b'abcde')"), 4)
        real_run = verify._runner.run_bounded
        real_popen = verify._runner.subprocess.Popen
        children = []
        def capture(*args, **kwargs):
            child = real_popen(*args, **kwargs); children.append(child); return child
        with mock.patch.object(verify._runner.subprocess, "Popen", side_effect=capture), \
                mock.patch.object(verify._runner, "run_bounded", side_effect=lambda argv, data, cap: real_run(argv, data, cap, timeout=.1)):
            with self.assertRaisesRegex(verify.VerificationError, "^tool_timeout$"):
                verify.run_tool((sys.executable, "-B", "-c", "import time;time.sleep(3)"), 4)
        self.assertEqual(len(children), 1)
        self.assertIsNotNone(children[0].poll())
        self.assertTrue(children[0].stdin.closed and children[0].stdout.closed)
        child = mock.Mock()
        child.stdin, child.stdout = io.BytesIO(), io.BytesIO()
        child.poll.return_value = None
        child.wait.side_effect = subprocess.TimeoutExpired(["private-path"], 1)
        child.kill.side_effect = OSError("private-detail")
        with mock.patch.object(verify._runner.subprocess, "Popen", return_value=child):
            with self.assertRaisesRegex(verify.VerificationError, "^tool_cleanup_unconfirmed$"):
                verify.run_tool(("private-path",), 4)
        self.assertTrue(child.stdin.closed and child.stdout.closed)
        child.kill.assert_called_once()

    def test_cli_normal_and_optimized_invalid_never_pass(self):
        child = '''import importlib.util,sys,json
from pathlib import Path
s=importlib.util.spec_from_file_location('v',sys.argv[1]);v=importlib.util.module_from_spec(s);s.loader.exec_module(v)
mode=sys.argv[3]; metadata=json.loads(sys.argv[4]); raw=bytes.fromhex(sys.argv[5]); calls=[]
def mock_run(argv,data,cap):
    calls.append(argv[0])
    if len(calls)==1:
        if mode=='bad-metadata': metadata['streams'][0]['width']=1
        if mode=='bad-count': metadata['frames']=[]
        if mode=='bad-type': metadata['frames'][0]['pict_type']='B'
        return json.dumps(metadata).encode()
    if mode=='bad-samples': return bytes(len(raw))
    if mode=='bad-order': return raw[48:]+raw[:48]
    if mode=='truncated': return raw[:-1]
    if mode=='extra': return raw+b'x'
    if mode=='timeout': raise v._runner.FixtureError('tool_timeout')
    if mode=='cleanup': raise v._runner.FixtureError('tool_cleanup_unconfirmed','private-detail')
    return raw
v._runner.run_bounded=mock_run
count='601' if mode=='bad-limit' else '2'
code=v.main([sys.argv[2],'--ffmpeg','decode','--ffprobe','probe','--frames',count])
expected=0 if mode=='bad-limit' else 1 if mode in ('bad-metadata','bad-count','bad-type') else 2
if len(calls)!=expected: raise SystemExit(90)
raise SystemExit(code)
'''
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "private-generated.hevc"
            path.write_bytes(b"mock-only")
            for flags, env_opt in (([], None), (["-O"], None), ([], "1")):
                env = os.environ.copy(); env.pop("PYTHONOPTIMIZE", None)
                if env_opt is not None:
                    env["PYTHONOPTIMIZE"] = env_opt
                for mode, reason in (("good", None), ("bad-metadata", "stream_metadata"), ("bad-count", "frame_count"),
                                     ("bad-type", "frame_type"), ("bad-limit", "frame_count"), ("bad-samples", "decoded_samples"),
                                     ("bad-order", "decoded_samples"), ("truncated", "decoded_extent"), ("extra", "decoded_extent"),
                                     ("timeout", "tool_timeout"), ("cleanup", "tool_cleanup_unconfirmed")):
                    with self.subTest(flags=flags, env_opt=env_opt, mode=mode):
                        result = subprocess.run([sys.executable, "-B", *flags, "-c", child, str(PATH), str(path), mode,
                                                 json.dumps(report(2)), pixels(2).hex()], capture_output=True, text=True, env=env, timeout=10)
                        if reason is None:
                            self.assertEqual(result.returncode, 0, result.stderr)
                            self.assertTrue(result.stdout.startswith("PASS private-generated.hevc: 2 ordered pictures"))
                            self.assertEqual(result.stderr, "")
                        else:
                            self.assertEqual(result.returncode, 1, result.stderr)
                            self.assertEqual(result.stdout, "")
                            self.assertEqual(result.stderr, f"FAIL: {reason}\n")


if __name__ == "__main__":
    unittest.main()
