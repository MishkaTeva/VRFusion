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

    // 2. NaN / negative / huge bogus outliers are ignored; backward clock resets safely.
    {
        KinectFrameBudget b;
        b.ObserveSkeletonWorkMs(100, 20.0);
        b.ObserveSkeletonWorkMs(133, 20.0);
        b.ObserveSkeletonWorkMs(166, std::numeric_limits<double>::quiet_NaN());
        b.ObserveSkeletonWorkMs(199, -5.0);
        b.ObserveSkeletonWorkMs(232, 99999.0);
        assert(b.Tier() == AuxiliaryRateTier::Full30Hz);

        assert(b.ObserveSkeletonWorkMs(265, 20.0) == AuxiliaryRateTier::Half15Hz);
        assert(b.ObserveSkeletonWorkMs(200, 4.0) == AuxiliaryRateTier::Full30Hz);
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

    std::cout << "KINECT_FRAME_BUDGET_PASS\n";
    return 0;
}
