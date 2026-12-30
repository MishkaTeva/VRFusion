// Manual A5 hardware diagnostic: no VR runtime, shared mapping or network.
// Encode exactly the same synthetic RGBA frames in separate CBR sessions.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <nvEncodeAPI.h>
#include <algorithm>
#include <string>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <vector>
#include "h264_qp_preview.h"
#include "stream_policy.h"
using Microsoft::WRL::ComPtr;
using namespace vrfusion_native::qp_preview;
namespace fs=std::filesystem;
constexpr unsigned Frames=120, Fps=60;
static void require(bool v,const char* msg){if(!v)throw std::runtime_error(msg);}
static void check(NVENCSTATUS status,const char* msg){
    if(status!=NV_ENC_SUCCESS)throw std::runtime_error(std::string(msg)+" NVENC="+std::to_string(status));
}
struct Session {
    HMODULE dll=nullptr;
    NV_ENCODE_API_FUNCTION_LIST api{};
    void* enc=nullptr;
    NV_ENC_REGISTERED_PTR reg=nullptr;
    NV_ENC_INPUT_PTR mapped=nullptr;
    NV_ENC_OUTPUT_PTR output=nullptr;
    HANDLE event=nullptr;
    bool eventRegistered=false,locked=false,inFlight=false;
    ~Session(){
        if(enc){
            if(locked)api.nvEncUnlockBitstream(enc,output);
            if(!inFlight){
                if(mapped)api.nvEncUnmapInputResource(enc,mapped);
                if(reg)api.nvEncUnregisterResource(enc,reg);
                if(output)api.nvEncDestroyBitstreamBuffer(enc,output);
                if(eventRegistered){NV_ENC_EVENT_PARAMS ev{};ev.version=NV_ENC_EVENT_PARAMS_VER;ev.completionEvent=event;api.nvEncUnregisterAsyncEvent(enc,&ev);}
            }
            api.nvEncDestroyEncoder(enc);
        }
        if(event)CloseHandle(event);
        if(dll)FreeLibrary(dll);
    }
    void Open(ID3D11Device* dev,ID3D11Texture2D* texture,bool useMap,unsigned bps){
        dll=LoadLibraryExW(L"nvEncodeAPI64.dll",nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);
        require(dll!=nullptr,"NVENC DLL unavailable");
        auto maxVersion=reinterpret_cast<NVENCSTATUS(NVENCAPI*)(uint32_t*)>(GetProcAddress(dll,"NvEncodeAPIGetMaxSupportedVersion"));
        auto create=reinterpret_cast<NVENCSTATUS(NVENCAPI*)(NV_ENCODE_API_FUNCTION_LIST*)>(GetProcAddress(dll,"NvEncodeAPICreateInstance"));
        require(maxVersion&&create,"NVENC exports missing");
        uint32_t version=0;check(maxVersion(&version),"max API");
        require(version>=((NVENCAPI_MAJOR_VERSION<<4)|NVENCAPI_MINOR_VERSION),"driver API too old");
        api.version=NV_ENCODE_API_FUNCTION_LIST_VER;check(create(&api),"create API");
        NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS open{};open.version=NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
        open.device=dev;open.deviceType=NV_ENC_DEVICE_TYPE_DIRECTX;open.apiVersion=NVENCAPI_VERSION;
        check(api.nvEncOpenEncodeSessionEx(&open,&enc),"open NVENC");
        NV_ENC_PRESET_CONFIG p{};p.version=NV_ENC_PRESET_CONFIG_VER;p.presetCfg.version=NV_ENC_CONFIG_VER;
        check(api.nvEncGetEncodePresetConfigEx(enc,NV_ENC_CODEC_H264_GUID,NV_ENC_PRESET_P1_GUID,NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,&p),"preset");
        auto cfg=p.presetCfg;cfg.version=NV_ENC_CONFIG_VER;cfg.profileGUID=NV_ENC_H264_PROFILE_HIGH_GUID;
        cfg.gopLength=15;cfg.frameIntervalP=1;
        cfg.rcParams.enableLookahead=0;cfg.rcParams.lookaheadDepth=0;cfg.rcParams.zeroReorderDelay=1;
        cfg.rcParams.enableAQ=0;cfg.rcParams.enableTemporalAQ=0;cfg.rcParams.multiPass=NV_ENC_MULTI_PASS_DISABLED;
        cfg.rcParams.rateControlMode=NV_ENC_PARAMS_RC_CBR;cfg.rcParams.averageBitRate=bps;cfg.rcParams.maxBitRate=bps;
        cfg.rcParams.vbvBufferSize=vrfusion_native::VbvBits(bps,Fps);cfg.rcParams.vbvInitialDelay=cfg.rcParams.vbvBufferSize;
        // Pinned SDK has a separate emphasis-map capability, not a DELTA-map
        // capability bit. For this isolated test only, actual init/encode and
        // decoded output are the evidence; do not infer support from emphasis.
        cfg.rcParams.qpMapMode=useMap?NV_ENC_QP_MAP_DELTA:NV_ENC_QP_MAP_DISABLED;
        auto& h=cfg.encodeCodecConfig.h264Config;h.idrPeriod=cfg.gopLength;h.chromaFormatIDC=1;h.repeatSPSPPS=1;h.outputAUD=1;
        h.inputBitDepth=NV_ENC_BIT_DEPTH_8;h.outputBitDepth=NV_ENC_BIT_DEPTH_8;
        auto& vui=h.h264VUIParameters;vui.videoSignalTypePresentFlag=1;vui.videoFormat=NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;
        vui.videoFullRangeFlag=0;vui.colourDescriptionPresentFlag=1;vui.colourPrimaries=NV_ENC_VUI_COLOR_PRIMARIES_BT709;
        vui.transferCharacteristics=NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SRGB;vui.colourMatrix=NV_ENC_VUI_MATRIX_COEFFS_BT709;
        NV_ENC_INITIALIZE_PARAMS init{};init.version=NV_ENC_INITIALIZE_PARAMS_VER;init.encodeGUID=NV_ENC_CODEC_H264_GUID;
        init.presetGUID=NV_ENC_PRESET_P1_GUID;init.tuningInfo=NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;
        init.encodeWidth=kWidth;init.encodeHeight=kHeight;init.darWidth=kWidth;init.darHeight=kHeight;
        init.frameRateNum=Fps;init.frameRateDen=1;init.enableEncodeAsync=1;init.enablePTD=1;
        init.encodeConfig=&cfg;init.maxEncodeWidth=kWidth;init.maxEncodeHeight=kHeight;
        check(api.nvEncInitializeEncoder(enc,&init),useMap?"initialize delta":"initialize flat");
        NV_ENC_REGISTER_RESOURCE r{};r.version=NV_ENC_REGISTER_RESOURCE_VER;r.resourceType=NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
        r.width=kWidth;r.height=kHeight;r.resourceToRegister=texture;r.bufferFormat=NV_ENC_BUFFER_FORMAT_ABGR;r.bufferUsage=NV_ENC_INPUT_IMAGE;
        check(api.nvEncRegisterResource(enc,&r),"register RGBA texture");reg=r.registeredResource;
        NV_ENC_CREATE_BITSTREAM_BUFFER bs{};bs.version=NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
        check(api.nvEncCreateBitstreamBuffer(enc,&bs),"create bitstream");output=bs.bitstreamBuffer;
        event=CreateEventW(nullptr,FALSE,FALSE,nullptr);require(event!=nullptr,"create completion event");
        NV_ENC_EVENT_PARAMS ev{};ev.version=NV_ENC_EVENT_PARAMS_VER;ev.completionEvent=event;
        check(api.nvEncRegisterAsyncEvent(enc,&ev),"register completion event");eventRegistered=true;
    }
    size_t Encode(unsigned i,Map* qp,std::ofstream& file,uint32_t& avgQp){
        NV_ENC_MAP_INPUT_RESOURCE m{};m.version=NV_ENC_MAP_INPUT_RESOURCE_VER;m.registeredResource=reg;
        check(api.nvEncMapInputResource(enc,&m),"map resource");mapped=m.mappedResource;
        require(m.mappedBufferFmt==NV_ENC_BUFFER_FORMAT_ABGR,"mapped format");
        NV_ENC_PIC_PARAMS p{};p.version=NV_ENC_PIC_PARAMS_VER;p.inputBuffer=mapped;p.bufferFmt=m.mappedBufferFmt;
        p.inputWidth=kWidth;p.inputHeight=kHeight;p.outputBitstream=output;p.completionEvent=event;
        p.pictureStruct=NV_ENC_PIC_STRUCT_FRAME;p.inputTimeStamp=i+1;p.inputDuration=1;p.frameIdx=i;
        if(qp){p.qpDeltaMap=qp->data();p.qpDeltaMapSize=static_cast<uint32_t>(qp->size());}
        if(i==0)p.encodePicFlags=NV_ENC_PIC_FLAG_FORCEIDR|NV_ENC_PIC_FLAG_OUTPUT_SPSPPS;
        check(api.nvEncEncodePicture(enc,&p),"encode picture");inFlight=true;
        require(WaitForSingleObject(event,1500)==WAIT_OBJECT_0,"completion timeout");inFlight=false;
        NV_ENC_LOCK_BITSTREAM l{};l.version=NV_ENC_LOCK_BITSTREAM_VER;l.outputBitstream=output;l.doNotWait=1;
        check(api.nvEncLockBitstream(enc,&l),"lock bitstream");locked=true;
        require(l.outputTimeStamp==i+1&&l.pictureType!=NV_ENC_PIC_TYPE_B&&l.bitstreamBufferPtr&&l.bitstreamSizeInBytes>=5&&l.bitstreamSizeInBytes<=8u*1024u*1024u,"wrong output identity");
        require(vrfusion_native::ValidH264Au(static_cast<const uint8_t*>(l.bitstreamBufferPtr),l.bitstreamSizeInBytes,i==0),"invalid H264 AU");
        file.write(static_cast<const char*>(l.bitstreamBufferPtr),static_cast<std::streamsize>(l.bitstreamSizeInBytes));
        require(bool(file),"output write failed");
        const auto size=l.bitstreamSizeInBytes;avgQp=l.frameAvgQP;
        check(api.nvEncUnlockBitstream(enc,output),"unlock bitstream");locked=false;
        check(api.nvEncUnmapInputResource(enc,mapped),"unmap resource");mapped=nullptr;
        return size;
    }
};
static std::uint8_t Gray(unsigned x,unsigned y,unsigned f){
    x%=1080u;
    return static_cast<std::uint8_t>(24u+(((x/4u+y/4u+f/3u)&1u)*64u)+
        (((x+f*2u)*3u+(y+f)*5u+((x/16u)^(y/16u))*17u)%120u));
}
static void Run(ID3D11Device* dev,ID3D11DeviceContext* ctx,const fs::path& out,bool useMap,unsigned bps){
    require(!fs::exists(out),"output path already exists");
    D3D11_TEXTURE2D_DESC desc{};desc.Width=kWidth;desc.Height=kHeight;desc.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.MipLevels=1;desc.ArraySize=1;desc.SampleDesc.Count=1;desc.Usage=D3D11_USAGE_DEFAULT;desc.BindFlags=D3D11_BIND_RENDER_TARGET;
    ComPtr<ID3D11Texture2D> texture;require(SUCCEEDED(dev->CreateTexture2D(&desc,nullptr,&texture)),"create private texture");
    Session s;s.Open(dev,texture.Get(),useMap,bps);
    std::ofstream file(out,std::ios::binary);require(bool(file),"open output");
    std::vector<uint8_t> rgb(static_cast<size_t>(kWidth)*kHeight*4u);
    size_t total=0,maxAu=0;uint64_t totalQp=0;Map map{};
    const auto start=std::chrono::steady_clock::now();
    for(unsigned i=0;i<Frames;++i){
        for(unsigned y=0;y<static_cast<unsigned>(kHeight);++y)for(unsigned x=0;x<static_cast<unsigned>(kWidth);++x){
            auto* p=rgb.data()+(static_cast<size_t>(y)*kWidth+x)*4u;const auto g=Gray(x,y,i);
            p[0]=g;p[1]=g;p[2]=g;p[3]=255;
        }
        ctx->UpdateSubresource(texture.Get(),0,nullptr,rgb.data(),kWidth*4,0);ctx->Flush();
        if(useMap){const FrameKey key{2,i+1};const Evidence e{key,{1080,1080},{1080,1080},0,true};
            require(Build(true,true,kWidth,kHeight,key,e,map),"known fixture map rejected");}
        uint32_t qp=0;const auto n=s.Encode(i,useMap?&map:nullptr,file,qp);total+=n;maxAu=(std::max)(maxAu,n);totalQp+=qp;
        require(total<=32u*1024u*1024u,"bounded encoded output exceeded");
    }
    file.flush();require(bool(file),"flush output");
    const auto elapsed=std::chrono::duration<double>(std::chrono::steady_clock::now()-start).count();
    std::cout<<"A5_NVENC mode="<<(useMap?"delta":"flat")<<" frames="<<Frames<<" bytes="<<total<<" max_au="<<maxAu
        <<" avg_qp="<<double(totalQp)/Frames<<" elapsed_s="<<elapsed<<" configured_bps="<<bps<<"\n";
}
int wmain(int argc,wchar_t**argv){try{
    require(argc>=3&&argc<=5&&std::wstring(argv[1])==L"--isolated-hardware-test","usage: probe --isolated-hardware-test stage [--delta-first] [--24mbps]");
    bool deltaFirst=false;unsigned bps=12000000;
    for(int i=3;i<argc;++i){
        const std::wstring option(argv[i]);
        if(option==L"--delta-first"&&!deltaFirst)deltaFirst=true;
        else if(option==L"--24mbps"&&bps==12000000)bps=24000000;
        else throw std::invalid_argument("unexpected/duplicate fixture option");
    }
    const fs::path stage(argv[2]);require(fs::is_directory(stage),"stage does not exist");
    ComPtr<IDXGIFactory1> factory;require(SUCCEEDED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))),"create DXGI factory");
    ComPtr<IDXGIAdapter1> adapter;
    for(UINT i=0;;++i){ComPtr<IDXGIAdapter1> next;auto hr=factory->EnumAdapters1(i,&next);if(hr==DXGI_ERROR_NOT_FOUND)break;
        require(SUCCEEDED(hr),"enumerate adapter");DXGI_ADAPTER_DESC1 d{};require(SUCCEEDED(next->GetDesc1(&d)),"adapter desc");
        if(d.VendorId==0x10de&&!(d.Flags&DXGI_ADAPTER_FLAG_SOFTWARE)){adapter=next;break;}}
    require(bool(adapter),"NVIDIA adapter unavailable");
    ComPtr<ID3D11Device> dev;ComPtr<ID3D11DeviceContext> ctx;const D3D_FEATURE_LEVEL level=D3D_FEATURE_LEVEL_11_0;
    require(SUCCEEDED(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,0,&level,1,D3D11_SDK_VERSION,&dev,nullptr,&ctx)),"D3D11 device");
    // Counterbalance session order on repeat; never overwrite existing outputs.
    require(!fs::exists(stage/L"flat.h264")&&!fs::exists(stage/L"delta.h264"),"output path already exists");
    if(deltaFirst){
        Run(dev.Get(),ctx.Get(),stage/L"delta.h264",true,bps);
        Run(dev.Get(),ctx.Get(),stage/L"flat.h264",false,bps);
    }else{
        Run(dev.Get(),ctx.Get(),stage/L"flat.h264",false,bps);
        Run(dev.Get(),ctx.Get(),stage/L"delta.h264",true,bps);
    }
    return 0;
}catch(const std::exception&e){std::cerr<<"A5_NVENC_FAILED "<<e.what()<<"\n";return 1;}}
