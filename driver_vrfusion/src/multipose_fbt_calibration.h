#pragma once
#include "fbt_calibration.h"
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>

namespace vrfusion {

// B1: Multi-pose FBT calibration residual validator with atomic commit.
//
// Builds on fbt_calibration.h (FbtProfile, FbtOffsets, FbtFrame, ApplyFbtOffset).
// Standalone pure C++17 header: zero heap, zero OS/OpenVR/Kinect SDK deps.
// Thresholds (min pose counts, squat drop, step separation, RMS/spread limits)
// are conservative engineering hypotheses until calibrated on live Kinect data.

enum class CalibrationPoseKind : size_t {
    TPose = 0,
    HalfSquat = 1,
    Step = 2,
    Count = 3
};

enum class MultiPoseStatus : uint8_t {
    Idle = 0,
    Capturing,
    Ready,
    MissingPoses,
    IndistinguishablePose,
    HighResidual,
    OffsetOutOfRange,
    InvalidFrame,
    Ambiguous
};

inline const char* MultiPoseStatusName(MultiPoseStatus s) noexcept {
    switch (s) {
    case MultiPoseStatus::Capturing: return "capturing";
    case MultiPoseStatus::Ready: return "ready";
    case MultiPoseStatus::MissingPoses: return "missing_poses";
    case MultiPoseStatus::IndistinguishablePose: return "indistinguishable_pose";
    case MultiPoseStatus::HighResidual: return "high_residual";
    case MultiPoseStatus::OffsetOutOfRange: return "offset_out_of_range";
    case MultiPoseStatus::InvalidFrame: return "invalid_frame";
    case MultiPoseStatus::Ambiguous: return "ambiguous";
    default: return "idle";
    }
}

struct MultiPoseSample {
    CalibrationPoseKind kind = CalibrationPoseKind::TPose;
    uint64_t timestampMs = 0;
    bool poseValid = false;
    std::array<FbtPoint3, 8> joints{};
    std::array<FbtPoint3, 8> proximal{};
    std::array<FbtFrame, 8> axes{};
    // Desired anatomical anchor points in the same world frame as joints.
    std::array<FbtPoint3, 8> targets{};
    bool mirror = false;
    bool swapped = false;
};

struct MultiPoseReport {
    MultiPoseStatus status = MultiPoseStatus::Idle;
    uint8_t completedPoseMask = 0;
    unsigned badTrackerMask = 0;
    std::array<float, 8> trackerRmsM{};
    std::array<float, 8> trackerPoseSpreadM{};
    FbtOffsets proposedOffsets{};
    bool committed = false;
};

class MultiPoseFbtCalibrator {
public:
    static constexpr size_t kPoseCount = static_cast<size_t>(CalibrationPoseKind::Count);
    static constexpr uint8_t kRequiredPoseMask = 0x7u; // TPose | HalfSquat | Step
    static constexpr unsigned kMinSamplesPerPose = 6;
    static constexpr uint64_t kMinSpanMs = 150;
    static constexpr uint64_t kMaxGapMs = 400;
    static constexpr float kMaxSampleMotionM = 0.06f;
    static constexpr float kMinSquatDropM = 0.10f;
    static constexpr float kMinStepDeltaM = 0.12f;
    static constexpr float kMaxTrackerRmsM = 0.06f;
    static constexpr float kMaxPoseSpreadM = 0.05f;
    static constexpr int kMaxSingleStepOffsetDeltaCm = 12;

    void Reset() noexcept {
        *this = {};
    }

    void Begin(const FbtProfile& baseProfile, const FbtOffsets& priorOffsets) noexcept {
        Reset();
        baseProfile_ = baseProfile;
        priorOffsets_ = priorOffsets;
        active_ = true;
        lastStatus_ = MultiPoseStatus::Capturing;
    }

    MultiPoseStatus Status() const noexcept { return lastStatus_; }

    uint8_t CompletedPoseMask() const noexcept {
        uint8_t mask = 0;
        for (size_t p = 0; p < kPoseCount; ++p) {
            if (poses_[p].completed) mask |= static_cast<uint8_t>(1u << p);
        }
        return mask;
    }

