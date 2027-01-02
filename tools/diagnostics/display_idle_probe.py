"""Opt-in real Android window keep-screen-on diagnostic (no settings changes).

Use the explicit selected idle USB device and already installed APK hash. The
probe observes only the VRFusion MainActivity window flag, generates synthetic
AVC/NVENC video, and checks loss of output while the TCP peer remains open.
This does not measure panel power, timeout duration or physical VR latency.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import socket
import time

import direct_video_reconnect_probe as direct

WINDOW = re.compile(r"^Window\{[^\n]*\bu0\s+com\.vrfusion\.tracker/"
                    r"(?:\.MainActivity|com\.vrfusion\.tracker\.MainActivity)\}", re.M)


def screen_keep_flag(dump):
    """Strictly select the one visible app window and its textual flags."""
    blocks = re.split(r"(?m)^\s*Window #\d+ ", dump)
    selected = [block for block in blocks[1:] if WINDOW.match(block)]
    direct.require(len(selected) == 1, "APP_WINDOW_UNKNOWN")
    block = selected[0]
    vis = re.findall(r"\bmViewVisibility=(0x[0-9a-fA-F]+)\b", block)
    have = re.findall(r"\bmHaveFrame=(true|false)\b", block)
    direct.require(vis == ["0x0"] and have == ["true"], "APP_WINDOW_NOT_VISIBLE")
    flags = re.findall(r"(?m)^\s*fl=([^\n\r]*)", block)
    direct.require(len(flags) == 1 and bool(flags[0].strip()), "WINDOW_FLAGS_UNKNOWN")
    parts = flags[0].split()
    # Old builds may report the whole flags word in hex. Do not treat unknown
    # mixed or malformed formats as proof that KEEP_SCREEN_ON is clear.
    if len(parts) == 1 and re.fullmatch(r"0x[0-9a-fA-F]{1,8}", parts[0]):
        return bool(int(parts[0], 16) & 0x80)
    direct.require(all(re.fullmatch(r"[A-Z][A-Z_0-9]*", item) for item in parts),
                   "WINDOW_FLAGS_UNKNOWN")
    return "KEEP_SCREEN_ON" in parts


def observe(session):
    owner = session.pid
    direct.require(owner is not None and session.current_pid() == owner,
                   "APP_OWNERSHIP_CHANGED")
    dump = session.text("shell", "dumpsys", "window", "windows", direct.APP, timeout=5)
    # The dump is not evidence for the owned launch if the app exited or was
    # replaced while dumpsys was running.
    direct.require(session.current_pid() == owner and session.pid == owner,
                   "APP_OWNERSHIP_CHANGED")
    return screen_keep_flag(dump)


def wait_flag(session, expected, seconds=3.0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        flag = observe(session)
        finished = time.monotonic()
        # A matching observation that completed too late does not establish
        # freshness inside the requested window.
        if finished > end:
            break
        if flag == expected:
            return expected
        if finished == end:
            break
        time.sleep(min(0.15, end - finished))
    raise direct.ProbeError("WINDOW_FLAG_EXPECTATION_FAILED")


def still_open(sock):
    """A timeout on a peek means no EOF arrived; a read is never consumed."""
    sock.settimeout(0.15)
    try:
        data = sock.recv(1, socket.MSG_PEEK)
    except socket.timeout:
        return True
    except (ConnectionResetError, ConnectionAbortedError, BrokenPipeError):
        return False
    # Expected stream is one-way, so unsolicited bytes do not prove this case.
    return False


def probe(session, frames):
    session.start()
    direct.wait_for(session, lambda text: direct.LISTEN in text, 10)
    states = {"idle_listener": wait_flag(session, False)}
    port = session.open_forward()
    with socket.create_connection(("127.0.0.1", port), timeout=3) as sock:
        direct.wait_for(session, lambda text: direct.PEER in text, 4)
        time.sleep(0.4)
        states["connected_no_video"] = wait_flag(session, False)
        rate1 = direct.send_frames(sock, frames, 60)
        direct.wait_for(session, lambda text: direct.parse_receipt(text)["last_mark"] >= 120, 3)
        states["first_real_output"] = wait_flag(session, True, 1.3)
        # App output-freshness TTL is 1500 ms; TCP's idle timeout is 10 s.
        time.sleep(2.1)
        states["stale_output_socket_still_open"] = wait_flag(session, False)
        first = direct.parse_receipt(session.logs())
        direct.require(still_open(sock) and first["peers"] == 1 and first["parser_loss"] == 0
                       and direct.healthy(first), "IDLE_PEER_NOT_STILL_OPEN")
    with socket.create_connection(("127.0.0.1", port), timeout=3) as sock:
        rate2 = direct.send_frames(sock, frames, 60)
        direct.wait_for(session, lambda text: direct.parse_receipt(text)["peers"] == 2
                        and direct.parse_receipt(text)["last_mark"] >= 240, 3)
        states["fresh_peer_output"] = wait_flag(session, True, 1.3)
    states["after_disconnect"] = wait_flag(session, False, 3)
    receipt = direct.parse_receipt(session.logs())
    direct.require(direct.healthy(receipt) and receipt["peers"] == 2 and receipt["parser_loss"] == 0
                   and direct.rate_close(rate1, 60) and direct.rate_close(rate2, 60), "OUTPUT_PROOF_FAILED")
    return {"states": states, "send_rate": [rate1, rate2], "frames_per_peer": len(frames),
            "last_mark": receipt["last_mark"], "peers": receipt["peers"]}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adb", type=Path, required=True)
    parser.add_argument("--ffmpeg", type=Path, required=True)
    parser.add_argument("--device", required=True, help="explicit sole USB device serial")
    parser.add_argument("--expected-apk-sha256", required=True)
    args = parser.parse_args(argv)
    session = None
    result, reason = None, None
    try:
        direct.require(args.adb.is_file() and args.ffmpeg.is_file(), "EXPLICIT_TOOLS_REQUIRED")
        session = direct.DeviceSession(args.adb.resolve(), args.device, args.expected_apk_sha256.lower())
        session.preflight()
        fixture, _ = direct.generate(args.ffmpeg.resolve(), "h264", 60)
        result = probe(session, fixture[:180])
    except direct.ProbeError as error:
        reason = str(error)
    except (OSError, ValueError):
        reason = "LOCAL_TRANSPORT_OR_INPUT_ERROR"
    except KeyboardInterrupt:
        reason = "CANCELLED"
    except Exception:
        reason = "INTERNAL_PROBE_ERROR"
    finally:
        cleanup = session.close() if session is not None else []
    if reason is not None or cleanup:
        print(json.dumps({"status": "FAIL", "reason": reason, "cleanup": cleanup}, sort_keys=True))
        return 1
    print(json.dumps({"status": "PASS", "cleanup": [], "receipt": result}, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
