"""Synthetic, actual-size end-to-end Windows named pipe benchmark (no VR session).
Creates only explicitly selected temporary output directory, unique local pipe,
NVENC child and CPU decoder; no live settings or installation.
"""
import argparse,ctypes,json,os,subprocess,sys,threading,time,uuid
from pathlib import Path
from fractions import Fraction
import numpy as np
import stream

def named_pipe(pool,count):
    from ctypes import wintypes as w
    k=ctypes.WinDLL('kernel32',use_last_error=True)
    k.CreateNamedPipeW.argtypes=[w.LPCWSTR,w.DWORD,w.DWORD,w.DWORD,w.DWORD,w.DWORD,w.DWORD,ctypes.c_void_p];k.CreateNamedPipeW.restype=w.HANDLE
    k.ConnectNamedPipe.argtypes=[w.HANDLE,ctypes.c_void_p];k.ConnectNamedPipe.restype=w.BOOL
    k.WriteFile.argtypes=[w.HANDLE,ctypes.c_void_p,w.DWORD,ctypes.POINTER(w.DWORD),ctypes.c_void_p];k.WriteFile.restype=w.BOOL
    k.FlushFileBuffers.argtypes=[w.HANDLE];k.FlushFileBuffers.restype=w.BOOL
    k.CloseHandle.argtypes=[w.HANDLE];k.CloseHandle.restype=w.BOOL
    name=r'\\.\pipe\vrfusion_hdr10plus_qa_'+uuid.uuid4().hex
    handle=k.CreateNamedPipeW(name,2,0,1,1<<20,0,2000,None)
    if handle==ctypes.c_void_p(-1).value:raise ctypes.WinError(ctypes.get_last_error())
    failures=[]; completed=threading.Event()
    def server():
        try:
            if not k.ConnectNamedPipe(handle,None) and ctypes.get_last_error()!=535:raise ctypes.WinError(ctypes.get_last_error())
            # Keep each bytes object alive until WriteFile completes. c_char_p length is explicit.
            for i in range(count):
                b=pool[i%len(pool)];n=w.DWORD()
                if not k.WriteFile(handle,ctypes.c_char_p(b),len(b),ctypes.byref(n),None) or n.value!=len(b):raise ctypes.WinError(ctypes.get_last_error())
            if not k.FlushFileBuffers(handle):raise ctypes.WinError(ctypes.get_last_error())
        except Exception as exc:failures.append(exc)
        finally:k.CloseHandle(handle);completed.set()
    threading.Thread(target=server,daemon=True).start()
    return name,completed,failures

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--ffmpeg',required=True);p.add_argument('--ffprobe',default='ffprobe');p.add_argument('--out',required=True,type=Path);p.add_argument('--count',type=int,default=120);p.add_argument('--fps',type=stream.rate,default=Fraction(60));p.add_argument('--no-pipe',action='store_true');p.add_argument('--no-decode',action='store_true');a=p.parse_args()
    w,h=2160,1080;src_fps=Fraction(120)
    if a.fps>src_fps or not 1<=a.count<=480:p.error('unsupported fixture size or FPS')
    a.out.mkdir(parents=True,exist_ok=False)
    # Synthetic moving color gradients plus varying intensity per frame. Precompute.
    pool=[];x=np.arange(w,dtype=np.uint16);y=np.arange(h,dtype=np.uint16)[:,None]
    for i in range(8):
        b=np.empty((h,w,4),dtype=np.uint8);b[:,:,3]=255
        b[:,:,0]=((x+3*i)%256).astype(np.uint8)
        b[:,:,1]=((y+5*i)%256).astype(np.uint8)
        b[:,:,2]=((x//8+y//8+7*i)%256).astype(np.uint8)
        pool.append(b.tobytes())
    expected=[stream.measure(pool[i%len(pool)],w,h) for i in range(a.count) if stream.selected(i,src_fps,a.fps)]
    if a.no_pipe or os.name!='nt':frames=(pool[i%len(pool)] for i in range(a.count));event=None
    else:name,event,failures=named_pipe(pool,a.count);frames=stream.raw_frames(name,w*h*4)
    hdr=a.out/'hdr10plus.hevc';base=a.out/'base.hevc';started=time.perf_counter()
    with hdr.open('xb') as o,base.open('xb') as b:
        m=stream.run_pipeline(a.ffmpeg,w,h,src_fps,a.fps,50,frames,o.write,baseline_send=b.write)
    elapsed=time.perf_counter()-started
    if event and (not event.wait(3) or failures):raise RuntimeError(f'named pipe did not complete: {failures}')
    assert m.frames==len(expected) and m.raw_seen==a.count
    print('BENCH',f'{m.frames}/{len(expected)}',f'{m.frames/elapsed:.2f} output FPS including startup',m,flush=True)
    (a.out/'metrics.json').write_text(json.dumps({**vars(m),'elapsed':elapsed,'out_fps':m.frames/elapsed},indent=2))
    if a.no_decode:return
    report=json.loads(subprocess.check_output([a.ffprobe,'-v','error','-select_streams','v','-show_frames','-of','json',str(hdr)]));(a.out/'probe.json').write_text(json.dumps(report,indent=2))
    found=report['frames'];assert len(found)==m.frames
    for fr,exp in zip(found,expected):
        sd=[x for x in fr.get('side_data_list',[]) if 'SMPTE2094-40' in x['side_data_type']];assert len(sd)==1
        # ffprobe JSON flattens duplicate MaxSCL/distribution keys; it exposes the last component/percentile.
        assert Fraction(sd[0]['maxscl'])==Fraction(exp.maxscl[-1],100000)
        assert Fraction(sd[0]['average_maxrgb'])==Fraction(exp.average,100000)
        assert Fraction(sd[0]['distribution_maxrgb_percentile'])==Fraction(exp.percentiles[-1],100000)
        assert Fraction(sd[0]['fraction_bright_pixels'])==Fraction(exp.fraction,1000)
    assert {'Mastering display metadata','Content light level metadata'}<={x['side_data_type'] for x in found[0]['side_data_list']}
    def digest(p):return [l for l in subprocess.check_output([a.ffmpeg,'-v','error','-threads','4','-i',str(p),'-f','framemd5','-']).splitlines() if not l.startswith(b'#')]
    assert digest(hdr)==digest(base)
    print('PASS: all decoded dynamic metadata match exact sampled source identities; static HDR present; pixel hashes unchanged',flush=True)
if __name__=='__main__':main()
