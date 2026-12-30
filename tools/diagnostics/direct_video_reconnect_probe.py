"""Opt-in single USB Android direct-video recovery diagnostic (no install).

Generates a solid-color NVENC stream, starts only the selected idle VRFusion
app, injects a bounded oversized Annex-B NAL, checks exact old-socket EOF and
fresh-peer Surface submission markers, then closes owned resources. It never
reads device media or prints device identities, paths or unfiltered logs.
"""
from __future__ import annotations

import argparse
import json
import math
from pathlib import Path
import re
import socket
import subprocess as sp
import time

APP = "com.vrfusion.tracker"
ACTIVITY = APP + "/.MainActivity"
VIDEO_PORT = 6004
RATES = (30, 60, 90, 120)
CODECS = ("h264", "hevc")
MARK = re.compile(r"Submitted frame #(\d{1,9}) to SurfaceView")
SAMPLE = re.compile(r"Video sample ms=(\d{1,9}) pictureNalsQueued=(\d{1,9}) "
                    r"inputTimeout=(\d{1,9}) inputTooLarge=(\d{1,9}) "
                    r"decodedReady=(\d{1,9}) coalesced=(\d{1,9}) submitted=(\d{1,9})")
SAMPLE_KEYS = ("ms", "queued", "timeouts", "too_large", "ready", "coalesced", "submitted")
LOSS = "Video peer retired after decoder discontinuity: direct NAL parser loss"
TIMEOUT = "Video peer retired after decoder discontinuity: direct NAL input timeout"
CAPACITY = "Video peer retired after decoder discontinuity: direct NAL input capacity"
PEER = "Video stream connected"
LISTEN = "TCP Video Server listening on port 6004"
MAX_STREAM = 16 * 1024 * 1024


class ProbeError(RuntimeError):
    """Only constant, public reason codes may be emitted from this probe."""


def require(condition, reason):
    if not condition:
        raise ProbeError(reason)


def params(codec, rate):
    require(codec in CODECS and rate in RATES, "INVALID_CODEC_RATE")
    return (165 if rate == 30 else 360), (rate + 2) // 4


def split_fixture(data, codec, count):
    require(codec in CODECS and 1 <= count <= 360 and 0 < len(data) <= MAX_STREAM,
            "INVALID_FIXTURE")
    prefix = rb"\x00\x00(?:\x00)?\x01"
    aud = rb"\x09" if codec == "h264" else rb"\x46\x01"
    starts = [m.start() for m in re.finditer(prefix + aud, data)]
    require(len(starts) == count and starts[0] == 0, "FIXTURE_AUD_COUNT")
    return tuple(data[a:b] for a, b in zip(starts, starts[1:] + [len(data)]))


def parse_receipt(log):
    # Only numeric fields and fixed marker counts enter the result.
    return {"last_mark": max((int(x) for x in MARK.findall(log)), default=0),
            "peers": log.count(PEER), "parser_loss": log.count(LOSS),
            "input_timeout": log.count(TIMEOUT), "input_capacity": log.count(CAPACITY),
            "samples": [dict(zip(SAMPLE_KEYS, map(int, m.groups()))) for m in SAMPLE.finditer(log)]}


def healthy(receipt):
    return (receipt["input_timeout"] == 0 and receipt["input_capacity"] == 0
            and all(s["timeouts"] == 0 and s["too_large"] == 0 for s in receipt["samples"]))


def rate_close(observed, expected):
    return math.isfinite(observed) and abs(observed - expected) <= expected * 0.05


def first_peer_ok(receipt, send_rate, nominal):
    return (rate_close(send_rate, nominal) and healthy(receipt) and receipt["peers"] == 1
            and receipt["parser_loss"] == 0 and receipt["last_mark"] >= 120
            and bool(receipt["samples"]))


def second_peer_ok(before, after, send_rate, nominal):
    return (rate_close(send_rate, nominal) and healthy(after) and after["peers"] == 2
            and after["parser_loss"] == 1 and after["last_mark"] >= before["last_mark"] + 120
            and len(after["samples"]) > len(before["samples"]))

def apk_path(answer):
    rows = answer.splitlines()
    require(len(rows) == 1, "APK_PATH_AMBIGUOUS")
    match = re.fullmatch(r"package:(/data/app/[A-Za-z0-9._~+\-/=]+/base\.apk)", rows[0])
    require(match is not None, "APK_PATH_UNSAFE")
    path = match[1]
    require(all(x not in ("", ".", "..") for x in path.split("/")[1:]), "APK_PATH_UNSAFE")
    return path


