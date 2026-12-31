#pragma once
#include "l4_session_contract.h"
#include "gpu_user_security.h"
#include <cstddef>
#include <cwchar>
#include <windows.h>
#include <bcrypt.h>
#pragma comment(lib,"bcrypt.lib")

namespace vrfusion::l4::session {
struct alignas(8) State {
    uint32_t magic,version,bytes,slotCount,width,height,format,reserved;
    Owner owner;
    LUID adapter;
    volatile LONG status,claim;
    volatile LONG64 epoch,producerHeartbeat,consumerHeartbeat,ringDrops;
    Frame slots[Slots];
};
static_assert(offsetof(State,owner)==32&&offsetof(State,status)==112&&
    offsetof(State,epoch)==120&&offsetof(State,slots)==152&&sizeof(State)==440);
inline LONG Load(volatile LONG* p){return InterlockedCompareExchange(p,0,0);}
inline uint64_t Load(volatile LONG64* p){return static_cast<uint64_t>(InterlockedCompareExchange64(p,0,0));}
inline void Store(volatile LONG64* p,uint64_t v){InterlockedExchange64(p,static_cast<LONG64>(v));}
inline LONG Value(Status s){return static_cast<LONG>(s);}
inline void MapName(wchar_t (&name)[128],const Owner& o){
    swprintf_s(name,L"Local\\VRFusionL4State_%u_%016llx%016llx",o.producer.pid,
        static_cast<unsigned long long>(o.nonceHigh),static_cast<unsigned long long>(o.nonceLow));
}
inline void TextureName(wchar_t (&name)[128],const Owner& o,uint32_t index){
    swprintf_s(name,L"Local\\VRFusionL4Atlas_%u_%016llx%016llx_%u",o.producer.pid,
        static_cast<unsigned long long>(o.nonceHigh),static_cast<unsigned long long>(o.nonceLow),index);
}
inline bool FillNonce(Owner& o){
    uint64_t v[2]{};
    if(BCryptGenRandom(nullptr,reinterpret_cast<PUCHAR>(v),sizeof(v),BCRYPT_USE_SYSTEM_PREFERRED_RNG)<0||!v[0]||!v[1])return false;
    o.nonceHigh=v[0];o.nonceLow=v[1];return true;
}
inline Process Identity(HANDLE handle){
    FILETIME create{},exit{},kernel{},user{};
    const auto pid=GetProcessId(handle);
    if(!pid||!GetProcessTimes(handle,&create,&exit,&kernel,&user))return {};
    return {pid,0,(uint64_t(create.dwHighDateTime)<<32)|create.dwLowDateTime};
}
inline bool HeaderMatches(const State& s,const Owner& o){
    return s.magic==Magic&&s.version==Version&&s.bytes==sizeof(State)&&s.slotCount==Slots&&
        s.width==Width&&s.height==AtlasHeight&&s.format==Format&&!s.reserved&&Same(s.owner,o);
}
// Same-user ACL limits the namespace, not authentication against another process
// running as that same user. The caller must pass the independently authorized
// exact launch identities and fresh nonce; never discover or accept a foreign map.
// All member calls must be serialized by the owning capture/consumer thread.
class Mapping {
    HANDLE mapping_=nullptr,peer_=nullptr;
    State* state_=nullptr;
    Owner owner_{};
    bool producer_=false,claimed_=false;
    uint64_t readyAt_=0,claimAt_=0;
    bool PeerAlive() const {
        // The exact process creation identity was checked once at Pin. The retained kernel
        // handle cannot switch to a new process after PID reuse.
        return peer_&&WaitForSingleObject(peer_,0)==WAIT_TIMEOUT;
    }
    bool Pin(const Owner& o,bool producer){
        if(!Valid(o)||!Same(Identity(GetCurrentProcess()),producer?o.producer:o.consumer))return false;
        peer_=OpenProcess(SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION,FALSE,producer?o.consumer.pid:o.producer.pid);
        owner_=o;producer_=producer;
        if(!PeerAlive()||!Same(Identity(peer_),producer?o.consumer:o.producer)){Close();return false;}
        return true;
    }
    bool Header()const{return state_&&HeaderMatches(*state_,owner_);}
public:
    Mapping()=default;
    Mapping(const Mapping&)=delete;Mapping& operator=(const Mapping&)=delete;
    ~Mapping(){Close();}
    void Retire(){
        if(state_&&(producer_||claimed_))InterlockedExchange(&state_->status,Value(Status::Stopped));
    }
    void Close(){
        Retire();
        if(state_){UnmapViewOfFile(state_);state_=nullptr;}
        if(mapping_){CloseHandle(mapping_);mapping_=nullptr;}
        if(peer_){CloseHandle(peer_);peer_=nullptr;}
        owner_={};producer_=claimed_=false;readyAt_=claimAt_=0;
    }
    bool Create(const Owner& owner,LUID adapter,uint64_t epoch){
        if(mapping_||state_||peer_||!epoch||epoch>MaxCounter||!Pin(owner,true))return false;
        vrfusion_gpu_stream::UserSecurity security;
        if(!security.Init()){Close();return false;}
        wchar_t name[128];MapName(name,owner);
        mapping_=CreateFileMappingW(INVALID_HANDLE_VALUE,&security.sa,PAGE_READWRITE,0,sizeof(State),name);
        const auto error=GetLastError();
        if(!mapping_||error==ERROR_ALREADY_EXISTS){Close();return false;}
        state_=static_cast<State*>(MapViewOfFile(mapping_,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(State)));
        if(!state_){Close();return false;}
        ZeroMemory(state_,sizeof(State));
        state_->magic=Magic;state_->version=Version;state_->bytes=sizeof(State);state_->slotCount=Slots;
        state_->width=Width;state_->height=AtlasHeight;state_->format=Format;state_->owner=owner;state_->adapter=adapter;
        Store(&state_->epoch,epoch);return true;
    }
    // Call only after all exact named atlas resources have been created.
    bool Ready(){
        if(!producer_||!Header()||!PeerAlive()||Load(&state_->status)!=Value(Status::Initializing))return false;
        readyAt_=GetTickCount64();if(!readyAt_)return false;
        Store(&state_->producerHeartbeat,readyAt_);
        return InterlockedCompareExchange(&state_->status,Value(Status::Ready),Value(Status::Initializing))==Value(Status::Initializing);
    }
    // Open is deliberately non-claiming, so a failed texture open or a duplicate
    // inspector cannot retire the actual session.
    bool Open(const Owner& owner){
        if(mapping_||state_||peer_||!Pin(owner,false))return false;
        wchar_t name[128];MapName(name,owner);
        mapping_=OpenFileMappingW(FILE_MAP_READ|FILE_MAP_WRITE,FALSE,name);
        if(!mapping_){Close();return false;}
        state_=static_cast<State*>(MapViewOfFile(mapping_,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(State)));
        if(!state_||Load(&state_->status)!=Value(Status::Ready)||!Header()||
           !Fresh(Load(&state_->producerHeartbeat),GetTickCount64())){Close();return false;}
        return true;
    }
    bool Adapter(LUID& adapter)const{
        if(!Header())return false;
        adapter=state_->adapter;return true;
    }
    // Call only after opening and validating *all* exact atlas textures.
    bool Claim(){
        if(producer_||claimed_||!Header()||!PeerAlive()||Load(&state_->status)!=Value(Status::Ready)||
           !Fresh(Load(&state_->producerHeartbeat),GetTickCount64()))return false;
        if(InterlockedCompareExchange(&state_->claim,1,0)!=0)return false;
        claimed_=true;Store(&state_->consumerHeartbeat,GetTickCount64());
        const auto status=Load(&state_->status);if(status!=Value(Status::Ready)&&status!=Value(Status::Active)){Retire();return false;}
        return true;
    }
    bool TickProducer(uint64_t currentSelection,uint64_t currentEpoch){
        if(!producer_||!Header()||!PeerAlive()||currentSelection!=owner_.cameraSelection||
           !currentEpoch||Load(&state_->epoch)!=currentEpoch){Retire();return false;}
        const LONG status=Load(&state_->status);
        if(status!=Value(Status::Ready)&&status!=Value(Status::Active))return false;
        Store(&state_->producerHeartbeat,GetTickCount64());
        const LONG claim=Load(&state_->claim);
        const auto hb=Load(&state_->consumerHeartbeat);const auto now=GetTickCount64();
        if(claim!=1){
            if(claim!=0||status==Value(Status::Active)||!Fresh(readyAt_,now))Retire();
            return false;
        }
        if(!claimAt_)claimAt_=now;
        if(!Fresh(hb,now)){
            if(status==Value(Status::Active)||hb||!Fresh(claimAt_,now))Retire();
            return false;
        }
        if(status==Value(Status::Ready)&&InterlockedCompareExchange(&state_->status,Value(Status::Active),
            Value(Status::Ready))!=Value(Status::Ready))return false;
        return Load(&state_->status)==Value(Status::Active);
    }
    bool ConsumerAlive(bool requireActive)const{
        if(producer_||!claimed_||!Header()||!PeerAlive())return false;
        const auto status=Load(&state_->status);
        const auto producerHb=Load(&state_->producerHeartbeat),consumerHb=Load(&state_->consumerHeartbeat);
        const auto now=GetTickCount64();
        return (status==Value(Status::Active)||(!requireActive&&status==Value(Status::Ready)))&&
            Load(&state_->claim)==1&&Fresh(producerHb,now)&&Fresh(consumerHb,now);
    }
    uint64_t Drops()const{return Header()?Load(&state_->ringDrops):0;}
    void RecordDrop(){if(producer_&&Header()&&Load(&state_->ringDrops)<MaxCounter)InterlockedIncrement64(&state_->ringDrops);}
    bool TickConsumer(){
        if(producer_||!claimed_||!Header()||!PeerAlive()){Retire();return false;}
        const auto status=Load(&state_->status);const auto hb=Load(&state_->producerHeartbeat);
        const auto own=Load(&state_->consumerHeartbeat);const auto now=GetTickCount64();
        if((status!=Value(Status::Active)&&status!=Value(Status::Ready))||
           Load(&state_->claim)!=1||!Fresh(hb,now)||!Fresh(own,now)){Retire();return false;}
        Store(&state_->consumerHeartbeat,now);
        return status==Value(Status::Active);
    }
    bool AdvanceEpoch(uint64_t next){
        if(!producer_||!Header()||!PeerAlive()||Load(&state_->status)==Value(Status::Stopped)||
           !EpochAdvance(Load(&state_->epoch),next)){Retire();return false;}
        Store(&state_->epoch,next);return true;
    }
    uint64_t Epoch()const{return Header()?Load(&state_->epoch):0;}
    bool Retired()const{return !Header()||Load(&state_->status)==Value(Status::Stopped);}
    bool Active(uint64_t epoch)const{
        if(!Header()||!PeerAlive()||Load(&state_->status)!=Value(Status::Active)||
            Load(&state_->claim)!=1||Load(&state_->epoch)!=epoch)return false;
        const auto producerHb=Load(&state_->producerHeartbeat),consumerHb=Load(&state_->consumerHeartbeat);
        const auto now=GetTickCount64();return Fresh(producerHb,now)&&Fresh(consumerHb,now);
    }
    private:
    friend class ProducerRing;
    friend class ConsumerRing;
    // These methods may only be called while the exact slot key is held.
    // Only the ring wrapper can call them, after the exact slot acquisition.
    bool WriteHeld(uint32_t slot,const Receipt& r){
        if(!producer_||slot>=Slots||!Active(r.epoch))return false;
        const auto f=Encode(r);
        if(!Match(f,owner_,r.epoch,r.sequence,r.qpc,GetTickCount64()))return false;
        state_->slots[slot]=f;MemoryBarrier();return Active(r.epoch);
    }
    bool ReadHeld(uint32_t slot,uint64_t epoch,uint64_t after,Receipt& receipt)const{
        receipt={};
        if(producer_||!claimed_||slot>=Slots||!Active(epoch))return false;
        MemoryBarrier();const Frame f=state_->slots[slot];MemoryBarrier();
        if(f.sequence<=after||!Match(f,owner_,epoch,f.sequence,f.qpc,GetTickCount64())||!Active(epoch))return false;
        receipt=Decode(f);return true;
    }
};
} // namespace vrfusion::l4::session