    bool Observe(const MultiPoseSample& sample) noexcept {
        if (!active_) return false;
        // All poses share one capture clock. A rollback starts a new epoch,
        // even when the first frame in that epoch is invalid.
        if (sample.timestampMs < lastObservedMs_) {
            for (auto& acc : poses_) acc.Reset();
            hasMapping_ = false;
        }
        const size_t pIdx = static_cast<size_t>(sample.kind);
        if (pIdx >= kPoseCount) {
            lastStatus_ = MultiPoseStatus::InvalidFrame;
            return false;
        }
        PoseAccum& pose = poses_[pIdx];
        if (!sample.poseValid || !ValidateSample(sample)) {
            pose.Reset();
            lastStatus_ = MultiPoseStatus::InvalidFrame;
            return false;
        }

        if (hasMapping_) {
            if (sample.mirror != mirror_ || sample.swapped != swapped_) {
                // Mapping changed mid-calibration: restart all poses to prevent mixing frames.
                for (auto& acc : poses_) acc.Reset();
                hasMapping_ = false;
                lastStatus_ = MultiPoseStatus::Ambiguous;
                return false;
            }
        } else {
            mirror_ = sample.mirror;
            swapped_ = sample.swapped;
            hasMapping_ = true;
        }

        if (pose.count > 0) {
            if (sample.timestampMs <= pose.lastMs || (sample.timestampMs - pose.lastMs) > kMaxGapMs) {
                pose.Reset();
            } else if (!SampleClose(sample, pose.reference)) {
                pose.Reset();
            }
        }

        std::array<FbtPoint3, 8> residuals{};
        for (size_t i = 0; i < 8; ++i) {
            const FbtPoint3 base = FbtPoint(sample.joints[i], sample.proximal[i], baseProfile_[i]);
            const FbtPoint3 d = FbtSub(sample.targets[i], base);
            const FbtFrame& f = sample.axes[i];
            residuals[i] = {FbtDot(d, f.right), FbtDot(d, f.up), FbtDot(d, f.forward)};
            if (!FbtFinite(residuals[i])) {
                pose.Reset();
                lastStatus_ = MultiPoseStatus::InvalidFrame;
                return false;
            }
        }

        if (pose.count == 0) {
            pose.firstMs = sample.timestampMs;
            pose.reference = sample;
        }
        lastObservedMs_ = sample.timestampMs;
        pose.lastMs = sample.timestampMs;
        pose.count += 1;
        pose.hipYSum += sample.joints[0].y;
        const float footSep = HorizontalDist(sample.joints[2], sample.joints[3]);
        pose.footSepSum += footSep;
        const float footYDiff = std::fabs(sample.joints[2].y - sample.joints[3].y);
        pose.footYDiffSum += footYDiff;

        for (size_t i = 0; i < 8; ++i) {
            pose.resSum[i] = FbtAdd(pose.resSum[i], residuals[i]);
            pose.resSqSum[i] += FbtDot(residuals[i], residuals[i]);
        }

        if (pose.count >= kMinSamplesPerPose && (pose.lastMs - pose.firstMs) >= kMinSpanMs) {
            pose.completed = true;
        }
        lastStatus_ = MultiPoseStatus::Capturing;
        return pose.completed;
    }

