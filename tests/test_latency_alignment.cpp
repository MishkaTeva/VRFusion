#include "latency_alignment.h"
#include <cassert>
#include <cmath>
#include <cstdio>

using namespace vrfusion;

int main() {
    KinectLatencyAligner aligner;

    // 1. Disabled returns exact unshifted position.
    {
        LatencyAlignInput in{};
        in.enabled = false;
        in.freshKinect = true;
        in.sampleTimeMs = 100;
        in.nowMs = 120;
        in.position = {1.0, 1.5, -0.5};
        in.velocityWorld = {1.0, 0.0, 0.0};
        const auto out = aligner.Align(in);
        assert(!out.compensated);
        assert(std::fabs(out.alignedPosition.x - 1.0) < 1e-12);
    }

    // 2. Normal lead compensates by bounded age with decay & attenuated residual velocity.
    {
        aligner.Reset();
        LatencyAlignInput in{};
        in.enabled = true;
        in.freshKinect = true;
        in.sampleTimeMs = 1000;
        in.nowMs = 1030;
        in.position = {0.0, 1.6, 0.0};
        in.velocityWorld = {1.0, 0.0, 0.0};
        const auto out = aligner.Align(in);
        assert(out.compensated);
        assert(std::fabs(out.appliedLeadMs - 30.0) < 1e-9);
        assert(out.alignedPosition.x > 0.01 && out.alignedPosition.x < 0.03);
        // Anti-double-prediction: residual velocity must be strictly < raw velocity.
        assert(out.residualVelocityForOpenVr.x > 0.0 && out.residualVelocityForOpenVr.x < 1.0);
    }

    // 3. Age capped at maxLeadMs (35 ms) and stale (>100 ms) drops to uncompensated.
    {
        aligner.Reset();
        LatencyAlignInput in{};
        in.enabled = true;
        in.freshKinect = true;
        in.sampleTimeMs = 1000;
        in.nowMs = 1070;
        in.position = {0.0, 1.6, 0.0};
        in.velocityWorld = {1.0, 0.0, 0.0};
        const auto out = aligner.Align(in);
        assert(out.compensated);
        assert(std::fabs(out.appliedLeadMs - 35.0) < 1e-9);
        assert(out.residualVelocityForOpenVr.x == 0.0);

        in.nowMs = 1120;
        const auto stale = aligner.Align(in);
        assert(!stale.compensated);
        assert(stale.residualVelocityForOpenVr.x == 0.0);
    }

    // 4. Step-stop reversal cancels extrapolation immediately.
    {
        aligner.Reset();
        LatencyAlignInput in{};
        in.enabled = true;
        in.freshKinect = true;
        in.sampleTimeMs = 1000;
        in.nowMs = 1020;
        in.position = {0.0, 1.6, 0.0};
        in.velocityWorld = {1.5, 0.0, 0.0};
        assert(aligner.Align(in).compensated);

        in.velocityWorld = {-0.8, 0.0, 0.0};
        const auto rev = aligner.Align(in);
        assert(!rev.compensated);
        assert(rev.alignedPosition.x == 0.0);
    }

    // 5. Tilt moving / mapping changed / NaN reset safely.
    {
        aligner.Reset();
        LatencyAlignInput in{};
        in.enabled = true;
        in.freshKinect = true;
        in.tiltMoving = true;
        in.sampleTimeMs = 1000;
        in.nowMs = 1020;
        in.position = {0.0, 1.6, 0.0};
        in.velocityWorld = {1.0, 0.0, 0.0};
        assert(!aligner.Align(in).compensated);

        in.tiltMoving = false;
        in.velocityWorld.x = NAN;
        assert(!aligner.Align(in).compensated);
    }

    std::printf("LATENCY_ALIGNMENT_PASS\n");
    return 0;
}
