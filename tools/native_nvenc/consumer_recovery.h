#pragma once
#include <cmath>
#include <cstdint>

namespace vrfusion_native {

// R8: Transactional consumer recovery & hot-bitrate policy (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/DXGI/NVENC/network deps.
// Explicitly separates:
//   - HotBitrateReconfigure : same codec/HDR/geometry/adapter/generation/epoch
//                             AND confirmed runtime reconfigure support.
//   - ConsumerRestartOnly   : consumer failed or needs new params without changing
//                             upstream compositor geometry/HDR/FBT ownership.
//   - FullSessionRestart    : codec, HDR, resolution, adapter LUID, or producer
//                             generation changed.
//   - RejectSilentDowngrade : refuses any transition that alters HDR/color intent
//                             implicitly or exceeds safe CBR bounds.
//
// Safety invariants:
//   - resetFbt is ALWAYS false for hot bitrate and consumer-only recovery.
//   - enableMic is ALWAYS false (recovery never arms microphone capture).

enum class VideoCodecKind : uint8_t { H264 = 0, Hevc = 1 };
enum class HdrModeKind : uint8_t { Off = 0, Sdr10 = 1, Hdr10 = 2, Hlg = 3, Hdr10Plus = 4, DoviP81 = 5 };

struct StreamProfile {
    VideoCodecKind codec = VideoCodecKind::Hevc;
    HdrModeKind hdr = HdrModeKind::Off;
    uint32_t width = 2160;
    uint32_t height = 1080;
    double fps = 120.0;
    uint32_t bitrateMbps = 50; // 0 = CONSTQP, else 5..150 CBR
    uint64_t adapterLuid = 0;
    uint64_t generation = 0;
    uint64_t epoch = 0;
};

enum class RecoveryAction : uint8_t {
    NoChange = 0,
    HotBitrateReconfigure = 1,
    ConsumerRestartOnly = 2,
    FullSessionRestart = 3,
    RejectInvalid = 4,
    RejectSilentHdrChange = 5,
};

struct RecoveryPlan {
    RecoveryAction action = RecoveryAction::RejectInvalid;
    bool requireForcedIdr = false;
    bool resetFbt = false;
    bool enableMic = false;
};

inline bool ValidStreamProfile(const StreamProfile& p) noexcept {
    if (p.codec != VideoCodecKind::H264 && p.codec != VideoCodecKind::Hevc) return false;
    if (p.hdr > HdrModeKind::DoviP81) return false;
    if (p.width == 0 || p.height == 0 || (p.width % 2) != 0 || (p.height % 2) != 0) return false;
    if (!std::isfinite(p.fps) || p.fps < 1.0 || p.fps > 120.0) return false;
    if (p.bitrateMbps != 0 && (p.bitrateMbps < 5 || p.bitrateMbps > 150)) return false;
    if (p.hdr != HdrModeKind::Off && p.codec != VideoCodecKind::Hevc) return false;
    if (p.hdr == HdrModeKind::DoviP81 && p.bitrateMbps == 0) return false;
    if (p.generation == 0 || p.epoch == 0) return false;
    return true;
}

inline RecoveryPlan PlanConsumerRecovery(const StreamProfile& current,
                                         const StreamProfile& requested,
                                         bool consumerHealthy,
                                         bool runtimeReconfigureSupported,
                                         bool explicitHdrChangeAllowed) noexcept {
    RecoveryPlan plan{};
    if (!ValidStreamProfile(current) || !ValidStreamProfile(requested)) {
        plan.action = RecoveryAction::RejectInvalid;
        return plan;
    }

    // Never silently downgrade or alter HDR / color intent during recovery.
    if (current.hdr != requested.hdr && !explicitHdrChangeAllowed) {
        plan.action = RecoveryAction::RejectSilentHdrChange;
        return plan;
    }

    const bool geometryChanged = (current.codec != requested.codec) ||
                                 (current.hdr != requested.hdr) ||
                                 (current.width != requested.width) ||
                                 (current.height != requested.height) ||
                                 (std::fabs(current.fps - requested.fps) > 1e-6) ||
                                 (current.adapterLuid != requested.adapterLuid) ||
                                 (current.generation != requested.generation);
    if (geometryChanged) {
        plan.action = RecoveryAction::FullSessionRestart;
        plan.requireForcedIdr = true;
        plan.resetFbt = true;
        return plan;
    }

    const bool bitrateChanged = (current.bitrateMbps != requested.bitrateMbps);
    if (!consumerHealthy) {
        plan.action = RecoveryAction::ConsumerRestartOnly;
        plan.requireForcedIdr = true;
        plan.resetFbt = false;
        return plan;
    }

    if (!bitrateChanged && current.epoch == requested.epoch) {
        plan.action = RecoveryAction::NoChange;
        plan.requireForcedIdr = false;
        plan.resetFbt = false;
        return plan;
    }

    // Switching CONSTQP <-> CBR changes rate-control mode: restart consumer cleanly.
    const bool rcModeChanged = (current.bitrateMbps == 0) != (requested.bitrateMbps == 0);
    if (runtimeReconfigureSupported && !rcModeChanged && current.epoch == requested.epoch) {
        plan.action = RecoveryAction::HotBitrateReconfigure;
        plan.requireForcedIdr = true;
        plan.resetFbt = false;
        return plan;
    }

    plan.action = RecoveryAction::ConsumerRestartOnly;
    plan.requireForcedIdr = true;
    plan.resetFbt = false;
    return plan;
}

} // namespace vrfusion_native