    // Atomic commit: writes outProfile/outOffsets ONLY if every pose, geometry
    // discrimination, offset bound, RMS residual, and pose spread check passes.
    // On any failure, outProfile and outOffsets remain completely untouched.
    MultiPoseReport Finalize(FbtProfile& outProfile, FbtOffsets& outOffsets, bool allowLargeDelta = false) noexcept {
        MultiPoseReport report{};
        if (!active_) {
            report.status = MultiPoseStatus::Idle;
            return report;
        }
        report.completedPoseMask = CompletedPoseMask();
        if ((report.completedPoseMask & kRequiredPoseMask) != kRequiredPoseMask) {
            report.status = MultiPoseStatus::MissingPoses;
            lastStatus_ = report.status;
            return report;
        }

        // Validate base profile bounds before computing commit.
        for (int pct : baseProfile_) {
            if (pct < 0 || pct > 100) {
                report.status = MultiPoseStatus::InvalidFrame;
                lastStatus_ = report.status;
                return report;
            }
        }

        // Verify distinct poses so three identical standing captures cannot commit.
        const auto& tpose = poses_[static_cast<size_t>(CalibrationPoseKind::TPose)];
        const auto& squat = poses_[static_cast<size_t>(CalibrationPoseKind::HalfSquat)];
        const auto& step = poses_[static_cast<size_t>(CalibrationPoseKind::Step)];

        const float tHipY = tpose.hipYSum / static_cast<float>(tpose.count);
        const float sHipY = squat.hipYSum / static_cast<float>(squat.count);
        const float tFootSep = tpose.footSepSum / static_cast<float>(tpose.count);
        const float stFootSep = step.footSepSum / static_cast<float>(step.count);
        const float tFootYDiff = tpose.footYDiffSum / static_cast<float>(tpose.count);
        const float stFootYDiff = step.footYDiffSum / static_cast<float>(step.count);

        const float squatDrop = tHipY - sHipY;
        const float stepDelta = (std::max)(std::fabs(stFootSep - tFootSep), std::fabs(stFootYDiff - tFootYDiff));
        if (!std::isfinite(squatDrop) || !std::isfinite(stepDelta) ||
            squatDrop < kMinSquatDropM || stepDelta < kMinStepDeltaM) {
            report.status = MultiPoseStatus::IndistinguishablePose;
            lastStatus_ = report.status;
            return report;
        }

        FbtOffsets candidate{};
        unsigned totalSamples = 0;
        for (size_t p = 0; p < kPoseCount; ++p) totalSamples += poses_[p].count;
        if (totalSamples == 0) {
            report.status = MultiPoseStatus::MissingPoses;
            lastStatus_ = report.status;
            return report;
        }

        bool anyOutOfRange = false;
        bool anyHighResidual = false;
        bool anyAmbiguous = false;

        for (size_t i = 0; i < 8; ++i) {
            FbtPoint3 totalSum{};
            double totalSq = 0.0;
            for (size_t p = 0; p < kPoseCount; ++p) {
                totalSum = FbtAdd(totalSum, poses_[p].resSum[i]);
                totalSq += poses_[p].resSqSum[i];
            }
            const float invN = 1.0f / static_cast<float>(totalSamples);
            const FbtPoint3 meanM = FbtMul(totalSum, invN);
            // Guard lround before scaling an extreme or overflowed mean.
            constexpr float limitM = (FbtOffsetAxisMaxCm + 1) * 0.01f;
            if (!FbtFinite(meanM) || std::fabs(meanM.x) > limitM ||
                std::fabs(meanM.y) > limitM || std::fabs(meanM.z) > limitM) {
                anyOutOfRange = true;
                report.badTrackerMask |= (1u << i);
                continue;
            }
            const FbtOffset rounded{
                static_cast<int>(std::lround(meanM.x * 100.0f)),
                static_cast<int>(std::lround(meanM.y * 100.0f)),
                static_cast<int>(std::lround(meanM.z * 100.0f))
            };
            candidate[i] = rounded;

            if (!ValidFbtOffset(rounded)) {
                anyOutOfRange = true;
                report.badTrackerMask |= (1u << i);
            } else if (!allowLargeDelta && ValidFbtOffset(priorOffsets_[i])) {
                const int dx = std::abs(rounded[0] - priorOffsets_[i][0]);
                const int dy = std::abs(rounded[1] - priorOffsets_[i][1]);
                const int dz = std::abs(rounded[2] - priorOffsets_[i][2]);
                if (dx > kMaxSingleStepOffsetDeltaCm || dy > kMaxSingleStepOffsetDeltaCm || dz > kMaxSingleStepOffsetDeltaCm) {
                    anyAmbiguous = true;
                    report.badTrackerMask |= (1u << i);
                }
            }

            const FbtPoint3 roundedM{
                static_cast<float>(rounded[0]) * 0.01f,
                static_cast<float>(rounded[1]) * 0.01f,
                static_cast<float>(rounded[2]) * 0.01f
            };
            // Exact variance around quantized offset: E[|r - c|^2] = E[|r|^2] - 2*dot(E[r], c) + |c|^2.
            const double meanSqErr = (totalSq / static_cast<double>(totalSamples))
                - 2.0 * static_cast<double>(FbtDot(meanM, roundedM))
                + static_cast<double>(FbtDot(roundedM, roundedM));
            const float rms = static_cast<float>(std::sqrt((std::max)(0.0, meanSqErr)));
            report.trackerRmsM[i] = rms;

            float maxSpread = 0.0f;
            for (size_t p = 0; p < kPoseCount; ++p) {
                const FbtPoint3 pMean = FbtMul(poses_[p].resSum[i], 1.0f / static_cast<float>(poses_[p].count));
                const float spread = FbtLength(pMean, roundedM);
                if (spread > maxSpread) maxSpread = spread;
            }
            report.trackerPoseSpreadM[i] = maxSpread;

            if (!std::isfinite(rms) || !std::isfinite(maxSpread) ||
                rms > kMaxTrackerRmsM || maxSpread > kMaxPoseSpreadM) {
                anyHighResidual = true;
                report.badTrackerMask |= (1u << i);
            }
        }

        report.proposedOffsets = candidate;
        if (anyOutOfRange) {
            report.status = MultiPoseStatus::OffsetOutOfRange;
        } else if (anyHighResidual) {
            report.status = MultiPoseStatus::HighResidual;
        } else if (anyAmbiguous) {
            report.status = MultiPoseStatus::Ambiguous;
        } else {
            report.status = MultiPoseStatus::Ready;
            report.committed = true;
            outProfile = baseProfile_;
            outOffsets = candidate;
        }
        lastStatus_ = report.status;
        return report;
    }

private:
    struct PoseAccum {
        uint64_t firstMs = 0;
        uint64_t lastMs = 0;
        unsigned count = 0;
        bool completed = false;
        float hipYSum = 0.0f;
        float footSepSum = 0.0f;
        float footYDiffSum = 0.0f;
        MultiPoseSample reference{};
        std::array<FbtPoint3, 8> resSum{};
        std::array<double, 8> resSqSum{};

