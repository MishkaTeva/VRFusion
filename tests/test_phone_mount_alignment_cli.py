#!/usr/bin/env python3
"""Exercise actual P3 manual observation CLI and prior modes, no hardware."""
import json
import math
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
HEADER = b"VRFUSION_PHONE_MOUNT_OBSERVATION_V1"
MODE = "--independent-mount-observation"
COMMON = {
    "advisory_only": True, "provenance_verified": False, "runtime_applied": False,
    "physical_mount_claim": False, "physiological_claim": False,
    "world_horizon_derived": False,
}
FIELDS = {
    "nonidentity_preview", "mount_pitch_deg", "lr_disparity_px",
    "base_eye_offset_y_px", "left_delta_px", "right_delta_px",
    "left_preview_y_px", "right_preview_y_px", "calculated_relative_residual_px",
    "preview_orientation_wxyz",
}


def observation(source=(2160, 1080, 12), pose=(90, 5, 0), measure=(5, 923.125, 920.875),
                ending=b"\n", terminated=True):
    lines = [HEADER]
    for label, fields in ((b"SOURCE", source), (b"POSE", pose), (b"MEASURE", measure)):
        lines.append(label + b" " + " ".join(str(x) for x in fields).encode("ascii"))
    return ending.join(lines) + (ending if terminated else b"")


def legacy_flags(source, pose, mount, disparity):
    width, height, base = source
    yaw, pitch, roll = pose
    return ["--enabled", "1", "--width", str(width), "--height", str(height),
            "--base-eye-offset-y", str(base), "--yaw-deg", str(yaw),
            "--imu-pitch-deg", str(pitch), "--imu-roll-deg", str(roll),
            "--pitch-deg", str(mount), "--lr-disparity-px", str(disparity),
            "--gen", "4294967297", "--sample-gen", "4294967297",
            "--expected-phone-id", "123456789", "--expected-mount-id", "234567890",
            "--phone-id", "123456789", "--mount-id", "234567890",
            "--seq", "1", "--provenance", "operator"]


class MountObservationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cxx = shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")
        if not cxx:
            raise unittest.SkipTest("local C++17 compiler unavailable")
        cls.tmp = tempfile.TemporaryDirectory(prefix="vrfusion-mount-observation-")
        cls.addClassCleanup(cls.tmp.cleanup)
        folder = Path(cls.tmp.name)
        msvc = Path(cxx).stem.lower() == "cl"
        cls.exe = folder / ("phone_mount_alignment_cli.exe" if msvc else "phone_mount_alignment_cli")
        source = ROOT / "tools/diagnostics/phone_mount_alignment_cli.cpp"
        args = ([cxx, "/nologo", "/W4", "/WX", "/EHsc", "/utf-8", "/std:c++17",
                 "/O2", str(source), f"/Fe:{cls.exe}"] if msvc else
                [cxx, "-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2",
                 str(source), "-o", str(cls.exe)])
        subprocess.run(args, cwd=folder, capture_output=True, check=True, timeout=60)

    def cli(self, args=(), data=b""):
        return subprocess.run([str(self.exe), *args], input=data, capture_output=True,
                              cwd=self.tmp.name, timeout=4)

    def manual(self, data, status="PREVIEW_READY", reason="none"):
        result = self.cli((MODE,), data)
        self.assertEqual(result.stderr, b"")
        self.assertEqual(result.returncode, {"PREVIEW_READY": 0, "PREVIEW_REFUSED": 1,
                                             "INVALID_INPUT": 2}[status])
        report = json.loads(result.stdout)
        self.assertEqual(report["status"], status)
        self.assertEqual(report["reason"], reason)
        for k, v in COMMON.items():
            self.assertIs(report[k], v)
        keys = set(COMMON) | {"status", "reason"}
        if status == "PREVIEW_READY":
            keys |= FIELDS
            for key in FIELDS - {"nonidentity_preview", "preview_orientation_wxyz"}:
                self.assertTrue(math.isfinite(report[key]), key)
            q = report["preview_orientation_wxyz"]
            self.assertEqual(len(q), 4)
            self.assertAlmostEqual(sum(x*x for x in q), 1.0, places=12)
        # Exact field set: refusal never includes a candidate, no raw feature
        # row/source identity/generation fields for any status.
        self.assertEqual(set(report), keys)
        return result.stdout, report

    def verify_delta(self, source, pose, measure):
        data = observation(source, pose, measure)
        stdout, r = self.manual(data)
        self.assertEqual(stdout, self.manual(data)[0])
        base = source[2]
        mount, left, right = measure
        d = left-right
        self.assertEqual(r["lr_disparity_px"], d)
        self.assertEqual(r["left_delta_px"], -d/2)
        self.assertEqual(r["right_delta_px"], d/2)
        self.assertEqual(r["left_delta_px"]+r["right_delta_px"], 0)
        self.assertEqual(r["left_preview_y_px"], base-d/2)
        self.assertEqual(r["right_preview_y_px"], base+d/2)
        self.assertEqual(r["base_eye_offset_y_px"], base)
        self.assertEqual(r["calculated_relative_residual_px"], 0)
        self.assertAlmostEqual(left+r["left_delta_px"], right+r["right_delta_px"], places=8)
        self.assertIs(r["nonidentity_preview"], mount != 0 or d != 0)
        self.assertEqual(r["mount_pitch_deg"], mount)
        return r

    def test_explicit_mode_and_signed_subpixel_shift(self):
        help_result = self.cli(("--help",))
        self.assertEqual(help_result.returncode, 0)
        for phrase in (MODE.encode(), b"left-right", b"physical provenance",
                       b"no device access", b"no", b"even stereo width"):
            self.assertIn(phrase, help_result.stdout)
        data = observation(ending=b"\r\n")
        stdout, _ = self.manual(data)
        self.assertNotIn(b"923.125", stdout)
        self.assertNotIn(b"920.875", stdout)
        self.verify_delta((2160, 1080, 12), (90, 5, 0), (5, 923.125, 920.875))
        self.verify_delta((2160, 1080, -19), (-90, -5, 0), (-5, 920.875, 923.125))
        self.verify_delta((2160, 1080, 0), (0, 0, 0), (0, 0, 0))
        self.verify_delta((2160, 1080, 0), (0, 0, 0), (0, 1079, 1079))
        # No implicit height parity restriction: only stereo width is even.
        self.verify_delta((4, 3, 0), (360, 89, 180), (0, 0, 1))
        self.verify_delta((4, 2, 0), (0, 0, 0), (0, 1, 0))

    def test_existing_envelope_and_source_row_boundaries(self):
        # Exact +/-15 px, +/-10 deg and height-quarter preview bounds.
        self.verify_delta((2160, 1080, 262.5), (0, 0, 0), (10, 30, 15))
        self.verify_delta((2160, 1080, -262.5), (0, 0, 0), (-10, 15, 30))
        cases = [
            ((2161, 1080, 0), (0, 30, 25), "invalid_dimensions"),
            ((2, 1080, 0), (0, 30, 25), "invalid_dimensions"),
            ((2160, 1, 0), (0, 0, 0), "invalid_dimensions"),
            ((2160, 1080, 0), (0, -0.01, 0), "feature_row_out_of_bounds"),
            ((2160, 1080, 0), (0, 1079, 1079.01), "feature_row_out_of_bounds"),
            ((2160, 1080, 0), (10.00001, 30, 25), "pitch_out_of_range"),
            ((2160, 1080, 0), (-10.00001, 30, 25), "pitch_out_of_range"),
            ((2160, 1080, 0), (0, 30.00001, 15), "disparity_out_of_range"),
            ((2160, 1080, 0), (0, 15, 30.00001), "disparity_out_of_range"),
            ((2160, 1080, 262.50001), (0, 30, 15), "disparity_out_of_bounds"),
        ]
        for source, measure, reason in cases:
            with self.subTest(reason=reason, source=source, measure=measure):
                self.manual(observation(source=source, measure=measure), "PREVIEW_REFUSED", reason)

    def test_mount_pitch_independent_of_disparity_and_yaw_legacy_math(self):
        source = (2160, 1080, 12)
        for yaw in (0, 90, 180, 270):
            with self.subTest(yaw=yaw):
                pose = (yaw, 5, 0)
                neutral = self.verify_delta(source, pose, (5, 100, 100))
                shifted = self.verify_delta(source, pose, (5, 106, 100))
                self.assertEqual(neutral["preview_orientation_wxyz"],
                                 shifted["preview_orientation_wxyz"])
                # P3 known local pitch compensates its own input pitch, not
                # global recenter yaw. Compare real preexisting CLI computation.
                old = self.cli(legacy_flags(source, pose, 5, 6))
                self.assertEqual(old.returncode, 0)
                self.assertEqual(old.stderr, b"")
                fields = dict(x.split("=", 1) for x in old.stdout.decode("ascii").split())
                for key, value in zip(("qw", "qx", "qy", "qz"), shifted["preview_orientation_wxyz"]):
                    self.assertAlmostEqual(float(fields[key]), value, places=5)
                for key in ("left_delta_px", "right_delta_px"):
                    self.assertAlmostEqual(float(fields[key]), shifted[key])
                self.assertAlmostEqual(abs(shifted["preview_orientation_wxyz"][1]), 0, places=12)
                self.assertAlmostEqual(abs(shifted["preview_orientation_wxyz"][3]), 0, places=12)
                self.assertNotIn(b"123456789", old.stdout)
                self.assertNotIn(b"234567890", old.stdout)

    def test_exact_input_full_consumption_and_numeric_grammar(self):
        valid = observation()
        for malformed in (valid[:-1], valid+b"\n", valid+b"\x1a", valid+b"\x00",
                          valid+b"garbage", b"\xef\xbb\xbf"+valid, valid.replace(b"\n", b"\r"),
                          valid.replace(b"SOURCE ", b"SOURCE  "), valid.replace(b"POSE ", b"POSE\t"),
                          valid.replace(b"MEASURE ", b"measure "), valid.replace(b"POSE", b"SOURCE"),
                          valid.replace(b"\n", b"\r\r\n", 1), HEADER+b"\n"+b"9"*257+b"\n",
                          observation(source=(2160, 1080)), observation(source=(2160, 1080, 0, 0)),
                          observation(source=(4294967296, 1080, 0)), observation(source=("02160", 1080, 0)),
                          observation(source=(2160, "0x438", 0)), observation(source=(2160, 0, 0)),
                          observation(source=(2160, 1080, "NaN")), observation(pose=(361, 0, 0)),
                          observation(pose=(0, 89.001, 0)), observation(pose=(0, 0, 180.001)),
                          observation(pose=(0, "Inf", 0)), observation(measure=(0, "1e309", 0)),
                          observation(measure=(0, "1e-9999", 0))):
            self.manual(malformed, "INVALID_INPUT", "invalid_format")
        self.assertEqual(self.cli((MODE, "--apply"), valid).returncode, 2)
        self.assertEqual(self.cli(("--apply", MODE), valid).returncode, 2)

    def test_default_and_synthetic_legacy_modes_still_do_not_apply(self):
        default = self.cli()
        self.assertEqual(default.returncode, 0)
        self.assertEqual(default.stderr, b"")
        fields = dict(x.split("=", 1) for x in default.stdout.decode("ascii").split())
        for key, value in (("valid", "0"), ("applied", "0"), ("reject", "disabled"),
                           ("preview_only", "1"), ("runtime_applied", "0"), ("provenance_verified", "0")):
            self.assertEqual(fields[key], value)
        synthetic = self.cli(("--synthetic",))
        self.assertEqual(synthetic.returncode, 0)
        self.assertEqual(synthetic.stderr, b"")
        lines = synthetic.stdout.decode("ascii").splitlines()
        self.assertEqual(len(lines), 4)
        for line, yaw in zip(lines, (0, 90, 180, 270)):
            values = dict(x.split("=", 1) for x in line.split())
            self.assertEqual(values["label"], "synthetic_yaw_"+str(yaw))
            for key, value in (("valid", "1"), ("applied", "1"), ("runtime_applied", "0"),
                               ("provenance_verified", "0"), ("physiological_claim", "0")):
                self.assertEqual(values[key], value)
        self.assertEqual(self.cli(("--enabled", "1", "--enabled", "0")).stderr.strip(), b"duplicate_flag")
        self.assertEqual(self.cli(("--pitch-deg", "1e2")).stderr.strip(), b"bad_pitch_deg")


if __name__ == "__main__":
    unittest.main()
