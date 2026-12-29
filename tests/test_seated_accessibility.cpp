#include "seated_accessibility.h"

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
    using namespace vrfusion;

    // 1. Disabled stays exact zero.
    {
        SeatedAccessibility s;
        auto o = s.Update({false, false, 100, -1.0, 1.0});
        assert(!o.active && o.virtualHeightMeters == 0.0 && o.virtualLeanDeg == 0.0);
    }

    // 2. Smooth crouch & lean, strictly clamped, zero drift on deadzone/idle, dt capped at 100 ms.
    {
        SeatedAccessibility s;
        assert(near(s.Update({true, false, 0, -1.0, 1.0}).virtualHeightMeters, 0.0)); // seed
        auto o = s.Update({true, false, 100, -1.0, 1.0});
        assert(o.active && near(o.virtualHeightMeters, -0.06, 1e-6) && near(o.virtualLeanDeg, 3.5, 1e-6));

        // 5-second stall caps integration step to 100 ms (no teleport!).
        o = s.Update({true, false, 5100, -1.0, 1.0});
        assert(near(o.virtualHeightMeters, -0.12, 1e-6) && near(o.virtualLeanDeg, 7.0, 1e-6));

        // Small stick noise inside deadzone (< 0.08) produces exact zero drift.
        const auto hold = s.Update({true, false, 5200, 0.05, -0.05});
        assert(hold.virtualHeightMeters == o.virtualHeightMeters && hold.virtualLeanDeg == o.virtualLeanDeg);

        // Clamp lower height and upper lean.
        for (uint64_t t = 5300; t <= 7300; t += 100) {
            o = s.Update({true, false, t, -1.0, 1.0});
        }
        assert(near(o.virtualHeightMeters, SeatedAccessibility::kMinHeightM));
        assert(near(o.virtualLeanDeg, SeatedAccessibility::kMaxLeanDeg));

        // NaN axis ignored without drifting.
        const auto bad = s.Update({true, false, 7400, std::numeric_limits<double>::quiet_NaN(), 0.0});
        assert(near(bad.virtualHeightMeters, SeatedAccessibility::kMinHeightM));

        // Instant neutral reset.
        const auto reset = s.Update({true, true, 7500, -1.0, 1.0});
        assert(!reset.active && reset.virtualHeightMeters == 0.0 && reset.virtualLeanDeg == 0.0);
    }

    // 3. Backward clock resets safely to neutral.
    {
        SeatedAccessibility s;
        s.Update({true, false, 1000, 1.0, -1.0});
        s.Update({true, false, 1100, 1.0, -1.0});
        assert(s.Current().active);
        const auto back = s.Update({true, false, 1050, 1.0, -1.0});
        assert(!back.active && back.virtualHeightMeters == 0.0 && back.virtualLeanDeg == 0.0);
    }

    std::cout << "SEATED_ACCESSIBILITY_PASS\n";
    return 0;
}