        void Reset() noexcept { *this = {}; }
    };

    static float HorizontalDist(const FbtPoint3& a, const FbtPoint3& b) noexcept {
        const float dx = a.x - b.x;
        const float dz = a.z - b.z;
        return std::sqrt(dx * dx + dz * dz);
    }

    static bool ValidateSample(const MultiPoseSample& s) noexcept {
        for (size_t i = 0; i < 8; ++i) {
            if (!FbtFinite(s.joints[i]) || !FbtFinite(s.proximal[i]) || !FbtFinite(s.targets[i])) {
                return false;
            }
            const float len = FbtLength(s.joints[i], s.proximal[i]);
            if (!std::isfinite(len) || len < 0.025f || len > 0.85f) return false;
            bool applied = false;
            (void)ApplyFbtOffset({}, {1, 0, 0}, s.axes[i], true, applied);
            if (!applied) return false;
        }
        return true;
    }

    static bool SampleClose(const MultiPoseSample& a, const MultiPoseSample& b) noexcept {
        for (size_t i = 0; i < 8; ++i) {
            if (FbtLength(a.joints[i], b.joints[i]) > kMaxSampleMotionM ||
                FbtLength(a.targets[i], b.targets[i]) > kMaxSampleMotionM) {
                return false;
            }
        }
        return true;
    }

    bool active_ = false;
    uint64_t lastObservedMs_ = 0;
    bool hasMapping_ = false;
    bool mirror_ = false;
    bool swapped_ = false;
    MultiPoseStatus lastStatus_ = MultiPoseStatus::Idle;
    FbtProfile baseProfile_{};
    FbtOffsets priorOffsets_{};
    std::array<PoseAccum, kPoseCount> poses_{};
};

} // namespace vrfusion
