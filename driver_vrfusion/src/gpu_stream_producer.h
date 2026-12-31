#pragma once
#include "gpu_stream_protocol.h"
#include "gpu_geometry_sidecar.h"
#include "eye_shift_regions.h"
#include "gpu_device_loss.h"
#include <d3d11.h>
#include <dxgi1_2.h>
#include <aclapi.h>
#include <bcrypt.h>
#include <wrl/client.h>
#include <mutex>
#include <array>
#include <vector>
#pragma comment(lib,"advapi32.lib")
#pragma comment(lib,"bcrypt.lib")

namespace vrfusion_gpu_stream {
class UserSecurity {
    SECURITY_DESCRIPTOR sd{};
    PACL acl=nullptr;
    std::vector<unsigned char> tokenData;
public:
    SECURITY_ATTRIBUTES sa{};
    ~UserSecurity(){if(acl)LocalFree(acl);}
    bool Init(){
        HANDLE token=nullptr; DWORD bytes=0;
        if(!OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&token))return false;
        GetTokenInformation(token,TokenUser,nullptr,0,&bytes);
        tokenData.resize(bytes);
        BOOL ok=bytes && GetTokenInformation(token,TokenUser,tokenData.data(),bytes,&bytes);
        CloseHandle(token);
        if(!ok)return false;
        auto tu=reinterpret_cast<TOKEN_USER*>(tokenData.data());
        EXPLICIT_ACCESSW ea{}; ea.grfAccessPermissions=GENERIC_ALL;
        ea.grfAccessMode=SET_ACCESS; ea.grfInheritance=NO_INHERITANCE;
        ea.Trustee.TrusteeForm=TRUSTEE_IS_SID; ea.Trustee.TrusteeType=TRUSTEE_IS_USER;
        ea.Trustee.ptstrName=reinterpret_cast<LPWSTR>(tu->User.Sid);
        if(SetEntriesInAclW(1,&ea,nullptr,&acl)!=ERROR_SUCCESS ||
           !InitializeSecurityDescriptor(&sd,SECURITY_DESCRIPTOR_REVISION) ||
           !SetSecurityDescriptorDacl(&sd,TRUE,acl,FALSE))return false;
        sa.nLength=sizeof(sa);sa.lpSecurityDescriptor=&sd;sa.bInheritHandle=FALSE;
        return true;
    }
};
class Producer {
    using Tex=Microsoft::WRL::ComPtr<ID3D11Texture2D>;
    using Mutex=Microsoft::WRL::ComPtr<IDXGIKeyedMutex>;
    HANDLE mapping=nullptr;
    State* state=nullptr;
    HANDLE geometryMapping=nullptr;
    geometry::Table* geometryState=nullptr;
    std::array<Tex,kSlots> textures;
    std::array<Mutex,kSlots> mutexes;
    std::array<Microsoft::WRL::ComPtr<ID3D11RenderTargetView>,kSlots> rtvs;
    std::array<HANDLE,kSlots> handles{};
    std::mutex mapLock;  // protects state lifetime, not GPU work
    ULONGLONG retryAfterMs=0;
    LONG activePid=0,claimPid=0; // capture thread only
    uint64_t claimSinceMs=0;
    LONG64 sequence=0;
    uint32_t next=0;

