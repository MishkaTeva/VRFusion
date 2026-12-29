#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion_diag {

// F2: Read-only Floor vs Gravity Discrepancy validator.
//
// Compares the estimated Kinect floor plane unit normal against the gravity
// reference direction (+Y up in normalized world frame). Never mutates saved
// floor calibration or HMD orientation.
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

inline FloorGravityReport CheckFloorVsGravity(const FloorGravityVec3& floorNormal,
                                              const FloorGravityVec3& imuUpRef,
                                              double warningDeg = 3.0,
                                              double criticalDeg = 8.0) noexcept {
    FloorGravityReport rep{};
    rep.mutatesSavedFloor = false;
    if (!FloorGravityFinite(floorNormal) || !FloorGravityFinite(imuUpRef) ||
        !std::isfinite(warningDeg) || !std::isfinite(criticalDeg) ||
        warningDeg <= 0.0 || criticalDeg <= warningDeg) {
        rep.status = FloorGravityStatus::InvalidInput;
        return rep;
    }
    const double nLen = std::sqrt(floorNormal.x * floorNormal.x +
                                  floorNormal.y * floorNormal.y +
                                  floorNormal.z * floorNormal.z);
    const double gLen = std::sqrt(imuUpRef.x * imuUpRef.x +
                                  imuUpRef.y * imuUpRef.y +
                                  imuUpRef.z * imuUpRef.z);
    if (!std::isfinite(nLen) || !std::isfinite(gLen) || nLen < 1e-4 || gLen < 1e-4) {
        rep.status = FloorGravityStatus::InvalidInput;
        return rep;
    }

    const double dot = (floorNormal.x * imuUpRef.x +
                        floorNormal.y * imuUpRef.y +
                        floorNormal.z * imuUpRef.z) / (nLen * gLen);
    if (!std::isfinite(dot)) {
        rep.status = FloorGravityStatus::InvalidInput;
        return rep;
    }
    // Note: intentionally NOT taking abs(dot), so an inverted/flipped floor normal
    // (~180 deg) triggers CriticalDiscrepancy instead of looking aligned!
    const double clamped = std::clamp(dot, -1.0, 1.0);
    constexpr double kRadToDeg = 57.2957795130823208768;
    rep.angleDeg = std::acos(clamped) * kRadToDeg;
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
