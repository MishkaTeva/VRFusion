"""Analyze the isolated A5 H.264 NVENC fixture output, no raw files written."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import numpy as np

W,H,N=2160,1080,120
def check(ok, message):
    if not ok:
        raise RuntimeError(message)

def analyze(path, ffmpeg, ffprobe):
    data=path.read_bytes()
    check(0<len(data)<=32*1024*1024, "unexpected encoded size")
    headers=list(re.finditer(rb"\x00\x00(?:\x00)?\x01",data))
    groups=[]
    for m in headers:
        check(m.end()<len(data),"empty NAL")
        typ=data[m.end()]&31
        if typ==9: groups.append([m.start(),[]])
        check(bool(groups),"missing leading AUD")
        groups[-1][1].append(typ)
    check(len(groups)==N and {7,8,5}<=set(groups[0][1]), "unexpected AUD/initial IDR")
    sizes=np.diff([g[0] for g in groups]+[len(data)])
    probe=subprocess.run([str(ffprobe),'-v','error','-f','h264','-count_frames','-select_streams','v','-show_entries',
        'stream=codec_name,profile,width,height,pix_fmt,color_range,color_space,color_transfer,color_primaries,nb_read_frames',
        '-of','json',str(path)],capture_output=True,check=True,timeout=20,creationflags=subprocess.CREATE_NO_WINDOW)
    st=json.loads(probe.stdout)['streams'][0]
    check(st['codec_name']=='h264' and st['profile']=='High' and st['width']==W and st['height']==H
          and st['pix_fmt']=='yuv420p' and st['color_space']=='bt709' and st['color_primaries']=='bt709'
          and st['color_transfer']=='iec61966-2-1' and st.get('color_range')=='tv' and int(st['nb_read_frames'])==N,
          f"unexpected decoded stream {st}")
    x=np.arange(W,dtype=np.int32)[None,:]%1080; y=np.arange(H,dtype=np.int32)[:,None]
    # Match the independently classified MB centre, exclude seam MB 67.
    gx=np.arange(W,dtype=np.int32)[None,:]
    bx=(gx//16)*16; by=(y//16)*16
    cx=bx+8-(gx//1080)*1080-540; cy=(by+np.minimum(by+16,H))/2-540
    r2=cx*cx+cy*cy
    seam=(gx//16)==67
    masks=[(r2<=270**2)&~seam,(r2>270**2)&(r2<486**2)&~seam,(r2>=486**2)&~seam]
    counts=[int(m.sum()) for m in masks]
    sums=np.zeros((3,),dtype=np.float64)
    cmd=[str(ffmpeg),'-v','error','-xerror','-f','h264','-i',str(path),'-pix_fmt','yuv420p','-f','rawvideo','pipe:1']
    p=subprocess.Popen(cmd,stdout=subprocess.PIPE,stderr=subprocess.PIPE,creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        for i in range(N):
            b=p.stdout.read(W*H*3//2)
            check(len(b)==W*H*3//2,f"decoded short frame {i}")
            a=np.frombuffer(b,dtype=np.uint8,count=W*H).reshape(H,W).astype(np.int32)
            g=24+(((x//4+y//4+i//3)&1)*64)+(((x+i*2)*3+(y+i)*5+((x//16)^(y//16))*17)%120)
            expected=16+(219*g+127)//255
            err=(a-expected)**2
            sums += [err[mask].sum(dtype=np.float64) for mask in masks]
        check(not p.stdout.read(1),"unexpected decoded tail")
        check(p.wait(timeout=10)==0,"ffmpeg decode failed")
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
        p.stdout.close()
        p.stderr.close()
    mse=sums/(np.array(counts)*N)
    return dict(bytes=len(data),frames=N,nominal_mbps=len(data)*8*60/N/1e6,
                p95_au_bytes=float(np.percentile(sizes,95)),max_au_bytes=int(sizes.max()),
                centre_middle_outer_mse=mse.tolist(),centre_middle_outer_psnr=(10*np.log10(219**2/np.maximum(mse,1e-12))).tolist())

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--stage',type=Path,required=True)
    parser.add_argument('--ffmpeg',type=Path,required=True)
    parser.add_argument('--ffprobe',type=Path,required=True)
    args=parser.parse_args()
    flat=analyze(args.stage/'flat.h264',args.ffmpeg,args.ffprobe)
    delta=analyze(args.stage/'delta.h264',args.ffmpeg,args.ffprobe)
    print(json.dumps({'flat':flat,'delta':delta,
                      'delta_minus_flat_psnr_db':[d-f for d,f in zip(delta['centre_middle_outer_psnr'],flat['centre_middle_outer_psnr'])],
                      'byte_delta_percent':100*(delta['bytes']/flat['bytes']-1)},indent=2))
if __name__=='__main__': main()
