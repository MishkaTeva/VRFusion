#pragma once
#include <algorithm>
#include <cmath>

namespace vrfusion_fbt {

// T2: Opt-in clavicle-protraction & chest pitch guard (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Not wired into driver_vrfusion.cpp; default is disabled (opt-in).
// Thresholds (8 deg default / 10 deg hard cap, armFwdDot > 0.5) are hypotheses
// pending B5 replay and real VRChat mirror verification (J4).
//
// Coordinate contract:
//   - All inputs MUST be unmirrored right-handed room coordinates (OpenVR
//     conventions: +X right = rShoulder - lShoulder, +Y up, -Z forward).
//   - Because mirror reflection flips handedness, callers apply optional X
//     mirroring only AFTER this guard evaluates in the unmirrored room.
//   - Rotation around +right by +theta tilts +up toward +Z (backward),
//     removing false anterior chest pitch caused by bilateral arm reach /
//     scapular protraction without suppressing real torso bows where the
//     spine->head line pitches forward together with spine->shoulderCenter.

struct ChestVec3d {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

struct ChestPitchInput {
    bool enabled = false;           // Opt-in; false preserves raw shoulderUp exactly.
    bool armsTracked = false;       // True only when both shoulders & elbows are reliably tracked.
    bool headTracked = false;       // True only when head & spine are reliably tracked.
    ChestVec3d spine{};
    ChestVec3d shoulderCenter{};
    ChestVec3d leftShoulder{};
    ChestVec3d rightShoulder{};
    ChestVec3d leftElbow{};
    ChestVec3d rightElbow{};
    ChestVec3d head{};
    double maxCorrectionRad = 8.0 * 3.14159265358979323846 / 180.0; // Clamped to [0, 10 deg].
    double armFwdThreshold = 0.5;   // Clamped to [0.25, 0.95].
};

struct ChestPitchResult {
    ChestVec3d shoulderUp{};
    double correctionRad = 0.0;     // Non-negative backward pitch correction applied [0, 10 deg].
    double armForwardMin = 0.0;     // min(lArmFwd, rArmFwd) when evaluated, else 0.
    double rawPitchRelHeadRad = 0.0;// Anterior pitch of spine->shCenter vs spine->head.
    bool applied = false;
};

namespace detail {
inline bool IsFinite(ChestVec3d v) noexcept {
    return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
}
inline ChestVec3d Sub(ChestVec3d a, ChestVec3d b) noexcept {
    return {a.x - b.x, a.y - b.y, a.z - b.z};
}
inline double Dot(ChestVec3d a, ChestVec3d b) noexcept {
    return a.x * b.x + a.y * b.y + a.z * b.z;
}
inline ChestVec3d Cross(ChestVec3d a, ChestVec3d b) noexcept {
    return {
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    };
}
inline double Norm(ChestVec3d v) noexcept {
    return std::hypot(std::hypot(v.x, v.y), v.z);
}
inline bool Normalize(ChestVec3d v, ChestVec3d& out, double minLen = 1e-4) noexcept {
    const double n = Norm(v);
    if (!std::isfinite(n) || n < minLen) return false;
    out = {v.x / n, v.y / n, v.z / n};
    return IsFinite(out);
}
// Rodrigues rotation around a unit axis.
inline ChestVec3d RotateAroundUnit(ChestVec3d v, ChestVec3d k, double angleRad) noexcept {
    const double c = std::cos(angleRad);
    const double s = std::sin(angleRad);
    const ChestVec3d kxv = Cross(k, v);
    const double kdv = Dot(k, v);
    const double oneMinusC = 1.0 - c;
    return {
        v.x * c + kxv.x * s + k.x * kdv * oneMinusC,
        v.y * c + kxv.y * s + k.y * kdv * oneMinusC,
        v.z * c + kxv.z * s + k.z * kdv * oneMinusC,
    };
}
} // namespace detail

inline ChestPitchResult EvaluateChestPitchGuard(const ChestPitchInput& in) noexcept {
    constexpr double kPi = 3.14159265358979323846;
    constexpr double kHardCapRad = 10.0 * kPi / 180.0;
    constexpr double kMinShoulderWidthXZ = 0.14;

    const ChestVec3d rawUp = detail::Sub(in.shoulderCenter, in.spine);
    ChestPitchResult out{};
    out.shoulderUp = rawUp;

    if (!in.enabled || !in.armsTracked || !in.headTracked) return out;
    if (!detail::IsFinite(in.spine) || !detail::IsFinite(in.shoulderCenter) ||
        !detail::IsFinite(in.leftShoulder) || !detail::IsFinite(in.rightShoulder) ||
        !detail::IsFinite(in.leftElbow) || !detail::IsFinite(in.rightElbow) ||
        !detail::IsFinite(in.head)) {
        return out;
    }

    const double rawUpLen = detail::Norm(rawUp);
    ChestVec3d rawUpUnit{};
    if (!std::isfinite(rawUpLen) || !detail::Normalize(rawUp, rawUpUnit)) return out;

    const ChestVec3d rawRight = detail::Sub(in.rightShoulder, in.leftShoulder);
    const double shWidthXZ = std::hypot(rawRight.x, rawRight.z);
    ChestVec3d rightUnit{};
    if (!std::isfinite(shWidthXZ) || shWidthXZ <= kMinShoulderWidthXZ ||
        !detail::Normalize(rawRight, rightUnit)) {
        return out;
    }

    ChestVec3d headUpUnit{};
    if (!detail::Normalize(detail::Sub(in.head, in.spine), headUpUnit)) return out;

    // Build sagittal forward axis orthogonal to the unprotracted spine->head line
    // and shoulder right (OpenVR: +Y x +X = -Z forward). Evaluating arm reach in
    // this basis prevents protraction tilt in shoulderCenter from biasing armFwd.
    ChestVec3d sagFwdUnit{};
    if (!detail::Normalize(detail::Cross(headUpUnit, rightUnit), sagFwdUnit)) return out;

    ChestVec3d leftUpperUnit{}, rightUpperUnit{};
    if (!detail::Normalize(detail::Sub(in.leftElbow, in.leftShoulder), leftUpperUnit) ||
        !detail::Normalize(detail::Sub(in.rightElbow, in.rightShoulder), rightUpperUnit)) {
        return out;
    }

    const double maxCap = std::isfinite(in.maxCorrectionRad)
        ? std::clamp(in.maxCorrectionRad, 0.0, kHardCapRad)
        : (8.0 * kPi / 180.0);
    const double threshold = std::isfinite(in.armFwdThreshold)
        ? std::clamp(in.armFwdThreshold, 0.25, 0.95)
        : 0.5;
    if (maxCap <= 0.0) return out;

    const double leftFwd = detail::Dot(leftUpperUnit, sagFwdUnit);
    const double rightFwd = detail::Dot(rightUpperUnit, sagFwdUnit);
    const double armFwdMin = (std::min)(leftFwd, rightFwd);
    out.armForwardMin = armFwdMin;
    if (!std::isfinite(armFwdMin) || armFwdMin <= threshold) return out;

    const double rawProjUp = detail::Dot(rawUpUnit, headUpUnit);
    const double rawProjFwd = detail::Dot(rawUpUnit, sagFwdUnit);
    const double relPitch = std::atan2(rawProjFwd, rawProjUp);
    out.rawPitchRelHeadRad = relPitch;

    // Correct only anterior protraction ahead of spine->head; never tilt forward.
    if (!std::isfinite(relPitch) || relPitch <= 0.0) return out;

    const double excess = std::clamp((armFwdMin - threshold) / (1.0 - threshold), 0.0, 1.0);
    const double correction = std::clamp(excess * relPitch, 0.0, maxCap);
    if (!std::isfinite(correction) || correction <= 0.0) return out;

    // Re-orthogonalize rotation axis to rawUpUnit's plane using rightUnit.
    const ChestVec3d rotated = detail::RotateAroundUnit(rawUp, rightUnit, correction);
    if (!detail::IsFinite(rotated)) return out;

    out.shoulderUp = rotated;
    out.correctionRad = correction;
    out.applied = true;
    return out;
}

} // namespace vrfusion_fbt
