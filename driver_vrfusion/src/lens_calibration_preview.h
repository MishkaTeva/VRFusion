#pragma once

// A5/D5 offline per-eye RGB radial lens calibration preview (strictly OFF).
//
// Fits and validates a 2-term Brown-Conrady radial distortion model
//   r_d(r) = r * (1 + k1 * r^2 + k2 * r^4)
// independently per eye (Left/Right) and per channel (Red/Green/Blue) using
// explicit synthetic or operator-declared point correspondences.
//
// Safety invariants:
//   - Preview only: never modifies HMD, driver, settings, Android, overlay,
//     QP-map, or encoder state. Makes no physical lens/calibration claim.
//   - Analytic monotonicity proof over the ENTIRE domain [0, domainMaxR] using
//     the quadratic derivative g(s) = 1 + 3*k1*s + 5*k2*s^2 (including its
//     interior critical point s* = -3*k1 / (10*k2) when k2 > 0).
//   - Safeguarded Newton-Raphson + bisection inverse with NO silent clamping:
//     distorted radii outside [0, f(domainMaxR)] are explicitly rejected.
//   - Mutually exclusive ProjectionRaw tangent shift vs existing pixel IPD
//     shift (double shift is rejected).
//   - Full 64-bit scope checks (generation, epoch, phoneId, mountId),
//     provenance enum validation, stale/revoked gating, and exact OFF identity.

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <optional>
#include <vector>

