#pragma once
#include <cstdint>

namespace vrfusion_native {

// Pure DXGI VRAM budget pressure policy (T3, VRFUSION_IDEAS.md).
//
// No Win32/DXGI calls, no heap, and no automatic mutation of render scale,
// codec, HDR, or network policy. This is strictly a probabilistic advisory signal:
//   - QueryInterface / API failure -> QueryStatus::Unavailable -> VramPressure::Unknown
//     (never reported as Normal/healthy).
//   - CurrentUsage tracks ONLY the calling process (e.g., consumer.cpp); most VRAM
//     belongs to VRChat/games. A small static Budget alone is NOT over-budget, so
//     we watch BOTH exact local usage ratio (> 94% enter / < 88% exit) AND exact
//     dynamic Budget shrink (>= 20% drop from the session baseline budget).
//   - Duplicate timestamps do NOT advance consecutive hysteresis streaks.
enum class VramQueryStatus : uint8_t {
    Ok = 0,
    Unavailable = 1,
    Invalid = 2,
};

enum class VramPressure : uint8_t {
    Unknown = 0,
    Normal = 1,
    Elevated = 2,
    High = 3,
    OverBudget = 4,
};

struct VramSample {
    uint64_t budgetBytes = 0;
    uint64_t currentUsageBytes = 0;
    uint64_t timestampMs = 0;
    VramQueryStatus status = VramQueryStatus::Unavailable;
    uint64_t epoch = 0;
};

struct VramAdvisory {
    VramPressure pressure = VramPressure::Unknown;
    bool suggestLowerRenderScale = false; // reversible advisory ONLY
    bool suppressAutoNetworkBlame = false; // J6 arbiter should not auto-blame Wi-Fi/TCP
    uint32_t usagePermille = 0;            // truncated display permille (capped at UINT32_MAX)
    uint32_t budgetShrinkPermille = 0;     // truncated display permille relative to baseline
};

class VramBudgetGuard {
public:
    static constexpr uint32_t kEnterHighPermille = 940;    // > 94.0% exact local usage
    static constexpr uint32_t kExitHighPermille = 880;     // < 88.0% exact hysteresis exit
    static constexpr uint32_t kEnterShrinkPermille = 200;  // >= 20.0% exact dynamic budget drop
    static constexpr uint32_t kExitShrinkPermille = 150;   // < 15.0% exact recovered budget
    static constexpr uint32_t kEnterConsecutive = 3;
    static constexpr uint32_t kExitConsecutive = 3;
    static constexpr uint64_t kMaxGapMs = 10'000;          // stale jump resets streaks

    void Reset() noexcept {
        baselineBudget_ = 0;
        BeginEpoch(0);
    }