    void CloseLocked() {
        if(state){Store32(&state->status,kStopped);UnmapViewOfFile(state);state=nullptr;}
        if(geometryState){UnmapViewOfFile(geometryState);geometryState=nullptr;}
        if(geometryMapping){CloseHandle(geometryMapping);geometryMapping=nullptr;}
        for(uint32_t i=0;i<kSlots;i++){
            if(handles[i]){CloseHandle(handles[i]);handles[i]=nullptr;}
            rtvs[i].Reset();mutexes[i].Reset();textures[i].Reset();
        }
        if(mapping){CloseHandle(mapping);mapping=nullptr;}
        activePid=claimPid=0;claimSinceMs=0;sequence=0;next=0;
        retryAfterMs=GetTickCount64()+1000;
    }
public:
    ~Producer(){Close();}
    static bool Exact(ID3D11Texture2D* source) {
        if(!source)return false;D3D11_TEXTURE2D_DESC d{};source->GetDesc(&d);
        return d.Width==kWidth && d.Height==kHeight && d.Format==static_cast<DXGI_FORMAT>(kFormat) && d.ArraySize==1 && d.MipLevels==1 &&
            d.SampleDesc.Count==1 && d.SampleDesc.Quality==0;
    }
    bool Init(ID3D11Device* device,uint64_t epoch,
              vrfusion::CaptureDeviceLossObservation<HRESULT>* loss=nullptr) {
        if(loss)loss->Reset();
        // Preserve the existing HRESULT short-circuit and cleanup ordering.
        // Only a positively reported device-loss result crosses to the caller.
        const auto failed=[loss](HRESULT result){if(loss)loss->Observe(result);return FAILED(result);};
        std::lock_guard<std::mutex> lk(mapLock);
        if(state)return Load32(&state->status)!=kStopped;
        const auto now=GetTickCount64();
        if(now<retryAfterMs)return false;
        retryAfterMs=now+1000;
        UserSecurity sec;if(!sec.Init())return false;
        uint64_t generation=0;
        if(BCryptGenRandom(nullptr,reinterpret_cast<PUCHAR>(&generation),sizeof(generation),BCRYPT_USE_SYSTEM_PREFERRED_RNG)<0||!generation)return false;
        Microsoft::WRL::ComPtr<IDXGIDevice> dxgi; Microsoft::WRL::ComPtr<IDXGIAdapter> adapter;
        DXGI_ADAPTER_DESC ad{};
        if(failed(device->QueryInterface(IID_PPV_ARGS(&dxgi)))||failed(dxgi->GetAdapter(&adapter))||failed(adapter->GetDesc(&ad)))return false;
        mapping=CreateFileMappingW(INVALID_HANDLE_VALUE,&sec.sa,PAGE_READWRITE,0,sizeof(State),kMapName);
        if(!mapping)return false;
        if(GetLastError()==ERROR_ALREADY_EXISTS){CloseHandle(mapping);mapping=nullptr;return false;}
        state=(State*)MapViewOfFile(mapping,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(State));
        if(!state){CloseLocked();return false;}
        ZeroMemory(state,sizeof(State));
        state->magic=kMagic;state->version=kVersion;state->bytes=sizeof(State);state->slotCount=kSlots;
        state->width=kWidth;state->height=kHeight;state->format=kFormat;state->producerPid=GetCurrentProcessId();
        state->adapterLuid=ad.AdapterLuid;state->generation=generation;Store64(&state->epoch,epoch);
        for(uint32_t i=0;i<kSlots;i++){
            D3D11_TEXTURE2D_DESC d{};
            d.Width=kWidth;d.Height=kHeight;d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;d.MipLevels=1;d.ArraySize=1;d.SampleDesc.Count=1;
            d.Usage=D3D11_USAGE_DEFAULT;d.BindFlags=D3D11_BIND_SHADER_RESOURCE|D3D11_BIND_RENDER_TARGET;
            d.MiscFlags=D3D11_RESOURCE_MISC_SHARED_NTHANDLE|D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
            Microsoft::WRL::ComPtr<IDXGIResource1> resource;
            wchar_t name[128];TextureName(name,state->producerPid,generation,i);
            if(failed(device->CreateTexture2D(&d,nullptr,&textures[i]))||
                failed(textures[i].As(&mutexes[i]))||failed(textures[i].As(&resource))||
                failed(device->CreateRenderTargetView(textures[i].Get(),nullptr,&rtvs[i]))||
                failed(resource->CreateSharedHandle(&sec.sa,DXGI_SHARED_RESOURCE_READ|DXGI_SHARED_RESOURCE_WRITE,name,&handles[i]))){
                CloseLocked();return false;
            }
        }
        // The optional quality sidecar never changes the VGS2 ABI or blocks
        // existing streams. Publish its immutable header before READY.
        wchar_t geometryName[128];geometry::Name(geometryName,state->producerPid,generation);
        geometryMapping=CreateFileMappingW(INVALID_HANDLE_VALUE,&sec.sa,PAGE_READWRITE,0,sizeof(geometry::Table),geometryName);
        if(geometryMapping){
            if(GetLastError()!=ERROR_ALREADY_EXISTS){
                geometryState=static_cast<geometry::Table*>(MapViewOfFile(geometryMapping,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(geometry::Table)));
                if(geometryState)geometry::Initialize(*geometryState,state->producerPid,generation);
            }
            if(!geometryState){CloseHandle(geometryMapping);geometryMapping=nullptr;}
        }
        Store64(&state->producerHeartbeatMs,GetTickCount64());
        Store32(&state->status,kReady);return true;
    }
    void Stop() {
        std::lock_guard<std::mutex> lk(mapLock);
        if(state)Store32(&state->status,kStopped);
    }
    void UpdateEpoch(uint64_t epoch) {
        std::lock_guard<std::mutex> lk(mapLock);
        if(state&&Load32(&state->status)!=kStopped&&epoch>uint64_t(Load64(&state->epoch)))Store64(&state->epoch,epoch);
    }
    void Close() {
        std::lock_guard<std::mutex> lk(mapLock);
        CloseLocked();
    }
    LONG Status() {return state?Load32(&state->status):kInitializing;} // capture thread
    bool HasMapping() {return mapping!=nullptr;} // capture thread
    bool Tick(bool supported,uint64_t epoch,bool rawReaders) {
        if(!state)return false;
        LONG status=Load32(&state->status);
        if(status==kStopped||status==kInitializing)return false;
        if(!supported||rawReaders){Stop();return false;}
        // The heartbeat belongs to the live producer, independently of the
        // capture epoch. A concurrent standby transition must not suppress it.
        const uint64_t now=GetTickCount64();
        Store64(&state->producerHeartbeatMs,now);
        // Never overwrite/activate from a stale capture epoch.
        if(uint64_t(Load64(&state->epoch))!=epoch)return false;
        const LONG pid=Load32(&state->consumerPid);
        const uint64_t hb=Load64(&state->consumerHeartbeatMs);
        const bool reader=pid!=0 && hb!=0 && now>=hb && now-hb<=kHeartbeatTimeoutMs;
        if(status==kActive){
            if(!reader||pid!=activePid||rawReaders){Stop();return false;}
            return true;
        }
        if(pid!=claimPid){claimPid=pid;claimSinceMs=now;}
        if(pid!=0&&!reader && ((hb!=0 && now>=hb && now-hb>kHeartbeatTimeoutMs) ||
            (now>=claimSinceMs && now-claimSinceMs>kHeartbeatTimeoutMs))){Stop();return false;}
        if(reader&&!rawReaders){
            if(InterlockedCompareExchange(&state->status,kActive,kReady)!=kReady)return false;
            activePid=pid;return true;
        }
        return false;
    }
    // Never block on output ring or SteamVR source texture key. Source lacking
    // keyed mutex follows existing producer's non-keyed path.
    bool Copy(ID3D11DeviceContext* ctx,ID3D11Texture2D* source,uint64_t epoch,int viewportShift=0,
              bool sourceKeyChecked=false,IDXGIKeyedMutex* cachedSourceKey=nullptr,
              vrfusion::CaptureDeviceLossObservation<HRESULT>* loss=nullptr) {
        if(loss)loss->Reset();
        // Observe exact API evidence. Once a key operation becomes uncertain,
        // stop the generation without another potentially unsafe key return.
        const auto observed=[loss](HRESULT result){if(loss)loss->Observe(result);return result;};
        const auto acquire=[](HRESULT result){return vrfusion::ClassifyProducerKeyAcquire(static_cast<uint32_t>(result));};
        const auto released=[](HRESULT result){return vrfusion::ProducerKeyReleased(static_cast<uint32_t>(result));};
        using KeyAcquire=vrfusion::ProducerKeyAcquire;
        const bool black=(epoch&1)!=0;
        if(!state||Load32(&state->status)!=kActive||uint64_t(Load64(&state->epoch))!=epoch||
            (black?source!=nullptr:!Exact(source)))return false;
        for(uint32_t n=0;n<kSlots;n++){
            uint32_t i=(next+n)%kSlots;
            HRESULT hr=observed(mutexes[i]->AcquireSync(0,0));
            if(acquire(hr)==KeyAcquire::Retry)continue;
            if(acquire(hr)!=KeyAcquire::Acquired){Stop();return false;} // abandoned is fatal
            Microsoft::WRL::ComPtr<IDXGIKeyedMutex> queriedSourceKey;
            IDXGIKeyedMutex* sourceKey=nullptr;
            if(source){
                if(sourceKeyChecked){
                    sourceKey=cachedSourceKey;
                }else{
                    HRESULT qhr=observed(source->QueryInterface(IID_PPV_ARGS(&queriedSourceKey)));
                    if(qhr==S_OK&&queriedSourceKey)sourceKey=queriedSourceKey.Get();
                    else if(qhr!=E_NOINTERFACE){Stop();return false;}
                }
            }
            if(sourceKey){
                hr=observed(sourceKey->AcquireSync(0,0));
                if(acquire(hr)!=KeyAcquire::Acquired){
                    // Nothing was submitted on a genuine timeout. Every other
                    // result, including WAIT_ABANDONED, retires the ring.
                    if(acquire(hr)!=KeyAcquire::Retry)Stop();
                    else if(!released(observed(mutexes[i]->ReleaseSync(0))))Stop();
                    InterlockedIncrement64(&state->ringDrops);return false;
                }
            }
            // Exact RGBA stereo shift is two clipped GPU copies onto black.
            // No staging texture or CPU readback is needed for either eye.
            viewportShift=vrfusion::ClampViewportShift(viewportShift);
            if(black || viewportShift!=0) {
                const float blackColor[4]={0,0,0,0};
                ctx->ClearRenderTargetView(rtvs[i].Get(),blackColor);
                if(!black) {
                    static_assert(kWidth%2==0);
                    for(int eye=0;eye<2;++eye) {
                        const auto region=vrfusion::ExactEyeShift(eye,kWidth/2,viewportShift);
                        if(region.width<=0)continue;
                        const D3D11_BOX box{static_cast<UINT>(region.sourceX),0,0,
                            static_cast<UINT>(region.sourceX+region.width),kHeight,1};
                        ctx->CopySubresourceRegion(textures[i].Get(),0,
                            static_cast<UINT>(region.destinationX),0,0,source,0,&box);
                    }
                }
            } else ctx->CopyResource(textures[i].Get(),source);
            // Flush submissions before handing ownership to the other device.
            ctx->Flush();
            if(sourceKey&&!released(observed(sourceKey->ReleaseSync(0)))){Stop();return false;}
            if(Load32(&state->status)!=kActive || uint64_t(Load64(&state->epoch))!=epoch){
                if(!released(observed(mutexes[i]->ReleaseSync(0))))Stop();
                return false;
            }
            LARGE_INTEGER qpc{};QueryPerformanceCounter(&qpc);
            // The applied shift is exactly the clamped value used above.
            // Write sidecar under the same texture key before base seq.
            const auto frameSequence=++sequence;
            if(geometryState)geometryState->slots[i]=geometry::MakeFrame(frameSequence,static_cast<LONG64>(epoch),qpc.QuadPart,viewportShift);
            auto& slot=state->slots[i];Store64(&slot.frameQpc,qpc.QuadPart);Store64(&slot.epoch,epoch);Store64(&slot.seq,frameSequence);
            if(!released(observed(mutexes[i]->ReleaseSync(1)))){Stop();return false;}
            InterlockedIncrement64(&state->published);next=(i+1)%kSlots;return true;
        }
        InterlockedIncrement64(&state->ringDrops);return false;
    }
};
}
