#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion {

// L1: FBT limb flexion hinge-axis & twist calibration estimator.
//
// Standalone pure C++17 header: zero heap, zero OpenVR/Kinect SDK deps.
// Given pairs of upper/lower limb direction vectors across a bend sweep
// (e.g., knee or elbow), estimates the consistent unit hinge axis (in the
// proximal segment's frame) and checks:
//   - minimum flexion sweep angle (>= 30 deg)
//   - minimum sample count (>= 8)
//   - maximum angular residual / out-of-plane wobble (<= 12 deg RMS)
//   - sign consistency (aligned to the reference anatomical axis hint)
// Fails closed on ambiguity or insufficient sweep, leaving prior orientation intact.
// Thresholds are conservative engineering hypotheses.

struct LimbVec3 {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

enum class TwistAxisStatus : uint8_t {
    Idle = 0,
    Collecting,
    Ready,
    InsufficientSamples,
    InsufficientSweep,
    HighWobbleResidual,
    InvalidInput
};

struct TwistAxisReport {
    TwistAxisStatus status = TwistAxisStatus::Idle;
    LimbVec3 unitAxis{};
    double sweepDeg = 0.0;
    double rmsWobbleDeg = 0.0;
    bool committed = false;
};

inline bool LimbFinite(const LimbVec3& v) noexcept {
    return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
}

inline double LimbDot(const LimbVec3& a, const LimbVec3& b) noexcept {
    return a.x * b.x + a.y * b.y + a.z * b.z;
}

inline LimbVec3 LimbCross(const LimbVec3& a, const LimbVec3& b) noexcept {
    return {a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x};
}

inline bool LimbNormalize(const LimbVec3& v, double minLen, LimbVec3& unitOut) noexcept {
    if (!LimbFinite(v) || !std::isfinite(minLen) || minLen < 0.0) {
        return false;
    }
    const double maxAbs = std::max(std::fabs(v.x), std::max(std::fabs(v.y), std::fabs(v.z)));
    if (!(maxAbs > 0.0) || !std::isfinite(maxAbs)) {
        return false;
    }
    const double sx = v.x / maxAbs;
    const double sy = v.y / maxAbs;
    const double sz = v.z / maxAbs;
    const double uLen = std::sqrt(sx * sx + sy * sy + sz * sz);
    if (!std::isfinite(uLen) || !(uLen >= 1.0)) {
        return false;
    }
    // Preserve minLen without multiplying when maxAbs is large (avoids overflow for 1e308).
    if (maxAbs < minLen && maxAbs * uLen < minLen) {
        return false;
    }
    unitOut = {sx / uLen, sy / uLen, sz / uLen};
    return LimbFinite(unitOut);
}

inline double LimbAngleDeg(const LimbVec3& unitA, const LimbVec3& unitB) noexcept {
    constexpr double kRadToDeg = 57.2957795130823208768;
    const LimbVec3 c = LimbCross(unitA, unitB);
    const double cLen = std::sqrt(LimbDot(c, c));
    const double dot = LimbDot(unitA, unitB);
    return std::atan2(cLen, dot) * kRadToDeg;
}

class FbtTwistAxisCalibrator {
public:
    static constexpr unsigned kMinSamples = 8;
    static constexpr unsigned kMaxHistory = 128;
    static constexpr double kMinSweepDeg = 30.0;
    static constexpr double kMaxRmsWobbleDeg = 12.0;
    static constexpr double kMinBendSin = 0.25; // ~14.5 deg minimum bend for stable cross product.
    static constexpr double kRadToDeg = 57.2957795130823208768;

    void Reset() noexcept { *this = {}; }

    void Begin(const LimbVec3& axisSignHint) noexcept {
        Reset();
        LimbVec3 hint{};
        if (!LimbNormalize(axisSignHint, 1e-4, hint)) return;
        signHint_ = hint;
        active_ = true;
    }

    // Returns false without mutating any accumulator if the frame is invalid,
    // outside the observable bend range, or exceeds kMaxHistory so that
    // sweepDeg, meanUnit, and rmsWobbleDeg always use the exact same frames.
    bool Observe(const LimbVec3& upperDir, const LimbVec3& lowerDir) noexcept {
        if (!active_ || count_ >= kMaxHistory) return false;
        LimbVec3 u{};
        LimbVec3 l{};
        if (!LimbNormalize(upperDir, 0.05, u) || !LimbNormalize(lowerDir, 0.05, l)) {
            return false;
        }

        const LimbVec3 c = LimbCross(u, l);
        LimbVec3 n{};
        if (!LimbNormalize(c, kMinBendSin, n)) {
            return false; // Too straight or folded near 180 deg: axis unobservable.
        }
        const double bendDeg = LimbAngleDeg(u, l);
        if (!std::isfinite(bendDeg)) {
            return false;
        }
        if (LimbDot(n, signHint_) < 0.0) {
            n = {-n.x, -n.y, -n.z};
        }
        const LimbVec3 nextSum{axisSum_.x + n.x, axisSum_.y + n.y, axisSum_.z + n.z};
        if (!LimbFinite(nextSum)) {
            return false;
        }

        if (bendDeg < minBendDeg_) minBendDeg_ = bendDeg;
        if (bendDeg > maxBendDeg_) maxBendDeg_ = bendDeg;
        axisSum_ = nextSum;
        history_[count_] = n;
        ++count_;
        return true;
    }

    TwistAxisReport Finalize(LimbVec3& outAxis) const noexcept {
        TwistAxisReport rep{};
        if (!active_) {
            rep.status = TwistAxisStatus::InvalidInput;
            return rep;
        }
        if (count_ < kMinSamples) {
            rep.status = TwistAxisStatus::InsufficientSamples;
            return rep;
        }
        const double sweep = (maxBendDeg_ >= minBendDeg_) ? (maxBendDeg_ - minBendDeg_) : 0.0;
        rep.sweepDeg = sweep;
        if (!std::isfinite(sweep) || sweep < kMinSweepDeg) {
            rep.status = TwistAxisStatus::InsufficientSweep;
            return rep;
        }

        LimbVec3 meanUnit{};
        if (!LimbNormalize(axisSum_, 1e-4, meanUnit)) {
            rep.status = TwistAxisStatus::HighWobbleResidual;
            return rep;
        }

        double sqDegSum = 0.0;
        for (unsigned i = 0; i < count_; ++i) {
            const double angDeg = LimbAngleDeg(history_[i], meanUnit);
            if (!std::isfinite(angDeg)) {
                rep.status = TwistAxisStatus::InvalidInput;
                return rep;
            }
            sqDegSum += angDeg * angDeg;
        }
        rep.rmsWobbleDeg = std::sqrt(sqDegSum / static_cast<double>(count_));
        if (!std::isfinite(rep.rmsWobbleDeg) || rep.rmsWobbleDeg > kMaxRmsWobbleDeg) {
            rep.status = TwistAxisStatus::HighWobbleResidual;
            return rep;
        }

        rep.status = TwistAxisStatus::Ready;
        rep.unitAxis = meanUnit;
        rep.committed = true;
        outAxis = meanUnit;
        return rep;
    }

private:
    bool active_ = false;
    LimbVec3 signHint_{1.0, 0.0, 0.0};
    LimbVec3 axisSum_{};
    LimbVec3 history_[kMaxHistory]{};
    unsigned count_ = 0;
    double minBendDeg_ = 180.0;
    double maxBendDeg_ = 0.0;
};

} // namespace vrfusion
