#include "fbt_twist_axis.h"
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <limits>

using namespace vrfusion;

namespace {
void Require(bool cond, const char* msg) {
    if (!cond) {
        std::fprintf(stderr, "FAIL: %s\n", msg);
        std::exit(1);
    }
}
} // namespace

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
            Require(cal.Observe(upper, lower), "clean observe");
        }
        LimbVec3 out{0.0, 1.0, 0.0};
        const auto rep = cal.Finalize(out);
        Require(rep.status == TwistAxisStatus::Ready && rep.committed, "clean ready");
        Require(std::fabs(out.x - 1.0) < 1e-9, "clean x");
        Require(std::fabs(out.y) < 1e-9 && std::fabs(out.z) < 1e-9, "clean yz");
        Require(rep.sweepDeg >= 60.0 && rep.rmsWobbleDeg < 1e-9, "clean sweep/wobble");
    }

    // 2. Insufficient sweep preserves prior axis.
    {
        FbtTwistAxisCalibrator cal;
        cal.Begin({1.0, 0.0, 0.0});
        const LimbVec3 upper{0.0, -1.0, 0.0};
        for (int i = 0; i < 10; ++i) {
            const double ang = (25.0 + i * 1.0) * kDegToRad; // only 9 deg sweep
            Require(cal.Observe(upper, {0.0, -std::cos(ang), std::sin(ang)}), "small sweep observe");
        }
        LimbVec3 prior{0.0, 0.0, 1.0};
        const auto rep = cal.Finalize(prior);
        Require(rep.status == TwistAxisStatus::InsufficientSweep && !rep.committed, "small sweep reject");
        Require(prior.z == 1.0, "small sweep prior preserved");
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
            Require(cal.Observe(upper, lower), "wobble observe");
        }
        LimbVec3 prior{0.0, 1.0, 0.0};
        const auto rep = cal.Finalize(prior);
        Require(rep.status == TwistAxisStatus::HighWobbleResidual && !rep.committed, "wobble reject");
        Require(prior.y == 1.0, "wobble prior preserved");
    }

    // 4. Too few samples and invalid NaN input preserve prior axis.
    {
        FbtTwistAxisCalibrator cal;
        cal.Begin({1.0, 0.0, 0.0});
        const double nan = std::numeric_limits<double>::quiet_NaN();
        Require(!cal.Observe({nan, 0.0, 0.0}, {0.0, -1.0, 0.0}), "nan rejected");
        Require(cal.Observe({0.0, -1.0, 0.0}, {0.0, -0.5, 0.866}), "valid single sample");
        LimbVec3 prior{0.2, 0.3, 0.4};
        Require(cal.Finalize(prior).status == TwistAxisStatus::InsufficientSamples, "insufficient samples");
        Require(prior.x == 0.2, "insufficient prior preserved");
    }

    // 5. Rejected straight/folded frames must NOT pollute sweepDeg.
    {
        FbtTwistAxisCalibrator cal;
        cal.Begin({1.0, 0.0, 0.0});
        const LimbVec3 upper{0.0, -1.0, 0.0};
        // Straight (~0 deg) and folded (~179 deg) are rejected before updating min/max bend.
        Require(!cal.Observe(upper, {0.0, -1.0, 0.0}), "0 deg rejected");
        Require(!cal.Observe(upper, {0.0, -std::cos(5.0 * kDegToRad), std::sin(5.0 * kDegToRad)}), "5 deg rejected");
        Require(!cal.Observe(upper, {0.0, std::cos(1.0 * kDegToRad), std::sin(1.0 * kDegToRad)}), "179 deg rejected");
        // 8 identical accepted frames at 45 deg -> true sweep is 0 deg, NOT 179 deg.
        const double a45 = 45.0 * kDegToRad;
        for (unsigned i = 0; i < FbtTwistAxisCalibrator::kMinSamples; ++i) {
            Require(cal.Observe(upper, {0.0, -std::cos(a45), std::sin(a45)}), "45 deg accepted");
        }
        LimbVec3 prior{0.0, 0.0, 1.0};
        const auto rep = cal.Finalize(prior);
        Require(rep.status == TwistAxisStatus::InsufficientSweep && !rep.committed, "polluted sweep blocked");
        Require(rep.sweepDeg < 1e-9, "sweep strictly reflects accepted frames");
        Require(prior.z == 1.0, "prior preserved after rejected sweep");
    }

    // 6. Capacity cap (kMaxHistory=128): post-cap frames are rejected so axis, sweep, and RMS match.
    {
        FbtTwistAxisCalibrator cal;
        cal.Begin({1.0, 0.0, 0.0});
        const LimbVec3 upper{0.0, -1.0, 0.0};
        for (unsigned i = 0; i < FbtTwistAxisCalibrator::kMaxHistory; ++i) {
            const double ang = (25.0 + (static_cast<double>(i % 60))) * kDegToRad; // 25..84 deg
            Require(cal.Observe(upper, {0.0, -std::cos(ang), std::sin(ang)}), "pre-cap accepted");
        }
        // Frame 129+ with wildly rotated axis (around +Y/+Z) and wider angle must be rejected.
        Require(!cal.Observe({1.0, 0.0, 0.0}, {std::cos(120.0 * kDegToRad), 0.0, std::sin(120.0 * kDegToRad)}), "post-cap rejected");
        LimbVec3 out{};
        const auto rep = cal.Finalize(out);
        Require(rep.status == TwistAxisStatus::Ready && rep.committed, "cap ready");
        Require(std::fabs(out.x - 1.0) < 1e-9, "cap axis uncorrupted");
        Require(std::fabs(out.y) < 1e-9 && std::fabs(out.z) < 1e-9, "cap axis yz zero");
        Require(std::fabs(rep.sweepDeg - 59.0) < 1e-6, "cap sweep uncorrupted");
        Require(rep.rmsWobbleDeg < 1e-9, "cap rms uncorrupted");
    }

    // 7. Huge finite vectors (1e200 / 1e308) must not overflow normalization.
    {
        FbtTwistAxisCalibrator cal;
        cal.Begin({1e300, 0.0, 0.0});
        const LimbVec3 upper{0.0, -1e200, 0.0};
        for (int i = 0; i < 10; ++i) {
            const double ang = (20.0 + i * 7.0) * kDegToRad;
            const LimbVec3 lower{0.0, -1e200 * std::cos(ang), 1e200 * std::sin(ang)};
            Require(cal.Observe(upper, lower), "huge vector observe");
        }
        LimbVec3 out{};
        const auto rep = cal.Finalize(out);
        Require(rep.status == TwistAxisStatus::Ready && rep.committed, "huge vector ready");
        Require(std::fabs(out.x - 1.0) < 1e-9, "huge vector axis");
    }

    std::printf("FBT_TWIST_AXIS_PASS\n");
    return 0;
}
