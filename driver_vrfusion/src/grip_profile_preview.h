#pragma once

// R2 optional virtual grip-profile geometry reference. Never changes an actual
// OpenVR controller, release event, velocity, input owner or tracked pose.
#include "coordinate_frames.h"
#include <cmath>
#include <cstdint>
#include <optional>
#include <type_traits>

namespace vrfusion::grip_profile_preview {
using namespace coordinates;
enum class Hand { Left, Right };
enum class Provenance { Unknown, Synthetic, OperatorDeclared };
struct PreviewReference {}; // explicit reference, not an OpenVR world submission
struct LeftHand {}; struct RightHand {}; struct LeftGrip {}; struct RightGrip {};
template<Hand H> using HandFrame=std::conditional_t<H==Hand::Left,LeftHand,RightHand>;
template<Hand H> using GripFrame=std::conditional_t<H==Hand::Left,LeftGrip,RightGrip>;
struct Scope {
    uint64_t session=0,epoch=0,route=0,owner=0,profileGeneration=0;
    Provenance provenance=Provenance::Unknown;
    bool Valid() const noexcept {
        return session!=0&&epoch!=0&&route!=0&&owner!=0&&profileGeneration!=0&&
            (provenance==Provenance::Synthetic||provenance==Provenance::OperatorDeclared);
    }
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&epoch==b.epoch&&route==b.route&&owner==b.owner&&
            profileGeneration==b.profileGeneration&&provenance==b.provenance;
    }
};
template<Hand H> struct Pose {
    Scope scope{};
    uint64_t sequence=0,atMs=0;
    bool measured=false;
    TaggedPoint3<PreviewReference,Metres> position{};
    std::optional<TaggedQuat<PreviewReference,HandFrame<H>>> orientation;
};
template<Hand H> struct Profile {
    Scope scope{};
    TaggedVec3<HandFrame<H>,Metres> localOffset{};
    std::optional<TaggedQuat<HandFrame<H>,GripFrame<H>>> localRotation;
};
enum class Status { Off,Unknown,Preview };
template<Hand H> struct Draft {
    Status status=Status::Unknown;
    bool runtimeApplied=false;
    // Absent for OFF/unknown: caller keeps its original pose byte-for-byte.
    std::optional<TaggedPoint3<PreviewReference,Metres>> position;
    std::optional<TaggedQuat<PreviewReference,GripFrame<H>>> orientation;
};
inline constexpr uint64_t kMaxPoseAgeMs=100;
inline constexpr double kMaxOffsetMetres=.15;
inline constexpr double kMaxAngleRad=0.523598775598298873; // 30° hypothesis.

template<Hand H> inline Draft<H> Evaluate(bool explicitOptIn, const Scope& selected,
        const Pose<H>& pose, const Profile<H>& profile, uint64_t nowMs) noexcept {
    if(!explicitOptIn)return {Status::Off,false,std::nullopt,std::nullopt};
    if(!selected.Valid()||!(pose.scope==selected)||!(profile.scope==selected)||
       !pose.measured||pose.sequence==0||pose.atMs>nowMs||
       nowMs-pose.atMs>=kMaxPoseAgeMs||!IsFinite(pose.position)||
       !pose.orientation||!profile.localRotation||!IsFinite(profile.localOffset))return {};
    const auto& q=*profile.localRotation;
    const double offset=std::hypot(profile.localOffset.x,profile.localOffset.y,profile.localOffset.z);
    const double angle=2*std::atan2(std::hypot(q.x(),q.y(),q.z()),std::abs(q.w()));
    if(!std::isfinite(offset)||offset>kMaxOffsetMetres||!std::isfinite(angle)||angle>kMaxAngleRad)return {};
    if(offset==0.0&&angle<=1e-12)return {Status::Off,false,std::nullopt,std::nullopt};
    const auto shift=pose.orientation->Rotate(profile.localOffset);
    const auto point=pose.position+shift;
    const auto rotation=pose.orientation->Compose(q);
    if(!IsFinite(point)||!rotation)return {};
    return {Status::Preview,false,point,rotation};
}
} // namespace vrfusion::grip_profile_preview
