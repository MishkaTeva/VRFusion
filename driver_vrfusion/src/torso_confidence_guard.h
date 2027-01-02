#pragma once
#include "joint_confidence.h"
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <limits>

namespace vrfusion_fbt {

// B2: Opt-in waist & chest confidence guard composing JointConfidenceTracker.
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Default OFF; thresholds (15 clean samples, [0.08, 0.55] m spine range,
// 2.5 cm MAD, 250 ms calibration gap) are conservative engineering hypotheses
// until validated on live Kinect captures.
//
// Safety contracts:
//   - Only fresh, stable, un-bypassed Tracked hip/spine pairs calibrate the
//     median spine length; inferred/stale/non-finite samples never calibrate.
//   - Missing spine calibration passes hasLimbLengthRatio = false explicitly.
//   - Held and Reacquiring outputs remain explicitly synthetic (isMeasured=false,
//     isSynthetic=true) and never promote to measured.
//   - Bypass (config/offset/placement change, P2 chair-sit, profiled !measured)
//     resets that tracker's guard state immediately.
//   - Any body/trackingId/lossEpoch/tilt/mirror/swap/floorY/seated/freeze/
//     room/floor/tilt/freshness/backward-clock transition resets all state.

struct TorsoConfidenceInput {
    bool enabled = false;
    bool frameFresh = false;
    bool roomStable = false;
    bool floorValid = false;
    bool tiltStable = false;
    bool seated = false;
    bool freezeActive = false;
    bool mirror = false;
    bool swapped = false;
    uint32_t trackingId = 0;
    uint64_t lossEpoch = 0;
    uint64_t tiltGeneration = 0;
    uint64_t timestampMs = 0;
    double floorY = 0.0;
    // Unmirrored physical skeleton anchors (finiteness, spine calibration/ratio).
    Vec3f rawHip{};
    Vec3f rawSpine{};
    JointTrackKind hipKind = JointTrackKind::NotTracked;
    JointTrackKind spineKind = JointTrackKind::NotTracked;
    // Final room-space outputs to guard (post-FbtPoint).
    Vec3f waistPos{};
    Vec3f chestPos{};
    JointTrackKind waistKind = JointTrackKind::NotTracked;
    JointTrackKind chestKind = JointTrackKind::NotTracked;
    bool waistBypass = false;
    bool chestBypass = false;
};

struct TorsoJointOutput {
    bool apply = false;
    bool bypassed = false;
    JointDecision decision{};
};

struct TorsoConfidenceOutput {
    bool valid = false;
    bool duplicate = false;
    bool spineCalibrated = false;
    double spineLengthM = 0.0;
    TorsoJointOutput waist{};
    TorsoJointOutput chest{};
};

class TorsoConfidenceGuard {
public:
    static constexpr std::size_t kSpineSamples = 15;
    static constexpr double kMinSpineM = 0.08;
    static constexpr double kMaxSpineM = 0.55;
    static constexpr double kMaxSpineMadM = 0.025;
    static constexpr double kMaxSpineSpanM = 0.06;
    static constexpr uint64_t kMaxCalibGapMs = 250;

    void Reset() noexcept {
        hasContext_ = false;
        trackingId_ = 0;
        lossEpoch_ = 0;
        tiltGeneration_ = 0;
        mirror_ = false;
        swapped_ = false;
        floorY_ = 0.0;
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        spineCalibrated_ = false;
        spineLengthM_ = 0.0;
        calibCount_ = 0;
        lastCalibMs_ = 0;
        calibSamples_ = {};
        waistTracker_.Reset();
        chestTracker_.Reset();
    }

    TorsoConfidenceOutput Update(const TorsoConfidenceInput& in) noexcept {
        TorsoConfidenceOutput out{};
        if (!in.enabled || !in.frameFresh || !in.roomStable || !in.floorValid ||
            !in.tiltStable || in.seated || in.freezeActive ||
            in.timestampMs == 0 || in.trackingId == 0 || !std::isfinite(in.floorY)) {
            Reset();
            return out;
        }

        if (hasContext_ &&
            (in.trackingId != trackingId_ ||
             in.lossEpoch != lossEpoch_ ||
             in.tiltGeneration != tiltGeneration_ ||
             in.mirror != mirror_ ||
             in.swapped != swapped_ ||
             std::fabs(in.floorY - floorY_) > 1e-4)) {
            Reset();
        }

        if (hasTimestamp_ && in.timestampMs < lastTimestampMs_) {
            Reset();
            return out;
        }

        const bool isDuplicate = hasTimestamp_ && in.timestampMs == lastTimestampMs_;
        // A tracked flag is not proof of finite raw data. Both outputs depend on
        // the same torso chain: do not certify either smoothed pose from a
        // malformed raw anchor, including before spine calibration exists.
        const bool finiteRawAnchors = IsFiniteVec(in.rawHip) && IsFiniteVec(in.rawSpine);
        const auto waistKind = finiteRawAnchors ? in.waistKind : JointTrackKind::NotTracked;
        const auto chestKind = finiteRawAnchors ? in.chestKind : JointTrackKind::NotTracked;

        hasContext_ = true;
        trackingId_ = in.trackingId;
        lossEpoch_ = in.lossEpoch;
        tiltGeneration_ = in.tiltGeneration;
        mirror_ = in.mirror;
        swapped_ = in.swapped;
        floorY_ = in.floorY;
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;

        // Process per-joint bypass/reset BEFORE duplicate suppression so
        // config/placement/profile/chair-sit handoffs never stall on duplicate ms.
        if (in.waistBypass) {
            waistTracker_.Reset();
            out.waist.bypassed = true;
        }
        if (in.chestBypass) {
            chestTracker_.Reset();
            out.chest.bypassed = true;
        }

        if (isDuplicate) {
            if (!spineCalibrated_ &&
                (in.waistBypass || in.chestBypass || !finiteRawAnchors ||
                 in.hipKind != JointTrackKind::Tracked ||
                 in.spineKind != JointTrackKind::Tracked ||
                 in.waistKind != JointTrackKind::Tracked ||
                 in.chestKind != JointTrackKind::Tracked)) {
                calibCount_ = 0;
                lastCalibMs_ = 0;
            }
            out.valid = true;
            out.duplicate = true;
            out.spineCalibrated = spineCalibrated_;
            out.spineLengthM = spineLengthM_;
            return out;
        }

        if (!spineCalibrated_) {
            UpdateSpineCalibration(in);
        }

        bool hasRatio = false;
        float ratio = 0.0f;
        if (spineCalibrated_ && spineLengthM_ > 0.0 &&
            in.hipKind == JointTrackKind::Tracked &&
            in.spineKind == JointTrackKind::Tracked) {
            if (finiteRawAnchors) {
                hasRatio = true;
                ratio = static_cast<float>(Distance(in.rawHip, in.rawSpine) / spineLengthM_);
            } else {
                hasRatio = true;
                ratio = std::numeric_limits<float>::quiet_NaN();
            }
        }

        if (!in.waistBypass) {
            out.waist.apply = true;
            out.waist.decision = waistTracker_.Observe(
                {in.timestampMs, in.waistPos, waistKind, hasRatio, ratio});
        }

        if (!in.chestBypass) {
            out.chest.apply = true;
            out.chest.decision = chestTracker_.Observe(
                {in.timestampMs, in.chestPos, chestKind, hasRatio, ratio});
        }

        out.valid = true;
        out.spineCalibrated = spineCalibrated_;
        out.spineLengthM = spineLengthM_;
        return out;
    }

    bool IsSpineCalibrated() const noexcept { return spineCalibrated_; }
    double SpineLengthM() const noexcept { return spineLengthM_; }

private:
    static bool IsFiniteVec(const Vec3f& v) noexcept {
        return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
    }

    static double Distance(const Vec3f& a, const Vec3f& b) noexcept {
        const double dx = static_cast<double>(a.x) - static_cast<double>(b.x);
        const double dy = static_cast<double>(a.y) - static_cast<double>(b.y);
        const double dz = static_cast<double>(a.z) - static_cast<double>(b.z);
        return std::hypot(std::hypot(dx, dy), dz);
    }

    static void SortValues(std::array<double, kSpineSamples>& arr) noexcept {
        for (std::size_t i = 1; i < kSpineSamples; ++i) {
            const double key = arr[i];
            std::size_t j = i;
            while (j > 0 && arr[j - 1] > key) {
                arr[j] = arr[j - 1];
                --j;
            }
            arr[j] = key;
        }
    }

    void UpdateSpineCalibration(const TorsoConfidenceInput& in) noexcept {
        const bool cleanSample =
            !in.waistBypass && !in.chestBypass &&
            in.hipKind == JointTrackKind::Tracked &&
            in.spineKind == JointTrackKind::Tracked &&
            in.waistKind == JointTrackKind::Tracked &&
            in.chestKind == JointTrackKind::Tracked &&
            IsFiniteVec(in.rawHip) && IsFiniteVec(in.rawSpine);
        if (!cleanSample) {
            calibCount_ = 0;
            lastCalibMs_ = 0;
            return;
        }

        const double len = Distance(in.rawHip, in.rawSpine);
        if (!std::isfinite(len) || len < kMinSpineM || len > kMaxSpineM) {
            calibCount_ = 0;
            lastCalibMs_ = 0;
            return;
        }

        if (calibCount_ > 0 && (in.timestampMs < lastCalibMs_ || (in.timestampMs - lastCalibMs_) > kMaxCalibGapMs)) {
            calibCount_ = 0;
        }
        calibSamples_[calibCount_++] = len;
        lastCalibMs_ = in.timestampMs;

        if (calibCount_ < kSpineSamples) return;

        std::array<double, kSpineSamples> sorted = calibSamples_;
        SortValues(sorted);
        const double median = sorted[kSpineSamples / 2];
        const double span = sorted[kSpineSamples - 1] - sorted[0];

        std::array<double, kSpineSamples> deviations{};
        for (std::size_t i = 0; i < kSpineSamples; ++i) {
            deviations[i] = std::fabs(calibSamples_[i] - median);
        }
        SortValues(deviations);
        const double mad = deviations[kSpineSamples / 2];

        if (std::isfinite(median) && median >= kMinSpineM && median <= kMaxSpineM &&
            std::isfinite(span) && span <= kMaxSpineSpanM &&
            std::isfinite(mad) && mad <= kMaxSpineMadM) {
            spineCalibrated_ = true;
            spineLengthM_ = median;
        } else {
            calibCount_ = 0;
            lastCalibMs_ = 0;
        }
    }

    bool hasContext_ = false;
    uint32_t trackingId_ = 0;
    uint64_t lossEpoch_ = 0;
    uint64_t tiltGeneration_ = 0;
    bool mirror_ = false;
    bool swapped_ = false;
    double floorY_ = 0.0;
    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    bool spineCalibrated_ = false;
    double spineLengthM_ = 0.0;
    std::size_t calibCount_ = 0;
    uint64_t lastCalibMs_ = 0;
    std::array<double, kSpineSamples> calibSamples_{};
    JointConfidenceTracker waistTracker_{};
    JointConfidenceTracker chestTracker_{};
};

} // namespace vrfusion_fbt
