#include "comfort_vignette.h"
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

    std::printf("COMFORT_VIGNETTE_PASS\n");
    return 0;
}
