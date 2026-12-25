"""CPU-only actual DLL ABI test with synthetic colored SDR->PQ images. No devices."""
import argparse, ctypes as C, hashlib, json, statistics, time
from pathlib import Path
from proof import pq,to_bytes,nals,access_units,run

W,H,FPS=256,144,30
M=((.6274039,.3292830,.0433131),(.0690973,.9195404,.0113623),(.0163914,.0880133,.8955953))
K=(.2627,.6780,.0593)
class Stats(C.Structure):
    _fields_=[(s,C.c_uint16) for s in ('measured_min','measured_max','measured_avg','encoded_min','encoded_max','encoded_avg','normalized','reserved')]

def srgb(x):
    x=x/255
    return x/12.92 if x<=.04045 else ((x+.055)/1.055)**2.4

def channels(rgb):
    v=[srgb(x) for x in rgb]
    return [203*max(0,min(1,sum(m*a for m,a in zip(row,v)))) for row in M]

def luminance(v):return max(0,min(203,sum(k*x for k,x in zip(K,v))))
def yuv(v):
    # PQ R'G'B' and nonconstant-luminance BT.2020 matrix, TV range.
    r,g,b=map(pq,v);y=sum(k*x for k,x in zip(K,(r,g,b)))
    return round(64+876*y),round(512+896*(b-y)/(2*(1-K[2]))),round(512+896*(r-y)/(2*(1-K[0])))

