#pragma once

// A1/D1 offline rotational ray-space math. No renderer, MediaCodec,
// SurfaceTexture, GPU shader, depth, translation, lens coefficients, IPD,
// pose submission, clock synchronization, or physical latency claim.
// OpenVR local convention: +X right, +Y up, -Z forward. GetProjectionRaw
// uses top=-1,bottom=+1 (vertical tangent is image-down), so ray y=-tangentY.
// All coordinates are per-eye. Never sample outside that logical source eye.
#include "coordinate_frames.h"
#include <cmath>
#include <cstdint>
#include <optional>

namespace vrfusion::rotational_timewarp_preview {
enum class Eye { Left, Right };
enum class Color { Unknown, Sdr, Hdr10, Hlg, Hdr10Plus, DolbyVision };
enum class SourceOrientation { Unknown, UprightUnflipped, Flipped };
enum class Provenance { Unknown, Synthetic, MatchedSoftwareReceipt };
struct RayReference {}; // externally established SAME orientation reference
struct RayView {};      // local virtual headset ray basis, not body gyro
using Orientation=coordinates::TaggedQuat<RayReference,RayView>;
using Delta=coordinates::TaggedQuat<RayView,RayView>;
template<Eye E> struct Uv {double u=0,v=0;};
template<Eye E> struct Tangents {double left=-1,right=1,top=-1,bottom=1;};
struct Scope {
    uint64_t session=0,epoch=0,basis=0,projection=0,generation=0;
    Provenance provenance=Provenance::Unknown;
    bool Valid() const noexcept {
        return session!=0&&epoch!=0&&basis!=0&&projection!=0&&generation!=0&&
            (provenance==Provenance::Synthetic||provenance==Provenance::MatchedSoftwareReceipt);
    }
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&epoch==b.epoch&&basis==b.basis&&
            projection==b.projection&&generation==b.generation&&provenance==b.provenance;
    }
};
struct Frame {
    Scope scope{};
    uint64_t frameId=0,renderedPoseSeq=0,renderedAtUs=0;
    uint32_t sbsWidth=0,height=0;
    Color color=Color::Unknown;
    SourceOrientation orientation=SourceOrientation::Unknown;
    bool renderValid=false,undistortedRaySpace=false,rotationalOnly=false;
};
struct RenderedPose {
    Scope scope{};
    uint64_t frameId=0,poseSeq=0,atUs=0;
    std::optional<Orientation> orientation;
};
struct CurrentPose {
    Scope scope{};
    uint64_t poseSeq=0,atUs=0;
    std::optional<Orientation> orientation;
};
struct Request {
    bool explicitOptIn=false;
    // Independently verified currently selected scope. Matching stale
    // rendered/current receipts are insufficient after a session transition.
    Scope selected{};
    Frame frame{};
    RenderedPose rendered{};
    CurrentPose current{};
    // Current output intent is independent of queued rendered-frame metadata.
    Color outputColor=Color::Unknown;
    SourceOrientation outputOrientation=SourceOrientation::Unknown;
    bool outputUndistortedRaySpace=false;
    uint64_t nowUs=0; // same monotonic clock as all timestamps
    Tangents<Eye::Left> left{};
    Tangents<Eye::Right> right{};
    double guardInsetPx=0; // additional source inset beyond half-texel footprint
};
enum class Status { Bypass,Unknown,Warped,GuardBand,Outside,Behind };
template<Eye E> struct Mapping {
    Status status=Status::Unknown;
    // Populated only for Bypass identity or a safe same-eye Warped source.
    // Other classifications MUST NOT sample or clamp into the source eye.
    std::optional<Uv<E>> source;
};
inline constexpr uint32_t kEyeWidth=1080,kEyeHeight=1080;
inline constexpr uint64_t kMaxFrameAgeUs=100000,kMaxRenderPoseAgeUs=100000,
    kMaxCurrentAgeUs=30000;
inline constexpr double kPi=3.14159265358979323846;
inline constexpr double kMaxDeltaRad=15.0*kPi/180.0; // conservative hypothesis
inline constexpr double kMaxTangent=4.0,kMinSpan=0.25,kMaxGuardInsetPx=64.0;

