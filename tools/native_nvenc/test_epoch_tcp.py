"""Offline production-protocol GPU producer/consumer epoch test, no SteamVR.
Requires tests/test_gpu_stream_native.cpp fixture compiled with MSVC, actual NVIDIA GPU,
production helper, FFmpeg and ffprobe. Use only when live VR/ADB-forward is stopped.
Binds localhost TCP 6004 exclusively; failure to bind aborts before starting either child.
"""
import argparse,itertools,json,os,queue,re,socket,subprocess,threading,time
from pathlib import Path
from fractions import Fraction

def lines(proc):
    q=queue.Queue()
    def read():
        for line in proc.stdout:q.put(line)
        q.put(None)
    threading.Thread(target=read,daemon=True).start()
    return q

def run_pair(producer,consumer,d,fps,codec):
    path=d/f'epoch-{fps}.{codec}';stop=d/f'epoch-{fps}.stop';errors=[];rx=[];timer=None;p=c=None
    listener=socket.socket();listener.bind(('127.0.0.1',6004));listener.listen(1);listener.settimeout(12)
    def receive():
        try:
            conn,_=listener.accept()
            with conn,path.open('xb') as f:
                conn.settimeout(8)
                while True:
                    b=conn.recv(65536)
                    if not b:break
                    f.write(b)
            rx.append(path.stat().st_size)
        except Exception as exc:errors.append(str(exc))
        finally:listener.close()
    t=threading.Thread(target=receive,daemon=True);t.start()
    try:
        p=subprocess.Popen([producer,'--serve'],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True);pq=lines(p)
        assert pq.get(timeout=5).strip()=='READY'
        c=subprocess.Popen([consumer,'--host','127.0.0.1','--port','6004','--fps',str(fps),'--bitrate','50','--stop-file',str(stop),'--seconds','0','--codec',codec],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True);cq=lines(c)
        log=[];deadline=time.monotonic()+15
        while time.monotonic()<deadline:
            try:line=cq.get(timeout=.5)
            except queue.Empty:continue
            if line is None:break
            log.append(line);print(f'[{fps}] {line}',end='',flush=True)
            if float(fps)==60 and 'GPU_NATIVE_EPOCH epoch=4' in line:
                timer=threading.Timer(1.5,lambda:stop.write_text('stop'));timer.start()
        code=c.wait(timeout=3);p.wait(timeout=3);t.join(timeout=3)
        plog=[]
        while not pq.empty():
            v=pq.get_nowait()
            if v is not None:plog.append(v)
        text=''.join(log);(d/f'epoch-{fps}-log.txt').write_text(text+''.join(plog)+f'\nexit={code}; bytes={rx}; errors={errors}')
        assert not errors and rx and rx[0]>0 and 'GPU_NATIVE_EPOCH epoch=3' in text and 'GPU_NATIVE_EPOCH epoch=4' in text
        if float(fps)!=60:assert code==1 and 'GPU_NATIVE_FAILED' in text # intentional producer STOP
        else:assert code==0 and 'GPU_NATIVE_RESULT' in text # explicit stop-file
        return path
    finally:
        if timer:timer.cancel()
        for proc in (c,p):
            if proc and proc.poll() is None:
                proc.terminate()
                try:proc.wait(timeout=3)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()
        listener.close()

def verify(path,ffmpeg,ffprobe,fps,codec):
    b=path.read_bytes();groups=[]
    for m in re.finditer(rb'\x00\x00(?:\x00)?\x01',b):
        t=b[m.end()]&31 if codec=='h264' else (b[m.end()]>>1)&63
        if t==(9 if codec=='h264' else 35):groups.append([])
        assert groups;groups[-1].append(t)
    rgb=subprocess.check_output([ffmpeg,'-v','error','-threads','4','-framerate',str(fps),'-i',str(path),'-vf',f'format=rgb24,crop=2:2:100:100,setpts=N/({fps}*TB)','-fps_mode','passthrough','-pix_fmt','rgb24','-f','rawvideo','-']);assert len(rgb)==len(groups)*12
    colors=[]
    for i in range(len(groups)):
        r,g,b=rgb[i*12:i*12+3]
        colors.append('green' if g>220 and max(r,b)<25 else 'blue' if b>220 and max(r,g)<25 else 'black' if max(r,g,b)<=12 else f'unknown:{r},{g},{b}')
    runs=[(k,len(list(v))) for k,v in itertools.groupby(colors)];assert [a for a,_ in runs]==['green','black','blue'],runs
    offset=0
    for color,n in runs:
        types=groups[offset]
        if codec=='h264':
            assert {7,8,5}<=set(types),(offset,color,types)
            first=next(i for i,t in enumerate(types) if t in (1,5));assert all(types.index(t)<first for t in (7,8))
        else:
            assert {32,33,34}<=set(types) and any(t in (19,20) for t in types),(offset,color,types)
            first=next(i for i,t in enumerate(types) if t<=31);assert all(types.index(t)<first for t in (32,33,34))
        offset+=n
    report=json.loads(subprocess.check_output([ffprobe,'-v','error','-select_streams','v','-show_streams','-show_frames','-of','json',str(path)]));s=report['streams'][0]
    assert len(report['frames'])==len(groups) and s['has_b_frames']==0 and s['profile']==('High' if codec=='h264' else 'Main') and s['codec_name']==codec and s['color_space']=='bt709' and s['color_transfer']=='iec61966-2-1'
    if codec=='h264':
        # Raw H264 demuxer heuristics can report the field rate (2× frame rate)
        # or default 25fps. Validate actual SPS timing, not that heuristic.
        tr=subprocess.run([ffmpeg,'-hide_banner','-v','info','-i',str(path),'-c','copy','-frames:v','1','-bsf:v','trace_headers','-f','null',os.devnull],capture_output=True,text=True,check=True).stderr
        tick=re.search(r'num_units_in_tick\s+[01]+\s+=\s+(\d+)',tr);scale=re.search(r'time_scale\s+[01]+\s+=\s+(\d+)',tr)
        assert tick and scale and Fraction(int(scale[1]),2*int(tick[1]))==Fraction(str(fps))
    else:assert Fraction(s['r_frame_rate'])==Fraction(str(fps))
    # Scheduling can vary, but each 2-second phase must deliver a realistic count.
    assert float(fps)*1.5<=runs[0][1]<=float(fps)*2.2 and 15<=runs[1][1]<=24 and runs[2][1]>float(fps)*.5
    path.with_suffix('.verify.json').write_text(json.dumps({'frames':len(groups),'runs':runs,'stream':s},indent=2));print('PASS',fps,'frames',len(groups),'runs',runs,'SDR/IDR correct',flush=True)

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--producer',required=True);p.add_argument('--consumer',required=True);p.add_argument('--output-dir',required=True,type=Path);p.add_argument('--ffmpeg',required=True);p.add_argument('--ffprobe',default='ffprobe');p.add_argument('--codec',choices=['hevc','h264'],default='hevc');p.add_argument('--rates',nargs='+',default=['120','60'],help='one or more rates; 60 tests explicit stop, others deliberate producer-stop failure');a=p.parse_args();a.output_dir.mkdir(parents=True,exist_ok=False)
    for fps in a.rates:
        assert 1<=float(fps)<=120
        verify(run_pair(a.producer,a.consumer,a.output_dir,fps,a.codec),a.ffmpeg,a.ffprobe,fps,a.codec)
if __name__=='__main__':main()
