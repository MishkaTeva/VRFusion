#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <optional>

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

// Raw physical floor-relative foot height only. Retain the prototype 18 cm
// upper tolerance and refuse clearly below-floor points (5 cm noise allowance).
inline bool ChairFootGrounded(bool tracked, double physicalFloorY) noexcept {
    return tracked && std::isfinite(physicalFloorY) && physicalFloorY >= -0.05 && physicalFloorY < 0.18;
}

// Exact bend angle between segments (a->b) and (c->d) in degrees.
// Returns std::nullopt on degenerate (<5 cm) or non-finite vectors so callers
// never mistake missing geometry for a straight 0-degree leg.
inline std::optional<double> ComputeSegmentBendDeg(SitVec3d a, SitVec3d b,
                                                   SitVec3d c, SitVec3d d) noexcept {
    const double ux = b.x - a.x, uy = b.y - a.y, uz = b.z - a.z;
    const double vx = d.x - c.x, vy = d.y - c.y, vz = d.z - c.z;
    const double uLen = std::hypot(std::hypot(ux, uy), uz);
    const double vLen = std::hypot(std::hypot(vx, vy), vz);
    if (!std::isfinite(uLen) || !std::isfinite(vLen) || uLen < 0.05 || vLen < 0.05) {
        return std::nullopt;
    }
    const double cs = std::clamp((ux * vx + uy * vy + uz * vz) / (uLen * vLen), -1.0, 1.0);
    const double deg = std::acos(cs) * 57.2957795130823208768;
    return std::isfinite(deg) ? std::optional<double>(deg) : std::nullopt;
}

// Local room-coordinate epoch for the two stateful pose guards. Anchor the
// measured floor basis rather than successive noisy samples; cumulative drift
// must not keep an old relative vector/pelvis alive. Limits are conservative
// software tolerances, not hardware-calibrated thresholds.
class GuardRoomEpoch {
public:
    void Reset() noexcept { *this = {}; }

    bool Observe(bool stable, bool measured, SitVec3d up, double distance,
                 double center, double height, long tilt) noexcept {
        if (!stable || !std::isfinite(up.x) || !std::isfinite(up.y) ||
            !std::isfinite(up.z) || !std::isfinite(distance) ||
            !std::isfinite(center) || !std::isfinite(height)) {
            Reset();
            return false;
        }
        const double normalDelta = std::hypot(std::hypot(up.x - up_.x, up.y - up_.y), up.z - up_.z);
        if (!seen_ || measured != measured_ || tilt != tilt_ ||
            normalDelta > 0.02 || std::fabs(distance - distance_) > 0.02 ||
            std::fabs(center - center_) > 0.0001 || std::fabs(height - height_) > 0.0001) {
            seen_ = true;
            measured_ = measured;
            up_ = up;
            distance_ = distance;
            center_ = center;
            height_ = height;
            tilt_ = tilt;
            return false; // retire old evidence; next coherent frame may seed
        }
        return true;
    }

private:
    bool seen_ = false, measured_ = false;
    SitVec3d up_{};
    double distance_ = 0.0, center_ = 0.0, height_ = 0.0;
    long tilt_ = 0;
};

// Tracks standing baseline height, cached confident pelvis, and heightOffset
// epoch for P2. Any heightOffset change, non-finite offset, or SeatedUpperOnly
// clears ALL cached P2 state (including pelvis fallback and baseline).
struct ChairSitSessionTracker {
    ChairSitGuard guard;
    double standingHeadM = 0.0;
    double lastHeightOffsetM = 0.0;
    bool hasHeightOffset = false;

    void Reset() noexcept {
        guard.Reset();
        standingHeadM = 0.0;
        lastConfidentPelvis_ = {};
        lastConfidentPelvisMs_ = 0;
        lastHeightOffsetM = 0.0;
        hasHeightOffset = false;
    }

    static constexpr uint64_t kPelvisFreshMs = 250;

    void RememberConfidentPelvis(SitVec3d pelvis, uint64_t nowMs) noexcept {
        if (nowMs == 0 || !std::isfinite(pelvis.x) || !std::isfinite(pelvis.y) ||
            !std::isfinite(pelvis.z)) {
            lastConfidentPelvisMs_ = 0;
            return;
        }
        lastConfidentPelvis_ = pelvis;
        lastConfidentPelvisMs_ = nowMs;
    }

    std::optional<SitVec3d> FreshConfidentPelvis(uint64_t nowMs) noexcept {
        if (!lastConfidentPelvisMs_ || nowMs < lastConfidentPelvisMs_ ||
            nowMs - lastConfidentPelvisMs_ >= kPelvisFreshMs) {
            lastConfidentPelvisMs_ = 0;
            return std::nullopt;
        }
        return lastConfidentPelvis_;
    }

    // Returns false (and resets all P2 state) when offsetM is non-finite.
    // Compares against the immutable anchor of the current period so small
    // steps (e.g. 0 -> 0.00006 -> 0.00012) still trigger a reset past 1e-4.
    bool SyncHeightOffset(double offsetM) noexcept {
        if (!std::isfinite(offsetM)) {
            Reset();
            return false;
        }
        if (hasHeightOffset && std::fabs(offsetM - lastHeightOffsetM) > 1e-4) {
            Reset();
        }
        if (!hasHeightOffset) {
            lastHeightOffsetM = offsetM;
            hasHeightOffset = true;
        }
        return true;
    }

    void MaybeSeedStanding(bool seatedUpperOnly, bool headMeasured, bool torsoOk,
                           bool hipsAndKneesTracked, bool anklesTracked,
                           std::optional<double> lKneeFlex, std::optional<double> rKneeFlex,
                           bool feetGrounded, double headY, double torsoPitchDeg) noexcept {
        if (seatedUpperOnly || !headMeasured || !torsoOk ||
            !hipsAndKneesTracked || !anklesTracked ||
            !lKneeFlex || !rKneeFlex || !feetGrounded) {
            return;
        }
        if (!std::isfinite(headY) || !std::isfinite(torsoPitchDeg)) return;
        if (headY > 0.9 && torsoPitchDeg < 15.0 && *lKneeFlex < 25.0 && *rKneeFlex < 25.0) {
            if (standingHeadM <= 0.9 || headY > standingHeadM) {
                standingHeadM = headY;
            }
        }
    }

private:
    SitVec3d lastConfidentPelvis_{};
    uint64_t lastConfidentPelvisMs_ = 0;
};

} // namespace vrfusion_fbt
