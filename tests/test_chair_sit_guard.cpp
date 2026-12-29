#include "chair_sit_guard.h"

// Keep test assertions active in optimized builds too.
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

vrfusion_fbt::ChairSitInput make_chair_sample(uint64_t t, bool pelvisConfident = true) {
    vrfusion_fbt::ChairSitInput in{};
    in.enabled = true;
    in.mode = vrfusion_fbt::TrackingPostureMode::SeatedFull;
    in.timestampMs = t;
    in.standingHeadHeightM = 1.70;
    in.head = {0.0, 1.30, 0.0}; // 40 cm drop
    in.pelvis = {0.0, 0.72, 0.05};
    in.pelvisConfident = pelvisConfident;
    in.torsoTracked = true;
    in.legsTracked = true;
    in.feetGrounded = true;
    in.leftKneeFlexDeg = 85.0;
    in.rightKneeFlexDeg = 85.0;
    in.torsoForwardPitchDeg = 5.0;
    in.kinematicPelvisFallback = {0.0, 0.85, 0.0};
    in.hasKinematicFallback = true;
    return in;
}
} // namespace

int main() {
    using namespace vrfusion_fbt;

    // 1. Disabled by default passes raw pelvis through unchanged.
    {
        ChairSitGuard g;
        auto in = make_chair_sample(100, false);
        in.enabled = false;
        const auto d = g.Observe(in);
        assert(!d.chairSitActive && near(d.pelvisWeight, 1.0) && near(d.pelvis.y, 0.72));
    }

    // 2. SeatedUpperOnly disables leg trackers cleanly without altering pelvis.
    {
        ChairSitGuard g;
        auto in = make_chair_sample(100, false);
        in.mode = TrackingPostureMode::SeatedUpperOnly;
        const auto d = g.Observe(in);
        assert(!d.keepLegTrackersActive && !d.chairSitActive && near(d.pelvisWeight, 1.0));
    }

    // 3. Forward bend (head drops 40 cm, knees straight, torso pitched 35 deg) is NOT a chair sit.
    {
        ChairSitGuard g;
        for (uint64_t t = 100; t <= 600; t += 50) {
            auto in = make_chair_sample(t, false);
            in.leftKneeFlexDeg = 5.0;
            in.rightKneeFlexDeg = 5.0;
            in.torsoForwardPitchDeg = 35.0;
            const auto d = g.Observe(in);
            assert(!d.chairSitActive && near(d.pelvisWeight, 1.0));
        }
    }

    // 4. Deep squat (drop 65 cm > 55 cm band) is NOT misclassified as chair sit.
    {
        ChairSitGuard g;
        for (uint64_t t = 100; t <= 600; t += 50) {
            auto in = make_chair_sample(t, false);
            in.head.y = 1.05; // 65 cm drop
            assert(!g.Observe(in).chairSitActive);
        }
    }

    // 5. Real chair sit: activates only after >=200 ms hold, keeps all 4 leg trackers active,
    //    preserves confident pelvis, softens only low-confidence pelvis, and exits cleanly with hysteresis.
    {
        ChairSitGuard g;
        assert(!g.Observe(make_chair_sample(100, false)).chairSitActive);
        assert(!g.Observe(make_chair_sample(250, false)).chairSitActive); // 150 ms < 200 ms
        auto d = g.Observe(make_chair_sample(300, false));                // 200 ms reached!
        assert(d.chairSitActive && d.keepLegTrackersActive && d.isFresh);
        assert(d.pelvisWeight < 1.0 && d.pelvis.y > 0.72 && d.pelvis.y < 0.85);

        // Duplicate timestamp immutable with isFresh=false.
        auto dup = g.Observe(make_chair_sample(300, true));
        assert(dup.chairSitActive && !dup.isFresh && near(dup.pelvisWeight, d.pelvisWeight));

        // Confident measured pelvis keeps exact weight 1.0.
        auto conf = g.Observe(make_chair_sample(350, true));
        assert(conf.chairSitActive && near(conf.pelvisWeight, 1.0) && near(conf.pelvis.y, 0.72));

        // Ramp to full blend (4 active frames).
        g.Observe(make_chair_sample(400, false));
        auto full = g.Observe(make_chair_sample(450, false));
        assert(near(full.blendFactor, 1.0) && near(full.pelvisWeight, ChairSitGuard::kLowConfPelvisWeight));

        // Stand up -> exits only after >= 150 ms hold.
        auto stand = make_chair_sample(500, false);
        stand.head.y = 1.68; // 2 cm drop
        assert(g.Observe(stand).chairSitActive);
        stand.timestampMs = 600;
        assert(g.Observe(stand).chairSitActive); // 100 ms < 150 ms
        stand.timestampMs = 650;
        assert(!g.Observe(stand).chairSitActive); // 150 ms reached!
    }

    // 6. Gap > 500 ms or backward clock or NaN resets safely.
    {
        ChairSitGuard g;
        g.Observe(make_chair_sample(100));
        g.Observe(make_chair_sample(350));
        assert(g.IsChairSitActive());
        assert(!g.Observe(make_chair_sample(900)).chairSitActive); // 550 ms gap resets

        g.Observe(make_chair_sample(1150));
        assert(g.IsChairSitActive());
        assert(!g.Observe(make_chair_sample(1149)).chairSitActive); // backward resets

        g.Observe(make_chair_sample(1400));
        assert(g.IsChairSitActive());
        auto bad = make_chair_sample(1450);
        bad.head.y = std::numeric_limits<double>::quiet_NaN();
        assert(!g.Observe(bad).chairSitActive);
    }

        // Codex 389: degenerate/non-finite bend returns nullopt (never 0 deg straight leg).
    {
        assert(!ComputeSegmentBendDeg({0,0,0}, {0,0,0}, {0,0,0}, {0,-0.4,0}).has_value());
        assert(!ComputeSegmentBendDeg({0,0,0}, {0,-0.4,0}, {0,0,0}, {0,0.01,0}).has_value());
        assert(!ComputeSegmentBendDeg({NAN,0,0}, {0,-0.4,0}, {0,-0.4,0}, {0,-0.8,0}).has_value());
        const auto straight = ComputeSegmentBendDeg({0,0.9,0}, {0,0.5,0}, {0,0.5,0}, {0,0.1,0});
        assert(straight.has_value() && std::fabs(*straight) < 1e-6);
        const auto bent90 = ComputeSegmentBendDeg({0,0.9,0}, {0,0.9,0.4}, {0,0.9,0.4}, {0,0.5,0.4});
        assert(bent90.has_value() && std::fabs(*bent90 - 90.0) < 1e-4);
    }
    // Codex 389: missing ankle / nullopt bend / SeatedUpperOnly never seed baseline; offset change resets pelvis cache.
    {
        ChairSitSessionTracker s;
        s.SyncHeightOffset(0.0);
        s.RememberConfidentPelvis({0.1, 0.9, 0.0},100);
        s.MaybeSeedStanding(false, true, true, true, false, 5.0, 5.0, true, 1.72, 2.0);
        assert(s.standingHeadM == 0.0);
        s.MaybeSeedStanding(false, true, true, true, true, std::nullopt, 5.0, true, 1.72, 2.0);
        assert(s.standingHeadM == 0.0);
        s.MaybeSeedStanding(true, true, true, true, true, 5.0, 5.0, true, 1.72, 2.0);
        assert(s.standingHeadM == 0.0);
        s.MaybeSeedStanding(false, true, true, true, true, 5.0, 6.0, true, 1.72, 2.0);
        assert(std::fabs(s.standingHeadM - 1.72) < 1e-9);
        s.SyncHeightOffset(0.15);
        assert(s.standingHeadM == 0.0 && !s.FreshConfidentPelvis(100).has_value());
        s.MaybeSeedStanding(false, true, true, true, true, 5.0, 6.0, true, 1.70, 2.0);
        s.RememberConfidentPelvis({0.0, 0.85, 0.0},100);
        assert(!s.SyncHeightOffset(NAN));
        assert(s.standingHeadM == 0.0 && !s.FreshConfidentPelvis(100).has_value());
        // Codex 391: small cumulative drift 0 -> 0.00006 -> 0.00012 resets against anchor 0.
        assert(s.SyncHeightOffset(0.0));
        s.MaybeSeedStanding(false, true, true, true, true, 5.0, 6.0, true, 1.72, 2.0);
        s.RememberConfidentPelvis({0.0, 0.90, 0.0},100);
        assert(s.SyncHeightOffset(0.00006));
        assert(std::fabs(s.standingHeadM - 1.72) < 1e-9 && s.FreshConfidentPelvis(100).has_value());
        assert(s.SyncHeightOffset(0.00012));
        assert(s.standingHeadM == 0.0 && !s.FreshConfidentPelvis(100).has_value());
        assert(std::fabs(s.lastHeightOffsetM - 0.00012) < 1e-12);
    }
    // Physical floor cue: no inferred/NaN/out-of-floor height can seed sitting.
    {
        assert(ChairFootGrounded(true,0.0));
        assert(ChairFootGrounded(true,-0.05));
        assert(ChairFootGrounded(true,0.179));
        assert(!ChairFootGrounded(true,-0.051));
        assert(!ChairFootGrounded(true,0.18));
        assert(!ChairFootGrounded(true,NAN));
        assert(!ChairFootGrounded(false,0.0));
    }
    // A cached world pelvis cannot survive prolonged loss, clock rollback,
    // a non-finite receipt, or a stale sample followed by an older poll.
    {
        ChairSitSessionTracker s;
        s.RememberConfidentPelvis({1,2,3},100);
        assert(s.FreshConfidentPelvis(349)->x == 1);
        assert(!s.FreshConfidentPelvis(350));
        assert(!s.FreshConfidentPelvis(349));
        s.RememberConfidentPelvis({1,2,3},400);
        assert(!s.FreshConfidentPelvis(399));
        assert(!s.FreshConfidentPelvis(400));
        s.RememberConfidentPelvis({NAN,2,3},500);
        assert(!s.FreshConfidentPelvis(500));
    }
    // Room scope changes retire evidence; tiny floor noise does not.
    {
        GuardRoomEpoch scope;
        assert(!scope.Observe(true,true,{0,1,0},1,2,0,0));
        assert(scope.Observe(true,true,{0.005,1,0},1.005,2,0,0));
        assert(scope.Observe(true,true,{0.015,1,0},1.015,2,0,0));
        assert(!scope.Observe(true,true,{0.021,1,0},1.021,2,0,0));
        assert(scope.Observe(true,true,{0.021,1,0},1.021,2,0,0));
        assert(!scope.Observe(true,true,{0.021,1,0},1.021,2.1,0,0)); // recenter
        assert(!scope.Observe(false,true,{0.021,1,0},1.021,2.1,0,0)); // motor
        assert(!scope.Observe(true,true,{0.021,1,0},1.021,2.1,0,1)); // new tilt
        assert(scope.Observe(true,true,{0.021,1,0},1.021,2.1,0,1));
        assert(!scope.Observe(true,false,{0,1,0},1,2.1,0,1)); // floor source changed
        assert(!scope.Observe(true,false,{NAN,1,0},1,2.1,0,1));
        assert(!scope.Observe(true,false,{0,1,0},1,2.1,0,1));
    }
    std::cout << "CHAIR_SIT_GUARD_PASS\n";
    return 0;
}
