// This standalone test relies on assert for checks and exercise calls.
#ifdef NDEBUG
#undef NDEBUG
#endif
#include "multipose_fbt_calibration.h"
#include <cassert>
#include <cmath>
#include <cstdio>

using namespace vrfusion;

static MultiPoseSample MakePose(CalibrationPoseKind kind, uint64_t ts,
                                float hipDrop, float footSepDelta,
                                const FbtOffsets& trueOffsets,
                                bool mirror = false, bool swapped = false) {
    MultiPoseSample s{};
    s.kind = kind;
    s.timestampMs = ts;
    s.poseValid = true;
    s.mirror = mirror;
    s.swapped = swapped;

    const FbtFrame id{{1.0f, 0.0f, 0.0f}, {0.0f, 1.0f, 0.0f}, {0.0f, 0.0f, -1.0f}};
    for (size_t i = 0; i < 8; ++i) {
        s.axes[i] = id;
    }
    const float baseHipY = 0.95f - hipDrop;
    s.joints[0] = {0.0f, baseHipY, 0.0f};
    s.proximal[0] = {0.0f, baseHipY + 0.25f, 0.0f};
    s.joints[1] = {0.0f, baseHipY + 0.35f, 0.0f};
    s.proximal[1] = {0.0f, baseHipY + 0.60f, 0.0f};
    s.joints[2] = {-0.12f - 0.5f * footSepDelta, 0.05f, 0.0f};
    s.proximal[2] = {-0.12f, 0.48f - 0.5f * hipDrop, 0.0f};
    s.joints[3] = {0.12f + 0.5f * footSepDelta, 0.05f, 0.0f};
    s.proximal[3] = {0.12f, 0.48f - 0.5f * hipDrop, 0.0f};
    s.joints[4] = {-0.12f, 0.48f - 0.5f * hipDrop, 0.0f};
    s.proximal[4] = {-0.12f, baseHipY, 0.0f};
    s.joints[5] = {0.12f, 0.48f - 0.5f * hipDrop, 0.0f};
    s.proximal[5] = {0.12f, baseHipY, 0.0f};
    s.joints[6] = {-0.45f, baseHipY + 0.42f, 0.0f};
    s.proximal[6] = {-0.20f, baseHipY + 0.42f, 0.0f};
    s.joints[7] = {0.45f, baseHipY + 0.42f, 0.0f};
    s.proximal[7] = {0.20f, baseHipY + 0.42f, 0.0f};

    for (size_t i = 0; i < 8; ++i) {
        s.targets[i] = {
            s.joints[i].x + static_cast<float>(trueOffsets[i][0]) * 0.01f,
            s.joints[i].y + static_cast<float>(trueOffsets[i][1]) * 0.01f,
            s.joints[i].z - static_cast<float>(trueOffsets[i][2]) * 0.01f
        };
    }
    return s;
}

static void FeedPose(MultiPoseFbtCalibrator& cal, CalibrationPoseKind kind, uint64_t startTs,
                     float hipDrop, float footSepDelta, const FbtOffsets& offs,
                     bool mirror = false, bool swapped = false) {
    bool completed = false;
    for (unsigned k = 0; k < 6; ++k) {
        completed = cal.Observe(MakePose(kind, startTs + k * 33, hipDrop, footSepDelta, offs, mirror, swapped));
    }
    assert(completed);
}

