#include "fbt_twist_axis.h"
#include <cassert>
#include <cmath>
#include <cstdio>

using namespace vrfusion;

int main() {
    constexpr double kDegToRad = 3.14159265358979323846 / 180.0;

    // 1. Clean knee flexion sweep around +X axis recovers exact unit +X axis.
    {
        FbtTwistAxisCalibrator cal;
        cal.Begin({1.0, 0.0, 0.0});
        const LimbVec3 upper{0.0, -1.0, 0.0};
        for (int i = 0; i < 10; ++i) {
            const double ang = (20.0 + i * 7.0) * kDegToRad; // 20..83 deg sweep
            const LimbVec3 lower{0.0, -std::cos(ang), std::sin(ang)};
            assert(cal.Observe(upper, lower));
        }
        LimbVec3 out{0.0, 1.0, 0.0};
        const auto rep = cal.Finalize(out);
        assert(rep.status == TwistAxisStatus::Ready && rep.committed);
        assert(std::fabs(out.x - 1.0) < 1e-6);
        assert(std::fabs(out.y) < 1e-6 && std::fabs(out.z) < 1e-6);
        assert(rep.sweepDeg >= 60.0 && rep.rmsWobbleDeg < 1e-3);
    }

    // 2. Insufficient sweep preserves prior axis.
    {
        FbtTwistAxisCalibrator cal;
        cal.Begin({1.0, 0.0, 0.0});
        const LimbVec3 upper{0.0, -1.0, 0.0};
        for (int i = 0; i < 10; ++i) {
            const double ang = (25.0 + i * 1.0) * kDegToRad; // only 9 deg sweep
            cal.Observe(upper, {0.0, -std::cos(ang), std::sin(ang)});
        }
        LimbVec3 prior{0.0, 0.0, 1.0};
        const auto rep = cal.Finalize(prior);
        assert(rep.status == TwistAxisStatus::InsufficientSweep && !rep.committed);
        assert(prior.z == 1.0);
    }

    // 3. High out-of-plane wobble rejects atomically.
    {
        FbtTwistAxisCalibrator cal;
        cal.Begin({1.0, 0.0, 0.0});
        const LimbVec3 upper{0.0, -1.0, 0.0};
        for (int i = 0; i < 10; ++i) {
            const double ang = (20.0 + i * 7.0) * kDegToRad;
            const double yaw = (i % 2 == 0) ? 0.55 : -0.55;
            LimbVec3 lower{std::sin(yaw) * std::sin(ang), -std::cos(ang), std::cos(yaw) * std::sin(ang)};
            cal.Observe(upper, lower);
        }
        LimbVec3 prior{0.0, 1.0, 0.0};
        const auto rep = cal.Finalize(prior);
        assert(rep.status == TwistAxisStatus::HighWobbleResidual && !rep.committed);
        assert(prior.y == 1.0);
    }

    // 4. Too few samples and invalid NaN input preserve prior axis.
    {
        FbtTwistAxisCalibrator cal;
        cal.Begin({1.0, 0.0, 0.0});
        assert(!cal.Observe({NAN, 0.0, 0.0}, {0.0, -1.0, 0.0}));
        assert(cal.Observe({0.0, -1.0, 0.0}, {0.0, -0.5, 0.866}));
        LimbVec3 prior{0.2, 0.3, 0.4};
        assert(cal.Finalize(prior).status == TwistAxisStatus::InsufficientSamples);
        assert(prior.x == 0.2);
    }

    std::printf("FBT_TWIST_AXIS_PASS\n");
    return 0;
}
