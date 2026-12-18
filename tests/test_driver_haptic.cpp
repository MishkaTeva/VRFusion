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

static_assert(switch_disconnect_reconnect());
static_assert(retry_and_keepalive());
static_assert(vrfusion::HapticDurationMs(0.0f) == 25);
static_assert(vrfusion::HapticDurationMs(-1.0f) == 25);
static_assert(vrfusion::HapticDurationMs(0.125f) == 125);
static_assert(vrfusion::HapticDurationMs(1.5f) == 1500);
static_assert(vrfusion::HapticDurationMs(1000.0f) == 1500);
static_assert(vrfusion::HapticDurationMs(std::numeric_limits<float>::quiet_NaN()) == 25);
int main() {}
