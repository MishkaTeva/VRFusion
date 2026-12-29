#include "chest_pitch_guard.h"

#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cmath>
#include <iostream>
#include <limits>

namespace {
constexpr double kPi = 3.14159265358979323846;
constexpr double kDeg = kPi / 180.0;

bool near(double a, double b, double eps = 1e-6) {
    return std::fabs(a - b) <= eps;
}

vrfusion_fbt::ChestPitchInput make_upright_base() {
    vrfusion_fbt::ChestPitchInput in{};
    in.enabled = true;
    in.armsTracked = true;
    in.headTracked = true;
    in.spine = {0.0, 1.0, 0.0};
    in.shoulderCenter = {0.0, 1.35, 0.0};
    in.leftShoulder = {-0.20, 1.35, 0.0};
    in.rightShoulder = {0.20, 1.35, 0.0};
    in.leftElbow = {-0.20, 1.05, 0.0};
    in.rightElbow = {0.20, 1.05, 0.0};
    in.head = {0.0, 1.60, 0.0};
    return in;
}

void pitch_point_forward(vrfusion_fbt::ChestVec3d& p, const vrfusion_fbt::ChestVec3d& pivot, double rad) {
    // Rotate around +X by -rad so +Y leans toward -Z (forward).
    const double dy = p.y - pivot.y;
    const double dz = p.z - pivot.z;
    const double c = std::cos(-rad);
    const double s = std::sin(-rad);
    p.y = pivot.y + dy * c - dz * s;
    p.z = pivot.z + dy * s + dz * c;
}

double forward_pitch_deg(vrfusion_fbt::ChestVec3d up) {
    return std::atan2(-up.z, up.y) / kDeg;
}
} // namespace

