#pragma once
#include <cmath>
#include <cstdint>

namespace vrfusion {

// I3: Coordinated IDLE_OFF_HEAD ("headset removed") state machine.
//
// Standalone pure C++17 header: zero heap, zero OS/OpenVR/Android deps.
// Transitions: Active -> PendingIdle -> OffHead -> Active.
// Invariants:
//   - Instant wake on IMU motion, controller input, or explicit wake signal.
//   - OffHead ALWAYS recommends micMuted=true and reduced preview/encode budget,
//     while keeping safetyAlertsEnabled=true and keepSessionAlive=true.
//   - Clock rollback or disabled mode fails safe back to Active (no stuck sleep).
// Stillness or tracking loss alone cannot establish removal. Require 3s of
// proximity-away evidence (prototype timeout), restarting on lost evidence.
// A gap greater than the full dwell cannot establish continuous evidence;
// restart from the latest observation, while the exact 3s boundary is valid.

enum class HeadsetPresenceState : uint8_t {
    Active = 0,
    PendingIdle = 1,
    OffHead = 2
};

struct OffHeadInput {
    bool enabled = false;
    uint64_t nowMs = 0;
    bool imuMotionDetected = false;
    bool userInputDetected = false;
    bool explicitWake = false;
    bool proxAvailable = false;
    bool proxNear = true; // Only consulted when proxAvailable == true.
    bool trackingActive = true; // Tracking loss is not positive removal evidence.
};

struct OffHeadDecision {
    HeadsetPresenceState state = HeadsetPresenceState::Active;
    bool micMuted = false; // Mute request only. False never grants capture consent.
    bool reduceEncodeRate = false;
    bool pausePreview = false;
    bool safetyAlertsEnabled = true;
    bool keepSessionAlive = true;
    bool stateChanged = false;
};

class IdleOffHeadPolicy {
public:
    static constexpr uint64_t kProxOffHeadDelayMs = 3000;

    void Reset() noexcept {
        state_ = HeadsetPresenceState::Active;
        stillSinceMs_ = 0;
        hasStillStart_ = false;
        lastNowMs_ = 0;
        hasLastNow_ = false;
    }

    HeadsetPresenceState State() const noexcept { return state_; }

    OffHeadDecision Update(const OffHeadInput& in) noexcept {
        const HeadsetPresenceState prev = state_;
        if (!in.enabled) {
            Reset();
            return MakeDecision(prev);
        }
        if (hasLastNow_ && in.nowMs < lastNowMs_) {
            Reset();
            lastNowMs_ = in.nowMs;
            hasLastNow_ = true;
            return MakeDecision(prev);
        }
        if (hasLastNow_ && (in.nowMs - lastNowMs_) > kProxOffHeadDelayMs) {
            // Missing observations for more than the entire dwell invalidate
            // prior proximity evidence, including an already OffHead state.
            hasStillStart_ = false;
        }
        lastNowMs_ = in.nowMs;
        hasLastNow_ = true;

        const bool proxAway = in.proxAvailable && !in.proxNear;
        if (!proxAway || in.explicitWake || in.imuMotionDetected || in.userInputDetected) {
            state_ = HeadsetPresenceState::Active;
            hasStillStart_ = false;
            return MakeDecision(prev);
        }

        if (!hasStillStart_) {
            stillSinceMs_ = in.nowMs;
            hasStillStart_ = true;
        }
        const uint64_t stillMs = in.nowMs - stillSinceMs_;
        state_ = stillMs >= kProxOffHeadDelayMs
            ? HeadsetPresenceState::OffHead : HeadsetPresenceState::PendingIdle;
        return MakeDecision(prev);
    }

private:
    OffHeadDecision MakeDecision(HeadsetPresenceState prev) const noexcept {
        OffHeadDecision d{};
        d.state = state_;
        d.stateChanged = (state_ != prev);
        d.safetyAlertsEnabled = true;
        d.keepSessionAlive = true;
        if (state_ == HeadsetPresenceState::OffHead) {
            d.micMuted = true;
            d.reduceEncodeRate = true;
            d.pausePreview = true;
        } else if (state_ == HeadsetPresenceState::PendingIdle) {
            d.pausePreview = true;
        }
        return d;
    }

    HeadsetPresenceState state_ = HeadsetPresenceState::Active;
    uint64_t stillSinceMs_ = 0;
    bool hasStillStart_ = false;
    uint64_t lastNowMs_ = 0;
    bool hasLastNow_ = false;
};

} // namespace vrfusion
