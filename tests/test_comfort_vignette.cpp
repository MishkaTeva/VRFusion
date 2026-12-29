#include "comfort_vignette.h"
// Keep test assertions active in optimized builds too.
#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cmath>
#include <cstdio>

using namespace vrfusion;

int main() {
    ComfortVignettePolicy v;

    // 1. Default OFF forces zero alpha even on tracking loss.
    {
        ComfortVignetteInput in{};
        in.enabled = false;
        in.trackingLost = true;
        in.stickTurnRateNorm = 1.0f;
        const auto out = v.Update(in);
        assert(out.alpha == 0.0f && !out.active);
    }

    // 2. Smooth attack and hard cap <= 0.65 (preserves safety alerts).
    {
        v.Reset();
        ComfortVignetteInput in{};
        in.enabled = true;
        in.configuredStrength = 0.99f; // Over-cap request must clamp.
        in.stickTurnRateNorm = 1.0f;
        in.timestampMs = 1000;
        auto out = v.Update(in);
        assert(out.alpha == 0.0f);

        in.timestampMs = 1060;
        out = v.Update(in);
        assert(out.alpha > 0.2f && out.alpha <= ComfortVignettePolicy::kMaxSafeAlpha);
        assert(out.preservesSafetyAlerts);

        in.timestampMs = 1140;
        out = v.Update(in);
        assert(std::fabs(out.alpha - ComfortVignettePolicy::kMaxSafeAlpha) < 1e-5f);
        assert(out.innerRadius < 0.7f);
    }

    // 3. Smooth release to zero once motion stops.
    {
        ComfortVignetteInput in{};
        in.enabled = true;
        in.configuredStrength = 0.55f;
        in.stickTurnRateNorm = 0.0f;
        in.timestampMs = 1220;
        auto out = v.Update(in);
        assert(out.alpha > 0.0f && out.alpha < ComfortVignettePolicy::kMaxSafeAlpha);

        in.timestampMs = 1320;
        out = v.Update(in);
        in.timestampMs = 1420;
        out = v.Update(in);
        assert(out.alpha == 0.0f && !out.active);
    }

    // 4. RECONNECTING triggers vignette cleanly, NaN resets to 0.
    {
        v.Reset();
        ComfortVignetteInput in{};
        in.enabled = true;
        in.reconnecting = true;
        in.timestampMs = 2000;
        v.Update(in);
        in.timestampMs = 2080;
        assert(v.Update(in).alpha > 0.3f);

        in.stickTurnRateNorm = NAN;
        const auto reset = v.Update(in);
        assert(reset.alpha == 0.0f && !reset.active);
    }

    // 5. Duplicate timestamp is immutable (no flash-to-zero snap mid-vignette).
    {
        v.Reset();
        ComfortVignetteInput in{};
        in.enabled = true;
        in.trackingLost = true;
        in.configuredStrength = 0.50f;
        in.timestampMs = 3000;
        v.Update(in);
        in.timestampMs = 3100;
        const auto active = v.Update(in);
        assert(active.alpha > 0.45f && active.preservesSafetyAlerts);
        // Same timestamp with cleared loss MUST hold exact prior alpha.
        in.trackingLost = false;
        in.stickTurnRateNorm = 0.0f;
        const auto dup = v.Update(in);
        assert(std::fabs(dup.alpha - active.alpha) < 1e-6f && dup.active);
    }
    // 6. Dual loss (tracking + reconnecting) stays active until BOTH recover, then fades cleanly.
    {
        v.Reset();
        ComfortVignetteInput in{};
        in.enabled = true;
        in.configuredStrength = 0.50f;
        in.trackingLost = true;
        in.reconnecting = true;
        in.timestampMs = 4000;
        v.Update(in);
        in.timestampMs = 4100;
        const auto both = v.Update(in);
        assert(std::fabs(both.alpha - 0.50f) < 1e-5f);
        in.trackingLost = false;
        in.timestampMs = 4200;
        assert(std::fabs(v.Update(in).alpha - 0.50f) < 1e-5f); // reconnecting still true
        in.reconnecting = false;
        in.timestampMs = 4300;
        const auto fading = v.Update(in);
        assert(fading.alpha > 0.0f && fading.alpha < 0.50f);
        in.timestampMs = 4400;
        assert(v.Update(in).alpha == 0.0f);
    }
    // 7. Opt-out mid-vignette, clock rollback, negative/zero/NaN strength, and stale gap clear cleanly.
    {
        v.Reset();
        ComfortVignetteInput in{};
        in.enabled = true;
        in.trackingLost = true;
        in.timestampMs = 5000;
        v.Update(in);
        in.timestampMs = 5100;
        assert(v.Update(in).active);
        in.enabled = false;
        const auto off = v.Update(in);
        assert(off.alpha == 0.0f && !off.active && off.preservesSafetyAlerts);
        in.enabled = true;
        in.configuredStrength = -0.3f;
        in.timestampMs = 5200;
        assert(v.Update(in).alpha == 0.0f);
        in.timestampMs = 5300;
        assert(v.Update(in).alpha == 0.0f);
        in.configuredStrength = NAN;
        in.timestampMs = 5400;
        assert(v.Update(in).alpha == 0.0f);
        in.configuredStrength = 0.5f;
        in.timestampMs = 5500;
        v.Update(in);
        in.timestampMs = 5600;
        assert(v.Update(in).active);
        // Stale gap (>1000 ms) with recovered tracking drops stale vignette immediately.
        in.trackingLost = false;
        in.timestampMs = 7000;
        assert(v.Update(in).alpha == 0.0f && !v.Update(in).active);
        // Clock rollback resets cleanly.
        in.trackingLost = true;
        in.timestampMs = 7100;
        assert(v.Update(in).active);
        in.timestampMs = 6999;
        assert(v.Update(in).alpha == 0.0f);
    }
    std::printf("COMFORT_VIGNETTE_PASS\n");
    return 0;
}
