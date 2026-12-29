#include "consumer_recovery.h"

#undef NDEBUG
#include <cassert>
#include <iostream>
#include <limits>

int main() {
    using namespace vrfusion_native;

    const StreamProfile base{VideoCodecKind::Hevc, HdrModeKind::Hdr10, 2160, 1080, 120.0, 50, 0x1234, 10, 2};

    // 1. Identical healthy profile -> NoChange, never resets FBT or enables mic.
    {
        const auto p = PlanConsumerRecovery(base, base, true, true, false);
        assert(p.action == RecoveryAction::NoChange && !p.requireForcedIdr && !p.resetFbt && !p.enableMic);
    }

    // 2. CBR bitrate adjustment with runtime support -> HotBitrateReconfigure without resetting FBT.
    {
        auto req = base;
        req.bitrateMbps = 80;
        const auto p = PlanConsumerRecovery(base, req, true, true, false);
        assert(p.action == RecoveryAction::HotBitrateReconfigure && p.requireForcedIdr && !p.resetFbt && !p.enableMic);

        // Without runtime reconfigure support -> ConsumerRestartOnly (still preserves FBT!).
        const auto p2 = PlanConsumerRecovery(base, req, true, false, false);
        assert(p2.action == RecoveryAction::ConsumerRestartOnly && p2.requireForcedIdr && !p2.resetFbt && !p2.enableMic);
    }

    // 3. CONSTQP <-> CBR rate-control mode switch requires ConsumerRestartOnly (never hot reconfigure).
    {
        StreamProfile sdrBase = base;
        sdrBase.hdr = HdrModeKind::Off;
        auto req = sdrBase;
        req.bitrateMbps = 0;
        const auto p = PlanConsumerRecovery(sdrBase, req, true, true, false);
        assert(p.action == RecoveryAction::ConsumerRestartOnly && p.requireForcedIdr && !p.resetFbt && !p.enableMic);
    }

    // 4. Unhealthy consumer with identical upstream geometry -> ConsumerRestartOnly (FBT intact!).
    {
        const auto p = PlanConsumerRecovery(base, base, false, true, false);
        assert(p.action == RecoveryAction::ConsumerRestartOnly && p.requireForcedIdr && !p.resetFbt && !p.enableMic);
    }

    // 5. Implicit HDR downgrade MUST fail closed with RejectSilentHdrChange.
    {
        auto downgrade = base;
        downgrade.hdr = HdrModeKind::Off;
        const auto p = PlanConsumerRecovery(base, downgrade, false, true, false);
        assert(p.action == RecoveryAction::RejectSilentHdrChange && !p.enableMic);

        // Explicit user-authorized HDR change triggers FullSessionRestart.
        const auto pExp = PlanConsumerRecovery(base, downgrade, true, true, true);
        assert(pExp.action == RecoveryAction::FullSessionRestart && pExp.requireForcedIdr && pExp.resetFbt && !pExp.enableMic);
    }

    // 6. Codec / resolution / fps / adapter LUID / generation change -> FullSessionRestart.
    {
        auto diffRes = base; diffRes.width = 1920;
        assert(PlanConsumerRecovery(base, diffRes, true, true, false).action == RecoveryAction::FullSessionRestart);
        auto diffFps = base; diffFps.fps = 90.0;
        assert(PlanConsumerRecovery(base, diffFps, true, true, false).action == RecoveryAction::FullSessionRestart);
        auto diffLuid = base; diffLuid.adapterLuid = 0x5678;
        assert(PlanConsumerRecovery(base, diffLuid, true, true, false).action == RecoveryAction::FullSessionRestart);
        auto diffGen = base; diffGen.generation = 11;
        assert(PlanConsumerRecovery(base, diffGen, true, true, false).action == RecoveryAction::FullSessionRestart);
    }

    // 7. Invalid profiles rejected fail-closed (DOVI CONSTQP, HDR on H264, bad bitrate, NaN FPS).
    {
        auto badDovi = base; badDovi.hdr = HdrModeKind::DoviP81; badDovi.bitrateMbps = 0;
        assert(PlanConsumerRecovery(base, badDovi, true, true, true).action == RecoveryAction::RejectInvalid);
        auto badH264 = base; badH264.codec = VideoCodecKind::H264;
        assert(PlanConsumerRecovery(base, badH264, true, true, false).action == RecoveryAction::RejectInvalid);
        auto badRate = base; badRate.bitrateMbps = 4;
        assert(PlanConsumerRecovery(base, badRate, true, true, false).action == RecoveryAction::RejectInvalid);
        auto badFps = base; badFps.fps = std::numeric_limits<double>::quiet_NaN();
        assert(PlanConsumerRecovery(base, badFps, true, true, false).action == RecoveryAction::RejectInvalid);
    }

    // At either CBR limit a changed epoch must still rule out hot reconfiguration.
    for (const auto rate : {5u, 150u}) {
        auto next = base;
        next.bitrateMbps = rate;
        assert(PlanConsumerRecovery(base, next, true, true, false).action == RecoveryAction::HotBitrateReconfigure);
        ++next.epoch;
        const auto plan = PlanConsumerRecovery(base, next, true, true, false);
        assert(plan.action == RecoveryAction::ConsumerRestartOnly);
        assert(plan.requireForcedIdr && !plan.resetFbt && !plan.enableMic);
    }
    for (const auto rate : {4u, 151u}) {
        auto next = base;
        next.bitrateMbps = rate;
        assert(PlanConsumerRecovery(base, next, false, true, true).action == RecoveryAction::RejectInvalid);
    }

    // Unknown wire values must never authorize a restart, even with HDR opt-in.
    auto invalidCodec = base;
    invalidCodec.hdr = HdrModeKind::Off;
    invalidCodec.codec = static_cast<VideoCodecKind>(2);
    auto invalidHdr = base;
    invalidHdr.hdr = static_cast<HdrModeKind>(6);
    for (const auto& bad : {invalidCodec, invalidHdr}) {
        for (const auto& plan : {PlanConsumerRecovery(base, bad, true, true, true),
                                 PlanConsumerRecovery(bad, base, false, false, false)}) {
            assert(plan.action == RecoveryAction::RejectInvalid);
            assert(!plan.requireForcedIdr && !plan.resetFbt && !plan.enableMic);
        }
    }

    std::cout << "CONSUMER_RECOVERY_PASS\n";
    return 0;
}
