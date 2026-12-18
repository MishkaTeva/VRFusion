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
    constexpr void Update(int slot, std::uint16_t left, std::uint16_t right, Send&& send) {
        if (slot < 0 || slot > 3) slot = -1;
        if (slot != slot_) {
            if (slot_ >= 0) send(slot_, 0, 0);
            slot_ = slot;
            applied_ = false;
            ticks_ = 0;
        }
        if (slot_ < 0) return;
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
};
} // namespace vrfusion
