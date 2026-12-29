#!/usr/bin/env python3
"""Portable B1 offline explicit-input preview tests with an analytic marker oracle."""
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
HEADER = "VRFUSION_MULTIPOSE_FBT_V1"
FRAME = "FRAME unmirrored_unswapped_world_metres"
CONSENT = "--independent-targets"
PROFILE = [20, 0, 10, 20, 25, 30, 30, 20]
ZERO = [[0, 0, 0] for _ in range(8)]
OFFSETS = [[4, -2, 3], [0, 3, -1], [-2, 1, 2], [2, 1, 2],
           [-1, 0, 4], [1, 0, 4], [-3, 2, 0], [3, 2, 0]]
POSES = ["tpose", "half_squat", "step"]
BASE_KEYS = {"schema_version", "scope", "status", "provenance_verified", "preview", "calibration_applied"}
MASK_KEYS = {"completed_pose_mask", "bad_tracker_mask"}
SUCCESS_KEYS = {"proposed_offsets_cm", "tracker_rms_m", "tracker_pose_spread_m"}


def rows(counts=(6, 6, 6), geometry=True, rotated=False, offsets=None, gap=33):
    """Independent analytic base anchor and marker construction, not driver output."""
    offsets = offsets if offsets is not None else [OFFSETS] * 3
    result = []
    for pose, count in enumerate(counts):
        drop = .20 if pose == 1 and geometry else 0.
        step = .20 if pose == 2 and geometry else 0.
        hip = .95 - drop
        pairs = [
            ((0., hip, 0.), (0., hip + .25, 0.)),
            ((0., hip + .35, 0.), (0., hip + .60, 0.)),
            ((-.12-step/2, .05, 0.), (-.12, .48-drop/2, 0.)),
            ((.12+step/2, .05, 0.), (.12, .48-drop/2, 0.)),
            ((-.12, .48-drop/2, 0.), (-.12, hip, 0.)),
            ((.12, .48-drop/2, 0.), (.12, hip, 0.)),
            ((-.45, hip+.42, 0.), (-.20, hip+.42, 0.)),
            ((.45, hip+.42, 0.), (.20, hip+.42, 0.)),
        ]
        yaw = (.25 + pose*.3) if rotated else 0.
        cosine, sine = math.cos(yaw), math.sin(yaw)
        right = (cosine, 0., -sine)
        up = (0., 1., 0.)
        forward = (-sine, 0., -cosine)  # up cross right
        fields = []
        for i, (joint, proximal) in enumerate(pairs):
            base = [j + (p-j)*PROFILE[i]/100 for j, p in zip(joint, proximal)]
            offset = offsets[pose][i]
            marker = [base[k] + (right[k]*offset[0]+up[k]*offset[1]+forward[k]*offset[2])/100
                      for k in range(3)]
            fields.extend(format(v, ".15g") for v in (*joint, *proximal, *right, *up, *forward, *marker))
        for i in range(count):
            result.append(["7", str(1000 + pose*20000 + i*gap), POSES[pose], *fields])
    return result


def encode(data, ending="\n", terminated=True, profile=None, prior=None):
    profile = PROFILE if profile is None else profile
    prior = ZERO if prior is None else prior
    lines = [HEADER, FRAME, "PROFILE " + ",".join(map(str, profile)),
             "PRIOR_CM " + ",".join(str(v) for tracker in prior for v in tracker)]
    lines.extend(" ".join(row) for row in data)
    return (ending.join(lines) + (ending if terminated else "")).encode("ascii")


class MultiPosePreviewTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cxx = shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")
        if not cxx:
            raise unittest.SkipTest("local C++17 compiler unavailable")
        cls.tmp = tempfile.TemporaryDirectory(prefix="vrfusion-multipose-preview-")
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.build = Path(cls.tmp.name)
        msvc = Path(cxx).stem.lower() == "cl"
        cls.exe = cls.build / ("multipose_fbt_preview_cli.exe" if msvc else "multipose_fbt_preview_cli")
        source = ROOT / "tools/diagnostics/multipose_fbt_preview_cli.cpp"
        if msvc:
            args = [cxx, "/nologo", "/W4", "/WX", "/EHsc", "/std:c++17", "/utf-8", "/O2", "/DNDEBUG",
                    str(source), f"/Fe:{cls.exe}"]
        else:
            args = [cxx, "-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2", "-DNDEBUG"]
            if os.environ.get("VRFUSION_TEST_UBSAN") == "1":
                args += ["-fsanitize=undefined", "-fno-sanitize-recover=all"]
            args += [str(source), "-o", str(cls.exe)]
        proc = subprocess.run(args, cwd=cls.build, capture_output=True, timeout=60)
        if proc.returncode:
            raise RuntimeError(proc.stderr.decode(errors="replace") + proc.stdout.decode(errors="replace"))

    def invoke(self, data, args=(CONSENT,)):
        before = set(self.build.iterdir())
        proc = subprocess.run([str(self.exe), *args], input=data, capture_output=True, cwd=self.build, timeout=5)
        self.assertEqual(set(self.build.iterdir()), before)
        self.assertEqual(proc.stderr, b"")
        report = json.loads(proc.stdout)
        self.assertEqual(report["schema_version"], 1)
        self.assertEqual(report["scope"], "offline_explicit_independent_targets")
        self.assertIs(report["provenance_verified"], False)
        self.assertIs(report["preview"], True)
        self.assertIs(report["calibration_applied"], False)
        return proc.returncode, report

    def accepted(self, data, expected=OFFSETS):
        code, report = self.invoke(data)
        self.assertEqual(code, 0)
        self.assertEqual(set(report), BASE_KEYS | MASK_KEYS | SUCCESS_KEYS)
        self.assertEqual(report["status"], "ready")
        self.assertEqual(report["completed_pose_mask"], 7)
        self.assertEqual(report["bad_tracker_mask"], 0)
        self.assertEqual(report["proposed_offsets_cm"], expected)
        for metric in ("tracker_rms_m", "tracker_pose_spread_m"):
            self.assertEqual(len(report[metric]), 8)
            self.assertTrue(all(0 <= v < .001 for v in report[metric]))

    def refused(self, data, status="invalid_input", exit_code=2, args=(CONSENT,)):
        code, report = self.invoke(data, args)
        self.assertEqual(code, exit_code, report)
        self.assertEqual(report["status"], status)
        self.assertEqual(set(report), BASE_KEYS | (MASK_KEYS if exit_code == 1 else set()))
        if exit_code == 1:
            self.assertEqual(report["completed_pose_mask"], 7)
        self.assertFalse(SUCCESS_KEYS & report.keys())

    def test_usage_and_provenance(self):
        data = encode(rows())
        for args in ((), ("--apply",), (CONSENT, "--allow-large-delta"), ("--file", "private")):
            self.refused(data, "invalid_usage", args=args)
        help_out = subprocess.run([str(self.exe), "--help"], capture_output=True, cwd=self.build, timeout=3)
        self.assertEqual(help_out.returncode, 0)
        self.assertIn(b"independently measured", help_out.stdout)
        self.assertIn(b"circular", help_out.stdout)
        self.assertIn(b"do not apply automatically", help_out.stdout)

    def test_known_offsets_profile_and_local_axes(self):
        self.accepted(encode(rows()))
        self.accepted(encode(rows(rotated=True), ending="\r\n"))
        self.accepted(encode(rows(offsets=[ZERO]*3)), ZERO)
        # Prior can be nonzero, but offsets and profile remain explicitly independent.
        self.accepted(encode(rows(), prior=OFFSETS))

    def test_bounded_samples_and_span(self):
        self.accepted(encode(rows((32, 32, 32))))
        self.accepted(encode(rows(gap=30)))  # exact minimum span 150 ms
        self.accepted(encode(rows(gap=400)))  # maximum permitted intra-pose gap
        for counts in ((5, 6, 6), (6, 5, 6), (6, 6, 5), (33, 6, 6), (32, 32, 33), (6, 6, 0)):
            self.refused(encode(rows(counts)))
        self.refused(encode(rows(gap=29)))
        self.refused(encode(rows(gap=401)))

    def test_version_frame_prior_and_profile(self):
        data = encode(rows())
        for old, new in ((HEADER, HEADER+"2"), (FRAME, "FRAME mirrored_world_metres"),
                         ("PROFILE 20,", "PROFILE 020,"), ("PROFILE 20,", "PROFILE 101,"),
                         ("PRIOR_CM 0,", "PRIOR_CM +0,"), ("PRIOR_CM 0,", "PRIOR_CM 21,"),
                         ("PRIOR_CM 0,0,0,", "PRIOR_CM 20,20,20,")):
            self.refused(data.replace(old.encode(), new.encode(), 1))
        self.refused(encode(rows(), profile=PROFILE[:-1]))
        self.refused(encode(rows(), prior=ZERO[:-1]))

    def test_global_clock_and_pose_scope(self):
        for index, field, value in ((6, 0, "8"), (0, 0, "0"), (0, 1, "0"),
                                    (6, 1, "1165"), (6, 1, "1000"),
                                    (12, 1, "800000"), (0, 2, "step"),
                                    (6, 2, "tpose"), (12, 2, "half_squat")):
            data = rows()
            data[index][field] = value
            self.refused(encode(data))
        data = rows()
        data[1][1] = data[0][1]
        self.refused(encode(data))
        data = rows()
        data[-1][1] = "18446744073709551616"
        self.refused(encode(data))

    def test_malformed_framing_and_numeric_tokens(self):
        data = encode(rows())
        for broken in (b"", data+b"\n", data[:-1], data+b"garbage\n", data+b"\x1a", data.replace(b"7 1000", b"7\t1000", 1),
                       data.replace(b"7 1000", b"7  1000", 1), data.replace(b"7 1000", b"7 \x001000", 1),
                       data.replace(b"7 1000", b"7 \xff1000", 1), data.replace(b"7 1000", b"7\r 1000", 1)):
            self.refused(broken)
        for value in ("nan", "inf", "-inf", "1e9999", "1e-9999", "1e-100", "101", "0x1p0", "1.0x", "1e", ".", "1,0", "9"*49):
            bad = rows()
            bad[0][3] = value
            self.refused(encode(bad))
        bad = rows();bad[0].pop()
        self.refused(encode(bad))
        bad = rows();bad[0].append("0")
        self.refused(encode(bad))
        self.refused(data + b"x"*8000 + b"\n")

    def test_invalid_geometry_and_movement(self):
        # Reject degenerate proximal segment, invalid reflection and non-unit axes.
        bad = rows();bad[0][6:9] = bad[0][3:6]
        self.refused(encode(bad))
        bad = rows();bad[0][15:18] = ["0", "0", "1"]
        self.refused(encode(bad))
        bad = rows();bad[0][9] = "0.5"
        self.refused(encode(bad))
        bad = rows((12, 6, 6));bad[1][3] = "0.07"
        # A later clean window cannot silently replace an earlier invalid row.
        self.refused(encode(bad))
        bad = rows((12, 6, 6));bad[1][18] = "0.12"
        self.refused(encode(bad))
        bad = rows((12, 6, 6));bad[1][6] = "0.07"
        self.refused(encode(bad))  # proximal shift with unchanged joint/target
        bad = rows((12, 6, 6));bad[1][9:12] = ["-1", "0", "0"]
        bad[1][15:18] = ["0", "0", "1"]
        self.refused(encode(bad))  # valid handed frame but 180-degree reversal
        for degrees, accepted in ((9.9, True), (10.1, False)):
            data = rows()
            yaw = math.radians(degrees)
            data[1][9:12] = [str(math.cos(yaw)), "0", str(-math.sin(yaw))]
            data[1][15:18] = [str(-math.sin(yaw)), "0", str(-math.cos(yaw))]
            if accepted:
                self.assertEqual(self.invoke(encode(data))[0], 0)
            else:
                self.refused(encode(data))

    def test_atomic_fit_failures_no_partial_proposal(self):
        self.refused(encode(rows(geometry=False)), "indistinguishable_pose", 1)
        large = [[21, 0, 0] for _ in range(8)]
        self.refused(encode(rows(offsets=[large]*3)), "offset_out_of_range", 1)
        delta = [[13, 0, 0] for _ in range(8)]
        self.refused(encode(rows(offsets=[delta]*3)), "ambiguous", 1)
        plus = [[10, 0, 0] for _ in range(8)]
        minus = [[-10, 0, 0] for _ in range(8)]
        self.refused(encode(rows(offsets=[plus, minus, ZERO])), "high_residual", 1)


if __name__ == "__main__":
    unittest.main()
