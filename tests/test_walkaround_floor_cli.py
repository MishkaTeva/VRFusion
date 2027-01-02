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


HOLDOUT = (CONSENT, "--verify-holdout")
HOLDOUT_HEADER = b"VRFUSION_FLOOR_FIT_V2"
HOLDOUT_COMMON = dict(COMMON, scope="explicit_independent_floor_holdout", checkpoints_in_fit=False)
HOLDOUT_FIELDS = {"reason", "fit_rows", "fit_confident", "check_rows", "check_confident",
                  "check_evaluated", "check_rms_residual_m", "check_max_residual_m"}


def encode_holdout(fit, check, ending=b"\n", terminated=True):
    lines = [HOLDOUT_HEADER]
    for phase, rows in ((b"FIT", fit), (b"CHECK", check)):
        lines.extend(phase + b" " + " ".join(str(v) for v in row).encode("ascii") for row in rows)
    return ending.join(lines) + (ending if terminated else b"")


def checkpoint(x, z, delta=0, weight=1, confident=1):
    return [x, 0.1*x - 0.07*z + 1.25 + delta, z, confident, weight]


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

    def invoke_holdout(self, data, status="HOLDOUT_PASSED", reason="NONE", evaluated=True):
        result = subprocess.run([str(self.exe), *HOLDOUT], input=data, capture_output=True,
                                cwd=self.tmp.name, timeout=4)
        self.assertEqual(result.stderr, b"")
        report = json.loads(result.stdout)
        for k, v in HOLDOUT_COMMON.items():
            if isinstance(v, bool):
                self.assertIs(report[k], v)
            else:
                self.assertEqual(report[k], v)
        self.assertEqual(report["status"], status)
        self.assertEqual(result.returncode, {"HOLDOUT_PASSED": 0, "HOLDOUT_REFUSED": 1,
                                             "INVALID_INPUT": 2}[status])
        expected = set(HOLDOUT_COMMON) | {"status"}
        if status != "INVALID_INPUT":
            expected |= HOLDOUT_FIELDS
            self.assertEqual(report["reason"], reason)
            self.assertIs(report["check_evaluated"], evaluated)
            for metric in ("check_rms_residual_m", "check_max_residual_m"):
                if evaluated:
                    self.assertTrue(math.isfinite(report[metric]))
                else:
                    self.assertIsNone(report[metric])
        if status == "HOLDOUT_PASSED":
            expected |= FIELDS
        # Refusal/output cannot leak source coordinates, indexes or a candidate.
        self.assertEqual(set(report), expected)
        return result.stdout, report

    def holdout_refused(self, fit, check, reason, evaluated=False):
        return self.invoke_holdout(encode_holdout(fit, check), "HOLDOUT_REFUSED", reason, evaluated)[1]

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


    def test_holdout_uses_fit_only_and_retains_legacy_model_bytes(self):
        fit = plane_rows()
        check = [checkpoint(-0.2, 0.1, 0.02, 0.2), checkpoint(0.3, -0.4, -0.01, 0.8)]
        data = encode_holdout(fit, check, ending=b"\r\n")
        stdout, report = self.invoke_holdout(data)
        self.assertEqual(stdout, self.invoke_holdout(data)[0])
        legacy_stdout, legacy = self.accepted(encode(fit))
        self.assertEqual(legacy_stdout, self.accepted(encode(fit))[0])
        # Every candidate field MUST be identical to V1 FIT-only; the CHECK
        # residuals deliberately have a weighted nonzero mean.
        for field in FIELDS:
            self.assertEqual(report[field], legacy[field], field)
        self.assertEqual((report["fit_rows"], report["fit_confident"],
                          report["check_rows"], report["check_confident"]), (4, 4, 2, 2))
        self.assertAlmostEqual(report["check_rms_residual_m"],
                               math.sqrt(0.2*0.02**2 + 0.8*0.01**2), places=11)
        self.assertAlmostEqual(report["check_max_residual_m"], 0.02, places=11)
        # Reordering FIT and CHECK within their own partitions does not change model.
        _, reordered = self.invoke_holdout(encode_holdout(fit[::-1], check[::-1]))
        for field in FIELDS:
            self.assertAlmostEqual(report[field], reordered[field], places=10)
        self.refused(encode_holdout(fit, check))  # V1 never accepts the V2 grammar.
        self.invoke_holdout(encode(fit), "INVALID_INPUT")
        self.refused(data, "INVALID_USAGE", args=("--verify-holdout", CONSENT))

    def test_holdout_detects_hidden_bias_and_both_residual_limits(self):
        fit = plane_rows(0, 0, 0)
        self.accepted(encode(fit), sx=0, sz=0, offset=0)
        # Perfect training points still cannot certify a biased held-out point.
        checked = [[0, 0.03, 0, 1, 1]]
        report = self.holdout_refused(fit, checked, "CHECK_RESIDUAL_LIMIT", evaluated=True)
        self.assertAlmostEqual(report["check_rms_residual_m"], 0.03)
        self.assertAlmostEqual(report["check_max_residual_m"], 0.03)
        # Independent RMS gate exact boundary and one representable step above.
        self.invoke_holdout(encode_holdout(fit, [[0, 0.025, 0, 1, 1]]))
        self.holdout_refused(fit, [[0, 0.0250001, 0, 1, 1]], "CHECK_RESIDUAL_LIMIT", True)
        # A low-weight outlier still contributes to the single-point max.
        near = [[0, 0.06, 0, 1, 0.001], [0.1, 0, 0.2, 1, 1]]
        self.invoke_holdout(encode_holdout(fit, near))
        near[0][1] = 0.060001
        report = self.holdout_refused(fit, near, "CHECK_RESIDUAL_LIMIT", True)
        self.assertLess(report["check_rms_residual_m"], 0.025)
        self.assertGreater(report["check_max_residual_m"], 0.06)
        # Uniform tiny validation weights must never wash the RMS to zero.
        report = self.holdout_refused(fit, [[0, 0.04, 0, 1, "1e-300"],
                                           [0.1, 0.04, 0.2, 1, "1e-300"]],
                                      "CHECK_RESIDUAL_LIMIT", True)
        self.assertAlmostEqual(report["check_rms_residual_m"], 0.04)

    def test_holdout_enforces_confident_convex_interior_not_bounding_box(self):
        # Rotated diamond. (.6,.6) is in the XZ box but outside fitted hull.
        fit = [[-1, 0, 0, 1, 1], [0, 0, -1, 1, 1], [1, 0, 0, 1, 1], [0, 0, 1, 1, 1]]
        self.invoke_holdout(encode_holdout(fit, [[0.1, 0, 0.2, 1, 1]]))
        for x, z in [(0.6, 0.6), (0.5, 0.5), (-0.5, 0.5), (1.01, 0),
                     (0.49999999999, 0.5)]:
            self.holdout_refused(fit, [[x, 0, z, 1, 1]], "CHECK_OUTSIDE_FIT_INTERIOR")
        # A large unconfident FIT point never expands the check domain.
        report = self.holdout_refused(fit + [[2, 999, 2, 0, 1]],
                                      [[0.6, 0, 0.6, 1, 1]], "CHECK_OUTSIDE_FIT_INTERIOR")
        self.assertEqual((report["fit_rows"], report["fit_confident"]), (5, 4))
        # One valid and one extrapolated check is NOT a partial pass.
        self.holdout_refused(fit, [[0, 0, 0, 1, 1], [1.01, 0, 0, 1, 1]], "CHECK_OUTSIDE_FIT_INTERIOR")

    def test_holdout_refuses_duplicate_unconfirmed_or_insufficient_positions(self):
        fit = plane_rows()
        check = [checkpoint(0.2, 0.1)]
        for training, validation in (
            (fit + [fit[0]], check),
            (fit, [fit[1]]),
            (fit, check+[[check[0][0], 999, check[0][2], 1, 1]]),
            (fit + [[0, 999, 0, 0, 1]], [[-0.0, 1.25, 0, 1, 1]]),
        ):
            self.holdout_refused(training, validation, "DUPLICATE_XZ")
        insufficient = [row[:] for row in fit]
        insufficient[0][3] = 0
        self.holdout_refused(insufficient, check, "FIT_TOO_FEW_CONFIDENT")
        self.holdout_refused(fit, [], "CHECK_MISSING")
        unconfirmed = [checkpoint(0.3, 0.1, confident=0)]
        self.holdout_refused(fit, check+unconfirmed, "CHECK_UNCONFIRMED")
        self.holdout_refused(fit, unconfirmed, "CHECK_UNCONFIRMED")
        # A weak model is refused before withheld data could "fix" training.
        for training in [plane_rows(sx=0.3, sz=0), plane_rows(extent=0.1),
                         [[i, 0, i, 1, 1] for i in range(4)],
                         fit + [[0, 1.5, 0, 1, 1]]]:
            self.holdout_refused(training, check, "FIT_MODEL_REFUSED")

    def test_holdout_partition_and_bounded_full_input(self):
        fit = plane_rows()
        check = [checkpoint(-0.7+i*0.08, -0.7+j*0.10)
                 for i in range(18) for j in range(14)]
        self.assertEqual(len(check), 252)
        _, report = self.invoke_holdout(encode_holdout(fit, check))
        self.assertEqual((report["fit_rows"], report["check_rows"], report["used_samples"]), (4, 252, 4))
        self.invoke_holdout(encode_holdout(fit, check+[checkpoint(0.75, 0.75)]), "INVALID_INPUT")
        valid = encode_holdout(fit, check[:1])
        for malformed in (valid[:-1], valid+b"\n", valid+b"\x1a", valid+b"\x00", valid+b"garbage",
                          valid.replace(b"CHECK ", b"check ", 1),
                          valid.replace(b"CHECK ", b"CHECK  ", 1),
                          valid.replace(b"CHECK ", b"CHECK\t", 1),
                          valid.replace(b"CHECK ", b"OTHER ", 1),
                          valid+b"FIT 0 0 0 1 1\n",
                          encode_holdout([], check[:1])+b"FIT 0 0 0 1 1\n",
                          valid.replace(HOLDOUT_HEADER, HEADER)):
            self.invoke_holdout(malformed, "INVALID_INPUT")
        for bad in ([0, 0, 0, 1, "NaN"], [0, 0, 0, 2, 1], [0, 1001, 0, 1, 1],
                    [0, 0, 0, 0, "Inf"], [0, 0, 0, 1], [0, 0, 0, 1, 1, 0]):
            self.invoke_holdout(encode_holdout(fit, [bad]), "INVALID_INPUT")


if __name__ == "__main__":
    unittest.main()
