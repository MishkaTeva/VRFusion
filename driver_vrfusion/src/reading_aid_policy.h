#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion {

// R4 + T5: Opt-in SDR Focus Zoom & Micro-Jitter Reading Lock state machines.
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Not wired into driver_vrfusion.cpp or Android; defaults are disabled.
// Zoom bounds [1.3, 1.8], timeout (10 s), angular release speed (1.2 rad/s),
// and reading-lock micro-deadzone (0.6 deg) are hypotheses from VRFUSION_IDEAS.md.
//
// Safety contracts:
//   - Focus Zoom is strictly SDR-only (HDR / Dolby Vision paths force 1.0x).
//   - Any release, fast head motion, timeout, tracking loss, or disconnect
//     immediately returns Focus Zoom to exact 1.0x without altering IPD.
//   - Reading Lock applies only in explicit flat-reading mode and releases
//     immediately on deliberate head turn or tracking loss.

struct FocusZoomInput {
    bool enabled = false;
    bool holdPressed = false;
    bool sdrActive = false;            // False on HDR10 / HLG / HDR10+ / DV P8.1.
    bool connected = false;
    bool trackingValid = false;
    uint64_t timestampMs = 0;
    double requestedZoom = 1.5;        // Clamped to [1.3, 1.8].
    double headAngularSpeedRadS = 0.0; // Body-local/world gyro magnitude (rad/s).
};

struct FocusZoomDecision {
    double zoom = 1.0;
    bool active = false;
    bool releasedBySafety = false;
};

class FocusZoomPolicy {
public:
    static constexpr double kMinZoom = 1.3;
    static constexpr double kMaxZoom = 1.8;
    static constexpr double kMaxHeadSpeedRadS = 1.2;
    static constexpr uint64_t kMaxHoldMs = 10'000;

    void Reset() noexcept {
        active_ = false;
        startedMs_ = 0;
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        latchedOut_ = false;
    }

    FocusZoomDecision Evaluate(const FocusZoomInput& in) noexcept {
        FocusZoomDecision out{};

        if (!in.enabled || !in.sdrActive || !in.connected || !in.trackingValid ||
            !std::isfinite(in.headAngularSpeedRadS) || in.headAngularSpeedRadS < 0.0 ||
            (hasTimestamp_ && in.timestampMs < lastTimestampMs_)) {
            // A disconnected controller can report a synthetic button-up.
            // Only a valid release may rearm a cancelled or held zoom.
            out.releasedBySafety = active_;
            latchedOut_ = latchedOut_ || active_ || in.holdPressed;
            active_ = false;
            hasTimestamp_ = false;
            return out;
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;

        if (!in.holdPressed) {
            latchedOut_ = false;
            active_ = false;
            return out;
        }
        if (latchedOut_) {
            return out; // Require explicit release + re-press after a safety cancel.
        }
        if (in.headAngularSpeedRadS > kMaxHeadSpeedRadS) {
            out.releasedBySafety = active_;
            active_ = false;
            latchedOut_ = true;
            return out;
        }
        if (!active_) {
            active_ = true;
            startedMs_ = in.timestampMs;
        } else if (in.timestampMs - startedMs_ >= kMaxHoldMs) {
            out.releasedBySafety = true;
            active_ = false;
            latchedOut_ = true;
            return out;
        }

        const double z = std::isfinite(in.requestedZoom)
            ? std::clamp(in.requestedZoom, kMinZoom, kMaxZoom)
            : 1.5;
        out.zoom = z;
        out.active = true;
        return out;
    }

    bool IsActive() const noexcept { return active_; }

private:
    bool active_ = false;
    uint64_t startedMs_ = 0;
    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    bool latchedOut_ = false;
};

struct ReadingLockInput {
    bool enabled = false;
    bool flatReadingMode = false;      // Explicit Desktop/Cinema reading profile only.
    bool trackingValid = false;
    double deltaAngleDeg = 0.0;        // Smallest angular delta from anchor pose.
    double angularSpeedDegS = 0.0;
};

struct ReadingLockDecision {
    bool holdAnchor = false;           // True only while micro-jitter stays inside deadzone.
    double damping = 0.0;              // [0, 1] extra smoothing hint when not fully held.
};

class ReadingLockPolicy {
public:
    static constexpr double kDeadzoneDeg = 0.6;
    static constexpr double kReleaseDeg = 1.8;
    static constexpr double kMaxHoldSpeedDegS = 6.0;

    void Reset() noexcept { locked_ = false; }

    ReadingLockDecision Evaluate(const ReadingLockInput& in) noexcept {
        ReadingLockDecision out{};
        if (!in.enabled || !in.flatReadingMode || !in.trackingValid ||
            !std::isfinite(in.deltaAngleDeg) || !std::isfinite(in.angularSpeedDegS) ||
            in.deltaAngleDeg < 0.0 || in.angularSpeedDegS < 0.0) {
            locked_ = false;
            return out;
        }
        if (in.angularSpeedDegS > kMaxHoldSpeedDegS || in.deltaAngleDeg >= kReleaseDeg) {
            locked_ = false;
            return out;
        }
        if (in.deltaAngleDeg <= kDeadzoneDeg) {
            locked_ = true;
            out.holdAnchor = true;
            out.damping = 1.0;
            return out;
        }
        if (locked_) {
            const double t = (in.deltaAngleDeg - kDeadzoneDeg) / (kReleaseDeg - kDeadzoneDeg);
            out.holdAnchor = false;
            out.damping = std::clamp(1.0 - t, 0.0, 1.0);
        }
        return out;
    }

    bool IsLocked() const noexcept { return locked_; }

private:
    bool locked_ = false;
};

} // namespace vrfusion
