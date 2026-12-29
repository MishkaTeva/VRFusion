#pragma once
#include <cstdint>

namespace vrfusion {

// C5 + N3/Q5: Opt-in headset system menu chord with atomic neutral barrier.
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/XInput deps.
// NOTE: Not wired into driver_vrfusion.cpp; default is disabled (opt-in).
// Hold duration (600 ms) is a hypothesis from VRFUSION_IDEAS.md.
//
// Safety contracts:
//   - Game inputs are strictly masked neutral while the system menu is open
//     AND during exit wait-for-release until every held button/trigger/stick
//     returns to neutral (prevents phantom clicks/jumps on menu exit).
//   - Disconnect, stop, cancel, or backward timestamp closes the menu and
//     latches the neutral barrier until clean neutral input resumes.

struct MenuChordInput {
    bool enabled = false;
    bool connected = false;
    bool stopped = false;
    uint64_t timestampMs = 0;
    bool backPressed = false;
    bool startPressed = false;
    bool anyGameInputActive = false; // Buttons, triggers, or stick outside deadzone.
};

struct MenuChordDecision {
    bool menuOpen = false;
    bool suppressGameInput = true; // Fail-closed neutral barrier.
    bool entered = false;
    bool exited = false;
    bool waitingForRelease = false;
};

class SystemMenuChord {
public:
    static constexpr uint64_t kChordHoldMs = 600;
    static constexpr uint64_t kMaxGapMs = 500;

    void Reset() noexcept {
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        menuOpen_ = false;
        holding_ = false;
        holdStartMs_ = 0;
        chordConsumed_ = false;
        waitingForRelease_ = false;
    }

    MenuChordDecision Evaluate(const MenuChordInput& in) noexcept {
        MenuChordDecision out{};

        if (!in.enabled) {
            // When disabled, do not inject a menu or linger old held state.
            const bool wasOpen = menuOpen_;
            Reset();
            out.exited = wasOpen;
            out.suppressGameInput = !in.connected || in.stopped;
            return out;
        }

        if (!in.connected || in.stopped) {
            const bool wasOpen = menuOpen_;
            Reset();
            waitingForRelease_ = true; // Require neutral frame after reconnect.
            out.exited = wasOpen;
            out.waitingForRelease = true;
            out.suppressGameInput = true;
            return out;
        }

        if (hasTimestamp_ && (in.timestampMs < lastTimestampMs_ ||
                              (in.timestampMs - lastTimestampMs_) > kMaxGapMs)) {
            const bool wasOpen = menuOpen_;
            Reset();
            waitingForRelease_ = true;
            out.exited = wasOpen;
            out.waitingForRelease = true;
            out.suppressGameInput = true;
            return out;
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;

        const bool chordHeld = in.backPressed && in.startPressed;
        if (!chordHeld) {
            holding_ = false;
            chordConsumed_ = false;
        } else if (!chordConsumed_) {
            if (!holding_) {
                holding_ = true;
                holdStartMs_ = in.timestampMs;
            } else if (in.timestampMs - holdStartMs_ >= kChordHoldMs) {
                chordConsumed_ = true;
                holding_ = false;
                if (!menuOpen_) {
                    menuOpen_ = true;
                    waitingForRelease_ = false;
                    out.entered = true;
                } else {
                    menuOpen_ = false;
                    waitingForRelease_ = true;
                    out.exited = true;
                }
            }
        }

        const bool anythingActive = in.backPressed || in.startPressed || in.anyGameInputActive;
        if (!menuOpen_ && waitingForRelease_ && !anythingActive) {
            waitingForRelease_ = false;
        }

        out.menuOpen = menuOpen_;
        out.waitingForRelease = waitingForRelease_;
        // Always suppress game inputs while menu is open, chord is being held,
        // or exit wait-for-release has not yet observed clean neutral state.
        out.suppressGameInput = menuOpen_ || waitingForRelease_ || holding_;
        return out;
    }

    bool IsMenuOpen() const noexcept { return menuOpen_; }

private:
    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    bool menuOpen_ = false;
    bool holding_ = false;
    uint64_t holdStartMs_ = 0;
    bool chordConsumed_ = false;
    bool waitingForRelease_ = false;
};

} // namespace vrfusion
