#pragma once
#include "l4_atlas_contract.h"
#include <cstdint>
#include <limits>

namespace vrfusion::l4::session {
inline constexpr uint32_t Magic=0x314c4756,Version=1,Slots=4; // VGL1, not VGS2
inline constexpr uint64_t LeaseMs=1500;
inline constexpr uint64_t MaxCounter=static_cast<uint64_t>((std::numeric_limits<int64_t>::max)());
enum class Status:int32_t { Initializing=0,Ready=1,Active=2,Stopped=3 };
struct Process {
    uint32_t pid=0,reserved=0;
    uint64_t created=0;
};
inline bool Same(Process a,Process b){return a.pid==b.pid&&a.created==b.created&&!a.reserved&&!b.reserved;}
inline bool Valid(Process p){return p.pid&&p.created&&!p.reserved;}
struct Owner {
    Process producer{},consumer{};
    uint64_t nonceHigh=0,nonceLow=0,generation=0,cameraSelection=0;
    Interpretation interpretation=Interpretation::Unknown;
    uint32_t reserved=0;
};
inline bool Valid(const Owner& o){
    return Valid(o.producer)&&Valid(o.consumer)&&o.producer.pid!=o.consumer.pid&&
        o.nonceHigh&&o.nonceLow&&o.generation&&o.generation<=MaxCounter&&
        o.cameraSelection>4&&(o.cameraSelection&7u)==4u&&Known(o.interpretation)&&!o.reserved;
}
inline bool Same(const Owner& a,const Owner& b){
    return Valid(a)&&Valid(b)&&Same(a.producer,b.producer)&&Same(a.consumer,b.consumer)&&
        a.nonceHigh==b.nonceHigh&&a.nonceLow==b.nonceLow&&a.generation==b.generation&&
        a.cameraSelection==b.cameraSelection&&a.interpretation==b.interpretation;
}
inline bool Fresh(uint64_t at,uint64_t now,uint64_t window=LeaseMs){
    return at&&now>=at&&now-at<window;
}
inline bool EpochAdvance(uint64_t previous,uint64_t next){
    return previous&&next>previous&&next<=MaxCounter;
}
// Fixed width wire representation; bool and C++ ABI padding are not on wire.
struct alignas(8) Frame {
    uint64_t generation,sequence,epoch,qpc,cameraSelection,cameraSequence,cameraAtMs,publishedAtMs;
    uint32_t interpretation,cameraPresent;
};
static_assert(sizeof(Process)==16&&sizeof(Owner)==72&&sizeof(Frame)==72);
inline Frame Encode(const Receipt& r){
    return {r.generation,r.sequence,r.epoch,r.qpc,r.cameraSelection,r.cameraSequence,r.cameraAtMs,
        r.publishedAtMs,static_cast<uint32_t>(r.interpretation),r.cameraPresent?1u:0u};
}
inline Receipt Decode(const Frame& f){
    return {f.generation,f.sequence,f.epoch,f.qpc,f.cameraSelection,f.cameraSequence,f.cameraAtMs,
        f.publishedAtMs,static_cast<Interpretation>(f.interpretation),f.cameraPresent==1};
}
inline bool Match(const Frame& f,const Owner& owner,uint64_t epoch,uint64_t sequence,uint64_t qpc,uint64_t now){
    if(!Valid(owner)||!epoch||epoch>MaxCounter||!sequence||sequence>MaxCounter||
       !qpc||qpc>MaxCounter||f.cameraPresent>1)return false;
    return ValidateHeld(Decode(f),{owner.generation,sequence,epoch,qpc,owner.cameraSelection,owner.interpretation,true},now);
}
} // namespace vrfusion::l4::session
