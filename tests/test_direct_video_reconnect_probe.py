"""Offline contract tests for the manually invoked reconnect diagnostic."""
from pathlib import Path
import subprocess as sp
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools" / "diagnostics"))
import direct_video_reconnect_probe as p

SERIAL = "synthetic-usb-1"
HASH = "a" * 64
APK = "/data/app/~~synthetic==/com.vrfusion.tracker-aA==/base.apk"


def result(code=0, text="", stderr=""):
    return sp.CompletedProcess([], code, text.encode(), stderr.encode())


class FakeRunner:
    """Strict fake: no real subprocess, ADB, socket or hardware."""
    def __init__(self):
        self.calls = []
        self.serial = SERIAL
        self.user = "0"
        self.wake = "mWakefulness=Awake"
        self.pid = None
        self.path = "package:" + APK
        self.hash = HASH
        self.mapping = ""
        self.fail_remove = False
        self.fail_stop = False
        self.start_text = "Status: ok\r\nLaunchState: COLD\r\nActivity: " + p.ACTIVITY + "\r\n"
        self.bad_pid_result = None
        self.bad_port = None

    def __call__(self, args, timeout):
        self.calls.append(tuple(args))
        assert 0 < timeout <= 20
        if args == ["adb", "-d", "get-serialno"]:
            return result(text=self.serial)
        assert args[:3] == ["adb", "-s", SERIAL]
        cmd = args[3:]
        if cmd == ["shell", "am", "get-current-user"]:
            return result(text=self.user)
        if cmd == ["shell", "dumpsys", "power"]:
            return result(text=self.wake)
        if cmd == ["shell", "pidof", p.APP]:
            return self.bad_pid_result or (result(1) if self.pid is None else result(text=self.pid))
        if cmd == ["shell", "pm", "path", "--user", "0", p.APP]:
            return result(text=self.path)
        if cmd == ["shell", "sha256sum", APK]:
            return result(text=self.hash + "  " + APK)
        if cmd == ["shell", "date", "+%s.%N"]:
            return result(text="1234567890.123456789")
        if cmd == ["logcat", "-d", "-T", "1234567890.123456789", "--pid", "1234", "-s", "VideoWorker:I"]:
            return result(text=p.LISTEN)
        if cmd == ["shell", "am", "start", "-W", "--user", "0", "-n", p.ACTIVITY]:
            self.pid = "1234"
            return result(text=self.start_text)
        if cmd == ["forward", "--no-rebind", "tcp:0", "tcp:6004"]:
            self.mapping = f"{SERIAL} tcp:12345 tcp:6004"
            return result(text=self.bad_port or "12345")
        if cmd == ["forward", "--list"]:
            return result(text=self.mapping)
        if cmd == ["forward", "--remove", "tcp:12345"]:
            if self.fail_remove:
                return result(1)
            self.mapping = ""
            return result()
        if cmd == ["shell", "am", "force-stop", "--user", "0", p.APP]:
            if self.fail_stop:
                return result(1)
            self.pid = None
            return result()
        raise AssertionError(f"unexpected fake command: {cmd}")

    def mutated(self, action):
        return any(action in c for c in self.calls)


