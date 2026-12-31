#pragma once
#include <array>
#include <cstdint>
#include <limits>
#include <string_view>
#include <algorithm>

namespace vrfusion::c5 {
// This is an ownership lease for a view-only headset menu. It is not a
// general command protocol. The transport must supply the actual kernel peer
// process identity, never an identity asserted by the client packet.
struct Peer {
    uint32_t pid=0;
    uint64_t created=0;
    bool Valid()const noexcept{return pid!=0&&created!=0;}
    bool operator==(const Peer& b)const noexcept{return pid==b.pid&&created==b.created;}
};
struct Scope {
    uint64_t routeGeneration=0,mapVersion=0;
    int slot=-1;
    std::array<char,32> routeEpoch{};
    bool reserved=false;
    bool Valid()const noexcept{
        return routeGeneration&&mapVersion&&slot>=0&&slot<=3&&reserved&&
            std::all_of(routeEpoch.begin(),routeEpoch.end(),[](char c){return (c>='0'&&c<='9')||(c>='a'&&c<='f');});
    }
    bool operator==(const Scope& b)const noexcept{
        return routeGeneration==b.routeGeneration&&mapVersion==b.mapVersion&&slot==b.slot&&
            routeEpoch==b.routeEpoch&&reserved==b.reserved;
    }
};
inline Scope MakeScope(uint64_t generation,uint64_t version,int slot,std::string_view epoch,bool reserved) noexcept {
    Scope s{generation,version,slot,{},reserved};
    if(epoch.size()==s.routeEpoch.size())std::copy(epoch.begin(),epoch.end(),s.routeEpoch.begin());
    return s;
}
struct Identity {
    Peer peer{};
    uint64_t nonceHigh=0,nonceLow=0;
    bool Valid()const noexcept{return peer.Valid()&&nonceHigh&&nonceLow;}
    bool operator==(const Identity& b)const noexcept{return peer==b.peer&&nonceHigh==b.nonceHigh&&nonceLow==b.nonceLow;}
};
enum class State:uint32_t { Idle=0, Pending=1, Armed=2, Retired=3 };
struct Ticket {
    uint64_t session=0,frame=0;
    Scope scope{};
    explicit operator bool()const noexcept{return session!=0&&frame!=0&&scope.Valid();}
};
struct Receipt {
    State state=State::Idle;
    uint64_t session=0,heartbeat=0,observedMs=0;
    bool visible=false;
};
// All methods run under one owner mutex. No allocation, I/O or OpenVR call
// under that mutex. Observe and Confirm belong to the gamepad polling thread;
// Start/Renew/Close belong to the one connected local transport worker.
class Lease {
public:
    static constexpr uint64_t HeartbeatMs=250,FrameMs=100;
    bool Start(Identity id,int explicitSlot,uint64_t now) noexcept {
        if(state_!=State::Idle||!id.Valid()||explicitSlot<0||explicitSlot>3||
            !now||serial_==(std::numeric_limits<uint64_t>::max)())return false;
        ++serial_;id_=id;slot_=explicitSlot;heartbeat_=1;lastHeartbeat_=now;
        state_=State::Pending;return true;
    }
    bool Renew(Identity id,uint64_t heartbeat,uint64_t now) noexcept {
        Expire(now);
        if(!Current(id)||heartbeat_==(std::numeric_limits<uint64_t>::max)()||heartbeat!=heartbeat_+1)return false;
        heartbeat_=heartbeat;lastHeartbeat_=now;return true;
    }
    Ticket Observe(const Scope& scope,uint64_t now) noexcept {
        Expire(now);
        if(state_==State::Pending){
            if(!scope.Valid()||scope.slot!=slot_){Retire();return {};}
            scope_=scope;state_=State::Armed;
        }
        if(state_!=State::Armed)return {};
        if(!(scope==scope_)||(lastObservation_&&!Fresh(lastObservation_,now,FrameMs))){Retire();return {};}
        // Clear any previous presentation before a new frame's publication.
        if(frame_==(std::numeric_limits<uint64_t>::max)()){Retire();return {};}
        ++frame_;lastObservation_=now;visible_=false;pending_=true;return {serial_,frame_,scope_};
    }
    bool Confirm(Ticket t,const Scope& current,bool bothNeutralPublished,uint64_t now) noexcept {
        Expire(now);
        if(state_!=State::Armed||!pending_||!t||t.session!=serial_||t.frame!=frame_)return false;
        pending_=false;
        if(!(current==scope_)||!(t.scope==scope_)||!Fresh(lastObservation_,now,FrameMs)){Retire();return false;}
        visible_=bothNeutralPublished;return visible_;
    }
    Receipt Read(Identity id,uint64_t now) noexcept {
        Expire(now);
        if(!(id==id_)||state_==State::Idle)return {};
        return {state_,serial_,heartbeat_,lastObservation_,state_==State::Armed&&visible_&&Fresh(lastObservation_,now,FrameMs)};
    }
    void Close(Identity id) noexcept {
        if(!(id==id_)||state_==State::Idle)return;
        state_=State::Idle;id_={};scope_={};slot_=-1;heartbeat_=lastHeartbeat_=lastObservation_=frame_=0;visible_=pending_=false;
    }
    void Retire() noexcept {if(state_!=State::Idle)state_=State::Retired;visible_=pending_=false;}
private:
    static bool Fresh(uint64_t stamp,uint64_t now,uint64_t max) noexcept{return stamp&&now>=stamp&&now-stamp<max;}
    bool Current(Identity id)const noexcept{return (state_==State::Pending||state_==State::Armed)&&id==id_;}
    void Expire(uint64_t now) noexcept {if((state_==State::Pending||state_==State::Armed)&&!Fresh(lastHeartbeat_,now,HeartbeatMs))Retire();}
    State state_=State::Idle;
    uint64_t serial_=0,heartbeat_=0,lastHeartbeat_=0,lastObservation_=0,frame_=0;
    Identity id_{};Scope scope_{};int slot_=-1;bool visible_=false,pending_=false;
};
} // namespace vrfusion::c5
