#include "../driver_vrfusion/src/haptic_output.h"
#include <array>
#include <limits>
#include <cstddef>

struct FakeXInput {
    struct Call { int slot; unsigned left, right; };
    std::array<Call, 16> calls{};
    std::size_t n = 0;
    bool fail = false;

    constexpr bool operator()(int slot, unsigned left, unsigned right) {
        calls[n++] = {slot, left, right};
        if (!fail) return true;
        fail = false;
        return false;
    }
};

constexpr bool switch_disconnect_reconnect() {
    vrfusion::MotorOutput out;
    FakeXInput fake;
    out.Update(999, 0, 0, fake);
    out.Update(0, 123, 456, fake);
    out.Update(0, 123, 456, fake);
    out.Update(1, 123, 456, fake);
    out.Update(-1, 0, 0, fake);
    out.Update(1, 123, 456, fake);
    out.Update(1, 0, 0, fake);
    out.Update(-1, 0, 0, fake);
    return fake.n == 7 &&
        fake.calls[0].slot == 0 && fake.calls[0].left == 123 && fake.calls[0].right == 456 &&
        fake.calls[1].slot == 0 && fake.calls[1].left == 0 && fake.calls[1].right == 0 &&
        fake.calls[2].slot == 1 && fake.calls[2].left == 123 && fake.calls[2].right == 456 &&
        fake.calls[3].slot == 1 && fake.calls[3].left == 0 && fake.calls[3].right == 0 &&
        fake.calls[4].slot == 1 && fake.calls[4].left == 123 &&
        fake.calls[5].slot == 1 && fake.calls[5].left == 0 && fake.calls[5].right == 0 &&
        fake.calls[6].slot == 1 && fake.calls[6].left == 0 && fake.calls[6].right == 0;
}

constexpr bool retry_and_keepalive() {
    vrfusion::MotorOutput out;
    FakeXInput fake;
    fake.fail = true;
    out.Update(3, 0, 0, fake);
    out.Update(3, 0, 0, fake);
    if (fake.n != 2 || fake.calls[1].slot != 3) return false;
    for (unsigned i = 0; i < 499; ++i) out.Update(3, 0, 0, fake);
    if (fake.n != 2) return false;
    out.Update(3, 0, 0, fake);
    return fake.n == 3 && fake.calls[2].slot == 3;
}

constexpr bool same_slot_observed_loss() {
    vrfusion::MotorOutput out;
    FakeXInput fake;
    out.Update(2, 123, 456, fake);
    // Loss and rescan can alias the same numeric slot. Even if the caller
    // has nonzero intent, the new route must get a neutral first.
    fake.fail = true;
    out.Update(2, 123, 456, fake, true);
    if (fake.n != 2 || fake.calls[1].slot != 2 || fake.calls[1].left || fake.calls[1].right) return false;
    fake.fail = true;
    out.Update(2, 888, 999, fake);
    out.Update(2, 888, 999, fake); // success but no nonzero in the same poll
    if (fake.n != 4 || fake.calls[2].left || fake.calls[2].right ||
        fake.calls[3].left || fake.calls[3].right) return false;
    out.Update(2, 888, 999, fake); // fresh pulse after neutral acknowledgement
    if (fake.n != 5 || fake.calls[4].left != 888 || fake.calls[4].right != 999) return false;
    out.Update(2, 0, 0, fake);
    out.Update(2, 0, 0, fake, true); // force neutral despite cached zero
    if (fake.n != 7 || fake.calls[6].slot != 2 || fake.calls[6].left || fake.calls[6].right) return false;
    out.Update(2, 0, 0, fake);
    if (fake.n != 7) return false; // ordinary unchanged-cache path still works
    fake.fail = true;
    out.Update(2, 0, 0, fake, true);
    out.Update(-1, 0, 0, fake); // barrier survives retirement/absence
    out.Update(1, 77, 88, fake);
    out.Update(1, 77, 88, fake);
    return fake.n == 11 && fake.calls[8].slot == 2 && !fake.calls[8].left && !fake.calls[8].right &&
        fake.calls[9].slot == 1 && !fake.calls[9].left && !fake.calls[9].right &&
        fake.calls[10].slot == 1 && fake.calls[10].left == 77 && fake.calls[10].right == 88;
}

constexpr bool observed_loss_then_later_reacquire() {
    vrfusion::MotorOutput out;
    FakeXInput fake;
    out.Update(0, 123, 456, fake);
    fake.fail = true;
    out.Update(-1, 0, 0, fake, true); // old stop failed, no current route
    out.Update(-1, 0, 0, fake); // no native write while absent
    if (fake.n != 2 || fake.calls[1].slot != 0 || fake.calls[1].left || fake.calls[1].right) return false;
    fake.fail = true;
    out.Update(0, 333, 444, fake); // same slot later, fresh event waits
    out.Update(0, 333, 444, fake); // neutral success
    out.Update(0, 333, 444, fake);
    return fake.n == 5 && fake.calls[2].slot == 0 && !fake.calls[2].left && !fake.calls[2].right &&
        fake.calls[3].slot == 0 && !fake.calls[3].left && !fake.calls[3].right &&
        fake.calls[4].slot == 0 && fake.calls[4].left == 333 && fake.calls[4].right == 444;
}

static_assert(same_slot_observed_loss());
static_assert(observed_loss_then_later_reacquire());
static_assert(switch_disconnect_reconnect());
static_assert(retry_and_keepalive());
static_assert(vrfusion::HapticDurationMs(0.0f) == 25);
static_assert(vrfusion::HapticDurationMs(-1.0f) == 25);
static_assert(vrfusion::HapticDurationMs(0.125f) == 125);
static_assert(vrfusion::HapticDurationMs(1.5f) == 1500);
static_assert(vrfusion::HapticDurationMs(1000.0f) == 1500);
static_assert(vrfusion::HapticDurationMs(std::numeric_limits<float>::quiet_NaN()) == 25);
int main() {}
