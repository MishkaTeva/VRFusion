#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <optional>

namespace vrfusion_fbt {

// P2 + S3: Opt-in physical chair-sit pelvis collapse guard (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// Wired into driver_vrfusion.cpp as explicitly opt-in; disabled by default.
// Thresholds (25..55 cm head drop, 200 ms hold, >=40 deg knee bend, <=25 deg
// torso pitch) are hypotheses pending B5 synthetic tests and live VRChat checks.
//
// Safety contracts:
//   - Models a plausible sitting posture, not proof of a physical chair.
//   - Contradictory geometry never authorizes synthetic pelvis output; brief
//     lower-body occlusion can use a prior full cue for less than 250 ms.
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
    bool leftKneeMeasured = false;
    bool rightKneeMeasured = false;
    bool feetGrounded = false;
    bool feetBothMeasured = false; // when neither grounded, true means known contradiction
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
    static constexpr uint64_t kFullPostureFreshMs = 250; // exclusive, no inferred refresh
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
        hasFullPosture_ = false;
        lastFullPostureMs_ = 0;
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
            (in.leftKneeMeasured && !std::isfinite(in.leftKneeFlexDeg)) ||
            (in.rightKneeMeasured && !std::isfinite(in.rightKneeFlexDeg)) ||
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
        const bool dropInStayBand = (dropM >= kExitDropM && dropM <= kMaxDropM);
        const bool uprightTorso = in.torsoTracked && std::fabs(in.torsoForwardPitchDeg) <= kMaxTorsoPitchDeg;
        const bool leftBent = in.leftKneeMeasured &&
            in.leftKneeFlexDeg >= kMinKneeFlexDeg && in.leftKneeFlexDeg <= kMaxKneeFlexDeg;
        const bool rightBent = in.rightKneeMeasured &&
            in.rightKneeFlexDeg >= kMinKneeFlexDeg && in.rightKneeFlexDeg <= kMaxKneeFlexDeg;
        const bool fullLowerCue = leftBent && rightBent && in.feetGrounded;
        const bool sitCandidate = dropInChairBand && uprightTorso && fullLowerCue;
        const bool contradiction = !std::isfinite(dropM) || dropM > kMaxDropM || !uprightTorso ||
            (in.leftKneeMeasured && !leftBent) || (in.rightKneeMeasured && !rightBent) ||
            (in.feetBothMeasured && !in.feetGrounded);
        bool allowBlend = false;

        if (sitActive_ && std::isfinite(dropM) && dropM < kExitDropM && uprightTorso) {
            // Ordinary standing keeps the former 150 ms latch hysteresis,
            // including measured straight legs, but returns raw immediately.
            entering_ = false;
            hasFullPosture_ = false;
            if (!exiting_) {
                exiting_ = true;
                exitSinceMs_ = in.timestampMs;
            } else if (in.timestampMs - exitSinceMs_ >= kExitHoldMs) {
                RetirePosture();
            }
        } else if (contradiction) {
            // A measured deep squat/straight legs/unsupported feet, or absent
            // current upright torso, retires the posture immediately. No tail
            // of a previously active blend may alter raw pelvis coordinates.
            RetirePosture();
        } else if (!sitActive_) {
            exiting_ = false;
            if (sitCandidate) {
                // The dwell requires fresh successive full positive cues, not
                // two isolated observations separated by an expired cue window.
                const bool continuous = entering_ && hasFullPosture_ &&
                    in.timestampMs-lastFullPostureMs_ < kFullPostureFreshMs;
                RememberFullPosture(in.timestampMs);
                if (!continuous) {
                    entering_ = true;
                    enterSinceMs_ = in.timestampMs;
                } else if (in.timestampMs - enterSinceMs_ >= kEnterHoldMs) {
                    sitActive_ = true;
                    entering_ = false;
                    allowBlend = true;
                }
            } else {
                entering_ = false;
                hasFullPosture_ = false;
            }
        } else {
            entering_ = false;
            exiting_ = false;
            if (dropInStayBand && fullLowerCue) RememberFullPosture(in.timestampMs);
            // A missing knee/foot is unknown, not a measured contradiction.
            // Only fresh full lower-body evidence can bridge this short
            // occlusion; current head and upright torso are mandatory.
            if (dropInStayBand && hasFullPosture_ && in.timestampMs-lastFullPostureMs_ < kFullPostureFreshMs) {
                allowBlend = true;
            } else {
                RetirePosture();
            }
        }

        if (allowBlend) {
            blend_ = (std::min)(1.0, blend_ + kBlendStep);
        } else {
            blend_ = (std::max)(0.0, blend_ - kBlendStep);
        }

        ChairSitDecision out = base;
        out.chairSitActive = sitActive_;
        out.blendFactor = blend_;
        out.isFresh = true;

