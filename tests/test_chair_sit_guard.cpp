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
    in.leftKneeMeasured = true;
    in.rightKneeMeasured = true;
    in.feetGrounded = true;
    in.feetBothMeasured = true;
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
        stand.head.y = 1.68; // 2 cm drop, measured straight legs
        stand.leftKneeFlexDeg = stand.rightKneeFlexDeg = 5.0;
        auto firstStand=g.Observe(stand);
        assert(firstStand.chairSitActive && near(firstStand.pelvisWeight,1.0) && firstStand.pelvis.y==stand.pelvis.y);
        stand.timestampMs = 600;
        assert(g.Observe(stand).chairSitActive); // 100 ms < 150 ms
        stand.timestampMs = 650;
        assert(!g.Observe(stand).chairSitActive); // 150 ms reached!
    }

    // Full lower-body cue is necessary to enter. Brief loss after a confirmed
    // plausible seated posture may bridge; repeated inferior frames cannot renew it.
    {
        ChairSitGuard g;
        auto missing=make_chair_sample(100,false);
        missing.leftKneeMeasured=false;missing.rightKneeMeasured=false;missing.feetGrounded=false;missing.feetBothMeasured=false;
        for(uint64_t ms : {100ULL,200ULL,300ULL,400ULL}){
            missing.timestampMs=ms;const auto d=g.Observe(missing);
            assert(!d.chairSitActive && d.pelvisWeight==1.0 && d.pelvis.y==missing.pelvis.y);
        }
        g.Reset();g.Observe(make_chair_sample(100));
        assert(g.Observe(make_chair_sample(300)).chairSitActive);
        for(uint64_t ms : {333ULL,366ULL,399ULL,432ULL,465ULL,498ULL,531ULL,549ULL}){
            missing.timestampMs=ms;const auto d=g.Observe(missing);
            assert(d.chairSitActive && d.keepLegTrackersActive && d.pelvisWeight<1.0);
        }
        const auto duplicate=g.Observe(make_chair_sample(549));
        assert(!duplicate.isFresh); // no measured cue refresh on duplicate timestamp
        missing.timestampMs=550;
        const auto expired=g.Observe(missing);
        assert(!expired.chairSitActive && expired.pelvisWeight==1.0 && expired.pelvis.y==missing.pelvis.y);
        for(uint64_t ms : {551ULL,600ULL,700ULL,800ULL}){
            missing.timestampMs=ms;assert(!g.Observe(missing).chairSitActive);
        }
        assert(!g.Observe(make_chair_sample(900)).chairSitActive);
        assert(!g.Observe(make_chair_sample(1099)).chairSitActive);
        assert(g.Observe(make_chair_sample(1100)).chairSitActive);
    }
    // Current positive measured knees + one grounded foot refresh while active
    // in the original head-drop stay hysteresis band. Unknown feet do not.
    {
        ChairSitGuard g;g.Observe(make_chair_sample(100));g.Observe(make_chair_sample(300));
        auto oneGrounded=make_chair_sample(500,true);
        oneGrounded.head.y=1.48; // 22 cm drop: stay, not entry
        oneGrounded.feetBothMeasured=false; // one grounded foot is sufficient
        assert(g.Observe(oneGrounded).chairSitActive);
        oneGrounded.timestampMs=749;oneGrounded.feetGrounded=false;oneGrounded.pelvisConfident=false;
        auto d=g.Observe(oneGrounded);
        assert(d.chairSitActive && d.pelvisWeight<1.0);
        oneGrounded.timestampMs=750;d=g.Observe(oneGrounded);
        assert(!d.chairSitActive && d.pelvisWeight==1.0);
    }
    // Known deep squat, measured straight knees, measured off-floor feet and
    // missing/tilted torso must stop all synthetic pelvis immediately.
    for(int scenario=0;scenario<5;++scenario){
        ChairSitGuard g;g.Observe(make_chair_sample(100));g.Observe(make_chair_sample(300));
        auto bad=make_chair_sample(333,false);
        if(scenario==0){bad.head.y=.95;bad.leftKneeMeasured=false;bad.rightKneeMeasured=false;bad.feetGrounded=false;bad.feetBothMeasured=false;}
        if(scenario==1){bad.leftKneeFlexDeg=5.0;}
        if(scenario==2){bad.feetGrounded=false;}
        if(scenario==3){bad.torsoTracked=false;}
        if(scenario==4){bad.torsoForwardPitchDeg=35.0;}
        auto d=g.Observe(bad);
        assert(!d.chairSitActive && d.keepLegTrackersActive && d.pelvisWeight==1.0 && d.blendFactor==0.0);
        assert(d.pelvis.x==bad.pelvis.x && d.pelvis.y==bad.pelvis.y && d.pelvis.z==bad.pelvis.z);
        assert(!g.Observe(make_chair_sample(334)).chairSitActive);
        assert(g.Observe(make_chair_sample(534)).chairSitActive);
    }

    // Either individually measured knee can contradict the chair model even
    // if the other leg is occluded. Unmeasured knee values cannot substitute
    // for a valid measurement, or by themselves force a contradiction.
    for(bool leftMeasured: {false,true}) {
        ChairSitGuard g;g.Observe(make_chair_sample(100));g.Observe(make_chair_sample(349));
        assert(g.IsChairSitActive()); // positive cue gap 249ms remains valid
        auto partial=make_chair_sample(350,false);
        partial.leftKneeMeasured=leftMeasured;partial.rightKneeMeasured=!leftMeasured;
        partial.leftKneeFlexDeg=leftMeasured?5.0:NAN;
        partial.rightKneeFlexDeg=leftMeasured?NAN:5.0;
        const auto rejected=g.Observe(partial);
        assert(!rejected.chairSitActive && rejected.pelvisWeight==1.0 && rejected.pelvis.y==partial.pelvis.y);
        g.Reset();g.Observe(make_chair_sample(100));g.Observe(make_chair_sample(300));
        partial.timestampMs=333;
        partial.leftKneeFlexDeg=leftMeasured?85.0:NAN;
        partial.rightKneeFlexDeg=leftMeasured?NAN:85.0;
        const auto allowed=g.Observe(partial);
        assert(allowed.chairSitActive && allowed.pelvisWeight<1.0);
    }

    // 6. Gap > 500 ms or backward clock or NaN resets safely.
    {
        ChairSitGuard g;
        g.Observe(make_chair_sample(100));
        assert(!g.Observe(make_chair_sample(350)).chairSitActive); // cue gap exactly 250 resets dwell
        assert(!g.Observe(make_chair_sample(549)).chairSitActive);
        assert(g.Observe(make_chair_sample(550)).chairSitActive);
        assert(!g.Observe(make_chair_sample(1101)).chairSitActive); // 551 ms gap resets

        g.Observe(make_chair_sample(1301));
        assert(g.IsChairSitActive());
        assert(!g.Observe(make_chair_sample(1300)).chairSitActive); // backward resets

        g.Observe(make_chair_sample(1500));
        assert(g.IsChairSitActive());
        auto bad = make_chair_sample(1550);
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
        for(uint64_t t=10;t<=274;t+=33)
            s.MaybeSeedStanding(t,false,true,true,true,false,5.0,5.0,true,1.72,2.0);
        assert(s.standingHeadM == 0.0);
        for(uint64_t t=307;t<=571;t+=33)
            s.MaybeSeedStanding(t,false,true,true,true,true,std::nullopt,5.0,true,1.72,2.0);
        assert(s.standingHeadM == 0.0);
        for(uint64_t t=604;t<=868;t+=33)
            s.MaybeSeedStanding(t,true,true,true,true,true,5.0,5.0,true,1.72,2.0);
        assert(s.standingHeadM == 0.0);
        const auto stand=[&](uint64_t t,double head=1.72,bool feet=true){
            s.MaybeSeedStanding(t,false,true,true,true,true,5.0,6.0,feet,head,2.0);
        };
        stand(901,2.40);
        assert(s.standingHeadM == 0.0); // isolated plausible SDK head spike
        for(uint64_t t=934;t<=1198;t+=33)stand(t);
        assert(std::fabs(s.standingHeadM - 1.72) < 1e-9);
        stand(1231,2.40);stand(1264,3.0);stand(1297,NAN);
        assert(std::fabs(s.standingHeadM - 1.72) < 1e-9);
        for(uint64_t t=1330;t<=1594;t+=33)stand(t,2.1,false);
        assert(std::fabs(s.standingHeadM - 1.72) < 1e-9);
        // One-foot/missing evidence and loss clear candidates, not a qualified
        // physical baseline. A sustained new standing height may requalify down.
        for(uint64_t t=1627;t<1825;t+=33)stand(t,1.65);
        s.InterruptPosture();
        assert(std::fabs(s.standingHeadM - 1.72) < 1e-9 && !s.FreshConfidentPelvis(1825));
        stand(1825,1.65);stand(1825,1.65);stand(1926,1.65); // gap + duplicate
        assert(std::fabs(s.standingHeadM - 1.72) < 1e-9);
        for(uint64_t t=1959;t<=2190;t+=33)stand(t,1.65);
        assert(std::fabs(s.standingHeadM - 1.65) < 1e-9);
        // Backward host receipt retires the clock lifetime and all calibration.
        stand(2189,2.2);assert(s.standingHeadM==0.0);
        assert(s.SyncHeightOffset(0.0));
        for(uint64_t t=2200;t<=2464;t+=33)stand(t);
        assert(std::fabs(s.standingHeadM-1.72)<1e-9);
        s.SyncHeightOffset(0.15);
        assert(s.standingHeadM == 0.0 && !s.FreshConfidentPelvis(100).has_value());
        for(uint64_t t=10;t<=274;t+=33)stand(t,1.70);
        s.RememberConfidentPelvis({0.0, 0.85, 0.0},100);
        assert(!s.SyncHeightOffset(NAN));
        assert(s.standingHeadM == 0.0 && !s.FreshConfidentPelvis(100).has_value());
        // Codex 391: small cumulative drift 0 -> 0.00006 -> 0.00012 resets against anchor 0.
        assert(s.SyncHeightOffset(0.0));
        for(uint64_t t=10;t<=274;t+=33)stand(t);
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
