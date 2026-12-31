#pragma once
#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>

namespace vrfusion {
// Actual IVRVirtualDisplay Present callback cadence, not rendered-pose,
// distinct rendered-frame FPS, display scanout, decoder output or network loss.
// Caller serializes access with the existing presenter mailbox mutex.
class PresentCadence {
public:
    static constexpr size_t Capacity=128, Minimum=8;
    static constexpr uint64_t MaxIntervalUs=500000, MaxWindowUs=2000000, MaxAgeUs=250000;
    struct Report {uint64_t count=0,totalUs=0,p50Us=0,p95Us=0,maxUs=0,repeated=0,jumped=0,reversed=0,ageUs=0;};
    void Clear() noexcept {epoch_=lastAt_=lastId_=0;head_=count_=0;}
    void Observe(uint64_t epoch,uint64_t now,uint64_t id,bool fullMetadata) noexcept {
        if(!epoch||!now||!id||!fullMetadata){Clear();return;}
        if(epoch!=epoch_||!lastAt_||now<=lastAt_||now-lastAt_>MaxIntervalUs){Clear();epoch_=epoch;lastAt_=now;lastId_=id;return;}
        const Kind kind=id==lastId_?Kind::Repeated:id<lastId_?Kind::Reversed:id-lastId_>1?Kind::Jumped:Kind::Consecutive;
        samples_[head_]={now-lastAt_,kind};head_=(head_+1)%Capacity;if(count_<Capacity)++count_;lastAt_=now;lastId_=id;
    }
    std::optional<Report> Read(uint64_t epoch,uint64_t now) const noexcept {
        if(!epoch||epoch!=epoch_||!lastAt_||now<lastAt_||now-lastAt_>MaxAgeUs)return std::nullopt;
        Report r{};r.ageUs=now-lastAt_;std::array<uint64_t,Capacity> values{};
        for(size_t i=0;i<count_;++i){const auto& e=samples_[(head_+Capacity-1-i)%Capacity];if(r.totalUs+e.us>MaxWindowUs)break;
            values[static_cast<size_t>(r.count++)]=e.us;r.totalUs+=e.us;
            if(e.kind==Kind::Repeated)++r.repeated;else if(e.kind==Kind::Jumped)++r.jumped;else if(e.kind==Kind::Reversed)++r.reversed;
        }
        if(r.count<Minimum)return std::nullopt;
        const size_t n=static_cast<size_t>(r.count);std::sort(values.begin(),values.begin()+n);
        r.p50Us=values[(n-1)*50/100];r.p95Us=values[(n-1)*95/100];r.maxUs=values[n-1];return r;
    }
    static std::string Format(const std::optional<Report>& r){
        if(!r)return "PRESENT_CADENCE_V1:UNKNOWN";
        const auto n=[](uint64_t v){return std::to_string(v);};
        return "PRESENT_CADENCE_V1:"+n(r->count)+","+n(r->totalUs)+","+n(r->p50Us)+","+n(r->p95Us)+","+n(r->maxUs)+","+n(r->repeated)+","+n(r->jumped)+","+n(r->reversed)+","+n(r->ageUs);
    }
private:
    enum class Kind:uint8_t{Consecutive,Repeated,Jumped,Reversed};
    struct Entry{uint64_t us=0;Kind kind=Kind::Consecutive;};
    std::array<Entry,Capacity> samples_{};size_t head_=0,count_=0;uint64_t epoch_=0,lastAt_=0,lastId_=0;
};
}
