#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion_fbt {

// P2 + S3: Opt-in physical chair-sit pelvis collapse guard (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Not wired into driver_vrfusion.cpp; default is disabled (opt-in).
// Thresholds (25..55 cm head drop, 200 ms hold, >=40 deg knee bend, <=25 deg
// torso pitch) are hypotheses pending B5 synthetic tests and live VRChat checks.
//
// Safety contracts:
//   - Distinguishes physical chair sitting from forward bends (torso pitch > 25 deg)
//     and brief deep squats (< 200 ms hold or ungrounded/heavily leaning).
//   - Never disables the four leg trackers in SeatedFull mode (S3); only reduces
//     pelvis trust weight when pelvis confidence actually drops.
//   - Never fabricates missing feet or mutates standing baseline calibration.

enum class TrackingPostureMode : uint8_t {
    Standing = 0,
    SeatedFull = 1,      // Regular skeleton + P2 guard; leg trackers stay active.
    SeatedUpperOnly = 2, // Legacy bool seated behavior.
};

struct SitVec3d {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

struct ChairSitInput {
    bool enabled = false;
    TrackingPostureMode mode = TrackingPostureMode::SeatedFull;
    uint64_t timestampMs = 0;
    double standingHeadHeightM = 0.0; // Calibrated standing head Y (> 0.9 m).
    SitVec3d head{};
    SitVec3d shoulderCenter{};
    SitVec3d spine{};
    SitVec3d pelvis{};
    bool pelvisConfident = true;
    bool torsoTracked = false;
    bool legsTracked = false;
    bool feetGrounded = false;
    double leftKneeFlexDeg = 0.0;     // 0 = straight leg, 90 = right-angle chair sit.
    double rightKneeFlexDeg = 0.0;
    double torsoForwardPitchDeg = 0.0;// 0 = vertical spine, 35 = forward bend.
    SitVec3d kinematicPelvisFallback{};
    bool hasKinematicFallback = false;
};

struct ChairSitDecision {
    bool chairSitActive = false;
    bool keepLegTrackersActive = true; // Always true unless SeatedUpperOnly.
    bool isFresh = false;
    double pelvisWeight = 1.0;         // 1.0 = full raw pelvis, <1.0 = softened when low confidence.
    double blendFactor = 0.0;          // Smooth [0, 1] activation envelope.
    SitVec3d pelvis{};
};

class ChairSitGuard {
public:
    static constexpr double kMinDropM = 0.25;
    static constexpr double kMaxDropM = 0.55;
    static constexpr double kExitDropM = 0.18;
    static constexpr double kMinKneeFlexDeg = 40.0;
    static constexpr double kMaxKneeFlexDeg = 125.0;
    static constexpr double kMaxTorsoPitchDeg = 25.0;
    static constexpr uint64_t kEnterHoldMs = 200;
    static constexpr uint64_t kExitHoldMs = 150;
    static constexpr uint64_t kMaxGapMs = 500;
    static constexpr double kLowConfPelvisWeight = 0.35;
    static constexpr double kBlendStep = 0.25; // 4-frame smooth ramp.

    void Reset() noexcept {
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        sitActive_ = false;
        enterSinceMs_ = 0;
        entering_ = false;
        exitSinceMs_ = 0;
        exiting_ = false;
        blend_ = 0.0;
        lastDecision_ = {};
    }

    ChairSitDecision Observe(const ChairSitInput& in) noexcept {
        ChairSitDecision base{};
        base.pelvis = in.pelvis;
        base.keepLegTrackersActive = (in.mode != TrackingPostureMode::SeatedUpperOnly);

        if (!in.enabled || in.mode == TrackingPostureMode::SeatedUpperOnly) {
            Reset();
            return base;
        }
        if (!IsFinite(in.head) || !IsFinite(in.pelvis) ||
            !std::isfinite(in.standingHeadHeightM) || in.standingHeadHeightM <= 0.9 ||
            !std::isfinite(in.leftKneeFlexDeg) || !std::isfinite(in.rightKneeFlexDeg) ||
            !std::isfinite(in.torsoForwardPitchDeg)) {
            Reset();
            return base;
        }
        if (hasTimestamp_ && in.timestampMs == lastTimestampMs_) {
            ChairSitDecision dup = lastDecision_;
            dup.isFresh = false;
            return dup;
        }
        if (hasTimestamp_ && (in.timestampMs < lastTimestampMs_ ||
                              (in.timestampMs - lastTimestampMs_) > kMaxGapMs)) {
            Reset();
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;

        const double dropM = in.standingHeadHeightM - in.head.y;
        const bool dropInChairBand = (dropM >= kMinDropM && dropM <= kMaxDropM);
        const bool uprightTorso = in.torsoTracked && std::fabs(in.torsoForwardPitchDeg) <= kMaxTorsoPitchDeg;
        const bool kneesBent = in.legsTracked &&
            in.leftKneeFlexDeg >= kMinKneeFlexDeg && in.leftKneeFlexDeg <= kMaxKneeFlexDeg &&
            in.rightKneeFlexDeg >= kMinKneeFlexDeg && in.rightKneeFlexDeg <= kMaxKneeFlexDeg;
        const bool sitCandidate = dropInChairBand && uprightTorso && kneesBent && in.feetGrounded;
        const bool standCandidate = (dropM < kExitDropM) || !uprightTorso;

        if (!sitActive_) {
            exiting_ = false;
            if (sitCandidate) {
                if (!entering_) {
                    entering_ = true;
                    enterSinceMs_ = in.timestampMs;
                } else if (in.timestampMs - enterSinceMs_ >= kEnterHoldMs) {
                    sitActive_ = true;
                    entering_ = false;
                }
            } else {
                entering_ = false;
            }
        } else {
            entering_ = false;
            if (standCandidate) {
                if (!exiting_) {
                    exiting_ = true;
                    exitSinceMs_ = in.timestampMs;
                } else if (in.timestampMs - exitSinceMs_ >= kExitHoldMs) {
                    sitActive_ = false;
                    exiting_ = false;
                }
            } else {
                exiting_ = false;
            }
        }

        if (sitActive_) {
            blend_ = (std::min)(1.0, blend_ + kBlendStep);
        } else {
            blend_ = (std::max)(0.0, blend_ - kBlendStep);
        }

        ChairSitDecision out = base;
        out.chairSitActive = sitActive_;
        out.blendFactor = blend_;
        out.isFresh = true;

        if (blend_ > 0.0 && !in.pelvisConfident &&
            in.hasKinematicFallback && IsFinite(in.kinematicPelvisFallback)) {
            const double weight = 1.0 - blend_ * (1.0 - kLowConfPelvisWeight);
            const double omt = 1.0 - weight;
            const SitVec3d blended{
                in.pelvis.x * weight + in.kinematicPelvisFallback.x * omt,
                in.pelvis.y * weight + in.kinematicPelvisFallback.y * omt,
                in.pelvis.z * weight + in.kinematicPelvisFallback.z * omt,
            };
            if (IsFinite(blended)) {
                out.pelvisWeight = weight;
                out.pelvis = blended;
            }
        }

        lastDecision_ = out;
        return out;
    }

    bool IsChairSitActive() const noexcept { return sitActive_; }

private:
    static bool IsFinite(SitVec3d v) noexcept {
        return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
    }

    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    bool sitActive_ = false;
    uint64_t enterSinceMs_ = 0;
    bool entering_ = false;
    uint64_t exitSinceMs_ = 0;
    bool exiting_ = false;
    double blend_ = 0.0;
    ChairSitDecision lastDecision_{};
};

} // namespace vrfusion_fbt
