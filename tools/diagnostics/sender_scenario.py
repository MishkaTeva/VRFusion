#!/usr/bin/env python3
"""Deterministic synthetic sender schedule, not a network or hardware test.

Six deliberately sparse abstract writes straddle the timing helper's windows.
No bytes, sockets, real sleeping, wall-clock time, or receiver are modeled.
"""
from dataclasses import dataclass
import argparse
import json

if __package__:
    from .sender_timing import SenderTiming, WINDOW_NS, MAX_WINDOWS
else:
    from sender_timing import SenderTiming, WINDOW_NS, MAX_WINDOWS

MS = 1_000_000
DEADLINES_MS = (100, 800, 1500, 2200, 2900, 3600)


@dataclass(frozen=True)
class _Scenario:
    video_connect_ms: int = 20
    later_renew_recv_ms: int = 15
    third_video_send_ms: int = 4
    fourth_wake_overshoot_ms: int = 0
    timeout_phase: str | None = None


_SCENARIOS = {
    "baseline": _Scenario(),
    "slow-connect": _Scenario(video_connect_ms=1200),
    "late-renew": _Scenario(later_renew_recv_ms=900),
    "slow-video": _Scenario(third_video_send_ms=900),
    "wake-jitter": _Scenario(fourth_wake_overshoot_ms=120),
    "renew-timeout": _Scenario(later_renew_recv_ms=900, timeout_phase="renew_recv"),
    "video-timeout": _Scenario(third_video_send_ms=900, timeout_phase="video_sendall"),
}
SCENARIO_NAMES = tuple(_SCENARIOS)


class _Clock:
    def __init__(self):
        self.now = 0

    def __call__(self):
        return self.now

    def advance(self, ns):
        self.now += ns


def run_scenario(name):
    """Return fixed synthetic schedule evidence only; no runtime configuration."""
    if type(name) is not str or name not in _SCENARIOS:
        raise ValueError("unknown synthetic scenario")
    scenario = _SCENARIOS[name]
    clock = _Clock()
    timing = SenderTiming(clock)
    send_attempts = successful_writes = 0
    renew_attempts = completed_renewals = 0
    previous_end = None
    aborted = False

    def operation(phase, duration_ms, timeout=False):
        def fake_operation():
            clock.advance(duration_ms * MS)
            if timeout:
                raise TimeoutError()
        timing.measure(phase, fake_operation)

    try:
        operation("video_connect", scenario.video_connect_ms)
        for index, deadline_ms in enumerate(DEADLINES_MS):
            if index in (0, 3):
                renew_attempts += 1
                operation("renew_connect", 10)
                operation("renew_send", 5)
                operation("renew_recv", 15 if index == 0 else scenario.later_renew_recv_ms,
                          timeout=index == 3 and scenario.timeout_phase == "renew_recv")
                completed_renewals += 1
            # Absolute fake deadlines deliberately remain fixed when a prior
            # operation was late. This models attribution, not sender policy.
            deadline = deadline_ms * MS
            if clock.now < deadline:
                overshoot = scenario.fourth_wake_overshoot_ms * MS if index == 3 else 0
                clock.advance(deadline - clock.now + overshoot)
                timing.note("scheduled_wake_overshoot", clock.now - deadline, clock.now)
            timing.note("pre_send_lateness", max(0, clock.now - deadline), clock.now)
            send_attempts += 1
            operation("video_sendall", scenario.third_video_send_ms if index == 2 else 4,
                      timeout=index == 2 and scenario.timeout_phase == "video_sendall")
            successful_writes += 1
            if previous_end is not None:
                timing.note("send_end_interval", clock.now - previous_end, clock.now)
            previous_end = clock.now
    except TimeoutError:
        # Do not simulate additional sends, renewals, or output after a failed
        # operation. A failed write is an attempt, not a successful interval.
        aborted = True

    aggregate = timing.summary()
    if not aggregate["clock_valid"] or aggregate["truncated"]:
        raise RuntimeError("synthetic schedule exceeded observation bounds")
    if aborted != (aggregate["first_timeout_stage"] is not None):
        raise RuntimeError("synthetic outcome disagrees with observer")
    # Coverage describes elapsed fake host time, not receiver activity or an
    # AU/decoder tail. A completion on a window boundary can create an observed
    # next window with zero elapsed coverage; report that as partial, not full.
    indices = set(range(min(MAX_WINDOWS, (clock.now + WINDOW_NS - 1) // WINDOW_NS)))
    indices.update(window["window"] for window in aggregate["windows"])
    coverage = []
    for index in sorted(indices):
        duration = min(WINDOW_NS, max(0, clock.now - index * WINDOW_NS))
        coverage.append({"window": index, "elapsed_ns": duration,
                         "coverage": "full" if duration == WINDOW_NS else "partial"})
    return {
        "scenario": name,
        "outcome": "aborted" if aborted else "complete",
        "scheduled_writes": len(DEADLINES_MS),
        "write_attempts": send_attempts,
        "successful_writes": successful_writes,
        "renewal_attempts": renew_attempts,
        "completed_renewals": completed_renewals,
        "elapsed_ns": clock.now,
        "window_coverage": coverage,
        "timing": aggregate,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--scenario", choices=("all", *SCENARIO_NAMES), default="all")
    args = parser.parse_args(argv)
    cases = SCENARIO_NAMES if args.scenario == "all" else (args.scenario,)
    print(json.dumps({"schema": "synthetic_sender_scenario_v1",
                      "scenarios": [run_scenario(name) for name in cases]},
                     sort_keys=True, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
