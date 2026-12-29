#!/usr/bin/env python3
"""Compile and exercise the real R7 stdin CLI with independent synthetic contacts.

Set VRFUSION_TEST_UBSAN=1 for the same suite with GCC/Clang UBSan; no device
or physical calibration evidence is produced by these fixtures.
"""
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
HEADER = b"VRFUSION_FLOOR_FIT_V1"
CONSENT = "--independent-floor-points"
COMMON = {
    "scope": "explicit_independent_floor_contacts",
    "provenance_verified": False,
    "calibration_applied": False,
    "safe_boundary_verified": False,
}
FIELDS = {"slope_x", "slope_z", "offset_y_m", "used_samples", "rms_residual_m",
          "max_residual_m", "minor_spread_m", "tilt_deg"}


def plane_rows(sx=0.1, sz=-0.07, offset=1.25, extent=0.8):
    return [[x, sx*x + sz*z + offset, z, 1, 1]
            for x in (-extent, extent) for z in (-extent, extent)]


def encode(rows, ending=b"\n", terminated=True):
    lines = [HEADER] + [" ".join(str(v) for v in row).encode("ascii") for row in rows]
    return ending.join(lines) + (ending if terminated else b"")


class WalkaroundFloorCliTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cxx = shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")
        if not cxx:
            raise unittest.SkipTest("local C++17 compiler unavailable")
        cls.tmp = tempfile.TemporaryDirectory(prefix="vrfusion-walkaround-floor-")
        cls.addClassCleanup(cls.tmp.cleanup)
        folder = Path(cls.tmp.name)
        msvc = Path(cxx).stem.lower() == "cl"
        cls.exe = folder / ("walkaround_floor_cli.exe" if msvc else "walkaround_floor_cli")
        source = ROOT / "tools/diagnostics/walkaround_floor_cli.cpp"
        sanitize = os.environ.get("VRFUSION_TEST_UBSAN") == "1"
        if msvc:
            if sanitize:
                raise unittest.SkipTest("UBSan fixture requires GCC or Clang")
            args = [cxx, "/nologo", "/W4", "/WX", "/EHsc", "/utf-8", "/std:c++17",
                    "/O2", str(source), f"/Fe:{cls.exe}"]
        else:
            args = [cxx, "-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2"]
            if sanitize:
                args += ["-fsanitize=undefined", "-fno-sanitize-recover=all"]
            args += [str(source), "-o", str(cls.exe)]
        subprocess.run(args, cwd=folder, capture_output=True, check=True, timeout=60)

    def invoke(self, data, args=(CONSENT,)):
        result = subprocess.run([str(self.exe), *args], input=data, capture_output=True,
                                cwd=self.tmp.name, timeout=4)
        self.assertEqual(result.stderr, b"")
        report = json.loads(result.stdout)
        for k, v in COMMON.items():
            if isinstance(v, bool):
                self.assertIs(report[k], v)
            else:
                self.assertEqual(report[k], v)
        return result, report

    def refused(self, data, status="INVALID_INPUT", code=2, args=(CONSENT,)):
        result, report = self.invoke(data, args)
        self.assertEqual(result.returncode, code)
        self.assertEqual(report["status"], status)
        self.assertEqual(set(report), set(COMMON) | {"status"})

    def accepted(self, data, sx=0.1, sz=-0.07, offset=1.25, used=4, noiseless=True):
        result, report = self.invoke(data)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(report["status"], "ACCEPTED")
        self.assertEqual(set(report), set(COMMON) | {"status"} | FIELDS)
        for field in FIELDS:
            self.assertTrue(math.isfinite(report[field]), field)
        self.assertAlmostEqual(report["slope_x"], sx, places=10)
        self.assertAlmostEqual(report["slope_z"], sz, places=10)
        self.assertAlmostEqual(report["offset_y_m"], offset, places=9)
        self.assertEqual(report["used_samples"], used)
        self.assertIs(type(report["used_samples"]), int)
        self.assertAlmostEqual(report["tilt_deg"], math.degrees(math.atan(math.hypot(sx, sz))), places=8)
        self.assertGreaterEqual(report["minor_spread_m"], 0.15)
        self.assertLessEqual(report["rms_residual_m"], 0.025)
        self.assertLessEqual(report["max_residual_m"], 0.060)
        if noiseless:
            self.assertLess(report["rms_residual_m"], 1e-9)
            self.assertLess(report["max_residual_m"], 1e-9)
        return result.stdout, report

    def test_explicit_opt_in_and_same_frame_metadata_contract(self):
        data = encode(plane_rows())
        for args in ((), ("--file", "private_path"), ("--independent-marker-model",),
                     (CONSENT, "--apply"), (CONSENT, "private_path")):
            self.refused(data, "INVALID_USAGE", args=args)
        help_result = subprocess.run([str(self.exe), "--help"], capture_output=True, timeout=4)
        self.assertEqual(help_result.returncode, 0)
        self.assertEqual(help_result.stderr, b"")
        for phrase in (b"independently measured floor contact points", b"not raw Kinect joints",
                       b"one consistent +Y-up frame", b"safe boundaries are NOT verified",
                       b"Do not apply automatically", b"4..256 terminated rows"):
            self.assertIn(phrase, help_result.stdout)
        self.accepted(data)  # Provenance remains explicitly false even for ideal data.

    def test_analytic_valid_and_deterministic(self):
        data = encode(plane_rows(), ending=b"\r\n")
        first, _ = self.accepted(data)
        second, _ = self.accepted(data)
        self.assertEqual(first, second)
        self.accepted(encode(plane_rows(0, 0, -0.5)), sx=0, sz=0, offset=-0.5)
        self.accepted(encode(plane_rows(0, 0, 1000, 1000)), sx=0, sz=0, offset=1000)
        self.accepted(encode(plane_rows(0, 0, -1000, 1000)), sx=0, sz=0, offset=-1000)

    def test_weights_and_confidence(self):
        rows = plane_rows()
        for row in rows:
            row[4] = 1
        noisy = [[x, y+0.02, z, 1, 0.5] for x, y, z, _, _ in rows]
        # For symmetric XZ observations the repeated y-offset shifts only the
        # weighted intercept by .02*(.5/(1+.5)), independent of implementation.
        self.accepted(encode(rows+noisy), offset=1.25+0.02/3, used=8, noiseless=False)
        rows[3][3] = 0
        rows[3][1] = 999
        rows[3][4] = "1e-300"
        self.accepted(encode(rows), used=3)
        rows[2][3] = 0
        self.refused(encode(rows), "FIT_REFUSED", 1)

    def test_exact_row_bounds(self):
        rows = plane_rows()
        self.refused(encode(rows[:3]))
        self.accepted(encode(rows))
        self.accepted(encode(rows*64), used=256)
        self.refused(encode(rows*64 + [rows[0]]))
        self.refused(HEADER+b"\n")

    def test_degenerate_spread_tilt_and_outlier_are_fit_refusals(self):
        collinear = [[float(i), 0.0, float(i), 1, 1] for i in range(4)]
        identical = [[0, 0, 0, 1, 1]]*4
        too_narrow = plane_rows(extent=0.10)
        too_tilted = plane_rows(sx=0.3, sz=0)
        # Small outlier weight can make RMS insignificant; max residual must
        # still reject the confident sample, not silently discard it.
        outlier = plane_rows()+[[0, 1.46, 0, 1, 0.001]]
        # Equal signed residuals at every XZ corner keep max residual at 3 cm
        # but make RMS 3 cm, above the independent 2.5 cm threshold.
        large_rms = [[x, y + delta, z, 1, 1] for x, y, z, _, _ in plane_rows()
                     for delta in (-0.03, 0.03)]
        for rows in (collinear, identical, too_narrow, too_tilted, outlier, large_rms):
            with self.subTest(rows=rows):
                self.refused(encode(rows), "FIT_REFUSED", 1)
        # Approximate boundary on either side of the fixed tilt threshold.
        self.accepted(encode(plane_rows(sx=math.tan(math.radians(14.99)), sz=0)),
                      sx=math.tan(math.radians(14.99)), sz=0)
        self.refused(encode(plane_rows(sx=math.tan(math.radians(15.01)), sz=0)), "FIT_REFUSED", 1)

    def test_strict_number_and_field_grammar(self):
        invalid = {
            0: ("NaN", "nan", "Inf", "-inf", "0x1p0", "1,2", "1e", "1e+", "1x", ".", "+",
                "1000.0001", "-1000.0001", "1e309", "1e-9999", "2"*49),
            1: ("1001", "1e309"),
            2: ("-1001", "1.1.1"),
            3: ("-1", "+1", "01", "1.0", "true", "2"),
            4: ("0", "-0", "-1", "1.01", "NaN", "Inf", "1e-9999", "2x"),
        }
        for i, tokens in invalid.items():
            for token in tokens:
                with self.subTest(field=i, token=token):
                    rows = plane_rows()
                    rows[0][i] = token
                    self.refused(encode(rows))
        # Positive exponent/decimal forms accepted, no locale-dependent parsing.
        rows = [["-.8", "2.5e-1", "-8E-1", "1", "+1."],
                ["+0.8", "+.25", "-0.8", "1", ".5"],
                ["-.8", ".25", "0.8", "1", "5e-1"],
                ["0.8", "0.25", "0.8", "1", "1"]]
        self.accepted(encode(rows), sx=0, sz=0, offset=0.25)
        # Unconfident rows do not bypass input validation.
        rows = plane_rows()
        rows[0][3:5] = [0, "NaN"]
        self.refused(encode(rows))

    def test_exact_ascii_framing_and_full_consumption(self):
        data = encode(plane_rows())
        first_line = data.index(b"\n")+1
        invalid = (b"\xef\xbb\xbf"+data, data.replace(HEADER, b"VRFUSION_FLOOR_FIT_V2"),
                   data.replace(b"\n", b"\r"), data[:-1], data+b"\n", data+b"garbage",
                   data+b"\x1a", data+b"\x00", data+b"\xff", b"\n"+data,
                   data[:first_line]+b" "+data[first_line:],
                   data[:first_line]+data[first_line:].replace(b" ", b"  ", 1),
                   data[:first_line]+data[first_line:].replace(b" ", b"\t", 1),
                   data[:first_line]+b"0"*257+b"\n"+data[first_line:],
                   data.replace(b"\n", b"\r\r\n", 1))
        for item in invalid:
            with self.subTest(item=item[:80]):
                self.refused(item)
        for row in ([0, 0, 0, 1], [0, 0, 0, 1, 1, 0]):
            self.refused(encode([row]+plane_rows()))


if __name__ == "__main__":
    unittest.main()
