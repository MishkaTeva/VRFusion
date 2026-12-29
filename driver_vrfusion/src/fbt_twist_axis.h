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

class FbtTwistAxisCalibrator {
public:
    static constexpr unsigned kMinSamples = 8;
    static constexpr double kMinSweepDeg = 30.0;
    static constexpr double kMaxRmsWobbleDeg = 12.0;
    static constexpr double kMinBendSin = 0.25; // ~14.5 deg minimum bend for stable cross product.
    static constexpr double kRadToDeg = 57.2957795130823208768;

    void Reset() noexcept { *this = {}; }

    void Begin(const LimbVec3& axisSignHint) noexcept {
        Reset();
        if (!LimbFinite(axisSignHint)) return;
        const double len = std::sqrt(LimbDot(axisSignHint, axisSignHint));
        if (!std::isfinite(len) || len < 1e-4) return;
        signHint_ = {axisSignHint.x / len, axisSignHint.y / len, axisSignHint.z / len};
        active_ = true;
    }

    bool Observe(const LimbVec3& upperDir, const LimbVec3& lowerDir) noexcept {
        if (!active_) return false;
        if (!LimbFinite(upperDir) || !LimbFinite(lowerDir)) return false;
        const double uLen = std::sqrt(LimbDot(upperDir, upperDir));
        const double lLen = std::sqrt(LimbDot(lowerDir, lowerDir));
        if (!std::isfinite(uLen) || !std::isfinite(lLen) || uLen < 0.05 || lLen < 0.05) {
            return false;
        }
        const LimbVec3 u{upperDir.x / uLen, upperDir.y / uLen, upperDir.z / uLen};
        const LimbVec3 l{lowerDir.x / lLen, lowerDir.y / lLen, lowerDir.z / lLen};

        const double cosBend = std::clamp(LimbDot(u, l), -1.0, 1.0);
        const double bendDeg = std::acos(cosBend) * kRadToDeg;
        if (bendDeg < minBendDeg_) minBendDeg_ = bendDeg;
        if (bendDeg > maxBendDeg_) maxBendDeg_ = bendDeg;

        const LimbVec3 c = LimbCross(u, l);
        const double cLen = std::sqrt(LimbDot(c, c));
        if (!std::isfinite(cLen) || cLen < kMinBendSin) {
            return false; // Too straight or folded near 180 deg: axis unobservable.
        }
        LimbVec3 n{c.x / cLen, c.y / cLen, c.z / cLen};
        if (LimbDot(n, signHint_) < 0.0) {
            n = {-n.x, -n.y, -n.z};
        }
        axisSum_.x += n.x;
        axisSum_.y += n.y;
        axisSum_.z += n.z;
        if (count_ < kMaxHistory) {
            history_[count_] = n;
        }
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

        const double sumLen = std::sqrt(LimbDot(axisSum_, axisSum_));
        if (!std::isfinite(sumLen) || sumLen < 1e-4) {
            rep.status = TwistAxisStatus::HighWobbleResidual;
            return rep;
        }
        const LimbVec3 meanUnit{axisSum_.x / sumLen, axisSum_.y / sumLen, axisSum_.z / sumLen};

        const unsigned used = (std::min)(count_, kMaxHistory);
        double sqDegSum = 0.0;
        for (unsigned i = 0; i < used; ++i) {
            const double d = std::clamp(LimbDot(history_[i], meanUnit), -1.0, 1.0);
            const double angDeg = std::acos(d) * kRadToDeg;
            sqDegSum += angDeg * angDeg;
        }
        rep.rmsWobbleDeg = std::sqrt(sqDegSum / static_cast<double>(used));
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
    static constexpr unsigned kMaxHistory = 128;
    bool active_ = false;
    LimbVec3 signHint_{1.0, 0.0, 0.0};
    LimbVec3 axisSum_{};
    LimbVec3 history_[kMaxHistory]{};
    unsigned count_ = 0;
    double minBendDeg_ = 180.0;
    double maxBendDeg_ = 0.0;
};

} // namespace vrfusion