int main() {
    using namespace vrfusion_fbt;

    // 1. Disabled by default (opt-in) preserves exact raw shoulderUp even with protraction.
    {
        auto in = make_upright_base();
        in.enabled = false;
        pitch_point_forward(in.shoulderCenter, in.spine, 12.0 * kDeg);
        in.leftElbow = {-0.20, 1.35, -0.30};
        in.rightElbow = {0.20, 1.35, -0.30};
        const auto res = EvaluateChestPitchGuard(in);
        assert(!res.applied && res.correctionRad == 0.0);
        assert(near(forward_pitch_deg(res.shoulderUp), 12.0));
    }

    // 2. Straight torso + BOTH arms reaching forward -> reduces false anterior tilt,
    //    capped strictly at default 8 deg (even when raw protraction is 15 deg).
    {
        auto in = make_upright_base();
        pitch_point_forward(in.shoulderCenter, in.spine, 15.0 * kDeg);
        in.leftElbow = {-0.20, 1.35, -0.30};
        in.rightElbow = {0.20, 1.35, -0.30};
        const auto res = EvaluateChestPitchGuard(in);
        assert(res.applied);
        assert(near(res.correctionRad / kDeg, 8.0, 1e-4));
        assert(near(forward_pitch_deg(res.shoulderUp), 7.0, 1e-4));
        assert(near(detail::Norm(res.shoulderUp), 0.35, 1e-6)); // Magnitude preserved.
    }

    // 3. Hard cap at 10 deg even if caller requests 25 deg.
    {
        auto in = make_upright_base();
        in.maxCorrectionRad = 25.0 * kDeg;
        pitch_point_forward(in.shoulderCenter, in.spine, 18.0 * kDeg);
        in.leftElbow = {-0.20, 1.35, -0.30};
        in.rightElbow = {0.20, 1.35, -0.30};
        const auto res = EvaluateChestPitchGuard(in);
        assert(res.applied && near(res.correctionRad / kDeg, 10.0, 1e-4));
        assert(near(forward_pitch_deg(res.shoulderUp), 8.0, 1e-4));
    }

    // 4. Real 30 deg torso bow (spine->head and spine->shCenter pitch together) is NOT suppressed.
    {
        auto in = make_upright_base();
        in.leftElbow = {-0.20, 1.35, -0.30};
        in.rightElbow = {0.20, 1.35, -0.30};
        for (ChestVec3d* pt : {&in.shoulderCenter, &in.leftShoulder, &in.rightShoulder,
                               &in.leftElbow, &in.rightElbow, &in.head}) {
            pitch_point_forward(*pt, in.spine, 30.0 * kDeg);
        }
        const auto res = EvaluateChestPitchGuard(in);
        assert(!res.applied && res.correctionRad == 0.0);
        assert(near(forward_pitch_deg(res.shoulderUp), 30.0, 1e-4));
    }

    // 5. Only one arm reaching forward -> min(lFwd, rFwd) stays below threshold, no correction.
    {
        auto in = make_upright_base();
        pitch_point_forward(in.shoulderCenter, in.spine, 10.0 * kDeg);
        in.leftElbow = {-0.20, 1.35, -0.30}; // forward
        in.rightElbow = {0.20, 1.05, 0.0};   // relaxed down
        const auto res = EvaluateChestPitchGuard(in);
        assert(!res.applied && res.correctionRad == 0.0);
        assert(near(forward_pitch_deg(res.shoulderUp), 10.0, 1e-4));
    }

    // 6. Posterior lean (shoulderCenter behind spine->head) never tilts chest forward.
    {
        auto in = make_upright_base();
        pitch_point_forward(in.shoulderCenter, in.spine, -6.0 * kDeg);
        in.leftElbow = {-0.20, 1.35, -0.30};
        in.rightElbow = {0.20, 1.35, -0.30};
        const auto res = EvaluateChestPitchGuard(in);
        assert(!res.applied && res.correctionRad == 0.0);
        assert(near(forward_pitch_deg(res.shoulderUp), -6.0, 1e-4));
    }

    // 7. Yawed body (+90 deg yaw): guard operates in body frame, not fixed world Z.
    {
        auto in = make_upright_base();
        pitch_point_forward(in.shoulderCenter, in.spine, 6.0 * kDeg);
        in.leftElbow = {-0.20, 1.35, -0.30};
        in.rightElbow = {0.20, 1.35, -0.30};
        auto yaw90 = [](ChestVec3d& p) {
            const double x = p.x, z = p.z;
            p.x = z;
            p.z = -x;
        };
        for (ChestVec3d* pt : {&in.spine, &in.shoulderCenter, &in.leftShoulder,
                               &in.rightShoulder, &in.leftElbow, &in.rightElbow, &in.head}) {
            yaw90(*pt);
        }
        const auto res = EvaluateChestPitchGuard(in);
        assert(res.applied && near(res.correctionRad / kDeg, 6.0, 1e-3));
        assert(near(res.shoulderUp.x, 0.0, 1e-4) && near(res.shoulderUp.z, 0.0, 1e-4));
    }

    // 8. Fail-closed on untracked arms/head, narrow shoulders, or non-finite inputs.
    {
        auto in = make_upright_base();
        pitch_point_forward(in.shoulderCenter, in.spine, 10.0 * kDeg);
        in.leftElbow = {-0.20, 1.35, -0.30};
        in.rightElbow = {0.20, 1.35, -0.30};

        auto noArms = in; noArms.armsTracked = false;
        assert(!EvaluateChestPitchGuard(noArms).applied);

        auto noHead = in; noHead.headTracked = false;
        assert(!EvaluateChestPitchGuard(noHead).applied);

        auto narrow = in;
        narrow.leftShoulder = {-0.05, 1.35, 0.0};
        narrow.rightShoulder = {0.05, 1.35, 0.0};
        assert(!EvaluateChestPitchGuard(narrow).applied);

        auto bad = in;
        bad.head.y = std::numeric_limits<double>::quiet_NaN();
        assert(!EvaluateChestPitchGuard(bad).applied);
    }

    // 9. Exact gradual ramp between threshold (0.5) and full reach (1.0).
    {
        auto in = make_upright_base();
        pitch_point_forward(in.shoulderCenter, in.spine, 10.0 * kDeg);
        // Upper arms pitched ~41.4 deg above straight-down? Wait: dot(arm, forward) = 0.75 -> halfway excess = 0.5 -> ~5 deg.
        const double z = -0.75;
        const double y = -std::sqrt(1.0 - z * z);
        in.leftElbow = {in.leftShoulder.x, in.leftShoulder.y + y * 0.30, in.leftShoulder.z + z * 0.30};
        in.rightElbow = {in.rightShoulder.x, in.rightShoulder.y + y * 0.30, in.rightShoulder.z + z * 0.30};
        const auto res = EvaluateChestPitchGuard(in);
        assert(res.applied);
        assert(res.correctionRad > 3.0 * kDeg && res.correctionRad < 7.0 * kDeg);
    }

    std::cout << "CHEST_PITCH_GUARD_PASS\n";
    return 0;
}
