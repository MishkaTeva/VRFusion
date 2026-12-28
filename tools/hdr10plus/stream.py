"""VRFusion SDR -> PQ HDR10+ streaming helper. No external dependencies except NumPy.
Output is a checked HEVC Annex-B access unit per input frame, never guessed bytes.
"""
from __future__ import annotations
import argparse, ctypes, os, queue, re, socket, subprocess, sys, threading, time, zlib
from collections import deque
from dataclasses import dataclass
from fractions import Fraction
from functools import lru_cache
from typing import BinaryIO
import numpy as np

# SMPTE ST 2094-40:2020  section 8.5.4 AppVersion 1: the labels 5 and 10
# are reserved code values, not CFD samples; label 99 uses rank 99.98%.
PERCENTILES=(1,5,10,25,50,75,90,95,99)
PERCENTILE_RANKS=((1,100),None,None,(25,100),(50,100),(75,100),(90,100),(95,100),(4999,5000))
SAMPLE_STRIDE=12
MAX_LIVE_FPS=60
NOMINAL_NITS=203
MAX_PACKET=8*1024*1024
MAX_PENDING=8
MAX_LINE=4096
MAX_HEADER_LINES=64
MAX_HEADER_BYTES=64*1024
# BT.709 RGB (D65) -> BT.2020 RGB (D65), in linear light.
M=np.array([[.6274039,.3292830,.0433131],[.0690973,.9195404,.0113623],[.0163914,.0880133,.8955953]],dtype=np.float32)
X=np.arange(256,dtype=np.float32)/255
LUT=np.where(X<=.04045,X/12.92,((X+.055)/1.055)**2.4)*np.float32(NOMINAL_NITS*10) # normalized 100000 = 10000 nits
LUT=np.asarray(LUT,dtype=np.float32)
COLOR_FILTER='format=gbrp,zscale=pin=709:tin=iec61966-2-1:min=gbr:rin=full:p=2020:t=smpte2084:m=2020_ncl:r=limited:npl=203,format=p010le'
MASTERING='G(8500,39850)B(6550,2300)R(35400,14600)WP(15635,16450)L(2030000,1)'
RECORD=re.compile(rb'^0,\s*(-?\d+),\s*(-?\d+),\s*(\d+),\s*(\d+),\s*0x([0-9a-fA-F]{8})(?:,.*)?\r?\n$')
START_CODE=re.compile(rb'\x00\x00(?:\x00)?\x01')

class StreamError(RuntimeError): pass
class Stopped(Exception): pass
@dataclass(frozen=True)
class Stats:
    maxscl: tuple[int,int,int]
    average: int
    percentiles: tuple[int,...]
    fraction: int

@lru_cache(maxsize=6)
def sample_coordinates(width:int,height:int,stride:int):
    # One deterministic stratified sample per tile, jittered within each tile
    # rather than aliasing a repeating pattern on a fixed lattice.
    rows=np.arange(0,height,stride)[:,None];cols=np.arange(0,width,stride)[None,:]
    shape=(rows.shape[0],cols.shape[1]);rng=np.random.default_rng(42)
    yy=rows+np.floor(rng.random(shape)*np.minimum(stride,height-rows)).astype(np.int32)
    xx=cols+np.floor(rng.random(shape)*np.minimum(stride,width-cols)).astype(np.int32)
    return yy,xx

