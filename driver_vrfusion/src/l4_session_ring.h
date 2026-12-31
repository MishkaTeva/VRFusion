#pragma once
#include "l4_session_mapping.h"
#include "l4_atlas_d3d11.h"
#include "gpu_device_loss.h"
#include <array>
#include <d3d11_1.h>

namespace vrfusion::l4::session {
inline bool AdapterOf(ID3D11Device* d,LUID& luid){
    ComPtr<IDXGIDevice> dxgi;ComPtr<IDXGIAdapter> adapter;DXGI_ADAPTER_DESC desc{};
    if(!d||FAILED(d->QueryInterface(IID_PPV_ARGS(&dxgi)))||FAILED(dxgi->GetAdapter(&adapter))||FAILED(adapter->GetDesc(&desc)))return false;
    luid=desc.AdapterLuid;return true;
}
inline bool SameAdapter(LUID a,LUID b){return a.LowPart==b.LowPart&&a.HighPart==b.HighPart;}
enum class Result { NotReady, Frame, Retired };
class ProducerRing {
    Mapping map_;
    Owner owner_{};
    std::array<Atlas,Slots> atlas_{};
    std::array<HANDLE,Slots> handles_{};
    ComPtr<ID3D11Device> device_;
    uint64_t sequence_=0;
    uint32_t next_=0;
public:
    ProducerRing()=default;
    ProducerRing(const ProducerRing&)=delete;ProducerRing& operator=(const ProducerRing&)=delete;
    ~ProducerRing(){Close();}
    void Close(){
        map_.Close();
        for(uint32_t i=0;i<Slots;++i){
            if(handles_[i]){CloseHandle(handles_[i]);handles_[i]=nullptr;}
            atlas_[i]=Atlas{};
        }
        device_.Reset();owner_={};sequence_=0;next_=0;
    }
    bool Init(ID3D11Device* device,const Owner& owner,uint64_t epoch){
        if(device_||!Valid(owner))return false;
        LUID adapter{};if(!AdapterOf(device,adapter)||!map_.Create(owner,adapter,epoch))return false;
        device_=device;owner_=owner;
        vrfusion_gpu_stream::UserSecurity security;
        if(!security.Init()){Close();return false;}
        try{
            for(uint32_t i=0;i<Slots;++i){
                atlas_[i]=CreateAtlas(device);ComPtr<IDXGIResource1> resource;
                Check(atlas_[i].Texture()->QueryInterface(IID_PPV_ARGS(&resource)),"L4 resource interface");
                wchar_t name[128];TextureName(name,owner,i);
                Check(resource->CreateSharedHandle(&security.sa,DXGI_SHARED_RESOURCE_READ|DXGI_SHARED_RESOURCE_WRITE,name,&handles_[i]),"L4 owned handle");
            }
        }catch(...){Close();return false;}
        if(!map_.Ready()){Close();return false;}return true;
    }
    bool Tick(uint64_t currentSelection,uint64_t epoch){return map_.TickProducer(currentSelection,epoch);}
    bool AdvanceEpoch(uint64_t epoch){return map_.AdvanceEpoch(epoch);}
    void Retire(){map_.Retire();}
    bool Retired()const{return map_.Retired();}
    // The existing capture thread must hold its source texture key where
    // required and pass only its immutable, already-selected camera snapshot.
    // The atlas key is acquired and released exclusively here.
    template<class FinishSource> Result PublishHeldSourceChecked(ID3D11DeviceContext* ctx,ID3D11Texture2D* source,
        const uint8_t* camera,size_t cameraBytes,uint64_t selection,uint64_t cameraSequence,
        uint64_t cameraAtMs,uint64_t epoch,uint64_t qpc,int shift,FinishSource&& finishSource){
        if(!device_||selection!=owner_.cameraSelection){map_.Retire();return Result::Retired;}
        if(!map_.TickProducer(selection,epoch))return map_.Retired()?Result::Retired:Result::NotReady;
        if(sequence_>=MaxCounter){map_.Retire();return Result::Retired;}
        const bool standby=(epoch&1)!=0;
        const Receipt r{owner_.generation,sequence_+1,epoch,qpc,selection,cameraSequence,cameraAtMs,
            GetTickCount64(),owner_.interpretation,!standby};
        if(!Match(Encode(r),owner_,epoch,r.sequence,qpc,GetTickCount64())||
           (standby?(source||camera||cameraBytes):(!source||!camera||cameraBytes!=CameraBytes)))return Result::NotReady;
        for(uint32_t n=0;n<Slots;++n){
            const auto i=(next_+n)%Slots;
            const auto acquired=ClassifyProducerKeyAcquire(static_cast<uint32_t>(atlas_[i].Key()->AcquireSync(0,0)));
            if(acquired==ProducerKeyAcquire::Retry)continue;
            if(acquired!=ProducerKeyAcquire::Acquired){map_.Retire();return Result::Retired;}
            // Once an acquired slot becomes uncertain, do not release it into a
            // live generation. Retire the entire route and let RAII close it.
            if(!map_.Active(epoch)||!WriteHeldAtlas(ctx,atlas_[i],source,camera,cameraBytes,standby,shift)||
               !finishSource()||!map_.WriteHeld(i,r)||!ProducerKeyReleased(static_cast<uint32_t>(atlas_[i].Key()->ReleaseSync(1)))){
                map_.Retire();return Result::Retired;
            }
            sequence_=r.sequence;next_=(i+1)%Slots;
            if(!map_.Active(epoch)){map_.Retire();return Result::Retired;}
            return Result::Frame;
        }
        map_.RecordDrop();return Result::NotReady;
    }
    Result PublishHeldSource(ID3D11DeviceContext* ctx,ID3D11Texture2D* source,
        const uint8_t* camera,size_t cameraBytes,uint64_t selection,uint64_t cameraSequence,
        uint64_t cameraAtMs,uint64_t epoch,uint64_t qpc,int shift){
        return PublishHeldSourceChecked(ctx,source,camera,cameraBytes,selection,cameraSequence,cameraAtMs,epoch,qpc,shift,[]{return true;});
    }
};
class ConsumerRing {
    Mapping map_;
    Owner owner_{};
    std::array<ComPtr<ID3D11Texture2D>,Slots> atlas_{};
    std::array<ComPtr<IDXGIKeyedMutex>,Slots> key_{};
    ComPtr<ID3D11Device> device_;
    uint64_t last_=0,discarded_=0;
    uint32_t next_=0;
public:
    ConsumerRing()=default;
    ConsumerRing(const ConsumerRing&)=delete;ConsumerRing& operator=(const ConsumerRing&)=delete;
    ~ConsumerRing(){Close();}
    void Close(){
        map_.Close();
        for(auto& k:key_)k.Reset();
        for(auto& t:atlas_)t.Reset();
        device_.Reset();owner_={};last_=discarded_=0;next_=0;
    }
    bool Init(ID3D11Device* device,const Owner& owner){
        if(device_||!Valid(owner)||!map_.Open(owner))return false;
        LUID expected{},actual{};
        if(!map_.Adapter(expected)||!AdapterOf(device,actual)||!SameAdapter(expected,actual)){Close();return false;}
        ComPtr<ID3D11Device1> d1;
        if(FAILED(device->QueryInterface(IID_PPV_ARGS(&d1)))){Close();return false;}
        for(uint32_t i=0;i<Slots;++i){
            wchar_t name[128];TextureName(name,owner,i);
            if(FAILED(d1->OpenSharedResourceByName(name,DXGI_SHARED_RESOURCE_READ|DXGI_SHARED_RESOURCE_WRITE,IID_PPV_ARGS(&atlas_[i])))||
               FAILED(atlas_[i].As(&key_[i]))){Close();return false;}
            D3D11_TEXTURE2D_DESC desc{};atlas_[i]->GetDesc(&desc);
            if(!ExactAtlas(desc)||!SameDevice(atlas_[i].Get(),device)){Close();return false;}
        }
        if(!map_.Claim()){Close();return false;}
        owner_=owner;device_=device;return true;
    }
    uint64_t Epoch()const{return map_.Epoch();}
    bool Retired()const{return map_.Retired();}
    uint64_t Drops()const{return map_.Drops();}
    uint64_t Discarded()const{return discarded_;}
    bool Alive(bool requireActive)const{return device_&&map_.ConsumerAlive(requireActive);}
    bool Heartbeat(){if(!device_||!map_.ConsumerAlive(false))return false;map_.TickConsumer();return map_.ConsumerAlive(false);}
    // The callback submits a conversion only; it must not encode/send/publish
    // anything until Frame is returned and the caller rechecks its own epoch.
    // Rejecting/throwing retires the route. No atlas key escapes this class.
    template<class Convert> Result Read(uint64_t epoch,Convert&& convert){
        if(!device_||!map_.TickConsumer()||!map_.Active(epoch))return map_.Retired()?Result::Retired:Result::NotReady;
        // Return all obsolete ready slots and keep only the newest exact
        // receipt. This prevents a slower encoder from retaining 4 old frames.
        uint32_t best=Slots;Receipt newest{};
        const auto release=[&](uint32_t slot){
            return ProducerKeyReleased(static_cast<uint32_t>(key_[slot]->ReleaseSync(0)));
        };
        for(uint32_t n=0;n<Slots;++n){
            const auto i=(next_+n)%Slots;
            const auto acquired=ClassifyProducerKeyAcquire(static_cast<uint32_t>(key_[i]->AcquireSync(1,0)));
            if(acquired==ProducerKeyAcquire::Retry)continue;
            if(acquired!=ProducerKeyAcquire::Acquired){map_.Retire();return Result::Retired;}
            Receipt r{};
            if(!map_.ReadHeld(i,epoch,last_,r)||(best!=Slots&&r.sequence<=newest.sequence)){
                if(!release(i)||!map_.Active(epoch)){map_.Retire();return Result::Retired;}
                if(discarded_<UINT64_MAX)++discarded_;
                continue;
            }
            if(best!=Slots){
                if(!release(best)){map_.Retire();return Result::Retired;}
                if(discarded_<UINT64_MAX)++discarded_;
            }
            best=i;newest=r;
        }
        if(best!=Slots){
            if(!map_.Active(epoch)){map_.Retire();return Result::Retired;}
            bool converted=false;
            try{converted=convert(atlas_[best].Get(),newest,Expected{owner_.generation,newest.sequence,epoch,newest.qpc,
                owner_.cameraSelection,owner_.interpretation,true});}catch(...){map_.Retire();return Result::Retired;}
            if(!converted||!release(best)||!map_.Active(epoch)){map_.Retire();return Result::Retired;}
            last_=newest.sequence;next_=(best+1)%Slots;return Result::Frame;
        }
        return Result::NotReady;
    }
};
} // namespace vrfusion::l4::session
