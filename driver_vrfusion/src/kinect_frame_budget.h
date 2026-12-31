#pragma once
#include <cstdint>

namespace vrfusion {

// G1: Kinect skeleton priority over optional depth/RGB preview (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NEVER throttles skeleton acquisition or pose updates. When skeleton frame
// processing exceeds the over-budget threshold (12 ms hypothesis), throttles
// optional auxiliary depth/RGB conversion: 30 Hz -> 15 Hz -> 10 Hz with hysteresis
// and cooldown so brief spikes do not flap and depth never drops to fake NO DEPTH.

enum class AuxiliaryRateTier : uint8_t {
    Full30Hz = 0, // Every frame (min interval 0 ms).
    Half15Hz = 1, // Min interval 66 ms (~15 Hz).
    Low10Hz = 2,  // Min interval 100 ms (~10 Hz).
};

struct KinectBudgetSnapshot {
    bool valid = false;
    AuxiliaryRateTier tier = AuxiliaryRateTier::Full30Hz;
    uint64_t sampledAtMs = 0;
};

class KinectFrameBudget {
public:
    static constexpr double kOverBudgetMs = 12.0;
    static constexpr double kRecoverBudgetMs = 8.0;
    static constexpr uint32_t kEnterConsecutive = 3;
    static constexpr uint32_t kRecoverConsecutive = 10;
    static constexpr uint64_t kEscalateCooldownMs = 1000;
    static constexpr uint64_t kRecoverCooldownMs = 2000;

    void Reset() noexcept {
        tier_ = AuxiliaryRateTier::Full30Hz;
        overStreak_ = 0;
        okStreak_ = 0;
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        lastTransitionMs_ = 0;
        hasTransition_ = false;
        lastAuxMs_ = 0;
        hasAux_ = false;
        hasClock_ = false;
        lastClockMs_ = 0;
        hasMeasuredWork_ = false;
    }

    // Observes one completed skeleton processing iteration duration.
    AuxiliaryRateTier ObserveSkeletonWorkMs(uint64_t nowMs, double workMs) noexcept {
        if (!ObserveClock(nowMs)) return tier_;
        if (hasTimestamp_ && nowMs == lastTimestampMs_) {
            return tier_; // Duplicate timestamp never advances streaks.
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = nowMs;
        if (!(workMs >= 0.0) || workMs > 10000.0) {
            InterruptSkeletonWork();
            return tier_; // Invalid work is not a consecutive valid iteration.
        }
        hasMeasuredWork_ = true;

        if (workMs > kOverBudgetMs) {
            if (overStreak_ < kEnterConsecutive) ++overStreak_;
            okStreak_ = 0;
            const bool ready = !hasTransition_ || (nowMs - lastTransitionMs_ >= kEscalateCooldownMs);
            if (overStreak_ >= kEnterConsecutive && ready && tier_ != AuxiliaryRateTier::Low10Hz) {
                tier_ = (tier_ == AuxiliaryRateTier::Full30Hz)
                    ? AuxiliaryRateTier::Half15Hz
                    : AuxiliaryRateTier::Low10Hz;
                overStreak_ = 0;
                lastTransitionMs_ = nowMs;
                hasTransition_ = true;
            }
        } else if (workMs <= kRecoverBudgetMs) {
            if (okStreak_ < kRecoverConsecutive) ++okStreak_;
            overStreak_ = 0;
            const bool ready = !hasTransition_ || (nowMs - lastTransitionMs_ >= kRecoverCooldownMs);
            if (okStreak_ >= kRecoverConsecutive && ready && tier_ != AuxiliaryRateTier::Full30Hz) {
                tier_ = (tier_ == AuxiliaryRateTier::Low10Hz)
                    ? AuxiliaryRateTier::Half15Hz
                    : AuxiliaryRateTier::Full30Hz;
                okStreak_ = 0;
                lastTransitionMs_ = nowMs;
                hasTransition_ = true;
            }
        } else {
            // Hysteresis band (8..12 ms): holds current tier cleanly.
            overStreak_ = 0;
            okStreak_ = 0;
        }
        return tier_;
    }

    // A failed/missing acquisition is not measured skeleton work. Break both
    // consecutive streaks, but keep the current auxiliary tier, cooldown,
    // timestamp fence and committed auxiliary spacing. Recovery requires
    // fresh consecutive completed iterations, not a series of fast failures.
    void InterruptSkeletonWork() noexcept {
        overStreak_ = 0;
        okStreak_ = 0;
        hasMeasuredWork_ = false;
    }

    uint64_t MinAuxIntervalMs() const noexcept {
        switch (tier_) {
            case AuxiliaryRateTier::Full30Hz: return 0;
            case AuxiliaryRateTier::Half15Hz: return 66;
            case AuxiliaryRateTier::Low10Hz: return 100;
        }
        return 0;
    }

    // Gate optional depth-preview / RGB conversion (never gates skeleton!).
    bool AllowAuxiliary(uint64_t nowMs, bool commit = true, bool skeletonPending = false) noexcept {
        if (!ObserveClock(nowMs) || skeletonPending) return false;
        const uint64_t minGap = MinAuxIntervalMs();
        if (minGap == 0) {
            if (commit) { lastAuxMs_ = nowMs; hasAux_ = true; }
            return true;
        }
        if (hasAux_ && (nowMs - lastAuxMs_) < minGap) {
            return false;
        }
        if (commit) { lastAuxMs_ = nowMs; hasAux_ = true; }
        return true;
    }

    AuxiliaryRateTier Tier() const noexcept { return tier_; }
    KinectBudgetSnapshot Snapshot() const noexcept {
        return {hasMeasuredWork_, tier_, lastTimestampMs_};
    }

private:
    // Both producer observations use the same local monotonic tick. Keep the
    // high-water mark, tier and committed spacing on regression; only a new
    // explicit sensor/run Reset may discard them. Skeleton work is not gated.
    bool ObserveClock(uint64_t nowMs) noexcept {
        if (hasClock_ && nowMs < lastClockMs_) {
            InterruptSkeletonWork();
            return false;
        }
        hasClock_ = true;
        lastClockMs_ = nowMs;
        return true;
    }

    AuxiliaryRateTier tier_ = AuxiliaryRateTier::Full30Hz;
    uint32_t overStreak_ = 0;
    uint32_t okStreak_ = 0;
    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    uint64_t lastTransitionMs_ = 0;
    bool hasTransition_ = false;
    uint64_t lastAuxMs_ = 0;
    bool hasAux_ = false;
    bool hasClock_ = false;
    uint64_t lastClockMs_ = 0;
    bool hasMeasuredWork_ = false;
};

} // namespace vrfusion
