#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion_diag {

// F2: Read-only Floor vs Gravity Discrepancy validator.
//
// Compares the estimated Kinect floor plane normal against the gravity
// reference direction (+Y up in the same normalized world frame). Never mutates
// saved floor calibration or HMD orientation.
// Thresholds (3.0 deg warning, 8.0 deg reject) are engineering hypotheses.

struct FloorGravityVec3 {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

enum class FloorGravityStatus : uint8_t {
    Unknown = 0,
    Consistent,
    WarningSkew,
    CriticalDiscrepancy,
    InvalidInput
};

struct FloorGravityReport {
    FloorGravityStatus status = FloorGravityStatus::Unknown;
    double angleDeg = 0.0;
    bool mutatesSavedFloor = false; // Always false.
};

inline bool FloorGravityFinite(const FloorGravityVec3& v) noexcept {
    return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
}

inline bool FloorGravityNormalize(const FloorGravityVec3& v,
                                  FloorGravityVec3& unitOut) noexcept {
    if (!FloorGravityFinite(v)) {
        return false;
    }
    const double ax = std::fabs(v.x);
    const double ay = std::fabs(v.y);
    const double az = std::fabs(v.z);
    const double maxAbs = std::max(ax, std::max(ay, az));
    if (!(maxAbs > 0.0) || !std::isfinite(maxAbs)) {
        return false;
    }
    const double sx = v.x / maxAbs;
    const double sy = v.y / maxAbs;
    const double sz = v.z / maxAbs;
    const double uLen = std::sqrt(sx * sx + sy * sy + sz * sz);
    if (!std::isfinite(uLen) || !(uLen >= 1.0)) {
        return false;
    }
    // Preserve the 1e-4 minimum length floor without multiplying when maxAbs
    // is large (which would overflow for huge finite vectors like 1e308).
    if (maxAbs < 1e-4 && maxAbs * uLen < 1e-4) {
        return false;
    }
    unitOut.x = sx / uLen;
    unitOut.y = sy / uLen;
    unitOut.z = sz / uLen;
    return FloorGravityFinite(unitOut);
}

inline FloorGravityReport CheckFloorVsGravity(const FloorGravityVec3& floorNormal,
                                              const FloorGravityVec3& imuUpRef,
                                              double warningDeg = 3.0,
                                              double criticalDeg = 8.0) noexcept {
    FloorGravityReport rep{};
    rep.mutatesSavedFloor = false;
    if (!std::isfinite(warningDeg) || !std::isfinite(criticalDeg) ||
        warningDeg <= 0.0 || warningDeg >= 180.0 ||
        criticalDeg <= warningDeg || criticalDeg > 180.0) {
        rep.status = FloorGravityStatus::InvalidInput;
        return rep;
    }
    FloorGravityVec3 un{};
    FloorGravityVec3 ug{};
    if (!FloorGravityNormalize(floorNormal, un) ||
        !FloorGravityNormalize(imuUpRef, ug)) {
        rep.status = FloorGravityStatus::InvalidInput;
        return rep;
    }

    const double dot = un.x * ug.x + un.y * ug.y + un.z * ug.z;
    const double cx = un.y * ug.z - un.z * ug.y;
    const double cy = un.z * ug.x - un.x * ug.z;
    const double cz = un.x * ug.y - un.y * ug.x;
    const double crossLen = std::sqrt(cx * cx + cy * cy + cz * cz);
    if (!std::isfinite(dot) || !std::isfinite(crossLen)) {
        rep.status = FloorGravityStatus::InvalidInput;
        return rep;
    }
    // Intentionally use signed dot (NOT abs(dot)), so an inverted/flipped floor
    // normal (~180 deg) triggers CriticalDiscrepancy instead of looking aligned.
    // atan2(|u x g|, u . g) stays accurate both near 0 deg and near 180 deg.
    constexpr double kRadToDeg = 57.2957795130823208768;
    rep.angleDeg = std::atan2(crossLen, dot) * kRadToDeg;
    if (!std::isfinite(rep.angleDeg)) {
        rep.angleDeg = 0.0;
        rep.status = FloorGravityStatus::InvalidInput;
        return rep;
    }
    if (rep.angleDeg >= criticalDeg) {
        rep.status = FloorGravityStatus::CriticalDiscrepancy;
    } else if (rep.angleDeg >= warningDeg) {
        rep.status = FloorGravityStatus::WarningSkew;
    } else {
        rep.status = FloorGravityStatus::Consistent;
    }
    return rep;
}

} // namespace vrfusion_diag
