#pragma once
#include <algorithm>
#include <cmath>

namespace vrfusion {
struct KinectSdkSmoothingDecision {
    float amount;
    bool enabled;
    bool modeChanged;
};

// One instance per Kinect worker. A transition is observed only when a new
// frame is acquired. Initial startup has no previous motion baseline.
class KinectSdkSmoothing {
public:
    KinectSdkSmoothingDecision Observe(float requested) noexcept {
        const float amount = std::isfinite(requested) ? std::clamp(requested, 0.0f, 0.9f) : 0.35f;
        const bool enabled = amount > 0.0f;
        const bool changed = observed_ && enabled != enabled_;
        observed_ = true;
        enabled_ = enabled;
        return {amount, enabled, changed};
    }
private:
    bool observed_ = false;
    bool enabled_ = false;
};
}
