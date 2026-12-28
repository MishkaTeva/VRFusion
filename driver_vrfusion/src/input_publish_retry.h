#pragma once
#include <cstdint>

namespace vrfusion {
// This gate stores only whether the attempted publication was incomplete, not
// any old input value. The next repair must use the caller's current sample.
enum class InputPublishDecision { Skip, Changed, Full };

class InputPublishRetry {
public:
    static constexpr std::uint64_t kRetryMs = 100;
    void Reset() noexcept { dirty_ = false; lastAttemptMs_ = 0; }
    InputPublishDecision Decide(bool lifecycleForce, bool rawChanged, std::uint64_t nowMs) const noexcept {
        if (lifecycleForce) return InputPublishDecision::Full;
        if (dirty_) {
            if (rawChanged || nowMs < lastAttemptMs_ || nowMs - lastAttemptMs_ >= kRetryMs)
                return InputPublishDecision::Full;
            return InputPublishDecision::Skip;
        }
        return rawChanged ? InputPublishDecision::Changed : InputPublishDecision::Skip;
    }
    void Complete(bool allSucceeded, std::uint64_t nowMs) noexcept {
        dirty_ = !allSucceeded;
        lastAttemptMs_ = nowMs;
    }
private:
    bool dirty_ = false;
    std::uint64_t lastAttemptMs_ = 0;
};

// Invalid (zero) optional handles are not calls. Do not short-circuit any
// later valid component just because an earlier component returned an error.
class InputPublishBatch {
public:
    template <class Handle, class Writer>
    void Attempt(Handle handle, Writer&& writer) {
        if (handle != 0 && !writer(handle)) succeeded_ = false;
    }
    bool Succeeded() const noexcept { return succeeded_; }
private:
    bool succeeded_ = true;
};
} // namespace vrfusion
