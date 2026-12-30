#pragma once

// R5 offline panel-coordinate and relative scanout timing reference. The
// display rotation transforms coordinates only; it cannot establish physical
// direction, active duration, photon time or a measured panel. No shader,
// rendering, actual timewarp, HDR path or driver state changes.
#include <cmath>
#include <cstdint>
#include <optional>

namespace vrfusion::scanout_skew_preview {
enum class Rotation { Unknown, Native, Clockwise90, Clockwise180, Clockwise270 };
enum class Direction { Unknown, TopToBottom, BottomToTop, LeftToRight, RightToLeft };
enum class Provenance { Unknown, Synthetic, DeclaredExternalMeasurement };
struct Scope {
    uint64_t session=0,panel=0,modeGeneration=0,projectionGeneration=0;
    bool Valid() const noexcept {return session!=0&&panel!=0&&modeGeneration!=0&&projectionGeneration!=0;}
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&panel==b.panel&&modeGeneration==b.modeGeneration&&projectionGeneration==b.projectionGeneration;
    }
};
struct Calibration {
    Scope scope{};
    Provenance provenance=Provenance::Unknown;
    Direction nativeDirection=Direction::Unknown;
    uint32_t nativeWidth=0,nativeHeight=0;
    uint64_t capturedMs=0,validUntilMs=0;
    double periodUs=0,activeUs=0,startOffsetUs=0,uncertaintyUs=0;
    bool revoked=false;
};
struct Request {
    bool explicitOptIn=false,allowSyntheticPreview=false;
    // Explicit caller gates; an offline A1 math model alone does not establish
    // actual rendered-pose provenance or a runtime renderer implementation.
    bool renderedRayReceiptValid=false,sdrRaySpace=false,alreadyFullFrameWarped=false;
    Scope selected{};
    Calibration calibration{};
    Rotation nativeToLogical=Rotation::Unknown; // clockwise normalized top-down coordinates
    uint32_t logicalWidth=0,logicalHeight=0;
    double selectedRefreshHz=0;
    uint64_t nowMs=0;
};
struct Uv {double u=0,v=0;};
enum class Status { Off,Unknown,Preview };
struct Result {
    Status status=Status::Unknown;
    std::optional<double> fraction;
    std::optional<double> relativeTimeUs;
    std::optional<double> suppliedUncertaintyUs;
    bool runtimeApplied=false,physicalScanoutVerified=false;
};
inline constexpr uint64_t kMaxReceiptLifetimeMs=30ull*24ull*60ull*60ull*1000ull;
inline bool ValidUv(Uv p) noexcept {
    return std::isfinite(p.u)&&std::isfinite(p.v)&&p.u>=0&&p.u<=1&&p.v>=0&&p.v<=1;
}
inline std::optional<Uv> NativeCoordinates(Rotation r,Uv logical) noexcept {
    if(!ValidUv(logical))return std::nullopt;
    switch(r){
        case Rotation::Native:return logical;
        case Rotation::Clockwise90:return Uv{logical.v,1.0-logical.u};
        case Rotation::Clockwise180:return Uv{1.0-logical.u,1.0-logical.v};
        case Rotation::Clockwise270:return Uv{1.0-logical.v,logical.u};
        default:return std::nullopt;
    }
}
inline Result Evaluate(const Request& r,Uv logical) noexcept {
    if(!r.explicitOptIn)return {Status::Off,std::nullopt,std::nullopt,std::nullopt,false,false};
    const auto& c=r.calibration;
    if(!r.renderedRayReceiptValid||!r.sdrRaySpace||r.alreadyFullFrameWarped||
       !r.selected.Valid()||!(c.scope==r.selected)||c.revoked||
       (c.provenance!=Provenance::DeclaredExternalMeasurement&&
        !(c.provenance==Provenance::Synthetic&&r.allowSyntheticPreview))||
       c.validUntilMs<=c.capturedMs||c.validUntilMs-c.capturedMs>kMaxReceiptLifetimeMs||
       r.nowMs<c.capturedMs||r.nowMs>=c.validUntilMs||
       c.nativeWidth==0||c.nativeWidth>8192||c.nativeHeight==0||c.nativeHeight>8192||
       !std::isfinite(r.selectedRefreshHz)||r.selectedRefreshHz<30||r.selectedRefreshHz>240||
       !std::isfinite(c.periodUs)||!std::isfinite(c.activeUs)||!std::isfinite(c.startOffsetUs)||
       !std::isfinite(c.uncertaintyUs)||c.periodUs<=0||c.activeUs<=0||c.startOffsetUs<0||
       c.activeUs>c.periodUs||c.startOffsetUs>c.periodUs-c.activeUs||
       c.uncertaintyUs<0||c.uncertaintyUs>c.activeUs*.5)return {};
    const double expected=1000000.0/r.selectedRefreshHz;
    if(std::abs(c.periodUs-expected)>expected*.01)return {};
    const bool swapped=r.nativeToLogical==Rotation::Clockwise90||r.nativeToLogical==Rotation::Clockwise270;
    if(r.logicalWidth!=(swapped?c.nativeHeight:c.nativeWidth)||
       r.logicalHeight!=(swapped?c.nativeWidth:c.nativeHeight))return {};
    const auto p=NativeCoordinates(r.nativeToLogical,logical);if(!p)return {};
    double f=0;
    switch(c.nativeDirection){
        case Direction::TopToBottom:f=p->v;break;
        case Direction::BottomToTop:f=1.0-p->v;break;
        case Direction::LeftToRight:f=p->u;break;
        case Direction::RightToLeft:f=1.0-p->u;break;
        default:return {};
    }
    const double t=c.startOffsetUs+f*c.activeUs;
    if(!std::isfinite(t)||t<0||t>c.periodUs)return {};
    return {Status::Preview,f,t,c.uncertaintyUs,false,false};
}
} // namespace vrfusion::scanout_skew_preview
