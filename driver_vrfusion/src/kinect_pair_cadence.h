#pragma once
#include "kinect_sensor_selection.h"
#include <array>
#include <cstdint>
#include <optional>
#include <string>

namespace vrfusion {
// Observed metadata only. Independent SDK streams are not paired by contract:
// comparing the most recent accepted selected-body skeleton with the next
// usable depth acquisition does NOT establish a common frame or player label.
struct DepthPairReport {
    unsigned count=0,equal=0,depthEarlier=0,depthLater=0;
    uint64_t spanMs=0,ageMs=0;
};
class DepthPairWindow {
    struct Entry {uint64_t at=0;int relation=0;};
    std::array<Entry,64> entries_{};
    size_t next_=0,count_=0;
    KinectActiveRoute route_{};
    uint32_t body_=0;
    std::optional<uint64_t> tilt_;
    bool seated_=false,pending_=false;
    uint64_t skeletonSdk_=0,depthSdk_=0,skeletonAt_=0,eventAt_=0,pairAt_=0;
    bool Same(const KinectActiveRoute& route,std::optional<uint64_t> tilt,bool seated)const{
        return route.slot!=0&&route==route_&&tilt&&tilt==tilt_&&seated==seated_;
    }
    void ResetPairs(){next_=count_=0;pairAt_=0;}
public:
    static constexpr uint64_t HorizonMs=2000,PairGapMs=300,MaxPairAgeMs=250,MaxSkeletonAgeMs=100,MinSpanMs=500;
    static constexpr unsigned MinCount=8;
    void Reset(){*this=DepthPairWindow{};}
    bool Skeleton(const KinectActiveRoute& route,uint32_t body,std::optional<uint64_t> tilt,bool seated,uint64_t sdk,uint64_t at){
        if(!route.slot||!body||!tilt||!sdk||!at){Reset();return false;}
        if(!Same(route,tilt,seated)||body!=body_)Reset();
        if(at<eventAt_||(skeletonAt_&&at<=skeletonAt_)||(skeletonSdk_&&sdk<=skeletonSdk_)){
            Reset();return false;
        }
        if(skeletonAt_&&at-skeletonAt_>=MaxSkeletonAgeMs)ResetPairs();
        route_=route;body_=body;tilt_=tilt;seated_=seated;skeletonSdk_=sdk;skeletonAt_=eventAt_=at;pending_=true;
        return true;
    }
    bool Depth(const KinectActiveRoute& route,std::optional<uint64_t> tilt,bool seated,uint64_t sdk,uint64_t at){
        if(!Same(route,tilt,seated)||!sdk||!at||at<eventAt_||(depthSdk_&&sdk<=depthSdk_)){
            Reset();return false;
        }
        depthSdk_=sdk;eventAt_=at;
        if(!skeletonAt_||at<skeletonAt_||at-skeletonAt_>=MaxSkeletonAgeMs){Reset();return false;}
        if(!pending_)return false; // no second pair from the same skeleton
        pending_=false;
        if(pairAt_&&(at<=pairAt_||at-pairAt_>=PairGapMs))ResetPairs();
        entries_[next_]={at,sdk<skeletonSdk_?-1:(sdk>skeletonSdk_?1:0)};
        next_=(next_+1)%entries_.size();if(count_<entries_.size())++count_;pairAt_=at;
        return true;
    }
    std::optional<DepthPairReport> Read(const KinectActiveRoute& route,std::optional<uint64_t> tilt,bool seated,uint64_t now)const{
        if(!Same(route,tilt,seated)||!pairAt_||now<eventAt_||now-pairAt_>=MaxPairAgeMs||
            now-skeletonAt_>=MaxPairAgeMs)return {};
        DepthPairReport r;r.ageMs=now-pairAt_;uint64_t oldest=pairAt_;
        for(size_t i=0;i<count_;++i){const auto& e=entries_[(next_+entries_.size()-1-i)%entries_.size()];
            if(e.at>now||now-e.at>=HorizonMs)break;
            ++r.count;oldest=e.at;
            if(e.relation==0)++r.equal;else if(e.relation<0)++r.depthEarlier;else ++r.depthLater;
        }
        r.spanMs=pairAt_-oldest;
        if(r.count<MinCount||r.spanMs<MinSpanMs)return {};
        return r;
    }
};
inline std::string FormatDepthPair(const DepthPairReport& r){
    return "1,"+std::to_string(r.count)+","+std::to_string(r.spanMs)+","+std::to_string(r.ageMs)+","+
        std::to_string(r.equal)+","+std::to_string(r.depthEarlier)+","+std::to_string(r.depthLater);
}
} // namespace vrfusion
