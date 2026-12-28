#pragma once
#include <cstdint>

namespace vrfusion {
constexpr std::uint64_t HapticDurationMs(float seconds) {
    if (!(seconds >= 0.025f)) return 25; // Also covers NaN.
    if (seconds >= 1.5f) return 1500;
    return static_cast<std::uint64_t>(seconds * 1000.0f);
}

// One poller owns this state. XInput's motor state is per controller slot.
class MotorOutput {
public:
    template<class Send>
    constexpr void Update(int slot, std::uint16_t left, std::uint16_t right, Send&& send,
                          bool observedLoss=false) {
        if (slot < 0 || slot > 3) slot = -1;
        if (slot != slot_) {
            if (slot_ >= 0) send(slot_, 0, 0);
            slot_ = slot;
            applied_ = false;
            ticks_ = 0;
        }
        // An observed loss can return the same numeric slot after rescan,
        // or remain absent until a later poll. A best-effort stop of the
        // retired slot does not acknowledge the newly observed route.
        if (observedLoss) {
            neutralPending_ = true;
            applied_ = false;
            ticks_ = 0;
        }
        if (slot_ < 0) return;
        // The barrier survives absence and route changes until a successful
        // neutral write to the current slot. One attempt per ordinary poll;
        // never apply a new nonzero request in the same poll as that write.
        if (neutralPending_) {
            applied_ = send(slot_, 0, 0);
            if (applied_) {
                left_ = right_ = 0;
                ticks_ = 0;
                neutralPending_ = false;
            }
            return;
        }
        if (!applied_ || left != left_ || right != right_ || ++ticks_ >= 500) {
            applied_ = send(slot_, left, right);
            if (applied_) {
                left_ = left;
                right_ = right;
                ticks_ = 0;
            }
        }
    }

private:
    int slot_ = -1;
    std::uint16_t left_ = 0;
    std::uint16_t right_ = 0;
    unsigned ticks_ = 0;
    bool applied_ = false;
    bool neutralPending_ = false;
};
} // namespace vrfusion