namespace detail {
template<class Q> inline bool Unit(const Q& q) noexcept {
    const double n=std::hypot(std::hypot(q.w(),q.x()),std::hypot(q.y(),q.z()));
    return std::isfinite(n)&&std::abs(n-1.0)<=1e-9;
}
inline double Angle(const Delta& d) noexcept {
    return 2.0*std::atan2(std::hypot(d.x(),d.y(),d.z()),std::abs(d.w()));
}
template<Eye E> inline bool ValidTangents(Tangents<E> t) noexcept {
    return std::isfinite(t.left)&&std::isfinite(t.right)&&
        std::isfinite(t.top)&&std::isfinite(t.bottom)&&
        t.left>=-kMaxTangent&&t.right<=kMaxTangent&&t.top>=-kMaxTangent&&
        t.bottom<=kMaxTangent&&t.left<0&&t.right>0&&t.top<0&&t.bottom>0&&
        t.right-t.left>=kMinSpan&&t.bottom-t.top>=kMinSpan;
}
inline std::optional<Delta> Validate(const Request& r) noexcept {
    const auto& f=r.frame;const auto& rendered=r.rendered;const auto& current=r.current;
    if(!r.selected.Valid()||!(f.scope==r.selected)||!(rendered.scope==r.selected)||
       !(current.scope==r.selected)||f.frameId==0||f.frameId!=rendered.frameId||
       f.renderedPoseSeq==0||f.renderedPoseSeq!=rendered.poseSeq||
       current.poseSeq<rendered.poseSeq||!f.renderValid||
       !f.undistortedRaySpace||!f.rotationalOnly||f.color!=Color::Sdr||
       f.orientation!=SourceOrientation::UprightUnflipped||
       r.outputColor!=Color::Sdr||
       r.outputOrientation!=SourceOrientation::UprightUnflipped||
       !r.outputUndistortedRaySpace||
       f.sbsWidth!=2*kEyeWidth||f.height!=kEyeHeight||
       !rendered.orientation||!current.orientation||
       !Unit(*rendered.orientation)||!Unit(*current.orientation)||
       rendered.atUs>f.renderedAtUs||f.renderedAtUs>r.nowUs||
       current.atUs>r.nowUs||current.atUs<rendered.atUs||
       r.nowUs-f.renderedAtUs>=kMaxFrameAgeUs||
       f.renderedAtUs-rendered.atUs>=kMaxRenderPoseAgeUs||
       r.nowUs-rendered.atUs>=kMaxRenderPoseAgeUs||
       r.nowUs-current.atUs>=kMaxCurrentAgeUs||
       !ValidTangents(r.left)||!ValidTangents(r.right)||
       !std::isfinite(r.guardInsetPx)||r.guardInsetPx<0||
       r.guardInsetPx>kMaxGuardInsetPx)return std::nullopt;
    // q maps view-local rays to a common reference. For inverse sampling,
    // map the *current output* ray to reference, then into rendered view:
    // ray_rendered = inverse(q_rendered) * q_current * ray_current.
    const auto delta=rendered.orientation->Inverse().Compose(*current.orientation);
    if(!delta)return std::nullopt;
    const double angle=Angle(*delta);
    if(!std::isfinite(angle)||angle>kMaxDeltaRad)return std::nullopt;
    if(current.poseSeq==rendered.poseSeq){
        if(current.atUs!=rendered.atUs||angle>1e-12)return std::nullopt;
    }else if(current.atUs<=rendered.atUs)return std::nullopt;
    return delta;
}
} // namespace detail

// Pure per-ray evaluation requires the current request receipts every time;
// there is no cached plan that can be reused after a scope/pose transition.
// One projection per eye describes BOTH rendered and destination tangent
// geometry; no overscan is asserted/invented. GuardBand denotes the unsafe
// source sampling margin, not extra captured pixels.
template<Eye E> inline Mapping<E> Map(const Request& r,Uv<E> output) noexcept {
    if(!std::isfinite(output.u)||!std::isfinite(output.v)||
       output.u<0||output.u>1||output.v<0||output.v>1)return {};
    if(!r.explicitOptIn)return {Status::Bypass,output}; // exact identity, no math
    const auto delta=detail::Validate(r);
    if(!delta)return {};
    if(detail::Angle(*delta)<=1e-12)return {Status::Bypass,output};
    const auto t=[&]{
        if constexpr(E==Eye::Left)return r.left;
        else return r.right;
    }();
    const double tx=t.left+(t.right-t.left)*output.u;
    const double ty=t.top+(t.bottom-t.top)*output.v;
    const auto ray=delta->Rotate(coordinates::TaggedVec3<RayView,coordinates::UnitDirection>{
        tx,-ty,-1.0});
    if(!coordinates::IsFinite(ray))return {};
    // Rays grazing/behind the source plane are not valid inverse samples.
    if(ray.z>=-1e-9)return {Status::Behind,std::nullopt};
    const double srcX=ray.x/(-ray.z),srcY=-ray.y/(-ray.z);
    const Uv<E> uv{(srcX-t.left)/(t.right-t.left),(srcY-t.top)/(t.bottom-t.top)};
    if(!std::isfinite(uv.u)||!std::isfinite(uv.v))return {};
    if(uv.u<0||uv.u>1||uv.v<0||uv.v>1)return {Status::Outside,std::nullopt};
    const double marginX=(0.5+r.guardInsetPx)/kEyeWidth;
    const double marginY=(0.5+r.guardInsetPx)/kEyeHeight;
    if(uv.u<marginX||uv.u>1.0-marginX||uv.v<marginY||uv.v>1.0-marginY)
        return {Status::GuardBand,std::nullopt};
    return {Status::Warped,uv};
}
} // namespace vrfusion::rotational_timewarp_preview
