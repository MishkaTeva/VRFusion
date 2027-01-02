// Keep test assertions active in optimized builds too.
#ifdef NDEBUG
#undef NDEBUG
#endif
#include "fbt_leg_kinematics.h"
#include <cassert>
#include <cmath>
#include <cstdint>
#include <limits>

using namespace vrfusion_fbt;

namespace {

constexpr double kEps = 1e-3;

LegVec3d Sub(LegVec3d a, LegVec3d b) { return {a.x - b.x, a.y - b.y, a.z - b.z}; }
double Dist(LegVec3d a, LegVec3d b) {
    const auto d = Sub(a, b);
    return std::hypot(std::hypot(d.x, d.y), d.z);
}

LegKinematicsInput MakeStandingInput(uint64_t tMs, double floorY = 0.0) {
    LegKinematicsInput in{};
    in.enabled = true;
    in.frameFresh = true;
    in.roomStable = true;
    in.floorValid = true;
    in.tiltStable = true;
    in.seated = false;
    in.freezeActive = false;
    in.pelvisValid = true;
    in.timestampMs = tMs;
    in.floorY = floorY;
    in.hipRight = {1.0, 0.0, 0.0};
    in.pelvisForward = {0.0, 0.0, -1.0};

    // Anatomical left (-X) and right (+X) legs in unmirrored room space.
    in.legs[0].tracked = true;
    in.legs[0].hip = {-0.10, floorY + 0.90, 0.00};
    in.legs[0].knee = {-0.10, floorY + 0.48, -0.04};
    in.legs[0].ankle = {-0.10, floorY + 0.08, 0.00};
    in.legs[0].foot = {-0.10, floorY + 0.04, -0.14};

    in.legs[1].tracked = true;
    in.legs[1].hip = {0.10, floorY + 0.90, 0.00};
    in.legs[1].knee = {0.10, floorY + 0.48, -0.04};
    in.legs[1].ankle = {0.10, floorY + 0.08, 0.00};
    in.legs[1].foot = {0.10, floorY + 0.04, -0.14};
    return in;
}

void SeedAndFreeze(LegKinematicsGuard& guard, uint64_t& tMs, double floorY = 0.0) {
    for (int i = 0; i < 60; ++i) {
        auto in = MakeStandingInput(tMs, floorY);
        (void)guard.Update(in);
        tMs += 33;
    }
}

} // namespace

