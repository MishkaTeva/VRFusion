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
        assert(o.coupled && o.isSynthetic && o.isFresh && !o.ambiguous && o.leftSynthetic && o.rightSynthetic);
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
        assert(o.coupled && o.isSynthetic && !o.leftSynthetic && o.rightSynthetic);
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

    // 6. Default damping is asymmetric. The measured hand must stay bit-exact
    // (not merely near the raw value); only the inferior counterpart is synthetic.
    for (double alpha : {0.25, 1.0}) {
        CoupledHandsGuard g;
        g.Observe({true,100,{-.05,1.2,-.3},{.05,1.2,-.3},true,true});
        const HandVec3d measuredLeft{-.04,1.21,-.31};
        const auto left = g.Observe({true,133,measuredLeft,{.01,1.19,-.29},true,false,alpha});
        assert(left.coupled && left.isFresh && !left.leftSynthetic && left.rightSynthetic);
        assert(left.left.x==measuredLeft.x && left.left.y==measuredLeft.y && left.left.z==measuredLeft.z);
        assert(near(left.right.x, -.04 + .1*(1.-alpha)+.05*alpha));
        g.Reset();
        g.Observe({true,100,{-.05,1.2,-.3},{.05,1.2,-.3},true,true});
        const HandVec3d measuredRight{.04,1.19,-.27};
        const auto right = g.Observe({true,133,{-.01,1.2,-.28},measuredRight,false,true,alpha});
        assert(right.coupled && right.isFresh && right.leftSynthetic && !right.rightSynthetic);
        assert(right.right.x==measuredRight.x && right.right.y==measuredRight.y && right.right.z==measuredRight.z);
        assert(near(right.left.x, .04 - .1*(1.-alpha)-.05*alpha));
    }

    // 7. Both-inferred frames keep midpoint only, without turning a noisy
    // synthetic separation into the next trusted anchor. Expiry is exclusive.
    {
        CoupledHandsGuard g;
        g.Observe({true,100,{-.05,1.2,-.3},{.05,1.2,-.3},true,true});
        CoupledHandsOutput previous{};
        for (uint64_t ms : {133ULL,166ULL,199ULL,232ULL,265ULL,298ULL,331ULL,349ULL}) {
            const auto o=g.Observe({true,ms,{-.0005,1.2,-.3},{.0005,1.2,-.3},false,false});
            assert(o.coupled && o.leftSynthetic && o.rightSynthetic);
            assert(near((o.left.x+o.right.x)*.5,0.0));
            assert(near(o.right.x-o.left.x,.1*.75+.001*.25));
            previous=o;
        }
        const auto dup=g.Observe({true,349,{-.05,1.2,-.3},{.05,1.2,-.3},true,true});
        assert(!dup.isFresh && near(dup.left.x,previous.left.x));
        const auto expired=g.Observe({true,350,{-.0005,1.2,-.3},{.0005,1.2,-.3},false,false});
        assert(!expired.coupled && !expired.isSynthetic && expired.ambiguous && !g.HasConfidentRelative());
        // A long continuous stream of inferior observations cannot re-arm.
        for(uint64_t ms=383;ms<=7000;ms+=33){
            const auto o=g.Observe({true,ms,{-.01,1.2,-.3},{.01,1.2,-.3},false,false});
            assert(!o.coupled && !o.isSynthetic && o.ambiguous);
        }
        const auto pair=g.Observe({true,7001,{-.05,1.2,-.3},{.05,1.2,-.3},true,true});
        assert(!pair.coupled && g.HasConfidentRelative());
        assert(g.Observe({true,7034,{-.03,1.2,-.3},{.01,1.2,-.3},true,false}).coupled);
    }
    // 8. A coincident both-confident pair remains raw but retires the older
    // direction, so the next inferior pair cannot revive it.
    {
        CoupledHandsGuard g;
        g.Observe({true,100,{-.05,1.2,-.3},{.05,1.2,-.3},true,true});
        const auto coincident=g.Observe({true,133,{0,1.2,-.3},{0,1.2,-.3},true,true});
        assert(coincident.isFresh && !coincident.coupled && !coincident.isSynthetic && !g.HasConfidentRelative());
        const auto inferior=g.Observe({true,166,{-.01,1.2,-.3},{.01,1.2,-.3},true,false});
        assert(!inferior.coupled && !inferior.isSynthetic && inferior.ambiguous);
    }

    // 9. A far-to-close jump cannot borrow an implausibly wide measured
    // separation, or revive the older near pair. Exact exit bound is eligible.
    {
        CoupledHandsGuard g;
        g.Observe({true,100,{-.05,1.2,-.3},{.05,1.2,-.3},true,true});
        const auto far=g.Observe({true,133,{-.5,1.2,-.3},{.5,1.2,-.3},true,true});
        assert(!far.coupled && !far.isSynthetic && far.left.x==-.5 && far.right.x==.5 && !g.HasConfidentRelative());
        const auto merge=g.Observe({true,166,{-.05,1.2,-.3},{.05,1.2,-.3},true,false});
        assert(!merge.coupled && !merge.isSynthetic && merge.ambiguous);
        g.Observe({true,199,{-.08,1.2,-.3},{.08,1.2,-.3},true,true});
        assert(g.HasConfidentRelative());
        const auto close=g.Observe({true,232,{-.04,1.2,-.3},{.04,1.2,-.3},true,false});
        assert(close.coupled && near(close.right.x-close.left.x,.16*.75+.08*.25));
    }

    // 10. A separated pair ends the merge even if one hand remains inferred.
    // A quick return on the other side must not inherit pre-crossing order.
    {
        CoupledHandsGuard g;
        g.Observe({true,100,{-.05,1,0},{.05,1,0},true,true});
        assert(g.Observe({true,133,{-.02,1,0},{.02,1,0},true,false}).coupled);
        const auto apart=g.Observe({true,166,{.11,1,0},{-.11,1,0},true,false});
        const auto back=g.Observe({true,199,{.04,1,0},{-.01,1,0},true,false});
        if (apart.coupled || back.isSynthetic || !back.ambiguous || back.right.x!=-.01) {
            std::cerr << "old P6 separation reused after inferred exit\n";
            return 1;
        }
        g.Observe({true,232,{.05,1,0},{-.05,1,0},true,true});
        const auto next=g.Observe({true,265,{.04,1,0},{-.01,1,0},true,false});
        assert(next.coupled && next.rightSynthetic && near(next.right.x,-.0475));
    }

    std::cout << "COUPLED_HANDS_GUARD_PASS\n";
    return 0;
}
