#pragma once
#include <cstdint>

namespace vrfusion_diag {

// J6: Unified adaptive regulator arbiter (VRFUSION_IDEAS.md).
//
// Pure, advisory-only state machine with zero heap, zero OS/DXGI/network calls.
// Combines separate signals from B3 (phone thermal), T3 (VRAM pressure),
// F4 (render/GPU saturation), G1 (Kinect skeleton stall), encoder, decoder,
// and network into AT MOST ONE reversible recommendation per cooldown window.
//
// Explicit invariant priority (never violated):
//   1. Safety & user color/HDR intent (NEVER mutated by this arbiter)
//   2. Tracking/input freshness (Kinect skeleton over optional RGB/PiP)
//   3. Phone thermal / sustainable cadence (B3)
//   4. GPU / VRAM pressure (T3 / F4) before blaming Wi-Fi/TCP
//   5. Encoder / decoder stability
//   6. Network / transport bitrate (ONLY when all relevant local evidence is known healthy)
//   7. Optional RGB / PiP camera
//
// Guarantees:
//   - Transient all-Unknown telemetry preserves the active cooldown window (only
//     explicit Reset() represents a new session).
//   - Duplicate timestamps are immutable (exact prior decision, actionIssued=false,
//     no field mixing) EXCEPT safety-critical ThermalState::Critical.
//   - RelaxToUserDefaults requires kRecoverConsecutive (4) consecutive ALL-healthy
//     ticks AFTER the cooldown window has elapsed.
//   - Recommendation is current evidence only; action retains the issued history.
//     Out-of-order ticks are rejected without advancing or clearing cooldown.
//   - Microphone privacy: never touches or recommends enabling mic.

enum class TriState : uint8_t {
    Unknown = 0,
    Ok = 1,
    Warn = 2,
    Critical = 3,
};

enum class ThermalState : uint8_t {
    Unknown = 0,
    Normal = 1,
    Warm = 2,
    Hot = 3,
    Critical = 4,
};

enum class VramState : uint8_t {
    Unknown = 0,
    Normal = 1,
    Elevated = 2,
    High = 3,
    OverBudget = 4,
};

enum class Bottleneck : uint8_t {
    Unknown = 0,
    None = 1,
    PhoneThermal = 2,
    KinectSkeleton = 3,
    VramPressure = 4,
    GpuRender = 5,
    Encoder = 6,
    Decoder = 7,
    Network = 8,
};

enum class ArbiterAction : uint8_t {
    None = 0,
    PauseOrCoolPhone = 1,         // Critical phone thermal (B3)
    LowerFpsTier = 2,             // Hot phone thermal (B3)
    DisableOptionalCameraPip = 3, // Protect Kinect skeleton (G1)
    SuggestLowerRenderScale = 4,  // Reversible F4/T3 GPU or VRAM relief
    CheckCodecStability = 5,      // Non-thermal decoder/codec advisory (B3/F6)
    ReduceEncoderBitrate = 6,     // Confirmed network/encoder bottleneck
    RelaxToUserDefaults = 7,      // Sustained post-cooldown recovery back toward user caps
};

struct ArbiterInput {
    uint64_t timestampMs = 0;
    ThermalState phoneThermal = ThermalState::Unknown;
    bool phoneCodecUnstable = false;   // Separate from thermal level (B3 contract)
    VramState vram = VramState::Unknown;
    TriState gpuRender = TriState::Unknown;
    TriState encoder = TriState::Unknown;
    TriState decoder = TriState::Unknown;
    TriState network = TriState::Unknown;
    TriState kinectSkeleton = TriState::Unknown;
    bool optionalPipActive = false;
};

struct ArbiterDecision {
    Bottleneck bottleneck = Bottleneck::Unknown;
    ArbiterAction action = ArbiterAction::None; // Last issued action, historical only
    bool actionIssued = false;        // True ONLY on the single tick a new action fires
    bool suppressNetworkBlame = false;
    bool preserveColorIntent = true;  // Invariant: always true
    bool preserveUserCaps = true;     // Invariant: always true
    ArbiterAction recommendation = ArbiterAction::None; // Current eligible advice only
};

class AdaptiveArbiter {
public:
    static constexpr uint64_t kCooldownMs = 3'000;
    static constexpr uint64_t kMaxGapMs = 15'000;
    static constexpr uint32_t kRecoverConsecutive = 4;

    void Reset() noexcept {
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        hasLastActionTime_ = false;
        lastActionTimeMs_ = 0;
        recoverStreak_ = 0;
        lastAction_ = ArbiterAction::None;
        lastBottleneck_ = Bottleneck::Unknown;
        lastDecision_ = ArbiterDecision{};
    }

