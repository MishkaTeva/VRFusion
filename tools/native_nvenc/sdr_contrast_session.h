#pragma once

// Experimental native SDR contrast session contract. Evidence is created only
// by the real consumer from its current mapping/key/slot, never by CLI input.
#include "sdr_luma_contrast.h"
#include <cstdint>
#include <string_view>

namespace vrfusion_native::sdr_luma_contrast {
constexpr unsigned kMaxPreviewPercent=40;
constexpr double kPreviewMaxFps=60.0;
constexpr uint32_t kPreviewWidth=2160,kPreviewHeight=1080;
inline unsigned ParsePreviewPercent(std::wstring_view value) noexcept {
    if(value.empty()||value.size()>2||value.front()==L'0')return 0;
    unsigned n=0;
    for(auto c:value){if(c<L'0'||c>L'9')return 0;n=n*10+static_cast<unsigned>(c-L'0');}
    return n<=kMaxPreviewPercent?n:0;
}
inline bool PreviewAllowed(unsigned percent,Mode mode,double fps,bool incompatible) noexcept {
    return percent>0&&percent<=kMaxPreviewPercent&&IsSdr8BitMode(mode)&&
        std::isfinite(fps)&&fps>=1.0&&fps<=kPreviewMaxFps&&!incompatible;
}

struct FrameEvidence {
    uint64_t generation=0,epoch=0,currentEpoch=0,sequence=0,previous=0;
    bool owns=false,held=false,mapped=false,inFlight=false,fresh=false;
};
enum class Stage { Dispatch,Submit };
inline bool CurrentFrame(uint64_t expected,const FrameEvidence& evidence,Stage stage) noexcept {
    return expected!=0&&evidence.generation==expected&&evidence.epoch!=0&&
        evidence.epoch==evidence.currentEpoch&&evidence.sequence>evidence.previous&&
        evidence.owns&&evidence.held&&!evidence.inFlight&&evidence.fresh&&
        evidence.mapped==(stage==Stage::Submit);
}
inline FrameMeta MakeMeta(Mode mode,const FrameEvidence& e) noexcept {
    return {mode,kPreviewWidth,kPreviewHeight,kPreviewWidth*4,kExpectedRgba8Format,
        e.generation,e.sequence,!e.fresh,(e.epoch&1)!=0};
}
} // namespace vrfusion_native::sdr_luma_contrast
