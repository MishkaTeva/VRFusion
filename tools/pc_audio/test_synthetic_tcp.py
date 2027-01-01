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
                        # Keep draining PCM so TCP backpressure cannot mask the
                        # status deadline. Only a genuinely overdue receipt is offered.
                        if mode=="late_status" and time.monotonic()-authenticated[0]>=2.7:
                            conn.sendall(packet(4,1,0,desired));return
                        if kind==3:
                            assert (channels,frames,num)==(0,0,desired)
                            counts["controls"]+=1
                            if mode=="malformed":
                                conn.sendall(packet(4,3,0,3));return
                            if mode not in ("silent","late_status"):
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
                                # The helper emits its first status at 1s; 120
                                # synthetic 10ms frames keep the session alive past it.
                                if mode=="ok" and counts["playback"]>=120:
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
                "--stop-file",str(stop),"--synthetic-test","--mic","--seconds","16" if mode=="heartbeat" else "4",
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
            assert counts["playback"]>=120 and counts["mic"]>=120 and counts["controls"]>=2,counts
            assert "VRAUDIO_CONNECTED" in p.stdout and "mic_actual=1" in p.stdout and "VRAUDIO_STOPPED" in p.stdout,p.stdout
            age=[line.split() for line in p.stdout.splitlines() if line.startswith("VRAUDIO_AGE_V1 ")]
            assert age and all(len(row)==6 and row[4:]==["1","END_AGE"] and
                               all(v.isdecimal() for v in row[1:4]) for row in age),p.stdout
            assert all(int(row[1])>0 for row in age),age
            assert all(all(int(b[i])>=int(a[i]) for i in (2,3)) and int(b[1])>int(a[1])
                       for a,b in zip(age,age[1:])),age
        elif mode=="mic_only":
            assert p.returncode==0,(p.stdout,p.stderr)
            assert counts["playback"]==0 and counts["mic"]>=2 and "mic_route=none" in p.stdout,counts
        elif mode=="heartbeat":
            assert p.returncode==0,(p.stdout,p.stderr)
            assert 11.2<=elapsed<14.6,(elapsed,p.stdout,p.stderr)
            assert counts["playback"]>=100 and "VRAUDIO_STOPPED" in p.stdout,counts
        elif mode in ("silent","late_status"):
            assert p.returncode!=0 and "phone audio status timeout" in p.stderr,(mode,p.stdout,p.stderr)
            assert 2.3<=elapsed<3.6,(mode,elapsed,p.stdout,p.stderr)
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

