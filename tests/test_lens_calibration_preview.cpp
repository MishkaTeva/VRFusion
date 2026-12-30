#undef NDEBUG

#include "../driver_vrfusion/src/lens_calibration_preview.h"

#include <cassert>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <limits>
#include <vector>

using namespace vrfusion::lens_preview;

namespace {

bool Near(double a, double b, double tol = 1.0e-9) {
    return std::fabs(a - b) <= tol;
}

Scope ValidScope() {
    Scope s{};
    s.expectedGeneration = 0x100000005ULL;
    s.sampleGeneration = 0x100000005ULL;
    s.expectedEpoch = 0x200000007ULL;
    s.sampleEpoch = 0x200000007ULL;
    s.expectedPhoneId = 11u;
    s.phoneId = 11u;
    s.expectedMountId = 22u;
    s.mountId = 22u;
    s.sequence = 1u;
    s.provenance = Provenance::Synthetic;
    return s;
}

std::vector<Correspondence> SamplePoints(const RadialCoeffs& truth, size_t n,
                                         double rMin = 0.15, double rMax = 1.0) {
    std::vector<Correspondence> pts;
    pts.reserve(n);
    for (size_t i = 0; i < n; ++i) {
        const double r = rMin + (rMax - rMin) * (static_cast<double>(i) / static_cast<double>(n - 1u));
        pts.push_back({r, ForwardRadius(truth, r)});
    }
    return pts;
}

void TestPerEyeRgbFitAndRoundTrip() {
    const EyeDomain leftAsym{526.5, 531.0, 540.0, 1.0};
    const EyeDomain rightAsym{1634.25, 549.5, 540.0, 1.0};
    const RadialCoeffs truths[3] = {
        {-0.18, 0.11, 1.0}, // R
        {-0.15, 0.09, 1.0}, // G
        {-0.12, 0.07, 1.0}, // B
    };
    const Channel chs[3] = {Channel::Red, Channel::Green, Channel::Blue};

    for (Eye eye : {Eye::Left, Eye::Right}) {
        const EyeDomain& dom = (eye == Eye::Left) ? leftAsym : rightAsym;
        for (int i = 0; i < 3; ++i) {
            const auto pts = SamplePoints(truths[i], 10u);
            const auto fit = FitRadialChannel(true, eye, chs[i], ValidScope(), dom, pts);
            assert(fit.valid && fit.nonIdentityPreview && fit.reason == RejectReason::None);
            assert(fit.previewOnly && !fit.runtimeApplied &&
                   !fit.physicalLensClaim && !fit.provenanceVerified);
            assert(Near(fit.coeffs.k1, truths[i].k1, 1e-8));
            assert(Near(fit.coeffs.k2, truths[i].k2, 1e-8));
            assert(fit.maxResidual < 1e-9);
            assert(fit.minDerivativeOnDomain >= kMinDerivative);

            // Round-trip interior, mid, and near-edge (0.99 * maxR).
            for (double r : {0.0, 0.1, 0.45, 0.85, 0.99, 1.0}) {
                const double rd = ForwardRadius(fit.coeffs, r);
                const auto inv = InvertRadius(fit.coeffs, rd);
                assert(inv.valid && inv.reason == RejectReason::None);
                assert(Near(inv.undistortedR, r, 1e-9));
                assert(inv.residual <= kMaxInverseResidual);
            }

            // Inverse outside domain MUST reject (no silent clamp!).
            const double rdMax = ForwardRadius(fit.coeffs, fit.coeffs.maxR);
            const auto invOut = InvertRadius(fit.coeffs, rdMax + 1e-4);
            assert(!invOut.valid && invOut.reason == RejectReason::OutsideDomain);
            const auto invNeg = InvertRadius(fit.coeffs, -1e-4);
            assert(!invNeg.valid && invNeg.reason == RejectReason::OutsideDomain);

            // Off-axis XY forward/inverse round-trip using explicit per-eye center/radius.
            const Point2D samplePx{dom.centerX + 210.0, dom.centerY - 140.0};
            Point2D distPx{}, roundTripPx{};
            assert(ForwardXY(dom, fit.coeffs, samplePx, distPx) == RejectReason::None);
            assert(InvertXY(dom, fit.coeffs, distPx, roundTripPx) == RejectReason::None);
            assert(Near(roundTripPx.x, samplePx.x, 1e-6) && Near(roundTripPx.y, samplePx.y, 1e-6));
            // Distinct asymmetric centers must yield distinct distorted offsets.
            const Point2D farPx{dom.centerX + dom.domainRadius * 1.2, dom.centerY};
            assert(ForwardXY(dom, fit.coeffs, farPx, distPx) == RejectReason::OutsideDomain);
            assert(InvertXY(dom, fit.coeffs, {dom.centerX + dom.domainRadius * (rdMax + 0.05), dom.centerY},
                            roundTripPx) == RejectReason::OutsideDomain);
        }
    }
    // Verify asymmetric Left vs Right center actually shifts XY mapping differently for equivalent eye-local x.
    const RadialCoeffs cG{-0.15, 0.09, 1.0};
    Point2D dL{}, dR{};
    assert(ForwardXY(leftAsym, cG, {800.0, 540.0}, dL) == RejectReason::None);
    assert(ForwardXY(rightAsym, cG, {1880.0, 540.0}, dR) == RejectReason::None);
    assert(std::fabs((dL.x - 800.0) - (dR.x - 1880.0)) > 1.0);
}

void TestCenterAndDomainFailClosed() {
    const EyeDomain dom{540.0, 540.0, 540.0, 1.0};
    const Point2D center{dom.centerX, dom.centerY};
    Point2D out{123.0, 456.0};
    const double nan = std::numeric_limits<double>::quiet_NaN();
    for (const RadialCoeffs bad : {RadialCoeffs{nan, 0.0, 1.0},
                                  RadialCoeffs{-1.5, 1.0, 1.0},
                                  RadialCoeffs{0.0, 0.0, 3.0},
                                  RadialCoeffs{2.0, 0.0, 1.0}}) {
        assert(ForwardXY(dom, bad, center, out) != RejectReason::None);
        assert(InvertXY(dom, bad, center, out) != RejectReason::None);
        assert(out.x == 123.0 && out.y == 456.0);
    }
    const RadialCoeffs valid{-0.15, 0.09, 1.0};
    assert(InvertXY(dom, valid, center, out) == RejectReason::None);
    assert(out.x == center.x && out.y == center.y);
    const EyeDomain huge{std::numeric_limits<double>::max(), 540.0, 540.0, 1.0};
    assert(ForwardXY(huge, valid, {huge.centerX, huge.centerY}, out) == RejectReason::InvalidDomain);
    assert(InvertXY(huge, valid, {huge.centerX, huge.centerY}, out) == RejectReason::InvalidDomain);
    assert(out.x == center.x && out.y == center.y);
}
void TestInteriorDerivativeMinimumCaught() {
    // Both endpoints are >= 1.0: g(0) = 1.0, g(1) = 1 - 4.5 + 5.0 = 1.5,
    // YET interior minimum at s* = 4.5 / 10 = 0.45 is g(0.45) = -0.0125 < 0!
    const RadialCoeffs bad{-1.5, 1.0, 1.0};
    assert(ForwardDerivative(bad, 0.0) == 1.0);
    assert(ForwardDerivative(bad, 1.0) > 1.0);
    assert(MinDerivativeOnDomain(bad) < 0.0);

    const auto inv = InvertRadius(bad, 0.2);
    assert(!inv.valid && inv.reason == RejectReason::NonMonotonic);

    // Points generated from non-monotonic curve must be rejected by FitRadialChannel too.
    const EyeDomain dom{540.0, 540.0, 540.0, 1.0};
    const auto pts = SamplePoints(bad, 10u);
    const auto fit = FitRadialChannel(true, Eye::Left, Channel::Green, ValidScope(), dom, pts);
    assert(!fit.valid && fit.reason == RejectReason::NonMonotonic);
}

void TestDegeneracyNoisyOutliersAndScopeGates() {
    const EyeDomain dom{540.0, 540.0, 540.0, 1.0};
    const RadialCoeffs truth{-0.12, 0.05, 1.0};
    const auto goodPts = SamplePoints(truth, 8u);

    // OFF parity -> disabled, zero coeffs.
    {
        const auto r = FitRadialChannel(false, Eye::Left, Channel::Red, ValidScope(), dom, goodPts);
        assert(!r.valid && !r.nonIdentityPreview && !r.runtimeApplied && r.reason == RejectReason::Disabled);
        assert(r.coeffs.k1 == 0.0 && r.coeffs.k2 == 0.0);
    }
    // Zero distortion -> valid=true, nonIdentityPreview=false, runtimeApplied=false.
    {
        const auto zPts = SamplePoints({0.0, 0.0, 1.0}, 8u);
        const auto r = FitRadialChannel(true, Eye::Left, Channel::Green, ValidScope(), dom, zPts);
        assert(r.valid && !r.nonIdentityPreview && !r.runtimeApplied &&
               Near(r.coeffs.k1, 0.0) && Near(r.coeffs.k2, 0.0));
    }
    // Caller maxResidual above hard cap (0.005) MUST reject (GPT #530.3).
    {
        auto noisy = goodPts;
        noisy[3].distortedR += 0.05;
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, ValidScope(), dom, noisy, 1.0).reason
               == RejectReason::InvalidTolerance);
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, ValidScope(), dom, goodPts, 0.0).reason
               == RejectReason::InvalidTolerance);
    }
    // Too few points.
    assert(FitRadialChannel(true, Eye::Left, Channel::Red, ValidScope(), dom,
                            SamplePoints(truth, 5u)).reason == RejectReason::InsufficientPoints);
    // Degenerate radii (narrow span < 0.25 * maxR).
    assert(FitRadialChannel(true, Eye::Left, Channel::Red, ValidScope(), dom,
                            SamplePoints(truth, 8u, 0.50, 0.60)).reason == RejectReason::DegenerateRadii);
    // Outlier point -> HighResidual.
    {
        auto noisy = goodPts;
        noisy[3].distortedR += 0.05;
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, ValidScope(), dom, noisy).reason
               == RejectReason::HighResidual);
    }
    // Non-finite point.
    {
        auto nf = goodPts;
        nf[0].distortedR = std::numeric_limits<double>::quiet_NaN();
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, ValidScope(), dom, nf).reason
               == RejectReason::NonFinite);
    }
    // Invalid enums, unknown provenance, wrong 64-bit gen/epoch/phone/mount, stale, revoked.
    assert(FitRadialChannel(true, static_cast<Eye>(9), Channel::Red, ValidScope(), dom, goodPts).reason
           == RejectReason::InvalidEnum);
    assert(FitRadialChannel(true, Eye::Left, static_cast<Channel>(9), ValidScope(), dom, goodPts).reason
           == RejectReason::InvalidEnum);
    {
        auto s = ValidScope(); s.provenance = Provenance::Unknown;
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, s, dom, goodPts).reason
               == RejectReason::UnknownProvenance);
        s = ValidScope(); s.sampleGeneration = 0x200000005ULL;
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, s, dom, goodPts).reason
               == RejectReason::InvalidScope);
        s = ValidScope(); s.sampleEpoch = 0x300000007ULL;
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, s, dom, goodPts).reason
               == RejectReason::InvalidScope);
        s = ValidScope(); s.phoneId = 99u;
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, s, dom, goodPts).reason
               == RejectReason::InvalidScope);
        s = ValidScope(); s.mountId = 88u;
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, s, dom, goodPts).reason
               == RejectReason::InvalidScope);
        s = ValidScope(); s.stale = true;
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, s, dom, goodPts).reason
               == RejectReason::Stale);
        s = ValidScope(); s.revoked = true;
        assert(FitRadialChannel(true, Eye::Left, Channel::Red, s, dom, goodPts).reason
               == RejectReason::Revoked);
    }
}

