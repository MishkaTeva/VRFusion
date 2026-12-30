#pragma once
#include "stereo_downscale_plan.h"
#include <functional>
#include <string>
#include <utility>

namespace vrfusion_native::downscale {

// The coordinator owns authentication, expiry and selection. Its nonblocking
// snapshot must return no ACK on disconnect, expiry or loss of the selected
// peer. A sessionRevision must never be reused across connections, even for
// the same endpoint. An address alone does not identify a phone.
struct DecoderAck {
    PeerGeometry peer{};
    uint64_t epoch=0;
    std::wstring host;
    int port=0;
};
struct Selection {
    Request request{};
    std::function<DecoderAck()> current;
};
enum class ScaleStage { Dispatch, Submit };

// One instance per encoder. Never fall back to a different size mid-stream.
// Only the epoch may advance, with a matching fresh receipt (black/wake).
class ScaleSession {
public:
    ScaleSession(Selection selection,Source source,Codec codec,double fps,
                 std::wstring host,int port,uint64_t epoch)
        : selection_(std::move(selection)),source_(source),host_(std::move(host)),port_(port) {
        const auto& r=selection_.request;
        // NVENC receives a rational with a denominator of 1000.
        if(!r.explicitOptIn||!selection_.current||host_.empty()||port_<=0||port_>65535||
           codec!=r.codec||fps!=r.fps||!std::isfinite(fps)||fps!=std::round(fps*1000.)/1000.)return;
        plan_=Observe(epoch);
        if(plan_.MatchesSource(source_))epoch_=epoch;
    }
    ScaleSession(const ScaleSession&)=delete;
    ScaleSession& operator=(const ScaleSession&)=delete;
    const Plan& Geometry()const noexcept{return plan_;}
    const Source& Input()const noexcept{return source_;}
    bool Valid()const noexcept{return epoch_!=0;}

    bool Current(uint64_t generation,uint64_t epoch) {
        if(!Valid())return false;
        const auto previous=epoch_;
        epoch_=0; // failure or an exception retires this encoder permanently
        if(generation!=source_.generation||epoch<previous||!Observe(epoch).MatchesSource(source_))return false;
        epoch_=epoch;
        return true;
    }
    bool CheckFrame(uint64_t generation,const FrameEvidence& evidence,ScaleStage stage,
                    bool mapped,bool inFlight) {
        if(inFlight||mapped!=(stage==ScaleStage::Submit)||!MatchesFrame(plan_,source_,evidence)){
            epoch_=0;
            return false;
        }
        return Current(generation,evidence.epoch);
    }
private:
    Plan Observe(uint64_t epoch)const {
        if(!epoch||epoch>static_cast<uint64_t>((std::numeric_limits<int64_t>::max)()))return {};
        const auto ack=selection_.current();
        if(ack.epoch!=epoch||ack.host!=host_||ack.port!=port_)return {};
        return MakePlan(selection_.request,source_,ack.peer);
    }
    const Selection selection_;
    const Source source_;
    const std::wstring host_;
    const int port_;
    Plan plan_{};
    uint64_t epoch_=0;
};
} // namespace vrfusion_native::downscale
