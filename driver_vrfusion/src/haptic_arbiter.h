#pragma once
#include <algorithm>
#include <cstdint>

namespace vrfusion {

// R3: Optional haptic arbiter for game haptics, menu clicks, and radar proximity cues.
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Not wired into driver_vrfusion.cpp; radar/menu cues are opt-in (default off).
// Motor L/R amplitudes match XInput uint16_t ranges used by haptic_output.h.
//
// Safety contracts:
//   - Game haptics (highest priority) are NEVER drowned out by menu or radar cues.
//   - Silence NEVER means safe space: when depthKnown == false (NO DEPTH / Unknown),
//     radar haptics stay silent and output.depthUnknown is reported true.
//   - Disconnect, stop, cancel, or stale/backward clock returns exact (0, 0) neutral
//     immediately and resets pending cooldowns cleanly.
//   - Rate-limited radar pulses prevent continuous nuisance vibration.

enum class HapticSource : uint8_t {
    None = 0,
    Game = 1,
    Menu = 2,
    Radar = 3,
};

struct HapticArbiterInput {
    bool connected = false;
    bool stopped = false;
    bool cancelled = false;
    bool radarOptIn = false;
    bool menuOptIn = false;
    bool depthKnown = false;           // False => NO DEPTH / Unknown; silence != safe.
    uint64_t timestampMs = 0;

    uint16_t gameLeft = 0;
    uint16_t gameRight = 0;

    bool menuPulseRequested = false;
    uint16_t menuAmplitude = 16000;

    bool radarObstacleNear = false;
    int8_t radarSide = 0;              // -1 left, 0 center/both, +1 right.
    uint16_t radarAmplitude = 12000;
};

struct HapticArbiterOutput {
    uint16_t left = 0;
    uint16_t right = 0;
    HapticSource owner = HapticSource::None;
    bool depthUnknown = true;
};

class HapticArbiter {
public:
    static constexpr uint64_t kMenuPulseMs = 35;
    static constexpr uint64_t kMenuCooldownMs = 120;
    static constexpr uint64_t kRadarPulseMs = 60;
    static constexpr uint64_t kRadarCooldownMs = 450;
    static constexpr uint16_t kMaxAdvisoryAmplitude = 24000;

    void Reset() noexcept {
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        activeSource_ = HapticSource::None;
        activeUntilMs_ = 0;
        activeLeft_ = 0;
        activeRight_ = 0;
        lastMenuMs_ = 0;
        hasMenu_ = false;
        lastRadarMs_ = 0;
        hasRadar_ = false;
    }

    HapticArbiterOutput Evaluate(const HapticArbiterInput& in) noexcept {
        HapticArbiterOutput out{};
        out.depthUnknown = !in.depthKnown;

        if (!in.connected || in.stopped || in.cancelled) {
            Reset();
            return out;
        }
        if (hasTimestamp_ && in.timestampMs < lastTimestampMs_) {
            Reset();
            return out;
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;

        // 1. Game haptics always win unconditionally.
        if (in.gameLeft > 0 || in.gameRight > 0) {
            activeSource_ = HapticSource::None;
            activeUntilMs_ = 0;
            activeLeft_ = 0;
            activeRight_ = 0;
            out.left = in.gameLeft;
            out.right = in.gameRight;
            out.owner = HapticSource::Game;
            return out;
        }

        // Expire any running short advisory pulse.
        if (activeSource_ != HapticSource::None && in.timestampMs >= activeUntilMs_) {
            activeSource_ = HapticSource::None;
            activeLeft_ = 0;
            activeRight_ = 0;
        }

        // 2. Menu click (opt-in, rate-limited, preempts radar).
        if (in.menuOptIn && in.menuPulseRequested) {
            const bool ready = !hasMenu_ || (in.timestampMs - lastMenuMs_ >= kMenuCooldownMs);
            if (ready) {
                const uint16_t amp = (std::min)(in.menuAmplitude, kMaxAdvisoryAmplitude);
                if (amp > 0) {
                    activeSource_ = HapticSource::Menu;
                    activeUntilMs_ = in.timestampMs + kMenuPulseMs;
                    activeLeft_ = amp;
                    activeRight_ = amp;
                    lastMenuMs_ = in.timestampMs;
                    hasMenu_ = true;
                }
            }
        }

        // 3. Radar proximity cue (opt-in, requires known depth, rate-limited).
        if (activeSource_ == HapticSource::None &&
            in.radarOptIn && in.depthKnown && in.radarObstacleNear) {
            const bool ready = !hasRadar_ || (in.timestampMs - lastRadarMs_ >= kRadarCooldownMs);
            if (ready) {
                const uint16_t amp = (std::min)(in.radarAmplitude, kMaxAdvisoryAmplitude);
                if (amp > 0) {
                    activeSource_ = HapticSource::Radar;
                    activeUntilMs_ = in.timestampMs + kRadarPulseMs;
                    activeLeft_ = (in.radarSide <= 0) ? amp : 0;
                    activeRight_ = (in.radarSide >= 0) ? amp : 0;
                    lastRadarMs_ = in.timestampMs;
                    hasRadar_ = true;
                }
            }
        }

        if (activeSource_ == HapticSource::Radar && (!in.radarOptIn || !in.depthKnown)) {
            activeSource_ = HapticSource::None;
            activeLeft_ = 0;
            activeRight_ = 0;
        }
        if (activeSource_ == HapticSource::Menu && !in.menuOptIn) {
            activeSource_ = HapticSource::None;
            activeLeft_ = 0;
            activeRight_ = 0;
        }

        if (activeSource_ != HapticSource::None) {
            out.left = activeLeft_;
            out.right = activeRight_;
            out.owner = activeSource_;
        }
        return out;
    }

private:
    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    HapticSource activeSource_ = HapticSource::None;
    uint64_t activeUntilMs_ = 0;
    uint16_t activeLeft_ = 0;
    uint16_t activeRight_ = 0;
    uint64_t lastMenuMs_ = 0;
    bool hasMenu_ = false;
    uint64_t lastRadarMs_ = 0;
    bool hasRadar_ = false;
};

} // namespace vrfusion
