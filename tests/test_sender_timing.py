#!/usr/bin/env python3
"""Pure deterministic synthetic sender-call attribution tests; no sockets."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools" / "diagnostics"))
try:
    from sender_timing import (SenderTiming, WINDOW_NS, MAX_WINDOWS, MAX_DURATION_NS,
                               MAX_SAMPLES_PER_METRIC, MAX_CLOCK_NS, MAX_DROPPED, PHASES)
finally:
    sys.path.pop(0)


class FakeClock:
    def __init__(self, start=0):
        self.now = start

    def __call__(self):
        return self.now

    def advance(self, ns, result=None):
        self.now += ns
        return result


def total(report, metric, field):
    return sum(window["metrics"].get(metric, {}).get(field, 0) for window in report["windows"])


def synthetic_sender(control_delay=0, video_delay=0):
    """Same sequence as a test-only sender, with fake operations."""
    f = FakeClock()
    timing = SenderTiming(f)
    origin = f.now
    last = None
    cadence = 16_666_666
    for i in range(12):
        if i % 6 == 0:
            timing.measure("renew_connect", lambda: f.advance(1_000_000))
            timing.measure("renew_send", lambda: f.advance(1_000_000))
            timing.measure("renew_recv", lambda: f.advance(control_delay))
        deadline = origin + i * cadence
        if f.now < deadline:
            f.advance(deadline - f.now)
            timing.note("scheduled_wake_overshoot", max(0, f.now - deadline), f.now)
        timing.note("pre_send_lateness", max(0, f.now - deadline), f.now)
        timing.measure("video_sendall", lambda: f.advance(video_delay))
        if last is not None:
            timing.note("send_end_interval", f.now - last, f.now)
        last = f.now
    return timing.summary()


class SenderTimingTest(unittest.TestCase):
    def test_baseline_and_distinct_phases(self):
        r = synthetic_sender()
        self.assertTrue(r["clock_valid"])
        self.assertFalse(r["truncated"])
        self.assertEqual(total(r, "renew_recv", "count"), 2)
        self.assertEqual(total(r, "video_sendall", "count"), 12)
        self.assertEqual(total(r, "send_end_interval", "count"), 11)
        self.assertEqual(total(r, "renew_recv", "total_ns"), 0)
        self.assertEqual(total(r, "video_sendall", "total_ns"), 0)
        self.assertIsNone(r["first_timeout_stage"])
        self.assertNotIn("video_connect", r["windows"][0]["metrics"])

    def test_control_delay_attributed(self):
        r = synthetic_sender(control_delay=100_000_000)
        self.assertEqual(total(r, "renew_recv", "total_ns"), 200_000_000)
        self.assertEqual(total(r, "renew_recv", "max_ns"), 100_000_000)
        self.assertEqual(total(r, "video_sendall", "total_ns"), 0)
        self.assertGreater(total(r, "pre_send_lateness", "total_ns"), 0)

    def test_video_delay_attributed(self):
        r = synthetic_sender(video_delay=50_000_000)
        self.assertEqual(total(r, "video_sendall", "total_ns"), 600_000_000)
        self.assertEqual(total(r, "renew_recv", "total_ns"), 0)
        self.assertGreater(total(r, "pre_send_lateness", "total_ns"), 0)
        self.assertEqual(total(r, "scheduled_wake_overshoot", "count"), 0)

    def test_wakeup_overshoot_and_intervals(self):
        f = FakeClock()
        t = SenderTiming(f)
        f.advance(123)
        t.note("scheduled_wake_overshoot", 23, f.now)
        t.note("pre_send_lateness", 23, f.now)
        f.advance(77)
        t.note("send_end_interval", 77, f.now)
        r = t.summary()
        self.assertEqual(total(r, "scheduled_wake_overshoot", "max_ns"), 23)
        self.assertEqual(total(r, "pre_send_lateness", "max_ns"), 23)
        self.assertEqual(total(r, "send_end_interval", "max_ns"), 77)

    def test_operation_exact_once_result_identity(self):
        f = FakeClock()
        t = SenderTiming(f)
        marker = object()
        calls = []
        def op():
            calls.append(1)
            return f.advance(10, marker)
        self.assertIs(t.measure("renew_connect", op), marker)
        self.assertEqual(calls, [1])
        self.assertEqual(total(t.summary(), "renew_connect", "total_ns"), 10)

    def test_timeout_each_stage_and_identity(self):
        for stage in PHASES:
            with self.subTest(stage=stage):
                f = FakeClock()
                t = SenderTiming(f)
                failure = TimeoutError("not a diagnostic string")
                def op():
                    f.advance(300)
                    raise failure
                with self.assertRaises(TimeoutError) as cm:
                    t.measure(stage, op)
                self.assertIs(cm.exception, failure)
                r = t.summary()
                self.assertEqual(r["first_timeout_stage"], stage)
                self.assertEqual(total(r, stage, "timeouts"), 1)
                self.assertEqual(total(r, stage, "total_ns"), 300)
                self.assertNotIn("not a diagnostic string", repr(r))

    def test_first_timeout_preserved_and_errors_distinguished(self):
        f = FakeClock()
        t = SenderTiming(f)
        for stage, error in (("renew_recv", TimeoutError()), ("video_sendall", TimeoutError()),
                             ("renew_connect", OSError()), ("renew_send", KeyboardInterrupt())):
            def op():
                f.advance(1)
                raise error
            with self.assertRaises(type(error)) as cm:
                t.measure(stage, op)
            self.assertIs(cm.exception, error)
        r = t.summary()
        self.assertEqual(r["first_timeout_stage"], "renew_recv")
        self.assertEqual(total(r, "video_sendall", "timeouts"), 1)
        self.assertEqual(total(r, "renew_connect", "errors"), 1)
        self.assertEqual(total(r, "renew_send", "interrupted"), 1)

    def test_clock_exception_does_not_skip_operation(self):
        def bad_clock():
            raise RuntimeError("clock unavailable")
        t = SenderTiming(bad_clock)
        marker = object()
        self.assertIs(t.measure("video_sendall", lambda: marker), marker)
        failure = TimeoutError()
        def op():
            raise failure
        with self.assertRaises(TimeoutError) as cm:
            t.measure("renew_recv", op)
        self.assertIs(cm.exception, failure)
        r = t.summary()
        self.assertFalse(r["clock_valid"])
        self.assertEqual(r["first_timeout_stage"], "renew_recv")
        self.assertEqual(r["windows"], [])
        self.assertEqual(r["dropped_observations"], 2)

    def test_clock_failure_after_success_preserves_return(self):
        f = FakeClock()
        reads = 0
        def clock():
            nonlocal reads
            reads += 1
            if reads == 3:
                raise RuntimeError("completion clock failed")
            return f()
        t = SenderTiming(clock)
        marker = object()
        self.assertIs(t.measure("video_sendall", lambda: marker), marker)
        self.assertFalse(t.summary()["clock_valid"])

    def test_observer_interruption_does_not_mask_original(self):
        f = FakeClock()
        reads = 0
        def clock():
            nonlocal reads
            reads += 1
            if reads == 3:
                raise KeyboardInterrupt()
            return f()
        t = SenderTiming(clock)
        failure = OSError()
        def op():
            raise failure
        with self.assertRaises(OSError) as cm:
            t.measure("video_connect", op)
        self.assertIs(cm.exception, failure)
        self.assertFalse(t.summary()["clock_valid"])

    def test_completion_bucket_and_horizon_boundary(self):
        f = FakeClock()
        t = SenderTiming(f)
        f.advance(WINDOW_NS - 1)
        t.note("pre_send_lateness", 4, f.now)
        t.measure("video_sendall", lambda: f.advance(1))
        f.advance(MAX_WINDOWS * WINDOW_NS - f.now)
        t.note("pre_send_lateness", 4, f.now)
        r = t.summary()
        self.assertEqual([x["window"] for x in r["windows"]], [0, 1])
        self.assertEqual(r["windows"][1]["metrics"]["video_sendall"]["total_ns"], 1)
        self.assertEqual(r["dropped_observations"], 1)
        self.assertTrue(r["truncated"])

    def test_sample_and_numeric_bounds(self):
        f = FakeClock()
        t = SenderTiming(f)
        f.advance(WINDOW_NS - 1)
        for _ in range(MAX_SAMPLES_PER_METRIC + 1):
            t.note("pre_send_lateness", WINDOW_NS - 1, f.now)
        for invalid in (-1, True, 1.5, MAX_DURATION_NS + 1, f.now + 1):
            t.note("pre_send_lateness", invalid, f.now)
        r = t.summary()
        self.assertEqual(total(r, "pre_send_lateness", "count"), MAX_SAMPLES_PER_METRIC)
        self.assertEqual(total(r, "pre_send_lateness", "total_ns"), MAX_SAMPLES_PER_METRIC * (WINDOW_NS-1))
        self.assertEqual(r["dropped_observations"], 6)
        self.assertTrue(r["clock_valid"])

    def test_dropped_counter_saturates(self):
        f = FakeClock()
        t = SenderTiming(f)
        t._dropped = MAX_DROPPED - 1
        t.note("send_end_interval", -1, f.now)
        t.note("send_end_interval", -1, f.now)
        self.assertEqual(t.summary()["dropped_observations"], MAX_DROPPED)

    def test_clock_invalid_is_terminal(self):
        f = FakeClock()
        t = SenderTiming(f)
        f.advance(10)
        t.note("pre_send_lateness", 3, f.now)
        t.note("pre_send_lateness", 1, 9)
        t.note("pre_send_lateness", 2, 11)
        r = t.summary()
        self.assertFalse(r["clock_valid"])
        self.assertEqual(r["windows"], [])
        self.assertEqual(r["dropped_observations"], 2)
        for invalid in (False, -1, MAX_CLOCK_NS + 1):
            invalid_t = SenderTiming(lambda: invalid)
            self.assertFalse(invalid_t.summary()["clock_valid"])

    def test_snapshot_detached_and_unknown_metrics(self):
        f = FakeClock()
        t = SenderTiming(f)
        f.advance(10)
        t.note("pre_send_lateness", 10, f.now)
        snapshot = t.summary()
        snapshot["windows"][0]["metrics"]["pre_send_lateness"]["count"] = 99
        self.assertEqual(total(t.summary(), "pre_send_lateness", "count"), 1)
        with self.assertRaises(ValueError):
            t.note("video_sendall", 0, f.now)
        with self.assertRaises(ValueError):
            t.measure("arbitrary", lambda: self.fail("unexpected call"))
        class StageSubclass(str):
            pass
        with self.assertRaises(ValueError):
            t.measure(StageSubclass("video_sendall"), lambda: self.fail("unexpected call"))


if __name__ == "__main__":
    unittest.main()
