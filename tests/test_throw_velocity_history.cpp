#include "throw_velocity_history.h"

#include <cassert>
#include <cmath>
#include <iostream>
#include <limits>

namespace {
bool near(double a, double b, double eps = 1e-6) {
    return std::fabs(a - b) <= eps;
}
} // namespace

int main() {
    using namespace vrfusion_fbt;

    // 1. Disabled mode never records or releases.
    {
        ThrowVelocityHistory h;
        assert(!h.Observe(false, 1, 100, {2.0, 0.0, 0.0}, true));
        assert(!h.EstimateRelease(false, 1, 110).valid);
        assert(h.Size() == 0);
    }

    // 2. Window clamping to [150, 250] ms.
    assert(ThrowVelocityHistory(50).WindowMs() == ThrowVelocityHistory::kMinWindowMs);
    assert(ThrowVelocityHistory(500).WindowMs() == ThrowVelocityHistory::kMaxWindowMs);
    assert(ThrowVelocityHistory(200).WindowMs() == 200);

    // 3. Recency-weighted estimate never exceeds max observed speed and ignores future samples.
    {
        ThrowVelocityHistory h(200);
        assert(h.Observe(true, 7, 100, {1.0, 0.0, 0.0}, true));
        assert(h.Observe(true, 7, 200, {3.0, 0.0, 0.0}, true));
        assert(h.Observe(true, 7, 250, {9.0, 0.0, 0.0}, true)); // Future relative to t=210.

        const auto est = h.EstimateRelease(true, 7, 210);
        assert(est.valid && est.usedSamples == 2);
        // Newer 3.0 m/s sample dominates older 1.0 m/s sample, strictly below 3.0 m/s.
        assert(est.velocity.x > 2.0 && est.velocity.x < 3.0);
        assert(near(est.velocity.y, 0.0) && near(est.velocity.z, 0.0));
    }

    // 4. Rejects INFERRED, duplicate timestamps, NaN, and implausible speed spikes (> 12 m/s).
    {
        ThrowVelocityHistory h(200);
        assert(h.Observe(true, 1, 100, {2.0, 0.0, 0.0}, true));
        assert(!h.Observe(true, 1, 100, {9.0, 0.0, 0.0}, true));     // duplicate timestamp
        assert(!h.Observe(true, 1, 120, {9.0, 0.0, 0.0}, false));    // INFERRED
        assert(!h.Observe(true, 1, 140, {15.0, 0.0, 0.0}, true));    // spike > 12 m/s
        assert(!h.Observe(true, 1, 160, {std::numeric_limits<double>::quiet_NaN(), 0, 0}, true));
        assert(h.Size() == 1);
        const auto est = h.EstimateRelease(true, 1, 170);
        assert(est.valid && est.usedSamples == 1 && near(est.velocity.x, 2.0));
    }

    // 5. Stale history (> 100 ms since newest sample) fails closed.
    {
        ThrowVelocityHistory h(200);
        h.Observe(true, 1, 100, {2.0, 0.0, 0.0}, true);
        assert(h.EstimateRelease(true, 1, 200).valid);  // exact 100 ms age
        assert(!h.EstimateRelease(true, 1, 201).valid); // 101 ms stale
    }

    // 6. Epoch change or backward clock jump immediately clears history.
    {
        ThrowVelocityHistory h(200);
        h.Observe(true, 2, 100, {2.0, 0.0, 0.0}, true);
        assert(!h.EstimateRelease(true, 3, 120).valid); // epoch mismatch
        assert(h.Observe(true, 3, 120, {1.0, 0.0, 0.0}, true));
        assert(h.Size() == 1); // old epoch cleared

        assert(h.Observe(true, 3, 110, {0.5, 0.0, 0.0}, true)); // backward resets, records fresh
        assert(h.Size() == 1);
        const auto est = h.EstimateRelease(true, 3, 115);
        assert(est.valid && near(est.velocity.x, 0.5));
    }

    // 7. Ring buffer wraparound preserves newest kCapacity samples cleanly.
    {
        ThrowVelocityHistory h(250);
        for (uint64_t i = 0; i < 30; ++i) {
            assert(h.Observe(true, 1, 100 + i * 10, {static_cast<double>(i % 5), 0.0, 0.0}, true));
        }
        assert(h.Size() == ThrowVelocityHistory::kCapacity);
        assert(h.EstimateRelease(true, 1, 395).valid);
    }

    std::cout << "THROW_VELOCITY_HISTORY_PASS\n";
    return 0;
}
