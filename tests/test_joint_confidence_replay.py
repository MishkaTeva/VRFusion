#!/usr/bin/env python3
"""Independent analytic oracle for the actual opt-in synthetic replay entry point."""
from collections import Counter
from fractions import Fraction
import importlib.util
import json
import math
from pathlib import Path
import subprocess
import sys
import unittest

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
