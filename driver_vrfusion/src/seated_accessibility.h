#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion {

// E2: Opt-in seated accessibility virtual height & lean offset.
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Strictly separate from measured physical floor plane, radarSkeleton,
// and Chaperone boundary. Never persists or alters floor calibration.
// Bounds ([-0.55, +0.25] m height, [-25, +25] deg pitch lean) are hypotheses.

struct SeatedAccessInput {
    bool enabled = false;
    bool resetNeutral = false;
    uint64_t timestampMs = 0;
    double heightAxis = 0.0; // [-1, +1] vertical rate request (negative = crouch).
    double leanAxis = 0.0;   // [-1, +1] forward/back pitch lean rate request.
};

struct SeatedAccessOffset {
    double virtualHeightMeters = 0.0; // Add to virtual view ONLY (not floor/radar!).
    double virtualLeanDeg = 0.0;      // Forward (+)/back (-) virtual pitch lean.
    bool active = false;
};

class SeatedAccessibility {
public:
    static constexpr double kMinHeightM = -0.55;
    static constexpr double kMaxHeightM = 0.25;
    static constexpr double kHeightSpeedMS = 0.60;
    static constexpr double kMaxLeanDeg = 25.0;
    static constexpr double kLeanSpeedDegS = 35.0;
    static constexpr uint64_t kMaxStepMs = 100;

    void Reset() noexcept {
        heightM_ = 0.0;
        leanDeg_ = 0.0;
        hasTimestamp_ = false;
        previousAxesValid_ = false;
        lastTimestampMs_ = 0;
    }

    SeatedAccessOffset Update(const SeatedAccessInput& in) noexcept {
        if (!in.enabled || in.resetNeutral) {
            Reset();
            return {};
        }
        if (hasTimestamp_ && in.timestampMs < lastTimestampMs_) {
            Reset();
            return {};
        }
        double dtSec = 0.0;
        if (previousAxesValid_) {
            const uint64_t dtMs = (std::min)(in.timestampMs - lastTimestampMs_, kMaxStepMs);
            dtSec = static_cast<double>(dtMs) / 1000.0;
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;
        // Keep checking clock order, but integrate only between valid samples.
        previousAxesValid_ = std::isfinite(in.heightAxis) && std::isfinite(in.leanAxis);
        if (!previousAxesValid_) return Current();

        // Deadzone guarantees exact zero drift when inputs sit idle near center.
        const double hAxis = (std::fabs(in.heightAxis) >= 0.08) ? std::clamp(in.heightAxis, -1.0, 1.0) : 0.0;
        const double lAxis = (std::fabs(in.leanAxis) >= 0.08) ? std::clamp(in.leanAxis, -1.0, 1.0) : 0.0;

        heightM_ = std::clamp(heightM_ + hAxis * kHeightSpeedMS * dtSec, kMinHeightM, kMaxHeightM);
        leanDeg_ = std::clamp(leanDeg_ + lAxis * kLeanSpeedDegS * dtSec, -kMaxLeanDeg, kMaxLeanDeg);
        return Current();
    }

    SeatedAccessOffset Current() const noexcept {
        return {heightM_, leanDeg_, (heightM_ != 0.0 || leanDeg_ != 0.0)};
    }

private:
    double heightM_ = 0.0;
    double leanDeg_ = 0.0;
    bool hasTimestamp_ = false;
    bool previousAxesValid_ = false;
    uint64_t lastTimestampMs_ = 0;
};

} // namespace vrfusion
