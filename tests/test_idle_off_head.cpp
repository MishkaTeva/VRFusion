#include "idle_off_head.h"
#include <cassert>
#include <cstdio>

using namespace vrfusion;

int main() {
    IdleOffHeadPolicy policy;

    // 1. Disabled stays Active with mic unmuted.
    {
        OffHeadInput in{};
        in.enabled = false;
        in.nowMs = 100000;
        const auto d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::Active);
        assert(!d.micMuted && d.safetyAlertsEnabled && d.keepSessionAlive);
    }

    // 2. Without proximity sensor: Active -> PendingIdle (8s) -> OffHead (25s).
    {
        policy.Reset();
        OffHeadInput in{};
        in.enabled = true;
        in.nowMs = 1000;
        in.imuMotionDetected = false;
        auto d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::Active);

        in.nowMs = 8999;
        assert(policy.Update(in).state == HeadsetPresenceState::Active);

        in.nowMs = 9000;
        d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::PendingIdle && d.stateChanged);
        assert(!d.micMuted && d.pausePreview && d.safetyAlertsEnabled);

        in.nowMs = 26000;
        d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::OffHead && d.stateChanged);
        assert(d.micMuted && d.reduceEncodeRate && d.pausePreview && d.safetyAlertsEnabled && d.keepSessionAlive);
    }

    // 3. Instant wake on motion.
    {
        OffHeadInput in{};
        in.enabled = true;
        in.nowMs = 27000;
        in.imuMotionDetected = true;
        const auto d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::Active && d.stateChanged);
        assert(!d.micMuted && !d.reduceEncodeRate);
    }

    // 4. Proximity-away accelerates transition to 3s.
    {
        policy.Reset();
        OffHeadInput in{};
        in.enabled = true;
        in.proxAvailable = true;
        in.proxNear = false;
        in.nowMs = 5000;
        assert(policy.Update(in).state == HeadsetPresenceState::PendingIdle);
        in.nowMs = 8000;
        assert(policy.Update(in).state == HeadsetPresenceState::OffHead);
    }

    // 5. Clock rollback resets cleanly back to Active.
    {
        OffHeadInput in{};
        in.enabled = true;
        in.nowMs = 100;
        const auto d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::Active && d.stateChanged);
        assert(!d.micMuted);
    }

    std::printf("IDLE_OFF_HEAD_PASS\n");
    return 0;
}
