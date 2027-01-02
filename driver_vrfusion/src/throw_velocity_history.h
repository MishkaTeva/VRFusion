#pragma once
#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>

namespace vrfusion_fbt {

// R2: Opt-in temporally aligned release velocity history (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// Wired into the optional controller release hold; default is disabled.
// Window (200 ms, bounded 150..250 ms) and max fresh age (100 ms) are
// hypotheses pending synthetic trajectory tests and real VR app checks.
//
// Safety contracts:
//   - Stores ONLY measured (non-INFERRED), finite velocities inside plausible
//     speed bounds; never fabricates release events or boosts speed above the
//     maximum observed sample in the active window.
//   - Invalid/inferred samples clear history; backward time within the same epoch
//     retires it until a new epoch or explicit Reset. No stale velocity revival.
//   - Never reads future samples. Only the terminal coherent motion segment
//     contributes; a measured stop is zero, not the preceding swing.

struct VelVec3d {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

struct VelocityEstimate {
    VelVec3d velocity{};
    size_t usedSamples = 0;
    bool valid = false;
};

class ThrowVelocityHistory {
public:
    static constexpr size_t kCapacity = 16;
    static constexpr uint64_t kDefaultWindowMs = 200;
    static constexpr uint64_t kMinWindowMs = 150;
    static constexpr uint64_t kMaxWindowMs = 250;
    static constexpr uint64_t kMaxFreshAgeMs = 100;
    static constexpr double kMaxPlausibleSpeedMs = 12.0;
    // Small dead zone and gap boundary are engineering hypotheses, not a
    // calibrated promise for a particular Kinect/controller combination.
    static constexpr double kStopSpeedMs = 0.08;
    static constexpr uint64_t kMaxSegmentGapMs = 100;

    explicit ThrowVelocityHistory(uint64_t windowMs = kDefaultWindowMs) noexcept
        : windowMs_(std::clamp(windowMs, kMinWindowMs, kMaxWindowMs)) {}

    void Reset() noexcept {
        faulted_ = false;
        hasEpoch_ = false;
        epoch_ = 0;
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        count_ = 0;
        write_ = 0;
        samples_ = {};
    }

    // Records one velocity sample. Returns true only if accepted into the buffer.
    bool Observe(bool enabled,
                 uint64_t epoch,
                 uint64_t timestampMs,
                 VelVec3d velocity,
                 bool measured) noexcept {
        if (!enabled || epoch == 0) {
            Reset();
            return false;
        }
        if (hasEpoch_ && epoch != epoch_) Reset();
        hasEpoch_ = true;
        epoch_ = epoch;
        if (faulted_) return false;
        if (hasTimestamp_ && timestampMs < lastTimestampMs_) {
            ClearSamples();
            faulted_ = true;
            return false;
        }
        const double speed = IsFinite(velocity) ? Norm(velocity) : -1.0;
        if (!measured || !std::isfinite(speed) || speed < 0.0 || speed > kMaxPlausibleSpeedMs) {
            // Do not release from the last known good hand after a loss or an
            // inferred frame. Keep the time high-water mark to reject replay.
            ClearSamples();
            hasTimestamp_ = true;
            lastTimestampMs_ = timestampMs;
            return false;
        }
        if (hasTimestamp_ && timestampMs == lastTimestampMs_) return false;

        hasTimestamp_ = true;
        lastTimestampMs_ = timestampMs;

        samples_[write_] = Sample{timestampMs, velocity};
        write_ = (write_ + 1) % kCapacity;
        if (count_ < kCapacity) ++count_;
        return true;
    }

    // Estimates recency-weighted release velocity at exact owner release timestamp.
    VelocityEstimate EstimateRelease(bool enabled,
                                     uint64_t epoch,
                                     uint64_t releaseTimestampMs) const noexcept {
        VelocityEstimate out{};
        if (!enabled || faulted_ || !hasEpoch_ || epoch != epoch_ || count_ == 0) {
            return out;
        }

        double wSum = 0.0;
        VelVec3d vSum{};
        uint64_t newerMs = 0;
        VelVec3d newestVelocity{}, newerVelocity{};
        size_t used = 0;

        // Walk newest to oldest in ring order. A historical release can
        // still use its own samples even after the ring receives a later
        // stop or reversal. Do not truncate at a future sample.
        for (size_t offset = 0; offset < count_; ++offset) {
            const size_t index = (write_ + kCapacity - 1 - offset) % kCapacity;
            const Sample& s = samples_[index];
            if (s.timestampMs > releaseTimestampMs) continue;
            const uint64_t ageMs = releaseTimestampMs - s.timestampMs;
            if (ageMs > windowMs_) break;
            const double speed = Norm(s.velocity);
            if (!used) {
                if (ageMs > kMaxFreshAgeMs) return out;
                // A fresh measured stop explicitly overrides interpolation's
                // residual velocity; returning invalid would leave it active.
                if (speed <= kStopSpeedMs) return {{}, 1, true};
                newestVelocity = s.velocity;
            } else if (newerMs - s.timestampMs > kMaxSegmentGapMs ||
                       speed <= kStopSpeedMs ||
                       Dot(s.velocity, newerVelocity) < 0.0 ||
                       Dot(s.velocity, newestVelocity) < 0.0) {
                // Older motion across a stop, missing interval or opposed
                // direction must not launch an object after the hand stops
                // or reverses. Ordinary curved swings remain weighted.
                break;
            }

            // Linear recency decay strictly in (0, 1].
            const double w = 1.0 - (static_cast<double>(ageMs) / static_cast<double>(windowMs_ + 1));
            if (w <= 0.0 || !std::isfinite(w)) break;

            vSum.x += s.velocity.x * w;
            vSum.y += s.velocity.y * w;
            vSum.z += s.velocity.z * w;
            wSum += w;
            ++used;
            newerMs = s.timestampMs;
            newerVelocity = s.velocity;
        }

        if (!used || !std::isfinite(wSum) || wSum <= 0.0) {
            return out;
        }

        const VelVec3d est{vSum.x / wSum, vSum.y / wSum, vSum.z / wSum};
        if (!IsFinite(est)) return out;

        out.velocity = est;
        out.usedSamples = used;
        out.valid = true;
        return out;
    }

    size_t Size() const noexcept { return count_; }
    uint64_t WindowMs() const noexcept { return windowMs_; }

private:
    struct Sample {
        uint64_t timestampMs = 0;
        VelVec3d velocity{};
    };

    static bool IsFinite(VelVec3d v) noexcept {
        return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
    }
    static double Norm(VelVec3d v) noexcept {
        return std::hypot(std::hypot(v.x, v.y), v.z);
    }
    static double Dot(VelVec3d a, VelVec3d b) noexcept {
        return a.x*b.x + a.y*b.y + a.z*b.z;
    }

    void ClearSamples() noexcept {
        count_ = 0;
        write_ = 0;
        samples_ = {};
    }

    bool faulted_ = false;
    uint64_t windowMs_ = kDefaultWindowMs;
    bool hasEpoch_ = false;
    uint64_t epoch_ = 0;
    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    size_t count_ = 0;
    size_t write_ = 0;
    std::array<Sample, kCapacity> samples_{};
};

} // namespace vrfusion_fbt
