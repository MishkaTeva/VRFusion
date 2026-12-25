"""Optional actual native HDR10+ moving-color GPU/TCP verification; no phone/VR."""
import argparse,json,re,struct,subprocess
from pathlib import Path
from test_native10_tcp import run_pair

def t35_frames(path):
    data=path.read_bytes();starts=list(re.finditer(rb'\x00\x00(?:\x00)?\x01',data));frames=[]
    for i,m in enumerate(starts):
        end=starts[i+1].start() if i+1<len(starts) else len(data);nal=data[m.end():end]
        if not nal:continue
        typ=(nal[0]>>1)&63
        if typ==35:frames.append([])
        if typ!=39:continue
        rbsp=bytearray();zeros=0
        for b in nal[2:]:
            if zeros>=2 and b==3:zeros=0;continue
            rbsp.append(b);zeros=zeros+1 if b==0 else 0
        j=0
        while j<len(rbsp) and rbsp[j]!=0x80:
            t=0;n=0
            while rbsp[j]==255:t+=255;j+=1
            t+=rbsp[j];j+=1
            while rbsp[j]==255:n+=255;j+=1
            n+=rbsp[j];j+=1
            payload=bytes(rbsp[j:j+n]);j+=n
            if t==4 and payload.startswith(b'\xb5\x00\x3c\x00\x01\x04'):
                assert frames and len(payload)==49
                frames[-1].append(payload)
    assert frames and all(len(f)==1 for f in frames)
    return [f[0] for f in frames]

def parse(payload):
    value=int.from_bytes(payload,'big');bits=len(payload)*8;pos=48
    def get(n):
        nonlocal pos
        pos+=n
        return (value>>(bits-pos))&((1<<n)-1)
    assert get(8)==1 and get(2)==1 and get(27)==0 and get(1)==0
    maxscl=[get(17) for _ in range(3)];avg=get(17);assert get(4)==9
    dist=[(get(7),get(17)) for _ in range(9)]
    assert [x for x,_ in dist]==[1,5,10,25,50,75,90,95,99] and dist[1][1]==0 and dist[2][1]==255
    assert get(10)==0 and get(1)==0 and get(1)==0 and get(1)==0
    assert get(5)==0
    return maxscl,avg,dist

def verify(a,path):
    payloads=t35_frames(path)
    report=json.loads(subprocess.check_output([a.ffprobe,'-v','error','-select_streams','v','-show_streams','-show_frames','-of','json',str(path)]));s=report['streams'][0]
    assert s['profile']=='Main 10' and s['pix_fmt']=='yuv420p10le' and s['color_range']=='tv' and s['has_b_frames']==0,s
    assert (s['color_primaries'],s['color_transfer'],s['color_space'])==('bt2020','smpte2084','bt2020nc')
    assert len(report['frames'])==len(payloads)
    for f in report['frames']:
        assert any('HDR10+' in d.get('side_data_type','') for d in f.get('side_data_list',[]))
    raw=subprocess.check_output([a.ffmpeg,'-v','error','-threads','4','-i',str(path),'-vf','crop=2160:2:0:100,format=yuv420p10le','-fps_mode','passthrough','-pix_fmt','yuv420p10le','-f','rawvideo','-'])
    stride=2160*2*3;assert len(raw)==stride*len(payloads)
    scene=black=0;maxError=0;avgs=set();runs=[]
    for i,payload in enumerate(payloads):
        maxscl,avg,dist=parse(payload)
        firstRow=struct.unpack_from('<2160H',raw,i*stride)
        if max(firstRow)<100:
            assert maxscl==[0,0,0] and avg==0
            assert all(v==0 for label,v in dist if label not in (5,10))
            black+=1;tag='black'
        else:
            assert maxscl==[668,1867,1818],maxscl
            # Green PQ luma ~529, blue ~277. Threshold determines actual moving boundary.
            green=sum(v>403 for v in firstRow)
            assert 0<green<2160
            expected=(green*1866.67+(2160-green)*1818.06)/2160
            maxError=max(maxError,abs(avg-expected))
            assert abs(avg-expected)<=2,(i,green,avg,expected)
            assert all(v in (1818,1867) for label,v in dist if label not in (5,10))
            avgs.add(avg);scene+=1;tag='moving'
        if not runs or runs[-1][0]!=tag:runs.append([tag,0])
        runs[-1][1]+=1
    assert [v[0] for v in runs]==['moving','black','moving'],runs
    assert scene>=400 and 15<=black<=24 and len(avgs)>30,(runs,len(avgs))
    result={'frames':len(payloads),'runs':runs,'unique_averages':len(avgs),'max_avg_error_units':maxError}
    (a.output_dir/'hdr10plus-verify.json').write_text(json.dumps(result,indent=2))
    print('PASS native HDR10+ actual moving frames',result,flush=True)
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--producer',required=True);p.add_argument('--consumer',required=True);p.add_argument('--output-dir',required=True,type=Path);p.add_argument('--ffmpeg',required=True);p.add_argument('--ffprobe',required=True);a=p.parse_args();a.output_dir.mkdir(parents=True,exist_ok=False);a.explicit_stop=True;a.moving=True
    verify(a,run_pair(a,'hdr10plus'))
