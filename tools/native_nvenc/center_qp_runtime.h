#pragma once
#include "h264_qp_preview.h"
#include "../../driver_vrfusion/src/gpu_geometry_sidecar.h"
#include <cmath>

namespace vrfusion_native::qp_preview {
inline bool SessionAllowed(bool h264,bool sdr,int bitrate,double fps,bool conflict) noexcept{
    return h264&&sdr&&bitrate>=5&&bitrate<=150&&std::isfinite(fps)&&fps>=1&&fps<=60&&!conflict;
}
inline bool BuildHeld(vrfusion_gpu_stream::geometry::Reader& reader,uint32_t pid,uint64_t generation,
                      uint32_t slot,LONG64 seq,LONG64 epoch,LONG64 qpc,bool ownsHeld,Map& output) noexcept {
    output.fill(0);
    if(!ownsHeld||pid==0||generation==0||slot>=vrfusion_gpu_stream::kSlots||seq<=0||epoch<=0||qpc<=0)return false;
    if(epoch&1)return true; // standby always neutral; no invented scene geometry
    vrfusion_gpu_stream::geometry::Frame g{};
    if(!reader.ReadHeld(pid,generation,slot,seq,epoch,qpc,ownsHeld,g))return false;
    const FrameKey frame{static_cast<uint64_t>(epoch),static_cast<uint64_t>(seq)};
    const Evidence verified{frame,{g.leftX2,g.leftY2},{g.rightX2,g.rightY2},g.shift,true};
    return Build(true,true,kWidth,kHeight,frame,verified,output);
}
}
