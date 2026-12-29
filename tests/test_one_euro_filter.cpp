#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cfloat>
#include <cmath>
#include <iostream>
#include <limits>
#include "one_euro_filter.h"

int main() {
    using namespace vrfusion_fbt;

    const double nan = std::numeric_limits<double>::quiet_NaN();
    const double inf = std::numeric_limits<double>::infinity();

    // 1. Non-finite inputs are rejected without corrupting state.
    OneEuroFilter1D f(1.0, 0.2, 1.0, 0.5);
    double out = 0.0;
    assert(!f.Filter(nan, 0.0, out));
    assert(!f.Filter(1.0, inf, out));
    assert(!f.Initialized());

    // 2. First valid sample passes through untouched.
    assert(f.Filter(0.5, 1.0, out) && std::fabs(out - 0.5) < 1e-12);

    // 3. Duplicate timestamp returns false and preserves last filtered value and out.
    assert(!f.Filter(9.9, 1.0, out) && std::fabs(out - 0.5) < 1e-12);
    assert(std::fabs(f.LastValue() - 0.5) < 1e-12);

    // 4. Stationary jitter reduction: alternating ±0.02m noise at 30 Hz is damped significantly.
    double maxAbs = 0.0;
    OneEuroFilter1D jitter(1.0, 0.05, 1.0, 0.5);
    assert(jitter.Filter(0.0, 0.0, out));
    for (int i = 1; i <= 60; ++i) {
        const double t = static_cast<double>(i) / 30.0;
        const double noisy = (i % 2 == 0) ? 0.02 : -0.02;
        assert(jitter.Filter(noisy, t, out));
        if (i > 10 && std::fabs(out) > maxAbs) maxAbs = std::fabs(out);
    }
    assert(maxAbs < 0.010);

    // 5. Fast swing responsiveness: beta > 0 tracks rapid step far faster than pure low-pass (beta = 0).
    OneEuroFilter1D adaptive(1.0, 0.5, 1.0, 0.5);
    OneEuroFilter1D slow(1.0, 0.0, 1.0, 0.5);
    double outA = 0.0, outS = 0.0;
    assert(adaptive.Filter(0.0, 0.0, outA) && slow.Filter(0.0, 0.0, outS));
    for (int i = 1; i <= 3; ++i) {
        const double t = static_cast<double>(i) / 30.0;
        assert(adaptive.Filter(1.0, t, outA) && slow.Filter(1.0, t, outS));
    }
    assert(outA > outS + 0.15);
    const double fastAdapt = outA;

    // 6. Stall gap (> maxGapSec) resets cleanly to the new sample.
    assert(adaptive.Filter(5.0, 2.0, outA) && std::fabs(outA - 5.0) < 1e-12);

    // 7. Backward clock jump resets cleanly to the new sample.
    assert(adaptive.Filter(-2.0, 1.0, outA) && std::fabs(outA - (-2.0)) < 1e-12);

    // 8. GPT 219: +Inf / NaN / negative constructor params fall back cleanly to finite defaults.
    OneEuroFilter1D bad(inf, inf, nan, inf);
    assert(bad.MinCutoff() == OneEuroFilter1D::kDefaultMinCutoff);
    assert(bad.Beta() == OneEuroFilter1D::kDefaultBeta);
    assert(bad.DCutoff() == OneEuroFilter1D::kDefaultDCutoff);
    assert(bad.MaxGapSec() == OneEuroFilter1D::kDefaultMaxGapSec);
    assert(bad.Filter(0.0, 0.0, out));
    assert(bad.Filter(0.0, 0.033, out) && std::isfinite(out)); // no betaInf * 0 -> NaN!
    // 0.033 + 1e-308 rounds to 0.033 in double -> duplicate timestamp returns false.
    assert(!bad.Filter(1.0, 0.033 + 1e-308, out) && std::isfinite(out));
    // Distinct tiny dt (near ULP at 0.033) handles huge derivative safely without NaN/Inf.
    assert(bad.Filter(1.0, 0.033 + 1e-16, out) && std::isfinite(out));

    // 9. GPT 219: 3D transactional commit — overflow on Y leaves X/Y/Z and out untouched,
    //    and a valid retry at the SAME timestamp succeeds!
    OneEuroFilter3D ovY;
    Vec3d vout{123.0, 456.0, 789.0};
    assert(ovY.Filter({0.0, -DBL_MAX, 0.0}, 1.0, vout));
    const Vec3d savedY = vout;
    assert(!ovY.Filter({1.0, DBL_MAX, 2.0}, 1.033, vout));
    assert(vout.x == savedY.x && vout.y == savedY.y && vout.z == savedY.z);
    // Valid retry at the EXACT same timestamp (1.033) succeeds cleanly!
    assert(ovY.Filter({1.0, -DBL_MAX, 2.0}, 1.033, vout));
    assert(std::isfinite(vout.x) && std::isfinite(vout.y) && std::isfinite(vout.z));
    assert(vout.x > 0.0 && vout.z > 0.0);

    // Same overflow atomicity test on Z.
    OneEuroFilter3D ovZ;
    Vec3d voutZ{};
    assert(ovZ.Filter({0.0, 0.0, -DBL_MAX}, 1.0, voutZ));
    const Vec3d savedZ = voutZ;
    assert(!ovZ.Filter({1.0, 2.0, DBL_MAX}, 1.033, voutZ));
    assert(voutZ.x == savedZ.x && voutZ.y == savedZ.y && voutZ.z == savedZ.z);
    assert(ovZ.Filter({1.0, 2.0, -DBL_MAX}, 1.033, voutZ));
    assert(std::isfinite(voutZ.x) && std::isfinite(voutZ.y) && std::isfinite(voutZ.z));
    assert(voutZ.x > 0.0 && voutZ.y > 0.0);

    // 10. 3D filter rejects partial NaN atomically without updating any axis.
    OneEuroFilter3D f3;
    Vec3d v3{};
    assert(f3.Filter({1.0, 2.0, 3.0}, 0.0, v3));
    assert(!f3.Filter({1.0, nan, 3.0}, 0.033, v3));
    assert(f3.Filter({1.0, 2.0, 3.0}, 0.033, v3));
    assert(std::fabs(v3.x - 1.0) < 1e-12 && std::fabs(v3.y - 2.0) < 1e-12 && std::fabs(v3.z - 3.0) < 1e-12);

    std::cout << "ONE_EURO_FILTER_PASS jitter_max=" << maxAbs
              << " fast_adapt=" << fastAdapt << " fast_slow=" << outS << "\n";
    return 0;
}
