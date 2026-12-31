#pragma once
#include "kinect_sensor_selection.h"
#include <algorithm>
#include <array>
#include <charconv>
#include <cstdint>
#include <limits>

namespace vrfusion {
// One explicit local 15-second measured-elbow experiment, never a saved setting.
// All calls are under the existing selected-sensor mutex. PC GetTickCount64
// is shared with the local Control Center; a command expires within one second.
struct ElbowPreviewCommand { KinectSelectionCommand target; uint64_t deadline=0; };
inline bool ParseElbowPreview(std::string_view args,ElbowPreviewCommand& out){
    constexpr size_t prefix=51;
    if(args.size()<=prefix+1||args[prefix]!=' '||!ParseKinectSensorSelect(args.substr(0,prefix),out.target))return false;
    const auto t=args.substr(prefix+1);if(t.empty()||t.size()>20||t.front()<'1'||t.front()>'9')return false;
    for(char c:t)if(c<'0'||c>'9')return false;
    const auto r=std::from_chars(t.data(),t.data()+t.size(),out.deadline);
    return r.ec==std::errc{}&&r.ptr==t.data()+t.size()&&out.deadline>0;
}
inline bool ElbowRouteMatches(const KinectActiveRoute& r,const KinectSelectionCommand& req){
    return r.slot&&r.slot==req.slot&&std::string_view(r.epoch.data(),r.epoch.size())==req.epoch;
}
class ElbowPreviewLease {
public:
    static constexpr uint64_t DurationMs=15000,CommandMs=1000;
    enum class Reply{Accepted,Stale,Busy,Refused,Replay,Cancelled};
    Reply Start(const KinectActiveRoute& route,const ElbowPreviewCommand& req,uint64_t now,bool eligible) {
        Observe(route,now,eligible);
        if(!KinectOpaqueHex(req.target.nonce,16)||!ElbowRouteMatches(route,req.target)||!now||req.deadline<=now||req.deadline-now>CommandMs||now>UINT64_MAX-DurationMs)return Reply::Stale;
        if(!(route==replayRoute_)){replayRoute_=route;recent_={};}
        Used* free=nullptr;
        for(auto& u:recent_){if(u.deadline<=now){u={};if(!free)free=&u;}else if(std::string_view(u.nonce.data(),u.nonce.size())==req.target.nonce)return Reply::Replay;}
        if(!free)return Reply::Busy;
        std::copy(req.target.nonce.begin(),req.target.nonce.end(),free->nonce.begin());free->deadline=req.deadline;
        if(!eligible)return Reply::Refused;
        if(until_)return Reply::Busy;
        owner_=route;std::copy(req.target.nonce.begin(),req.target.nonce.end(),ownerNonce_.begin());started_=last_=now;until_=now+DurationMs;return Reply::Accepted;
    }
    bool Observe(const KinectActiveRoute& route,uint64_t now,bool eligible){
        if(!until_)return false;
        if(!eligible||!(route==owner_)||!now||now<last_||now>=until_){Retire();return false;}
        last_=now;return true;
    }
    bool ObserveFrame(const KinectActiveRoute& route,uint64_t now,uint64_t sampleAt,bool eligible){
        if(!Observe(route,now,eligible))return false;
        // Do not filter an SDK frame already received before the explicit click.
        return sampleAt>started_&&sampleAt<=now;
    }
    Reply Cancel(const KinectActiveRoute& route,const KinectSelectionCommand& req){
        if(!KinectOpaqueHex(req.nonce,16)||!until_||!(route==owner_)||!ElbowRouteMatches(route,req)||std::string_view(ownerNonce_.data(),ownerNonce_.size())!=req.nonce)return Reply::Stale;
        Retire();return Reply::Cancelled;
    }
    void Retire(){owner_={};ownerNonce_={};started_=last_=until_=0;}
private:
    struct Used{std::array<char,16> nonce{};uint64_t deadline=0;};
    KinectActiveRoute owner_{},replayRoute_{};std::array<char,16> ownerNonce_{};std::array<Used,16> recent_{};uint64_t started_=0,last_=0,until_=0;
};
inline const char* ElbowPreviewReply(ElbowPreviewLease::Reply r){
    using R=ElbowPreviewLease::Reply;switch(r){case R::Accepted:return "ACCEPTED";case R::Busy:return "BUSY";case R::Refused:return "REFUSED";case R::Replay:return "REPLAY";case R::Cancelled:return "CANCELLED";default:return "STALE";}
}
}
