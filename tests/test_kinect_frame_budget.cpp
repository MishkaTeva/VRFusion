#include "kinect_frame_budget.h"

#include <cassert>
#include <iostream>
#include <limits>

int main() {
    using namespace vrfusion;

    // 1. Starts at Full30Hz, brief spikes (< 3 consecutive) do not throttle.
    {
        KinectFrameBudget b;
        assert(b.Tier() == AuxiliaryRateTier::Full30Hz);
        assert(b.MinAuxIntervalMs() == 0);
        assert(b.ObserveSkeletonWorkMs(100, 15.0) == AuxiliaryRateTier::Full30Hz);
        assert(b.ObserveSkeletonWorkMs(133, 15.0) == AuxiliaryRateTier::Full30Hz);
        // Hysteresis band (10 ms) resets overStreak without escalating.
        assert(b.ObserveSkeletonWorkMs(166, 10.0) == AuxiliaryRateTier::Full30Hz);
        assert(b.ObserveSkeletonWorkMs(199, 15.0) == AuxiliaryRateTier::Full30Hz);
        assert(b.ObserveSkeletonWorkMs(232, 15.0) == AuxiliaryRateTier::Full30Hz);
        // Duplicate timestamp does not count as #3.
        assert(b.ObserveSkeletonWorkMs(232, 15.0) == AuxiliaryRateTier::Full30Hz);
        // Actual #3 -> Half15Hz.
        assert(b.ObserveSkeletonWorkMs(265, 15.0) == AuxiliaryRateTier::Half15Hz);
        assert(b.MinAuxIntervalMs() == 66);

        // Cooldown prevents immediate jump to Low10Hz within 1000 ms.
        assert(b.ObserveSkeletonWorkMs(300, 18.0) == AuxiliaryRateTier::Half15Hz);
        assert(b.ObserveSkeletonWorkMs(333, 18.0) == AuxiliaryRateTier::Half15Hz);
        assert(b.ObserveSkeletonWorkMs(400, 18.0) == AuxiliaryRateTier::Half15Hz);
        // After cooldown (>= 1265 ms), drops to Low10Hz.
        assert(b.ObserveSkeletonWorkMs(1265, 18.0) == AuxiliaryRateTier::Low10Hz);
        assert(b.MinAuxIntervalMs() == 100);

        // Auxiliary gate respects 100 ms spacing cleanly.
        assert(b.AllowAuxiliary(2000));
        assert(!b.AllowAuxiliary(2050));
        assert(!b.AllowAuxiliary(2099));
        assert(b.AllowAuxiliary(2100));

        // Recovers step-by-step only after 10 healthy frames + 2000 ms cooldown.
        uint64_t t = 3300;
        for (int i = 0; i < 9; ++i, t += 33) {
            assert(b.ObserveSkeletonWorkMs(t, 4.0) == AuxiliaryRateTier::Low10Hz);
        }
        assert(b.ObserveSkeletonWorkMs(t, 4.0) == AuxiliaryRateTier::Half15Hz);
        t += 2100;
        for (int i = 0; i < 9; ++i, t += 33) {
            assert(b.ObserveSkeletonWorkMs(t, 4.0) == AuxiliaryRateTier::Half15Hz);
        }
        assert(b.ObserveSkeletonWorkMs(t, 4.0) == AuxiliaryRateTier::Full30Hz);
    }

    // 2. Invalid measurements break consecutive streaks. A backward clock
    // cannot restore full auxiliary work or admit an early conversion.
    {
        KinectFrameBudget b;
        b.ObserveSkeletonWorkMs(100, 20.0);
        b.ObserveSkeletonWorkMs(133, 20.0);
        b.ObserveSkeletonWorkMs(166, std::numeric_limits<double>::quiet_NaN());
        b.ObserveSkeletonWorkMs(199, -5.0);
        b.ObserveSkeletonWorkMs(232, 99999.0);
        assert(b.Tier() == AuxiliaryRateTier::Full30Hz);

        assert(b.ObserveSkeletonWorkMs(265, 20.0) == AuxiliaryRateTier::Full30Hz);
        assert(b.ObserveSkeletonWorkMs(298, 20.0) == AuxiliaryRateTier::Full30Hz);
        assert(b.ObserveSkeletonWorkMs(331, 20.0) == AuxiliaryRateTier::Half15Hz);
        assert(b.AllowAuxiliary(340));
        assert(b.ObserveSkeletonWorkMs(200, 4.0) == AuxiliaryRateTier::Half15Hz);
        assert(!b.AllowAuxiliary(201, false));
        assert(!b.AllowAuxiliary(339));
        assert(!b.AllowAuxiliary(405));
        assert(b.AllowAuxiliary(406));
        // A later auxiliary observation fences delayed skeleton measurements.
        assert(b.ObserveSkeletonWorkMs(400, 4.0) == AuxiliaryRateTier::Half15Hz);
        for (uint64_t t = 2500; t < 2599; t += 33)
            assert(b.ObserveSkeletonWorkMs(t, 4.0) == AuxiliaryRateTier::Half15Hz);
        b.ObserveSkeletonWorkMs(2599, std::numeric_limits<double>::quiet_NaN());
        // A repeated timestamp cannot turn an invalid sample into healthy work.
        assert(b.ObserveSkeletonWorkMs(2599, 4.0) == AuxiliaryRateTier::Half15Hz);
        for (uint64_t i = 0; i < 9; ++i)
            assert(b.ObserveSkeletonWorkMs(2632 + i * 33, 4.0) == AuxiliaryRateTier::Half15Hz);
        assert(b.ObserveSkeletonWorkMs(2929, 4.0) == AuxiliaryRateTier::Full30Hz);
    }

    // 3. Missing/failed frames cannot complete either consecutive streak.
    // In particular, quick read failures must not restore optional work.
    {
        KinectFrameBudget b;
        b.ObserveSkeletonWorkMs(100, 15);
        b.ObserveSkeletonWorkMs(140, 15);
        b.InterruptSkeletonWork();
        b.ObserveSkeletonWorkMs(180, 15);
        assert(b.ObserveSkeletonWorkMs(220, 15) == AuxiliaryRateTier::Full30Hz);
        assert(b.ObserveSkeletonWorkMs(260, 15) == AuxiliaryRateTier::Half15Hz);
        b.ObserveSkeletonWorkMs(1300, 15);
        b.ObserveSkeletonWorkMs(1340, 15);
        assert(b.ObserveSkeletonWorkMs(1380, 15) == AuxiliaryRateTier::Low10Hz);
        assert(b.AllowAuxiliary(3400));
        for (uint64_t t = 3440; t < 3840; t += 40) {
            b.InterruptSkeletonWork();
            assert(b.Tier() == AuxiliaryRateTier::Low10Hz);
        }
        // Interrupted streak preserves prior committed auxiliary spacing.
        assert(!b.AllowAuxiliary(3440, false));
        assert(b.AllowAuxiliary(3500, false));
        assert(b.AllowAuxiliary(3500, false));
        assert(b.AllowAuxiliary(3500));
        assert(!b.AllowAuxiliary(3501));
        for (int i = 0; i < 9; ++i)
            assert(b.ObserveSkeletonWorkMs(3900 + 40*i, 4) == AuxiliaryRateTier::Low10Hz);
        b.InterruptSkeletonWork();
        for (int i = 0; i < 9; ++i)
            assert(b.ObserveSkeletonWorkMs(4300 + 40*i, 4) == AuxiliaryRateTier::Low10Hz);
        assert(b.ObserveSkeletonWorkMs(4660, 4) == AuxiliaryRateTier::Half15Hz);
        b.InterruptSkeletonWork();
        for (int i = 0; i < 9; ++i)
            assert(b.ObserveSkeletonWorkMs(6700 + 40*i, 4) == AuxiliaryRateTier::Half15Hz);
        assert(b.ObserveSkeletonWorkMs(7060, 4) == AuxiliaryRateTier::Full30Hz);
    }

    // Both clock callers share the high-water fence. A probe that is not
    // committed still observes present time, but may be repeated at that
    // tick and does not consume any conversion spacing.
    {
        KinectFrameBudget b;
        const uint64_t max = std::numeric_limits<uint64_t>::max();
        b.ObserveSkeletonWorkMs(max - 300, 20);
        b.ObserveSkeletonWorkMs(max - 250, 20);
        assert(b.ObserveSkeletonWorkMs(max - 200, 20) == AuxiliaryRateTier::Half15Hz);
        assert(b.AllowAuxiliary(max - 150));
        assert(b.AllowAuxiliary(max - 70, false));
        assert(!b.AllowAuxiliary(max - 71));
        assert(b.AllowAuxiliary(max - 70, false));
        assert(b.AllowAuxiliary(max - 70));
        assert(!b.AllowAuxiliary(max - 69));
        assert(b.AllowAuxiliary(max));
        assert(b.ObserveSkeletonWorkMs(0, 4) == AuxiliaryRateTier::Half15Hz);
        assert(!b.AllowAuxiliary(0));
        b.Reset(); // explicitly new sensor/run
        assert(b.Tier() == AuxiliaryRateTier::Full30Hz);
        assert(b.AllowAuxiliary(0));
    }

    // G1: optional conversion is admitted at the actual attempt timestamp,
    // not the earlier skeleton completion tick. Pending skeleton work never
    // consumes optional spacing; even an unsuccessful admitted conversion
    // has consumed CPU work and is paced from the real attempt.
    {
        KinectFrameBudget b;
        b.ObserveSkeletonWorkMs(100, 15);
        b.ObserveSkeletonWorkMs(133, 15);
        b.ObserveSkeletonWorkMs(166, 15);
        assert(b.AllowAuxiliary(170, false, false)); // earlier probe
        assert(!b.AllowAuxiliary(190, true, true)); // a skeleton arrived
        assert(b.AllowAuxiliary(200, true, false)); // actual conversion attempt
        assert(!b.AllowAuxiliary(265, true, false)); // 65, not 95 ms
        assert(!b.AllowAuxiliary(266, true, true));
        assert(b.AllowAuxiliary(266, true, false));
        assert(!b.AllowAuxiliary(267, false, true));
        assert(!b.AllowAuxiliary(331, true, false));
        assert(b.AllowAuxiliary(332, true, false));
    }

    std::cout << "KINECT_FRAME_BUDGET_PASS\n";
    return 0;
}
