#include "throw_velocity_history.h"
#include "grip_profile_preview.h"

#undef NDEBUG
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
        assert(h.Size() == 0 && !h.EstimateRelease(true, 1, 170).valid);
        assert(!h.Observe(true, 1, 160, {2.0, 0.0, 0.0}, true)); // same invalid stamp
        assert(h.Observe(true, 1, 180, {1.5, 0.0, 0.0}, true));
        const auto est = h.EstimateRelease(true, 1, 190);
        assert(est.valid && est.usedSamples == 1 && near(est.velocity.x, 1.5));
    }

    // Each individual loss clears history, including a same-stamp invalid sample.
    {
        ThrowVelocityHistory h;
        assert(h.Observe(true, 9, 100, {3.0, 0.0, 0.0}, true));
        assert(!h.Observe(true, 9, 100, {3.0, 0.0, 0.0}, false));
        assert(!h.EstimateRelease(true, 9, 101).valid);
        assert(h.Observe(true, 9, 110, {2.0, 0.0, 0.0}, true));
        assert(!h.Observe(true, 9, 120, {13.0, 0.0, 0.0}, true));
        assert(!h.EstimateRelease(true, 9, 121).valid);
        assert(!h.Observe(true, 9, 119, {2.0, 0.0, 0.0}, true)); // delayed replay
        assert(!h.Observe(true, 9, 130, {2.0, 0.0, 0.0}, true)); // sticky fault
        h.Reset();
        assert(h.Observe(true, 10, 130, {2.0, 0.0, 0.0}, true));
        assert(h.EstimateRelease(true, 10, 140).valid);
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

        assert(!h.Observe(true, 3, 110, {0.5, 0.0, 0.0}, true)); // backward retires epoch
        assert(h.Size() == 0 && !h.EstimateRelease(true, 3, 115).valid);
        assert(!h.Observe(true, 3, 130, {0.5, 0.0, 0.0}, true));
        assert(h.Observe(true, 4, 110, {0.5, 0.0, 0.0}, true));
        const auto est = h.EstimateRelease(true, 4, 115);
        assert(est.valid && near(est.velocity.x, 0.5));
        assert(!h.Observe(true, 0, 140, {2.0, 0.0, 0.0}, true));
        assert(!h.EstimateRelease(true, 4, 140).valid);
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

    // At a delayed release, neither future samples nor evicted data count.
    {
        ThrowVelocityHistory h;
        const auto end = std::numeric_limits<uint64_t>::max();
        for (size_t i = 0; i <= ThrowVelocityHistory::kCapacity; ++i) {
            const auto time = end - (ThrowVelocityHistory::kCapacity - i);
            assert(h.Observe(true, 7, time, {i == 1 ? 2.0 : -3.0, 0, 0}, true));
        }
        const auto evicted = end - ThrowVelocityHistory::kCapacity;
        assert(!h.EstimateRelease(true, 7, evicted).valid);
        const auto first = h.EstimateRelease(true, 7, evicted + 1);
        assert(first.valid && first.usedSamples == 1 && near(first.velocity.x, 2.0));
        assert(h.EstimateRelease(true, 7, end).usedSamples == ThrowVelocityHistory::kCapacity);
        // Even a rejected first sample in a new epoch must retire the old hand.
        assert(!h.Observe(true, 8, end, {}, false));
        assert(h.Size() == 0 && !h.EstimateRelease(true, 7, end).valid);
    }

    // R2 local virtual grip geometry: no change of input/velocity or raw pose.
    {
        using namespace vrfusion::grip_profile_preview;
        using H = HandFrame<Hand::Left>;
        using G = GripFrame<Hand::Left>;
        Scope selected{1,2,3,4,5,Provenance::Synthetic};
        Pose<Hand::Left> pose{selected,1,100,true,{1,2,3},
            TaggedQuat<PreviewReference,H>::FromAxisAngle({0,0,1},{1.5707963267948966})};
        Profile<Hand::Left> profile{selected,{.1,0,0},
            TaggedQuat<H,G>::FromComponents(1,0,0,0)};
        const auto off=Evaluate(false,selected,pose,profile,110);
        assert(off.status==Status::Off&&!off.position&&!off.orientation&&!off.runtimeApplied);
        auto preview=Evaluate(true,selected,pose,profile,110);
        assert(preview.status==Status::Preview&&preview.position&&preview.orientation&&!preview.runtimeApplied);
        assert(near(preview.position->x,1)&&near(preview.position->y,2.1)&&near(preview.position->z,3));
        const auto original=preview.orientation->Rotate(TaggedVec3<G,UnitDirection>{1,0,0});
        assert(near(original.x,0)&&near(original.y,1));
        profile.localOffset={};
        assert(Evaluate(true,selected,pose,profile,110).status==Status::Off);
        profile.localRotation=TaggedQuat<H,G>::FromAxisAngle({0,0,1},{.2});
        auto rotated=Evaluate(true,selected,pose,profile,110);
        assert(rotated.orientation&&rotated.position);
        const auto direction=rotated.orientation->Rotate(TaggedVec3<G,UnitDirection>{1,0,0});
        assert(near(direction.x,-std::sin(.2))&&near(direction.y,std::cos(.2)));
        profile.localRotation=TaggedQuat<H,G>::FromAxisAngle({0,0,1},{.6});
        assert(Evaluate(true,selected,pose,profile,110).status==Status::Unknown);
        profile.localRotation=TaggedQuat<H,G>::FromComponents(1,0,0,0);
        profile.localOffset={.16,0,0};
        assert(Evaluate(true,selected,pose,profile,110).status==Status::Unknown);
        profile.localOffset={.1,0,0};
        assert(Evaluate(true,selected,pose,profile,200).status==Status::Unknown);
        assert(Evaluate(true,selected,pose,profile,99).status==Status::Unknown);
        pose.measured=false;assert(Evaluate(true,selected,pose,profile,110).status==Status::Unknown);
        pose.measured=true;profile.scope.owner=5;
        assert(Evaluate(true,selected,pose,profile,110).status==Status::Unknown);
    }
    // Duplicate timestamp is ignored without wiping history; speed boundary is exact.
    {
        ThrowVelocityHistory h;
        assert(h.Observe(true, 11, 500, {11.0, 0.0, 0.0}, true));
        assert(!h.Observe(true, 11, 500, {3.0, 0.0, 0.0}, true));
        const auto kept = h.EstimateRelease(true, 11, 510);
        assert(kept.valid && kept.usedSamples == 1 && near(kept.velocity.x, 11.0));
        assert(h.Observe(true, 11, 520, {12.0, 0.0, 0.0}, true));
        assert(h.EstimateRelease(true, 11, 525).valid);
        assert(!h.Observe(true, 11, 530, {12.001, 0.0, 0.0}, true));
        assert(h.Size() == 0 && !h.EstimateRelease(true, 11, 530).valid);
    }

    std::cout << "THROW_VELOCITY_HISTORY_PASS\n";
    return 0;
}
