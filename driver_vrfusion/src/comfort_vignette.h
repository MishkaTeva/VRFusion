#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion {

// H5: Optional comfort vignette alpha controller (default OFF).
//
// Standalone pure C++17 header: zero heap, zero OpenVR/GLES deps.
// Safety invariants:
//   - Strictly opt-in (enabled == false forces alpha = 0).
//   - Max alpha is clamped <= 0.65 so safety overlays & alerts are NEVER hidden.
//   - Smoothly eases in/out within ~120 ms attack / ~180 ms release (hypotheses).
//   - Non-finite inputs or clock rollback immediately decay/reset safely to 0.

struct ComfortVignetteInput {
    bool enabled = false;
    uint64_t timestampMs = 0;
    float stickTurnRateNorm = 0.0f; // [0..1] normalized angular stick turn magnitude.
    bool trackingLost = false;
    bool reconnecting = false;
    float configuredStrength = 0.55f; // User cap, clamped to [0, kMaxSafeAlpha].
};

struct ComfortVignetteOutput {
    float alpha = 0.0f;
    float innerRadius = 1.0f; // 1.0 = fully open, smaller = stronger tunnel.
    bool active = false;
    bool preservesSafetyAlerts = true;
};

class ComfortVignettePolicy {
public:
    static constexpr float kMaxSafeAlpha = 0.65f;
    static constexpr float kAttackTimeMs = 120.0f;
    static constexpr float kReleaseTimeMs = 180.0f;
    static constexpr uint64_t kMaxStepMs = 100;
    static constexpr uint64_t kMaxGapMs = 1000;

    void Reset() noexcept {
        alpha_ = 0.0f;
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
    }

    ComfortVignetteOutput Update(const ComfortVignetteInput& in) noexcept {
        if (!in.enabled) {
            Reset();
            return {};
        }
        if (!std::isfinite(in.stickTurnRateNorm) || !std::isfinite(in.configuredStrength)) {
            Reset();
            return {};
        }
        if (hasTimestamp_ && in.timestampMs < lastTimestampMs_) {
            Reset();
            return {};
        }

        // Duplicate timestamps must stay immutable: never snap an active vignette to 0.
        if (hasTimestamp_ && in.timestampMs == lastTimestampMs_) {
            return Current();
        }
        uint64_t dtMs = 0;
        if (hasTimestamp_) {
            const uint64_t rawDt = in.timestampMs - lastTimestampMs_;
            if (rawDt > kMaxGapMs && !in.trackingLost && !in.reconnecting) {
                alpha_ = 0.0f;
            }
            dtMs = (std::min)(rawDt, kMaxStepMs);
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;

        const float cap = std::clamp(in.configuredStrength, 0.0f, kMaxSafeAlpha);
        const float turnNorm = std::clamp(std::fabs(in.stickTurnRateNorm), 0.0f, 1.0f);
        float target = turnNorm * cap;
        if (in.trackingLost || in.reconnecting) {
            target = (std::max)(target, cap);
        }

        if (dtMs > 0) {
            if (target > alpha_) {
                const float step = (static_cast<float>(dtMs) / kAttackTimeMs) * kMaxSafeAlpha;
                alpha_ = (std::min)(target, alpha_ + step);
            } else if (target < alpha_) {
                const float step = (static_cast<float>(dtMs) / kReleaseTimeMs) * kMaxSafeAlpha;
                alpha_ = (std::max)(target, alpha_ - step);
            }
        }

        alpha_ = std::clamp(alpha_, 0.0f, kMaxSafeAlpha);
        return Current();
    }

    ComfortVignetteOutput Current() const noexcept {
        const float inner = 1.0f - (alpha_ / kMaxSafeAlpha) * 0.42f;
        return {alpha_, inner, alpha_ > 0.005f, true};
    }

private:
    float alpha_ = 0.0f;
    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
};

} // namespace vrfusion
