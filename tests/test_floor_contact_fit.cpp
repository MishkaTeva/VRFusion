#include "floor_contact_fit.h"

#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cmath>
#include <iostream>
#include <limits>
#include <vector>

namespace {
bool near(double a, double b, double eps = 1e-6) {
    return std::fabs(a - b) <= eps;
}
} // namespace

int main() {
    using namespace vrfusion_fbt;

    const FittedFloorPlane previous{0.01, -0.02, 0.05};

    // 1. Exact tilted plane recovered cleanly with low residual.
    {
        const double sx = 0.05, sz = -0.04, y0 = 0.02;
        std::vector<FloorContactSample> pts = {
            {{-0.6, sx * -0.6 + sz * 1.6 + y0, 1.6}, true, 1.0},
            {{ 0.6, sx *  0.6 + sz * 1.6 + y0, 1.6}, true, 1.0},
            {{-0.5, sx * -0.5 + sz * 2.8 + y0, 2.8}, true, 1.0},
            {{ 0.5, sx *  0.5 + sz * 2.8 + y0, 2.8}, true, 1.0},
        };
        const auto res = FitWalkAroundFloorPlane(pts.data(), pts.size(), previous);
        assert(res.accepted && res.usedSamples == 4);
        assert(near(res.plane.slopeX, sx, 1e-6));
        assert(near(res.plane.slopeZ, sz, 1e-6));
        assert(near(res.plane.offsetY, y0, 1e-6));
        assert(res.rmsMeters < 1e-6 && res.maxAbsResidualMeters < 1e-6);
    }

    // 2. Collinear straight-line walk fails closed and preserves previous plane.
    {
        std::vector<FloorContactSample> pts = {
            {{0.0, 0.0, 1.5}, true, 1.0},
            {{0.0, 0.0, 2.0}, true, 1.0},
            {{0.0, 0.0, 2.5}, true, 1.0},
            {{0.0, 0.0, 3.0}, true, 1.0},
        };
        const auto res = FitWalkAroundFloorPlane(pts.data(), pts.size(), previous);
        assert(!res.accepted);
        assert(res.plane.slopeX == previous.slopeX && res.plane.slopeZ == previous.slopeZ && res.plane.offsetY == previous.offsetY);
    }

    // 3. High residual / shoe outlier rejected without overwriting previous plane.
    {
        std::vector<FloorContactSample> pts = {
            {{-0.6, 0.00, 1.6}, true, 1.0},
            {{ 0.6, 0.00, 1.6}, true, 1.0},
            {{-0.6, 0.00, 2.8}, true, 1.0},
            {{ 0.6, 0.12, 2.8}, true, 1.0}, // 12 cm corner outlier -> 3 cm RMS on 4 points
        };
        const auto res = FitWalkAroundFloorPlane(pts.data(), pts.size(), previous);
        assert(!res.accepted && res.rmsMeters > 0.025);
        assert(res.plane.offsetY == previous.offsetY);

        // With 6 perimeter points + 1 center 10 cm outlier (low leverage),
        // maxAbsResidualMeters exceeds 6 cm directly.
        std::vector<FloorContactSample> pts7 = {
            {{-0.6, 0.00, 1.6}, true, 1.0},
            {{ 0.0, 0.00, 1.6}, true, 1.0},
            {{ 0.6, 0.00, 1.6}, true, 1.0},
            {{-0.6, 0.00, 2.8}, true, 1.0},
            {{ 0.0, 0.00, 2.8}, true, 1.0},
            {{ 0.6, 0.00, 2.8}, true, 1.0},
            {{ 0.0, 0.10, 2.2}, true, 1.0},
        };
        const auto res7 = FitWalkAroundFloorPlane(pts7.data(), pts7.size(), previous);
        assert(!res7.accepted && res7.maxAbsResidualMeters > 0.06);
        assert(res7.plane.offsetY == previous.offsetY);
    }

    // 4. Excessive tilt (> 15 deg) rejected.
    {
        std::vector<FloorContactSample> pts = {
            {{-0.6, -0.25, 1.6}, true, 1.0},
            {{ 0.6,  0.25, 1.6}, true, 1.0},
            {{-0.6, -0.25, 2.8}, true, 1.0},
            {{ 0.6,  0.25, 2.8}, true, 1.0},
        };
        const auto res = FitWalkAroundFloorPlane(pts.data(), pts.size(), previous);
        assert(!res.accepted && res.tiltDegrees > 15.0);
        assert(res.plane.slopeX == previous.slopeX);
    }

    // 5. Unconfident / NaN / invalid-weight samples ignored cleanly.
    {
        const double nan = std::numeric_limits<double>::quiet_NaN();
        std::vector<FloorContactSample> pts = {
            {{-0.6, 0.0, 1.6}, true, 1.0},
            {{ 0.6, 0.0, 1.6}, true, 1.0},
            {{-0.6, 0.0, 2.8}, true, 1.0},
            {{ 0.6, 0.0, 2.8}, true, 1.0},
            {{ 0.0, 5.0, 2.0}, false, 1.0},
            {{ nan, 0.0, 2.0}, true, 1.0},
            {{ 0.0, 5.0, 2.0}, true, 0.0},
        };
        const auto res = FitWalkAroundFloorPlane(pts.data(), pts.size(), previous);
        assert(res.accepted && res.usedSamples == 4 && near(res.plane.offsetY, 0.0));
    }

    // 6. T4 SoleContactProfile: valid mild linear drift preserved, clamped at ends (no extrapolation).
    {
        SoleContactProfile profile;
        std::vector<SoleDepthSample> samples = {
            {1.6, 0.005, true},
            {2.1, 0.015, true},
            {2.6, 0.025, true},
            {3.1, 0.035, true},
        };
        assert(profile.Fit(samples.data(), samples.size(), 0.01));
        assert(!profile.UsingFallback() && profile.KnotCount() == 4);
        assert(near(profile.OffsetAt(1.6), 0.005, 1e-6));
        assert(near(profile.OffsetAt(2.35), 0.020, 1e-6));
        assert(near(profile.OffsetAt(0.5), 0.005, 1e-6));   // clamped below min knot
        assert(near(profile.OffsetAt(9.0), 0.035, 1e-6));   // clamped above max knot
        assert(near(profile.ClearanceMeters(0.05, 2.35), 0.030, 1e-6));
        assert(std::isnan(profile.ClearanceMeters(std::numeric_limits<double>::quiet_NaN(), 2.0)));
    }

    // 7. T4 steep step enforces exact |d(offset)/dz| <= 0.03 and rejects excessive residual -> fallback.
    {
        SoleContactProfile profile;
        // Raw offsets jump from -0.04 at 1.6 m to +0.04 at 3.1 m (slope 0.053 > 0.03),
        // so Lipschitz-limited curve leaves RMS > 0.01 and must fail back cleanly if tight.
        std::vector<SoleDepthSample> steep = {
            {1.6, -0.04, true},
            {3.1,  0.04, true},
        };
        assert(!profile.Fit(steep.data(), steep.size(), 0.012, 0.01));
        assert(profile.UsingFallback() && near(profile.OffsetAt(2.0), 0.012));

        // With generous residual tolerance, accepted curve MUST satisfy |dy/dz| <= 0.03 and stay symmetric.
        assert(profile.Fit(steep.data(), steep.size(), 0.012, 0.05));
        assert(!profile.UsingFallback());
        const double dz = profile.KnotDepth(1) - profile.KnotDepth(0);
        const double dy = profile.KnotOffset(1) - profile.KnotOffset(0);
        assert(std::fabs(dy / dz) <= SoleContactProfile::kMaxSlope + 1e-9);
        assert(near(profile.KnotOffset(0), -profile.KnotOffset(1), 1e-9)); // zero-bias symmetry
    }

    // 8. T4 out-of-range depths, insufficient span, and NaN fall back cleanly.
    {
        SoleContactProfile profile;
        std::vector<SoleDepthSample> narrow = {
            {2.00, 0.01, true},
            {2.05, 0.01, true},
        };
        assert(!profile.Fit(narrow.data(), narrow.size(), 0.018));
        assert(profile.UsingFallback() && near(profile.OffsetAt(2.0), 0.018));
        assert(near(profile.OffsetAt(std::numeric_limits<double>::quiet_NaN()), 0.018));

        std::vector<SoleDepthSample> outside = {
            {0.8, 0.02, true},
            {4.5, 0.02, true},
        };
        assert(!profile.Fit(outside.data(), outside.size(), 0.018));
        assert(profile.UsingFallback());
    }

    // 9. Non-finite / negative / out-of-domain FloorFitConfig fails closed before arithmetic.
    {
        const double nan = std::numeric_limits<double>::quiet_NaN();
        const double inf = std::numeric_limits<double>::infinity();
        constexpr double kHalfPi = 1.57079632679489661923;
        std::vector<FloorContactSample> flat = {
            {{-0.6, 0.0, 1.6}, true, 1.0},
            {{ 0.6, 0.0, 1.6}, true, 1.0},
            {{-0.6, 0.0, 2.8}, true, 1.0},
            {{ 0.6, 0.0, 2.8}, true, 1.0},
        };
        const auto checkRejected = [&](const FloorFitConfig& cfg) {
            const auto r = FitWalkAroundFloorPlane(flat.data(), flat.size(), previous, cfg);
            assert(!r.accepted && r.usedSamples == 0);
            assert(r.plane.slopeX == previous.slopeX &&
                   r.plane.slopeZ == previous.slopeZ &&
                   r.plane.offsetY == previous.offsetY);
        };

        FloorFitConfig c{};
        c = {}; c.minSamples = 2; checkRejected(c);
        c = {}; c.minSamples = 0; checkRejected(c);

        for (double bad : {nan, inf, -inf, -0.1, 0.0}) {
            c = {}; c.minMinorSpreadMeters = bad; checkRejected(c);
        }
        for (double bad : {nan, inf, -inf, -0.001}) {
            c = {}; c.maxRmsMeters = bad; checkRejected(c);
            c = {}; c.maxOutlierMeters = bad; checkRejected(c);
            c = {}; c.maxTiltRadians = bad; checkRejected(c);
        }
        c = {}; c.maxTiltRadians = kHalfPi; checkRejected(c);
        c = {}; c.maxTiltRadians = kHalfPi + 0.1; checkRejected(c);

        // Valid zero boundaries: exact flat noiseless plane accepted.
        FloorFitConfig zeroOk{};
        zeroOk.maxRmsMeters = 0.0;
        zeroOk.maxOutlierMeters = 0.0;
        zeroOk.maxTiltRadians = 0.0;
        const auto okZero = FitWalkAroundFloorPlane(flat.data(), flat.size(), previous, zeroOk);
        assert(okZero.accepted && okZero.usedSamples == 4 && near(okZero.plane.offsetY, 0.0));

        // Slightly tilted plane rejected when maxTiltRadians == 0.0.
        std::vector<FloorContactSample> tilted = {
            {{-0.6, -0.01, 1.6}, true, 1.0},
            {{ 0.6,  0.01, 1.6}, true, 1.0},
            {{-0.6, -0.01, 2.8}, true, 1.0},
            {{ 0.6,  0.01, 2.8}, true, 1.0},
        };
        const auto rejTilt = FitWalkAroundFloorPlane(tilted.data(), tilted.size(), previous, zeroOk);
        assert(!rejTilt.accepted && rejTilt.plane.slopeX == previous.slopeX);
    }

    std::cout << "FLOOR_CONTACT_FIT_PASS\n";
    return 0;
}
