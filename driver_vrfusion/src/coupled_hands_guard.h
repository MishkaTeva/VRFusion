#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion_fbt {

// P6: Opt-in coupled hands stabilization during close-range depth merge (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// Wired into driver_vrfusion.cpp as explicitly opt-in; disabled by default.
// Thresholds (<12 cm enter, >16 cm exit, damping 0.25) are hypotheses pending
// B5 synthetic replays and real two-hand VRChat checks.
//
// Safety contracts:
//   - Never alters inputs when disabled, when both hands are confident, or when
//     no prior confident relative vector exists (fails closed as ambiguous).
//   - Measured hands remain exact; only inferred counterparts are synthetic.
//     A confident relative vector expires after 250 ms and cannot be refreshed
//     or recursively changed by inferred samples.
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
    bool ambiguous = false; // True when close + low confidence with no fresh confident pair.
    bool leftSynthetic = false;
    bool rightSynthetic = false;
};

class CoupledHandsGuard {
public:
    static constexpr double kEnterDistanceM = 0.12;
    static constexpr double kExitDistanceM = 0.16;
    static constexpr uint64_t kMaxGapMs = 250;
    static constexpr uint64_t kMaxConfidentAnchorAgeMs = 250; // exclusive

    void Reset() noexcept {
        frameRejected_ = false;
        cameraGeneration_ = 0;
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        ClearConfidentAnchor();
        coupled_ = false;
        lastOutput_ = {};
    }

    // The driver validates SDK ordering and camera continuity before each
    // selected sample. A rejected frame must neither use nor seed a pair.
    void BeginFrame(bool current, uint64_t cameraGeneration) noexcept {
        if (!current || cameraGeneration != cameraGeneration_) Reset();
        frameRejected_ = !current;
        cameraGeneration_ = cameraGeneration;
    }

    CoupledHandsOutput Observe(const CoupledHandsInput& in) noexcept {
        CoupledHandsOutput passthrough{};
        passthrough.left = in.left;
        passthrough.right = in.right;

        if (!in.enabled) {
            Reset();
            return passthrough;
        }
        if (frameRejected_) {
            passthrough.ambiguous = true;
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
            // Only a nondegenerate, close measured pair can anchor this
            // close-range guard. Far transitions are not measured merge evidence.
            if (dist >= 1e-4 && dist <= kExitDistanceM) {
                lastRel_ = rel;
                hasConfidentRel_ = true;
                lastConfidentMs_ = in.timestampMs;
            } else {
                // Coincident or far measured pair retires the prior anchor; never
                // revive an old close separation on later inferior samples.
                ClearConfidentAnchor();
            }
            coupled_ = false;
            passthrough.isFresh = true;
            lastOutput_ = passthrough;
            return passthrough;
        }

        // The current frame being fresh does not make an older measured pair
        // fresh. Inferior frames cannot keep this reference alive.
        if (hasConfidentRel_ && in.timestampMs-lastConfidentMs_ >= kMaxConfidentAnchorAgeMs) {
            ClearConfidentAnchor();
            coupled_ = false;
        }
        // At least one hand lost confidence: apply enter/exit hysteresis.
        const bool shouldCouple = coupled_ ? (dist <= kExitDistanceM) : (dist < kEnterDistanceM);
        if (!shouldCouple) {
            // A real separation ends this merge. A fast inferred return may
            // already be on the other side of a crossing.
            if (dist > kExitDistanceM) ClearConfidentAnchor();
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

        HandVec3d effRel = lastRel_;
        if (dist >= 1e-4) {
            effRel = Add(Scale(lastRel_, 1.0 - alpha), Scale(rel, alpha));
            // Inferior observations can influence this frame, but cannot overwrite
            // the trusted relative vector or rotate it recursively across frames.
            if (Dot(effRel, lastRel_) <= 0.0) effRel = lastRel_;
        }

        CoupledHandsOutput out{};
        if (in.leftConfident) {
            out.left = in.left;
            out.right = Add(in.left, effRel);
        } else if (in.rightConfident) {
            out.right = in.right;
            out.left = Sub(in.right, effRel);
        } else {
            const HandVec3d mid = Scale(Add(in.left, in.right), 0.5);
            out.left = Sub(mid, Scale(effRel, 0.5));
            out.right = Add(mid, Scale(effRel, 0.5));
        }
        out.coupled = true;
        out.leftSynthetic = !in.leftConfident;
        out.rightSynthetic = !in.rightConfident;
        out.isSynthetic = out.leftSynthetic || out.rightSynthetic;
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
    void ClearConfidentAnchor() noexcept {
        hasConfidentRel_ = false;
        lastConfidentMs_ = 0;
        lastRel_ = {};
    }
    static bool IsFinite(HandVec3d v) noexcept {
        return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
    }
    static HandVec3d Add(HandVec3d a, HandVec3d b) noexcept { return {a.x + b.x, a.y + b.y, a.z + b.z}; }
    static HandVec3d Sub(HandVec3d a, HandVec3d b) noexcept { return {a.x - b.x, a.y - b.y, a.z - b.z}; }
    static HandVec3d Scale(HandVec3d a, double s) noexcept { return {a.x * s, a.y * s, a.z * s}; }
    static double Dot(HandVec3d a, HandVec3d b) noexcept { return a.x * b.x + a.y * b.y + a.z * b.z; }
    static double Norm(HandVec3d v) noexcept { return std::hypot(std::hypot(v.x, v.y), v.z); }

    bool frameRejected_ = false;
    uint64_t cameraGeneration_ = 0;
    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    bool hasConfidentRel_ = false;
    uint64_t lastConfidentMs_ = 0;
    HandVec3d lastRel_{};
    bool coupled_ = false;
    CoupledHandsOutput lastOutput_{};
};

} // namespace vrfusion_fbt
