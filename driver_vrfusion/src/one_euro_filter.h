#pragma once
#include <cmath>
#include <cstdint>

namespace vrfusion_fbt {

// A4: One Euro Filter (Casiez et al., CHI 2012) for 1D scalars and 3D positions.
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Not wired into driver_vrfusion.cpp; tuning coefficients for real Kinect 360
// jitter vs swing latency requires hardware measurement. No physical quality or
// end-to-end latency claim is made.
// NOTE: Per-axis adaptive filtering is NOT rotation-invariant (diagonal motion may
// exhibit slightly different cutoff per axis).
//
// Time contract:
//   - Accepts any finite monotonic timestamp origin (timeSec).
//   - Duplicate timestamps return false without mutating state or out.
//   - Backward jumps (dt < 0) or stalls (dt > maxGapSec) reset cleanly to the new finite sample.

class OneEuroFilter1D {
public:
    static constexpr double kTwoPi = 6.28318530717958647692;
    static constexpr double kDefaultMinCutoff = 1.0;   // Hz (stationary smoothing)
    static constexpr double kDefaultBeta = 0.05;       // speed-adaptive responsiveness
    static constexpr double kDefaultDCutoff = 1.0;     // Hz (derivative smoothing)
    static constexpr double kDefaultMaxGapSec = 0.50;  // reset filter across stalls/gaps

    explicit OneEuroFilter1D(double minCutoff = kDefaultMinCutoff,
                             double beta = kDefaultBeta,
                             double dCutoff = kDefaultDCutoff,
                             double maxGapSec = kDefaultMaxGapSec) noexcept
        : minCutoff_(ValidPositive(minCutoff, 1e-6) ? minCutoff : kDefaultMinCutoff),
          beta_(ValidNonNegative(beta) ? beta : kDefaultBeta),
          dCutoff_(ValidPositive(dCutoff, 1e-6) ? dCutoff : kDefaultDCutoff),
          maxGapSec_(ValidPositive(maxGapSec, 1e-3) ? maxGapSec : kDefaultMaxGapSec) {}

    void Reset() noexcept {
        initialized_ = false;
        lastTimeSec_ = 0.0;
        lastX_ = 0.0;
        lastDX_ = 0.0;
    }

    // Filters a sample at monotonic timeSec.
    // Returns false and leaves internal state (and outFiltered) unchanged on
    // non-finite input, arithmetic overflow, or duplicate timestamp.
    bool Filter(double x, double timeSec, double& outFiltered) noexcept {
        if (!std::isfinite(x) || !std::isfinite(timeSec)) {
            return false;
        }
        if (!initialized_) {
            initialized_ = true;
            lastTimeSec_ = timeSec;
            lastX_ = x;
            lastDX_ = 0.0;
            outFiltered = x;
            return true;
        }
        const double dt = timeSec - lastTimeSec_;
        if (!std::isfinite(dt)) {
            return false;
        }
        if (dt == 0.0) {
            return false;
        }
        if (dt < 0.0 || dt > maxGapSec_) {
            lastTimeSec_ = timeSec;
            lastX_ = x;
            lastDX_ = 0.0;
            outFiltered = x;
            return true;
        }

        double aD = 0.0;
        if (!Alpha(dCutoff_, dt, aD)) {
            return false;
        }
        const double diff = x - lastX_;
        if (!std::isfinite(diff)) {
            return false;
        }
        const double dX = diff / dt;
        if (!std::isfinite(dX)) {
            return false;
        }
        const double smoothedDX = aD * dX + (1.0 - aD) * lastDX_;
        const double speedTerm = beta_ * std::fabs(smoothedDX);
        const double cutoff = minCutoff_ + speedTerm;
        double a = 0.0;
        if (!std::isfinite(smoothedDX) || !std::isfinite(speedTerm) || !std::isfinite(cutoff)
            || !Alpha(cutoff, dt, a)) {
            return false;
        }
        const double filtered = a * x + (1.0 - a) * lastX_;
        if (!std::isfinite(filtered)) {
            return false;
        }

        lastTimeSec_ = timeSec;
        lastX_ = filtered;
        lastDX_ = smoothedDX;
        outFiltered = filtered;
        return true;
    }

    bool Initialized() const noexcept { return initialized_; }
    double LastValue() const noexcept { return lastX_; }
    double MinCutoff() const noexcept { return minCutoff_; }
    double Beta() const noexcept { return beta_; }
    double DCutoff() const noexcept { return dCutoff_; }
    double MaxGapSec() const noexcept { return maxGapSec_; }

private:
    static bool ValidPositive(double v, double minVal) noexcept {
        return std::isfinite(v) && v >= minVal;
    }
    static bool ValidNonNegative(double v) noexcept {
        return std::isfinite(v) && v >= 0.0;
    }
    static bool Alpha(double cutoffHz, double dt, double& outAlpha) noexcept {
        if (!std::isfinite(cutoffHz) || cutoffHz <= 0.0 || !std::isfinite(dt) || dt <= 0.0) {
            return false;
        }
        const double denom = kTwoPi * cutoffHz;
        if (!std::isfinite(denom) || denom <= 0.0) {
            return false;
        }
        const double tau = 1.0 / denom;
        const double ratio = tau / dt;
        const double a = 1.0 / (1.0 + ratio);
        if (!std::isfinite(tau) || !std::isfinite(ratio) || !std::isfinite(a)) {
            return false;
        }
        outAlpha = a;
        return true;
    }

    double minCutoff_;
    double beta_;
    double dCutoff_;
    double maxGapSec_;
    bool initialized_ = false;
    double lastTimeSec_ = 0.0;
    double lastX_ = 0.0;
    double lastDX_ = 0.0;
};

struct Vec3d {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

class OneEuroFilter3D {
public:
    explicit OneEuroFilter3D(double minCutoff = OneEuroFilter1D::kDefaultMinCutoff,
                             double beta = OneEuroFilter1D::kDefaultBeta,
                             double dCutoff = OneEuroFilter1D::kDefaultDCutoff,
                             double maxGapSec = OneEuroFilter1D::kDefaultMaxGapSec) noexcept
        : fx_(minCutoff, beta, dCutoff, maxGapSec),
          fy_(minCutoff, beta, dCutoff, maxGapSec),
          fz_(minCutoff, beta, dCutoff, maxGapSec) {}

    void Reset() noexcept {
        fx_.Reset();
        fy_.Reset();
        fz_.Reset();
    }

    // Transactional 3D update: evaluates on temporary axis copies and commits
    // all three axes ONLY if every axis succeeds (leaves state and out untouched otherwise).
    bool Filter(const Vec3d& p, double timeSec, Vec3d& out) noexcept {
        if (!std::isfinite(p.x) || !std::isfinite(p.y) || !std::isfinite(p.z) || !std::isfinite(timeSec)) {
            return false;
        }
        OneEuroFilter1D tx = fx_;
        OneEuroFilter1D ty = fy_;
        OneEuroFilter1D tz = fz_;
        double ox = 0.0, oy = 0.0, oz = 0.0;
        if (!tx.Filter(p.x, timeSec, ox) || !ty.Filter(p.y, timeSec, oy) || !tz.Filter(p.z, timeSec, oz)) {
            return false;
        }
        fx_ = tx;
        fy_ = ty;
        fz_ = tz;
        out = {ox, oy, oz};
        return true;
    }

private:
    OneEuroFilter1D fx_;
    OneEuroFilter1D fy_;
    OneEuroFilter1D fz_;
};

} // namespace vrfusion_fbt