    ArbiterDecision Observe(const ArbiterInput& in) noexcept {
        ArbiterDecision out{};

        // Duplicate timestamp: immutable prior decision (no mixing of fields!),
        // with an explicit safety exception for Critical phone thermal.
        if (hasTimestamp_ && in.timestampMs == lastTimestampMs_) {
            if (in.phoneThermal == ThermalState::Critical
                && lastDecision_.recommendation != ArbiterAction::PauseOrCoolPhone) {
                const bool newAction = lastAction_ != ArbiterAction::PauseOrCoolPhone;
                lastAction_ = ArbiterAction::PauseOrCoolPhone;
                lastBottleneck_ = Bottleneck::PhoneThermal;
                if (newAction) {
                    lastActionTimeMs_ = in.timestampMs;
                    hasLastActionTime_ = true;
                }
                recoverStreak_ = 0;
                out.bottleneck = Bottleneck::PhoneThermal;
                out.action = ArbiterAction::PauseOrCoolPhone;
                out.actionIssued = newAction;
                out.recommendation = ArbiterAction::PauseOrCoolPhone;
                out.suppressNetworkBlame = true;
                lastDecision_ = out;
                lastDecision_.actionIssued = false;
                return out;
            }
            return lastDecision_;
        }

        // A regressed observation cannot establish current evidence. Preserve
        // the prior timestamp and action cooldown; only Reset() starts a new clock scope.
        if (hasTimestamp_ && in.timestampMs < lastTimestampMs_) {
            recoverStreak_ = 0;
            out.action = lastAction_;
            return out;
        }
        if (hasTimestamp_ && in.timestampMs - lastTimestampMs_ > kMaxGapMs) {
            recoverStreak_ = 0;
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;

        // Transient telemetry loss must NEVER clear an active cooldown window.
        // Callers must invoke Reset() explicitly on a real session boundary.
        if (!HasAnyKnownSignal(in)) {
            recoverStreak_ = 0;
            lastBottleneck_ = Bottleneck::Unknown;
            out.bottleneck = Bottleneck::Unknown;
            out.action = lastAction_;
            out.actionIssued = false;
            out.suppressNetworkBlame = false;
            lastDecision_ = out;
            return out;
        }

        out.suppressNetworkBlame = IsLocalBottleneck(in);

        const Bottleneck bottleneck = ClassifyBottleneck(in);
        const ArbiterAction desired = ChooseAction(in, bottleneck);
        out.bottleneck = bottleneck;

        const bool cooldownReady = !hasLastActionTime_
            || (in.timestampMs >= lastActionTimeMs_
                && (in.timestampMs - lastActionTimeMs_) >= kCooldownMs);

        // Count recovery ticks STRICTLY when cooldown has elapsed AND all relevant
        // local + network signals are explicitly known healthy (never Unknown).
        const bool allHealthy = AllRelevantLocalHealthy(in) && in.network == TriState::Ok;
        if (cooldownReady && allHealthy && bottleneck == Bottleneck::None
            && lastAction_ != ArbiterAction::None
            && lastAction_ != ArbiterAction::RelaxToUserDefaults) {
            ++recoverStreak_;
        } else {
            recoverStreak_ = 0;
        }

        // Critical phone thermal bypasses cooldown immediately for safety.
        const bool isSafetyCritical = (desired == ArbiterAction::PauseOrCoolPhone);

        if (desired != ArbiterAction::None) {
            if (desired != lastAction_ && (isSafetyCritical || cooldownReady)) {
                lastAction_ = desired;
                lastBottleneck_ = bottleneck;
                lastActionTimeMs_ = in.timestampMs;
                hasLastActionTime_ = true;
                recoverStreak_ = 0;
                out.action = desired;
                out.recommendation = desired;
                out.actionIssued = true;
                lastDecision_ = out;
                lastDecision_.actionIssued = false;
                return out;
            }
            lastBottleneck_ = bottleneck;
            out.action = lastAction_;
            // A historical action is not current advice if the bottleneck now
            // requests a different action still blocked by cooldown.
            if (desired == lastAction_) out.recommendation = desired;
            out.actionIssued = false;
            lastDecision_ = out;
            return out;
        }

        if (recoverStreak_ >= kRecoverConsecutive && cooldownReady) {
            lastAction_ = ArbiterAction::RelaxToUserDefaults;
            lastBottleneck_ = Bottleneck::None;
            lastActionTimeMs_ = in.timestampMs;
            hasLastActionTime_ = true;
            recoverStreak_ = 0;
            out.action = ArbiterAction::RelaxToUserDefaults;
            out.recommendation = ArbiterAction::RelaxToUserDefaults;
            out.actionIssued = true;
            lastDecision_ = out;
            lastDecision_.actionIssued = false;
            return out;
        }

        lastBottleneck_ = bottleneck;
        out.action = lastAction_;
        out.actionIssued = false;
        lastDecision_ = out;
        return out;
    }

    ArbiterAction LastAction() const noexcept { return lastAction_; }
    Bottleneck LastBottleneck() const noexcept { return lastBottleneck_; }

private:
    static bool HasAnyKnownSignal(const ArbiterInput& in) noexcept {
        return in.phoneThermal != ThermalState::Unknown
            || in.vram != VramState::Unknown
            || in.gpuRender != TriState::Unknown
            || in.encoder != TriState::Unknown
            || in.decoder != TriState::Unknown
            || in.network != TriState::Unknown
            || in.kinectSkeleton != TriState::Unknown
            || in.phoneCodecUnstable;
    }

    static bool AllRelevantLocalHealthy(const ArbiterInput& in) noexcept {
        return in.phoneThermal == ThermalState::Normal
            && !in.phoneCodecUnstable
            && in.vram == VramState::Normal
            && in.gpuRender == TriState::Ok
            && in.encoder == TriState::Ok
            && in.decoder == TriState::Ok
            && in.kinectSkeleton == TriState::Ok;
    }

    static bool IsLocalBottleneck(const ArbiterInput& in) noexcept {
        return in.phoneThermal == ThermalState::Warm
            || in.phoneThermal == ThermalState::Hot
            || in.phoneThermal == ThermalState::Critical
            || in.phoneCodecUnstable
            || in.vram == VramState::Elevated
            || in.vram == VramState::High
            || in.vram == VramState::OverBudget
            || in.gpuRender == TriState::Warn
            || in.gpuRender == TriState::Critical
            || in.encoder == TriState::Warn
            || in.encoder == TriState::Critical
            || in.decoder == TriState::Warn
            || in.decoder == TriState::Critical
            || in.kinectSkeleton == TriState::Warn
            || in.kinectSkeleton == TriState::Critical;
    }

    static Bottleneck ClassifyBottleneck(const ArbiterInput& in) noexcept {
        // Explicit priority: safety/thermal -> tracking freshness -> VRAM/GPU -> encoder -> decoder -> network.
        if (in.phoneThermal == ThermalState::Critical || in.phoneThermal == ThermalState::Hot) {
            return Bottleneck::PhoneThermal;
        }
        if (in.kinectSkeleton == TriState::Critical || in.kinectSkeleton == TriState::Warn) {
            return Bottleneck::KinectSkeleton;
        }
        if (in.vram == VramState::OverBudget || in.vram == VramState::High) {
            return Bottleneck::VramPressure;
        }
        if (in.gpuRender == TriState::Critical || in.gpuRender == TriState::Warn) {
            return Bottleneck::GpuRender;
        }
        if (in.phoneThermal == ThermalState::Warm) {
            return Bottleneck::PhoneThermal;
        }
        if (in.encoder == TriState::Critical || in.encoder == TriState::Warn) {
            return Bottleneck::Encoder;
        }
        if (in.phoneCodecUnstable || in.decoder == TriState::Critical || in.decoder == TriState::Warn) {
            return Bottleneck::Decoder;
        }
        if (in.vram == VramState::Elevated) {
            return Bottleneck::VramPressure;
        }
        if (in.network == TriState::Critical || in.network == TriState::Warn) {
            return Bottleneck::Network;
        }
        return Bottleneck::None;
    }

    static ArbiterAction ChooseAction(const ArbiterInput& in, Bottleneck b) noexcept {
        switch (b) {
            case Bottleneck::PhoneThermal:
                if (in.phoneThermal == ThermalState::Critical) return ArbiterAction::PauseOrCoolPhone;
                if (in.phoneThermal == ThermalState::Hot) return ArbiterAction::LowerFpsTier;
                // Warm: shed optional camera/PiP first before touching core encode/bitrate.
                return in.optionalPipActive ? ArbiterAction::DisableOptionalCameraPip
                                            : ArbiterAction::ReduceEncoderBitrate;
            case Bottleneck::KinectSkeleton:
                // Protect tracking freshness by shedding optional RGB/PiP first.
                return in.optionalPipActive ? ArbiterAction::DisableOptionalCameraPip
                                            : ArbiterAction::None;
            case Bottleneck::VramPressure:
                if (in.vram == VramState::High || in.vram == VramState::OverBudget) {
                    return ArbiterAction::SuggestLowerRenderScale;
                }
                // Elevated VRAM alone suppresses network blame without forcing scale down.
                return ArbiterAction::None;
            case Bottleneck::GpuRender:
                return ArbiterAction::SuggestLowerRenderScale;
            case Bottleneck::Encoder:
                return ArbiterAction::ReduceEncoderBitrate;
            case Bottleneck::Decoder:
                return ArbiterAction::CheckCodecStability;
            case Bottleneck::Network:
                // Only recommend bitrate cut when ALL relevant local signals are known healthy.
                return (!IsLocalBottleneck(in) && AllRelevantLocalHealthy(in))
                    ? ArbiterAction::ReduceEncoderBitrate
                    : ArbiterAction::None;
            default:
                return ArbiterAction::None;
        }
    }

    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    bool hasLastActionTime_ = false;
    uint64_t lastActionTimeMs_ = 0;
    uint32_t recoverStreak_ = 0;
    ArbiterAction lastAction_ = ArbiterAction::None;
    Bottleneck lastBottleneck_ = Bottleneck::Unknown;
    ArbiterDecision lastDecision_{};
};

} // namespace vrfusion_diag
