"""Hardware-only native SDR10/PQ/HLG synthetic stream check; no SteamVR or phone.
Requires compiled test_gpu_stream_native --serve fixture, native consumer, ffmpeg/ffprobe.
"""
import argparse, itertools, json, math, os, queue, socket, struct, subprocess, threading, time
from pathlib import Path
from test_epoch_tcp import lines

def reference(rgb,mode):
    if mode=='sdr10':
        r,g,b=rgb; kr,kb=.2126,.0722
    else:
        def lin(v):return v/12.92 if v<=.04045 else ((v+.055)/1.055)**2.4
        v=list(map(lin,rgb));r,g,b=[sum(x*y for x,y in zip(row,v)) for row in ((.627404,.329283,.0433136),(.069097,.919540,.0113612),(.0163916,.0880132,.895595))]
        if mode=='hdr10':
            def pq(v):x=(max(v,0)*.0203)**.1593017578125;return ((.8359375+18.8515625*x)/(1+18.6875*x))**78.84375
            r,g,b=map(pq,(r,g,b))
        else:
            r,g,b=[v*.203 for v in (r,g,b)];lum=.2627*r+.678*g+.0593*b
            scale=lum**(-1/6) if lum else 0
            def hlg(v):return math.sqrt(3*v) if v<=1/12 else .17883277*math.log(12*v-.28466892)+.55991073
            r,g,b=map(hlg,(r*scale,g*scale,b*scale))
        kr,kb=.2627,.0593
    y=kr*r+(1-kr-kb)*g+kb*b
    return [round(64+876*y),round(512+896*(b-y)/(2*(1-kb))),round(512+896*(r-y)/(2*(1-kr)))]
def run_pair(a,mode):
    d=a.output_dir; path=d/f'{mode}.hevc';stop=d/f'{mode}.stop';errors=[];p=c=timer=None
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
        except Exception as exc:errors.append(str(exc))
        finally:listener.close()
    t=threading.Thread(target=receive,daemon=True);t.start()
    try:
        p=subprocess.Popen([a.producer,'--serve-moving' if getattr(a,'moving',False) else '--serve'],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True);pq=lines(p)
        assert pq.get(timeout=5).strip()=='READY'
        c=subprocess.Popen([a.consumer,'--host','127.0.0.1','--port','6004','--fps',str(getattr(a,'fps',120)),'--bitrate','50','--stop-file',str(stop),'--seconds','0','--codec','hevc','--hdr',mode],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True);cq=lines(c)
        log=[];deadline=time.monotonic()+15
        while time.monotonic()<deadline:
            try:line=cq.get(timeout=.5)
            except queue.Empty:continue
            if line is None:break
            log.append(line);print(f'[{mode}] {line}',end='',flush=True)
            if a.explicit_stop and 'GPU_NATIVE_EPOCH epoch=4' in line:
                timer=threading.Timer(1.7,lambda:stop.write_text('stop'));timer.start()
        code=c.wait(timeout=3);p.wait(timeout=3);t.join(timeout=3)
        text=''.join(log);(d/f'{mode}-log.txt').write_text(text+f'\nexit={code}; errors={errors}')
        assert not errors and path.stat().st_size>0 and 'GPU_NATIVE_EPOCH epoch=3' in text and 'GPU_NATIVE_EPOCH epoch=4' in text
        if a.explicit_stop:assert code==0 and 'GPU_NATIVE_RESULT' in text
        else:assert code==1 and 'GPU_NATIVE_FAILED' in text # intentional producer STOP
        return path
    finally:
        if timer:timer.cancel()
        for proc in (c,p):
            if proc and proc.poll() is None:
                proc.terminate()
                try:proc.wait(timeout=3)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()
        listener.close()
def verify(a,mode,path):
    report=json.loads(subprocess.check_output([a.ffprobe,'-v','error','-select_streams','v','-show_streams','-show_frames','-of','json',str(path)]));s=report['streams'][0]
    assert s['profile']=='Main 10' and s['pix_fmt']=='yuv420p10le' and s['color_range']=='tv' and s['has_b_frames']==0,s
    expected={'sdr10':('bt709','iec61966-2-1','bt709'),'hdr10':('bt2020','smpte2084','bt2020nc'),'hlg':('bt2020','arib-std-b67','bt2020nc')}[mode]
    assert (s['color_primaries'],s['color_transfer'],s['color_space'])==expected,s
    side={v['side_data_type'] for f in report['frames'] for v in f.get('side_data_list',[])}
    if mode=='hdr10':
        assert {'Mastering display metadata','Content light level metadata'}<=side,side
        metadata=[v for f in report['frames'] for v in f.get('side_data_list',[])]
        assert any(v.get('max_luminance')=='2030000/10000' and v.get('min_luminance')=='1/10000' and v.get('red_x')=='35400/50000' and v.get('green_x')=='8500/50000' and v.get('blue_x')=='6550/50000' for v in metadata)
        assert any(v.get('max_content')==203 and v.get('max_average')==203 for v in metadata)
    else:assert not ({'Mastering display metadata','Content light level metadata'}&side),side
    raw=subprocess.check_output([a.ffmpeg,'-v','error','-threads','4','-i',str(path),'-vf','crop=2:2:100:100,format=yuv420p10le','-fps_mode','passthrough','-pix_fmt','yuv420p10le','-f','rawvideo','-'])
    assert len(raw)==12*len(report['frames'])
    refs={name:reference(rgb,mode) for name,rgb in [('green',(0,1,0)),('black',(0,0,0)),('blue',(0,0,1))]}
    vals=[]
    for y0,y1,y2,y3,u,v in struct.iter_unpack('<6H',raw):
        pix=[(y0+y1+y2+y3)/4,u,v]
        diffs={k:max(abs(x-y) for x,y in zip(pix,r)) for k,r in refs.items()}
        color=min(diffs,key=diffs.get)
        assert diffs[color]<=32,(mode,pix,refs,diffs)
        vals.append(color)
    runs=[(k,len(list(v))) for k,v in itertools.groupby(vals)]
    assert [k for k,_ in runs]==['green','black','blue'],runs
    assert 180<=runs[0][1]<=264 and 15<=runs[1][1]<=24 and runs[2][1]>100,runs
    print('PASS',mode,runs,'refs',refs,'SEI',side,flush=True)
    (a.output_dir/f'{mode}-verify.json').write_text(json.dumps({'stream':s,'runs':runs,'reference':refs,'side_data':sorted(side)},indent=2))
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--producer',required=True);p.add_argument('--consumer',required=True);p.add_argument('--output-dir',required=True,type=Path);p.add_argument('--ffmpeg',required=True);p.add_argument('--ffprobe',required=True);p.add_argument('--modes',nargs='+',default=['sdr10','hdr10','hlg']);p.add_argument('--explicit-stop',action='store_true');a=p.parse_args();a.output_dir.mkdir(parents=True,exist_ok=False)
    for mode in a.modes:verify(a,mode,run_pair(a,mode))
