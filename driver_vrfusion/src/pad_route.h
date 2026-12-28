#pragma once
#include <array>
#include <charconv>
#include <cstdint>
#include <string>
#include <string_view>
#include <unordered_set>
#include "imu_session.h"

namespace vrfusion {
struct PadRouteCommand {
    std::string_view nonce, epoch;
    int req=-1,slot=-1,first=0,second=0,inv=1;
};
inline bool ParsePadRouteMap(std::string_view args,bool axis,PadRouteCommand& out) {
    std::array<std::string_view,7> fields{};
    const size_t count=axis?7u:6u;
    for(size_t i=0;i<count;++i) {
        const auto sep=args.find(' ');
        if((i+1==count)!=(sep==std::string_view::npos))return false;
        fields[i]=args.substr(0,sep);
        if(fields[i].empty())return false;
        if(sep!=std::string_view::npos)args.remove_prefix(sep+1);
    }
    const auto number=[](std::string_view s,int lo,int hi,int& v) {
        const auto parsed=std::from_chars(s.data(),s.data()+s.size(),v);
        return parsed.ec==std::errc{}&&parsed.ptr==s.data()+s.size()&&v>=lo&&v<=hi&&s==std::to_string(v);
    };
    out.nonce=fields[0];out.epoch=fields[1];
    return ValidImuProofRequest(out.nonce)&&ValidImuProofHex(out.epoch,32)&&
        number(fields[2],-1,3,out.req)&&number(fields[3],0,3,out.slot)&&
        (out.req<0||out.req==out.slot)&&
        number(fields[4],0,axis?3:15,out.first)&&number(fields[5],axis?0:1,axis?5:12,out.second)&&
        (!axis||(number(fields[6],-1,1,out.inv)&&out.inv!=0));
}
inline std::string FormatPadRouteMap(const PadRouteCommand& request,bool applied) {
    return "PAD_MAP_ROUTE:"+std::string(request.nonce)+","+std::string(request.epoch)+","+(applied?"OK":"STALE");
}

// Confined to one driver mutex. No XInput or other native calls under it.
// Identity is an observed XInput slot route, not a physical controller ID.
class PadRoute {
public:
    static constexpr uint64_t kMaxAgeMs=250;
    struct Poll {uint64_t generation;int req;};
    Poll BeginPoll() const {return {generation_,req_};}
    void Reset(int req) {req_=req;++generation_;Clear();}
    void Request(int req) {if(req_!=req)Reset(req);}
    bool Current(Poll poll)const{return poll.generation==generation_&&poll.req==req_;}
    bool NeedsEpoch(Poll p,int slot,bool lost,uint64_t now) const {
        return Current(p)&&slot>=0&&(!sampled_||slot_!=slot||lost||Age(now)>kMaxAgeMs);
    }
    void Lose(Poll p){if(Current(p))Clear();}
    bool PrepareObservation(Poll p,int slot,bool lost,uint64_t stamp) {
        if(!Current(p))return false;
        const bool transition=NeedsEpoch(p,slot,lost,stamp);
        if(transition||slot<0)Clear(); // old proof revoked before RNG or any later work
        return transition;
    }
    void Observe(Poll p,int slot,uint32_t mask,bool lost,uint64_t stamp,std::string_view candidate={}) {
        if(!Current(p))return;
        if(slot<0||slot>3||(req_>=0&&req_!=slot)) {Clear();sampled_=true;stamp_=stamp;return;}
        if(NeedsEpoch(p,slot,lost,stamp)) {
            epoch_.clear();
            if(ValidImuProofHex(candidate,32)) {
                try {const std::string value(candidate);if(used_.size()<4096&&used_.insert(value).second)epoch_=value;}
                catch (...) {epoch_.clear();}
            }
        }
        slot_=slot;mask_=mask&0xffffu;sampled_=true;stamp_=stamp;
    }
    uint64_t Age(uint64_t now) const {
        if(!sampled_||now<stamp_)return 99999;
        const uint64_t age=now-stamp_;return age>99999?99999:age;
    }
    bool Fresh(uint64_t now) const {return slot_>=0&&!epoch_.empty()&&Age(now)<=kMaxAgeMs;}
    bool Authorizes(const PadRouteCommand& request,uint64_t now)const {
        return Fresh(now)&&request.req==req_&&request.slot==slot_&&request.epoch==epoch_;
    }
    std::string Format(std::string_view nonce,uint64_t now)const {
        const bool fresh=Fresh(now);
        return "PAD_ROUTE:REQ="+std::string(nonce)+";EPOCH="+(fresh?epoch_:"")+
            ";IDX="+std::to_string(req_)+";SLOT="+std::to_string(fresh?slot_:-1)+
            ";MASK="+std::to_string(fresh?mask_:0u)+";AGE_MS="+std::to_string(Age(now));
    }
private:
    void Clear(){slot_=-1;mask_=0;stamp_=0;sampled_=false;epoch_.clear();}
    uint64_t generation_=0,stamp_=0;
    int req_=-1,slot_=-1;
    uint32_t mask_=0;
    bool sampled_=false;
    std::string epoch_;
    std::unordered_set<std::string> used_;
};

inline void CapturePadButton(int (&mapping)[16],int phys,int action) {
    for(int i=0;i<16;++i)if(i!=phys&&mapping[i]==action)mapping[i]=0;
    mapping[phys]=action;
}
} // namespace vrfusion