class Contract(unittest.TestCase):
    def test_rates_and_rounding(self):
        for codec in p.CODECS:
            self.assertEqual([p.params(codec, x) for x in p.RATES],
                             [(165, 8), (360, 15), (360, 23), (360, 30)])
        for codec, rate in (("av1", 60), ("h264", 0), ("hevc", 100)):
            with self.assertRaises(p.ProbeError):
                p.params(codec, rate)

    def test_fixture_partition_preserves_exact_bytes(self):
        for codec, aud in (("h264", b"\x09\xf0"), ("hevc", b"\x46\x01\x50")):
            a = b"\x00\x00\x01" + aud + b"\x00\x00\x00\x01\x67\x42"
            b = b"\x00\x00\x00\x01" + aud + b"\x00\x00\x03\x01\x12"
            self.assertEqual(p.split_fixture(a + b, codec, 2), (a, b))
            for blob, count in ((b"", 1), (b"\xff" + a, 1), (a+b, 1), (a, 2)):
                with self.assertRaises(p.ProbeError):
                    p.split_fixture(blob, codec, count)

    def test_receipt_only_fixed_fields(self):
        log = ("private user path and raw ID DO NOT EXPORT\n" + p.PEER + "\n" + p.LOSS + "\n"
               "Submitted frame #120 to SurfaceView\nSubmitted frame #240 to SurfaceView\n"
               "Video sample ms=2001 pictureNalsQueued=120 inputTimeout=0 inputTooLarge=0 "
               "decodedReady=119 coalesced=1 submitted=118 displayHz=120\n")
        r = p.parse_receipt(log)
        self.assertEqual(r["last_mark"], 240)
        self.assertTrue(p.healthy(r))
        self.assertEqual(r["samples"], [{"ms": 2001, "queued": 120, "timeouts": 0,
                                          "too_large": 0, "ready": 119, "coalesced": 1, "submitted": 118}])
        self.assertNotIn("private", str(r))
        # New decoder sample adds stale-PTS evidence without changing the existing private-safe receipt schema.
        updated = log.replace("decodedReady=119 coalesced=1 submitted=118 displayHz=120",
                              "decodedReady=121 coalesced=1 submitted=118 stalePtsDropped=2 displayHz=120")
        newer = p.parse_receipt(updated)
        self.assertEqual(newer["samples"], [{**r["samples"][0], "ready": 121}])
        self.assertNotIn("stalePtsDropped", str(newer))
        self.assertFalse(p.healthy(p.parse_receipt(log + p.TIMEOUT)))
        self.assertFalse(p.healthy(p.parse_receipt(log.replace("inputTooLarge=0", "inputTooLarge=1"))))

    def test_pass_requires_actual_sample_windows_and_rate(self):
        sample = {"ms": 2000, "queued": 120, "timeouts": 0, "too_large": 0,
                  "ready": 120, "coalesced": 0, "submitted": 120}
        before = {"peers": 1, "parser_loss": 0, "last_mark": 240, "samples": [sample],
                  "input_timeout": 0, "input_capacity": 0}
        after = dict(before, peers=2, parser_loss=1, last_mark=600, samples=[sample, sample])
        self.assertTrue(p.first_peer_ok(before, 60, 60))
        self.assertTrue(p.second_peer_ok(before, after, 60, 60))
        for rate in (50, 64, float("nan"), float("inf")):
            self.assertFalse(p.first_peer_ok(before, rate, 60))
            self.assertFalse(p.second_peer_ok(before, after, rate, 60))
        self.assertFalse(p.first_peer_ok(dict(before, samples=[]), 60, 60))
        self.assertFalse(p.second_peer_ok(before, dict(after, samples=[sample]), 60, 60))
        self.assertFalse(p.second_peer_ok(before, dict(after, last_mark=240), 60, 60))
    def test_sleep_or_ambiguous_wake_never_allows_launch(self):
        self.assertTrue(p.display_awake("  mWakefulness=Awake"))
        for state in ("", "mWakefulness=Asleep", "mWakefulness=Dreaming", "mWakefulness=Dozing",
                      "mWakefulness=Awake\nmWakefulness=Asleep", "mWakefulness=Awake\nmWakefulness=Awake"):
            fake = FakeRunner()
            fake.wake = state
            session = p.DeviceSession("adb", SERIAL, HASH, fake)
            with self.assertRaisesRegex(p.ProbeError, "DEVICE_DISPLAY_NOT_AWAKE"):
                session.start()
            self.assertFalse(fake.mutated("start"))
            self.assertEqual(session.close(), [])

    def test_strict_adb_outputs(self):
        self.assertEqual(p.apk_path("package:" + APK), APK)
        for value in ("", "package:/data/app/test/base.apk\npackage:/split.apk",
                      "package:/data/app/../../base.apk", "package:/data/app/a;whoami/base.apk",
                      "package:/data/app/a b/base.apk", "package:/data/app//base.apk"):
            with self.assertRaises(p.ProbeError):
                p.apk_path(value)
        self.assertEqual(p.port_number("12345\n"), 12345)
        for value in ("0", "1023", "65536", "12345;test", "12\n345", ""):
            with self.assertRaises(p.ProbeError):
                p.port_number(value)
        self.assertTrue(p.mapping_owned(f"{SERIAL} tcp:12345 tcp:6004", SERIAL, 12345))
        self.assertFalse(p.mapping_owned("other tcp:12345 tcp:6004", SERIAL, 12345))
        self.assertFalse(p.mapping_owned(f"{SERIAL} tcp:12345 tcp:6005", SERIAL, 12345))
        self.assertFalse(p.mapping_owned(f"{SERIAL} tcp:12345 tcp:6004\nother tcp:12345 tcp:6004", SERIAL, 12345))

    def test_selection_validation_before_call(self):
        for serial, digest in (("", HASH), ("1.2.3.4:5555", HASH), ("bad;cmd", HASH),
                               (SERIAL, "wrong")):
            fake = FakeRunner()
            with self.assertRaises(p.ProbeError):
                p.DeviceSession("adb", serial, digest, fake)
            self.assertEqual(fake.calls, [])

    def test_preflight_fails_closed(self):
        for field, value in (("serial", "other"), ("user", "10"), ("pid", "1234"),
                             ("hash", "b"*64), ("path", "package:/data/app/a;cmd/base.apk"),
                             ("bad_pid_result", result(1, stderr="device offline"))):
            fake = FakeRunner()
            setattr(fake, field, value)
            session = p.DeviceSession("adb", SERIAL, HASH, fake)
            with self.assertRaises(p.ProbeError):
                session.start()
            self.assertFalse(fake.mutated("start"))
            self.assertEqual(session.close(), [])
            self.assertFalse(fake.mutated("force-stop"))

    def open_session(self):
        fake = FakeRunner()
        session = p.DeviceSession("adb", SERIAL, HASH, fake)
        session.start()
        self.assertEqual(session.logs(), p.LISTEN)
        self.assertEqual(session.open_forward(), 12345)
        return fake, session

    def test_exact_owned_cleanup(self):
        fake, session = self.open_session()
        self.assertEqual(session.close(), [])
        self.assertEqual(fake.mapping, "")
        self.assertIsNone(fake.pid)
        self.assertTrue(fake.mutated("--remove"))
        self.assertTrue(fake.mutated("force-stop"))

    def test_foreign_replacements_never_stopped(self):
        fake, session = self.open_session()
        fake.pid = "1235"
        fake.mapping = "other tcp:12345 tcp:6004"
        self.assertEqual(session.close(), ["FORWARD_CLEANUP_UNVERIFIED", "APP_CLEANUP_UNVERIFIED"])
        self.assertFalse(fake.mutated("--remove"))
        self.assertFalse(fake.mutated("force-stop"))

    def test_forward_failure_does_not_skip_app_cleanup(self):
        fake, session = self.open_session()
        fake.fail_remove = True
        self.assertEqual(session.close(), ["FORWARD_CLEANUP_UNVERIFIED"])
        self.assertIsNone(fake.pid)
        self.assertTrue(fake.mutated("force-stop"))

    def test_unknown_dynamic_port_not_guessed(self):
        fake = FakeRunner()
        fake.bad_port = "unavailable"
        session = p.DeviceSession("adb", SERIAL, HASH, fake)
        session.start()
        with self.assertRaises(p.ProbeError):
            session.open_forward()
        self.assertEqual(session.close(), ["FORWARD_ID_UNKNOWN"])
        self.assertFalse(fake.mutated("--remove"))
        self.assertTrue(fake.mutated("force-stop"))

    def test_uncertain_start_never_force_stops(self):
        fake = FakeRunner()
        fake.start_text = "Status: ok\nWarning: Activity already running"
        session = p.DeviceSession("adb", SERIAL, HASH, fake)
        with self.assertRaises(p.ProbeError):
            session.start()
        self.assertEqual(session.close(), ["APP_PID_UNKNOWN"])
        self.assertFalse(fake.mutated("force-stop"))

    def test_send_deadline_is_whole_peer(self):
        now = [0.0]
        class Sock:
            def settimeout(self, value):
                self.assertion = 0 < value <= 3
                if not self.assertion:
                    raise AssertionError("bad timeout")
            def sendall(self, _):
                now[0] += 3.0
        with patch.object(p.time, "monotonic", side_effect=lambda: now[0]), \
             patch.object(p.time, "sleep", side_effect=lambda delta: now.__setitem__(0, now[0] + delta)):
            with self.assertRaisesRegex(p.ProbeError, "SEND_DEADLINE"):
                p.send_frames(Sock(), [b"a"] * 10, 60)


if __name__ == "__main__":
    unittest.main()
