#pragma once
#include <array>
#include <cstddef>
#include <cstdint>
#include "../../driver_vrfusion/src/eye_shift_regions.h"

namespace vrfusion_native::qp_preview {

// A5/D5 offline H264 SDR candidate only. No NVENC call or runtime default.
// The current native stereo payload is exactly 2160x1080. Do not infer the
// HEVC CTB size, downscaled geometry, an optical centre or per-frame shift.
constexpr int kEye=1080,kWidth=2*kEye,kHeight=kEye,kMb=16;
constexpr int kColumns=(kWidth+kMb-1)/kMb,kRows=(kHeight+kMb-1)/kMb;
using Map=std::array<std::int8_t,static_cast<std::size_t>(kColumns*kRows)>;
static_assert(kColumns==135&&kRows==68&&Map{}.size()==9180);
struct FrameKey { std::uint64_t epoch=0,sequence=0; };
struct EyeCentre { int x2=0,y2=0; }; // twice source pixel-centre coordinates, eye local
struct Evidence {
    FrameKey frame{};
    EyeCentre left{},right{};
    int shift=0; // source pixels, outward for positive; already applied to image
    bool verified=false; // caller must bind geometry to this exact captured frame
};

constexpr bool Same(FrameKey a,FrameKey b) noexcept {
    return a.epoch!=0&&(a.epoch&1u)==0&&a.sequence!=0&&
        a.epoch==b.epoch&&a.sequence==b.sequence;
}
constexpr bool ValidCentre(EyeCentre c,int delta) noexcept {
    return c.x2>0&&c.x2<2*kEye&&c.y2>0&&c.y2<2*kHeight&&
        c.x2+2*delta>0&&c.x2+2*delta<2*kEye;
}

// Flat map on any stale/unknown input. Fixed illustrative deltas (-3,0,+2)
// are hypotheses, not a measured VBV/quality guarantee. The seam and blocks
// touching shifted black padding remain neutral. No geometry modification.
inline bool Build(bool optIn,bool h264SdrCbr,int width,int height,
                  FrameKey frame,const Evidence& evidence,Map& output) noexcept {
    output.fill(0);
    if(!optIn||!h264SdrCbr||width!=kWidth||height!=kHeight||
        !evidence.verified||!Same(frame,evidence.frame)||
        evidence.shift < -vrfusion::kMaxViewportShift||
        evidence.shift > vrfusion::kMaxViewportShift||
        !ValidCentre(evidence.left,-evidence.shift)||
        !ValidCentre(evidence.right,evidence.shift))return false;
    for(int eye=0;eye<2;++eye) {
        const auto r=vrfusion::ExactEyeShift(eye,kEye,evidence.shift);
        // Round both edges inward to whole blocks in the stereo image.
        // Padding and the block straddling the eye boundary stay neutral.
        const int first=(r.destinationX+kMb-1)/kMb;
        const int end=(r.destinationX+r.width)/kMb;
        const auto c=eye?evidence.right:evidence.left;
        const int centreX2=2*eye*kEye+c.x2+2*(eye?evidence.shift:-evidence.shift);
        std::array<int,kColumns> dxSquared{};
        for(int bx=first;bx<end;++bx) {
            const int dx=(2*bx+1)*kMb-centreX2;
            dxSquared[static_cast<std::size_t>(bx)]=dx*dx;
        }
        for(int by=0;by<kRows;++by) {
            const int y0=by*kMb,y1=(y0+kMb<kHeight?y0+kMb:kHeight);
            const int dy=y0+y1-c.y2;
            const int inner=540*540-dy*dy,outer=972*972-dy*dy;
            for(int bx=first;bx<end;++bx) {
                const int x2=dxSquared[static_cast<std::size_t>(bx)];
                output[static_cast<std::size_t>(by*kColumns+bx)]=
                    x2<=inner?-3:(x2>=outer?2:0);
            }
        }
    }
    return true;
}
} // namespace vrfusion_native::qp_preview
