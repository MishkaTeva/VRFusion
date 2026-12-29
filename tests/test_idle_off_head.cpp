#include "idle_off_head.h"
// Keep test assertions active in optimized builds too.
#ifdef NDEBUG
#undef NDEBUG
#endif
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

    // 2. Reading or losing tracking cannot establish removal.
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
        assert(d.state == HeadsetPresenceState::Active && !d.stateChanged);
        assert(!d.micMuted && !d.pausePreview && d.safetyAlertsEnabled);

        in.nowMs = 26000;
        d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::Active && !d.reduceEncodeRate);
        in.trackingActive = false;
        in.nowMs = 60000;
        assert(policy.Update(in).state == HeadsetPresenceState::Active);
        in.proxAvailable = true;
        in.nowMs = 90000;
        assert(policy.Update(in).state == HeadsetPresenceState::Active);
        in.proxNear = false;
        assert(policy.Update(in).state == HeadsetPresenceState::PendingIdle);
        in.nowMs = 92999;
        assert(policy.Update(in).state == HeadsetPresenceState::PendingIdle);
        in.nowMs = 93000;
        d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::OffHead && d.stateChanged);
        assert(d.micMuted && d.reduceEncodeRate && d.pausePreview && d.safetyAlertsEnabled && d.keepSessionAlive);
    }

    // 3. Instant wake on motion.
    {
        OffHeadInput in{};
        in.enabled = true;
        in.nowMs = 93001;
        in.proxAvailable = true;
        in.proxNear = false;
        in.imuMotionDetected = true;
        const auto d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::Active && d.stateChanged);
        assert(!d.micMuted && !d.reduceEncodeRate);
    }

    // 4. Losing proximity evidence resets the full three-second delay.
    {
        policy.Reset();
        OffHeadInput in{};
        in.enabled = true;
        in.proxAvailable = true;
        in.proxNear = false;
        in.nowMs = 5000;
        assert(policy.Update(in).state == HeadsetPresenceState::PendingIdle);
        in.nowMs = 7999;
        in.proxAvailable = false;
        assert(policy.Update(in).state == HeadsetPresenceState::Active);
        in.proxAvailable = true;
        in.nowMs = 8000;
        assert(policy.Update(in).state == HeadsetPresenceState::PendingIdle);
        in.nowMs = 11000;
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

    // 6. A hiatus longer than the entire dwell is not continuous away evidence.
    {
        policy.Reset();
        OffHeadInput in{};
        in.enabled = true;
        in.proxAvailable = true;
        in.proxNear = false;
        in.nowMs = 100;
        assert(policy.Update(in).state == HeadsetPresenceState::PendingIdle);
        in.nowMs += IdleOffHeadPolicy::kProxOffHeadDelayMs + 1;
        auto d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::PendingIdle && !d.micMuted && !d.reduceEncodeRate);
        in.nowMs += IdleOffHeadPolicy::kProxOffHeadDelayMs;
        assert(policy.Update(in).state == HeadsetPresenceState::OffHead);
        // OffHead also must not persist based only on stale evidence.
        in.nowMs = UINT64_MAX;
        d = policy.Update(in);
        assert(d.state == HeadsetPresenceState::PendingIdle && d.stateChanged);
        assert(!d.micMuted && !d.reduceEncodeRate && d.safetyAlertsEnabled && d.keepSessionAlive);
    }
    std::printf("IDLE_OFF_HEAD_PASS\n");
    return 0;
}