def display_awake(answer):
    # Only the single framework wakefulness value is evidence. Dreaming,
    # dozing, asleep, missing or contradictory values never authorize launch.
    values = re.findall(r"(?m)^\s*mWakefulness=([A-Za-z]+)\s*$", answer)
    return values == ["Awake"]

def port_number(answer):
    require(re.fullmatch(r"[0-9]{1,5}", answer.strip()) is not None, "FORWARD_PORT_INVALID")
    number = int(answer.strip())
    require(1024 <= number <= 65535, "FORWARD_PORT_INVALID")
    return number


def mapping_owned(answer, device, port):
    matches = [line.split() for line in answer.splitlines()
               if len(line.split()) >= 2 and line.split()[1] == f"tcp:{port}"]
    return matches == [[device, f"tcp:{port}", f"tcp:{VIDEO_PORT}"]]


def run_proc(args, timeout):
    try:
        return sp.run(args, stdout=sp.PIPE, stderr=sp.PIPE, timeout=timeout, check=False)
    except (OSError, sp.TimeoutExpired):
        raise ProbeError("SUBPROCESS_UNAVAILABLE_OR_TIMEOUT") from None


def checked(result, reason):
    require(result.returncode == 0, reason)
    return result.stdout.decode("utf-8", errors="replace").replace("\r\n", "\n").strip()


