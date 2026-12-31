#pragma once
#include "l4_native_intent.h"
#include "gpu_l4_atlas.h"
#include "../../driver_vrfusion/src/l4_local_offer_win.h"
#include "../../driver_vrfusion/src/l4_session_ring.h"

namespace vrfusion_native::l4 {
namespace wire=vrfusion::l4::session;
class Source {
    wire::local::Client offer_;
    wire::ConsumerRing ring_;
    wire::Owner owner_{};
    LUID adapter_{};
    std::atomic<bool> running_{true};
    bool claimed_=false;
public:
    Source()=default;
    Source(const Source&)=delete;Source& operator=(const Source&)=delete;
    ~Source(){Close();}
    bool Open(Process producer){
        if(wire::Valid(owner_)||!offer_.Open(producer,running_)||!offer_.Receive(owner_,adapter_,running_)){
            Close();return false;
        }
        return true;
    }
    bool Claim(ID3D11Device* device){
        if(claimed_||!offer_.Alive()||!ring_.Init(device,owner_)){Close();return false;}
        claimed_=true;return offer_.Alive();
    }
    bool Alive(bool active)const{
        return wire::Valid(owner_)&&offer_.Alive()&&
            (claimed_?ring_.Alive(active):!active);
    }
    bool Heartbeat(){return Alive(false)&&(!claimed_||ring_.Heartbeat());}
    uint64_t Epoch()const{return claimed_?ring_.Epoch():0;}
    uint64_t Generation()const{return owner_.generation;}
    Process Producer()const{return owner_.producer;}
    LUID Adapter()const{return adapter_;}
    uint64_t Drops()const{return claimed_?ring_.Drops():0;}
    uint64_t Discarded()const{return claimed_?ring_.Discarded():0;}
    template<class Convert> wire::Result Read(uint64_t epoch,Convert&& convert){
        if(!Alive(true))return wire::Result::Retired;
        const auto result=ring_.Read(epoch,convert);
        return Alive(true)?result:wire::Result::Retired;
    }
    void Close(){
        running_.store(false);ring_.Close();offer_.Close();claimed_=false;owner_={};adapter_={};
    }
};
} // namespace vrfusion_native::l4
