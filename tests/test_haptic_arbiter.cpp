#include "haptic_arbiter.h"

// Keep test assertions active in optimized builds too.
#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <iostream>

int main() {
    using namespace vrfusion;

    // 1. Default opt-out + unknown depth stays silent and reports depthUnknown=true.
    {
        HapticArbiter arb;
        HapticArbiterInput in{};
        in.connected = true;
        in.timestampMs = 100;
        in.radarObstacleNear = true;
        in.menuPulseRequested = true;
        const auto out = arb.Evaluate(in);
        assert(out.left == 0 && out.right == 0 && out.owner == HapticSource::None && out.depthUnknown);
    }

    // 2. Game haptics ALWAYS preempt menu and radar cues cleanly.
    {
        HapticArbiter arb;
        HapticArbiterInput in{};
        in.connected = true;
        in.radarOptIn = true;
        in.menuOptIn = true;
        in.depthKnown = true;
        in.timestampMs = 100;
        in.radarObstacleNear = true;
        in.radarSide = -1;
        auto r = arb.Evaluate(in);
        assert(r.owner == HapticSource::Radar && r.left > 0 && r.right == 0 && !r.depthUnknown);

        in.timestampMs = 110;
        in.gameLeft = 50000;
        in.gameRight = 30000;
        auto g = arb.Evaluate(in);
        assert(g.owner == HapticSource::Game && g.left == 50000 && g.right == 30000);

        // Once game stops, radar does not resurrect old expired/cleared pulse inside cooldown.
        in.timestampMs = 120;
        in.gameLeft = 0;
        in.gameRight = 0;
        auto post = arb.Evaluate(in);
        assert(post.owner == HapticSource::None && post.left == 0 && post.right == 0);
    }

    // 3. Menu click preempts active radar and caps amplitude.
    {
        HapticArbiter arb;
        HapticArbiterInput in{};
        in.connected = true;
        in.radarOptIn = true;
        in.menuOptIn = true;
        in.depthKnown = true;
        in.timestampMs = 100;
        in.radarObstacleNear = true;
        in.radarSide = 1;
        assert(arb.Evaluate(in).right > 0);

        in.timestampMs = 110;
        in.menuPulseRequested = true;
        in.menuAmplitude = 60000; // capped to kMaxAdvisoryAmplitude
        auto m = arb.Evaluate(in);
        assert(m.owner == HapticSource::Menu && m.left == HapticArbiter::kMaxAdvisoryAmplitude && m.right == m.left);

        // Expires after kMenuPulseMs.
        in.timestampMs = 110 + HapticArbiter::kMenuPulseMs;
        in.menuPulseRequested = false;
        assert(arb.Evaluate(in).owner == HapticSource::None);
    }

    // 4. Radar L/R encoding, rate limit, and instant stop when depth turns unknown.
    {
        HapticArbiter arb;
        HapticArbiterInput in{};
        in.connected = true;
        in.radarOptIn = true;
        in.depthKnown = true;
        in.radarObstacleNear = true;
        in.radarSide = 1;
        in.timestampMs = 1000;
        auto first = arb.Evaluate(in);
        assert(first.owner == HapticSource::Radar && first.left == 0 && first.right > 0);

        // Losing depth immediately kills running radar pulse and flags depthUnknown=true.
        in.timestampMs = 1010;
        in.depthKnown = false;
        auto lost = arb.Evaluate(in);
        assert(lost.owner == HapticSource::None && lost.left == 0 && lost.right == 0 && lost.depthUnknown);

        // Cooldown prevents spamming before kRadarCooldownMs.
        in.depthKnown = true;
        in.timestampMs = 1000 + HapticArbiter::kRadarCooldownMs - 1;
        assert(arb.Evaluate(in).owner == HapticSource::None);
        in.timestampMs = 1000 + HapticArbiter::kRadarCooldownMs;
        assert(arb.Evaluate(in).owner == HapticSource::Radar);
    }

    // 5. Disconnect, stop, cancel, or backward timestamp immediately emit neutral (0,0).
    {
        HapticArbiter arb;
        HapticArbiterInput in{};
        in.connected = true;
        in.menuOptIn = true;
        in.menuPulseRequested = true;
        in.timestampMs = 500;
        assert(arb.Evaluate(in).owner == HapticSource::Menu);

        in.menuPulseRequested = false;
        in.connected = false;
        in.timestampMs = 510;
        auto off = arb.Evaluate(in);
        assert(off.left == 0 && off.right == 0 && off.owner == HapticSource::None);

        in.connected = true;
        in.menuPulseRequested = true;
        in.timestampMs = 520;
        assert(arb.Evaluate(in).owner == HapticSource::Menu);

        in.cancelled = true;
        in.timestampMs = 525;
        assert(arb.Evaluate(in).owner == HapticSource::None);

        in.cancelled = false;
        in.timestampMs = 530;
        assert(arb.Evaluate(in).owner == HapticSource::Menu);

        in.timestampMs = 529; // backward timestamp resets safely
        assert(arb.Evaluate(in).owner == HapticSource::None);
    }

    // Codex 395: game haptics preserved when depth is unknown and both opt-ins are false.
    {
        HapticArbiter arb;
        HapticArbiterInput in{};
        in.connected = true;
        in.radarOptIn = false;
        in.menuOptIn = false;
        in.depthKnown = false;
        in.timestampMs = 500;
        in.gameLeft = 40000;
        in.gameRight = 15000;
        const auto out = arb.Evaluate(in);
        assert(out.owner == HapticSource::Game && out.left == 40000 && out.right == 15000 && out.depthUnknown);
    }
    // Codex 395: Reset on slot change / cancellation never carries an active radar pulse to a new slot.
    {
        HapticArbiter arb;
        HapticArbiterInput in{};
        in.connected = true;
        in.radarOptIn = true;
        in.depthKnown = true;
        in.radarObstacleNear = true;
        in.timestampMs = 2000;
        assert(arb.Evaluate(in).owner == HapticSource::Radar);
        arb.Reset();
        in.radarObstacleNear = false;
        in.timestampMs = 2010;
        const auto nextSlot = arb.Evaluate(in);
        assert(nextSlot.owner == HapticSource::None && nextSlot.left == 0 && nextSlot.right == 0);
        in.radarObstacleNear = true;
        in.timestampMs = 2020;
        assert(arb.Evaluate(in).owner == HapticSource::Radar);
        in.cancelled = true;
        in.timestampMs = 2030;
        const auto cancelled = arb.Evaluate(in);
        assert(cancelled.owner == HapticSource::None && cancelled.left == 0 && cancelled.right == 0);
    }
    std::cout << "HAPTIC_ARBITER_PASS\n";
    return 0;
}
