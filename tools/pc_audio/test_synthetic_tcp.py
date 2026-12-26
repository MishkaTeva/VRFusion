"""Actual native VRA1 TCP transport with synthetic PCM only; no WASAPI activation."""
import argparse
import pathlib
import socket
import struct
import subprocess
import tempfile
import threading
import time
import uuid
import ctypes
from ctypes import wintypes

HEADER=struct.Struct("<4sBBHI")
TOKEN="0123456789abcdef0123456789abcdef"

def packet(kind,channels,frames,seq,payload=b""):
    return HEADER.pack(b"VRA1",kind,channels,frames,seq)+payload

def exact(conn,n):
    out=b""
    while len(out)<n:
        chunk=conn.recv(n-len(out))
        if not chunk: raise EOFError
        out+=chunk
    return out

def run_case(exe,mode):
    with tempfile.TemporaryDirectory(prefix="vrfusion synthetic audio ") as td:
        stop=pathlib.Path(td)/"audio.stop"
        listener=socket.socket()
        listener.bind(("127.0.0.1",0))
        port=listener.getsockname()[1]
        if mode=="refused":
            listener.close()
            listener=None
        else:
            listener.listen(1);listener.settimeout(10)
        counts={"playback":0,"mic":0,"controls":0}
        errors=[]
        authenticated=[]
        desired=2 if mode=="mic_only" else 3
        event=None
        event_args=[]
        if mode=="heartbeat":
            kernel=ctypes.WinDLL("kernel32",use_last_error=True)
            kernel.CreateEventW.argtypes=[ctypes.c_void_p,wintypes.BOOL,wintypes.BOOL,wintypes.LPCWSTR]
            kernel.CreateEventW.restype=wintypes.HANDLE
            kernel.CloseHandle.argtypes=[wintypes.HANDLE]
            name="Local\\VRFusion-Audio-"+uuid.uuid4().hex
            event=kernel.CreateEventW(None,False,True,name)
            assert event
            event_args=["--heartbeat-event",name]
        def peer():
            try:
                conn,_=listener.accept()
                with conn:
                    conn.settimeout(3)
                    request=b""
                    while not request.endswith(b"\n"):request+=exact(conn,1)
                    assert request==("VRA1 "+TOKEN+"\n").encode()
                    if mode=="reject":
                        conn.sendall(b"VRA1 NO\n")
                        return
                    conn.sendall(b"VRA1 ");conn.sendall(b"OK\n")
                    authenticated.append(time.monotonic())
                    seq=0
                    while True:
                        magic,kind,channels,frames,num=HEADER.unpack(exact(conn,HEADER.size))
                        assert magic==b"VRA1"
                        if kind==3:
                            assert (channels,frames,num)==(0,0,desired)
                            counts["controls"]+=1
                            if mode=="malformed":
                                conn.sendall(packet(4,3,0,3));return
                            if mode!="silent":
                                conn.sendall(packet(4,1,0,desired))
                                if mode=="mic_only":
                                    conn.sendall(packet(2,1,480,seq,bytes(960)));seq+=1
                                    counts["mic"]+=1
                                    if counts["controls"]>=2:stop.touch()
                        elif kind==1:
                            assert mode!="mic_only","mic-only sent unexpected playback"
                            assert channels==2 and frames==480 and num==counts["playback"]
                            samples=exact(conn,frames*channels*2)
                            assert len(samples)==1920 and any(samples)
                            counts["playback"]+=1
                            if mode in ("ok","heartbeat"):
                                payload=bytes((i%251 for i in range(960)))
                                msg=packet(2,1,480,seq,payload);seq+=1
                                conn.sendall(msg[:5]);conn.sendall(msg[5:])
                                counts["mic"]+=1
                                if mode=="ok" and counts["playback"]>=90:
                                    stop.touch()
                        else: raise AssertionError(f"unexpected PC type {kind}")
            except (EOFError,ConnectionResetError,BrokenPipeError):
                pass
            except BaseException as e: errors.append(e)
        worker=None
        if listener is not None:
            worker=threading.Thread(target=peer,daemon=True);worker.start()
        begin=time.monotonic()
        try:
            p=subprocess.run([exe,"--host","127.0.0.1","--port",str(port),
                "--stop-file",str(stop),"--synthetic-test","--mic","--seconds","8" if mode=="heartbeat" else "4",
                *( [] if mode=="mic_only" else ["--synthetic-playback"]),*event_args],
                input=TOKEN+"\n",capture_output=True,text=True,timeout=18)
        finally:
            if event:kernel.CloseHandle(event)
        elapsed=time.monotonic()-(authenticated[0] if authenticated else begin)
        if worker is not None: worker.join(timeout=4)
        if listener is not None: listener.close()
        if errors:raise AssertionError((mode,errors[0],p.returncode,p.stdout,p.stderr)) from errors[0]
        if mode=="ok":
            assert p.returncode==0,(p.stdout,p.stderr)
            assert counts["playback"]>=90 and counts["mic"]>=90 and counts["controls"]>=2,counts
            assert "VRAUDIO_CONNECTED" in p.stdout and "mic_actual=1" in p.stdout and "VRAUDIO_STOPPED" in p.stdout,p.stdout
        elif mode=="mic_only":
            assert p.returncode==0,(p.stdout,p.stderr)
            assert counts["playback"]==0 and counts["mic"]>=2 and "mic_route=none" in p.stdout,counts
        elif mode=="heartbeat":
            assert p.returncode==0,(p.stdout,p.stderr)
            assert 5.2<=elapsed<7.6,(elapsed,p.stdout,p.stderr)
            assert counts["playback"]>=100 and "VRAUDIO_STOPPED" in p.stdout,counts
        elif mode=="refused":
            assert p.returncode!=0,(p.stdout,p.stderr)
            assert "VRAUDIO_FAILED" in p.stderr and "rejected" in p.stderr,(p.stdout,p.stderr)
            assert elapsed<0.75,(elapsed,p.stdout,p.stderr)
        else:
            assert p.returncode!=0,(p.stdout,p.stderr)
            assert "VRAUDIO_FAILED" in p.stderr,p.stderr
        print(mode,"PASS",f"elapsed={elapsed:.3f}s" if mode=="refused" else counts)

