#define NOMINMAX
#undef NDEBUG
#include "gpu_l4_atlas.h"
#include "../../driver_vrfusion/src/l4_session_ring.h"
#include "../../driver_vrfusion/src/l4_capture_coordinator.h"
#include <thread>
#include <cassert>
#include <cstdio>
#include <string>
#include <vector>
#pragma comment(lib,"d3d11.lib")
using namespace vrfusion::l4;
using namespace vrfusion::l4::session;
namespace local=vrfusion::l4::session::local;
static std::wstring TestPipe(uint32_t pid){return std::wstring(L"\\\\.\\pipe\\VRFusionL4Fixture_")+std::to_wstring(pid);}
struct Handle {
    HANDLE value=nullptr;
    ~Handle(){if(value)CloseHandle(value);}
};
struct Device {
    ComPtr<ID3D11Device> d;ComPtr<ID3D11DeviceContext> c;
    Device(){
        auto level=D3D_FEATURE_LEVEL_11_0;
        Check(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,&level,1,D3D11_SDK_VERSION,&d,nullptr,&c),"fixture device");
    }
};
static void Write(HANDLE p,const void* bytes,DWORD count){
    DWORD sent=0;assert(WriteFile(p,bytes,count,&sent,nullptr)&&sent==count);
}
static void Read(HANDLE p,void* bytes,DWORD count){
    DWORD got=0;assert(ReadFile(p,bytes,count,&got,nullptr)&&got==count);
}
static uint16_t YAt(Device& gpu,ID3D11Texture2D* tex,uint32_t x,uint32_t y){
    D3D11_TEXTURE2D_DESC desc{};tex->GetDesc(&desc);
    desc.Usage=D3D11_USAGE_STAGING;desc.BindFlags=0;desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    ComPtr<ID3D11Texture2D> staging;Check(gpu.d->CreateTexture2D(&desc,nullptr,&staging),"fixture readback surface");
    gpu.c->CopyResource(staging.Get(),tex);
    D3D11_MAPPED_SUBRESOURCE m{};Check(gpu.c->Map(staging.Get(),0,D3D11_MAP_READ,0,&m),"fixture readback map");
    auto v=reinterpret_cast<const uint16_t*>(static_cast<const uint8_t*>(m.pData)+size_t(y)*m.RowPitch)[x];
    gpu.c->Unmap(staging.Get(),0);return v;
}
static int Child(HANDLE input,HANDLE ack,bool coordinated){
    Device gpu;
    vrfusion_native::GpuL4AtlasP010 shader(gpu.d.Get());
    vrfusion_native::GpuHdrP010 hdr(gpu.d.Get(),Width,SceneHeight);
    auto output=hdr.CreateSurface();
    const char prepared='P';Write(ack,&prepared,1);
    Process expected{};Read(input,&expected,sizeof(expected));
    assert(Valid(expected));std::atomic<bool> running{true};
    local::Client offer;auto name=TestPipe(expected.pid);
    assert(offer.Open(expected,running,name.c_str()));
    Owner owner{};LUID adapter{},actual{};
    assert(offer.Receive(owner,adapter,running)&&offer.Alive()&&AdapterOf(gpu.d.Get(),actual)&&SameAdapter(adapter,actual));
    assert(Valid(owner)&&Same(owner.consumer,Identity(GetCurrentProcess())));
    ConsumerRing ring;
    auto wrong=owner;wrong.nonceLow^=1;assert(!ring.Init(gpu.d.Get(),wrong));
    wrong=owner;wrong.consumer.created++;assert(!ring.Init(gpu.d.Get(),wrong));
    wrong=owner;wrong.producer.created++;assert(!ring.Init(gpu.d.Get(),wrong));
    wrong=owner;wrong.cameraSelection+=8;assert(!ring.Init(gpu.d.Get(),wrong));
    assert(ring.Init(gpu.d.Get(),owner));
    ConsumerRing duplicate;assert(!duplicate.Init(gpu.d.Get(),owner));
    const auto start=GetTickCount64();unsigned count=0;
    while(GetTickCount64()-start<5000&&count<(coordinated?1u:2u)){
        const auto epoch=ring.Epoch();
        const auto result=ring.Read(epoch,[&](ID3D11Texture2D* tex,const Receipt& r,const Expected& expected){
            assert(r.sequence==count+1&&r.epoch==2+count);
            return shader.ConvertHeld(gpu.c.Get(),tex,r,expected,GetTickCount64(),output);
        });
        assert(result!=Result::Retired);
        if(result==Result::Frame){
            const auto scene=YAt(gpu,output.texture.Get(),20,20);
            const auto pip=YAt(gpu,output.texture.Get(),PipX+10,PipY+10);
            const auto pipRight=YAt(gpu,output.texture.Get(),EyeWidth+PipX+10,PipY+10);
            if(count==0){assert(scene>64*64&&pip>scene&&pipRight==pip);}
            else assert(scene==64*64&&pip==scene&&pipRight==scene);
            ++count;const char done=static_cast<char>('0'+count);Write(ack,&done,1);
        }else Sleep(2);
    }
    if(!coordinated){assert(count==2&&offer.Alive());return 0;}
    assert(count==1);
    bool retired=false;const auto stopStart=GetTickCount64();
    while(GetTickCount64()-stopStart<2000){
        const auto result=ring.Read(ring.Epoch(),[](ID3D11Texture2D*,const Receipt&,const Expected&){assert(false);return false;});
        if(result==Result::Retired||!offer.Alive()){retired=true;break;}
        assert(result==Result::NotReady);Sleep(2);
    }
    assert(retired);return 0;
}
static bool AwaitByte(HANDLE pipe,HANDLE child,char expected){
    const auto start=GetTickCount64();
    while(GetTickCount64()-start<6000){
        DWORD available=0;if(!PeekNamedPipe(pipe,nullptr,0,nullptr,&available,nullptr))return false;
        if(available){char value=0;Read(pipe,&value,1);return value==expected;}
        if(WaitForSingleObject(child,0)!=WAIT_TIMEOUT)return false;
        Sleep(5);
    }
    return false;
}
int wmain(int argc,wchar_t** argv){
    if(argc==3||argc==4)return Child(reinterpret_cast<HANDLE>(_wcstoui64(argv[1],nullptr,10)),
        reinterpret_cast<HANDLE>(_wcstoui64(argv[2],nullptr,10)),argc==4);
    const bool coordinated=argc==2&&std::wstring(argv[1])==L"--coordinator";
    assert(argc==1||coordinated);
    Device gpu;
    SECURITY_ATTRIBUTES sa{sizeof(sa),nullptr,TRUE};
    Handle ownerRead,ownerWrite,ackRead,ackWrite;
    assert(CreatePipe(&ownerRead.value,&ownerWrite.value,&sa,0)&&CreatePipe(&ackRead.value,&ackWrite.value,&sa,0));
    assert(SetHandleInformation(ownerWrite.value,HANDLE_FLAG_INHERIT,0)&&SetHandleInformation(ackRead.value,HANDLE_FLAG_INHERIT,0));
    wchar_t exe[MAX_PATH]{};assert(GetModuleFileNameW(nullptr,exe,MAX_PATH)>0);
    std::wstring command=L"\""+std::wstring(exe)+L"\" "+std::to_wstring(reinterpret_cast<uintptr_t>(ownerRead.value))+
        L" "+std::to_wstring(reinterpret_cast<uintptr_t>(ackWrite.value));
    if(coordinated)command+=L" coordinator";
    STARTUPINFOEXW si{};si.StartupInfo.cb=sizeof(si);PROCESS_INFORMATION pi{};
    SIZE_T size=0;InitializeProcThreadAttributeList(nullptr,1,0,&size);assert(size);
    std::vector<uint8_t> attributes(size);si.lpAttributeList=reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(attributes.data());
    assert(InitializeProcThreadAttributeList(si.lpAttributeList,1,0,&size));
    HANDLE inherit[]{ownerRead.value,ackWrite.value};
    assert(UpdateProcThreadAttribute(si.lpAttributeList,0,PROC_THREAD_ATTRIBUTE_HANDLE_LIST,inherit,sizeof(inherit),nullptr,nullptr));
    const auto created=CreateProcessW(exe,command.data(),nullptr,nullptr,TRUE,CREATE_NO_WINDOW|EXTENDED_STARTUPINFO_PRESENT,
        nullptr,nullptr,&si.StartupInfo,&pi);
    DeleteProcThreadAttributeList(si.lpAttributeList);assert(created);
    Handle child{pi.hProcess},thread{pi.hThread};
    CloseHandle(ownerRead.value);ownerRead.value=nullptr;CloseHandle(ackWrite.value);ackWrite.value=nullptr;
    assert(AwaitByte(ackRead.value,child.value,'P'));
    const Process expected=Identity(GetCurrentProcess());
    std::atomic<bool> running{true};local::Server offer;auto name=TestPipe(expected.pid);
    local::CaptureCoordinator coordinator;std::thread worker;
    local::CaptureCoordinator::Scope scope{12,2,true};
    const auto current=[&]{return scope;};
    if(coordinated)worker=std::thread([&]{coordinator.Worker(running,name.c_str());});
    Write(ownerWrite.value,&expected,sizeof(expected));
    ProducerRing ring;
    if(!coordinated){
        assert(offer.Accept(running,name.c_str())&&Same(offer.Client(),Identity(child.value)));
        Owner owner{expected,offer.Client(),0,0,1,12,Interpretation::ExplicitLegacySrgbFull709Assumption,0};
        assert(FillNonce(owner)&&Valid(owner)&&ring.Init(gpu.d.Get(),owner,2));
        ProducerRing duplicate;assert(!duplicate.Init(gpu.d.Get(),owner,2));
        LUID adapter{};assert(AdapterOf(gpu.d.Get(),adapter)&&offer.Offer(owner,adapter,running)&&offer.Alive());
    }
    std::vector<uint8_t> scene(size_t(Width)*SceneHeight*4,0),camera(CameraBytes,0);
    for(size_t i=0;i<scene.size();i+=4){scene[i]=255;scene[i+3]=255;}
    for(size_t i=0;i<camera.size();i+=4){camera[i+1]=255;camera[i+3]=255;}
    D3D11_TEXTURE2D_DESC desc{};desc.Width=Width;desc.Height=SceneHeight;desc.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.ArraySize=1;desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Usage=D3D11_USAGE_DEFAULT;desc.BindFlags=D3D11_BIND_SHADER_RESOURCE;
    D3D11_SUBRESOURCE_DATA data{};data.pSysMem=scene.data();data.SysMemPitch=Width*4;
    ComPtr<ID3D11Texture2D> source;ComPtr<IDXGIKeyedMutex> sourceKey;
    if(coordinated){
        desc.MiscFlags=D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
        Check(gpu.d->CreateTexture2D(&desc,nullptr,&source),"fixture keyed scene");
        Check(source.As(&sourceKey),"fixture source key");assert(sourceKey->AcquireSync(0,0)==S_OK);
        gpu.c->UpdateSubresource(source.Get(),0,nullptr,scene.data(),Width*4,0);gpu.c->Flush();
        assert(sourceKey->ReleaseSync(0)==S_OK);
    }else Check(gpu.d->CreateTexture2D(&desc,&data,&source),"fixture scene");
    const auto start=GetTickCount64();bool first=false;
    while(GetTickCount64()-start<5000&&!first){
        LARGE_INTEGER qpc{};QueryPerformanceCounter(&qpc);
        Result result=Result::NotReady;
        if(coordinated){
            if(coordinator.Tick(gpu.d.Get(),true,current)){
                assert(coordinator.Publish(gpu.c.Get(),source.Get(),true,sourceKey.Get(),nullptr,0,12,0,0,2,
                    static_cast<uint64_t>(qpc.QuadPart),0,current)==Result::NotReady);
                result=coordinator.Publish(gpu.c.Get(),source.Get(),true,sourceKey.Get(),camera.data(),camera.size(),12,1,GetTickCount64(),2,
                    static_cast<uint64_t>(qpc.QuadPart),0,current);
            }
        }else result=ring.PublishHeldSource(gpu.c.Get(),source.Get(),camera.data(),camera.size(),12,1,GetTickCount64(),2,
            static_cast<uint64_t>(qpc.QuadPart),0);
        assert(result!=Result::Retired);first=result==Result::Frame;if(!first)Sleep(2);
    }
    assert(first&&AwaitByte(ackRead.value,child.value,'1'));
    if(coordinated){
        assert(sourceKey&&sourceKey->AcquireSync(0,0)==S_OK&&sourceKey->ReleaseSync(0)==S_OK);
        coordinator.ScopeChange([&]{scope.selection+=8;});
        assert(!coordinator.Tick(gpu.d.Get(),true,current));
    }else{
        assert(ring.AdvanceEpoch(3));
        LARGE_INTEGER qpc{};QueryPerformanceCounter(&qpc);
        assert(ring.PublishHeldSource(gpu.c.Get(),nullptr,nullptr,0,12,0,0,3,static_cast<uint64_t>(qpc.QuadPart),0)==Result::Frame);
        assert(AwaitByte(ackRead.value,child.value,'2'));
    }
    assert(WaitForSingleObject(child.value,6000)==WAIT_OBJECT_0);
    DWORD code=1;assert(GetExitCodeProcess(child.value,&code)&&code==0);
    if(coordinated){
        running.store(false);worker.join();coordinator.CaptureExit();
        std::puts("L4_CAPTURE_COORDINATOR_SCOPE_RETIRE_PASS");
    }else{
        assert(!offer.Alive()&&!ring.Tick(12,3)&&ring.Retired());
        std::puts("L4_OWNED_NAMED_ATLAS_TWO_PROCESS_PASS");
    }
}
