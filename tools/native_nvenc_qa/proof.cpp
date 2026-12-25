// Isolated synthetic D3D11 shared-texture -> native NVENC QA, no SteamVR.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d11_1.h>
#include <d3dcompiler.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <nvEncodeAPI.h>
#include <algorithm>
#include <array>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <deque>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <numeric>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>
using Microsoft::WRL::ComPtr;
using Clock=std::chrono::steady_clock;
constexpr UINT W=2160,H=1080,FPS=120,NSLOT=4;
constexpr DXGI_FORMAT FMT=DXGI_FORMAT_R8G8B8A8_UNORM;
constexpr NV_ENC_BUFFER_FORMAT NVFMT=NV_ENC_BUFFER_FORMAT_ABGR; // RGBA byte order, LE ABGR word
static double ms(Clock::duration d){return std::chrono::duration<double,std::milli>(d).count();}
static void hr(HRESULT h,const char* where){if(FAILED(h))throw std::runtime_error(std::string(where)+": HRESULT "+std::to_string(static_cast<unsigned>(h)));}
static void win(bool ok,const char* where){if(!ok)throw std::runtime_error(std::string(where)+": Win32 "+std::to_string(GetLastError()));}
struct Handle {HANDLE v=nullptr;~Handle(){if(v)CloseHandle(v);} Handle()=default;Handle(const Handle&)=delete;Handle& operator=(const Handle&)=delete;};
struct Slot {
    ComPtr<ID3D11Texture2D> source,opened,local;
    ComPtr<ID3D11RenderTargetView> rtv;
    ComPtr<IDXGIKeyedMutex> writeKey,readKey;
    Handle shared,event;
    NV_ENC_REGISTERED_PTR reg=nullptr;
    NV_ENC_INPUT_PTR mapped=nullptr;
    NV_ENC_OUTPUT_PTR bitstream=nullptr;
    bool eventRegistered=false,readHeld=false,writeHeld=false,locked=false;
    uint64_t seq=0;Clock::time_point captured{},submitted{};
};
struct Proof {
    ComPtr<IDXGIAdapter1> adapter;
    ComPtr<ID3D11Device> producer,encoderDevice;
    ComPtr<ID3D11DeviceContext> pctx,ectx;
    ComPtr<ID3D11DeviceContext1> pctx1;
    ComPtr<ID3D11Device1> enc1;
    ComPtr<ID3D11VertexShader> vs;ComPtr<ID3D11PixelShader> ps;ComPtr<ID3D11Buffer> frameConst;
    HMODULE dll=nullptr;NV_ENCODE_API_FUNCTION_LIST api{};void* enc=nullptr;
    std::array<Slot,NSLOT> slots;Handle eos,timer;bool eosRegistered=false,copyMode=false,stress=false;
    std::deque<size_t> pending;
    std::vector<double> lag,renderMs,submitMs,completionMs,scheduleLate;
    unsigned completed=0,submitted=0,maxInFlight=0,needMore=0;uint64_t totalBytes=0;
    std::ofstream out;
    explicit Proof(bool copy,bool heavy):copyMode(copy),stress(heavy){}
    void check(NVENCSTATUS status,const char* op){
        if(status!=NV_ENC_SUCCESS){const char* detail=enc&&api.nvEncGetLastErrorString?api.nvEncGetLastErrorString(enc):nullptr;
            throw std::runtime_error(std::string(op)+": NVENC "+std::to_string(status)+(detail?std::string(" ")+detail:""));}
    }
    void init(const std::wstring& filename){
        ComPtr<IDXGIFactory1> factory;hr(CreateDXGIFactory1(IID_PPV_ARGS(&factory)),"factory");
        for(UINT i=0;;++i){ComPtr<IDXGIAdapter1> a;HRESULT r=factory->EnumAdapters1(i,&a);if(r==DXGI_ERROR_NOT_FOUND)break;hr(r,"enumerate adapters");DXGI_ADAPTER_DESC1 d{};hr(a->GetDesc1(&d),"adapter desc");
            if(d.VendorId==0x10de&&!(d.Flags&DXGI_ADAPTER_FLAG_SOFTWARE)){adapter=a;std::wcout<<L"Adapter="<<d.Description<<L" LUID="<<d.AdapterLuid.HighPart<<L":"<<d.AdapterLuid.LowPart<<L"\n";break;}}
        if(!adapter)throw std::runtime_error("no NVIDIA hardware adapter");
        D3D_FEATURE_LEVEL actual{};const D3D_FEATURE_LEVEL levels[]={D3D_FEATURE_LEVEL_11_1,D3D_FEATURE_LEVEL_11_0};
        hr(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,levels,2,D3D11_SDK_VERSION,&producer,&actual,&pctx),"producer device");
        hr(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,levels,2,D3D11_SDK_VERSION,&encoderDevice,&actual,&ectx),"encoder device");
        hr(pctx.As(&pctx1),"D3D11.1 producer context");hr(encoderDevice.As(&enc1),"D3D11.1 encoder device");
        if(stress){
            // High-motion textured scene. Pixel shader generates every pixel on GPU,
            // with independently hashed coarse/detail blocks and moving phase.
            const char* hlsl=R"(
cbuffer Data:register(b0){ uint frame;uint3 reserved; }
struct V { float4 pos:SV_Position; };
V vert(uint id:SV_VertexID){V v;float2 xy=float2((id<<1)&2,id&2);v.pos=float4(xy*float2(2,-2)+float2(-1,1),0,1);return v;}
uint hash32(uint x){x^=x>>16;x*=0x7feb352du;x^=x>>15;x*=0x846ca68bu;x^=x>>16;return x;}
float4 pix(V v):SV_Target{
 uint2 p=(uint2)v.pos.xy;
 uint a=hash32((p.x+frame*11)/4+65537u*((p.y+frame*7)/4)+frame*971u);
 uint b=hash32((p.x+frame*3)/16+65537u*((p.y+frame*5)/16)+frame*41u);
 float3 fine=float3(a&255,(a>>8)&255,(a>>16)&255)/255.0;
 float3 coarse=float3(b&255,(b>>8)&255,(b>>16)&255)/255.0;
 return float4(fine*.50+coarse*.50,1);
})";
            auto compile=[&](const char* entry,const char* profile){ComPtr<ID3DBlob> code,msg;HRESULT r=D3DCompile(hlsl,std::strlen(hlsl),nullptr,nullptr,nullptr,entry,profile,D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&msg);if(FAILED(r)&&msg)std::cerr<<static_cast<const char*>(msg->GetBufferPointer())<<"\n";hr(r,"compile synthetic shader");return code;};
            auto v=compile("vert","vs_5_0"),f=compile("pix","ps_5_0");hr(producer->CreateVertexShader(v->GetBufferPointer(),v->GetBufferSize(),nullptr,&vs),"create synthetic VS");hr(producer->CreatePixelShader(f->GetBufferPointer(),f->GetBufferSize(),nullptr,&ps),"create synthetic PS");
            D3D11_BUFFER_DESC cb{};cb.ByteWidth=16;cb.Usage=D3D11_USAGE_DEFAULT;cb.BindFlags=D3D11_BIND_CONSTANT_BUFFER;hr(producer->CreateBuffer(&cb,nullptr,&frameConst),"create frame constants");
        }
        dll=LoadLibraryExW(L"nvEncodeAPI64.dll",nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);win(dll!=nullptr,"load system NVENC");
        auto getMax=reinterpret_cast<NVENCSTATUS(NVENCAPI*)(uint32_t*)>(GetProcAddress(dll,"NvEncodeAPIGetMaxSupportedVersion"));
        auto create=reinterpret_cast<NVENCSTATUS(NVENCAPI*)(NV_ENCODE_API_FUNCTION_LIST*)>(GetProcAddress(dll,"NvEncodeAPICreateInstance"));
        win(getMax&&create,"NVENC entrypoints");uint32_t maxVer=0;check(getMax(&maxVer),"driver API max");
        std::cout<<"API runtime max="<<(maxVer>>4)<<"."<<(maxVer&15)<<" compile="<<NVENCAPI_MAJOR_VERSION<<"."<<NVENCAPI_MINOR_VERSION<<"\n";
        if(maxVer<((NVENCAPI_MAJOR_VERSION<<4)|NVENCAPI_MINOR_VERSION))throw std::runtime_error("driver API too old");
        api.version=NV_ENCODE_API_FUNCTION_LIST_VER;check(create(&api),"create function list");
        NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS open{};open.version=NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;open.device=encoderDevice.Get();open.deviceType=NV_ENC_DEVICE_TYPE_DIRECTX;open.apiVersion=NVENCAPI_VERSION;
        check(api.nvEncOpenEncodeSessionEx(&open,&enc),"open DirectX session");
        NV_ENC_PRESET_CONFIG preset{};preset.version=NV_ENC_PRESET_CONFIG_VER;preset.presetCfg.version=NV_ENC_CONFIG_VER;
        check(api.nvEncGetEncodePresetConfigEx(enc,NV_ENC_CODEC_HEVC_GUID,NV_ENC_PRESET_P1_GUID,NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,&preset),"P1 ULL preset");
        NV_ENC_CONFIG cfg=preset.presetCfg;cfg.version=NV_ENC_CONFIG_VER;cfg.profileGUID=NV_ENC_HEVC_PROFILE_MAIN_GUID;cfg.gopLength=30;cfg.frameIntervalP=1;
        cfg.rcParams.rateControlMode=NV_ENC_PARAMS_RC_CBR;cfg.rcParams.averageBitRate=50000000;cfg.rcParams.maxBitRate=50000000;cfg.rcParams.vbvBufferSize=2000000;cfg.rcParams.vbvInitialDelay=2000000;
        cfg.rcParams.enableLookahead=0;cfg.rcParams.lookaheadDepth=0;cfg.rcParams.zeroReorderDelay=1;cfg.rcParams.enableAQ=0;cfg.rcParams.enableTemporalAQ=0;cfg.rcParams.multiPass=NV_ENC_MULTI_PASS_DISABLED;
        auto& hevc=cfg.encodeCodecConfig.hevcConfig;hevc.idrPeriod=30;hevc.chromaFormatIDC=1;hevc.repeatSPSPPS=1;hevc.outputAUD=1;hevc.inputBitDepth=NV_ENC_BIT_DEPTH_8;hevc.outputBitDepth=NV_ENC_BIT_DEPTH_8;
        auto& vui=hevc.hevcVUIParameters;vui.videoSignalTypePresentFlag=1;vui.videoFormat=NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;vui.videoFullRangeFlag=0;vui.colourDescriptionPresentFlag=1;vui.colourPrimaries=NV_ENC_VUI_COLOR_PRIMARIES_BT709;vui.transferCharacteristics=NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SRGB;vui.colourMatrix=NV_ENC_VUI_MATRIX_COEFFS_BT709;
        NV_ENC_INITIALIZE_PARAMS init{};init.version=NV_ENC_INITIALIZE_PARAMS_VER;init.encodeGUID=NV_ENC_CODEC_HEVC_GUID;init.presetGUID=NV_ENC_PRESET_P1_GUID;init.tuningInfo=NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;init.encodeWidth=W;init.encodeHeight=H;init.darWidth=W;init.darHeight=H;init.frameRateNum=FPS;init.frameRateDen=1;init.enableEncodeAsync=1;init.enablePTD=1;init.encodeConfig=&cfg;init.maxEncodeWidth=W;init.maxEncodeHeight=H;
        check(api.nvEncInitializeEncoder(enc,&init),"initialize HEVC Main");
        for(auto& slot:slots){
            D3D11_TEXTURE2D_DESC desc{};desc.Width=W;desc.Height=H;desc.MipLevels=1;desc.ArraySize=1;desc.Format=FMT;desc.SampleDesc.Count=1;desc.Usage=D3D11_USAGE_DEFAULT;desc.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;desc.MiscFlags=D3D11_RESOURCE_MISC_SHARED_NTHANDLE|D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
            hr(producer->CreateTexture2D(&desc,nullptr,&slot.source),"create shared texture");hr(producer->CreateRenderTargetView(slot.source.Get(),nullptr,&slot.rtv),"producer RTV");
            ComPtr<IDXGIResource1> resource;hr(slot.source.As(&resource),"query DXGI resource");hr(resource->CreateSharedHandle(nullptr,DXGI_SHARED_RESOURCE_READ|DXGI_SHARED_RESOURCE_WRITE,nullptr,&slot.shared.v),"create NT shared handle");
            hr(enc1->OpenSharedResource1(slot.shared.v,IID_PPV_ARGS(&slot.opened)),"open texture on separate encoder device");
            hr(slot.source.As(&slot.writeKey),"producer keyed mutex");hr(slot.opened.As(&slot.readKey),"consumer keyed mutex");
            ID3D11Texture2D* regTex=slot.opened.Get();if(copyMode){desc.MiscFlags=0;desc.BindFlags=D3D11_BIND_SHADER_RESOURCE;hr(encoderDevice->CreateTexture2D(&desc,nullptr,&slot.local),"create local encoder texture");regTex=slot.local.Get();}
            NV_ENC_REGISTER_RESOURCE reg{};reg.version=NV_ENC_REGISTER_RESOURCE_VER;reg.resourceType=NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;reg.width=W;reg.height=H;reg.pitch=0;reg.resourceToRegister=regTex;reg.bufferFormat=NVFMT;reg.bufferUsage=NV_ENC_INPUT_IMAGE;
            check(api.nvEncRegisterResource(enc,&reg),"register GPU input texture");slot.reg=reg.registeredResource;
            NV_ENC_CREATE_BITSTREAM_BUFFER bs{};bs.version=NV_ENC_CREATE_BITSTREAM_BUFFER_VER;check(api.nvEncCreateBitstreamBuffer(enc,&bs),"create compressed output");slot.bitstream=bs.bitstreamBuffer;
            slot.event.v=CreateEventW(nullptr,FALSE,FALSE,nullptr);win(slot.event.v!=nullptr,"create completion event");NV_ENC_EVENT_PARAMS ev{};ev.version=NV_ENC_EVENT_PARAMS_VER;ev.completionEvent=slot.event.v;check(api.nvEncRegisterAsyncEvent(enc,&ev),"register completion");slot.eventRegistered=true;
        }
        eos.v=CreateEventW(nullptr,FALSE,FALSE,nullptr);win(eos.v!=nullptr,"create EOS event");NV_ENC_EVENT_PARAMS ev{};ev.version=NV_ENC_EVENT_PARAMS_VER;ev.completionEvent=eos.v;check(api.nvEncRegisterAsyncEvent(enc,&ev),"register EOS");eosRegistered=true;
        timer.v=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_MODIFY_STATE|SYNCHRONIZE);win(timer.v!=nullptr,"create high-resolution pacing timer");
        out.open(filename,std::ios::binary|std::ios::out|std::ios::trunc);if(!out)throw std::runtime_error("output open failed");
    }
    void render(Slot& s,uint64_t seq){
        const HRESULT a=s.writeKey->AcquireSync(0,100);if(a!=S_OK)throw std::runtime_error("producer mutex not acquired "+std::to_string(a));s.writeHeld=true;
        const float red[]={1,0,0,1},green[]={0,1,0,1},blue[]={0,0,1,1};const float p=.1f+.1f*float(seq%8);const float gray[]={p,p,p,1};
        // Static RGB primaries and known sequence-dependent neutral patch; no CPU pixel upload.
        D3D11_RECT rects[]={{0,0,LONG(W/2),LONG(H/2)},{LONG(W/2),0,LONG(W),LONG(H/2)},{0,LONG(H/2),LONG(W/2),LONG(H)},{LONG(W/2),LONG(H/2),LONG(W),LONG(H)}};
        if(stress){
            uint32_t data[4]={static_cast<uint32_t>(seq),0,0,0};pctx->UpdateSubresource(frameConst.Get(),0,nullptr,data,0,0);
            ID3D11RenderTargetView* target=s.rtv.Get();pctx->OMSetRenderTargets(1,&target,nullptr);D3D11_VIEWPORT viewport{0,0,float(W),float(H),0,1};pctx->RSSetViewports(1,&viewport);
            pctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);pctx->VSSetShader(vs.Get(),nullptr,0);pctx->PSSetShader(ps.Get(),nullptr,0);ID3D11Buffer* cb=frameConst.Get();pctx->PSSetConstantBuffers(0,1,&cb);pctx->Draw(3,0);pctx->OMSetRenderTargets(0,nullptr,nullptr);
            rects[0]={0,0,256,256};rects[1]={LONG(W/2),0,LONG(W/2+256),256};rects[2]={0,LONG(H/2),256,LONG(H/2+256)};rects[3]={LONG(W/2),LONG(H/2),LONG(W/2+256),LONG(H/2+256)};
        }
        pctx1->ClearView(s.rtv.Get(),red,rects,1);pctx1->ClearView(s.rtv.Get(),green,rects+1,1);pctx1->ClearView(s.rtv.Get(),blue,rects+2,1);pctx1->ClearView(s.rtv.Get(),gray,rects+3,1);
        pctx->Flush();hr(s.writeKey->ReleaseSync(1),"producer release key1");s.writeHeld=false;
    }
    void submit(size_t i,uint64_t seq){
        Slot& s=slots[i];if(s.mapped||s.readHeld)throw std::runtime_error("slot reused before completion");s.seq=seq;s.captured=Clock::now();
        render(s,seq);renderMs.push_back(ms(Clock::now()-s.captured));
        const auto start=Clock::now();const HRESULT a=s.readKey->AcquireSync(1,100);if(a!=S_OK)throw std::runtime_error("encoder mutex not acquired "+std::to_string(a));s.readHeld=true;
        if(copyMode){ectx->CopyResource(s.local.Get(),s.opened.Get());ectx->Flush();hr(s.readKey->ReleaseSync(0),"copy-read release key0");s.readHeld=false;}
        NV_ENC_MAP_INPUT_RESOURCE map{};map.version=NV_ENC_MAP_INPUT_RESOURCE_VER;map.registeredResource=s.reg;check(api.nvEncMapInputResource(enc,&map),"map registered GPU texture");s.mapped=map.mappedResource;if(map.mappedBufferFmt!=NVFMT)throw std::runtime_error("unexpected mapped pixel format");
        NV_ENC_PIC_PARAMS pic{};pic.version=NV_ENC_PIC_PARAMS_VER;pic.inputBuffer=s.mapped;pic.bufferFmt=NVFMT;pic.inputWidth=W;pic.inputHeight=H;pic.outputBitstream=s.bitstream;pic.completionEvent=s.event.v;pic.pictureStruct=NV_ENC_PIC_STRUCT_FRAME;pic.inputTimeStamp=seq;pic.inputDuration=1;pic.frameIdx=static_cast<uint32_t>(seq);
        if(seq==0)pic.encodePicFlags=NV_ENC_PIC_FLAG_FORCEIDR|NV_ENC_PIC_FLAG_OUTPUT_SPSPPS;
        s.submitted=Clock::now();const NVENCSTATUS st=api.nvEncEncodePicture(enc,&pic);if(st==NV_ENC_ERR_NEED_MORE_INPUT)++needMore;else check(st,"submit encode");
        submitMs.push_back(ms(Clock::now()-start));pending.push_back(i);++submitted;maxInFlight=std::max(maxInFlight,static_cast<unsigned>(pending.size()));
    }
    void completeFront(bool wait){
        if(pending.empty())return;Slot& s=slots[pending.front()];
        const DWORD r=WaitForSingleObject(s.event.v,wait?2000:0);if(r==WAIT_TIMEOUT&&!wait)return;if(r!=WAIT_OBJECT_0)throw std::runtime_error("NVENC completion timeout/failure");
        // Caller consumes oldest event in encode order; event already signalled, lock without waiting.
        const auto completedAt=Clock::now();NV_ENC_LOCK_BITSTREAM lock{};lock.version=NV_ENC_LOCK_BITSTREAM_VER;lock.outputBitstream=s.bitstream;lock.doNotWait=1;
        check(api.nvEncLockBitstream(enc,&lock),"lock encoded AU");s.locked=true;
        if(lock.outputTimeStamp!=s.seq||!lock.bitstreamBufferPtr||!lock.bitstreamSizeInBytes||lock.bitstreamSizeInBytes>8*1024*1024||lock.pictureType==NV_ENC_PIC_TYPE_B)throw std::runtime_error("picture identity, size or B-frame mismatch");
        auto* p=static_cast<const unsigned char*>(lock.bitstreamBufferPtr);if(lock.bitstreamSizeInBytes<5||p[0]||p[1]||(p[2]!=1&&(p[2]!=0||p[3]!=1)))throw std::runtime_error("non Annex-B packet");
        out.write(reinterpret_cast<const char*>(p),lock.bitstreamSizeInBytes);if(!out)throw std::runtime_error("write encoded output");totalBytes+=lock.bitstreamSizeInBytes;
        check(api.nvEncUnlockBitstream(enc,s.bitstream),"unlock output");s.locked=false;check(api.nvEncUnmapInputResource(enc,s.mapped),"unmap input");s.mapped=nullptr;
        if(s.readHeld){hr(s.readKey->ReleaseSync(0),"encoder release key0");s.readHeld=false;}
        completionMs.push_back(ms(completedAt-s.submitted));lag.push_back(ms(Clock::now()-s.captured));pending.pop_front();++completed;
    }
    // Wait for either current oldest completion or scheduled source tick, not another 8.3 ms of queue latency.
    void pace(Clock::time_point target){
        while(Clock::now()<target){
            if(!pending.empty()){
                auto old=pending.size();completeFront(false);if(pending.size()!=old)continue;
            }
            const auto remain=std::chrono::duration_cast<std::chrono::nanoseconds>(target-Clock::now()).count();if(remain<=0)break;
            LARGE_INTEGER due{};due.QuadPart=-std::max<int64_t>(1,remain/100);win(SetWaitableTimer(timer.v,&due,0,nullptr,nullptr,FALSE)!=FALSE,"set pace timer");
            if(pending.empty()){win(WaitForSingleObject(timer.v,50)==WAIT_OBJECT_0,"wait pace timer");break;}
            // Wait consumes auto-reset event, so signal it back before completeFront reads it.
            HANDLE waits[]={slots[pending.front()].event.v,timer.v};DWORD r=WaitForMultipleObjects(2,waits,FALSE,50);
            if(r==WAIT_OBJECT_0){win(SetEvent(waits[0])!=FALSE,"restore signaled completion");completeFront(false);}else if(r==WAIT_OBJECT_0+1)break;else throw std::runtime_error("pace wait failed");
        }
    }
    void run(unsigned count,bool paced){
        const auto begin=Clock::now();for(unsigned seq=0;seq<count;++seq){
            if(paced){auto target=begin+std::chrono::nanoseconds(int64_t(seq)*1000000000/FPS);pace(target);scheduleLate.push_back(std::max(0.0,ms(Clock::now()-target)));}
            size_t i=seq%NSLOT;while(pending.size()>=NSLOT)completeFront(true);
            // Drain previous completed frames promptly, leaving other in-flight surfaces bounded.
            for(;;){auto old=pending.size();completeFront(false);if(old==pending.size())break;}
            submit(i,seq);
        }
        NV_ENC_PIC_PARAMS end{};end.version=NV_ENC_PIC_PARAMS_VER;end.encodePicFlags=NV_ENC_PIC_FLAG_EOS;end.completionEvent=eos.v;check(api.nvEncEncodePicture(enc,&end),"send EOS");
        while(!pending.empty())completeFront(true);win(WaitForSingleObject(eos.v,2000)==WAIT_OBJECT_0,"EOS event");out.flush();if(!out)throw std::runtime_error("output flush");
        const double seconds=std::chrono::duration<double>(Clock::now()-begin).count();
        auto stats=[](const char* label,std::vector<double> v){if(v.empty())return;std::sort(v.begin(),v.end());std::cout<<label<<"_avg_ms="<<std::accumulate(v.begin(),v.end(),0.0)/v.size()<<" p95="<<v[std::min(v.size()-1,(v.size()*95)/100)]<<" max="<<v.back()<<"\n";};
        std::cout<<std::fixed<<std::setprecision(3)<<"RESULT mode="<<(copyMode?"GPU-copy":"shared-direct")<<" stress="<<stress<<" paced="<<paced<<" frames="<<completed<<" submitted="<<submitted<<" seconds="<<seconds<<" fps="<<completed/seconds<<" bytes="<<totalBytes<<" in_flight="<<maxInFlight<<" need_more="<<needMore<<"\n";
        stats("capture_gpu_render_release",renderMs);stats("acquire_map_submit",submitMs);stats("submit_to_completion_observed",completionMs);stats("capture_to_output",lag);stats("source_schedule_late",scheduleLate);
        if(completed!=count||submitted!=count)throw std::runtime_error("missing output pictures");
    }
    ~Proof(){
        if(enc){
            for(auto& s:slots){if(s.locked)api.nvEncUnlockBitstream(enc,s.bitstream);if(s.mapped)api.nvEncUnmapInputResource(enc,s.mapped);
                if(s.readHeld)s.readKey->ReleaseSync(0);if(s.writeHeld)s.writeKey->ReleaseSync(0);
                if(s.eventRegistered){NV_ENC_EVENT_PARAMS ev{};ev.version=NV_ENC_EVENT_PARAMS_VER;ev.completionEvent=s.event.v;api.nvEncUnregisterAsyncEvent(enc,&ev);}
                if(s.bitstream)api.nvEncDestroyBitstreamBuffer(enc,s.bitstream);if(s.reg)api.nvEncUnregisterResource(enc,s.reg);}
            if(eosRegistered){NV_ENC_EVENT_PARAMS ev{};ev.version=NV_ENC_EVENT_PARAMS_VER;ev.completionEvent=eos.v;api.nvEncUnregisterAsyncEvent(enc,&ev);}api.nvEncDestroyEncoder(enc);
        }
        if(dll)FreeLibrary(dll);
    }
};
int wmain(int argc,wchar_t**argv){
    if(argc!=5&&argc!=6){std::cerr<<"usage: proof.exe OUTPUT.hevc FRAMES direct|copy paced|unpaced [stress]\n";return 2;}
    try{const unsigned n=static_cast<unsigned>(std::stoul(argv[2]));const std::wstring mode=argv[3],rate=argv[4];if(n<1||n>600||(mode!=L"direct"&&mode!=L"copy")||(rate!=L"paced"&&rate!=L"unpaced"))return 2;
        if(GetFileAttributesW(argv[1])!=INVALID_FILE_ATTRIBUTES)throw std::runtime_error("output already exists");if(argc==6&&std::wstring(argv[5])!=L"stress")return 2;Proof p(mode==L"copy",argc==6);p.init(argv[1]);p.run(n,rate==L"paced");return 0;
    }catch(const std::exception& e){std::cerr<<"FAIL: "<<e.what()<<"\n";return 1;}
}