def main():
    a=argparse.ArgumentParser();a.add_argument('--dll',required=True);a.add_argument('--ffmpeg',required=True);a.add_argument('--ffprobe',required=True);a.add_argument('--serializer',required=True);a.add_argument('--out',required=True);a=a.parse_args()
    out=Path(a.out);out.mkdir(exist_ok=False)
    dll=C.CDLL(str(Path(a.dll).resolve()));dll.vrfusion_dovi_abi_version.argtypes=[];dll.vrfusion_dovi_abi_version.restype=C.c_uint32
    if dll.vrfusion_dovi_abi_version()!=1 or C.sizeof(Stats)!=16:raise ValueError('bad ABI')
    make=dll.vrfusion_dovi_make_rpu;make.argtypes=[C.c_uint32,C.c_float,C.c_float,C.c_float,C.POINTER(C.c_uint8),C.c_uint32,C.POINTER(C.c_uint32),C.POINTER(Stats)];make.restype=C.c_int32
    def generate(mn,mx,avg,flags=1,cap=512,expect=0):
        buf=(C.c_uint8*512)(*([0xa5]*512));n=C.c_uint32(999);s=Stats()
        rc=make(flags,mn,mx,avg,buf,cap,C.byref(n),C.byref(s))
        if rc!=expect:raise ValueError(f'wrong ABI result {rc} expected {expect} ({mn,mx,avg})')
        if rc:
            if n.value!=0 or bytes(buf)!=bytes([0xa5])*512:raise ValueError('invalid call wrote output')
            return
        payload=bytes(buf)[:n.value]
        if not payload.startswith(b'\x00\x00\x00\x01\x7c\x01') or len(payload)>512:raise ValueError('bad RPU')
        # Independent normalization calculation on exact float32 ABI inputs.
        raw=tuple(round(pq(C.c_float(x).value)*4095) for x in (mn,mx,avg))
        enc=(min(raw[0],12),max(raw[1],2081),max(819,min(raw[2],max(raw[1],2081)-1)))
        actual=(s.measured_min,s.measured_max,s.measured_avg);represented=(s.encoded_min,s.encoded_max,s.encoded_avg)
        if actual!=raw or represented!=enc or s.normalized!=int(raw!=enc) or s.reserved!=0:raise ValueError('unexpected measurements/normalization')
        return payload,raw,enc
    for bad in [(float('nan'),0,0),(0,float('inf'),0),(-1,1,0),(0,204,10),(2,4,1),(0,1,2)]:generate(*bad,expect=-1)
    generate(0,0,0,flags=2,expect=-1);generate(0,0,0,cap=511,expect=-2)
    # 8 equal-area blocks per image: actual black, near-black, full white and colored patterns.
    scenes=[[(0,0,0)]*8,[(1,2,1)]*8,[(255,255,255)]*8,
      [(0,0,0),(255,0,0),(0,255,0),(0,0,255),(255,255,0),(0,255,255),(255,0,255),(255,255,255)],
      [(0,0,0),(64,20,10),(120,60,30),(180,80,40),(255,120,0),(255,170,0),(255,200,40),(255,255,255)],
      [(0,0,0),(10,20,64),(30,60,120),(40,80,180),(0,120,255),(0,170,255),(40,200,255),(255,255,255)],
      [(2,2,2),(4,4,4),(8,8,8),(12,12,12),(16,16,16),(24,24,24),(32,32,32),(48,48,48)]]
    src=out/'source.yuv';base=out/'base.hevc';final=out/'experimental-live-ffi.hevc'; metadata=[]
    with src.open('xb') as f:
        for palette in scenes:
            linear=[channels(rgb) for rgb in palette]; lum=[luminance(v) for v in linear]
            payload,raw,enc=generate(min(lum),max(lum),sum(lum)/len(lum));metadata.append((payload,raw,enc))
            codes=[yuv(v) for v in linear]
            for i,(w,h) in enumerate(((W,H),(W//2,H//2),(W//2,H//2))):
                row=[v[i] for v in codes for _ in range(w//8)];f.write(to_bytes(row*h))
    common=[a.ffmpeg,'-hide_banner','-v','error','-nostdin']
    run(common+['-f','rawvideo','-pixel_format','yuv420p10le','-video_size',f'{W}x{H}','-framerate',str(FPS),'-i',src,'-c:v','libx265','-preset','ultrafast','-profile:v','main10','-x265-params','pools=1:frame-threads=1:log-level=error:bframes=0:aud=1:repeat-headers=1:crf=10:vbv-maxrate=3000:vbv-bufsize=3000:hrd=1:level-idc=3.1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:range=limited:master-display=G(8500,39850)B(6550,2300)R(35400,14600)WP(15635,16450)L(10000000,1):max-cll=0,0','-f','hevc',base])
    aus=list(access_units(base.read_bytes()))
    if len(aus)!=len(metadata):raise ValueError('base frame count mismatch')
    with final.open('xb') as f:
        for au,(r,_,__) in zip(aus,metadata):
            if sum(t<=31 for t,b in au)!=1 or any(t==62 for t,b in au):raise ValueError('bad AU')
            for _,b in au:f.write(b)
            f.write(r)
    parsed=json.loads(run([a.ffprobe,'-v','error','-f','hevc','-show_frames','-show_streams','-of','json',final]))
    expected={'codec_name':'hevc','profile':'Main 10','pix_fmt':'yuv420p10le','color_range':'tv','color_space':'bt2020nc','color_transfer':'smpte2084','color_primaries':'bt2020','has_b_frames':0,'level':93}
    if any(parsed['streams'][0].get(k)!=v for k,v in expected.items()):raise ValueError('incorrect VUI/level')
    if len(parsed['frames'])!=len(scenes):raise ValueError('frame count mismatch')
    for frame in parsed['frames']:
        sd={x['side_data_type']:x for x in frame.get('side_data_list',[])}
        if not {'Dolby Vision RPU Data','Dolby Vision Metadata'}<=sd.keys():raise ValueError('FFprobe missing RPU')
        if sd['Dolby Vision Metadata']['bl_bit_depth']!=10 or sd['Dolby Vision Metadata']['disable_residual_flag']!=1:raise ValueError('wrong profile flags')
    # Reparse extracted real encoded L1 and L6 independently from C ABI result bytes.
    rp=out/'verify.nals';rp.write_bytes(b''.join(b for t,b in nals(final.read_bytes()) if t==62))
    st=out/'verify-stats.txt';st.write_text('0 0\n'+''.join(' '.join(map(str,e))+'\n' for _,__,e in metadata),encoding='ascii')
    print(run([a.serializer,st,rp,'--verify']).decode().strip())
    if b''.join(b for t,b in nals(final.read_bytes()) if t!=62)!=base.read_bytes():raise ValueError('changed reencoded BL NALs')
    def decode(path):return run(common+['-f','hevc','-i',path,'-fps_mode','passthrough','-pix_fmt','yuv420p10le','-f','rawvideo','pipe:1'])
    decoded=decode(final)
    if decoded!=decode(base):raise ValueError('changed BL decoded pixels')
    # CPU-only serialization speed, not end-to-end video/GPU or display proof.
    durations=[];buf=(C.c_uint8*512)();n=C.c_uint32();s=Stats()
    for i in range(2400):
        begin=time.perf_counter_ns();rc=make(1,0,203,float(10+i%80),buf,512,C.byref(n),C.byref(s));durations.append((time.perf_counter_ns()-begin)/1000)
        if rc!=0:raise ValueError('benchmark failure')
    print(json.dumps({'actual_ffi_frames':len(metadata),'ffprobe_frames':len(parsed['frames']),'raw_and_represented':[{'actual':raw,'normalized':enc} for _,raw,enc in metadata],'unchanged_decoded_sha256':hashlib.sha256(decoded).hexdigest(),'abi_calls':len(durations),'mean_us':statistics.mean(durations),'p95_us':sorted(durations)[int(len(durations)*.95)]},indent=2))
if __name__=='__main__':main()