def measure(frame: bytes|bytearray|memoryview,width:int,height:int,stride:int=SAMPLE_STRIDE)->Stats:
    if width<=0 or height<=0 or len(frame)!=width*height*4 or stride<1:raise StreamError('invalid raw frame size')
    arr=np.frombuffer(frame,dtype=np.uint8).reshape(height,width,4)
    if stride==1:rgb=arr[:,:,:3]
    else:
        yy,xx=sample_coordinates(width,height,stride);rgb=arr[yy,xx,:3]
    r,g,b=(LUT[rgb[:,:,i]] for i in range(3))
    # Separate vectors avoid BLAS thread fan-out and a large temporary matrix.
    rr=r*M[0,0]+g*M[0,1]+b*M[0,2]
    gg=r*M[1,0]+g*M[1,1]+b*M[1,2]
    bb=r*M[2,0]+g*M[2,1]+b*M[2,2]
    maxscl=tuple(int(np.rint(v.max())) for v in (rr,gg,bb))
    mx=np.maximum(np.maximum(rr,gg),bb)
    bins=np.clip(np.rint(mx),0,NOMINAL_NITS*10).astype(np.int32)
    hist=np.bincount(bins.ravel(),minlength=NOMINAL_NITS*10+1)
    cumul=np.cumsum(hist); n=mx.size
    pct=[]
    for i,rank in enumerate(PERCENTILE_RANKS):
        if rank is None:
            pct.append(0 if i==1 else 255) # reserved App1 wire values, not invented statistics
        else:
            numerator,denominator=rank
            pct.append(int(np.searchsorted(cumul,(numerator*n+denominator-1)//denominator)))
    #  section 8.6: zero explicitly means FractionBrightPixels was not calculated.
    # Nonzero requires the weighted, smoothed luminance calculation in
    #  section 10.4; maxRGB peak equality is not that calculation. No invented value.
    return Stats(maxscl,int(np.rint(mx.mean(dtype=np.float64))),tuple(pct),0)

def t35_payload(s:Stats)->bytes:
    if len(s.maxscl)!=3 or len(s.percentiles)!=len(PERCENTILES) or not all(0<=v<=NOMINAL_NITS*10 for v in (*s.maxscl,s.average,*s.percentiles)) or s.fraction!=0:
        raise StreamError('unrepresentable luminance statistics')
    peak=max(s.maxscl)
    measured=tuple(v for i,v in enumerate(s.percentiles) if i not in (1,2))
    if s.percentiles[1:3]!=(0,255) or s.average>peak or any(v>peak for v in measured) or tuple(sorted(measured))!=measured:
        raise StreamError('inconsistent AppVersion 1 distribution/reserved slots')
    fields=[(1,8),(1,2),(0,27),(0,1)] + [(v,17) for v in s.maxscl] + [(s.average,17),(len(PERCENTILES),4)]
    for p,v in zip(PERCENTILES,s.percentiles):fields.extend(((p,7),(v,17)))
    fields.extend(((s.fraction,10),(0,1),(0,1),(0,1))) # no optional peak grids / invented tone mapping curves
    bits=''.join(format(v,f'0{n}b') for v,n in fields)
    bits+='0'*((-len(bits))%8)
    return bytes.fromhex('b5 00 3c 00 01 04')+int(bits,2).to_bytes(len(bits)//8,'big')

def escape_rbsp(rbsp:bytes)->bytes:
    # SEI is tiny: emulation prevention keeps the Annex B parser unambiguous.
    out=bytearray(); zero=0
    for v in rbsp:
        if zero>=2 and v<=3:out.append(3);zero=0
        out.append(v);zero=zero+1 if v==0 else 0
    return bytes(out)

def registered_t35_present(nal:bytes)->bool:
    # Strictly parse any existing SEI; never append a second HDR10+ payload.
    rbsp=bytearray(); zero=0
    for idx,v in enumerate(nal):
        if zero>=2 and v==3:
            if idx+1>=len(nal) or nal[idx+1]>3:raise StreamError('invalid SEI emulation prevention byte')
            zero=0;continue
        rbsp.append(v);zero=zero+1 if v==0 else 0
    # Compute the trailing-byte position once, not a copied suffix per SEI field.
    trailing=len(rbsp)
    while trailing and rbsp[trailing-1]==0:trailing-=1
    i=0
    while i<len(rbsp):
        if i+1==trailing and rbsp[i]==0x80:return False
        def number():
            nonlocal i
            n=0
            while i<len(rbsp) and rbsp[i]==255:n+=255;i+=1
            if i>=len(rbsp):raise StreamError('truncated SEI field')
            n+=rbsp[i];i+=1;return n
        typ=number();size=number()
        if i+size>len(rbsp):raise StreamError('truncated existing SEI')
        if typ==4 and size>=6 and rbsp[i:i+6]==bytes.fromhex('b5 00 3c 00 01 04'):return True
        i+=size
    raise StreamError('missing SEI trailing bits')

def insert_sei(packet:bytes,s:Stats)->bytes:
    # Prefix SEI NAL type 39; registered user data payload type 4.
    # One single-layer picture with exactly one first slice must be present.
    first=None; first_slices=0; terminal=0
    # At most two matches live at once, even for an AU with many NALs.
    starts=START_CODE.finditer(packet)
    a=next(starts,None)
    if a is None or a.start()!=0:raise StreamError('invalid Annex B packet')
    while a is not None:
        following=next(starts,None)
        i=a.end()
        end=following.start() if following is not None else len(packet)
        while end>i and packet[end-1]==0:end-=1
        if end-i<2:raise StreamError('truncated NAL header')
        typ=(packet[i]>>1)&63
        if packet[i]&0x80 or ((packet[i]&1)<<5)|(packet[i+1]>>3):raise StreamError('invalid/multilayer HEVC')
        if not packet[i+1]&7:raise StreamError('invalid temporal id')
        if terminal==37 or (terminal==36 and typ!=37):raise StreamError('NAL after picture terminator')
        # HEVC EOS/EOB have no RBSP. They may follow a picture, not replace it.
        if typ in (36,37):
            if first is None or end-i!=2 or packet[i+1]&7!=1:raise StreamError('invalid picture terminator')
            terminal=typ;a=following
            continue
        if end-i<3:raise StreamError('truncated NAL')
        if 22<=typ<=31:raise StreamError('reserved HEVC VCL NAL type')
        if typ in (39,40) and registered_t35_present(packet[i+2:end]):raise StreamError('unexpected preexisting HDR10+ metadata')
        if typ<=31:
            if first is None:
                if not packet[i+2]&0x80:raise StreamError('packet starts with a non-first slice')
                first=a.start()
            if packet[i+2]&0x80:first_slices+=1
        a=following
    if first is None or first_slices!=1:raise StreamError('packet not exactly one HEVC picture')
    p=t35_payload(s);sei=b'\x00\x00\x00\x01\x4e\x01'+escape_rbsp(bytes((4,len(p)))+p+b'\x80')
    return packet[:first]+sei+packet[first:]

def read_exact(stream:BinaryIO,size:int)->bytes:
    out=bytearray(size);v=memoryview(out);n=0
    while n<size:
        got=stream.readinto(v[n:])
        if not got:raise EOFError(f'truncated payload {n}/{size}')
        n+=got
    return bytes(out)

def read_packet(stream:BinaryIO,expected:int,fps:Fraction)->bytes|None:
    saw_tb=False
    header_lines=0;header_bytes=0
    while True:
        line=stream.readline(MAX_LINE+1)
        if not line:return None
        if len(line)>MAX_LINE or not line.endswith(b'\n'):raise StreamError('invalid framecrc header length')
        if line.startswith(b'#'):
            if expected!=0:raise StreamError('unexpected framecrc header in stream')
            # Bound the startup preamble as a whole, not only individual lines.
            # The single-stream encoder emits exactly one stream-zero timebase.
            header_lines+=1;header_bytes+=len(line)
            if header_lines>MAX_HEADER_LINES or header_bytes>MAX_HEADER_BYTES:
                raise StreamError('framecrc header budget exceeded')
            # A timebase directive is not a free-form comment: reject malformed
            # spelling and foreign streams even after a valid stream-zero line.
            if re.match(rb'#tb(?:[\s:]|$)',line):
                if not line.startswith(b'#tb 0:'):raise StreamError('invalid encoder timebase')
                if saw_tb:raise StreamError('duplicate encoder timebase')
                # FFmpeg framecrc prints an AVRational as numerator/denominator.
                # Parse only bounded positive int32 components. Passing raw text
                # to Fraction would allow short scientific exponents to expand
                # into enormous integers before the rate check.
                rational=re.fullmatch(rb'([0-9]{1,10})/([0-9]{1,10})',line.split(b':',1)[1].strip())
                if rational is None:raise StreamError('invalid encoder timebase')
                num,den=map(int,rational.groups())
                if not (0<num<=2147483647 and 0<den<=2147483647):raise StreamError('invalid encoder timebase')
                tb=Fraction(num,den)
                if tb!=1/fps:raise StreamError(f'unexpected encoder timebase {tb}')
                saw_tb=True
            continue
        break
    if expected==0 and not saw_tb:raise StreamError('missing encoder timebase')
    m=RECORD.fullmatch(line)
    if m is None:raise StreamError('invalid framecrc record')
    dts,pts,duration,size,checksum=(int(v,16 if i==4 else 10) for i,v in enumerate(m.groups()))
    if pts!=expected or dts!=expected or duration!=1:raise StreamError(f'frame identity mismatch: {pts}/{dts}/{duration} vs {expected}')
    if not 4<=size<=MAX_PACKET:raise StreamError('encoded packet size out of bounds')
    packet=read_exact(stream,size)
    if zlib.adler32(packet,0)!=checksum or not (packet.startswith(b'\x00\x00\x01') or packet.startswith(b'\x00\x00\x00\x01')):
        raise StreamError('encoded packet checksum/Annex B mismatch')
    return packet

def ffmpeg_args(ffmpeg:str,width:int,height:int,fps:Fraction,bitrate:int)->list[str]:
    rate=f'{fps.numerator}/{fps.denominator}'; gop=max(1,round(float(fps)/4))
    bufsize=max(2,round(bitrate*2/max(1.0,float(fps))))
    rate_args=['-rc','constqp','-qp','18'] if not bitrate else ['-b:v',f'{bitrate}M','-maxrate',f'{round(bitrate*1.5)}M','-bufsize',f'{bufsize}M']
    return [ffmpeg,'-hide_banner','-loglevel','error','-nostdin','-nostats','-f','rawvideo','-pixel_format','rgba','-video_size',f'{width}x{height}','-framerate',rate,
      '-mastering_display',MASTERING,'-content_light','203,203','-i','pipe:0','-vf',COLOR_FILTER,'-pix_fmt','p010le','-sws_flags','fast_bilinear',
      '-c:v','hevc_nvenc','-profile:v','main10','-preset','p1','-tune','ull','-zerolatency','1','-bf','0','-rc-lookahead','0','-aud','1',
      '-color_primaries','bt2020','-color_trc','smpte2084','-colorspace','bt2020nc','-color_range','tv',*rate_args,
      '-g',str(gop),'-forced-idr','1','-fps_mode','passthrough','-bsf:v','dump_extra=freq=keyframe','-map','0:v:0','-f','tee',
      '[f=framecrc:flush_packets=1]pipe:1|[f=hevc:flush_packets=1]pipe:1']

class KillJob:
    """Windows job with kill-on-close, so launcher termination cannot orphan NVENC."""
    def __init__(self,proc):
        self.handle=None
        if os.name!='nt':return
        from ctypes import wintypes as w
        k=ctypes.WinDLL('kernel32',use_last_error=True);self.k=k
        class Basic(ctypes.Structure):
            _fields_=[('PerProcessUserTimeLimit',ctypes.c_longlong),('PerJobUserTimeLimit',ctypes.c_longlong),('LimitFlags',w.DWORD),('MinimumWorkingSetSize',ctypes.c_size_t),('MaximumWorkingSetSize',ctypes.c_size_t),('ActiveProcessLimit',w.DWORD),('Affinity',ctypes.c_size_t),('PriorityClass',w.DWORD),('SchedulingClass',w.DWORD)]
        class Io(ctypes.Structure):_fields_=[(x,ctypes.c_ulonglong) for x in ('ReadOperationCount','WriteOperationCount','OtherOperationCount','ReadTransferCount','WriteTransferCount','OtherTransferCount')]
        class Ext(ctypes.Structure):_fields_=[('BasicLimitInformation',Basic),('IoInfo',Io),('ProcessMemoryLimit',ctypes.c_size_t),('JobMemoryLimit',ctypes.c_size_t),('PeakProcessMemoryUsed',ctypes.c_size_t),('PeakJobMemoryUsed',ctypes.c_size_t)]
        k.CreateJobObjectW.argtypes=[ctypes.c_void_p,w.LPCWSTR];k.CreateJobObjectW.restype=w.HANDLE
        k.SetInformationJobObject.argtypes=[w.HANDLE,ctypes.c_int,ctypes.c_void_p,w.DWORD];k.SetInformationJobObject.restype=w.BOOL
        k.AssignProcessToJobObject.argtypes=[w.HANDLE,w.HANDLE];k.AssignProcessToJobObject.restype=w.BOOL
        k.CloseHandle.argtypes=[w.HANDLE];k.CloseHandle.restype=w.BOOL
        self.handle=k.CreateJobObjectW(None,None)
        if not self.handle:raise ctypes.WinError(ctypes.get_last_error())
        e=Ext();e.BasicLimitInformation.LimitFlags=0x2000
        if not k.SetInformationJobObject(self.handle,9,ctypes.byref(e),ctypes.sizeof(e)) or not k.AssignProcessToJobObject(self.handle,int(proc._handle)):
            err=ctypes.get_last_error();self.close();raise ctypes.WinError(err)
    def close(self):
        if self.handle:self.k.CloseHandle(self.handle);self.handle=None

def raw_frames(path:str,size:int):
    with open(path,'rb',buffering=0) as src:
        buf=bytearray(size);view=memoryview(buf)
        while True:
            n=0
            while n<size:
                got=src.readinto(view[n:])
                if not got:
                    if n:raise StreamError(f'truncated raw input {n}/{size}')
                    return
                n+=got
            yield view

def selected(index:int,source_fps:Fraction,fps:Fraction)->bool:
    if index==0:return True
    return (index*fps//source_fps)!=((index-1)*fps//source_fps)

def write_all(dst,data):
    v=memoryview(data)
    while v:
        n=dst.write(v)
        if not n:raise StreamError('short write')
        v=v[n:]

@dataclass
class Metrics:
    frames:int=0; raw_seen:int=0; started:float=0; stats_ms:float=0; stats_max_ms:float=0; queue_max:int=0
    relay_ms:float=0; relay_max_ms:float=0; lag_max_ms:float=0; lag_sum_ms:float=0

def run_pipeline(ffmpeg,width,height,source_fps,fps,bitrate,frames,send,*,stop_file=None,baseline_send=None,diagnostics=True)->Metrics:
    """frames yields complete raw RGBA frames; send consumes exactly one HEVC AU.
    Default queue bounded; no source frame is reused or extra frame encoded. Producer and consumer share seq identity.
    """
    pending=queue.Queue(MAX_PENDING); errors=queue.Queue(); done=threading.Event(); stop=threading.Event(); metrics=Metrics(started=time.perf_counter())
    proc=subprocess.Popen(ffmpeg_args(ffmpeg,width,height,fps,bitrate),stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,bufsize=0)
    job=None; err_tail=deque(maxlen=10); out=None; started_threads=[]
    try:
        job=KillJob(proc)
        # Buffered reader is necessary for readline interleaved with binary payload; a single consumer reads both.
        import io
        out=io.BufferedReader(proc.stdout,64*1024)
        def fail(exc):
            errors.put(exc);stop.set()
            if proc.poll() is None:proc.terminate()
        def produce():
            try:
                seq=0
                for idx,frame in enumerate(frames):
                    if stop.is_set():break
                    metrics.raw_seen=idx+1
                    if not selected(idx,source_fps,fps):continue
                    t=time.perf_counter(); stats=measure(frame,width,height);elapsed=(time.perf_counter()-t)*1000
                    metrics.stats_ms+=elapsed;metrics.stats_max_ms=max(metrics.stats_max_ms,elapsed)
                    try:pending.put((seq,stats,t),timeout=2)
                    except queue.Full:raise StreamError('bounded frame metadata queue saturated')
                    metrics.queue_max=max(metrics.queue_max,pending.qsize())
                    write_all(proc.stdin,frame);seq+=1
            except Exception as e:
                if not stop.is_set():fail(e)
            finally:
                try:proc.stdin.close()
                except OSError:pass
                done.set()
        def stderr():
            try:
                for line in iter(proc.stderr.readline,b''):
                    err_tail.append(line.decode('utf-8','replace').strip())
            except (OSError,ValueError):
                if not stop.is_set():raise
        def watcher():
            while not stop.wait(.1):
                if stop_file and os.path.exists(stop_file):
                    stop.set()
                    if proc.poll() is None:proc.terminate()
                    return
        for fn in (produce,stderr,watcher):
            t=threading.Thread(target=fn,daemon=True)
            t.start()
            started_threads.append(t)
        while not stop.is_set():
            packet=read_packet(out,metrics.frames,fps)
            if packet is None:break
            try:seq,stats,t=pending.get_nowait()
            except queue.Empty:raise StreamError('encoder output without source frame')
            if seq!=metrics.frames:raise StreamError('metadata sequence mismatch')
            now=time.perf_counter(); au=insert_sei(packet,stats);elapsed=(time.perf_counter()-now)*1000
            metrics.relay_ms+=elapsed;metrics.relay_max_ms=max(metrics.relay_max_ms,elapsed)
            if baseline_send:baseline_send(packet)
            send(au);metrics.frames+=1
            lag=(time.perf_counter()-t)*1000;metrics.lag_sum_ms+=lag;metrics.lag_max_ms=max(metrics.lag_max_ms,lag)
            if diagnostics and metrics.frames%max(1,round(float(fps)))==0:
                print(f'HDR10PLUS frames={metrics.frames} fps={metrics.frames/(time.perf_counter()-metrics.started):.1f} stats_ms={metrics.stats_ms/metrics.frames:.3f} relay_ms={metrics.relay_ms/metrics.frames:.3f} queue_max={metrics.queue_max}',file=sys.stderr,flush=True)
        if not errors.empty():raise errors.get()
        if stop.is_set():raise Stopped()
        if not done.wait(2):raise StreamError('encoder ended before raw input')
        if proc.wait(timeout=2)!=0:raise StreamError('NVENC failed: '+' | '.join(err_tail))
        if not pending.empty():raise StreamError('encoder lost source frames')
        if not metrics.frames:raise StreamError('no encoded pictures')
        return metrics
    except (StreamError,EOFError,OSError) as exc:
        # A deliberate cancellation can interrupt any packet boundary; never forward a partial AU.
        if stop.is_set() and errors.empty() and stop_file and os.path.exists(stop_file):raise Stopped() from None
        if not errors.empty():raise errors.get() from exc
        raise
    finally:
        stop.set()
        try:
            try:
                if proc.poll() is None:
                    proc.terminate()
                    try:proc.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait(timeout=2)
            finally:
                # The owned kill-on-close Job must be released even if ending
                # the child fails; do it before waiting on its pipe workers.
                if job:job.close()
        finally:
            try:
                for pipe in (proc.stdin,out,proc.stdout,proc.stderr):
                    if pipe is not None:
                        try:pipe.close()
                        except (OSError,ValueError):pass
            finally:
                # Thread.start can fail partway through setup. Never join a
                # thread that did not start or let such a failure skip Job.close.
                for t in started_threads:t.join(timeout=2)

def rate(s):
    try:r=Fraction(s)
    except (ValueError,ZeroDivisionError):raise argparse.ArgumentTypeError('invalid FPS')
    if not 1<=r<=240:raise argparse.ArgumentTypeError('FPS outside 1..240')
    return r

def main(argv=None):
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--ffmpeg',required=True);p.add_argument('--input',required=True);p.add_argument('--width',type=int,default=2160);p.add_argument('--height',type=int,default=1080);p.add_argument('--source-fps',type=rate,default=Fraction(120));p.add_argument('--fps',type=rate,required=True);p.add_argument('--bitrate',type=int,default=50);p.add_argument('--host');p.add_argument('--port',type=int,default=6004);p.add_argument('--output');p.add_argument('--stop-file')
    a=p.parse_args(argv)
    if (a.host is None)==(a.output is None) or a.fps>min(a.source_fps,MAX_LIVE_FPS) or not (256<=a.width<=7680 and 256<=a.height<=4320 and a.width%2==a.height%2==0) or not (a.bitrate==0 or 5<=a.bitrate<=150) or not 1<=a.port<=65535:p.error('invalid dimensions, rate (experimental HDR10+ cap 60 FPS), bitrate, port or output selection')
    try:
        if a.stop_file and os.path.exists(a.stop_file):return 0
        if a.host:
            with socket.create_connection((a.host,a.port),timeout=3) as sock:
                sock.settimeout(2);sock.setsockopt(socket.IPPROTO_TCP,socket.TCP_NODELAY,1)
                run_pipeline(a.ffmpeg,a.width,a.height,a.source_fps,a.fps,a.bitrate,raw_frames(a.input,a.width*a.height*4),sock.sendall,stop_file=a.stop_file)
        else:
            with open(a.output,'xb') as f:run_pipeline(a.ffmpeg,a.width,a.height,a.source_fps,a.fps,a.bitrate,raw_frames(a.input,a.width*a.height*4),lambda b:write_all(f,b),stop_file=a.stop_file)
        return 0
    except (Stopped,KeyboardInterrupt):return 0
    except Exception as e:print(f'HDR10PLUS FAILED: {e}',file=sys.stderr,flush=True);return 1

if __name__=='__main__':raise SystemExit(main())
