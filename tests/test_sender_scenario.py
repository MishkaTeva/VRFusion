#!/usr/bin/env python3
"""Independent literal oracle for the reusable fixed synthetic sender scenario."""
import json
from pathlib import Path
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
CLI = ROOT / "tools" / "diagnostics" / "sender_scenario.py"
sys.path.insert(0, str(CLI.parent))
try:
    from sender_scenario import SCENARIO_NAMES, run_scenario
finally:
    sys.path.pop(0)


# Hand-calculated completion-window totals in milliseconds, not a second run
# of the adapter/scheduler. tuple = count, total duration, max duration, timeout.
# Baseline send-end schedule: 104,804,1504,2204,2904,3604 ms.
C = "video_connect"
RC, RS, RR = "renew_connect", "renew_send", "renew_recv"
W, L, S, I = "scheduled_wake_overshoot", "pre_send_lateness", "video_sendall", "send_end_interval"


def m(count, total, maximum, timeout=0):
    return {"count": count, "total_ns": total * 1_000_000, "max_ns": maximum * 1_000_000,
            "timeouts": timeout, "errors": 0, "interrupted": 0}


_BASE0 = {C: m(1,20,20), RC: m(2,20,10), RS: m(2,10,5), RR: m(2,30,15),
          W: m(3,0,0), L: m(3,0,0), S: m(3,12,4), I: m(2,1400,700)}
_BASE1 = {W: m(3,0,0), L: m(3,0,0), S: m(3,12,4), I: m(3,2100,700)}

# elapsed_ms, write_attempts, successful_writes, renewal_attempts,
# completed_renewals, first_timeout_stage, exact completion-window metrics.
_ORACLE = {
    "baseline": (3604,6,6,2,2,None, _BASE0,_BASE1),
    # Slow connection creates two back-to-back abstract writes: 1234/1238,
    # then 1504. Their tiny interval is not a hardware throughput observation.
    "slow-connect": (3604,6,6,2,2,None,
        {**_BASE0,C:m(1,1200,1200),W:m(1,0,0),L:m(3,1564,1130),I:m(2,270,266)},_BASE1),
    # The second renew reply crosses the 2s boundary, 1519 -> 2419. It belongs
    # entirely to the completion window even though the connect/send did not.
    "late-renew": (3604,6,6,2,2,None,
        {**_BASE0,RR:m(1,15,15)},
        {**_BASE1,RR:m(1,900,900),W:m(2,0,0),L:m(3,219,219),I:m(3,2100,919)}),
    # Third video send crosses the boundary, 1500 -> 2400; renew 2 is then
    # 2400 -> 2430. It is not assigned to control wait or to wake overshoot.
    "slow-video": (3604,6,6,2,2,None,
        {**_BASE0,RC:m(1,10,10),RS:m(1,5,5),RR:m(1,15,15),S:m(2,8,4),I:m(1,700,700)},
        {RC:m(1,10,10),RS:m(1,5,5),RR:m(1,15,15),W:m(2,0,0),L:m(3,230,230),S:m(4,912,900),I:m(4,2800,1596)}),
    "wake-jitter": (3604,6,6,2,2,None, _BASE0,
        {**_BASE1,W:m(3,120,120),L:m(3,120,120),I:m(3,2100,820)}),
    "renew-timeout": (2419,3,3,2,1,"renew_recv",
        {**_BASE0,RR:m(1,15,15)}, {RR:m(1,900,900,1)}),
    "video-timeout": (2400,3,2,1,1,"video_sendall",
        {**_BASE0,RC:m(1,10,10),RS:m(1,5,5),RR:m(1,15,15),S:m(2,8,4),I:m(1,700,700)},
        {S:m(1,900,900,1)}),
}


class SenderScenarioTest(unittest.TestCase):
    def test_literal_schedule_oracle_per_completion_window(self):
        self.assertEqual(set(SCENARIO_NAMES), set(_ORACLE))
        for name, row in _ORACLE.items():
            with self.subTest(name=name):
                elapsed, attempts, success, renews, completed, failure, w0, w1 = row
                r = run_scenario(name)
                self.assertEqual(r, {
                    "scenario":name,
                    "outcome":"complete" if failure is None else "aborted",
                    "scheduled_writes":6,"write_attempts":attempts,"successful_writes":success,
                    "renewal_attempts":renews,"completed_renewals":completed,
                    "elapsed_ns":elapsed * 1_000_000,
                    "window_coverage":[{"window":0,"elapsed_ns":2_000_000_000,"coverage":"full"},
                                       {"window":1,"elapsed_ns":(elapsed-2000)*1_000_000,"coverage":"partial"}],
                    "timing":{"clock_valid":True,"truncated":False,"dropped_observations":0,
                              "first_timeout_stage":failure,
                              "windows":[{"window":0,"metrics":w0},{"window":1,"metrics":w1}]},
                })

    def test_abort_does_not_invent_complete_renewal_or_successful_write_interval(self):
        renew=run_scenario("renew-timeout")
        video=run_scenario("video-timeout")
        self.assertEqual(renew["timing"]["windows"][1]["metrics"],{RR:m(1,900,900,1)})
        self.assertEqual(video["timing"]["windows"][1]["metrics"],{S:m(1,900,900,1)})
        self.assertEqual(renew["successful_writes"],3)
        self.assertEqual(video["successful_writes"],2)
        self.assertEqual(renew["completed_renewals"],1)

    def test_cli_is_exact_deterministic_and_no_runtime_endpoint_arguments(self):
        def cli(*args):
            return subprocess.run([sys.executable,"-B",str(CLI),*args],capture_output=True,timeout=10)
        first=cli(); second=cli("--scenario","all")
        self.assertEqual(first.returncode,0,first.stderr)
        self.assertEqual(first.stdout,second.stdout)
        optimized=subprocess.run([sys.executable,"-B","-O",str(CLI)],capture_output=True,timeout=10)
        self.assertEqual(optimized.returncode,0,optimized.stderr)
        self.assertEqual(first.stdout,optimized.stdout)
        self.assertEqual(json.loads(first.stdout),{"schema":"synthetic_sender_scenario_v1",
                         "scenarios":[run_scenario(n) for n in SCENARIO_NAMES]})
        single=cli("--scenario","slow-video")
        self.assertEqual(single.returncode,0,single.stderr)
        self.assertEqual(json.loads(single.stdout)["scenarios"],[run_scenario("slow-video")])
        for args in (("--host","example.invalid"),("--port","6004"),("--scenario","not-a-case"),("--scen","baseline")):
            with self.subTest(args=args):
                bad=cli(*args)
                self.assertEqual(bad.returncode,2)
                self.assertEqual(bad.stdout,b"")
        with self.assertRaises(ValueError):
            run_scenario("not-a-case")


if __name__ == "__main__":
    unittest.main(verbosity=2)
