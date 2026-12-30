#ifdef _WIN32
#include <d3d11_1.h>
#include "../driver_vrfusion/src/gpu_stream_producer.h"
#include "../driver_vrfusion/src/gpu_stream_gate.h"
#include "../driver_vrfusion/src/stereo_layout.h"
#include <cassert>
#include <cstdio>
#include <array>
#include <chrono>
#include <thread>
#include <cstring>
#pragma comment(lib,"d3d11.lib")
using namespace vrfusion_gpu_stream;
using Microsoft::WRL::ComPtr;
using Clock=std::chrono::steady_clock;
struct Device{
    ComPtr<ID3D11Device>d;ComPtr<ID3D11DeviceContext>c;
    Device(){const D3D_FEATURE_LEVEL level=D3D_FEATURE_LEVEL_11_0;assert(SUCCEEDED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,&level,1,D3D11_SDK_VERSION,&d,nullptr,&c)));}
};
static D3D11_TEXTURE2D_DESC desc(){
    D3D11_TEXTURE2D_DESC d{};d.Width=kWidth;d.Height=kHeight;d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;d.MipLevels=1;d.ArraySize=1;d.SampleDesc.Count=1;d.Usage=D3D11_USAGE_DEFAULT;d.BindFlags=D3D11_BIND_RENDER_TARGET;return d;
}
struct Source{
    ComPtr<ID3D11Texture2D> t;ComPtr<ID3D11RenderTargetView> rtv;
    explicit Source(Device& dev){auto v=desc();assert(SUCCEEDED(dev.d->CreateTexture2D(&v,nullptr,&t)));assert(SUCCEEDED(dev.d->CreateRenderTargetView(t.Get(),nullptr,&rtv)));}
    void Color(Device& dev,float r,float g,float b){const float c[4]={r,g,b,1};dev.c->ClearRenderTargetView(rtv.Get(),c);}
};
struct Reader{
    HANDLE mapping=nullptr; State* s=nullptr;
    Device gpu;
    std::array<ComPtr<ID3D11Texture2D>,kSlots> textures;
    std::array<ComPtr<IDXGIKeyedMutex>,kSlots> mutexes;
    ComPtr<ID3D11Texture2D> staging;
    Reader(){
        mapping=OpenFileMappingW(FILE_MAP_READ|FILE_MAP_WRITE,FALSE,kMapName);assert(mapping);
        s=(State*)MapViewOfFile(mapping,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(State));assert(s);
        assert(s->magic==kMagic && s->version==kVersion && s->bytes==sizeof(State));
        ComPtr<ID3D11Device1> d1;assert(SUCCEEDED(gpu.d.As(&d1)));
        for(unsigned i=0;i<kSlots;i++){wchar_t name[128];TextureName(name,s->producerPid,s->generation,i);
            assert(SUCCEEDED(d1->OpenSharedResourceByName(name,DXGI_SHARED_RESOURCE_READ,IID_PPV_ARGS(&textures[i]))));
            assert(SUCCEEDED(textures[i].As(&mutexes[i])));
        }
        auto d=desc();d.Usage=D3D11_USAGE_STAGING;d.BindFlags=0;d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        assert(SUCCEEDED(gpu.d->CreateTexture2D(&d,nullptr,&staging)));
        assert(InterlockedCompareExchange(&s->consumerPid,GetCurrentProcessId(),0)==0);
        Beat();
    }
    void Beat(){Store64(&s->consumerHeartbeatMs,GetTickCount64());}
    void Release(){
        if(!s)return;
        // Match production's single-use claim: retire heartbeat while the
        // PID stays owned until the producer recreates the mapping.
        assert(Load32(&s->consumerPid)==static_cast<LONG>(GetCurrentProcessId()));
        Store64(&s->consumerHeartbeatMs,0);
        assert(Load32(&s->consumerPid)==static_cast<LONG>(GetCurrentProcessId()));
        for(unsigned i=0;i<kSlots;i++){mutexes[i].Reset();textures[i].Reset();}
        UnmapViewOfFile(s);s=nullptr;CloseHandle(mapping);mapping=nullptr;
    }
    ~Reader(){Release();}
    unsigned Drain(uint64_t expectedEpoch,int r,int g,int b,bool validate=true){
        unsigned n=0;
        for(unsigned i=0;i<kSlots;i++){
            const HRESULT result=mutexes[i]->AcquireSync(1,0);
            if(result==WAIT_TIMEOUT)continue;
            assert(result==S_OK);
            auto epoch=Load64(&s->slots[i].epoch);assert(Load64(&s->slots[i].seq)>0);
            if(uint64_t(epoch)==expectedEpoch && validate){
                gpu.c->CopyResource(staging.Get(),textures[i].Get());
                D3D11_MAPPED_SUBRESOURCE m{};assert(SUCCEEDED(gpu.c->Map(staging.Get(),0,D3D11_MAP_READ,0,&m)));
                auto pix=(const unsigned char*)m.pData;
                assert(pix[0]==r&&pix[1]==g&&pix[2]==b);
                gpu.c->Unmap(staging.Get(),0);++n;
            }
            assert(mutexes[i]->ReleaseSync(0)==S_OK);
        }
        return n;
    }
    unsigned DrainExact(uint64_t expectedEpoch,const std::vector<std::uint8_t>& expected){
        assert(expected.size()==vrfusion::kStereoFrameBytes);
        unsigned n=0;
        for(unsigned i=0;i<kSlots;i++) {
            const HRESULT result=mutexes[i]->AcquireSync(1,0);
            if(result==WAIT_TIMEOUT)continue;
            assert(result==S_OK);
            assert(Load64(&s->slots[i].seq)>0);
            if(uint64_t(Load64(&s->slots[i].epoch))==expectedEpoch) {
                gpu.c->CopyResource(staging.Get(),textures[i].Get());
                D3D11_MAPPED_SUBRESOURCE m{};
                assert(SUCCEEDED(gpu.c->Map(staging.Get(),0,D3D11_MAP_READ,0,&m)));
                assert(m.RowPitch>=vrfusion::kStereoPitch);
                for(unsigned y=0;y<kHeight;++y) {
                    const auto* actual=static_cast<const std::uint8_t*>(m.pData)+std::size_t(y)*m.RowPitch;
                    assert(std::memcmp(actual,expected.data()+std::size_t(y)*vrfusion::kStereoPitch,vrfusion::kStereoPitch)==0);
                }
                gpu.c->Unmap(staging.Get(),0);++n;
            }
            assert(mutexes[i]->ReleaseSync(0)==S_OK);
        }
        return n;
    }
};
static void NoExistingProducer(){
    HANDLE old=OpenFileMappingW(FILE_MAP_READ,FALSE,kMapName);
    if(old){CloseHandle(old);std::fputs("Refusing to disturb an existing producer\n",stderr);std::exit(2);}
}
static void SelfTest(){
    NoExistingProducer();Device dev;Source src(dev);Producer producer;
    assert(Producer::Exact(src.t.Get()));assert(producer.Init(dev.d.Get(),2));assert(producer.Status()==kReady);
    {
        Reader reader;const auto firstGen=reader.s->generation;
        assert(producer.Tick(true,2,false));assert(producer.Status()==kActive);
        src.Color(dev,0,1,0);assert(producer.Copy(dev.c.Get(),src.t.Get(),2));assert(reader.Drain(2,0,255,0)==1);
        // Every RGBA byte must match the independent CPU compose operation,
        // including both clipped edges, exact eye isolation and black alpha.
        std::vector<std::uint8_t> gradient(vrfusion::kStereoFrameBytes), expected(gradient.size());
        for(unsigned y=0;y<kHeight;++y)for(unsigned x=0;x<kWidth;++x) {
            auto* p=gradient.data()+std::size_t(y)*vrfusion::kStereoPitch+x*4;
            p[0]=static_cast<std::uint8_t>(x);p[1]=static_cast<std::uint8_t>(y);
            p[2]=x<kWidth/2?31:227;p[3]=255;
        }
        dev.c->UpdateSubresource(src.t.Get(),0,nullptr,gradient.data(),vrfusion::kStereoPitch,0);
        for(int shift:{-999,-120,-1,0,1,120,999,0}) {
            reader.Beat();assert(producer.Tick(true,2,false));
            vrfusion::CopyStereoRgba(expected.data(),gradient.data(),kWidth,kHeight,vrfusion::kStereoPitch,shift);
            assert(producer.Copy(dev.c.Get(),src.t.Get(),2,shift));assert(reader.DrainExact(2,expected)==1);
            assert(producer.Status()==kActive);
        }
        src.Color(dev,0,1,0);
        // Keep one old scene queued while standby epoch advances, then publish clear.
        assert(producer.Copy(dev.c.Get(),src.t.Get(),2));producer.UpdateEpoch(3);
        assert(Load64(&reader.s->epoch)==3);assert(!producer.Copy(dev.c.Get(),src.t.Get(),2));
        // Deterministic stale capture race: heartbeat advances even though
        // Tick refuses the old generation, without status or epoch mutation.
        const auto heartbeatBefore=Load64(&reader.s->producerHeartbeatMs);
        std::this_thread::sleep_for(std::chrono::milliseconds(32));
        reader.Beat();assert(!producer.Tick(true,2,false));
        assert(Load64(&reader.s->producerHeartbeatMs)>heartbeatBefore);
        assert(Load64(&reader.s->epoch)==3&&producer.Status()==kActive);
        reader.Beat();assert(producer.Tick(true,3,false));
        assert(producer.Copy(dev.c.Get(),nullptr,3));assert(reader.Drain(3,0,0,0)==1);
        producer.UpdateEpoch(4);producer.UpdateEpoch(3);assert(Load64(&reader.s->epoch)==4);
        src.Color(dev,0,0,1);assert(!producer.Copy(dev.c.Get(),nullptr,4));assert(producer.Copy(dev.c.Get(),src.t.Get(),4));
        assert(reader.Drain(4,0,0,255)==1);
        for(unsigned i=0;i<kSlots;i++)assert(producer.Copy(dev.c.Get(),src.t.Get(),4));
        auto start=Clock::now();assert(!producer.Copy(dev.c.Get(),src.t.Get(),4));
        assert(Clock::now()-start<std::chrono::milliseconds(100));assert(Load64(&reader.s->ringDrops)>0);
        assert(reader.Drain(4,0,0,255)==kSlots);
        producer.Stop();assert(Load32(&reader.s->status)==kStopped);producer.Close();
        std::this_thread::sleep_for(std::chrono::milliseconds(1050));
        assert(!producer.Init(dev.d.Get(),4)); // Old mapping holder excludes new generation.
        reader.Release();
        std::this_thread::sleep_for(std::chrono::milliseconds(1050));
        assert(producer.Init(dev.d.Get(),4));Reader again;assert(again.s->generation!=firstGen);
        assert(producer.Tick(true,4,false));
        again.Release();assert(!producer.Tick(true,4,false));assert(producer.Status()==kStopped);
    }
    producer.Close();
    // Simulate sequential launch while phone is already asleep and SteamVR
    // no longer calls Present: independent black is the only allowed input.
    std::this_thread::sleep_for(std::chrono::milliseconds(1050));
    assert(producer.Init(dev.d.Get(),5));
    uint64_t sleepingGeneration=0;
    {
        Reader sleeping; sleepingGeneration=sleeping.s->generation;
        assert(producer.Tick(true,5,false)); assert(producer.Copy(dev.c.Get(),nullptr,5));
        assert(sleeping.Drain(5,0,0,0)==1);
    }
    assert(!producer.Tick(true,5,false));producer.Close();
    std::this_thread::sleep_for(std::chrono::milliseconds(1050));
    assert(producer.Init(dev.d.Get(),5));
    {
        Reader nextSleeping;assert(nextSleeping.s->generation!=sleepingGeneration);
        assert(producer.Tick(true,5,false));assert(!producer.Copy(dev.c.Get(),src.t.Get(),4));
        assert(producer.Copy(dev.c.Get(),nullptr,5));assert(nextSleeping.Drain(5,0,0,0)==1);
        producer.UpdateEpoch(6);assert(producer.Copy(dev.c.Get(),src.t.Get(),6));
        assert(nextSleeping.Drain(6,0,0,255)==1);
    }
    producer.Close();std::puts("native GPU D3D11: exact shared RGBA, clipped per-eye optical shifts (full RGBA comparison), black and wake epochs, stale exclusion, nonblocking ring full, awake and standby reconnect pass");
}
struct FixtureTimer {
    HANDLE timer=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_MODIFY_STATE|SYNCHRONIZE);
    ~FixtureTimer(){if(timer)CloseHandle(timer);}
    void Until(Clock::time_point deadline){
        auto delta=deadline-Clock::now();
        if(delta<=Clock::duration::zero())return;
        LARGE_INTEGER due{};due.QuadPart=-static_cast<LONGLONG>(std::chrono::duration_cast<std::chrono::nanoseconds>(delta).count()/100+1);
        if(timer&&SetWaitableTimer(timer,&due,0,nullptr,nullptr,FALSE)&&WaitForSingleObject(timer,1000)==WAIT_OBJECT_0)return;
        std::this_thread::sleep_until(deadline);
    }
};
// Keep the existing short fixture exactly 2+2+2 seconds; the explicit long
// moving fixture extends only scene epochs, never the standby cadence.
static constexpr int FixtureEpochSeconds(uint64_t epoch,bool longScene){
    return longScene&&!(epoch&1)?10:2;
}
static_assert(FixtureEpochSeconds(2,false)==2&&FixtureEpochSeconds(3,false)==2&&FixtureEpochSeconds(4,false)==2);
static_assert(FixtureEpochSeconds(2,true)==10&&FixtureEpochSeconds(3,true)==2&&FixtureEpochSeconds(4,true)==10);
static void Serve(bool moving=false,bool longScene=false,bool stereo=false){
    NoExistingProducer();Device dev;Source src(dev);Producer producer;
    assert(producer.Init(dev.d.Get(),2));std::puts("READY");std::fflush(stdout);
    const auto limit=Clock::now()+std::chrono::seconds(10);
    while(Clock::now()<limit&&!producer.Tick(true,2,false))std::this_thread::sleep_for(std::chrono::milliseconds(10));
    assert(producer.Status()==kActive);std::puts("ACTIVE");std::fflush(stdout);
    ComPtr<ID3D11DeviceContext1> c1;assert(SUCCEEDED(dev.c.As(&c1)));
    unsigned frame=0;FixtureTimer timer;
    for(uint64_t epoch:{2,3,4}){
        producer.UpdateEpoch(epoch);auto next=Clock::now(),end=next+std::chrono::seconds(FixtureEpochSeconds(epoch,longScene));
        if(epoch==2)src.Color(dev,0,1,0);else if(epoch==4)src.Color(dev,0,0,1);
        if(stereo&&!(epoch&1)){
            const float green[]={0,1,0,1},blue[]={0,0,1,1};
            const D3D11_RECT left{0,0,1080,1080},right{1080,0,2160,1080};
            c1->ClearView(src.rtv.Get(),epoch==2?green:blue,&left,1);
            c1->ClearView(src.rtv.Get(),epoch==2?blue:green,&right,1);
        }
        while(Clock::now()<end){
            if(!producer.Tick(true,epoch,false)){std::fputs("reader lost\n",stderr);return;}
            if(moving&&!(epoch&1)){
                // Moving, 12-pixel-aligned split keeps expected sample counts
                // independent of the deterministic analysis phase.
                const float green[]={0,1,0,1},blue[]={0,0,1,1};
                const unsigned boundary=12*(1+(frame%179));
                const D3D11_RECT left{0,0,static_cast<LONG>(boundary),1080},right{static_cast<LONG>(boundary),0,2160,1080};
                c1->ClearView(src.rtv.Get(),green,&left,1);c1->ClearView(src.rtv.Get(),blue,&right,1);
            }
            if(producer.Copy(dev.c.Get(),(epoch&1)?nullptr:src.t.Get(),epoch)&&!(epoch&1))++frame;
            next+=(epoch&1)?std::chrono::microseconds(100000):std::chrono::microseconds(8333);
            timer.Until(next);
        }
        std::printf("epoch=%llu complete\n",(unsigned long long)epoch);std::fflush(stdout);
    }
    producer.Stop();producer.Close();
}
int main(int argc,char** argv){if(argc==2&&std::strcmp(argv[1],"--serve")==0)Serve();else if(argc==2&&std::strcmp(argv[1],"--serve-moving")==0)Serve(true);else if(argc==2&&std::strcmp(argv[1],"--serve-moving-long")==0)Serve(true,true);else if(argc==2&&std::strcmp(argv[1],"--serve-stereo")==0)Serve(false,false,true);else SelfTest();}
#endif