namespace vrfusion::lens_preview {

constexpr size_t kMinPoints = 6u;
constexpr size_t kMinDistinctRadii = 4u;
constexpr size_t kMaxPoints = 256u;
constexpr double kMaxAbsK1 = 1.5;
constexpr double kMaxAbsK2 = 1.5;
constexpr double kMinDomainRadius = 1.0;
constexpr double kMaxDomainRadius = 4096.0;
constexpr double kMaxAbsCenterPx = 16384.0; // Bounded reference-image coordinate, not a measured optical center.
constexpr double kMaxDomainMaxR = 2.0;
constexpr double kMinDerivative = 0.05;
constexpr double kMaxConditionNumber = 1.0e6;
constexpr double kDefaultMaxResidual = 0.005;
constexpr int kMaxInverseIters = 32;
constexpr double kInverseTol = 1.0e-11;
constexpr double kMaxInverseResidual = 1.0e-9;
constexpr double kMaxTangentShift = 0.35;
constexpr int kMaxPixelIpdShift = 100; // Matches StereoGeometry.java::clampEyeShift.

enum class Eye { Left, Right };
enum class Channel { Red, Green, Blue };
enum class Provenance { Unknown, Synthetic, OperatorDeclared };
enum class IpdMode { Off, ProjectionTangent, PixelShift };

enum class RejectReason {
    None,
    Disabled,
    InvalidEnum,
    UnknownProvenance,
    InvalidScope,
    Revoked,
    Stale,
    InvalidDomain,
    InsufficientPoints,
    DegenerateRadii,
    IllConditioned,
    CoeffOutOfRange,
    NonMonotonic,
    HighResidual,
    InvalidTolerance,
    NonFinite,
    OutsideDomain,
    InverseDidNotConverge,
    DoubleIpdShift,
    InvalidIpd,
};

inline const char* RejectReasonName(RejectReason r) {
    switch (r) {
        case RejectReason::None: return "none";
        case RejectReason::Disabled: return "disabled";
        case RejectReason::InvalidEnum: return "invalid_enum";
        case RejectReason::UnknownProvenance: return "unknown_provenance";
        case RejectReason::InvalidScope: return "invalid_scope";
        case RejectReason::Revoked: return "revoked";
        case RejectReason::Stale: return "stale";
        case RejectReason::InvalidDomain: return "invalid_domain";
        case RejectReason::InsufficientPoints: return "insufficient_points";
        case RejectReason::DegenerateRadii: return "degenerate_radii";
        case RejectReason::IllConditioned: return "ill_conditioned";
        case RejectReason::CoeffOutOfRange: return "coeff_out_of_range";
        case RejectReason::NonMonotonic: return "non_monotonic";
        case RejectReason::HighResidual: return "high_residual";
        case RejectReason::InvalidTolerance: return "invalid_tolerance";
        case RejectReason::NonFinite: return "non_finite";
        case RejectReason::OutsideDomain: return "outside_domain";
        case RejectReason::InverseDidNotConverge: return "inverse_did_not_converge";
        case RejectReason::DoubleIpdShift: return "double_ipd_shift";
        case RejectReason::InvalidIpd: return "invalid_ipd";
    }
    return "unknown";
}

struct EyeDomain {
    double centerX = 0.0;
    double centerY = 0.0;
    double domainRadius = 540.0; // Declared positive normalization radius (e.g. half-eye px).
    double domainMaxR = 1.0;     // Normalized radial domain limit in (0, 2.0].
};

struct Correspondence {
    double undistortedR = 0.0; // In normalized eye units [0, domainMaxR].
    double distortedR = 0.0;   // In normalized eye units >= 0.
};

struct Scope {
    uint64_t expectedGeneration = 0;
    uint64_t sampleGeneration = 0;
    uint64_t expectedEpoch = 0;
    uint64_t sampleEpoch = 0;
    uint64_t expectedPhoneId = 0;
    uint64_t phoneId = 0;
    uint64_t expectedMountId = 0;
    uint64_t mountId = 0;
    uint64_t sequence = 0;
    // Caller-supplied receipt flags only; no live freshness measurement is performed.
    bool stale = false;
    bool revoked = false;
    Provenance provenance = Provenance::Unknown;
};

struct RadialCoeffs {
    double k1 = 0.0;
    double k2 = 0.0;
    double maxR = 1.0;
};

// Matches actual OpenVR driver_vrfusion.cpp:1509:
//   *pfLeft = -1.0f; *pfRight = 1.0f; *pfTop = -1.0f; *pfBottom = 1.0f;
struct ProjectionRaw {
    double left = -1.0;
    double right = 1.0;
    double top = -1.0;
    double bottom = 1.0;
};

struct Point2D {
    double x = 0.0;
    double y = 0.0;
};

struct FitResult {
    bool valid = false;
    bool nonIdentityPreview = false; // True only when fitted k1/k2 are non-zero (preview only).
    bool runtimeApplied = false;     // Always false in this offline preview candidate.
    RejectReason reason = RejectReason::Disabled;
    bool previewOnly = true;
    bool physicalLensClaim = false;
    bool provenanceVerified = false;
    Eye eye = Eye::Left;
    Channel channel = Channel::Green;
    RadialCoeffs coeffs{};
    double conditionNumber = 0.0;
    double maxResidual = 0.0;
    double rmsResidual = 0.0;
    double minDerivativeOnDomain = 1.0;
};

struct InverseResult {
    bool valid = false;
    RejectReason reason = RejectReason::NonFinite;
    double undistortedR = 0.0;
    double residual = 0.0;
    int iterations = 0;
};

struct IpdPreviewResult {
    bool valid = false;
    bool nonIdentityPreview = false; // True only when a non-zero preview shift is proposed.
    bool runtimeApplied = false;     // Always false in this offline preview candidate.
    RejectReason reason = RejectReason::Disabled;
    bool previewOnly = true;
    IpdMode mode = IpdMode::Off;
    ProjectionRaw projection{};
    int pixelIpdShift = 0;
};

inline bool IsValidEye(Eye e) { return e == Eye::Left || e == Eye::Right; }
inline bool IsValidChannel(Channel c) {
    return c == Channel::Red || c == Channel::Green || c == Channel::Blue;
}
inline bool IsValidProvenance(Provenance p) {
    return p == Provenance::Synthetic || p == Provenance::OperatorDeclared;
}
inline bool IsValidIpdMode(IpdMode m) {
    return m == IpdMode::Off || m == IpdMode::ProjectionTangent || m == IpdMode::PixelShift;
}

inline double ForwardRadius(const RadialCoeffs& c, double r) {
    const double r2 = r * r;
    return r * (1.0 + c.k1 * r2 + c.k2 * r2 * r2);
}

inline double ForwardDerivative(const RadialCoeffs& c, double r) {
    const double r2 = r * r;
    return 1.0 + 3.0 * c.k1 * r2 + 5.0 * c.k2 * r2 * r2;
}

// Exact analytic minimum of g(s) = 1 + 3*k1*s + 5*k2*s^2 over s in [0, maxR^2].
// Checks both endpoints AND the interior critical point when k2 > 0.
inline double MinDerivativeOnDomain(const RadialCoeffs& c) {
    const double sMax = c.maxR * c.maxR;
    auto g = [&](double s) { return 1.0 + 3.0 * c.k1 * s + 5.0 * c.k2 * s * s; };
    double minD = std::min(g(0.0), g(sMax));
    if (c.k2 > 0.0) {
        const double sStar = (-3.0 * c.k1) / (10.0 * c.k2);
        if (sStar > 0.0 && sStar < sMax) {
            minD = std::min(minD, g(sStar));
        }
    }
    return minD;
}

inline RejectReason ValidateScope(bool enabled, const Scope& s) {
    if (!enabled) return RejectReason::Disabled;
    if (!IsValidProvenance(s.provenance)) return RejectReason::UnknownProvenance;
    if (s.expectedGeneration == 0u || s.sampleGeneration != s.expectedGeneration ||
        s.expectedEpoch == 0u || s.sampleEpoch != s.expectedEpoch ||
        s.expectedPhoneId == 0u || s.phoneId != s.expectedPhoneId ||
        s.expectedMountId == 0u || s.mountId != s.expectedMountId) {
        return RejectReason::InvalidScope;
    }
    if (s.revoked) return RejectReason::Revoked;
    if (s.stale || s.sequence == 0u) return RejectReason::Stale;
    return RejectReason::None;
}

inline RejectReason ValidateDomain(const EyeDomain& d) {
    if (!std::isfinite(d.centerX) || !std::isfinite(d.centerY) ||
        !std::isfinite(d.domainRadius) || !std::isfinite(d.domainMaxR)) {
        return RejectReason::NonFinite;
    }
    if (std::fabs(d.centerX) > kMaxAbsCenterPx || std::fabs(d.centerY) > kMaxAbsCenterPx ||
        d.domainRadius < kMinDomainRadius || d.domainRadius > kMaxDomainRadius ||
        d.domainMaxR <= 0.0 || d.domainMaxR > kMaxDomainMaxR) {
        return RejectReason::InvalidDomain;
    }
    return RejectReason::None;
}

inline FitResult FitRadialChannel(bool enabled, Eye eye, Channel channel,
                                  const Scope& scope, const EyeDomain& domain,
                                  const std::vector<Correspondence>& points,
                                  double maxResidual = kDefaultMaxResidual) {
    FitResult out{};
    out.eye = eye;
    out.channel = channel;
    out.coeffs.maxR = domain.domainMaxR;

    if (!IsValidEye(eye) || !IsValidChannel(channel)) {
        out.reason = RejectReason::InvalidEnum;
        return out;
    }
    if (!enabled) {
        out.reason = RejectReason::Disabled;
        return out;
    }
    const RejectReason scErr = ValidateScope(true, scope);
    if (scErr != RejectReason::None) {
        out.reason = scErr;
        return out;
    }
    const RejectReason domErr = ValidateDomain(domain);
    if (domErr != RejectReason::None) {
        out.reason = domErr;
        return out;
    }
    if (!std::isfinite(maxResidual)) {
        out.reason = RejectReason::NonFinite;
        return out;
    }
    if (maxResidual <= 0.0 || maxResidual > kDefaultMaxResidual) {
        out.reason = RejectReason::InvalidTolerance;
        return out;
    }
    if (points.size() < kMinPoints || points.size() > kMaxPoints) {
        out.reason = RejectReason::InsufficientPoints;
        return out;
    }

    // Validate finite points, count distinct radii, and accumulate normal equations.
    std::vector<double> radii;
    radii.reserve(points.size());
    double s33 = 0.0, s35 = 0.0, s55 = 0.0, s3y = 0.0, s5y = 0.0;
    double rMin = domain.domainMaxR, rMaxSeen = 0.0;
    for (const auto& pt : points) {
        if (!std::isfinite(pt.undistortedR) || !std::isfinite(pt.distortedR)) {
            out.reason = RejectReason::NonFinite;
            return out;
        }
        if (pt.undistortedR <= 0.0 || pt.undistortedR > domain.domainMaxR ||
            pt.distortedR < 0.0) {
            out.reason = RejectReason::OutsideDomain;
            return out;
        }
        const double r = pt.undistortedR;
        const double r2 = r * r;
        const double a = r * r2;      // r^3
        const double b = a * r2;      // r^5
        const double y = pt.distortedR - r;
        s33 += a * a;
        s35 += a * b;
        s55 += b * b;
        s3y += a * y;
        s5y += b * y;
        rMin = std::min(rMin, r);
        rMaxSeen = std::max(rMaxSeen, r);
        bool distinct = true;
        for (double prev : radii) {
            if (std::fabs(prev - r) <= 1.0e-6) { distinct = false; break; }
        }
        if (distinct) radii.push_back(r);
    }
    if (radii.size() < kMinDistinctRadii || (rMaxSeen - rMin) < 0.25 * domain.domainMaxR) {
        out.reason = RejectReason::DegenerateRadii;
        return out;
    }

    // Exact 2x2 symmetric eigenvalue condition number.
    const double det = s33 * s55 - s35 * s35;
    const double trace = s33 + s55;
    const double diff = s33 - s55;
    const double disc = std::sqrt(std::max(0.0, diff * diff + 4.0 * s35 * s35));
    const double lamMin = 0.5 * (trace - disc);
    const double lamMax = 0.5 * (trace + disc);
    if (!std::isfinite(det) || det <= 0.0 || lamMin <= 1.0e-12 ||
        (lamMax / lamMin) > kMaxConditionNumber) {
        out.reason = RejectReason::IllConditioned;
        return out;
    }
    out.conditionNumber = lamMax / lamMin;

    const double k1 = (s55 * s3y - s35 * s5y) / det;
    const double k2 = (-s35 * s3y + s33 * s5y) / det;
    if (!std::isfinite(k1) || !std::isfinite(k2)) {
        out.reason = RejectReason::NonFinite;
        return out;
    }
    if (std::fabs(k1) > kMaxAbsK1 || std::fabs(k2) > kMaxAbsK2) {
        out.reason = RejectReason::CoeffOutOfRange;
        return out;
    }

    const RadialCoeffs fitted{k1, k2, domain.domainMaxR};
    const double minD = MinDerivativeOnDomain(fitted);
    out.minDerivativeOnDomain = minD;
    if (!std::isfinite(minD) || minD < kMinDerivative) {
        out.reason = RejectReason::NonMonotonic;
        return out;
    }

    double sumSq = 0.0, maxRes = 0.0;
    for (const auto& pt : points) {
        const double err = std::fabs(ForwardRadius(fitted, pt.undistortedR) - pt.distortedR);
        maxRes = std::max(maxRes, err);
        sumSq += err * err;
    }
    out.maxResidual = maxRes;
    out.rmsResidual = std::sqrt(sumSq / static_cast<double>(points.size()));
    if (!std::isfinite(maxRes) || maxRes > maxResidual) {
        out.reason = RejectReason::HighResidual;
        return out;
    }

    out.valid = true;
    out.nonIdentityPreview = (k1 != 0.0 || k2 != 0.0);
    out.reason = RejectReason::None;
    out.coeffs = fitted;
    return out;
}

// Safeguarded Newton-Raphson + bisection inverse with NO silent clamping.
inline InverseResult InvertRadius(const RadialCoeffs& c, double distortedR) {
    InverseResult out{};
    if (!std::isfinite(distortedR) || !std::isfinite(c.k1) || !std::isfinite(c.k2) ||
        !std::isfinite(c.maxR) || c.maxR <= 0.0 || c.maxR > kMaxDomainMaxR) {
        out.reason = RejectReason::NonFinite;
        return out;
    }
    if (std::fabs(c.k1) > kMaxAbsK1 || std::fabs(c.k2) > kMaxAbsK2) {
        out.reason = RejectReason::CoeffOutOfRange;
        return out;
    }
    if (MinDerivativeOnDomain(c) < kMinDerivative) {
        out.reason = RejectReason::NonMonotonic;
        return out;
    }
    const double rDMax = ForwardRadius(c, c.maxR);
    if (distortedR < 0.0 || distortedR > rDMax) {
        out.reason = RejectReason::OutsideDomain;
        return out;
    }
    if (distortedR == 0.0) {
        out.valid = true;
        out.reason = RejectReason::None;
        return out;
    }

    double lo = 0.0, hi = c.maxR;
    double r = (rDMax > 0.0) ? std::clamp(distortedR * (c.maxR / rDMax), lo, hi) : 0.0;
    for (int iter = 1; iter <= kMaxInverseIters; ++iter) {
        const double f = ForwardRadius(c, r) - distortedR;
        if (std::fabs(f) <= kInverseTol) {
            out.valid = true;
            out.reason = RejectReason::None;
            out.undistortedR = r;
            out.residual = std::fabs(f);
            out.iterations = iter;
            return out;
        }
        if (f < 0.0) lo = r;
        else hi = r;

        const double df = ForwardDerivative(c, r);
        double next = (df >= kMinDerivative) ? (r - f / df) : 0.5 * (lo + hi);
        if (!(next > lo && next < hi)) {
            next = 0.5 * (lo + hi);
        }
        r = next;
    }
    const double finalErr = std::fabs(ForwardRadius(c, r) - distortedR);
    if (finalErr <= kMaxInverseResidual) {
        out.valid = true;
        out.reason = RejectReason::None;
        out.undistortedR = r;
        out.residual = finalErr;
        out.iterations = kMaxInverseIters;
        return out;
    }
    out.reason = RejectReason::InverseDidNotConverge;
    out.residual = finalErr;
    out.iterations = kMaxInverseIters;
    return out;
}

// Bounded off-axis per-eye XY forward distortion using explicit centerX/centerY
// and domainRadius (does not imply measured physical calibration).
inline RejectReason ForwardXY(const EyeDomain& domain, const RadialCoeffs& c,
                              Point2D undistortedPx, Point2D& outDistortedPx) {
    const RejectReason domErr = ValidateDomain(domain);
    if (domErr != RejectReason::None) return domErr;
    if (!std::isfinite(undistortedPx.x) || !std::isfinite(undistortedPx.y) ||
        !std::isfinite(c.k1) || !std::isfinite(c.k2) || !std::isfinite(c.maxR) ||
        c.maxR <= 0.0 || c.maxR > kMaxDomainMaxR) {
        return RejectReason::NonFinite;
    }
    if (std::fabs(c.k1) > kMaxAbsK1 || std::fabs(c.k2) > kMaxAbsK2) {
        return RejectReason::CoeffOutOfRange;
    }
    if (MinDerivativeOnDomain(c) < kMinDerivative) {
        return RejectReason::NonMonotonic;
    }
    const double u = (undistortedPx.x - domain.centerX) / domain.domainRadius;
    const double v = (undistortedPx.y - domain.centerY) / domain.domainRadius;
    const double r = std::hypot(u, v);
    if (r > std::min(c.maxR, domain.domainMaxR)) {
        return RejectReason::OutsideDomain;
    }
    const double r2 = r * r;
    const double scale = 1.0 + c.k1 * r2 + c.k2 * r2 * r2;
    outDistortedPx = {domain.centerX + domain.domainRadius * u * scale,
                      domain.centerY + domain.domainRadius * v * scale};
    return RejectReason::None;
}

// Bounded off-axis per-eye XY inverse distortion with NO silent clamp.
inline RejectReason InvertXY(const EyeDomain& domain, const RadialCoeffs& c,
                             Point2D distortedPx, Point2D& outUndistortedPx) {
    const RejectReason domErr = ValidateDomain(domain);
    if (domErr != RejectReason::None) return domErr;
    if (!std::isfinite(distortedPx.x) || !std::isfinite(distortedPx.y)) {
        return RejectReason::NonFinite;
    }
    // Validate the full coefficient domain even at the center, where the XY
    // shortcut must not turn a rejected calibration into a successful point.
    const InverseResult fullDomain = InvertRadius(c, 0.0);
    if (!fullDomain.valid) return fullDomain.reason;
    const double ud = (distortedPx.x - domain.centerX) / domain.domainRadius;
    const double vd = (distortedPx.y - domain.centerY) / domain.domainRadius;
    const double rd = std::hypot(ud, vd);
    if (rd == 0.0) {
        outUndistortedPx = {domain.centerX, domain.centerY};
        return RejectReason::None;
    }
    RadialCoeffs eff = c;
    eff.maxR = std::min(c.maxR, domain.domainMaxR);
    const InverseResult inv = InvertRadius(eff, rd);
    if (!inv.valid) return inv.reason;
    const double scale = inv.undistortedR / rd;
    outUndistortedPx = {domain.centerX + domain.domainRadius * ud * scale,
                        domain.centerY + domain.domainRadius * vd * scale};
    return RejectReason::None;
}

// Mutually exclusive ProjectionRaw tangent shift vs existing pixel IPD shift.
// Never applies both shifts simultaneously (prevents double IPD correction).
// ProjectionRaw matches driver_vrfusion.cpp:1509 (left=-1, right=+1, top=-1, bottom=+1).
inline IpdPreviewResult EvaluateIpdPreview(bool enabled, IpdMode mode,
                                           double tangentOffset, int pixelIpdShift) {
    IpdPreviewResult out{};
    out.mode = mode;
    if (!IsValidIpdMode(mode)) {
        out.reason = RejectReason::InvalidEnum;
        return out;
    }
    if (!std::isfinite(tangentOffset)) {
        out.reason = RejectReason::NonFinite;
        return out;
    }
    if (!enabled) {
        out.valid = (mode == IpdMode::Off && tangentOffset == 0.0 && pixelIpdShift == 0);
        out.nonIdentityPreview = false;
        out.reason = RejectReason::Disabled;
        return out;
    }
    if (mode == IpdMode::Off) {
        if (tangentOffset != 0.0 || pixelIpdShift != 0) {
            out.reason = RejectReason::DoubleIpdShift;
            return out;
        }
        out.valid = true;
        out.nonIdentityPreview = false;
        out.reason = RejectReason::None;
        return out;
    }
    if (mode == IpdMode::ProjectionTangent) {
        if (pixelIpdShift != 0) {
            out.reason = RejectReason::DoubleIpdShift;
            return out;
        }
        if (std::fabs(tangentOffset) > kMaxTangentShift) {
            out.reason = RejectReason::InvalidIpd;
            return out;
        }
        out.projection = {-1.0 + tangentOffset, 1.0 + tangentOffset, -1.0, 1.0};
        out.valid = (out.projection.left < out.projection.right);
        out.nonIdentityPreview = (tangentOffset != 0.0);
        out.reason = out.valid ? RejectReason::None : RejectReason::InvalidIpd;
        return out;
    }
    // IpdMode::PixelShift (compare directly without std::abs(int) to avoid INT_MIN UB).
    if (tangentOffset != 0.0) {
        out.reason = RejectReason::DoubleIpdShift;
        return out;
    }
    if (pixelIpdShift < -kMaxPixelIpdShift || pixelIpdShift > kMaxPixelIpdShift) {
        out.reason = RejectReason::InvalidIpd;
        return out;
    }
    out.pixelIpdShift = pixelIpdShift;
    out.valid = true;
    out.nonIdentityPreview = (pixelIpdShift != 0);
    out.reason = RejectReason::None;
    return out;
}

} // namespace vrfusion::lens_preview
