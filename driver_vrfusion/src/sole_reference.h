#pragma once
#include "floor_geometry.h"
#include "kinect_sensor_selection.h"
#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <cmath>
#include <algorithm>

namespace vrfusion {
// T4/R7 contextual measurement: the raw tracked joint height above the SDK's
// own plane estimate. No contact/sole/physical accuracy inference, no offsets,
// no persistence; raw positions and tracking ID never leave this window.
struct SoleReferenceReport {
    unsigned count=0;uint64_t spanMs=0,ageMs=0;
    std::array<int,2> depthMm{};
    std::array<int,4> mean{},low{},high{}; // anatomically left/right ankle, left/right foot
};
class SoleReferenceWindow {
    struct Entry{uint64_t at=0;std::array<int,4> heights{};std::array<int,2> depth{};};
    std::array<Entry,64> entries_{};size_t next_=0,count_=0;
    KinectActiveRoute route_{};uint32_t body_=0;std::optional<uint64_t> tilt_;
    uint64_t sdk_=0,last_=0;
    std::array<FloorVec3,4> anchor_{};FloorVec3 normal_{};float distance_=0;
    static bool finite(FloorVec3 p){return std::isfinite(p.x)&&std::isfinite(p.y)&&std::isfinite(p.z)&&p.z>=.5f&&p.z<=4.5f&&std::abs(p.x)<=4.5f&&std::abs(p.y)<=4.5f;}
    static bool PointsClose(FloorVec3 a,FloorVec3 b){return std::hypot(a.x-b.x,a.y-b.y,a.z-b.z)<=.08f;}
public:
    static constexpr uint64_t HorizonMs=2000,GapMs=150,MinSpanMs=750,MaxAgeMs=250;
    static constexpr unsigned MinCount=18;
    void Reset(){next_=count_=0;route_={};body_=0;tilt_.reset();sdk_=last_=0;anchor_={};normal_={};distance_=0;}
    bool Observe(const KinectActiveRoute& route,uint32_t body,std::optional<uint64_t> tilt,uint64_t sdk,uint64_t at,uint64_t now,
                 const float (&plane)[4],const std::array<FloorVec3,4>& joints){
        if(!route.slot||!body||!tilt||!sdk||!at||at>now||now-at>=GapMs){Reset();return false;}
        const auto basis=KinectFloorBasis::FromPlane(plane);if(!basis.measured){Reset();return false;}
        Entry entry;entry.at=at;
        for(size_t i=0;i<4;++i){
            if(!finite(joints[i])){Reset();return false;}
            const auto v=basis.Point(joints[i],false,0,0);
            if(!std::isfinite(v.y)||!std::isfinite(v.z)||v.y<-.1f||v.y>.5f||v.z<.5f||v.z>4.5f){Reset();return false;}
            entry.heights[i]=static_cast<int>(std::lround(1000.*v.y));
            if(i<2)entry.depth[i]=static_cast<int>(std::lround(1000.*v.z));
        }
        if(count_&&(!(route==route_)||body!=body_||tilt!=tilt_||at<last_||sdk<sdk_||at-last_>=GapMs))Reset();
        if(count_&&(at==last_||sdk==sdk_))return false;
        // A moving foot or changing SDK floor estimate restarts the window;
        // these provisional thresholds do not prove physical ground contact.
        if(count_){bool stable=std::abs(basis.distance-distance_)<=.04f&&FloorDot(basis.up,normal_)>=.9986295f;
            for(size_t i=0;i<4;++i)stable=stable&&PointsClose(joints[i],anchor_[i]);
            if(!stable)Reset();}
        if(!count_){anchor_=joints;normal_=basis.up;distance_=basis.distance;route_=route;body_=body;tilt_=tilt;}
        sdk_=sdk;last_=at;entries_[next_]=entry;next_=(next_+1)%entries_.size();if(count_<entries_.size())++count_;return true;
    }
    std::optional<SoleReferenceReport> Read(const KinectActiveRoute& route,std::optional<uint64_t> tilt,uint64_t now)const{
        if(!count_||!(route==route_)||tilt!=tilt_||now<last_||now-last_>=MaxAgeMs)return {};
        SoleReferenceReport r;r.ageMs=now-last_;r.low.fill(500);r.high.fill(-100);std::array<int,4> sum{};std::array<int,2> depth{};uint64_t oldest=last_;
        for(size_t i=0;i<count_;++i){const auto& e=entries_[(next_+entries_.size()-1-i)%entries_.size()];
            if(e.at>now||now-e.at>=HorizonMs)break;
            ++r.count;oldest=e.at;
            for(size_t j=0;j<4;++j){r.low[j]=(std::min)(r.low[j],e.heights[j]);r.high[j]=(std::max)(r.high[j],e.heights[j]);sum[j]+=e.heights[j];}
            for(size_t j=0;j<2;++j)depth[j]+=e.depth[j];
        }
        r.spanMs=last_-oldest;if(r.count<MinCount||r.spanMs<MinSpanMs)return {};
        for(size_t j=0;j<4;++j)r.mean[j]=static_cast<int>(std::lround(double(sum[j])/r.count));
        for(size_t j=0;j<2;++j)r.depthMm[j]=static_cast<int>(std::lround(double(depth[j])/r.count));
        return r;
    }
};
inline std::string FormatSoleReference(const SoleReferenceReport& r){
    std::string s="1,"+std::to_string(r.count)+","+std::to_string(r.spanMs)+","+std::to_string(r.ageMs)+","+std::to_string(r.depthMm[0])+","+std::to_string(r.depthMm[1]);
    for(size_t i=0;i<4;++i)s+=","+std::to_string(r.mean[i])+","+std::to_string(r.low[i])+","+std::to_string(r.high[i]);
    return s;
}
}
