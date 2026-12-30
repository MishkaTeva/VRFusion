#pragma once

// P4/S5 pure calibrated-reference direction estimate. Not a cable-turn
// estimator, live sensor reader, calibration procedure or safety boundary.
// The caller supplies independent, current evidence of an explicit calibration;
// no zero yaw, guessed camera origin or last-known pose is used as fallback.
#include "coordinate_frames.h"
#include <cmath>
#include <cstdint>
#include <optional>

namespace vrfusion::heading {
namespace c = coordinates;
using WorldPoint = c::TaggedPoint3<c::OpenVrWorld, c::Metres>;
using WorldToFloor = c::RigidTransform<c::FloorRoom, c::OpenVrWorld>;
using HmdToWorld = c::TaggedQuat<c::OpenVrWorld, c::HmdLocal>;

struct Scope {
    std::uint64_t session{}, kinect{}, calibration{}, floor{}, pose{};
    constexpr bool Valid() const noexcept {
        return session != 0 && kinect != 0 && calibration != 0 && floor != 0 && pose != 0;
    }
    constexpr bool operator==(const Scope& b) const noexcept {
        return session==b.session && kinect==b.kinect && calibration==b.calibration &&
               floor==b.floor && pose==b.pose;
    }
};

// All times use the same host monotonic receipt clock, not a sensor exposure
// clock or phone clock. Generations identify the exact calibrated room and
// current tracking lifetime; caller must advance on any relevant invalidation.
struct Current {
    Scope scope{};
    std::uint64_t observed_ms{};
    bool kinect_motion_stable = false;
    bool reference_current = false;
};
enum class Provenance { Unknown, ExplicitConfirmedMeasuredOriginAndFloor };
struct Reference {
    Scope scope{};
    Provenance provenance = Provenance::Unknown;
    std::uint64_t origin_observed_ms{}, floor_observed_ms{};
    std::optional<WorldPoint> kinect_origin;
    std::optional<WorldToFloor> world_to_floor;
};
enum class Quality { Missing, Measured, Held, Inferred, Frozen };
struct Pose {
    Scope scope{};
    Quality position_quality = Quality::Missing, orientation_quality = Quality::Missing;
    std::uint64_t position_observed_ms{}, orientation_observed_ms{};
    std::optional<WorldPoint> head;
    std::optional<HmdToWorld> hmd_to_world;
};

struct Arrow {
    // Unit 2-D direction on the HMD-heading-relative floor plane:
    // right positive = right; forward positive = ahead. No world north or UI
    // pixel mapping. A renderer may show an arrow only while a result exists.
    double right{}, forward{};
};
inline constexpr std::uint64_t kReferenceFreshMs=1000;
inline constexpr std::uint64_t kCurrentFreshMs=100;
inline constexpr std::uint64_t kPositionFreshMs=100;
inline constexpr std::uint64_t kOrientationFreshMs=50;
inline constexpr double kMinHorizontalForward=.25;
inline constexpr double kMinHorizontalTargetMetres=.10;
inline constexpr double kMaxTargetMetres=100.0;

inline constexpr bool Fresh(std::uint64_t stamp,std::uint64_t now,std::uint64_t limit) noexcept {
    return stamp != 0 && now >= stamp && now-stamp < limit;
}

// Each call recomputes from current evidence. Missing/moved/recentered,
// stale/future or mismatched generation evidence produces unknown. The
// independently supplied floor transform is a proper rigid rotation, not
// a mirrored room or guessed unlevelled camera transform.
inline std::optional<Arrow> TowardKinect(const Current& current,const Reference& reference,
                                       const Pose& pose,std::uint64_t now_ms) noexcept {
    if(!current.scope.Valid() || !(reference.scope==current.scope) || !(pose.scope==current.scope) ||
       !current.kinect_motion_stable || !current.reference_current ||
       reference.provenance!=Provenance::ExplicitConfirmedMeasuredOriginAndFloor ||
       pose.position_quality!=Quality::Measured || pose.orientation_quality!=Quality::Measured ||
       !Fresh(current.observed_ms,now_ms,kCurrentFreshMs) ||
       !Fresh(reference.origin_observed_ms,now_ms,kReferenceFreshMs) ||
       !Fresh(reference.floor_observed_ms,now_ms,kReferenceFreshMs) ||
       !Fresh(pose.position_observed_ms,now_ms,kPositionFreshMs) ||
       !Fresh(pose.orientation_observed_ms,now_ms,kOrientationFreshMs) ||
       !reference.kinect_origin || !reference.world_to_floor || !pose.head || !pose.hmd_to_world ||
       !c::IsFinite(*reference.kinect_origin) || !c::IsFinite(*pose.head)) return std::nullopt;

    // Transform the actual displacement: Point(origin)-Point(head) has the
    // same rotation and cancels translation. Computing the subtraction first
    // avoids a large calibrated translation destroying the short displacement.
    const auto world_delta=*reference.kinect_origin-*pose.head;
    if(!c::IsFinite(world_delta)) return std::nullopt;
    const auto distance=std::hypot(world_delta.x,world_delta.y,world_delta.z);
    if(!std::isfinite(distance) || distance>kMaxTargetMetres) return std::nullopt;
    const auto target=reference.world_to_floor->Vector(world_delta);
    // OpenVR HMD local forward is -Z. Translation never applies to vectors.
    const auto world_forward=pose.hmd_to_world->Rotate(c::TaggedVec3<c::HmdLocal,c::UnitDirection>{0,0,-1});
    const auto forward=reference.world_to_floor->Vector(world_forward);
    if(!c::IsFinite(target) || !c::IsFinite(forward)) return std::nullopt;

    const double t=std::hypot(target.x,target.z), f=std::hypot(forward.x,forward.z);
    if(!std::isfinite(t) || !std::isfinite(f) ||
       t<kMinHorizontalTargetMetres || f<kMinHorizontalForward) return std::nullopt;
    const double tx=target.x/t,tz=target.z/t,fx=forward.x/f,fz=forward.z/f;
    // right = horizontal forward cross floor up, so looking along -Z
    // yields +X right. Compute the arrow in that local horizontal basis.
    const Arrow arrow{-fz*tx+fx*tz,fx*tx+fz*tz};
    const double n=std::hypot(arrow.right,arrow.forward);
    if(!std::isfinite(n) || std::abs(n-1.)>1e-9) return std::nullopt;
    return arrow;
}

} // namespace vrfusion::heading
