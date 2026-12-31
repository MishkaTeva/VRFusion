#pragma once
#include <cstdint>

namespace vrfusion {
// The actual virtual render frustum returned by GetProjectionRaw. This is
// NOT a measured physical lens centre or eye tracking. Keep geometry used
// by quality weighting tied to this same projection instead of guessing it.
struct RawProjection {float left,right,top,bottom;};
constexpr RawProjection kRawProjection{-1.0f,1.0f,-1.0f,1.0f};
constexpr bool SymmetricProjection(RawProjection p) noexcept {
    return p.left<0&&p.right>0&&p.top<0&&p.bottom>0&&
        p.left==-p.right&&p.top==-p.bottom;
}
struct ProjectionCenter2 {int32_t x2=0,y2=0;};
constexpr ProjectionCenter2 VirtualProjectionCenter2(RawProjection p,int32_t eyeWidth,int32_t height) noexcept {
    // The symmetric projection's origin is the centre of its actual source
    // rectangle. Twice the pixel-edge coordinate is exact even for odd sizes.
    return SymmetricProjection(p)&&eyeWidth>0&&height>0?ProjectionCenter2{eyeWidth,height}:ProjectionCenter2{};
}
} // namespace vrfusion