def run_pre_auth_cases(exe,scratch=None):
    """Actual bridge entrypoint, no complete token, no TCP or audio activation."""
    with tempfile.TemporaryDirectory(prefix="audio-preauth-",dir=scratch) as td:
        for mode in ("preexisting_stop","late_stop","token_timeout"):
            stop=pathlib.Path(td)/(mode+".stop")
            if mode=="preexisting_stop":stop.touch()
            p=subprocess.Popen([exe,"--host","127.0.0.1","--port","1",
                "--stop-file",str(stop),"--synthetic-test","--mic","--seconds","5"],
                stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,bufsize=0)
            try:
                if mode=="late_stop":
                    p.stdin.write(b"1234") # partial synthetic data, deliberately no newline
                    time.sleep(.1)
                    assert p.poll() is None,"bridge did not wait for a complete line"
                    stop.touch()
                # Keep the writer open while waiting. EOF cannot unblock the bridge.
                p.wait(timeout=4)
                stdout=p.stdout.read();stderr=p.stderr.read()
                assert b"VRAUDIO_CONNECTED" not in stdout,(mode,stdout,stderr)
                if mode=="token_timeout":
                    assert p.returncode!=0 and b"lease token timeout" in stderr,(mode,p.returncode,stderr)
                else:
                    assert p.returncode==0,(mode,p.returncode,stdout,stderr)
            finally:
                if p.poll() is None:p.kill();p.wait(timeout=5)
                for pipe in (p.stdin,p.stdout,p.stderr):
                    if pipe is not None:pipe.close()
            print(mode,"PASS")

if __name__=="__main__":
    ap=argparse.ArgumentParser();ap.add_argument("--exe",required=True);a=ap.parse_args()
    run_pre_auth_cases(a.exe)
    for mode in ("ok","mic_only","reject","malformed","silent","refused","heartbeat"):run_case(a.exe,mode)
