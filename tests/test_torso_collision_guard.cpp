#include "torso_collision_guard.h"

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

    // 1. Disabled by default never moves joint.
    {
        TorsoCollisionInput in{};
        in.confidentMeasured = false;
        in.pelvis = {0.0, 0.9, 0.0};
        in.shoulderCenter = {0.0, 1.4, 0.0};
        in.shoulderWidthMeters = 0.40;
        in.joint = {0.05, 1.15, -0.02};
        const auto res = EvaluateTorsoCollisionGuard(in);
        assert(!res.applied && near(res.joint.x, 0.05) && near(res.joint.z, -0.02));
    }

    // 2. Confident measured joint inside torso (e.g. real chest touch) is NEVER moved.
    {
        TorsoCollisionInput in{};
        in.enabled = true;
        in.confidentMeasured = true;
        in.pelvis = {0.0, 0.9, 0.0};
        in.shoulderCenter = {0.0, 1.4, 0.0};
        in.shoulderWidthMeters = 0.40;
        in.joint = {0.04, 1.15, -0.03};
        const auto res = EvaluateTorsoCollisionGuard(in);
        assert(!res.applied && near(res.joint.x, 0.04) && near(res.joint.z, -0.03));
    }

    // 3. Low-confidence joint deep inside inner capsule is pushed smoothly outward along radial dir.
    //    Capsule radius = 0.5 * 0.40 * 0.80 = 0.16 m; joint at z = -0.06 => penetration = 0.10 m.
    {
        TorsoCollisionInput in{};
        in.enabled = true;
        in.confidentMeasured = false;
        in.pelvis = {0.0, 0.9, 0.0};
        in.shoulderCenter = {0.0, 1.4, 0.0};
        in.shoulderWidthMeters = 0.40;
        in.joint = {0.0, 1.15, -0.06};
        const auto res = EvaluateTorsoCollisionGuard(in);
        assert(res.applied);
        assert(near(res.penetrationMeters, 0.10, 1e-6));
        assert(res.pushMeters > 0.0 && res.pushMeters <= 0.06 + 1e-9);
        assert(near(res.joint.x, 0.0) && near(res.joint.y, 1.15));
        assert(res.joint.z < -0.06); // Pushed outward toward -Z.
    }

    // 4. Continuity near capsule boundary: penetration=1mm yields tiny push (< 0.001 m).
    {
        TorsoCollisionInput in{};
        in.enabled = true;
        in.confidentMeasured = false;
        in.pelvis = {0.0, 0.9, 0.0};
        in.shoulderCenter = {0.0, 1.4, 0.0};
        in.shoulderWidthMeters = 0.40; // radius = 0.16
        in.joint = {0.0, 1.15, -0.159};
        const auto res = EvaluateTorsoCollisionGuard(in);
        assert(res.applied && res.pushMeters < 0.0005);

        // Outside capsule (exact binary-friendly offset below radius 0.16).
        in.joint = {0.0, 1.15, -0.165};
        assert(!EvaluateTorsoCollisionGuard(in).applied);
    }

    // 5. Centerline joint without hint fails closed; with hint pushes along normalized hint.
    {
        TorsoCollisionInput in{};
        in.enabled = true;
        in.confidentMeasured = false;
        in.pelvis = {0.0, 0.9, 0.0};
        in.shoulderCenter = {0.0, 1.4, 0.0};
        in.shoulderWidthMeters = 0.40;
        in.joint = {0.0, 1.15, 0.0};
        assert(!EvaluateTorsoCollisionGuard(in).applied);

        in.hasOutwardHint = true;
        in.outwardHint = {0.0, 0.0, -2.0};
        const auto res = EvaluateTorsoCollisionGuard(in);
        assert(res.applied && near(res.joint.z, -0.06, 1e-6));
    }

    // 6. Fail-closed on bad shoulder width or NaN.
    {
        TorsoCollisionInput in{};
        in.enabled = true;
        in.confidentMeasured = false;
        in.pelvis = {0.0, 0.9, 0.0};
        in.shoulderCenter = {0.0, 1.4, 0.0};
        in.shoulderWidthMeters = 0.10; // too narrow
        in.joint = {0.0, 1.15, -0.02};
        assert(!EvaluateTorsoCollisionGuard(in).applied);

        in.shoulderWidthMeters = 0.40;
        in.joint.x = std::numeric_limits<double>::quiet_NaN();
        assert(!EvaluateTorsoCollisionGuard(in).applied);
    }

    std::cout << "TORSO_COLLISION_GUARD_PASS\n";
    return 0;
}
