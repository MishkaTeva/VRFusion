#define NOMINMAX
#undef NDEBUG
#include "../../driver_vrfusion/src/l4_capture_coordinator.h"
#include <cassert>
#include <cstdio>
#include <thread>
#include <vector>
#pragma comment(lib,"d3d11.lib")
using namespace vrfusion::l4;
using namespace vrfusion::l4::session;
namespace local=vrfusion::l4::session::local;
int wmain(int argc,wchar_t**argv){
    const bool retire=argc==2&&std::wstring(argv[1])==L"--retire";
    if(argc!=1&&!retire)return 2;
    ComPtr<ID3D11Device> d;ComPtr<ID3D11DeviceContext> ctx;
    auto level=D3D_FEATURE_LEVEL_11_0;
    Check(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,&level,1,D3D11_SDK_VERSION,&d,nullptr,&ctx),"synthetic device");
    std::vector<uint8_t> scene(size_t(Width)*SceneHeight*4,0),cam(CameraBytes,0);
    for(size_t i=0;i<scene.size();i+=4){scene[i]=255;scene[i+3]=255;}
    for(size_t i=0;i<cam.size();i+=4){cam[i+1]=255;cam[i+3]=255;}
    D3D11_TEXTURE2D_DESC desc{};desc.Width=Width;desc.Height=SceneHeight;desc.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.ArraySize=1;desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Usage=D3D11_USAGE_DEFAULT;desc.BindFlags=D3D11_BIND_SHADER_RESOURCE;
    desc.MiscFlags=D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
    ComPtr<ID3D11Texture2D> source;ComPtr<IDXGIKeyedMutex> sourceKey;
    Check(d->CreateTexture2D(&desc,nullptr,&source),"synthetic keyed scene");Check(source.As(&sourceKey),"source key");
    assert(sourceKey->AcquireSync(0,0)==S_OK);ctx->UpdateSubresource(source.Get(),0,nullptr,scene.data(),Width*4,0);ctx->Flush();
    assert(sourceKey->ReleaseSync(0)==S_OK);
    local::CaptureCoordinator capture;std::atomic<bool> running{true};
    local::CaptureCoordinator::Scope scope{12,2,true};const auto current=[&]{return scope;};
    std::thread worker([&]{capture.Worker(running);});
    const auto self=Identity(GetCurrentProcess());
    std::printf("READY %u:%llu\n",self.pid,static_cast<unsigned long long>(self.created));std::fflush(stdout);
    const auto start=GetTickCount64();uint64_t first=0,frames=0;
    auto next=std::chrono::steady_clock::now();
    while(GetTickCount64()-start<12000){
        const auto now=GetTickCount64();
        if(first&&now-first>=(retire?1800u:6500u)){
            capture.ScopeChange([&]{scope.selection+=8;scope.eligible=false;});
            std::puts("SCOPE_RETIRED");std::fflush(stdout);Sleep(300);break;
        }
        if(capture.Tick(d.Get(),true,current)){
            LARGE_INTEGER qpc{};QueryPerformanceCounter(&qpc);
            const auto outcome=capture.Publish(ctx.Get(),source.Get(),true,sourceKey.Get(),cam.data(),cam.size(),
                scope.selection,frames+1,now,scope.epoch,static_cast<uint64_t>(qpc.QuadPart),0,current);
            if(outcome==Result::Frame){++frames;if(!first){first=now;std::puts("FIRST_FRAME");std::fflush(stdout);}}
        } // Capture try-lock contention is not evidence that the route retired.
        next+=std::chrono::microseconds(8333);std::this_thread::sleep_until(next);
        if(next<std::chrono::steady_clock::now()-std::chrono::milliseconds(20))next=std::chrono::steady_clock::now();
    }
    running.store(false);worker.join();capture.CaptureExit();
    std::printf("PRODUCER_FRAMES %llu\n",static_cast<unsigned long long>(frames));
    return frames?0:1;
}
