"""Synthetic grayscale-only offline P8.1 interoperability experiment. No phone/network/GPU."""
import argparse, array, hashlib, json, math, re, subprocess, sys
from pathlib import Path
from collections import Counter
W,H,FPS=256,144,30
M1=2610/16384; M2=2523/32; C1=3424/4096; C2=2413/128; C3=2392/128

def pq(nits):
    p=(nits/10000)**M1
    return ((C1+C2*p)/(1+C3*p))**M2

def nits(p):
    y=max(0.0,p)**(1/M2)
    return 10000*(max(y-C1,0)/(C2-C3*y))**(1/M1)

def srgb8_to_pq(v):
    x=v/255; lin=x/12.92 if x<=0.04045 else ((x+0.055)/1.055)**2.4
    return round(64+876*pq(203*lin))

def to_bytes(values):
    arr=array.array('H',values)
    if sys.byteorder!='little': arr.byteswap()
    return arr.tobytes()

def run(cmd,stdout=None):
    return subprocess.run([str(x) for x in cmd],check=True,capture_output=(stdout is None),stdout=stdout if stdout is not None else None).stdout

def nals(data):
    spans=list(re.finditer(rb'\x00\x00\x00?\x01',data))
    if not spans or spans[0].start()!=0: raise ValueError('not Annex-B')
    for i,m in enumerate(spans):
        end=spans[i+1].start() if i+1<len(spans) else len(data)
        n=data[m.end():end]
        if len(n)<2: raise ValueError('truncated NAL')
        yield (n[0]>>1)&63,data[m.start():end]

def access_units(data):
    au=[]
    for t,b in nals(data):
        if t==35:
            if au: yield au
            au=[]
        elif not au: raise ValueError('expected AUD')
        au.append((t,b))
    if au: yield au