    VramAdvisory Observe(const VramSample& sample) noexcept {
        VramAdvisory out{};
        if (sample.status != VramQueryStatus::Ok || sample.budgetBytes == 0) {
            Reset();
            return out;
        }
        // The budget peak spans the session. Pressure and its supporting
        // readings belong only to the epoch printed on the advisory.
        if (sample.epoch != epoch_) BeginEpoch(sample.epoch);
        if (hasTimestamp_ && sample.timestampMs == lastTimestampMs_) {
            // Duplicate timestamp must never advance hysteresis streaks.
            out.usagePermille = RatioPermille(sample.currentUsageBytes, sample.budgetBytes);
            out.budgetShrinkPermille = (baselineBudget_ > sample.budgetBytes)
                ? RatioPermille(baselineBudget_ - sample.budgetBytes, baselineBudget_)
                : 0;
            out.pressure = state_;
            out.suggestLowerRenderScale = (state_ == VramPressure::High || state_ == VramPressure::OverBudget);
            out.suppressAutoNetworkBlame = (state_ == VramPressure::Elevated
                || state_ == VramPressure::High
                || state_ == VramPressure::OverBudget);
            return out;
        }
        if (hasTimestamp_ && (sample.timestampMs < lastTimestampMs_
                || (sample.timestampMs - lastTimestampMs_) > kMaxGapMs)) {
            highStreak_ = 0;
            elevatedStreak_ = 0;
            highExitStreak_ = 0;
            calmStreak_ = 0;
            if (sample.timestampMs < lastTimestampMs_) {
                baselineBudget_ = sample.budgetBytes;
            }
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = sample.timestampMs;

        if (sample.budgetBytes > baselineBudget_) {
            baselineBudget_ = sample.budgetBytes;
        }

        const uint64_t shrinkBytes = (baselineBudget_ > sample.budgetBytes)
            ? (baselineBudget_ - sample.budgetBytes)
            : 0;
        out.usagePermille = RatioPermille(sample.currentUsageBytes, sample.budgetBytes);
        out.budgetShrinkPermille = shrinkBytes ? RatioPermille(shrinkBytes, baselineBudget_) : 0;

        const bool overBudget = sample.currentUsageBytes > sample.budgetBytes;
        const bool highRatio = RatioGt(sample.currentUsageBytes, sample.budgetBytes, kEnterHighPermille);
        const bool shrunk = shrinkBytes != 0 && RatioGe(shrinkBytes, baselineBudget_, kEnterShrinkPermille);

        if (overBudget) {
            highStreak_ = kEnterConsecutive;
            elevatedStreak_ = 0;
            highExitStreak_ = 0;
            calmStreak_ = 0;
            state_ = VramPressure::OverBudget;
        } else if (highRatio) {
            ++highStreak_;
            elevatedStreak_ = 0;
            highExitStreak_ = 0;
            calmStreak_ = 0;
            if (highStreak_ >= kEnterConsecutive) {
                state_ = VramPressure::High;
            } else if (state_ == VramPressure::Unknown) {
                state_ = VramPressure::Normal;
            }
        } else if (shrunk) {
            highStreak_ = 0;
            calmStreak_ = 0;
            if (state_ == VramPressure::High || state_ == VramPressure::OverBudget) {
                elevatedStreak_ = 0;
                if (RatioLt(sample.currentUsageBytes, sample.budgetBytes, kExitHighPermille)) {
                    ++highExitStreak_;
                    if (highExitStreak_ >= kExitConsecutive) {
                        state_ = VramPressure::Elevated;
                        highExitStreak_ = 0;
                    }
                } else {
                    highExitStreak_ = 0;
                }
            } else {
                highExitStreak_ = 0;
                ++elevatedStreak_;
                if (elevatedStreak_ >= kEnterConsecutive) {
                    state_ = VramPressure::Elevated;
                } else if (state_ == VramPressure::Unknown) {
                    state_ = VramPressure::Normal;
                }
            }
        } else {
            highStreak_ = 0;
            elevatedStreak_ = 0;
            highExitStreak_ = 0;
            const bool calmUsage = RatioLt(sample.currentUsageBytes, sample.budgetBytes, kExitHighPermille);
            const bool calmBudget = shrinkBytes == 0 || RatioLt(shrinkBytes, baselineBudget_, kExitShrinkPermille);
            if (state_ == VramPressure::Unknown) {
                state_ = VramPressure::Normal;
                calmStreak_ = 0;
            } else if (state_ != VramPressure::Normal) {
                if (calmUsage && calmBudget) {
                    ++calmStreak_;
                    if (calmStreak_ >= kExitConsecutive) {
                        state_ = VramPressure::Normal;
                        calmStreak_ = 0;
                    }
                } else {
                    calmStreak_ = 0;
                }
            }
        }

        out.pressure = state_;
        out.suggestLowerRenderScale = (state_ == VramPressure::High || state_ == VramPressure::OverBudget);
        out.suppressAutoNetworkBlame = (state_ == VramPressure::Elevated
            || state_ == VramPressure::High
            || state_ == VramPressure::OverBudget);
        return out;
    }

    VramPressure State() const noexcept { return state_; }

    // Overflow-safe exact threshold checks: compares num/den against permille/1000.
    static constexpr bool RatioGt(uint64_t num, uint64_t den, uint64_t permille) noexcept {
        if (den == 0) return false;
        const uint64_t q = den / 1000ULL;
        const uint64_t r = den % 1000ULL;
        const uint64_t thresh = q * permille + (r * permille) / 1000ULL;
        return num > thresh;
    }
    static constexpr bool RatioGe(uint64_t num, uint64_t den, uint64_t permille) noexcept {
        if (den == 0) return false;
        const uint64_t q = den / 1000ULL;
        const uint64_t r = den % 1000ULL;
        const uint64_t rem = r * permille;
        const uint64_t ceilThresh = q * permille + (rem + 999ULL) / 1000ULL;
        return num >= ceilThresh;
    }
    static constexpr bool RatioLt(uint64_t num, uint64_t den, uint64_t permille) noexcept {
        return !RatioGe(num, den, permille);
    }

    static constexpr uint32_t RatioPermille(uint64_t num, uint64_t den) noexcept {
        if (den == 0) return 0;
        const uint64_t q = num / den;
        const uint64_t r = num % den;
        constexpr uint64_t kMax = static_cast<uint64_t>(UINT32_MAX);
        if (q > kMax / 1000ULL) return UINT32_MAX;
        const uint64_t base = q * 1000ULL;
        const uint64_t frac = (r <= UINT64_MAX / 1000ULL)
            ? (r * 1000ULL) / den
            : ExactMulDivFloor(r, 1000ULL, den);
        if (frac > kMax - base) return UINT32_MAX;
        return static_cast<uint32_t>(base + frac);
    }

private:
    void BeginEpoch(uint64_t epoch) noexcept {
        epoch_ = epoch;
        lastTimestampMs_ = 0;
        hasTimestamp_ = false;
        highStreak_ = 0;
        elevatedStreak_ = 0;
        highExitStreak_ = 0;
        calmStreak_ = 0;
        state_ = VramPressure::Unknown;
    }

    // Exact pure-integer floor((r * factor) / den) for 0 <= r < den, factor <= 1000.
    // Avoids floating-point rounding (e.g., MSVC 64-bit long double rounding
    // (UINT64_MAX - 1) / UINT64_MAX up to 1000 instead of truncating to 999).
    static constexpr uint64_t ExactMulDivFloor(uint64_t r, uint64_t factor, uint64_t den) noexcept {
        uint64_t qAcc = 0;
        uint64_t rAcc = 0;
        uint64_t qBit = 0;
        uint64_t rBit = r;
        while (factor != 0) {
            if (factor & 1ULL) {
                qAcc += qBit;
                if (rBit >= den - rAcc) {
                    ++qAcc;
                    rAcc = rBit - (den - rAcc);
                } else {
                    rAcc += rBit;
                }
            }
            factor >>= 1ULL;
            if (factor != 0) {
                qBit <<= 1ULL;
                if (rBit >= den - rBit) {
                    ++qBit;
                    rBit = rBit - (den - rBit);
                } else {
                    rBit <<= 1ULL;
                }
            }
        }
        return qAcc;
    }

    uint64_t baselineBudget_ = 0;
    uint64_t epoch_ = 0;
    uint64_t lastTimestampMs_ = 0;
    bool hasTimestamp_ = false;
    uint32_t highStreak_ = 0;
    uint32_t elevatedStreak_ = 0;
    uint32_t highExitStreak_ = 0;
    uint32_t calmStreak_ = 0;
    VramPressure state_ = VramPressure::Unknown;
};

} // namespace vrfusion_native