int main() {
    const FbtProfile baseProfile{};
    const FbtOffsets priorOffsets{{{1, 0, 0}, {0, 0, 0}, {0, 0, 0}, {0, 0, 0},
                                   {0, 0, 0}, {0, 0, 0}, {0, 0, 0}, {0, 0, 0}}};
    const FbtOffsets targetOffsets{{{4, -2, 3}, {0, 3, -1}, {-2, 1, 2}, {2, 1, 2},
                                    {-1, 0, 4}, {1, 0, 4}, {-3, 2, 0}, {3, 2, 0}}};

    // 1. Clean multi-pose commit recovers exact cm offsets.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        FeedPose(cal, CalibrationPoseKind::TPose, 1000, 0.0f, 0.0f, targetOffsets);
        FeedPose(cal, CalibrationPoseKind::HalfSquat, 2000, 0.22f, 0.0f, targetOffsets);
        FeedPose(cal, CalibrationPoseKind::Step, 3000, 0.0f, 0.25f, targetOffsets);
        FbtProfile outP = baseProfile;
        FbtOffsets outO = priorOffsets;
        const auto rep = cal.Finalize(outP, outO);
        assert(rep.status == MultiPoseStatus::Ready);
        assert(rep.committed);
        assert(outO == targetOffsets);
        for (float rms : rep.trackerRmsM) assert(rms < 1e-4f);
    }

    // 2. Missing Step pose keeps prior profile/offsets untouched.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        FeedPose(cal, CalibrationPoseKind::TPose, 1000, 0.0f, 0.0f, targetOffsets);
        FeedPose(cal, CalibrationPoseKind::HalfSquat, 2000, 0.22f, 0.0f, targetOffsets);
        FbtProfile outP = {{10, 20, 0, 0, 15, 15, 5, 5}};
        FbtOffsets outO = priorOffsets;
        const auto rep = cal.Finalize(outP, outO);
        assert(rep.status == MultiPoseStatus::MissingPoses);
        assert(!rep.committed);
        assert(outO == priorOffsets);
        assert(outP[0] == 10 && outP[1] == 20);
    }

    // 3. Three identical T-poses cannot spoof HalfSquat/Step.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        FeedPose(cal, CalibrationPoseKind::TPose, 1000, 0.0f, 0.0f, targetOffsets);
        FeedPose(cal, CalibrationPoseKind::HalfSquat, 2000, 0.02f, 0.0f, targetOffsets);
        FeedPose(cal, CalibrationPoseKind::Step, 3000, 0.0f, 0.02f, targetOffsets);
        FbtProfile outP = baseProfile;
        FbtOffsets outO = priorOffsets;
        const auto rep = cal.Finalize(outP, outO);
        assert(rep.status == MultiPoseStatus::IndistinguishablePose);
        assert(!rep.committed);
        assert(outO == priorOffsets);
    }

    // 4. High residual across poses (drifting tracker #2) rejects atomically.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        FbtOffsets badStep = targetOffsets;
        badStep[2][0] += 14; // 14 cm discrepancy on step!
        FeedPose(cal, CalibrationPoseKind::TPose, 1000, 0.0f, 0.0f, targetOffsets);
        FeedPose(cal, CalibrationPoseKind::HalfSquat, 2000, 0.22f, 0.0f, targetOffsets);
        FeedPose(cal, CalibrationPoseKind::Step, 3000, 0.0f, 0.25f, badStep);
        FbtProfile outP = baseProfile;
        FbtOffsets outO = priorOffsets;
        const auto rep = cal.Finalize(outP, outO);
        assert(rep.status == MultiPoseStatus::HighResidual);
        assert(!rep.committed);
        assert((rep.badTrackerMask & (1u << 2)) != 0u);
        assert(outO == priorOffsets);
    }

    // 5. Out-of-range offset (>20 cm axis) rejects without mutating prior.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        FbtOffsets tooBig = targetOffsets;
        tooBig[0] = {24, 0, 0};
        FeedPose(cal, CalibrationPoseKind::TPose, 1000, 0.0f, 0.0f, tooBig);
        FeedPose(cal, CalibrationPoseKind::HalfSquat, 2000, 0.22f, 0.0f, tooBig);
        FeedPose(cal, CalibrationPoseKind::Step, 3000, 0.0f, 0.25f, tooBig);
        FbtProfile outP = baseProfile;
        FbtOffsets outO = priorOffsets;
        const auto rep = cal.Finalize(outP, outO);
        assert(rep.status == MultiPoseStatus::OffsetOutOfRange);
        assert(!rep.committed);
        assert((rep.badTrackerMask & 1u) != 0u);
        assert(outO == priorOffsets);
    }

    // 6. Ambiguous sudden jump (>12 cm single-step delta) blocked unless allowLargeDelta=true.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        FbtOffsets bigJump = targetOffsets;
        bigJump[1] = {0, 15, 0};
        FeedPose(cal, CalibrationPoseKind::TPose, 1000, 0.0f, 0.0f, bigJump);
        FeedPose(cal, CalibrationPoseKind::HalfSquat, 2000, 0.22f, 0.0f, bigJump);
        FeedPose(cal, CalibrationPoseKind::Step, 3000, 0.0f, 0.25f, bigJump);
        FbtProfile outP = baseProfile;
        FbtOffsets outO = priorOffsets;
        auto rep = cal.Finalize(outP, outO, false);
        assert(rep.status == MultiPoseStatus::Ambiguous);
        assert(!rep.committed);
        assert(outO == priorOffsets);

        rep = cal.Finalize(outP, outO, true);
        assert(rep.status == MultiPoseStatus::Ready && rep.committed);
        assert(outO == bigJump);
    }

    // 7. Mid-calibration mirror flip resets earlier pose captures.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        FeedPose(cal, CalibrationPoseKind::TPose, 1000, 0.0f, 0.0f, targetOffsets, false, false);
        assert(cal.CompletedPoseMask() == 0x1u);
        const bool ok = cal.Observe(MakePose(CalibrationPoseKind::HalfSquat, 2000, 0.22f, 0.0f, targetOffsets, true, false));
        assert(!ok);
        assert(cal.CompletedPoseMask() == 0u);
        assert(cal.Status() == MultiPoseStatus::Ambiguous);
    }

    // 8. Non-finite sample invalidates current pose capture cleanly.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        auto bad = MakePose(CalibrationPoseKind::TPose, 1000, 0.0f, 0.0f, targetOffsets);
        bad.targets[3].x = NAN;
        assert(!cal.Observe(bad));
        assert(cal.Status() == MultiPoseStatus::InvalidFrame);
        assert(cal.CompletedPoseMask() == 0u);
    }

    // A clock restart between poses must discard the previous epoch.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        FeedPose(cal, CalibrationPoseKind::TPose, 5000, 0, 0, targetOffsets);
        FeedPose(cal, CalibrationPoseKind::HalfSquat, 1000, 0.22f, 0, targetOffsets);
        FeedPose(cal, CalibrationPoseKind::Step, 2000, 0, 0.25f, targetOffsets);
        FbtProfile p{};
        p.fill(42);
        const auto before = p;
        auto o = priorOffsets;
        const auto missing = cal.Finalize(p, o);
        assert(!missing.committed && missing.completedPoseMask == 6u);
        assert(p == before && o == priorOffsets);
        FeedPose(cal, CalibrationPoseKind::TPose, 9000, 0, 0, targetOffsets);
        assert(cal.Finalize(p, o).committed && o == targetOffsets);
    }

    // A rejected future frame must not advance the capture clock.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        FeedPose(cal, CalibrationPoseKind::TPose, 1000, 0, 0, targetOffsets);
        auto bad = MakePose(CalibrationPoseKind::Step, UINT64_MAX, 0, 0, targetOffsets);
        bad.poseValid = false;
        assert(!cal.Observe(bad));
        FeedPose(cal, CalibrationPoseKind::HalfSquat, 2000, 0.22f, 0, targetOffsets);
        assert(cal.CompletedPoseMask() == 3u);
    }

    // A finite target can still exceed the integer conversion range.
    {
        MultiPoseFbtCalibrator cal;
        cal.Begin(baseProfile, priorOffsets);
        for (unsigned i = 0; i < 3; ++i) {
            for (unsigned k = 0; k < 6; ++k) {
                auto s = MakePose(static_cast<CalibrationPoseKind>(i), 1000 * i + 33 * k,
                    i == 1 ? 0.22f : 0.0f, i == 2 ? 0.25f : 0.0f, targetOffsets);
                s.targets[4].x = 1e12f;
                cal.Observe(s);
            }
        }
        FbtProfile p{};
        auto o = priorOffsets;
        const auto bad = cal.Finalize(p, o, true);
        assert(!bad.committed && bad.status == MultiPoseStatus::OffsetOutOfRange);
        assert(bad.badTrackerMask == (1u << 4) && o == priorOffsets);
    }
    std::printf("MULTIPOSE_FBT_CALIBRATION_PASS\n");
    return 0;
}
