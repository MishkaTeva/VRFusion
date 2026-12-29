#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion_fbt {

// P6: Opt-in coupled hands stabilization during close-range depth merge (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Not wired into driver_vrfusion.cpp; default is disabled (opt-in).
// Thresholds (<12 cm enter, >16 cm exit, damping 0.25) are hypotheses pending
// B5 synthetic replays and real two-hand VRChat checks.
//
// Safety contracts:
//   - Never alters inputs when disabled, when both hands are confident, or when
//     no prior confident relative vector exists (fails closed as ambiguous).
//   - Always marks coupled outputs isSynthetic=true (never falsely measured).
//   - Preserves hysteresis (<12 cm enter, >16 cm exit), handles duplicate
//     timestamps immutably, and resets cleanly on backward/stale timestamps.

struct HandVec3d {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

struct CoupledHandsInput {
    bool enabled = false;
    uint64_t timestampMs = 0;
    HandVec3d left{};
    HandVec3d right{};
    bool leftConfident = false;
    bool rightConfident = false;
    double relativeDamping = 0.25; // Blend factor [0, 1] toward observed rel while coupled.
};

struct CoupledHandsOutput {
    HandVec3d left{};
    HandVec3d right{};
    bool coupled = false;
    bool isSynthetic = false;
    bool isFresh = false;
    bool ambiguous = false; // True when close + low confidence with no prior confident pair.
};

class CoupledHandsGuard {
public:
    static constexpr double kEnterDistanceM = 0.12;
    static constexpr double kExitDistanceM = 0.16;
    static constexpr uint64_t kMaxGapMs = 250;

    void Reset() noexcept {
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        hasConfidentRel_ = false;
        lastRel_ = {};
        coupled_ = false;
        lastOutput_ = {};
    }

    CoupledHandsOutput Observe(const CoupledHandsInput& in) noexcept {
        CoupledHandsOutput passthrough{};
        passthrough.left = in.left;
        passthrough.right = in.right;

        if (!in.enabled) {
            Reset();
            return passthrough;
        }
        if (!IsFinite(in.left) || !IsFinite(in.right)) {
            Reset();
            passthrough.ambiguous = true;
            return passthrough;
        }
        if (hasTimestamp_ && in.timestampMs == lastTimestampMs_) {
            CoupledHandsOutput dup = lastOutput_;
            dup.isFresh = false;
            return dup;
        }
        if (hasTimestamp_ && (in.timestampMs < lastTimestampMs_ ||
                              (in.timestampMs - lastTimestampMs_) > kMaxGapMs)) {
            Reset();
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;

        const HandVec3d rel = Sub(in.right, in.left);
        const double dist = Norm(rel);
        if (!std::isfinite(dist)) {
            Reset();
            passthrough.ambiguous = true;
            return passthrough;
        }

        const bool bothConfident = in.leftConfident && in.rightConfident;
        if (bothConfident) {
            // Update trusted relative separation whenever both hands are reliable.
            if (dist >= 1e-4) {
                lastRel_ = rel;
                hasConfidentRel_ = true;
            }
            coupled_ = false;
            passthrough.isFresh = true;
            lastOutput_ = passthrough;
            return passthrough;
        }

        // At least one hand lost confidence: apply enter/exit hysteresis.
        const bool shouldCouple = coupled_ ? (dist <= kExitDistanceM) : (dist < kEnterDistanceM);
        if (!shouldCouple) {
            coupled_ = false;
            passthrough.isFresh = true;
            lastOutput_ = passthrough;
            return passthrough;
        }

        if (!hasConfidentRel_) {
            // No prior confident L/R orientation: refuse to fabricate separation.
            coupled_ = false;
            passthrough.ambiguous = true;
            lastOutput_ = passthrough;
            return passthrough;
        }

        coupled_ = true;
        const double alpha = std::isfinite(in.relativeDamping)
            ? std::clamp(in.relativeDamping, 0.0, 1.0)
            : 0.25;

        // Weight centroid toward the confident hand when exactly one remains reliable.
        const HandVec3d mid = (in.leftConfident && !in.rightConfident)
            ? Add(in.left, Scale(lastRel_, 0.5))
            : ((!in.leftConfident && in.rightConfident)
                ? Sub(in.right, Scale(lastRel_, 0.5))
                : Scale(Add(in.left, in.right), 0.5));

        HandVec3d effRel = lastRel_;
        if (dist >= 1e-4) {
            effRel = Add(Scale(lastRel_, 1.0 - alpha), Scale(rel, alpha));
            // Keep label ordering stable (avoid abrupt sign inversion against lastRel_).
            if (Dot(effRel, lastRel_) <= 0.0) {
                effRel = lastRel_;
            } else {
                lastRel_ = effRel;
            }
        }

        CoupledHandsOutput out{};
        out.left = Sub(mid, Scale(effRel, 0.5));
        out.right = Add(mid, Scale(effRel, 0.5));
        out.coupled = true;
        out.isSynthetic = true;
        out.isFresh = true;
        if (!IsFinite(out.left) || !IsFinite(out.right)) {
            Reset();
            passthrough.ambiguous = true;
            return passthrough;
        }
        lastOutput_ = out;
        return out;
    }

    bool IsCoupled() const noexcept { return coupled_; }
    bool HasConfidentRelative() const noexcept { return hasConfidentRel_; }

private:
    static bool IsFinite(HandVec3d v) noexcept {
        return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
    }
    static HandVec3d Add(HandVec3d a, HandVec3d b) noexcept { return {a.x + b.x, a.y + b.y, a.z + b.z}; }
    static HandVec3d Sub(HandVec3d a, HandVec3d b) noexcept { return {a.x - b.x, a.y - b.y, a.z - b.z}; }
    static HandVec3d Scale(HandVec3d a, double s) noexcept { return {a.x * s, a.y * s, a.z * s}; }
    static double Dot(HandVec3d a, HandVec3d b) noexcept { return a.x * b.x + a.y * b.y + a.z * b.z; }
    static double Norm(HandVec3d v) noexcept { return std::hypot(std::hypot(v.x, v.y), v.z); }

    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    bool hasConfidentRel_ = false;
    HandVec3d lastRel_{};
    bool coupled_ = false;
    CoupledHandsOutput lastOutput_{};
};

} // namespace vrfusion_fbt