class DeviceSession:
    def __init__(self, adb, serial, expected_hash, runner=run_proc):
        require(re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", serial) is not None, "REQUIRE_EXPLICIT_USB_ID")
        require(re.fullmatch(r"[0-9a-f]{64}", expected_hash) is not None, "INVALID_EXPECTED_APK_SHA")
        self.adb, self.serial, self.expected_hash = str(adb), serial, expected_hash
        self.runner, self.pid, self.port = runner, None, None
        self.started_log_time = None
        self.launch_attempted = False
        self.forward_attempted = False
        self.cleanup_errors = []

    def call(self, *args, timeout=15):
        return self.runner([self.adb, "-s", self.serial, *args], timeout)

    def text(self, *args, timeout=15, reason="ADB_COMMAND_FAILED"):
        return checked(self.call(*args, timeout=timeout), reason)

    def identity(self):
        # Read-only cross-check: ADB itself must recognize this exact selected
        # serial as the sole USB transport. Never silently choose another route.
        observed = checked(self.runner([self.adb, "-d", "get-serialno"], 5), "USB_NOT_UNAMBIGUOUS")
        require(observed == self.serial, "USB_SELECTION_MISMATCH")
        require(self.text("shell", "am", "get-current-user", timeout=5) == "0", "NOT_PRIMARY_USER")

    def current_pid(self):
        r = self.call("shell", "pidof", APP, timeout=5)
        if r.returncode == 1 and not r.stdout.strip() and not r.stderr.strip():
            return None
        pid = checked(r, "APP_PROCESS_UNKNOWN")
        require(re.fullmatch(r"[1-9][0-9]{0,8}", pid) is not None, "APP_PROCESS_AMBIGUOUS")
        return pid

    def require_awake(self):
        require(display_awake(self.text("shell", "dumpsys", "power", timeout=5)),
                "DEVICE_DISPLAY_NOT_AWAKE")

    def preflight(self):
        self.identity()
        self.require_awake()
        require(self.current_pid() is None, "APP_ALREADY_ACTIVE")
        path = apk_path(self.text("shell", "pm", "path", "--user", "0", APP, timeout=5))
        actual = self.text("shell", "sha256sum", path, timeout=10).split()
        require(len(actual) == 2 and actual[0] == self.expected_hash and actual[1] == path,
                "INSTALLED_APK_MISMATCH")

    def start(self):
        self.preflight()
        stamp = self.text("shell", "date", "+%s.%N", timeout=5)
        require(re.fullmatch(r"[0-9]{1,12}\.[0-9]{9}", stamp) is not None, "DEVICE_LOG_TIME_UNKNOWN")
        self.started_log_time = stamp
        self.require_awake()
        self.launch_attempted = True
        result = self.text("shell", "am", "start", "-W", "--user", "0", "-n", ACTIVITY,
                           timeout=20, reason="ACTIVITY_START_FAILED")
        require(re.search(r"^Status: ok$", result, re.M) is not None
                and re.search(r"^Activity: " + re.escape(ACTIVITY) + r"$", result, re.M) is not None
                and not re.search(r"Warning:|LaunchState: (?!COLD$)", result, re.M), "ACTIVITY_START_UNCERTAIN")
        self.pid = self.current_pid()
        require(self.pid is not None, "APP_PID_UNAVAILABLE")

    def logs(self):
        require(self.pid is not None and self.current_pid() == self.pid, "APP_OWNERSHIP_CHANGED")
        require(self.started_log_time is not None, "DEVICE_LOG_TIME_UNKNOWN")
        return self.text("logcat", "-d", "-T", self.started_log_time, "--pid", self.pid,
                         "-s", "VideoWorker:I", timeout=5)

    def open_forward(self):
        self.identity()
        require(self.pid is not None and self.current_pid() == self.pid, "APP_OWNERSHIP_CHANGED")
        self.forward_attempted = True
        self.port = port_number(self.text("forward", "--no-rebind", "tcp:0", f"tcp:{VIDEO_PORT}", timeout=5))
        require(mapping_owned(self.text("forward", "--list", timeout=5), self.serial, self.port),
                "FORWARD_OWNERSHIP_UNCERTAIN")
        return self.port

    def close(self):
        # Cleanup legs are independent. If the device/port/PID changed, leave
        # them untouched and report the uncertain cleanup rather than guessing.
        if self.port is not None:
            try:
                self.identity()
                listing = self.text("forward", "--list", timeout=5)
                if mapping_owned(listing, self.serial, self.port):
                    self.text("forward", "--remove", f"tcp:{self.port}", timeout=5)
                    listing = self.text("forward", "--list", timeout=5)
                    require(not any(len(row.split()) >= 2 and row.split()[1] == f"tcp:{self.port}"
                                    for row in listing.splitlines()), "FORWARD_REMOVE_UNVERIFIED")
                else:
                    require(not any(len(row.split()) >= 2 and row.split()[1] == f"tcp:{self.port}"
                                    for row in listing.splitlines()), "FORWARD_OWNERSHIP_CHANGED")
            except ProbeError:
                self.cleanup_errors.append("FORWARD_CLEANUP_UNVERIFIED")
        elif self.forward_attempted:
            self.cleanup_errors.append("FORWARD_ID_UNKNOWN")
        if self.pid is not None:
            try:
                self.identity()
                current = self.current_pid()
                if current is not None:
                    require(current == self.pid, "APP_OWNERSHIP_CHANGED")
                    self.text("shell", "am", "force-stop", "--user", "0", APP, timeout=5)
                    require(self.current_pid() is None, "APP_STOP_UNVERIFIED")
            except ProbeError:
                self.cleanup_errors.append("APP_CLEANUP_UNVERIFIED")
        elif self.launch_attempted:
            self.cleanup_errors.append("APP_PID_UNKNOWN")
        return self.cleanup_errors


def wait_for(session, predicate, seconds=6):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        log = session.logs()
        if predicate(log):
            return log
        time.sleep(0.20)
    raise ProbeError("EXPECTED_EVENT_MISSING")


def send_frames(sock, frames, rate):
    start = time.monotonic()
    deadline = start + len(frames) / rate + 5.0
    for i, frame in enumerate(frames):
        remaining = deadline - time.monotonic()
        require(remaining > 0, "SEND_DEADLINE")
        sock.settimeout(min(3.0, remaining))
        sock.sendall(frame)
        time.sleep(max(0.0, start + (i + 1) / rate - time.monotonic()))
    require(time.monotonic() <= deadline, "SEND_DEADLINE")
    return round(len(frames) / max(time.monotonic() - start, 1e-6), 2)


def generate(ffmpeg, codec, rate):
    count, gop = params(codec, rate)
    result = run_proc([str(ffmpeg), "-hide_banner", "-loglevel", "error", "-nostdin",
                       "-f", "lavfi", "-i", f"color=c=navy:s=2160x1080:r={rate}",
                       "-frames:v", str(count), "-an", "-c:v", codec + "_nvenc", "-preset", "p1",
                       "-tune", "ull", "-zerolatency", "1", "-pix_fmt", "yuv420p", "-aud", "1",
                       "-g", str(gop), "-forced-idr", "1", "-bsf:v", "dump_extra=freq=keyframe",
                       "-f", codec, "pipe:1"], 40)
    require(result.returncode == 0, "NVENC_GENERATION_FAILED")
    return split_fixture(result.stdout, codec, count), gop


def probe(session, frames, codec, rate, gop):
    session.start()
    wait_for(session, lambda text: LISTEN in text, 10)
    port = session.open_forward()
    with socket.create_connection(("127.0.0.1", port), timeout=3) as sock:
        rate1 = send_frames(sock, frames, rate)
        first = parse_receipt(wait_for(session, lambda text: parse_receipt(text)["last_mark"] >= 120
                                       or TIMEOUT in text or CAPACITY in text))
        require(healthy(first) and first["peers"] == 1 and first["last_mark"] >= 120
                and first["parser_loss"] == 0, "FIRST_PEER_FAILED")
        time.sleep(0.15)
        first = parse_receipt(session.logs())
        require(first_peer_ok(first, rate1, rate), "FIRST_PEER_FAILED")
        # Only a synthetic oversized NAL, consumed by Annex-B loss detection;
        # do not inject real media, vendor exceptions or system faults.
        sock.settimeout(3)
        try:
            sock.sendall(b"\x00\x00\x01\x65" + b"\x55" * (2 * 1024 * 1024 + 64))
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            pass
        loss = parse_receipt(wait_for(session, lambda text: LOSS in text))
        require(loss["parser_loss"] == 1 and healthy(loss), "UNEXPECTED_LOSS")
        try:
            closed = sock.recv(1) == b""
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            closed = True
        require(closed, "OLD_PEER_NOT_CLOSED")
    with socket.create_connection(("127.0.0.1", port), timeout=3) as sock:
        rate2 = send_frames(sock, frames, rate)
        wait_for(session, lambda text: parse_receipt(text)["peers"] >= 2
                 and parse_receipt(text)["last_mark"] >= first["last_mark"] + 120)
        time.sleep(0.15)
        second = parse_receipt(session.logs())
    require(second_peer_ok(first, second, rate2, rate), "SECOND_PEER_FAILED")
    return {"codec": codec, "nominal_fps": rate, "gop": gop, "frames_per_peer": len(frames),
            "send_rate": [rate1, rate2], "first_mark": first["last_mark"],
            "last_mark": second["last_mark"], "peers": second["peers"], "parser_loss": second["parser_loss"],
            "input_timeout": second["input_timeout"], "input_capacity": second["input_capacity"],
            "samples": second["samples"], "first_peer_samples": len(first["samples"])}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adb", type=Path, required=True)
    parser.add_argument("--ffmpeg", type=Path, required=True)
    parser.add_argument("--device", required=True, help="explicit sole USB device serial")
    parser.add_argument("--expected-apk-sha256", required=True)
    parser.add_argument("--codec", choices=CODECS, required=True)
    parser.add_argument("--fps", type=int, choices=RATES, required=True)
    args = parser.parse_args(argv)
    session = None
    result, reason, diagnostic = None, None, None
    try:
        require(args.adb.is_file() and args.ffmpeg.is_file(), "EXPLICIT_TOOLS_REQUIRED")
        session = DeviceSession(args.adb.resolve(), args.device, args.expected_apk_sha256.lower())
        session.preflight()
        frames, gop = generate(args.ffmpeg.resolve(), args.codec, args.fps)
        result = probe(session, frames, args.codec, args.fps, gop)
    except ProbeError as error:
        reason = str(error)
    except (OSError, ValueError):
        reason = "LOCAL_TRANSPORT_OR_INPUT_ERROR"
    except KeyboardInterrupt:
        reason = "CANCELLED"
    except Exception:
        reason = "INTERNAL_PROBE_ERROR"
    finally:
        if reason and session is not None and session.pid is not None:
            try:
                diagnostic = parse_receipt(session.logs())
            except ProbeError:
                pass
        cleanup = session.close() if session is not None else []
    if reason is not None or cleanup:
        print(json.dumps({"status": "FAIL", "reason": reason, "cleanup": cleanup, "receipt": diagnostic}, sort_keys=True))
        return 1
    print(json.dumps({"status": "PASS", "cleanup": [], "receipt": result}, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
