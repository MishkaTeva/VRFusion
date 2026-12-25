"""Check a synthetic native NVENC stream, including sequence-coded RGB patches."""
import argparse,json,statistics,subprocess
from pathlib import Path

def verify(path:Path,ffmpeg:str,ffprobe:str,count:int,stress:bool):
    report=json.loads(subprocess.check_output([ffprobe,'-v','error','-select_streams','v','-show_streams','-show_frames','-of','json',str(path)]));s=report['streams'][0];frames=report['frames']
    expected={'codec_name':'hevc','profile':'Main','width':2160,'height':1080,'pix_fmt':'yuv420p','color_range':'tv','color_space':'bt709','color_transfer':'iec61966-2-1','color_primaries':'bt709','r_frame_rate':'120/1','has_b_frames':0}
    for k,v in expected.items():assert s.get(k)==v,(k,s.get(k),v)
    assert len(frames)==count and all(x['pict_type'] in ('I','P') for x in frames)
    vf='[0:v]format=rgb24,split=4[a][b][c][d];[a]crop=2:2:100:100[a0];[b]crop=2:2:1180:100[b0];[c]crop=2:2:100:640[c0];[d]crop=2:2:1180:640[d0];[a0][b0][c0][d0]hstack=inputs=4[v]'
    rgb=subprocess.check_output([ffmpeg,'-v','error','-threads','4','-i',str(path),'-filter_complex',vf,'-map','[v]','-pix_fmt','rgb24','-f','rawvideo','-']);assert len(rgb)==count*48
    errs=[]
    for i in range(count):
        p=rgb[i*48:(i+1)*48];got=[tuple(p[x:x+3]) for x in (0,6,12,18)];v=round((.1+.1*(i%8))*255);exp=[(255,0,0),(0,255,0),(0,0,255),(v,v,v)]
        err=max(abs(a-b) for patch,target in zip(got,exp) for a,b in zip(patch,target));errs.append(err);assert err<=(20 if stress else 15),(i,got,exp,err)
    print(f'PASS {path.name}: {count} ordered pictures, correct SDR VUI, no B, RGB reference patches mean error {statistics.mean(errs):.2f}, max {max(errs)} /255; {path.stat().st_size} bytes')

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('file',type=Path);p.add_argument('--ffmpeg',required=True);p.add_argument('--ffprobe',default='ffprobe');p.add_argument('--frames',type=int,default=240);p.add_argument('--stress',action='store_true');a=p.parse_args();verify(a.file,a.ffmpeg,a.ffprobe,a.frames,a.stress)
if __name__=='__main__':main()
