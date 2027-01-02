#!/usr/bin/env python3
"""Independent analytic oracle for the actual opt-in synthetic replay entry point."""
from collections import Counter
import copy
from fractions import Fraction
import importlib.util
import json
import math
import os
from pathlib import Path
import subprocess
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT=Path(__file__).resolve().parents[1]
RUNNER=ROOT/"tools/diagnostics/run_pose_replay.py"


def expected_shadow():
    # This oracle uses only the documented synthetic schedule and elementary
    # hold/linear blend arithmetic. It never imports or calls C++ tracker math.
    observations=[]
    errors=[]
    def add(epoch,ms,input_kind,state,err=None,duplicate=False):
        if err is not None:
            errors.append(err)
        observations.append({"epoch":epoch,"t_ms":ms,"input":input_kind,"state":state,
            "fresh":state=="measured" and not duplicate,
            "synthetic":state in ("held","reacquiring"),"bone_ratio_verified":False,
            "duplicate_timestamp":duplicate,
            "residual_um":None if err is None else round(err*1000000)})
    for i in range(3):
        add(1,33*i,"tracked","measured",Fraction(0))
    for i in range(12):
        age=33*(i+1)
        held=age<=350
        # Ground truth bridges .04→.20 over thirteen intervals. The raw
        # inferred/not-tracked sentinel is never the reference.
        residual=Fraction(16,100)*Fraction(i+1,13) if held else None
        add(1,99+33*i,"inferred" if i%2==0 else "not_tracked","held" if held else "lost",residual)
    for i in range(4):
        remaining=Fraction(16,100)*Fraction(3-i,4)
        add(1,495+33*i,"tracked","reacquiring" if i<3 else "measured",remaining)
    add(1,594,"tracked","measured",None,True)
    add(2,627,"not_tracked","lost")
    add(2,660,"tracked","measured",Fraction(0))
    return {
        "scope":"synthetic_shadow_confidence_diagnostic","runtime_wired":False,
        "provenance_verified":False,"pose_positions_overwritten":False,
        "heuristic_state_only":True,"bone_ratio_evidence":"unknown",
        "missing_kind_source":"explicit_alternating_synthetic","residual_reference":"analytic_fixture_only",
        "samples":observations,
        "state_counts":dict(Counter(row["state"] for row in observations)),
        "fresh_measured_samples":sum(row["fresh"] for row in observations),
        "inferred_input_samples":sum(row["input"]=="inferred" for row in observations),
        "not_tracked_input_samples":sum(row["input"]=="not_tracked" for row in observations),
        "duplicate_timestamp_samples":1,
        "dropout":{"held_samples":10,"lost_samples":2,"first_loss_age_ms":11*33,
                   "reacquiring_samples":3,"fresh_reacquire_after_ms":3*33},
        "residual":{"valid_samples":len(errors),
                    "rms_um":round(math.sqrt(sum(e*e for e in errors)/len(errors))*1000000),
                    "max_um":round(max(errors)*1000000)},
        "epoch_reset":{"first_missing_is_lost":True,"first_tracked_is_fresh_measured":True},
    }


def fixture_report(joint=False):
    # Legacy report shape, independent of the validator. Metric values here
    # are illustrative bounded integers, not a second production pose oracle.
    value = {
        "schema": 1, "scope": "synthetic_pose_replay", "seed": 2654435769,
        "sample_ms": 33, "presentation_offset_ms": 16,
        "stationary": {"samples": 120, "raw_rms_um": 3051, "presented_rms_um": 3868,
                       "raw_jitter_rms_um": 4218, "presented_jitter_rms_um": 5655},
        "step_stop": {"peak_overshoot_um": 14540, "settled_after_ms": 214},
        "leg_dropout": {"held_valid_samples": 7, "expired_samples": 5,
                        "first_expiry_age_ms": 264, "reacquire_velocity_um_per_s": 0},
        "orientation": {
            "stationary": {"samples": 120, "jitter_samples": 119, "raw_rms_mdeg": 305,
                           "presented_rms_mdeg": 274, "raw_jitter_rms_mdeg": 422,
                           "presented_jitter_rms_mdeg": 363, "sign_flip_samples": 60,
                           "sign_max_difference_mdeg": 0},
            "ramp_stop": {"ramp_samples": 10, "stop_samples": 30, "target_yaw_mdeg": 30000,
                          "settle_error_mdeg": 100, "settle_delta_mdeg": 100,
                          "peak_error_mdeg": 1800, "settled_after_ms": 280},
        },
    }
    if joint:
        value["joint_confidence"] = expected_shadow()
    return value


