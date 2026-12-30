"""Opt-in Windows/NVIDIA hardware fixture, synthetic localhost only.

Requires the actual test_gpu_stream_native producer and consumer.cpp built with
/DVRFUSION_TEST_RECONFIGURE. The normal consumer
rejects the test-only argument. No phone, SteamVR, audio, or system changes.
Bind exclusive localhost:6004 before children start; fixture also refuses an
existing producer mapping. Run only with no live VR/ADB forward on this port.
"""
import argparse
import json
from pathlib import Path
import queue
import re
import socket
import subprocess
import tempfile
import threading
import time


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def lines(proc):
    q = queue.Queue()

    def read():
        for line in proc.stdout:
            q.put(line.strip())
        q.put(None)

    threading.Thread(target=read, daemon=True).start()
    return q


def run(producer, consumer, ffprobe, stop, codec, initial, target):
    require(not stop.exists(), "stop path already exists")
    listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
    listener.bind(("127.0.0.1", 6004))
    listener.listen(1)
    listener.settimeout(12)
    received = bytearray()
    errors = []

    def receive():
        try:
            conn, _ = listener.accept()
            with conn:
                conn.settimeout(8)
                while True:
                    data = conn.recv(65536)
                    if not data:
                        break
                    require(len(received) + len(data) <= 32 * 1024 * 1024,
                            "fixture stream too large")
                    received.extend(data)
        except Exception as exc:
            errors.append(str(exc))
        finally:
            listener.close()

    p = c = None
    t = threading.Thread(target=receive, daemon=True)
    t.start()
    try:
        p = subprocess.Popen([str(producer), "--serve-moving-long"], stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True, creationflags=subprocess.CREATE_NO_WINDOW)
        pq = lines(p)
        require(pq.get(timeout=8) == "READY", "synthetic producer did not become ready")
        args = [str(consumer), "--host", "127.0.0.1", "--port", "6004", "--fps", "60",
                "--bitrate", str(initial), "--codec", codec, "--seconds", "5", "--stop-file", str(stop),
                "--test-reconfigure-bitrate", str(target)]
        c = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                             creationflags=subprocess.CREATE_NO_WINDOW)
        cq = lines(c)
        markers, epochs, log = [], [], []
        result = False
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            try:
                line = cq.get(timeout=.5)
            except queue.Empty:
                continue
            if line is None:
                break
            require(len(log) < 4096, "unbounded fixture log")
            log.append(line)
            if line.startswith("GPU_NATIVE_TEST_RECONFIGURED "):
                markers.append(line)
            if line.startswith("GPU_NATIVE_EPOCH "):
                epochs.append(line)
            if line.startswith("GPU_NATIVE_RESULT"):
                result = True
        code = c.wait(timeout=3)
        t.join(timeout=3)
        require(code == 0 and result and not t.is_alive() and not errors and len(markers) == 1 and received,
                f"{codec}: failed reconfigure: exit={code}; marker={markers}; log={log[-6:]}; errors={errors}")
        m = re.fullmatch(r"GPU_NATIVE_TEST_RECONFIGURED epoch=(\d+) before=(\d+) bitrate=(\d+) idr=1", markers[0])
        require(m and int(m[3]) == target and int(m[1]) == 2 and len(epochs) <= 1,
                "unexpected epoch or reconfigure receipt")
        before = int(m[2])
        groups = []
        for match in re.finditer(rb"\x00\x00(?:\x00)?\x01", received):
            off = match.end()
            require(off < len(received), "empty NAL")
            typ = received[off] & 31 if codec == "h264" else (received[off] >> 1) & 63
            if typ == (9 if codec == "h264" else 35):
                groups.append([])
            require(bool(groups), "missing leading AUD")
            groups[-1].append(typ)
        require(60 <= before < len(groups) - 30, "insufficient pre/post reconfigure access units")
        types = groups[before]
        required = {7, 8, 5} if codec == "h264" else {32, 33, 34}
        require(required <= set(types) and (codec == "h264" or any(n in (19, 20) for n in types)),
                "first post-reconfigure AU lacks parameter sets/IDR")
        probe = subprocess.run([str(ffprobe), "-v", "error", "-f", codec, "-count_frames", "-select_streams", "v",
                                "-show_entries", "stream=codec_name,profile,width,height,pix_fmt,color_space,color_transfer,color_primaries,nb_read_frames",
                                "-of", "json", "-i", "pipe:0"], input=bytes(received), stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, timeout=20, check=True, creationflags=subprocess.CREATE_NO_WINDOW)
        st = json.loads(probe.stdout)["streams"][0]
        require(st["codec_name"] == codec and st["profile"] == ("High" if codec == "h264" else "Main")
                and st["width"] == 2160 and st["height"] == 1080 and st["pix_fmt"] == "yuv420p"
                and st["color_space"] == "bt709" and st["color_primaries"] == "bt709"
                and st["color_transfer"] == "iec61966-2-1" and int(st["nb_read_frames"]) == len(groups),
                f"changed format or undecodable frames: {st}")
        print(f"R8_RECONFIGURE_PASS {codec}: {initial}->{target} Mbps configured; {len(groups)} decoded frames, "
              f"IDR at AU {before}; 2160x1080 SDR; exit={code}", flush=True)
    finally:
        for proc in (c, p):
            if proc and proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
        listener.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--producer", required=True, type=Path)
    parser.add_argument("--consumer", required=True, type=Path)
    parser.add_argument("--ffprobe", required=True, type=Path)
    parser.add_argument("--isolated-hardware-test", action="store_true", required=True)
    args = parser.parse_args()
    paths = [p.resolve(strict=True) for p in (args.producer, args.consumer, args.ffprobe)]
    require(all(p.is_file() for p in paths), "expected three executable files")
    with tempfile.TemporaryDirectory(prefix="vrfusion-r8-") as temp:
        run(*paths, Path(temp) / "h264.stop", "h264", 12, 24)
        run(*paths, Path(temp) / "hevc.stop", "hevc", 24, 12)


if __name__ == "__main__":
    main()
