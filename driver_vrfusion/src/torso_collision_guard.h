#pragma once
#include <algorithm>
#include <cmath>

namespace vrfusion_fbt {

// P1: Opt-in soft self-collision & crossed-arms guard (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Not wired into driver_vrfusion.cpp; default is disabled (opt-in).
// Parameters (0.80 * halfWidth capsule, 6 cm max push) are hypotheses pending
// B5 synthetic tests and real VRChat avatar checks (J4).
//
// Safety contracts:
//   - Confident measured joints are NEVER displaced (real chest/face touches
//     and intentional arm crossings stay exact).
//   - C1-continuous push-out vanishes smoothly with zero slope at the capsule
//     surface and is strictly bounded by maxPushMeters.
//   - Non-finite inputs, degenerate torso segments, or implausible shoulder
//     widths fail closed without mutating the joint.

struct GuardVec3d {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

struct TorsoCollisionInput {
    bool enabled = false;            // Opt-in; false preserves joint exactly.
    bool confidentMeasured = true;   // True => NEVER move joint.
    GuardVec3d joint{};
    GuardVec3d pelvis{};
    GuardVec3d shoulderCenter{};
    double shoulderWidthMeters = 0.0;// Must be finite in [0.22, 0.65].
    double capsuleScale = 0.80;      // Clamped to [0.50, 0.85] of half-width.
    double maxPushMeters = 0.06;     // Clamped to [0.0, 0.12].
    GuardVec3d outwardHint{};        // Optional fallback unit dir if joint sits on centerline.
    bool hasOutwardHint = false;
};

struct TorsoCollisionResult {
    GuardVec3d joint{};
    double penetrationMeters = 0.0;
    double pushMeters = 0.0;
    bool applied = false;
};

namespace collision_detail {
inline bool IsFinite(GuardVec3d v) noexcept {
    return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
}
inline GuardVec3d Add(GuardVec3d a, GuardVec3d b) noexcept {
    return {a.x + b.x, a.y + b.y, a.z + b.z};
}
inline GuardVec3d Sub(GuardVec3d a, GuardVec3d b) noexcept {
    return {a.x - b.x, a.y - b.y, a.z - b.z};
}
inline GuardVec3d Scale(GuardVec3d a, double s) noexcept {
    return {a.x * s, a.y * s, a.z * s};
}
inline double Dot(GuardVec3d a, GuardVec3d b) noexcept {
    return a.x * b.x + a.y * b.y + a.z * b.z;
}
inline double Norm(GuardVec3d v) noexcept {
    return std::hypot(std::hypot(v.x, v.y), v.z);
}
} // namespace collision_detail

inline TorsoCollisionResult EvaluateTorsoCollisionGuard(const TorsoCollisionInput& in) noexcept {
    TorsoCollisionResult out{};
    out.joint = in.joint;

    if (!in.enabled || in.confidentMeasured) return out;
    if (!collision_detail::IsFinite(in.joint) ||
        !collision_detail::IsFinite(in.pelvis) ||
        !collision_detail::IsFinite(in.shoulderCenter) ||
        !std::isfinite(in.shoulderWidthMeters)) {
        return out;
    }
    if (in.shoulderWidthMeters < 0.22 || in.shoulderWidthMeters > 0.65) return out;

    const double scale = std::isfinite(in.capsuleScale)
        ? std::clamp(in.capsuleScale, 0.50, 0.85)
        : 0.80;
    const double maxPush = std::isfinite(in.maxPushMeters)
        ? std::clamp(in.maxPushMeters, 0.0, 0.12)
        : 0.06;
    if (maxPush <= 0.0) return out;

    const double radius = std::clamp(0.5 * in.shoulderWidthMeters * scale, 0.06, 0.22);
    const GuardVec3d seg = collision_detail::Sub(in.shoulderCenter, in.pelvis);
    const double segLenSq = collision_detail::Dot(seg, seg);
    if (!std::isfinite(segLenSq) || segLenSq < 1e-4) return out;

    const double t = std::clamp(
        collision_detail::Dot(collision_detail::Sub(in.joint, in.pelvis), seg) / segLenSq,
        0.0, 1.0);
    const GuardVec3d closest = collision_detail::Add(in.pelvis, collision_detail::Scale(seg, t));
    const GuardVec3d delta = collision_detail::Sub(in.joint, closest);
    const double dist = collision_detail::Norm(delta);
    if (!std::isfinite(dist) || dist >= radius) return out;

    GuardVec3d dir{};
    if (dist >= 1e-4) {
        dir = collision_detail::Scale(delta, 1.0 / dist);
    } else if (in.hasOutwardHint && collision_detail::IsFinite(in.outwardHint)) {
        const double hLen = collision_detail::Norm(in.outwardHint);
        if (!std::isfinite(hLen) || hLen < 1e-4) return out;
        dir = collision_detail::Scale(in.outwardHint, 1.0 / hLen);
    } else {
        return out; // Ambiguous centerline without hint: fail closed.
    }

    const double penetration = radius - dist;
    const double u = std::clamp(penetration / radius, 0.0, 1.0);
    // Smoothstep u^2 * (3 - 2u) gives C1-continuous fade-in (zero value & zero slope at u=0).
    const double smooth = u * u * (3.0 - 2.0 * u);
    const double push = (std::min)(penetration, maxPush * smooth);
    const GuardVec3d corrected = collision_detail::Add(in.joint, collision_detail::Scale(dir, push));
    if (!collision_detail::IsFinite(corrected) || push <= 0.0) return out;

    out.joint = corrected;
    out.penetrationMeters = penetration;
    out.pushMeters = push;
    out.applied = true;
    return out;
}

} // namespace vrfusion_fbt
