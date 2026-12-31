"""Explicit hardware-only VGL1 local rendezvous + actual NVENC, loopback only."""
import argparse
import json
import queue
import re
import socket
import struct
import subprocess
import threading
import time
from pathlib import Path
from test_epoch_tcp import lines
from test_native10_tcp import reference

def run_pair(a, retire):
    name = "retire" if retire else "stop"
    output = a.output_dir / (name + ".hevc")
    stop = a.output_dir / (name + ".stop")
    errors = []
    listener = socket.socket()
    listener.bind(("127.0.0.1", 6004))
    listener.listen(1)
    listener.settimeout(12)
    def receive():
        try:
            conn, peer = listener.accept()
            assert peer[0] == "127.0.0.1"
            with conn, output.open("xb") as f:
                conn.settimeout(9)
                while True:
                    data = conn.recv(65536)
                    if not data:
                        break
                    f.write(data)
        except Exception as exc:
            errors.append(str(exc))
        finally:
            listener.close()
    thread = threading.Thread(target=receive, daemon=True)
    thread.start()
    p = c = None
    flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    try:
        p = subprocess.Popen([a.producer] + (["--retire"] if retire else []),
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, creationflags=flags)
        pq = lines(p)
        first = pq.get(timeout=5).strip()
        match = re.fullmatch(r"READY ([1-9][0-9]*:[1-9][0-9]*)", first)
        assert match and int(match.group(1).split(":")[0]) == p.pid, first
        c = subprocess.Popen([a.consumer, "--host", "127.0.0.1", "--port", "6004",
                              "--fps", "60", "--bitrate", "50", "--stop-file", str(stop),
                              "--seconds", "0" if retire else "5", "--codec", "hevc",
                              "--hdr", "hdr10", "--experimental-l4-producer", match.group(1)],
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, creationflags=flags)
        cq = lines(c)
        log = []
        end = time.monotonic() + 16
        while time.monotonic() < end:
            try:
                line = cq.get(timeout=.5)
            except queue.Empty:
                continue
            if line is None:
                break
            log.append(line)
            print(name, line, end="", flush=True)
        code = c.wait(timeout=3)
        pcode = p.wait(timeout=4)
        thread.join(timeout=3)
        text = "".join(log)
        (a.output_dir / (name + ".log")).write_text(text, encoding="utf-8")
        assert pcode == 0 and not errors and output.stat().st_size > 0, (pcode, errors, text)
        assert "GPU_NATIVE_ACTIVE" in text
        if retire:
            assert code == 1 and "GPU_NATIVE_FAILED" in text and "GPU_NATIVE_RESULT" not in text, text
        else:
            assert code == 0 and "GPU_NATIVE_RESULT" in text, text
        return output
    finally:
        for proc in (c, p):
            if proc and proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
        listener.close()

def verify(a, output, retire):
    report = json.loads(subprocess.check_output([a.ffprobe, "-v", "error", "-threads", "2", "-select_streams", "v",
        "-show_streams", "-show_frames", "-of", "json", str(output)]))
    stream = report["streams"][0]
    assert (stream["width"], stream["height"], stream["profile"], stream["pix_fmt"]) == (2160,1080,"Main 10","yuv420p10le"), stream
    assert (stream["color_range"],stream["color_primaries"],stream["color_transfer"],stream["color_space"]) == ("tv","bt2020","smpte2084","bt2020nc"), stream
    assert stream["has_b_frames"] == 0
    frames = report["frames"]
    assert (20 if retire else 100) <= len(frames) <= (160 if retire else 340), len(frames)
    side = {v["side_data_type"] for f in frames for v in f.get("side_data_list", [])}
    assert {"Mastering display metadata","Content light level metadata"} <= side, side
    for x,y,rgb in [(100,100,(1,0,0)),(450,850,(0,1,0)),(1530,850,(0,1,0))]:
        target = reference(rgb,"hdr10")
        raw = subprocess.check_output([a.ffmpeg,"-v","error","-threads","2","-i",str(output),
            "-vf",f"crop=2:2:{x}:{y},format=yuv420p10le","-fps_mode","passthrough",
            "-pix_fmt","yuv420p10le","-f","rawvideo","-"])
        assert len(raw) == 12*len(frames)
        worst = 0
        for y0,y1,y2,y3,u,v in struct.iter_unpack("<6H",raw):
            actual = ((y0+y1+y2+y3)/4,u,v)
            worst = max(worst,max(abs(v-t) for v,t in zip(actual,target)))
        assert worst <= 32, (x,y,worst,target)
        print("PASS pixel",x,y,"max code difference",worst,flush=True)
    print("L4_NATIVE_TCP_PASS",output.name,len(frames),side,flush=True)

if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for option in ("producer","consumer","ffmpeg","ffprobe"):
        p.add_argument("--"+option,required=True)
    p.add_argument("--output-dir",type=Path,required=True)
    a=p.parse_args()
    a.output_dir.mkdir(parents=True,exist_ok=False)
    for retire in (False,True):
        verify(a,run_pair(a,retire),retire)
