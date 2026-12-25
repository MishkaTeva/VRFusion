"""Offline native GPU P8.1 verification, not display certification."""
import argparse, ctypes, json, re, struct, subprocess
from pathlib import Path
from test_native10_tcp import run_pair

def run(args):
    return subprocess.check_output([str(x) for x in args])

def pq(nits):
    t=(ctypes.c_float(nits).value/10000)**(2610/16384)
    return ((3424/4096+2413/128*t)/(1+2392/128*t))**(2523/32)

def nals(data):
    starts=list(re.finditer(rb'\x00\x00(?:\x00)?\x01',data))
    assert starts and starts[0].start()==0
    return [((data[m.end()]>>1)&63,data[m.start():starts[i+1].start() if i+1<len(starts) else len(data)]) for i,m in enumerate(starts)]

def verify(a,path):
    allnals=nals(path.read_bytes());aus=[]
    for typ,body in allnals:
        if typ==35:aus.append([])
        assert aus
        aus[-1].append((typ,body))
    rpus=[]
    for au in aus:
        kinds=[t for t,_ in au]
        assert kinds[0]==35 and kinds.count(35)==1 and kinds.count(62)==1 and kinds[-1]==62
        assert sum(t<=31 for t in kinds)==1 and 63 not in kinds
        rpus.append(au[-1][1])
    report=json.loads(run([a.ffprobe,'-v','error','-select_streams','v','-show_streams','-show_frames','-of','json',path]))
    s=report['streams'][0]
    assert s['profile']=='Main 10' and s['pix_fmt']=='yuv420p10le' and s['color_range']=='tv' and s['has_b_frames']==0,s
    assert (s['color_primaries'],s['color_transfer'],s['color_space'])==('bt2020','smpte2084','bt2020nc')
    assert len(report['frames'])==len(rpus)
    for frame in report['frames']:
        side={v['side_data_type']:v for v in frame.get('side_data_list',[])}
        assert {'Dolby Vision RPU Data','Dolby Vision Metadata'}<=side.keys()
        meta=side['Dolby Vision Metadata']
        assert meta['bl_bit_depth']==10 and meta['disable_residual_flag']==1 and meta['scene_refresh_flag']==1
    base=a.output_dir/'stripped-bl.hevc';base.write_bytes(b''.join(b for t,b in allnals if t!=62))
    def crop(p):
        return run([a.ffmpeg,'-v','error','-threads','4','-i',p,'-vf','crop=2160:2:0:100,format=yuv420p10le','-fps_mode','passthrough','-pix_fmt','yuv420p10le','-f','rawvideo','-'])
    raw=crop(path);assert raw==crop(base)
    stride=2160*2*3;assert len(raw)==stride*len(rpus)
    green=round(203*(.2627*.329283+.678*.919540+.0593*.0880132)*640)/640
    blue=round(203*(.2627*.0433136+.678*.0113612+.0593*.895595)*640)/640
    expected=[];runs=[];averages=set()
    for i in range(len(rpus)):
        row=struct.unpack_from('<2160H',raw,i*stride)
        if max(row)<100:
            measured=(0,0,0);tag='black'
        else:
            split=sum(y>403 for y in row);boundary=round(split/12)*12
            assert 0<boundary<2160 and abs(split-boundary)<=4,(split,boundary)
            mean=(boundary*green+(2160-boundary)*blue)/2160
            measured=tuple(round(pq(v)*4095) for v in (blue,green,mean));tag='moving'
            averages.add(measured[2])
        encoded=(min(measured[0],12),max(measured[1],2081),max(819,min(measured[2],max(measured[1],2081)-1)))
        expected.append(encoded)
        if not runs or runs[-1][0]!=tag:runs.append([tag,0])
        runs[-1][1]+=1
    assert [v[0] for v in runs]==['moving','black','moving'],runs
    assert 15<=runs[1][1]<=24 and runs[0][1]>=a.fps*1.5 and runs[2][1]>a.fps and len(averages)>30,runs
    for j in range(0,len(rpus),128):
        stats=a.output_dir/f'l1-{j}.txt';stats.write_text('0 0\n'+''.join(' '.join(map(str,v))+'\n' for v in expected[j:j+128]),encoding='ascii')
        nal=a.output_dir/f'rpu-{j}.hevc';nal.write_bytes(b''.join(rpus[j:j+128]))
        print(run([a.serializer,stats,nal,'--verify']).decode().strip(),flush=True)
    mp4=a.output_dir/'verified-config.mp4'
    run([a.ffmpeg,'-v','error','-y','-fflags','+genpts','-r',str(a.fps),'-f','hevc','-i',path,'-c:v','copy','-bsf:v','dovi_rpu=compression=none','-strict','unofficial','-tag:v','dvh1','-movflags','+faststart',mp4])
    b=mp4.read_bytes();i=b.index(b'dvvC');n=int.from_bytes(b[i-4:i],'big');record=b[i+4:i-4+n].hex()
    preflight=run([a.consumer,'--dovi-config',str(a.fps),'50']).decode().strip()
    assert preflight=='GPU_NATIVE_DOVI_CONFIG:'+record,(preflight,record)
    config=json.loads(run([a.ffprobe,'-v','error','-show_streams','-of','json',mp4]))['streams'][0]['side_data_list']
    cfg=next(v for v in config if v['side_data_type']=='DOVI configuration record')
    assert cfg['dv_profile']==8 and cfg['dv_bl_signal_compatibility_id']==1 and cfg['rpu_present_flag']==cfg['bl_present_flag']==1 and cfg['el_present_flag']==0,cfg
    result={'frames':len(rpus),'runs':runs,'unique_measured_average_pq':len(averages),'record':record,'level':cfg['dv_level'],'decoded_base_equal':True}
    (a.output_dir/'dovi-verify.json').write_text(json.dumps(result,indent=2));print('PASS',a.fps,result,flush=True)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--producer',required=True);p.add_argument('--consumer',required=True);p.add_argument('--serializer',required=True);p.add_argument('--output-dir',required=True,type=Path);p.add_argument('--ffmpeg',required=True);p.add_argument('--ffprobe',required=True);p.add_argument('--fps',type=float,required=True);a=p.parse_args();a.output_dir.mkdir(parents=True,exist_ok=False);a.explicit_stop=True;a.moving=True
    verify(a,run_pair(a,'dovi_p81'))
