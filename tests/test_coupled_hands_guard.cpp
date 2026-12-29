#include "coupled_hands_guard.h"

#ifdef NDEBUG
#undef NDEBUG
#endif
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

    // 1. Disabled passthrough leaves hands exact.
    {
        CoupledHandsGuard g;
        const auto o = g.Observe({false, 100, {-0.02, 1.2, -0.3}, {0.02, 1.2, -0.3}, false, false});
        assert(!o.coupled && !o.isSynthetic && !o.ambiguous && near(o.left.x, -0.02));
    }

    // 2. Close + low confidence with NO prior confident pair fails closed as ambiguous.
    {
        CoupledHandsGuard g;
        const auto o = g.Observe({true, 100, {-0.03, 1.2, -0.3}, {0.03, 1.2, -0.3}, false, false});
        assert(!o.coupled && o.ambiguous && !o.isSynthetic && !g.IsCoupled());
    }

    // 3. Prior confident pair -> depth merge (<12 cm) enters coupled mode, marks synthetic,
    //    prevents L<->R label flip, and holds until >16 cm exit hysteresis.
    {
        CoupledHandsGuard g;
        // Confident baseline: left at -0.06, right at +0.06 (rel.x = +0.12).
        auto o = g.Observe({true, 100, {-0.06, 1.2, -0.3}, {0.06, 1.2, -0.3}, true, true});
        assert(!o.coupled && !o.isSynthetic && o.isFresh && g.HasConfidentRelative());

        // Hands swap noisily inside <12 cm while confidence drops.
        o = g.Observe({true, 133, {0.04, 1.2, -0.3}, {-0.04, 1.2, -0.3}, false, false, 0.25});
        assert(o.coupled && o.isSynthetic && o.isFresh && !o.ambiguous);
        assert(o.right.x > o.left.x); // L/R ordering preserved despite noisy swap!

        // Duplicate timestamp returns immutable prior output with isFresh=false.
        auto dup = g.Observe({true, 133, {5.0, 5.0, 5.0}, {-5.0, -5.0, -5.0}, false, false});
        assert(dup.coupled && !dup.isFresh && near(dup.left.x, o.left.x) && near(dup.right.x, o.right.x));

        // 14 cm (between 12 cm enter and 16 cm exit) stays coupled (hysteresis).
        o = g.Observe({true, 166, {-0.07, 1.2, -0.3}, {0.07, 1.2, -0.3}, false, false, 0.25});
        assert(o.coupled && o.isSynthetic);

        // 18 cm (> 16 cm exit) releases cleanly back to passthrough.
        o = g.Observe({true, 199, {-0.09, 1.2, -0.3}, {0.09, 1.2, -0.3}, false, false, 0.25});
        assert(!o.coupled && !o.isSynthetic && near(o.left.x, -0.09) && near(o.right.x, 0.09));
    }

    // 4. Single confident hand anchors centroid while the other is occluded.
    {
        CoupledHandsGuard g;
        g.Observe({true, 100, {-0.05, 1.2, -0.3}, {0.05, 1.2, -0.3}, true, true}); // rel.x = 0.10
        const auto o = g.Observe({true, 133, {-0.04, 1.2, -0.3}, {0.01, 1.2, -0.3}, true, false, 0.0});
        assert(o.coupled && o.isSynthetic);
        assert(near(o.left.x, -0.04, 1e-6));
        assert(near(o.right.x, 0.06, 1e-6));
    }

    // 5. Stale gap (> 250 ms) or backward timestamp or NaN resets prior memory.
    {
        CoupledHandsGuard g;
        g.Observe({true, 100, {-0.05, 1.2, -0.3}, {0.05, 1.2, -0.3}, true, true});
        auto o = g.Observe({true, 351, {-0.03, 1.2, -0.3}, {0.03, 1.2, -0.3}, false, false});
        assert(!o.coupled && o.ambiguous && !g.HasConfidentRelative());

        g.Observe({true, 500, {-0.05, 1.2, -0.3}, {0.05, 1.2, -0.3}, true, true});
        o = g.Observe({true, 499, {-0.03, 1.2, -0.3}, {0.03, 1.2, -0.3}, false, false});
        assert(!o.coupled && o.ambiguous);

        o = g.Observe({true, 550, {std::numeric_limits<double>::quiet_NaN(), 0, 0}, {0, 0, 0}, true, true});
        assert(!o.coupled && o.ambiguous && !g.HasConfidentRelative());
    }

    std::cout << "COUPLED_HANDS_GUARD_PASS\n";
    return 0;
}
