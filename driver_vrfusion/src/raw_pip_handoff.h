#pragma once
#include <cstdint>
#include <optional>
#include <string>

namespace vrfusion {
// L4: evidence only for the existing precomposited SDR RGBA phone pipe.
// This never proves encoded color, calibration, a separate camera plane,
// decoder presentation or screen visibility.
struct RawPipTag { uint64_t selection=0; bool copied=false; };
struct RawPipReport { bool copied=false; uint64_t ageMs=0; };
class RawPipHandoff {
    std::optional<RawPipTag> tag_;
    uint64_t epoch_=0;
    int64_t endUs_=0;
public:
    void Clear(){tag_.reset();epoch_=0;endUs_=0;}
    void Finish(std::optional<RawPipTag> tag,uint64_t epoch,uint64_t liveEpoch,uint64_t selection,
                bool ok,int64_t startedUs,int64_t endedUs){
        const bool regressed=endUs_>0&&endedUs<endUs_;
        Clear();
        if(regressed||!tag||!ok||(epoch&1)||epoch!=liveEpoch||(selection&7)!=4||tag->selection!=selection||
            startedUs<=0||endedUs<startedUs)return;
        tag_=tag;epoch_=epoch;endUs_=endedUs;
    }
    std::optional<RawPipReport> Read(uint64_t epoch,uint64_t selection,int64_t nowUs)const{
        if(!tag_||epoch!=epoch_||(epoch&1)||tag_->selection!=selection||(selection&7)!=4||
            nowUs<endUs_||nowUs-endUs_>=500000)return {};
        return RawPipReport{tag_->copied,static_cast<uint64_t>(nowUs-endUs_)/1000};
    }
};
inline std::string FormatRawPip(const RawPipReport& r){
    return std::string("1,")+(r.copied?"1,":"0,")+std::to_string(r.ageMs);
}
} // namespace vrfusion