void TestMutuallyExclusiveIpdModes() {
    // OFF default identity matching actual OpenVR driver_vrfusion.cpp:1509
    // (*pfLeft=-1, *pfRight=+1, *pfTop=-1, *pfBottom=+1).
    const auto off = EvaluateIpdPreview(false, IpdMode::Off, 0.0, 0);
    assert(off.valid && !off.nonIdentityPreview && !off.runtimeApplied && off.reason == RejectReason::Disabled);
    assert(Near(off.projection.left, -1.0) && Near(off.projection.right, 1.0) &&
           Near(off.projection.top, -1.0) && Near(off.projection.bottom, 1.0) &&
           off.pixelIpdShift == 0);

    // Enabled Off with non-zero shift must strictly reject (no silent ignore).
    assert(EvaluateIpdPreview(true, IpdMode::Off, 0.05, 0).reason == RejectReason::DoubleIpdShift);
    assert(EvaluateIpdPreview(true, IpdMode::Off, 0.0, 5).reason == RejectReason::DoubleIpdShift);

    // ProjectionTangent shifts only left/right, keeps top=-1/bottom=+1, rejects pixelIpdShift.
    const auto tanOk = EvaluateIpdPreview(true, IpdMode::ProjectionTangent, 0.1, 0);
    assert(tanOk.valid && tanOk.nonIdentityPreview && !tanOk.runtimeApplied &&
           Near(tanOk.projection.left, -0.9) && Near(tanOk.projection.right, 1.1) &&
           Near(tanOk.projection.top, -1.0) && Near(tanOk.projection.bottom, 1.0) &&
           tanOk.pixelIpdShift == 0);
    assert(EvaluateIpdPreview(true, IpdMode::ProjectionTangent, 0.1, 10).reason
           == RejectReason::DoubleIpdShift);

    // PixelShift keeps ProjectionRaw at (-1,+1,-1,+1) and rejects nonzero tangentOffset.
    const auto pxOk = EvaluateIpdPreview(true, IpdMode::PixelShift, 0.0, 24);
    assert(pxOk.valid && pxOk.nonIdentityPreview && !pxOk.runtimeApplied &&
           Near(pxOk.projection.left, -1.0) && Near(pxOk.projection.right, 1.0) &&
           Near(pxOk.projection.top, -1.0) && Near(pxOk.projection.bottom, 1.0) &&
           pxOk.pixelIpdShift == 24);
    assert(EvaluateIpdPreview(true, IpdMode::PixelShift, 0.05, 24).reason
           == RejectReason::DoubleIpdShift);
    assert(EvaluateIpdPreview(true, IpdMode::PixelShift, 0.0, 101).reason
           == RejectReason::InvalidIpd);
    // INT_MIN / INT_MAX regression (no std::abs(int) UB).
    assert(EvaluateIpdPreview(true, IpdMode::PixelShift, 0.0, std::numeric_limits<int>::min()).reason
           == RejectReason::InvalidIpd);
    assert(EvaluateIpdPreview(true, IpdMode::PixelShift, 0.0, std::numeric_limits<int>::max()).reason
           == RejectReason::InvalidIpd);
    assert(EvaluateIpdPreview(true, static_cast<IpdMode>(9), 0.0, 0).reason
           == RejectReason::InvalidEnum);
}

} // namespace

int main() {
    TestPerEyeRgbFitAndRoundTrip();
    TestCenterAndDomainFailClosed();
    TestInteriorDerivativeMinimumCaught();
    TestDegeneracyNoisyOutliersAndScopeGates();
    TestMutuallyExclusiveIpdModes();
    std::printf("LENS_CALIBRATION_PREVIEW_PASS\n");
    return 0;
}