def report_bytes(value):
    return json.dumps(value, separators=(",", ":")).encode("ascii") + b"\r\n"


class ReplayReportValidation(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("replay_validator", RUNNER)
        cls.replay = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.replay)

    def reject(self, raw, joint=False):
        with self.assertRaises(ValueError) as error:
            self.replay.validate_report(raw, joint_confidence=joint)
        self.assertNotIn("fixture/private/path", str(error.exception))

    def test_exact_legacy_and_opt_in_bytes(self):
        for joint in (False, True):
            doc = fixture_report(joint)
            # Exact bytes survive whitespace and LF/CRLF differences. Null
            # settle time means the finite trace did not settle, not invalid.
            doc["step_stop"]["settled_after_ms"] = None
            doc["orientation"]["ramp_stop"]["settled_after_ms"] = None
            raw = b" \t" + report_bytes(doc)
            self.assertIs(self.replay.validate_report(raw, joint_confidence=joint), raw)
            self.reject(raw, not joint)
        with self.assertRaises(ValueError):
            self.replay.validate_report(report_bytes(fixture_report()), joint_confidence=1)

    def test_reject_duplicate_noninteger_and_malformed_json(self):
        raw = report_bytes(fixture_report())
        for fake in (b"", b"[]", b"null", b"{\xff}", b"[" * 2000,
                     b'{"scope":"synthetic_pose_replay"}',
                     raw.replace(b'"schema":1', b'"schema":2,"schema":1'),
                     raw.replace(b'"samples":120', b'"samples":0,"samples":120', 1),
                     raw.replace(b'"samples":120', b'"samples":0,"samp\\u006ces":120', 1),
                     *(raw.replace(b'"raw_rms_um":3051', b'"raw_rms_um":'+number)
                       for number in (b"1e999", b"-1e999", b"1.0", b"NaN", b"Infinity", b"-Infinity"))):
            with self.subTest(case=fake[:80]):
                self.reject(fake)

    def test_size_bound_exact_and_over(self):
        raw = report_bytes(fixture_report())
        edge = raw + b" " * (self.replay.MAX_REPORT_BYTES - len(raw))
        self.assertIs(self.replay.validate_report(edge), edge)
        self.reject(edge + b" ")
        self.reject(bytearray(raw))

    def test_no_unknown_fields_or_missing_metrics_at_any_object_depth(self):
        # Walk independent fixtures, not the whitelist declaration itself.
        def all_objects(obj, path=()):
            if isinstance(obj, dict):
                yield path
                for key, value in obj.items():
                    yield from all_objects(value, path+(key,))
            elif isinstance(obj, list):
                for index, value in enumerate(obj):
                    yield from all_objects(value, path+(index,))
        for joint in (False, True):
            doc = fixture_report(joint)
            for path in all_objects(doc):
                changed = copy.deepcopy(doc)
                target = changed
                for key in path:
                    target = target[key]
                with self.subTest(path=path):
                    target["extra"] = "fixture/private/path"
                    self.reject(report_bytes(changed), joint)
                    del target["extra"]
                    del target[next(iter(target))]
                    self.reject(report_bytes(changed), joint)

    def test_reject_contradictory_types_values_and_provenance(self):
        cases = (
            (("schema",), True), (("schema",), 2), (("seed",), 7),
            (("stationary","raw_rms_um"), True), (("stationary","raw_rms_um"), -1),
            (("stationary","raw_rms_um"), 1_000_000_001),
            (("orientation","stationary","raw_rms_mdeg"), 180001),
            (("step_stop","settled_after_ms"), 17),
            (("leg_dropout","held_valid_samples"), 8), (("leg_dropout","first_expiry_age_ms"), 297),
            (("joint_confidence","runtime_wired"), True),
            (("joint_confidence","provenance_verified"), True),
            (("joint_confidence","pose_positions_overwritten"), True),
            (("joint_confidence","heuristic_state_only"), False),
            (("joint_confidence","bone_ratio_evidence"), "measured"),
            (("joint_confidence","samples",0,"fresh"), 1),
            (("joint_confidence","samples",0,"bone_ratio_verified"), True),
            (("joint_confidence","samples",0,"input"), "fixture/private/path"),
            (("joint_confidence","samples",0,"epoch"), 2),
            (("joint_confidence","samples",1,"t_ms"), 0),
            (("joint_confidence","samples",19,"residual_um"), 0),
            (("joint_confidence","samples",3,"fresh"), True),
            (("joint_confidence","samples",3,"synthetic"), False),
            (("joint_confidence","state_counts","lost"), 0),
            (("joint_confidence","residual","max_um"), 1),
            (("joint_confidence","residual","valid_samples"), 1),
            (("joint_confidence","dropout","first_loss_age_ms"), None),
            (("joint_confidence","epoch_reset","first_missing_is_lost"), False),
        )
        for path, replacement in cases:
            doc = fixture_report(True)
            target = doc
            for key in path[:-1]:
                target = target[key]
            target[path[-1]] = replacement
            with self.subTest(path=path, replacement=replacement):
                self.reject(report_bytes(doc), True)
        doc = fixture_report(True)
        doc["joint_confidence"]["samples"].append(doc["joint_confidence"]["samples"][0])
        self.reject(report_bytes(doc), True)

    def test_actual_runner_rejects_repeated_invalid_report_and_compiler_switch_injection(self):
        raw = report_bytes(fixture_report())
        fake = b'{"scope":"synthetic_pose_replay","metric":1e999,"report_path":"fixture/private/path"}'
        cases = ((raw, raw, None), (fake, fake, ValueError), (raw, raw+b" ", RuntimeError))
        for a,b,expected_error in cases:
            results = [SimpleNamespace(returncode=0, stdout=b"", stderr=b""),
                       SimpleNamespace(stdout=a), SimpleNamespace(stdout=b)]
            environment = {"CL":"/w", "_CL_":"/DTEST", "LINK":"bad", "_LINK_":"bad",
                           "INCLUDE":"compiler-include", "LIB":"compiler-lib", "PATH":"compiler-path"}
            with patch.dict(os.environ, environment), patch.object(self.replay.subprocess, "run", side_effect=results) as run:
                if expected_error is None:
                    self.assertIs(self.replay.run_replay("cl.exe"), raw)
                else:
                    with self.assertRaises(expected_error):
                        self.replay.run_replay("cl.exe")
                self.assertEqual(len(run.call_args_list), 3)
                for call in run.call_args_list:
                    env = call.kwargs["env"]
                    # Check only known injected switches and toolchain values;
                    # never echo the developer's ambient environment on failure.
                    self.assertFalse(any(key.upper() in {"CL", "_CL_", "LINK", "_LINK_"} for key in env))
                    for key in ("INCLUDE", "LIB", "PATH"):
                        self.assertEqual(env.get(key), environment[key])
                self.assertIn("/WX", run.call_args_list[0].args[0])


class JointConfidenceReplayTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec=importlib.util.spec_from_file_location("pose_replay",RUNNER)
        cls.replay=importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.replay)
        if not cls.replay.compiler(): raise unittest.SkipTest("C++17 compiler unavailable")
        # Actual wrapper entry point, compiles production math and runs each
        # executable twice, rejecting any byte difference before reporting.
        cls.default=cls.replay.run_replay()
        cls.extended=subprocess.run([sys.executable,str(RUNNER),"--joint-confidence"],
                                    capture_output=True,check=True,timeout=90).stdout

    def test_exact_independent_oracle_and_no_pose_mutation(self):
        default=json.loads(self.default)
        extended=json.loads(self.extended)
        self.assertNotIn("joint_confidence",default)
        actual=extended.pop("joint_confidence")
        self.assertEqual(extended,default)
        self.assertEqual(actual,expected_shadow())
        # The old bytes are not reformatted on the opt-in path: just one new
        # trailing member before the top-level closing brace.
        suffix=b'}\r\n' if self.default.endswith(b'}\r\n') else b'}\n'
        for document in (self.default,self.extended):
            self.assertTrue(document.endswith(suffix))
            self.assertNotIn(b'\r',document[:-len(suffix)])
            self.assertNotIn(b'\n',document[:-len(suffix)])
        self.assertTrue(self.extended.startswith(self.default[:-len(suffix)]+b',"joint_confidence":'))

    def test_deterministic_repeated_extended_and_no_implicit_opt_in(self):
        again=self.replay.run_replay(joint_confidence=True)
        self.assertEqual(again,self.extended)
        self.assertEqual(self.replay.run_replay(),self.default)
        invalid=subprocess.run([sys.executable,str(RUNNER),"--joint-confidence","extra"],capture_output=True,timeout=3)
        self.assertNotEqual(invalid.returncode,0);self.assertEqual(invalid.stdout,b"")
        with self.assertRaises(ValueError):self.replay.run_replay(joint_confidence="true")


if __name__=="__main__":
    unittest.main()