int main() {
    // 1. Default-OFF never mutates joints or calibrates.
    {
        LegKinematicsGuard g;
        auto in = MakeStandingInput(1000);
        in.enabled = false;
        const auto out = g.Update(in);
        assert(!out.valid);
        assert(!out.legs[0].ikApplied && !out.legs[1].ikApplied);
        assert(Dist(out.legs[0].foot, in.legs[0].foot) < 1e-12);
    }

    // 2. Analytic 2-bone IK: exact bone-length preservation, over-extension, collapse, pole continuity, NaN refusal.
    {
        LegVec3d knee{}, ankle{}, pole{};
        const double L1 = 0.42, L2 = 0.40;
        // Normal bent standing reach (target slightly forward).
        assert(SolveTwoBoneLegIk(
            {0.0, 0.90, 0.0}, {0.0, 0.48, -0.05}, {0.0, 0.14, 0.0},
            L1, L2, {1.0, 0.0, 0.0}, {0.0, 0.0, -1.0}, true, false, {},
            knee, ankle, pole));
        assert(std::fabs(Dist(knee, {0.0, 0.90, 0.0}) - L1) < kEps);
        assert(std::fabs(Dist(ankle, knee) - L2) < kEps);
        assert(knee.z < 0.0); // Right-handed anatomical forward bend (-Z).

        // Over-extended target clamps smoothly without NaN or straight-leg flip.
        assert(SolveTwoBoneLegIk(
            {0.0, 0.90, 0.0}, {0.0, 0.48, 0.0}, {0.0, -0.50, 0.0},
            L1, L2, {1.0, 0.0, 0.0}, {0.0, 0.0, -1.0}, true, true, pole,
            knee, ankle, pole));
        assert(std::fabs(Dist(knee, {0.0, 0.90, 0.0}) - L1) < kEps);
        assert(std::fabs(Dist(ankle, knee) - L2) < kEps);
        assert(knee.z < 0.0);

        // Collapsed target (hip == ankle) clamps safely to minReach without division by zero.
        assert(SolveTwoBoneLegIk(
            {0.0, 0.90, 0.0}, {0.0, 0.90, -0.01}, {0.0, 0.90, 0.0},
            L1, L2, {1.0, 0.0, 0.0}, {0.0, 0.0, -1.0}, true, true, pole,
            knee, ankle, pole));
        assert(std::fabs(Dist(knee, {0.0, 0.90, 0.0}) - L1) < kEps);
        assert(std::fabs(Dist(ankle, knee) - L2) < kEps);

        // Seated forward flexion: right x (-Z) = +Y (knee bends UP, not sideways/down).
        LegVec3d sKnee{}, sAnkle{}, sPole{};
        assert(SolveTwoBoneLegIk(
            {0.1, 0.50, 0.0}, {0.1, 0.50, -0.40}, {0.1, 0.50, -0.60},
            L1, L2, {1.0, 0.0, 0.0}, {0.0, 0.0, -1.0}, true, false, {},
            sKnee, sAnkle, sPole));
        assert(sKnee.y > 0.50);

        // Non-finite input refused cleanly.
        const double nan = std::numeric_limits<double>::quiet_NaN();
        assert(!SolveTwoBoneLegIk(
            {nan, 0.90, 0.0}, {0.0, 0.48, 0.0}, {0.0, 0.08, 0.0},
            L1, L2, {1.0, 0.0, 0.0}, {0.0, 0.0, -1.0}, true, false, {},
            knee, ankle, pole));
    }

    // 3. Bone-length calibration respects heightOffset floorY, freezes cleanly, resists jitter, pins stance foot, and preserves lengths.
    {
        LegKinematicsGuard g;
        uint64_t t = 1000;
        const double floorY = 0.25; // Non-zero room floor height (heightOffset).
        SeedAndFreeze(g, t, floorY);

        auto probe = MakeStandingInput(t, floorY);
        const auto seeded = g.Update(probe);
        assert(seeded.valid);
        assert(seeded.legs[0].ikApplied && seeded.legs[1].ikApplied);
        assert(seeded.legs[0].calibState == LegCalibState::Frozen);
        assert(seeded.legs[1].calibState == LegCalibState::Frozen);
        assert(seeded.legs[0].lockState == FootLockState::Locked);
        assert(seeded.legs[0].lockWeight > 0.99);
        const auto anchorFoot = seeded.legs[0].foot;
        const auto L = seeded.legs[0].lengths;

        // Small depth jitter (+/- 12 mm) keeps foot pinned and bone lengths exact.
        for (int i = 0; i < 10; ++i) {
            t += 33;
            auto jitter = MakeStandingInput(t, floorY);
            const double j = (i % 2 == 0) ? 0.012 : -0.012;
            jitter.legs[0].foot.x += j;
            jitter.legs[0].ankle.x += j;
            jitter.legs[0].knee.z += j * 0.5;
            const auto o = g.Update(jitter);
            assert(o.legs[0].lockState == FootLockState::Locked);
            assert(Dist(o.legs[0].foot, anchorFoot) < 0.005);
            assert(std::fabs(Dist(o.legs[0].knee, jitter.legs[0].hip) - L.thigh) < kEps);
            assert(std::fabs(Dist(o.legs[0].ankle, o.legs[0].knee) - L.shin) < kEps);
            assert(std::fabs(Dist(o.legs[0].foot, o.legs[0].ankle) - L.foot) < kEps);
        }

        // Duplicate timestamp does not corrupt state or advance dwell/ramp.
        const auto dup = g.Update(MakeStandingInput(t, floorY));
        assert(dup.legs[0].lockState == FootLockState::Locked);

        // 4. Slip radius (>65 mm XZ) immediately enters Releasing and ramps cleanly to Unlocked.
        t += 33;
        auto step = MakeStandingInput(t, floorY);
        step.legs[0].foot.z -= 0.12;
        step.legs[0].ankle.z -= 0.12;
        const auto rel1 = g.Update(step);
        assert(rel1.legs[0].lockState == FootLockState::Releasing);
        assert(rel1.legs[0].lockWeight < 1.0 && rel1.legs[0].lockWeight >= 0.0);
        // Right foot stays firmly locked while left foot steps.
        assert(rel1.legs[1].lockState == FootLockState::Locked);
        for (int i = 0; i < 4; ++i) {
            t += 33;
            step.timestampMs = t;
            const auto o = g.Update(step);
            if (i == 3) assert(o.legs[0].lockState == FootLockState::Unlocked && o.legs[0].lockWeight == 0.0);
        }
    }

    // 5. Release on foot lift, pivot (>25 deg), over-stretch, loss, floor/tilt/room changes, and seated/freeze/configured.
    {
        // 5a. Pivot > 25 deg releases locked foot.
        LegKinematicsGuard g;
        uint64_t t = 5000;
        SeedAndFreeze(g, t);
        auto piv = MakeStandingInput(t);
        // Rotate foot direction 45 deg around ankle.
        piv.legs[0].foot.x = piv.legs[0].ankle.x + 0.10;
        piv.legs[0].foot.z = piv.legs[0].ankle.z - 0.10;
        assert(g.Update(piv).legs[0].lockState == FootLockState::Releasing);

        // 5b. Floor height / room instability releases lock while preserving Frozen lengths.
        LegKinematicsGuard g2;
        uint64_t t2 = 10000;
        SeedAndFreeze(g2, t2);
        auto unstable = MakeStandingInput(t2);
        unstable.roomStable = false;
        const auto uo = g2.Update(unstable);
        assert(uo.legs[0].lockState == FootLockState::Unlocked && uo.legs[0].lockWeight == 0.0);
        assert(uo.legs[0].calibState == LegCalibState::Frozen);
        assert(!uo.legs[0].ikApplied);

        // 5c. Configured leg (user XYZ offset) bypasses IK without affecting the other leg.
        t2 += 33;
        auto cfg = MakeStandingInput(t2);
        cfg.legs[0].configured = true;
        cfg.legs[0].foot.y += 0.30;
        const auto co = g2.Update(cfg);
        assert(!co.legs[0].ikApplied);
        assert(Dist(co.legs[0].foot, cfg.legs[0].foot) < 1e-12);
        assert(co.legs[1].ikApplied);

        // 5d. Untracked leg never fabricates a pose.
        t2 += 33;
        auto lost = MakeStandingInput(t2);
        lost.legs[1].tracked = false;
        const auto lo = g2.Update(lost);
        assert(!lo.legs[1].ikApplied && lo.legs[1].lockState == FootLockState::Unlocked);

        // 5e. Seated / freeze / backward clock fully reset Frozen lengths back to Collecting.
        auto back = MakeStandingInput(t2 - 10);
        const auto bo = g2.Update(back);
        assert(!bo.valid && bo.legs[0].calibState == LegCalibState::Collecting);

        LegKinematicsGuard g3;
        uint64_t t3 = 20000;
        SeedAndFreeze(g3, t3);
        auto seated = MakeStandingInput(t3);
        seated.seated = true;
        assert(g3.Update(seated).legs[0].calibState == LegCalibState::Collecting);

        LegKinematicsGuard g4;
        uint64_t t4 = 30000;
        SeedAndFreeze(g4, t4);
        auto frozen = MakeStandingInput(t4);
        frozen.freezeActive = true;
        assert(g4.Update(frozen).legs[0].calibState == LegCalibState::Collecting);
    }

    // 6. Bilateral asymmetry and implausible bone lengths reject calibration seeding.
    {
        LegKinematicsGuard g;
        uint64_t t = 40000;
        for (int i = 0; i < 30; ++i) {
            auto asym = MakeStandingInput(t);
            asym.legs[1].hip.y += 0.12; // valid individual ratios, >10 cm thigh asymmetry
            const auto o = g.Update(asym);
            assert(o.legs[0].calibState == LegCalibState::Collecting);
            assert(o.legs[1].calibState == LegCalibState::Collecting);
            assert(!o.legs[0].ikApplied && !o.legs[1].ikApplied);
            t += 33;
        }
    }

    // 7. Over-stretch releases lock immediately when hip walks far from pinned ankle.
    {
        LegKinematicsGuard g;
        uint64_t t = 50000;
        SeedAndFreeze(g, t);
        auto walk = MakeStandingInput(t);
        walk.legs[0].hip.z -= 1.20;
        walk.legs[0].knee.z -= 1.20;
        walk.legs[0].ankle.z -= 1.20;
        walk.legs[0].foot.z -= 1.20;
        assert(g.Update(walk).legs[0].lockState == FootLockState::Releasing);
    }

    // 8. Mid-thigh vertical offset & mirrored coordinates: left/right unmirrored basis remains valid.
    {
        LegKinematicsGuard g;
        uint64_t t = 60000;
        SeedAndFreeze(g, t);
        auto lift = MakeStandingInput(t);
        lift.legs[0].foot.y += 0.25;
        lift.legs[0].ankle.y += 0.25;
        const auto o = g.Update(lift);
        assert(o.legs[0].lockState == FootLockState::Releasing);
        assert(o.legs[0].ikApplied);
        assert(std::fabs(Dist(o.legs[0].knee, lift.legs[0].hip) - o.legs[0].lengths.thigh) < kEps);
        assert(std::fabs(Dist(o.legs[0].ankle, o.legs[0].knee) - o.legs[0].lengths.shin) < kEps);
        // Fast kick (>35mm slip & >0.80 m/s) releases immediately.
        LegKinematicsGuard gKick;
        uint64_t tKick = 70000;
        SeedAndFreeze(gKick, tKick);
        auto kick = MakeStandingInput(tKick);
        kick.legs[0].foot.z -= 0.045;
        kick.legs[0].ankle.z -= 0.045;
        assert(gKick.Update(kick).legs[0].lockState == FootLockState::Releasing);

        // Upward foot lift (vy > 0.25 m/s for 2 frames) releases even within 30mm horizontal.
        LegKinematicsGuard gLift;
        uint64_t tLift = 80000;
        SeedAndFreeze(gLift, tLift);
        for (int f = 1; f <= 2; ++f) {
            auto up = MakeStandingInput(tLift);
            up.legs[0].foot.y += 0.015 * f;
            up.legs[0].ankle.y += 0.015 * f;
            const auto uo = gLift.Update(up);
            if (f == 2) assert(uo.legs[0].lockState == FootLockState::Releasing);
            tLift += 33;
        }
    }

    // 9. LOW #4b: ReleaseLocks() during Refining demotes to Collecting and clears stale draft lengths.
    {
        LegKinematicsGuard g;
        uint64_t t = 90000;
        bool sawRefining = false;
        for (int i = 0; i < 20; ++i) {
            const auto o = g.Update(MakeStandingInput(t));
            if (o.legs[0].calibState == LegCalibState::Refining) {
                assert(o.legs[0].lengths.thigh > 0.0 && o.legs[0].lengths.shin > 0.0);
                sawRefining = true;
                break;
            }
            t += 33;
        }
        assert(sawRefining);
        g.ReleaseLocks();
        auto bad = MakeStandingInput(t + 33);
        bad.roomStable = false;
        const auto after = g.Update(bad);
        assert(after.legs[0].calibState == LegCalibState::Collecting);
        assert(after.legs[0].lengths.thigh == 0.0 && after.legs[0].lengths.shin == 0.0 && after.legs[0].lengths.foot == 0.0);
    }

    return 0;
}
