"""Opt-in Windows/NVIDIA hardware fixture: isolated 1440x720 SDR encode.

Requires the actual test_gpu_stream_native producer and consumer.cpp built with
/DVRFUSION_TEST_DOWNSCALE. The normal consumer rejects that test-only argument.
No phone, SteamVR, audio, or system configuration changes. Exclusive localhost
TCP 6004 must be free; the synthetic producer refuses an existing mapping.
"""
import argparse
import itertools
import json
from pathlib import Path
import queue
import re
import socket
import subprocess
import tempfile
import threading
import time
from test_reconfigure_tcp import lines, require


def run(producer, consumer, ffmpeg, ffprobe, stop, codec, rate, decoder_fixtures):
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
                    require(len(received) + len(data) <= 32 * 1024 * 1024, "bounded stream exceeded")
                    received.extend(data)
        except Exception as exc:
            errors.append(str(exc))
        finally:
            listener.close()

    p = c = None
    t = threading.Thread(target=receive, daemon=True)
    t.start()
    try:
        p = subprocess.Popen([str(producer), "--serve-stereo"], stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True, creationflags=subprocess.CREATE_NO_WINDOW)
        pq = lines(p)
        require(pq.get(timeout=8) == "READY", "synthetic producer did not become ready")
        args = [str(consumer), "--host", "127.0.0.1", "--port", "6004", "--fps", str(rate),
                "--bitrate", "20", "--codec", codec, "--seconds", "5", "--stop-file", str(stop),
                "--test-downscale-eye", "720"]
        c = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                             creationflags=subprocess.CREATE_NO_WINDOW)
        cq = lines(c)
        markers, log, progress = [], [], []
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
            if line.startswith("GPU_NATIVE_TEST_DOWNSCALE "):
                m = re.fullmatch(r"GPU_NATIVE_TEST_DOWNSCALE epoch=(\d+) width=1440 height=720 before=(\d+) idr=1", line)
                require(m is not None, "invalid downscale receipt")
                markers.append((int(m[1]), int(m[2])))
            if line.startswith("GPU_NATIVE_PROGRESS "):
                m=re.fullmatch(r"GPU_NATIVE_PROGRESS frames=(\d+) fps=([0-9.]+) skipped=(\d+) ringDrops=(\d+) black=([01])",line)
                require(m is not None, "invalid native progress receipt")
                if m[5]=="0": progress.append((float(m[2]),int(m[4])))
            if line.startswith("GPU_NATIVE_RESULT"):
                result = True
        code = c.wait(timeout=3)
        t.join(timeout=3)
        require(code == 0 and result and not t.is_alive() and not errors and received and markers,
                f"{codec}: failed: exit={code}; marker={markers}; log={log[-8:]}; errors={errors}")
        groups, offsets = [], []
        for match in re.finditer(rb"\x00\x00(?:\x00)?\x01", received):
            off = match.end()
            require(off < len(received), "empty NAL")
            typ = received[off] & 31 if codec == "h264" else (received[off] >> 1) & 63
            if typ == (9 if codec == "h264" else 35):
                groups.append([])
                offsets.append(match.start())
            require(bool(groups), "missing leading AUD")
            groups[-1].append(typ)
        require([e for e, _ in itertools.groupby(epoch for epoch, _ in markers)] == [2,3,4], "epoch receipts not monotonic 2/3/4")
        for _, idx in markers:
            require(0 <= idx < len(groups), "receipt outside encoded stream")
            types = groups[idx]
            required = {7,8,5} if codec == "h264" else {32,33,34}
            require(required <= set(types) and (codec == "h264" or any(n in (19,20) for n in types)),
                    "forced IDR/parameter sets not present in stream")
        probe = subprocess.run([str(ffprobe),"-v","error","-f",codec,"-count_frames","-select_streams","v",
                                "-show_entries","stream=codec_name,profile,width,height,pix_fmt,color_space,color_transfer,color_primaries,nb_read_frames",
                                "-of","json","-i","pipe:0"],input=bytes(received),stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE,timeout=20,check=True,creationflags=subprocess.CREATE_NO_WINDOW)
        st=json.loads(probe.stdout)["streams"][0]
        require(st["codec_name"]==codec and st["profile"]==("High" if codec=="h264" else "Main")
                and st["width"]==1440 and st["height"]==720 and st["pix_fmt"]=="yuv420p"
                and st["color_space"]=="bt709" and st["color_primaries"]=="bt709" and st["color_transfer"]=="iec61966-2-1"
                and int(st["nb_read_frames"])==len(groups),f"unexpected format/frame count: {st}")
        # Sample each eye eight pixels away from the seam, not a synthetic RGB proof of the panel.
        graph="[0:v]format=rgb24,split=2[l][r];[l]crop=2:2:710:100[l1];[r]crop=2:2:728:100[r1];[l1][r1]hstack=inputs=2[v]"
        decoded=subprocess.run([str(ffmpeg),"-v","error","-threads","4","-f",codec,"-framerate",str(rate),"-i","pipe:0",
                                "-filter_complex_threads","1","-filter_complex",graph,"-map","[v]","-fps_mode","passthrough",
                                "-pix_fmt","rgb24","-f","rawvideo","pipe:1"],input=bytes(received),stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE,timeout=30,check=True,creationflags=subprocess.CREATE_NO_WINDOW).stdout
        require(len(decoded)==len(groups)*24,"decoded pixel-frame count mismatch")
        def color(p):
            r,g,b=p
            if max(p)<=15:return "black"
            if g>=200 and max(r,b)<=45:return "green"
            if b>=200 and max(r,g)<=45:return "blue"
            return "unexpected"
        colors=[]
        for i in range(len(groups)):
            pixels=decoded[i*24:i*24+24]
            l={color(pixels[j:j+3]) for j in (0,3,12,15)}
            r={color(pixels[j:j+3]) for j in (6,9,18,21)}
            require(len(l)==len(r)==1 and "unexpected" not in l|r,"mixed or corrupt decoded eye")
            colors.append((next(iter(l)),next(iter(r))))
        runs=[(state,len(list(frames))) for state,frames in itertools.groupby(colors)]
        require([state for state,_ in runs]==[("green","blue"),("black","black"),("blue","green")],f"wrong eye/epoch order: {runs}")
        starts=[0,runs[0][1],runs[0][1]+runs[1][1]]
        require(all((epoch,index) in markers for epoch,index in zip((2,3,4),starts)),"first decoded epoch frame not receipt IDR")
        require(progress, "missing measured scene-rate progress")
        require(runs[0][1] >= rate*2*.85 and runs[2][1] >= rate*.75 and 15 <= runs[1][1] <= 25,
                f"insufficient scene/standby cadence for target {rate}: {runs}")
        if decoder_fixtures is not None:
            require(runs[0][1]>=120 and len(offsets)>120 and offsets[0]==0,
                    "first 120 scene access units not available")
            # Only synthetic first-scene bytes after all decoder/epoch checks.
            with (decoder_fixtures/f"scene-{codec}-{rate}.{codec}").open("xb") as file:
                file.write(received[:offsets[120]])
        print(f"H2_DOWNSCALE_NVENC_PASS {codec} target={rate}: {len(groups)} decoded 1440x720 SDR frames; "
              f"eye/black/wake runs={runs}; measured scene fps/ring drops={progress}; exit={code}",flush=True)
    finally:
        for proc in (c,p):
            if proc and proc.poll() is None:
                proc.terminate()
                try:proc.wait(timeout=4)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()
        listener.close()


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for key in ("producer","consumer","ffmpeg","ffprobe"):
        parser.add_argument("--"+key,required=True,type=Path)
    parser.add_argument("--isolated-hardware-test",action="store_true",required=True)
    parser.add_argument("--rates",type=int,choices=(60,90,120),nargs="+",default=[60])
    parser.add_argument("--decoder-fixtures",type=Path,help="explicit existing empty local stage for synthetic scene AUs")
    args=parser.parse_args()
    paths=[getattr(args,key).resolve(strict=True) for key in ("producer","consumer","ffmpeg","ffprobe")]
    require(all(p.is_file() for p in paths),"expected executable files")
    fixture_stage=args.decoder_fixtures
    if fixture_stage is not None:
        fixture_stage=fixture_stage.resolve(strict=True)
        require(fixture_stage.is_dir() and not any(fixture_stage.iterdir()),"decoder fixtures stage must be empty")
    with tempfile.TemporaryDirectory(prefix="vrfusion-h2-") as temp:
        require(len(set(args.rates))==len(args.rates), "duplicate test rates")
        for rate in args.rates:
            for codec in ("h264","hevc"):
                run(*paths,Path(temp)/(f"{codec}-{rate}.stop"),codec,rate,fixture_stage)


if __name__=="__main__":
    main()