        if (allowBlend && blend_ > 0.0 && !in.pelvisConfident &&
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
    void RememberFullPosture(uint64_t nowMs) noexcept {
        hasFullPosture_ = true;
        lastFullPostureMs_ = nowMs;
    }
    void RetirePosture() noexcept {
        sitActive_ = false;
        entering_ = false;
        exiting_ = false;
        enterSinceMs_ = 0;
        exitSinceMs_ = 0;
        blend_ = 0.0;
        hasFullPosture_ = false;
        lastFullPostureMs_ = 0;
    }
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
    bool hasFullPosture_ = false;
    uint64_t lastFullPostureMs_ = 0;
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
        standingHeadM = 0.0;
        InterruptPosture();
        lastStandingReceiptMs_ = 0;
        lastHeightOffsetM = 0.0;
        hasHeightOffset = false;
    }

    // Loss of current posture evidence must not manufacture a chair pose or
    // erase a qualified standing height for the same body/room context.
    // The full Reset() still retires the baseline on lifecycle changes.
    void InterruptPosture() noexcept {
        guard.Reset();
        lastConfidentPelvis_ = {};
        lastConfidentPelvisMs_ = 0;
        ClearStandingCandidate();
    }

    static constexpr uint64_t kPelvisFreshMs = 250;
    // Conservative software bounds, pending physical calibration.
    static constexpr double kMinStandingHeadM = 0.9;
    static constexpr double kMaxStandingHeadM = 2.6;
    static constexpr double kStandingSpreadM = 0.04;
    static constexpr uint64_t kStandingDwellMs = 250;
    static constexpr uint64_t kStandingGapMs = 100;
    static constexpr unsigned kStandingSamples = 8;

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

    void MaybeSeedStanding(uint64_t nowMs, bool seatedUpperOnly, bool headMeasured, bool torsoOk,
                           bool hipsAndKneesTracked, bool anklesTracked,
                           std::optional<double> lKneeFlex, std::optional<double> rKneeFlex,
                           bool bothFeetGrounded, double headY, double torsoPitchDeg) noexcept {
        // A single outlier must never become the permanent standing maximum.
        const bool valid = !seatedUpperOnly && headMeasured && torsoOk &&
            hipsAndKneesTracked && anklesTracked && lKneeFlex && rKneeFlex && bothFeetGrounded &&
            std::isfinite(headY) && headY > kMinStandingHeadM && headY <= kMaxStandingHeadM &&
            std::isfinite(torsoPitchDeg) && torsoPitchDeg >= 0.0 && torsoPitchDeg < 15.0 &&
            std::isfinite(*lKneeFlex) && *lKneeFlex >= 0.0 && *lKneeFlex < 25.0 &&
            std::isfinite(*rKneeFlex) && *rKneeFlex >= 0.0 && *rKneeFlex < 25.0;
        if (!nowMs || (lastStandingReceiptMs_ && nowMs < lastStandingReceiptMs_)) {
            Reset();
            return;
        }
        if (lastStandingReceiptMs_ == nowMs) {
            if (!valid) ClearStandingCandidate();
            return; // a duplicate cannot advance an uninterrupted standing window
        }
        if (lastStandingReceiptMs_ && nowMs - lastStandingReceiptMs_ > kStandingGapMs)
            ClearStandingCandidate();
        lastStandingReceiptMs_ = nowMs;
        if (!valid) {
            ClearStandingCandidate();
            return;
        }
        if (standingCount_ && (std::max)(standingMax_, headY) -
                              (std::min)(standingMin_, headY) > kStandingSpreadM)
            ClearStandingCandidate();
        if (!standingCount_) {
            standingFirstMs_ = nowMs;
            standingMin_ = standingMax_ = headY;
        } else {
            standingMin_ = (std::min)(standingMin_, headY);
            standingMax_ = (std::max)(standingMax_, headY);
        }
        standingSum_ += headY;
        ++standingCount_;
        if (standingCount_ >= kStandingSamples && nowMs - standingFirstMs_ >= kStandingDwellMs) {
            // Only another fully-qualified standing observation period can
            // replace the baseline (including downward requalification).
            standingHeadM = standingSum_ / static_cast<double>(standingCount_);
            ClearStandingCandidate();
        }
    }

private:
    void ClearStandingCandidate() noexcept {
        standingFirstMs_ = 0;
        standingCount_ = 0;
        standingMin_ = standingMax_ = standingSum_ = 0.0;
    }
    SitVec3d lastConfidentPelvis_{};
    uint64_t lastConfidentPelvisMs_ = 0;
    uint64_t lastStandingReceiptMs_ = 0, standingFirstMs_ = 0;
    unsigned standingCount_ = 0;
    double standingMin_ = 0.0, standingMax_ = 0.0, standingSum_ = 0.0;
};

} // namespace vrfusion_fbt
