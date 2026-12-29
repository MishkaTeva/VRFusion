"""Bounded host-clock attribution for an explicitly run synthetic test sender.

No networking, sleeping, retrying, logging, or sender policy is implemented here.
Use one instance per test run, only on the sender thread. All reported timings
are operation durations or host scheduling observations, not delivery latency.
"""
import time

WINDOW_NS = 2_000_000_000
MAX_WINDOWS = 8
MAX_DURATION_NS = WINDOW_NS * MAX_WINDOWS
MAX_SAMPLES_PER_METRIC = 4096
MAX_DROPPED = (1 << 31) - 1
MAX_CLOCK_NS = (1 << 63) - 1
PHASES = ("renew_connect", "renew_send", "renew_recv", "video_connect", "video_sendall")
OBSERVATIONS = ("scheduled_wake_overshoot", "pre_send_lateness", "send_end_interval")


class SenderTiming:
    def __init__(self, clock_ns=time.perf_counter_ns):
        self._clock_ns = clock_ns
        self._clock_valid = True
        self._last = None
        self._origin = self._read_clock()
        self._windows = {}
        self._dropped = 0
        self._first_timeout = None

    def _drop(self):
        self._dropped = min(MAX_DROPPED, self._dropped + 1)

    def _stamp(self, value):
        if not self._clock_valid:
            return None
        if (type(value) is not int or not 0 <= value <= MAX_CLOCK_NS
                or (self._last is not None and value < self._last)):
            self._clock_valid = False
            return None
        self._last = value
        return value

    def _read_clock(self):
        if not self._clock_valid:
            return None
        try:
            return self._stamp(self._clock_ns())
        except Exception:
            self._clock_valid = False
            return None

    def _record(self, name, duration_ns, completed_ns, outcome):
        completed_ns = self._stamp(completed_ns)
        if completed_ns is None or self._origin is None:
            self._drop()
            return
        index = (completed_ns - self._origin) // WINDOW_NS
        # A long operation crossing the boundary belongs to its completion
        # window. Never silently clamp a duration or fabricate a partial sample.
        if (not 0 <= index < MAX_WINDOWS or type(duration_ns) is not int
                or not 0 <= duration_ns <= MAX_DURATION_NS
                or duration_ns > completed_ns - self._origin):
            self._drop()
            return
        metric = self._windows.setdefault(index, {}).setdefault(name, [0, 0, 0, 0, 0, 0])
        if metric[0] == MAX_SAMPLES_PER_METRIC:
            self._drop()
            return
        metric[0] += 1
        metric[1] += duration_ns
        metric[2] = max(metric[2], duration_ns)
        metric[3] += int(outcome == "timeout")
        metric[4] += int(outcome == "error")
        metric[5] += int(outcome == "interrupted")

    def _complete(self, stage, started, outcome):
        end = self._read_clock()
        duration = end - started if end is not None and started is not None else None
        self._record(stage, duration, end, outcome)

    def measure(self, stage, operation):
        """Call an already-authorized operation exactly once, return or raise unchanged.

        Timeout stage is retained independently of valid clock evidence. Generic
        errors and BaseException interruptions are counted separately; no exception
        strings, attributes, results, or operation arguments are recorded.
        """
        if type(stage) is not str or stage not in PHASES:
            raise ValueError("unknown sender phase")
        started = self._read_clock()
        try:
            result = operation()
        except BaseException as original:
            if isinstance(original, TimeoutError):
                if self._first_timeout is None:
                    self._first_timeout = stage
                outcome = "timeout"
            else:
                outcome = "error" if isinstance(original, Exception) else "interrupted"
            # Even a failing observer must not mask the caller's original
            # exception or cancellation.
            try:
                self._complete(stage, started, outcome)
            except BaseException:
                self._clock_valid = False
                self._drop()
            raise
        self._complete(stage, started, "ok")
        return result

    def note(self, metric, duration_ns, completed_ns):
        """Record a caller-computed scheduling observation on the same host clock.

        Only the three fixed scheduling metrics are accepted. Use max(0, now -
        deadline) for lateness and wake overshoot; do not record wake overshoot
        when no sleep was attempted. Send-end intervals are separate from writes.
        """
        if type(metric) is not str or metric not in OBSERVATIONS:
            raise ValueError("unknown sender observation")
        self._record(metric, duration_ns, completed_ns, "ok")

    def summary(self):
        """Return a detached bounded snapshot. Invalid clock hides all timings.

        Window indexes are relative to construction; totals may exceed window
        length (e.g. accumulated deadline lateness). Unobserved phases are
        absent, not zero. A completion outside the horizon or numeric/sample
        bounds increments a saturating drop count and sets truncated.
        """
        windows = []
        if self._clock_valid:
            for index, values in sorted(self._windows.items()):
                windows.append({
                    "window": index,
                    "metrics": {name: {
                        "count": v[0], "total_ns": v[1], "max_ns": v[2],
                        "timeouts": v[3], "errors": v[4], "interrupted": v[5],
                    } for name, v in sorted(values.items())},
                })
        return {
            "clock_valid": self._clock_valid,
            "truncated": self._dropped != 0,
            "dropped_observations": self._dropped,
            "first_timeout_stage": self._first_timeout,
            "windows": windows,
        }