def main():
    global W,H
    p=argparse.ArgumentParser();p.add_argument('--ffmpeg',required=True);p.add_argument('--ffprobe',required=True);p.add_argument('--serializer',required=True);p.add_argument('--out',required=True);p.add_argument('--mp4-sample',action='store_true',help='create a 1280x720, 30fps, 1.33s offline sample');a=p.parse_args()
    if a.mp4_sample:W,H=1280,720
    out=Path(a.out);out.mkdir(exist_ok=False)
    src=out/'source.yuv'; analysis_base=out/'analysis-base.hevc'; base=out/'base.hevc'; coded=out/'experimental-p81.hevc'; stats=out/'stats.txt'; rpu=out/'rpu.nals'
    # Synthetic SDR grayscale strips, converted exactly from sRGB linear light to 203-nit PQ.
    bars=[[0,64,100,128,160,192,220,235],[0,80,120,160,190,210,235,245],[0,120,150,180,210,230,240,250],[0,45,75,110,150,175,205,225]]
    if a.mp4_sample:bars=[b for b in bars for _ in range(10)]
    with src.open('xb') as f:
        for frame in bars:
            row=[srgb8_to_pq(x) for x in frame for _ in range(W//8)]
            f.write(to_bytes(row*H));f.write(to_bytes([512]*(W*H//2)))
    common=[a.ffmpeg,'-hide_banner','-v','error','-nostdin']
    # Main10 base, no B/reordering, one AUD per picture.
    enc=common+['-f','rawvideo','-pixel_format','yuv420p10le','-video_size',f'{W}x{H}','-framerate',str(FPS),'-i',src,'-c:v','libx265','-preset','ultrafast','-profile:v','main10','-color_range','tv','-colorspace','bt2020nc','-color_primaries','bt2020','-color_trc','smpte2084','-x265-params','pools=1:frame-threads=1:log-level=error:bframes=0:aud=1:repeat-headers=1:crf=10:vbv-maxrate=3000:vbv-bufsize=3000:hrd=1:level-idc=3.1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:range=limited:master-display=G(8500,39850)B(6550,2300)R(35400,14600)WP(15635,16450)L(10000000,1)','-f','hevc',analysis_base]
    run(enc)
    def decode(path):return run(common+['-f','hevc','-i',path,'-fps_mode','passthrough','-pix_fmt','yuv420p10le','-f','rawvideo','pipe:1'])
    dec=decode(analysis_base)
    if len(dec)!=src.stat().st_size:raise ValueError('PQ frame count mismatch')
    framesz=W*H*3
    l1=[]; maxcll=0; maxfall=0
    lum_lut={v:nits((v-64)/876) for v in range(64,941)}
    for k in range(0,len(dec),framesz):
        arr=array.array('H');arr.frombytes(dec[k:k+W*H*2]);
        if sys.byteorder!='little':arr.byteswap()
        hist=Counter(arr)
        if min(hist)<64 or max(hist)>940:raise ValueError('bad PQ Y code')
        peak=lum_lut[max(hist)];low=lum_lut[min(hist)];mean=sum(lum_lut[v]*c for v,c in hist.items())/len(arr)
        # L1 proxy: measured min, max and PQ encoding of linear-light mean luminance. Grayscale only.
        l1.append(tuple(round(pq(t)*4095) for t in (low,peak,mean)))
        maxcll=max(maxcll,math.ceil(peak));maxfall=max(maxfall,math.ceil(mean))
    if len(l1)!=len(bars) or len(set(l1))<4:raise ValueError('non-varying or missing stats')
    # Same encode plus measured HDR10 static CLL/FALL; verify metadata cannot change decoded base.
    idx=enc.index('-x265-params')+1
    enc[idx]+=f':max-cll={maxcll},{maxfall}'
    enc[-1]=base; run(enc)
    if decode(base)!=dec:raise ValueError('metadata pass affected decoded pixels')
    stats.write_text(f'{maxcll} {maxfall}\n'+''.join(' '.join(map(str,row))+'\n' for row in l1),encoding='ascii')
    print(run([a.serializer,stats,rpu]).decode().strip())
    rp=list(nals(rpu.read_bytes())); aus=list(access_units(base.read_bytes()))
    if len(rp)!=len(aus) or len(aus)!=len(bars):raise ValueError('picture count mismatch')
    with coded.open('xb') as f:
        for au,(t,r) in zip(aus,rp):
            if t!=62 or any(nt==62 for nt,_ in au):raise ValueError('invalid RPU')
            vcl=[(nt,b) for nt,b in au if nt<=31]
            if len(vcl)!=1:raise ValueError('expected one VCL slice per AU')
            for _,b in au:f.write(b)
            f.write(r)
    probe=json.loads(run([a.ffprobe,'-v','error','-f','hevc','-show_frames','-show_streams','-of','json',coded]))
    frames=probe['frames'];
    stream=probe['streams'][0]
    expected={'codec_name':'hevc','profile':'Main 10','pix_fmt':'yuv420p10le','color_range':'tv','color_space':'bt2020nc','color_transfer':'smpte2084','color_primaries':'bt2020','has_b_frames':0,'level':93}
    if any(stream.get(k)!=v for k,v in expected.items()):raise ValueError(f'wrong base VUI/level: {stream}')
    if len(frames)!=len(bars):raise ValueError('wrong decoded frame count')
    for f in frames:
        side=f.get('side_data_list',[])
        types={x.get('side_data_type'):x for x in side}
        if 'Dolby Vision RPU Data' not in types or 'Dolby Vision Metadata' not in types:raise ValueError('ffprobe did not parse RPU')
        dm=types['Dolby Vision Metadata']
        if dm.get('bl_bit_depth')!=10 or dm.get('disable_residual_flag')!=1:raise ValueError('wrong single-layer metadata')
    print(json.dumps({'expected_l1':l1,'measured_MaxCLL':maxcll,'measured_MaxFALL':maxfall,'ffprobe_rpu_frames':len(frames),'base':expected},indent=2))
    stripped=b''.join(b for t,b in nals(coded.read_bytes()) if t!=62)
    if stripped!=base.read_bytes():raise ValueError('base NAL bytes changed')
    if [b for t,b in nals(coded.read_bytes()) if t==62]!=[b for t,b in rp]:raise ValueError('inserted RPUs differ from verified originals')
    final=decode(coded)
    if final!=dec:raise ValueError('RPU altered base pixels')
    print('unchanged base pixels sha256',hashlib.sha256(final).hexdigest())
    # Reject an out-of-range real statistic instead of pretending a valid measurement.
    bad=out/'invalid-stats.txt';bad.write_text('100 40\n0 4 2\n',encoding='ascii')
    badout=out/'must-not-exist.nals'
    rejection=subprocess.run([a.serializer,bad,badout],capture_output=True)
    if rejection.returncode==0 or badout.exists():raise ValueError('invalid metadata was not rejected')
    print('negative test passed (no invalid RPU output)')
    if a.mp4_sample:
        mp4=out/'experimental-p81-720p30.mp4'; extracted=out/'mp4-extracted.hevc'; extracted_rpus=out/'mp4-extracted.nals'
        # FFmpeg's documented dovi_rpu BSF creates a configuration from the actual coded stream.
        # It may reserialize the RPU; validate exact decoded L1/L6 again after extracting the MP4.
        run(common+['-fflags','+genpts','-r',str(FPS),'-f','hevc','-i',coded,'-c:v','copy','-bsf:v','dovi_rpu=compression=none','-strict','unofficial','-tag:v','dvh1','-movflags','+faststart',mp4])
        mp=json.loads(run([a.ffprobe,'-v','error','-show_streams','-show_frames','-of','json',mp4]))
        st=mp['streams'][0]
        expected_cfg={'dv_version_major':1,'dv_version_minor':0,'dv_profile':8,'dv_level':2,'rpu_present_flag':1,'el_present_flag':0,'bl_present_flag':1,'dv_bl_signal_compatibility_id':1,'dv_md_compression':'none'}
        cfg=next((x for x in st.get('side_data_list',[]) if x.get('side_data_type')=='DOVI configuration record'),{})
        if any(cfg.get(k)!=v for k,v in expected_cfg.items()):raise ValueError(f'wrong DOVI configuration {cfg}')
        if any(st.get(k)!=v for k,v in expected.items()) or st.get('codec_tag_string')!='dvh1' or st.get('width')!=W or st.get('height')!=H or st.get('avg_frame_rate')!='30/1':raise ValueError('wrong MP4 base/geometry')
        if len(mp['frames'])!=len(bars):raise ValueError('MP4 frame count mismatch')
        for f in mp['frames']:
            types={x.get('side_data_type') for x in f.get('side_data_list',[])}
            if not {'Dolby Vision RPU Data','Dolby Vision Metadata'}<=types:raise ValueError('MP4 lost RPU')
        run(common+['-i',mp4,'-c:v','copy','-bsf:v','hevc_mp4toannexb','-f','hevc',extracted])
        # Normalize start codes for the independent serializer verification read mode.
        def payload(nal):return re.sub(rb'^\x00\x00\x00?\x01',b'',nal,count=1)
        extracted_rpus.write_bytes(b''.join(b'\x00\x00\x00\x01'+payload(n) for t,n in nals(extracted.read_bytes()) if t==62))
        print(run([a.serializer,stats,extracted_rpus,'--verify']).decode().strip())
        if decode(extracted)!=dec:raise ValueError('MP4 changed decoded base pixels')
        print(json.dumps({'mp4':str(mp4),'size_bytes':mp4.stat().st_size,'sha256':hashlib.sha256(mp4.read_bytes()).hexdigest(),'config':cfg,'frames':len(mp['frames']),'duration':st.get('duration')},indent=2))

if __name__=='__main__':main()
