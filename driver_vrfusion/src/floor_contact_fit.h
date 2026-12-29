#pragma once
#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <limits>

namespace vrfusion_fbt {

// R7 + T4: Walk-around floor plane fit & depth-dependent ankle-to-sole contact envelope.
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Not wired into driver_vrfusion.cpp; all thresholds (0.15 m minor spread,
// 2.5 cm RMS, 6 cm outlier, 15 deg tilt, ±4 cm sole offset, |d(dy)/dz| <= 0.03,
// 1.5..3.2 m depth span) are hypotheses from VRFUSION_IDEAS.md (R7 / T4).
//
// Safety contracts:
//   - Never modifies the previous floor plane or T-pose fallback offset on
//     insufficient points, collinear walk, high residual, excessive tilt, or NaN/Inf.
//   - Never extrapolates measured points into a safe-zone/chaperone boundary.
//   - SoleContactProfile clamps outside observed knot depths (never linearly extrapolates).

struct ContactVec3d {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

struct FloorContactSample {
    ContactVec3d pos{};
    bool confident = false;
    double weight = 1.0; // Finite in (0, 1].
};

// Plane equation in room metres: y = slopeX * x + slopeZ * z + offsetY.
struct FittedFloorPlane {
    double slopeX = 0.0;
    double slopeZ = 0.0;
    double offsetY = 0.0;

    double HeightAt(double x, double z) const noexcept {
        return slopeX * x + slopeZ * z + offsetY;
    }
    double TiltRadians() const noexcept {
        return std::atan(std::hypot(slopeX, slopeZ));
    }
};

struct FloorFitConfig {
    size_t minSamples = 3;
    double minMinorSpreadMeters = 0.15; // Std-dev along smallest XZ principal axis.
    double maxRmsMeters = 0.025;
    double maxOutlierMeters = 0.060;
    double maxTiltRadians = 15.0 * 3.14159265358979323846 / 180.0;
};

struct FloorFitResult {
    FittedFloorPlane plane{};
    bool accepted = false;
    size_t usedSamples = 0;
    double rmsMeters = 0.0;
    double maxAbsResidualMeters = 0.0;
    double minorSpreadMeters = 0.0;
    double tiltDegrees = 0.0;
};

namespace floor_fit_detail {
inline bool IsFinite(double v) noexcept { return std::isfinite(v); }
inline bool IsFinite(ContactVec3d v) noexcept {
    return IsFinite(v.x) && IsFinite(v.y) && IsFinite(v.z);
}
// Solve 3x3 linear system A*x = b via Gaussian elimination with partial pivoting.
inline bool Solve3x3(double a[3][3], double b[3], double out[3]) noexcept {
    for (int col = 0; col < 3; ++col) {
        int pivot = col;
        double best = std::fabs(a[col][col]);
        for (int r = col + 1; r < 3; ++r) {
            const double val = std::fabs(a[r][col]);
            if (val > best) {
                best = val;
                pivot = r;
            }
        }
        if (!IsFinite(best) || best < 1e-12) return false;
        if (pivot != col) {
            for (int k = col; k < 3; ++k) std::swap(a[col][k], a[pivot][k]);
            std::swap(b[col], b[pivot]);
        }
        const double diag = a[col][col];
        for (int r = col + 1; r < 3; ++r) {
            const double f = a[r][col] / diag;
            a[r][col] = 0.0;
            for (int k = col + 1; k < 3; ++k) a[r][k] -= f * a[col][k];
            b[r] -= f * b[col];
        }
    }
    for (int r = 2; r >= 0; --r) {
        double sum = b[r];
        for (int k = r + 1; k < 3; ++k) sum -= a[r][k] * out[k];
        if (!IsFinite(a[r][r]) || std::fabs(a[r][r]) < 1e-12) return false;
        out[r] = sum / a[r][r];
        if (!IsFinite(out[r])) return false;
    }
    return true;
}
} // namespace floor_fit_detail

inline bool IsValidFloorFitConfig(const FloorFitConfig& cfg) noexcept {
    constexpr double kHalfPi = 1.57079632679489661923;
    return cfg.minSamples >= 3 &&
           floor_fit_detail::IsFinite(cfg.minMinorSpreadMeters) &&
           cfg.minMinorSpreadMeters > 0.0 &&
           floor_fit_detail::IsFinite(cfg.maxRmsMeters) &&
           cfg.maxRmsMeters >= 0.0 &&
           floor_fit_detail::IsFinite(cfg.maxOutlierMeters) &&
           cfg.maxOutlierMeters >= 0.0 &&
           floor_fit_detail::IsFinite(cfg.maxTiltRadians) &&
           cfg.maxTiltRadians >= 0.0 &&
           cfg.maxTiltRadians < kHalfPi;
}

inline FloorFitResult FitWalkAroundFloorPlane(const FloorContactSample* samples,
                                              size_t count,
                                              const FittedFloorPlane& previous,
                                              const FloorFitConfig& cfg = {}) noexcept {
    constexpr double kRadToDeg = 180.0 / 3.14159265358979323846;
    FloorFitResult res{};
    res.plane = previous;
    if (!samples || count == 0 || !IsValidFloorFitConfig(cfg)) return res;

    // Pass 1: accumulate weighted means and count usable samples.
    size_t used = 0;
    double wSum = 0.0, meanX = 0.0, meanY = 0.0, meanZ = 0.0;
    for (size_t i = 0; i < count; ++i) {
        const auto& s = samples[i];
        if (!s.confident || !floor_fit_detail::IsFinite(s.pos) ||
            !floor_fit_detail::IsFinite(s.weight) || s.weight <= 0.0 || s.weight > 1.0) {
            continue;
        }
        ++used;
        wSum += s.weight;
        meanX += s.weight * s.pos.x;
        meanY += s.weight * s.pos.y;
        meanZ += s.weight * s.pos.z;
    }
    res.usedSamples = used;
    if (used < (std::max)(size_t{3}, cfg.minSamples) || !floor_fit_detail::IsFinite(wSum) || wSum <= 0.0) {
        return res;
    }
    meanX /= wSum;
    meanY /= wSum;
    meanZ /= wSum;

    // Pass 2: centered weighted normal equations (prevents catastrophic cancellation).
    double cxx = 0.0, cxz = 0.0, czz = 0.0;
    double sxx = 0.0, sxz = 0.0, szz = 0.0, sxy = 0.0, szy = 0.0;
    for (size_t i = 0; i < count; ++i) {
        const auto& s = samples[i];
        if (!s.confident || !floor_fit_detail::IsFinite(s.pos) ||
            !floor_fit_detail::IsFinite(s.weight) || s.weight <= 0.0 || s.weight > 1.0) {
            continue;
        }
        const double dx = s.pos.x - meanX;
        const double dy = s.pos.y - meanY;
        const double dz = s.pos.z - meanZ;
        const double w = s.weight;
        cxx += w * dx * dx;
        cxz += w * dx * dz;
        czz += w * dz * dz;
        sxx += w * dx * dx;
        sxz += w * dx * dz;
        szz += w * dz * dz;
        sxy += w * dx * dy;
        szy += w * dz * dy;
    }
    // Check 2D XZ principal spread (reject collinear walks).
    const double vx = cxx / wSum;
    const double vz = czz / wSum;
    const double vxz = cxz / wSum;
    const double tr = vx + vz;
    const double disc = std::hypot(vx - vz, 2.0 * vxz);
    const double lambdaMin = (std::max)(0.0, 0.5 * (tr - disc));
    const double minorSpread = std::sqrt(lambdaMin);
    res.minorSpreadMeters = minorSpread;
    if (!floor_fit_detail::IsFinite(minorSpread) || minorSpread < cfg.minMinorSpreadMeters) {
        return res;
    }

    double a[3][3] = {
        {sxx, sxz, 0.0},
        {sxz, szz, 0.0},
        {0.0, 0.0, wSum},
    };
    double b[3] = {sxy, szy, 0.0};
    double sol[3]{};
    if (!floor_fit_detail::Solve3x3(a, b, sol)) return res;

    FittedFloorPlane cand{};
    cand.slopeX = sol[0];
    cand.slopeZ = sol[1];
    cand.offsetY = meanY - cand.slopeX * meanX - cand.slopeZ * meanZ;
    if (!floor_fit_detail::IsFinite(cand.slopeX) || !floor_fit_detail::IsFinite(cand.slopeZ) ||
        !floor_fit_detail::IsFinite(cand.offsetY)) {
        return res;
    }

    const double tiltRad = cand.TiltRadians();
    res.tiltDegrees = tiltRad * kRadToDeg;
    if (!floor_fit_detail::IsFinite(tiltRad) || tiltRad > cfg.maxTiltRadians) {
        return res;
    }

    // Pass 3: residual check against weighted RMS and single-point max outlier.
    double sqSum = 0.0;
    double maxAbs = 0.0;
    for (size_t i = 0; i < count; ++i) {
        const auto& s = samples[i];
        if (!s.confident || !floor_fit_detail::IsFinite(s.pos) ||
            !floor_fit_detail::IsFinite(s.weight) || s.weight <= 0.0 || s.weight > 1.0) {
            continue;
        }
        const double err = std::fabs(s.pos.y - cand.HeightAt(s.pos.x, s.pos.z));
        sqSum += s.weight * err * err;
        if (err > maxAbs) maxAbs = err;
    }
    const double rms = std::sqrt(sqSum / wSum);
    res.rmsMeters = rms;
    res.maxAbsResidualMeters = maxAbs;
    if (!floor_fit_detail::IsFinite(rms) || !floor_fit_detail::IsFinite(maxAbs) ||
        rms > cfg.maxRmsMeters || maxAbs > cfg.maxOutlierMeters) {
        return res;
    }

    res.plane = cand;
    res.accepted = true;
    return res;
}

struct SoleDepthSample {
    double depthMeters = 0.0;
    double soleOffsetMeters = 0.0; // Observed footY - physicalFloorY.
    bool confident = false;
};

// Piecewise-linear ankle-to-sole contact envelope over room depth [1.5, 3.2] m (T4).
class SoleContactProfile {
public:
    static constexpr double kMinDepthM = 1.5;
    static constexpr double kMaxDepthM = 3.2;
    static constexpr double kMaxOffsetM = 0.04;     // ±4 cm envelope.
    static constexpr double kMaxSlope = 0.03;       // |d(offset)/dz| <= 0.03.
    static constexpr double kMinSpanM = 0.20;       // Distinct knot depth separation.
    static constexpr size_t kNumBins = 4;

    void Reset(double fallbackOffsetM = 0.0) noexcept {
        fallback_ = floor_fit_detail::IsFinite(fallbackOffsetM)
            ? std::clamp(fallbackOffsetM, -0.08, 0.08)
            : 0.0;
        knotCount_ = 0;
        usingFallback_ = true;
    }

    // Returns true if a bounded, low-residual piecewise-linear curve was accepted;
    // otherwise falls back cleanly to fallbackOffsetM.
    bool Fit(const SoleDepthSample* samples,
             size_t count,
             double fallbackOffsetM,
             double maxRmsMeters = 0.025) noexcept {
        Reset(fallbackOffsetM);
        if (!samples || count < 2 || !floor_fit_detail::IsFinite(maxRmsMeters) || maxRmsMeters <= 0.0) {
            return false;
        }

        std::array<double, kNumBins> sumZ{};
        std::array<double, kNumBins> sumY{};
        std::array<size_t, kNumBins> binCount{};
        const double width = (kMaxDepthM - kMinDepthM) / static_cast<double>(kNumBins);

        for (size_t i = 0; i < count; ++i) {
            const auto& s = samples[i];
            if (!s.confident || !floor_fit_detail::IsFinite(s.depthMeters) ||
                !floor_fit_detail::IsFinite(s.soleOffsetMeters)) {
                continue;
            }
            if (s.depthMeters < kMinDepthM || s.depthMeters > kMaxDepthM) continue;
            size_t bin = static_cast<size_t>((s.depthMeters - kMinDepthM) / width);
            if (bin >= kNumBins) bin = kNumBins - 1;
            sumZ[bin] += s.depthMeters;
            sumY[bin] += s.soleOffsetMeters;
            ++binCount[bin];
        }

        std::array<double, kNumBins> kz{};
        std::array<double, kNumBins> ky{};
        size_t n = 0;
        for (size_t b = 0; b < kNumBins; ++b) {
            if (binCount[b] == 0) continue;
            const double z = sumZ[b] / static_cast<double>(binCount[b]);
            const double y = std::clamp(sumY[b] / static_cast<double>(binCount[b]), -kMaxOffsetM, kMaxOffsetM);
            if (n > 0 && (z - kz[n - 1]) < 1e-4) continue;
            kz[n] = z;
            ky[n] = y;
            ++n;
        }
        if (n < 2 || (kz[n - 1] - kz[0]) < kMinSpanM) return false;

        // Symmetric zero-bias forward-backward Lipschitz envelope:
        // average of lower and upper kMaxSlope envelopes stays in [-kMaxOffsetM, +kMaxOffsetM],
        // leaves already-valid curves unchanged, and guarantees |dy/dz| <= kMaxSlope everywhere.
        std::array<double, kNumBins> hi = ky;
        std::array<double, kNumBins> lo = ky;
        for (size_t i = 1; i < n; ++i) {
            const double maxD = kMaxSlope * (kz[i] - kz[i - 1]);
            hi[i] = (std::min)(hi[i], hi[i - 1] + maxD);
            lo[i] = (std::max)(lo[i], lo[i - 1] - maxD);
        }
        for (size_t i = n - 1; i > 0; --i) {
            const double maxD = kMaxSlope * (kz[i] - kz[i - 1]);
            hi[i - 1] = (std::min)(hi[i - 1], hi[i] + maxD);
            lo[i - 1] = (std::max)(lo[i - 1], lo[i] - maxD);
        }
        for (size_t i = 0; i < n; ++i) {
            ky[i] = std::clamp(0.5 * (lo[i] + hi[i]), -kMaxOffsetM, kMaxOffsetM);
        }

        // Validate residual against all confident in-range samples.
        double sqSum = 0.0;
        size_t used = 0;
        for (size_t i = 0; i < count; ++i) {
            const auto& s = samples[i];
            if (!s.confident || !floor_fit_detail::IsFinite(s.depthMeters) ||
                !floor_fit_detail::IsFinite(s.soleOffsetMeters)) {
                continue;
            }
            if (s.depthMeters < kMinDepthM || s.depthMeters > kMaxDepthM) continue;
            const double pred = EvalKnots(kz.data(), ky.data(), n, s.depthMeters);
            const double err = s.soleOffsetMeters - pred;
            sqSum += err * err;
            ++used;
        }
        if (used < 2) return false;
        const double rms = std::sqrt(sqSum / static_cast<double>(used));
        if (!floor_fit_detail::IsFinite(rms) || rms > maxRmsMeters) {
            return false;
        }

        knotZ_ = kz;
        knotY_ = ky;
        knotCount_ = n;
        usingFallback_ = false;
        return true;
    }

    double OffsetAt(double depthMeters) const noexcept {
        if (usingFallback_ || knotCount_ < 2 || !floor_fit_detail::IsFinite(depthMeters)) {
            return fallback_;
        }
        return EvalKnots(knotZ_.data(), knotY_.data(), knotCount_, depthMeters);
    }

    double ClearanceMeters(double footY, double depthMeters) const noexcept {
        if (!floor_fit_detail::IsFinite(footY)) {
            return std::numeric_limits<double>::quiet_NaN();
        }
        return footY - OffsetAt(depthMeters);
    }

    bool UsingFallback() const noexcept { return usingFallback_; }
    size_t KnotCount() const noexcept { return knotCount_; }
    double KnotDepth(size_t i) const noexcept { return i < knotCount_ ? knotZ_[i] : 0.0; }
    double KnotOffset(size_t i) const noexcept { return i < knotCount_ ? knotY_[i] : 0.0; }

private:
    static double EvalKnots(const double* kz, const double* ky, size_t n, double z) noexcept {
        if (z <= kz[0]) return ky[0];
        if (z >= kz[n - 1]) return ky[n - 1];
        for (size_t i = 1; i < n; ++i) {
            if (z <= kz[i]) {
                const double span = kz[i] - kz[i - 1];
                if (span <= 0.0) return ky[i];
                const double t = (z - kz[i - 1]) / span;
                return ky[i - 1] + t * (ky[i] - ky[i - 1]);
            }
        }
        return ky[n - 1];
    }

    std::array<double, kNumBins> knotZ_{};
    std::array<double, kNumBins> knotY_{};
    size_t knotCount_ = 0;
    double fallback_ = 0.0;
    bool usingFallback_ = true;
};

} // namespace vrfusion_fbt
