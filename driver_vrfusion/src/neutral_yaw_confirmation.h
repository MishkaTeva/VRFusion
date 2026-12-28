#pragma once
#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>

namespace vrfusion {

// Observations alone cannot distinguish a held intentional head turn from
// yaw drift. Never integrate based on them. A local, explicit neutral click
// may consume a fresh PRE-click observation, after revalidating current pose.
// Caller serializes access with the correction mutex; times are monotonic ms.
class NeutralYawConfirmation {
public:
    static constexpr uint64_t kFreshMs = 100;
    static constexpr uint64_t kClickLimitMs = 200;
    static constexpr float kMaxResidual = .22f;
    static constexpr float kMaxCorrection = .35f;
    static constexpr float kMotionTolerance = .02f;

    static float Wrap(float radians) noexcept {
        return std::remainder(radians, 6.283185307179586f);
    }

    void Invalidate(uint64_t now) noexcept {
        size_ = head_ = 0;
        boundary_ = (std::max)(boundary_, now); // Windows min/max macros
    }

    void Observe(uint64_t epoch, uint64_t now, float body, float hmd, bool valid) noexcept {
        if (!valid || !std::isfinite(body) || !std::isfinite(hmd)) { Invalidate(now); return; }
        const float err = Wrap(body - hmd);
        if (!std::isfinite(err) || std::abs(err) >= kMaxResidual) { Invalidate(now); return; }
        if (now <= boundary_) return;
        if (size_) {
            const Sample& last = Latest();
            if (last.epoch != epoch) { Invalidate(now); return; }
            if (now <= last.time) return; // duplicate or reordered timestamp is not fresh
        }
        samples_[head_] = {epoch, now, body, hmd, err};
        head_ = (head_ + 1) % samples_.size();
        if (size_ < samples_.size()) ++size_;
    }

    bool Ready(uint64_t epoch, uint64_t now) const noexcept {
        if (!size_) return false;
        const Sample& last = Latest();
        return last.epoch == epoch && now >= last.time && now - last.time < kFreshMs;
    }

    // Reject and retire each valid-time attempt, even if the pose is invalid.
    // No deferred arm, retry, or post-click pose may become the correction.
    bool Confirm(uint64_t epoch, uint64_t click, uint64_t now, float currentHmd,
                 bool currentValid, float& correction) noexcept {
        if (click == 0 || click <= boundary_ || click <= lastClick_ ||
            click > now || now - click >= kClickLimitMs) return false;
        lastClick_ = click;
        bool accepted = false;
        if (currentValid && std::isfinite(currentHmd) &&
            std::isfinite(correction) && std::abs(correction) <= kMaxCorrection &&
            Ready(epoch, now)) {
            for (size_t i = 0; i < size_; ++i) {
                const Sample& s = samples_[(head_ + samples_.size() - 1 - i) % samples_.size()];
                // Strictly earlier than the click: equal ticks are ambiguous.
                if (s.epoch != epoch || s.time >= click) continue;
                if (click - s.time >= kFreshMs) break;
                // The latest body/HMD and current IMU must still match the
                // pre-click observation. This is a motion guard, not a way
                // to infer neutral intention without a click.
                bool still = std::abs(Wrap(currentHmd - s.hmd)) <= kMotionTolerance;
                for (size_t newer = 0; still && newer < i; ++newer) {
                    const Sample& n = samples_[(head_ + samples_.size() - 1 - newer) % samples_.size()];
                    still = n.epoch == epoch && std::abs(Wrap(n.body - s.body)) <= kMotionTolerance &&
                            std::abs(Wrap(n.hmd - s.hmd)) <= kMotionTolerance;
                }
                if (still) {
                    correction = std::clamp(correction + s.error, -kMaxCorrection, kMaxCorrection);
                    accepted = true;
                }
                break;
            }
        }
        Invalidate(now);
        return accepted;
    }

private:
    struct Sample {
        uint64_t epoch = 0, time = 0;
        float body = 0, hmd = 0, error = 0;
    };
    const Sample& Latest() const noexcept {
        return samples_[(head_ + samples_.size() - 1) % samples_.size()];
    }
    std::array<Sample, 8> samples_{};
    size_t head_ = 0, size_ = 0;
    uint64_t boundary_ = 0, lastClick_ = 0;
};

} // namespace vrfusion