def run_named_pipe_case(exe,wrong_parent=False):
    """Real helper entry point, local synthetic token and loopback only."""
    import os
    k=ctypes.WinDLL("kernel32",use_last_error=True)
    k.CreateNamedPipeW.argtypes=[wintypes.LPCWSTR,wintypes.DWORD,wintypes.DWORD,wintypes.DWORD,wintypes.DWORD,wintypes.DWORD,wintypes.DWORD,ctypes.c_void_p]
    k.CreateNamedPipeW.restype=wintypes.HANDLE
    k.ConnectNamedPipe.argtypes=[wintypes.HANDLE,ctypes.c_void_p];k.ConnectNamedPipe.restype=wintypes.BOOL
    k.GetNamedPipeClientProcessId.argtypes=[wintypes.HANDLE,ctypes.POINTER(wintypes.ULONG)]
    k.GetCurrentProcess.restype=wintypes.HANDLE
    k.GetProcessTimes.argtypes=[wintypes.HANDLE,*([ctypes.POINTER(wintypes.FILETIME)]*4)]
    k.WriteFile.argtypes=[wintypes.HANDLE,ctypes.c_void_p,wintypes.DWORD,ctypes.POINTER(wintypes.DWORD),ctypes.c_void_p];k.ReadFile.argtypes=k.WriteFile.argtypes
    k.CloseHandle.argtypes=[wintypes.HANDLE]
    name="VRFusion-AudioLease-"+uuid.uuid4().hex
    # Match the production protected, current-user-only DACL. The SID is
    # used in memory solely for this test object, never printed or retained.
    a=ctypes.WinDLL("advapi32",use_last_error=True)
    a.OpenProcessToken.argtypes=[wintypes.HANDLE,wintypes.DWORD,ctypes.POINTER(wintypes.HANDLE)]
    a.GetTokenInformation.argtypes=[wintypes.HANDLE,wintypes.DWORD,ctypes.c_void_p,wintypes.DWORD,ctypes.POINTER(wintypes.DWORD)]
    a.ConvertSidToStringSidW.argtypes=[ctypes.c_void_p,ctypes.POINTER(wintypes.LPWSTR)]
    a.ConvertStringSecurityDescriptorToSecurityDescriptorW.argtypes=[wintypes.LPCWSTR,wintypes.DWORD,ctypes.POINTER(ctypes.c_void_p),ctypes.c_void_p]
    k.LocalFree.argtypes=[ctypes.c_void_p];k.LocalFree.restype=ctypes.c_void_p
    class SecurityAttributes(ctypes.Structure):
        _fields_=[("length",wintypes.DWORD),("descriptor",ctypes.c_void_p),("inherit",wintypes.BOOL)]
    token=wintypes.HANDLE();size=wintypes.DWORD();sid=wintypes.LPWSTR();descriptor=ctypes.c_void_p()
    assert a.OpenProcessToken(k.GetCurrentProcess(),8,ctypes.byref(token))
    try:
        a.GetTokenInformation(token,1,None,0,ctypes.byref(size));assert size.value>0
        token_user=ctypes.create_string_buffer(size.value)
        assert a.GetTokenInformation(token,1,token_user,size,ctypes.byref(size))
        assert a.ConvertSidToStringSidW(ctypes.cast(token_user,ctypes.POINTER(ctypes.c_void_p))[0],ctypes.byref(sid))
        assert a.ConvertStringSecurityDescriptorToSecurityDescriptorW("D:P(A;;0x0012008B;;;"+sid.value+")",1,ctypes.byref(descriptor),None)
        security=SecurityAttributes(ctypes.sizeof(SecurityAttributes),descriptor,False)
        handle=k.CreateNamedPipeW("\\\\.\\pipe\\"+name,0x80003,9,1,128,128,0,ctypes.byref(security))
    finally:
        if descriptor.value:k.LocalFree(descriptor)
        if sid:k.LocalFree(ctypes.cast(sid,ctypes.c_void_p))
        k.CloseHandle(token)
    assert handle and handle!=ctypes.c_void_p(-1).value
    stamps=[wintypes.FILETIME() for _ in range(4)]
    assert k.GetProcessTimes(k.GetCurrentProcess(),*[ctypes.byref(x) for x in stamps])
    created=(stamps[0].dwHighDateTime<<32)|stamps[0].dwLowDateTime
    with tempfile.TemporaryDirectory(prefix="audio-lease-pipe-") as temp:
        listener=socket.socket();listener.bind(("127.0.0.1",0));listener.listen(1);listener.settimeout(4)
        stop=pathlib.Path(temp)/"stop";port=listener.getsockname()[1]
        p=subprocess.Popen([exe,"--host","127.0.0.1","--port",str(port),"--stop-file",str(stop),"--synthetic-test","--mic","--seconds","5","--parent-pid",str(os.getpid()),"--parent-filetime",str(created+(1 if wrong_parent else 0)),"--lease-pipe",name],stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,stderr=subprocess.PIPE,creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            if wrong_parent:
                stdout,stderr=p.communicate(timeout=3);assert p.returncode!=0 and b"parent identity changed" in stderr and b"VRAUDIO_CONNECTED" not in stdout
                print("named_pipe_wrong_parent PASS");return
            deadline=time.monotonic()+3
            while True:
                if k.ConnectNamedPipe(handle,None) or ctypes.get_last_error()==535:break
                assert ctypes.get_last_error()==536 and p.poll() is None and time.monotonic()<deadline
                time.sleep(.01)
            pid=wintypes.ULONG();assert k.GetNamedPipeClientProcessId(handle,ctypes.byref(pid)) and pid.value==p.pid
            data=ctypes.create_string_buffer((TOKEN+"\n").encode());count=wintypes.DWORD()
            assert k.WriteFile(handle,data,33,ctypes.byref(count),None) and count.value==33
            ack=ctypes.create_string_buffer(1)
            while not k.ReadFile(handle,ack,1,ctypes.byref(count),None):
                assert ctypes.get_last_error()==232 and time.monotonic()<deadline;time.sleep(.01)
            assert count.value==1 and ack.raw==b"\1"
            conn,_=listener.accept()
            with conn:
                conn.settimeout(2);assert exact(conn,38)==("VRA1 "+TOKEN+"\n").encode();conn.sendall(b"VRA1 OK\n")
                assert HEADER.unpack(exact(conn,HEADER.size))==(b"VRA1",3,0,0,2)
                conn.sendall(packet(4,1,0,2));stop.touch();stdout,stderr=p.communicate(timeout=3)
                assert p.returncode==0 and b"VRAUDIO_CONNECTED" in stdout and b"VRAUDIO_STOPPED" in stdout,(stdout,stderr)
            print("named_pipe_auth PASS")
        finally:
            if p.poll() is None:p.kill();p.wait(timeout=3)
            listener.close();k.CloseHandle(handle)

if __name__=="__main__":
    ap=argparse.ArgumentParser();ap.add_argument("--exe",required=True);a=ap.parse_args()
    # Invalid render diagnostics must fail before any lease/network/endpoint access.
    for args in (["--mic"], ["--mic-render-endpoint","fixture"],
                 ["--mic","--mic-render-endpoint","fixture","--playback-endpoint","other"],
                 ["--mic","--mic-render-endpoint","fixture","--synthetic-test"],
                 ["--mic","--mic-render-endpoint","fixture","--render-clock-evidence"]):
        p=subprocess.run([a.exe,"--host","127.0.0.1","--stop-file","fixture.stop","--render-clock-evidence",*args],
                         stdin=subprocess.DEVNULL,capture_output=True,timeout=3,creationflags=subprocess.CREATE_NO_WINDOW)
        assert p.returncode!=0 and b"VRAUDIO_CONNECTED" not in p.stdout and (b"render clock diagnostic" in p.stderr or b"invalid audio directions" in p.stderr), (args,p.stdout,p.stderr)
    print("render_clock_argument_guards PASS")
    run_pre_auth_cases(a.exe)
    run_named_pipe_case(a.exe)
    run_named_pipe_case(a.exe,wrong_parent=True)
    for mode in ("ok","mic_only","reject","malformed","silent","late_status","refused","heartbeat"):run_case(a.exe,mode)
