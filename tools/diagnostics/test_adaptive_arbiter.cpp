#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cstdint>
#include <iostream>
#include "adaptive_arbiter.h"

int main() {
    using namespace vrfusion_diag;

    AdaptiveArbiter arb;

    // 1. All-unknown fails closed to Unknown / None.
    auto d = arb.Observe({});
    assert(d.bottleneck == Bottleneck::Unknown && d.action == ArbiterAction::None && !d.actionIssued);
    assert(d.preserveColorIntent && d.preserveUserCaps);

    // 2. Simultaneous VRAM High + Network Critical: must blame VRAM (SuggestLowerRenderScale),
    //    suppress network blame, and emit AT MOST ONE action within cooldown.
    ArbiterInput burst{};
    burst.timestampMs = 1000;
    burst.phoneThermal = ThermalState::Normal;
    burst.vram = VramState::High;
    burst.gpuRender = TriState::Ok;
    burst.encoder = TriState::Ok;
    burst.decoder = TriState::Ok;
    burst.network = TriState::Critical;
    burst.kinectSkeleton = TriState::Ok;
    d = arb.Observe(burst);
    assert(d.bottleneck == Bottleneck::VramPressure);
    assert(d.action == ArbiterAction::SuggestLowerRenderScale && d.actionIssued);
    assert(d.suppressNetworkBlame && d.preserveColorIntent && d.preserveUserCaps);

    // 3. Within cooldown (500ms later), even a Hot phone burst MUST NOT oscillate / stack another action.
    burst.timestampMs = 1500;
    burst.phoneThermal = ThermalState::Hot;
    d = arb.Observe(burst);
    assert(d.bottleneck == Bottleneck::PhoneThermal);
    assert(!d.actionIssued && d.action == ArbiterAction::SuggestLowerRenderScale &&
           d.recommendation == ArbiterAction::None);

    // 4. Critical thermal is safety-critical and bypasses cooldown immediately.
    burst.timestampMs = 1600;
    burst.phoneThermal = ThermalState::Critical;
    d = arb.Observe(burst);
    assert(d.bottleneck == Bottleneck::PhoneThermal);
    assert(d.action == ArbiterAction::PauseOrCoolPhone && d.actionIssued);

    // 5. GPT 133: recovery requires 4 consecutive ALL-healthy ticks AFTER cooldown (1600 + 3000 = 4600).
    ArbiterInput calm{};
    calm.phoneThermal = ThermalState::Normal;
    calm.vram = VramState::Normal;
    calm.gpuRender = TriState::Ok;
    calm.encoder = TriState::Ok;
    calm.decoder = TriState::Ok;
    calm.network = TriState::Ok;
    calm.kinectSkeleton = TriState::Ok;
    // Calm ticks BEFORE cooldown expires MUST NOT pre-count.
    for (uint64_t t : {2000ULL, 2500ULL, 3000ULL, 4000ULL}) {
        calm.timestampMs = t;
        d = arb.Observe(calm);
        assert(!d.actionIssued && d.action == ArbiterAction::PauseOrCoolPhone &&
               d.recommendation == ArbiterAction::None);
    }
    // Now 3 calm ticks AFTER 4600ms still hold PauseOrCoolPhone; 4th emits RelaxToUserDefaults!
    for (uint64_t t : {4600ULL, 5100ULL, 5600ULL}) {
        calm.timestampMs = t;
        d = arb.Observe(calm);
        assert(d.bottleneck == Bottleneck::None && !d.actionIssued && !d.suppressNetworkBlame);
    }
    calm.timestampMs = 6100;
    d = arb.Observe(calm);
    assert(d.action == ArbiterAction::RelaxToUserDefaults && d.actionIssued &&
           d.recommendation == ArbiterAction::RelaxToUserDefaults);

    // 6. GPT 133: transient all-Unknown sample MUST preserve cooldown window.
    AdaptiveArbiter cdArb;
    ArbiterInput vramHigh = calm;
    vramHigh.timestampMs = 1000;
    vramHigh.vram = VramState::High;
    d = cdArb.Observe(vramHigh);
    assert(d.action == ArbiterAction::SuggestLowerRenderScale && d.actionIssued);

    ArbiterInput allUnknown{};
    allUnknown.timestampMs = 1100;
    d = cdArb.Observe(allUnknown);
    assert(d.bottleneck == Bottleneck::Unknown && !d.actionIssued);
    assert(d.action == ArbiterAction::SuggestLowerRenderScale && d.recommendation == ArbiterAction::None);

    ArbiterInput encCrit = calm;
    encCrit.timestampMs = 1200;
    encCrit.encoder = TriState::Critical;
    d = cdArb.Observe(encCrit);
    assert(!d.actionIssued && d.action == ArbiterAction::SuggestLowerRenderScale &&
           d.recommendation == ArbiterAction::None); // cooldown preserved!
    encCrit.timestampMs = 4000;
    d = cdArb.Observe(encCrit);
    assert(d.actionIssued && d.action == ArbiterAction::ReduceEncoderBitrate);

    // 7. GPT 133: Hot thermal -> 4 network-only Ok (local Unknown) MUST NOT relax!
    AdaptiveArbiter missArb;
    ArbiterInput hot = calm;
    hot.timestampMs = 1000;
    hot.phoneThermal = ThermalState::Hot;
    assert(missArb.Observe(hot).action == ArbiterAction::LowerFpsTier);
    for (uint64_t t : {5000ULL, 6000ULL, 7000ULL, 8000ULL, 9000ULL}) {
        ArbiterInput netOnlyOk{};
        netOnlyOk.timestampMs = t;
        netOnlyOk.network = TriState::Ok;
        d = missArb.Observe(netOnlyOk);
        assert(!d.actionIssued && d.action == ArbiterAction::LowerFpsTier &&
               d.recommendation == ArbiterAction::None);
    }

    // 8. GPT 133: network Warn alone with local Unknown MUST NOT blindly reduce bitrate.
    AdaptiveArbiter blindNetArb;
    ArbiterInput blindNet{};
    blindNet.timestampMs = 1000;
    blindNet.network = TriState::Warn;
    d = blindNetArb.Observe(blindNet);
    assert(d.bottleneck == Bottleneck::Network);
    assert(d.action == ArbiterAction::None && !d.actionIssued);

    // 9. GPT 133: conflicting duplicate timestamp (network -> VRAM) returns immutable prior decision;
    //    explicit safety exception allows Critical thermal at the same timestamp.
    AdaptiveArbiter dupArb;
    ArbiterInput netOk = calm;
    netOk.timestampMs = 1000;
    netOk.network = TriState::Warn;
    d = dupArb.Observe(netOk);
    assert(d.bottleneck == Bottleneck::Network && d.action == ArbiterAction::ReduceEncoderBitrate);
    assert(d.actionIssued && !d.suppressNetworkBlame);

    ArbiterInput vramSameTs = calm;
    vramSameTs.timestampMs = 1000;
    vramSameTs.vram = VramState::High;
    d = dupArb.Observe(vramSameTs);
    // Exact immutable prior decision (no mixing suppressNetworkBlame=true with Network/ReduceEncoderBitrate!)
    assert(d.bottleneck == Bottleneck::Network && d.action == ArbiterAction::ReduceEncoderBitrate);
    assert(!d.actionIssued && !d.suppressNetworkBlame);

    ArbiterInput critSameTs = calm;
    critSameTs.timestampMs = 1000;
    critSameTs.phoneThermal = ThermalState::Critical;
    d = dupArb.Observe(critSameTs);
    assert(d.bottleneck == Bottleneck::PhoneThermal && d.action == ArbiterAction::PauseOrCoolPhone);
    assert(d.actionIssued && d.suppressNetworkBlame);

    // 10. Cool phone with unstable codec routes to CheckCodecStability (NOT PhoneThermal!).
    AdaptiveArbiter codecArb;
    ArbiterInput codecOnly = calm;
    codecOnly.timestampMs = 1000;
    codecOnly.phoneCodecUnstable = true;
    codecOnly.network = TriState::Warn;
    d = codecArb.Observe(codecOnly);
    assert(d.bottleneck == Bottleneck::Decoder);
    assert(d.action == ArbiterAction::CheckCodecStability && d.actionIssued);
    assert(d.suppressNetworkBlame);

    // 11. Kinect skeleton stall with active optional PiP sheds PiP first (G1 priority).
    AdaptiveArbiter g1Arb;
    ArbiterInput stall = calm;
    stall.timestampMs = 1000;
    stall.kinectSkeleton = TriState::Warn;
    stall.optionalPipActive = true;
    stall.network = TriState::Critical;
    d = g1Arb.Observe(stall);
    assert(d.bottleneck == Bottleneck::KinectSkeleton);
    assert(d.action == ArbiterAction::DisableOptionalCameraPip && d.actionIssued);
    assert(d.suppressNetworkBlame);

    // 12. Explicit Reset() clears cooldown and state for a fresh session.
    cdArb.Reset();
    assert(cdArb.LastAction() == ArbiterAction::None && cdArb.LastBottleneck() == Bottleneck::Unknown);

    // 13. One-second windows: current recommendation is independent of historical action.
    AdaptiveArbiter current;
    vramHigh.timestampMs = 1000;
    d = current.Observe(vramHigh);
    assert(d.actionIssued && d.recommendation == ArbiterAction::SuggestLowerRenderScale);
    vramHigh.timestampMs = 2000;
    d = current.Observe(vramHigh);
    assert(!d.actionIssued && d.recommendation == ArbiterAction::SuggestLowerRenderScale);
    allUnknown.timestampMs = 3000;
    d = current.Observe(allUnknown);
    assert(d.action == ArbiterAction::SuggestLowerRenderScale && d.recommendation == ArbiterAction::None);
    encCrit.timestampMs = 3999;
    d = current.Observe(encCrit);
    assert(d.bottleneck == Bottleneck::Encoder && !d.actionIssued && d.recommendation == ArbiterAction::None);
    encCrit.timestampMs = 4000;
    d = current.Observe(encCrit);
    assert(d.actionIssued && d.recommendation == ArbiterAction::ReduceEncoderBitrate);

    // 14. Rollback is stale evidence, not a fresh scope or cooldown bypass.
    AdaptiveArbiter rollback;
    vramHigh.timestampMs = 5000;
    assert(rollback.Observe(vramHigh).actionIssued);
    encCrit.timestampMs = 1000;
    d = rollback.Observe(encCrit);
    assert(d.bottleneck == Bottleneck::Unknown && d.action == ArbiterAction::SuggestLowerRenderScale &&
           d.recommendation == ArbiterAction::None && !d.actionIssued);
    burst.timestampMs = 2000; // even a stale critical sample cannot replace current evidence
    d = rollback.Observe(burst);
    assert(d.bottleneck == Bottleneck::Unknown && d.recommendation == ArbiterAction::None && !d.actionIssued);
    encCrit.timestampMs = 7999;
    d = rollback.Observe(encCrit);
    assert(!d.actionIssued && d.recommendation == ArbiterAction::None);
    encCrit.timestampMs = 8000;
    d = rollback.Observe(encCrit);
    assert(d.actionIssued && d.recommendation == ArbiterAction::ReduceEncoderBitrate);
    rollback.Reset();
    encCrit.timestampMs = 500;
    assert(rollback.Observe(encCrit).actionIssued);

    // 15. A current critical duplicate may restore advice, not re-issue old action.
    AdaptiveArbiter critical;
    burst.timestampMs = 1000;
    assert(critical.Observe(burst).actionIssued);
    allUnknown.timestampMs = 2000;
    assert(critical.Observe(allUnknown).recommendation == ArbiterAction::None);
    burst.timestampMs = 2000;
    d = critical.Observe(burst);
    assert(!d.actionIssued && d.recommendation == ArbiterAction::PauseOrCoolPhone);
    encCrit.timestampMs = 3999;
    assert(critical.Observe(encCrit).recommendation == ArbiterAction::None);
    encCrit.timestampMs = 4000;
    assert(critical.Observe(encCrit).actionIssued); // duplicate did not extend cooldown

    std::cout << "ADAPTIVE_ARBITER_PASS\n";
    return 0;
}
