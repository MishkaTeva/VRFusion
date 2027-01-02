#ifdef NDEBUG
#undef NDEBUG
#endif
#include "torso_confidence_guard.h"
#include <cassert>
#include <cmath>
#include <cstdint>
#include <limits>

using namespace vrfusion_fbt;

namespace {

TorsoConfidenceInput MakeCleanInput(uint64_t t, float spineLen = 0.25f) {
    TorsoConfidenceInput in{};
    in.enabled = true;
    in.frameFresh = true;
    in.roomStable = true;
    in.floorValid = true;
    in.tiltStable = true;
    in.seated = false;
    in.freezeActive = false;
    in.mirror = false;
    in.swapped = false;
    in.trackingId = 7;
    in.lossEpoch = 1;
    in.tiltGeneration = 1;
    in.timestampMs = t;
    in.floorY = 0.0;
    in.rawHip = {0.0f, 0.90f, 2.00f};
    in.rawSpine = {0.0f, 0.90f + spineLen, 2.00f};
    in.hipKind = JointTrackKind::Tracked;
    in.spineKind = JointTrackKind::Tracked;
    in.waistPos = in.rawHip;
    in.chestPos = in.rawSpine;
    in.waistKind = JointTrackKind::Tracked;
    in.chestKind = JointTrackKind::Tracked;
    return in;
}

void Calibrate(TorsoConfidenceGuard& g, uint64_t& t, float spineLen = 0.25f) {
    for (std::size_t i = 0; i < TorsoConfidenceGuard::kSpineSamples; ++i) {
        const auto o = g.Update(MakeCleanInput(t, spineLen));
        assert(o.valid && !o.duplicate);
        assert(o.waist.apply && o.chest.apply);
        assert(o.waist.decision.isMeasured && !o.waist.decision.isSynthetic);
        assert(o.chest.decision.isMeasured && !o.chest.decision.isSynthetic);
        t += 33;
    }
    assert(g.IsSpineCalibrated());
    assert(std::fabs(g.SpineLengthM() - static_cast<double>(spineLen)) < 1e-4);
}

} // namespace

int main() {
    const float nan = std::numeric_limits<float>::quiet_NaN();
    const float inf = std::numeric_limits<float>::infinity();

    // Malformed raw anchors may still have TRACKED flags and finite smoothed
    // candidates. Neither torso pose may be measured before calibration, nor
    // may malformed receipts extend a real pose's original hold deadline.
    for (bool corruptHip : {false, true}) {
        for (float corrupt : {nan, inf, -inf}) {
            TorsoConfidenceGuard g;
            auto bad = MakeCleanInput(100);
            (corruptHip ? bad.rawHip : bad.rawSpine).z = corrupt;
            auto neverMeasured = g.Update(bad);
            assert(neverMeasured.valid && !neverMeasured.spineCalibrated);
            assert(neverMeasured.waist.decision.state == JointState::Lost && !neverMeasured.waist.decision.isMeasured);
            assert(neverMeasured.chest.decision.state == JointState::Lost && !neverMeasured.chest.decision.isMeasured);
            auto first = g.Update(MakeCleanInput(133));
            assert(first.waist.decision.isMeasured && first.chest.decision.isMeasured && !first.spineCalibrated);
            for (uint64_t t : {166ULL, 483ULL, 484ULL}) {
                bad.timestampMs = t;
                auto o = g.Update(bad);
                const auto expected = t <= 483 ? JointState::Held : JointState::Lost;
                assert(o.waist.decision.state == expected && !o.waist.decision.isMeasured);
                assert(o.chest.decision.state == expected && !o.chest.decision.isMeasured);
                assert(!o.waist.decision.boneRatioVerified && !o.chest.decision.boneRatioVerified);
                assert(!o.spineCalibrated);
            }
        }
    }

    // A malformed duplicate cannot contribute to or preserve a consecutive
    // uncommitted calibration run, even though no pose is re-published.
    {
        TorsoConfidenceGuard g;
        uint64_t t = 500;
        for (std::size_t i = 0; i < TorsoConfidenceGuard::kSpineSamples - 1; ++i) {
            assert(!g.Update(MakeCleanInput(t)).spineCalibrated);
            t += 33;
        }
        auto badDuplicate = MakeCleanInput(t - 33);
        badDuplicate.rawHip.x = nan;
        auto d = g.Update(badDuplicate);
        assert(d.duplicate && !d.waist.apply && !d.chest.apply);
        assert(!g.Update(MakeCleanInput(t)).spineCalibrated);
    }

    // 1. Default OFF / invalid gates return valid=false and do not calibrate.
    {
        TorsoConfidenceGuard g;
        auto off = MakeCleanInput(100);
        off.enabled = false;
        assert(!g.Update(off).valid && !g.IsSpineCalibrated());
        auto stale = MakeCleanInput(133);
        stale.frameFresh = false;
        assert(!g.Update(stale).valid && !g.IsSpineCalibrated());
        auto noFloor = MakeCleanInput(166);
        noFloor.floorValid = false;
        assert(!g.Update(noFloor).valid && !g.IsSpineCalibrated());
        auto noTilt = MakeCleanInput(199);
        noTilt.tiltStable = false;
        assert(!g.Update(noTilt).valid && !g.IsSpineCalibrated());
        auto badFloorY = MakeCleanInput(232);
        badFloorY.floorY = nan;
        assert(!g.Update(badFloorY).valid && !g.IsSpineCalibrated());
    }

    // 2. Inferred / noisy / gapped / out-of-range samples never calibrate spine.
    {
        TorsoConfidenceGuard g;
        uint64_t t = 1000;
        for (int i = 0; i < 20; ++i) {
            auto infIn = MakeCleanInput(t);
            infIn.spineKind = JointTrackKind::Inferred;
            infIn.chestKind = JointTrackKind::Inferred;
            const auto o = g.Update(infIn);
            assert(o.valid && !g.IsSpineCalibrated());
            assert(!o.chest.decision.isMeasured);
            t += 33;
        }
        // High MAD oscillating lengths must reject calibration.
        for (int i = 0; i < 20; ++i) {
            const auto o = g.Update(MakeCleanInput(t, (i % 2 == 0) ? 0.18f : 0.34f));
            assert(o.valid && !g.IsSpineCalibrated());
            t += 33;
        }
        // Out-of-range length (0.04m < 0.08m, 0.70m > 0.55m) rejected.
        for (int i = 0; i < 20; ++i) {
            assert(!g.Update(MakeCleanInput(t, 0.04f)).spineCalibrated);
            t += 33;
        }
        for (int i = 0; i < 20; ++i) {
            assert(!g.Update(MakeCleanInput(t, 0.70f)).spineCalibrated);
            t += 33;
        }
        // Stale gap (>250ms) resets uncommitted calibration buffer.
        for (std::size_t i = 0; i < TorsoConfidenceGuard::kSpineSamples - 1; ++i) {
            assert(!g.Update(MakeCleanInput(t, 0.25f)).spineCalibrated);
            t += 33;
        }
        t += 260;
        assert(!g.Update(MakeCleanInput(t, 0.25f)).spineCalibrated);
    }

    // 3. Calibrated spine ratio rejects collapsed (<0.65) and stretched (>1.45) joints,
    //    holds last good pose up to 350ms as synthetic, then transitions to Lost.
    {
        TorsoConfidenceGuard g;
        uint64_t t = 5000;
        Calibrate(g, t, 0.25f);
        const uint64_t lastGoodMs = t - 33;

        // Collapsed ratio: 0.15 / 0.25 = 0.60 < 0.65.
        auto collapsed = MakeCleanInput(t, 0.15f);
        const auto co = g.Update(collapsed);
        assert(co.waist.decision.spikeRejected && co.chest.decision.spikeRejected);
        assert(co.waist.decision.state == JointState::Held && co.waist.decision.isSynthetic);
        assert(!co.waist.decision.isMeasured);
        assert(std::fabs(co.chest.decision.position.y - 1.15f) < 1e-5f);

        // Stretched ratio: 0.40 / 0.25 = 1.60 > 1.45.
        auto stretched = MakeCleanInput(lastGoodMs + 100, 0.40f);
        const auto so = g.Update(stretched);
        assert(so.waist.decision.spikeRejected && so.chest.decision.state == JointState::Held);
        assert(so.chest.decision.isSynthetic && !so.chest.decision.isMeasured);

        // Boundary 350ms still Held; 351ms becomes Lost.
        auto at350 = MakeCleanInput(lastGoodMs + 350, 0.40f);
        assert(g.Update(at350).waist.decision.state == JointState::Held);
        auto at351 = MakeCleanInput(lastGoodMs + 351, 0.40f);
        const auto lo = g.Update(at351);
        assert(lo.waist.decision.state == JointState::Lost && !lo.waist.decision.isMeasured);
    }

    // 4. Occlusion -> Held -> 4-frame Reacquiring blend toward fixed target -> Measured.
    {
        TorsoConfidenceGuard g;
        uint64_t t = 10000;
        Calibrate(g, t, 0.25f);

        auto occ = MakeCleanInput(t, 0.25f);
        occ.waistKind = JointTrackKind::Inferred;
        occ.chestKind = JointTrackKind::Inferred;
        occ.waistPos.x = 0.20f;
        const auto ho = g.Update(occ);
        assert(ho.waist.decision.state == JointState::Held && ho.waist.decision.isSynthetic);
        assert(std::fabs(ho.waist.decision.position.x) < 1e-5f);
        t += 33;

        // First clean tracked frame after Held enters Reacquiring (synthetic, NOT measured!).
        auto rec = MakeCleanInput(t, 0.25f);
        rec.rawHip.x = 0.20f;
        rec.rawSpine.x = 0.20f;
        rec.waistPos.x = 0.20f;
        rec.chestPos.x = 0.20f;
        const auto r1 = g.Update(rec);
        assert(r1.waist.decision.state == JointState::Reacquiring);
        assert(r1.waist.decision.isSynthetic && !r1.waist.decision.isMeasured);
        assert(r1.waist.decision.position.x > 0.0f && r1.waist.decision.position.x < 0.20f);
        t += 33; rec.timestampMs = t;
        const auto r2 = g.Update(rec);
        assert(r2.waist.decision.state == JointState::Reacquiring && r2.waist.decision.isSynthetic);
        t += 33; rec.timestampMs = t;
        const auto r3 = g.Update(rec);
        assert(r3.waist.decision.state == JointState::Reacquiring && r3.waist.decision.isSynthetic);
        t += 33; rec.timestampMs = t;
        const auto r4 = g.Update(rec);
        assert(r4.waist.decision.state == JointState::Measured && r4.waist.decision.isMeasured);
        assert(!r4.waist.decision.isSynthetic && r4.waist.decision.boneRatioVerified);
        assert(std::fabs(r4.waist.decision.position.x - 0.20f) < 1e-5f);
    }

    // 5. 3-frame relocation confirmation for jump > 0.45m; single glitch rejected.
    {
        TorsoConfidenceGuard g;
        uint64_t t = 15000;
        Calibrate(g, t, 0.25f);

        auto jump = MakeCleanInput(t, 0.25f);
        jump.rawHip.x = 0.80f; jump.rawSpine.x = 0.80f;
        jump.waistPos.x = 0.80f; jump.chestPos.x = 0.80f;
        const auto j1 = g.Update(jump);
        assert(j1.waist.decision.spikeRejected && j1.waist.decision.state == JointState::Held);
        t += 33; jump.timestampMs = t;
        const auto j2 = g.Update(jump);
        assert(j2.waist.decision.spikeRejected && j2.waist.decision.state == JointState::Held);
        t += 33; jump.timestampMs = t;
        const auto j3 = g.Update(jump);
        assert(j3.waist.decision.state == JointState::Reacquiring && j3.waist.decision.isSynthetic);
    }

    // 6. Duplicate timestamp ignored; NaN/Inf rejected; bypass resets only bypassed joint.
    {
        TorsoConfidenceGuard g;
        uint64_t t = 20000;
        Calibrate(g, t, 0.25f);
        const uint64_t dupMs = t - 33;
        const auto dup = g.Update(MakeCleanInput(dupMs, 0.25f));
        assert(dup.valid && dup.duplicate && !dup.waist.apply && !dup.chest.apply);

        auto nanIn = MakeCleanInput(t, 0.25f);
        nanIn.rawSpine.y = inf;
        nanIn.chestPos.y = nan;
        const auto no = g.Update(nanIn);
        assert(no.waist.decision.state == JointState::Held && !no.waist.decision.isMeasured);
        assert(no.chest.decision.state == JointState::Held && !no.chest.decision.isMeasured);

        // Waist bypass resets waist tracker so clearing bypass does not replay stale waist state.
        t += 33;
        auto bp = MakeCleanInput(t, 0.25f);
        bp.waistBypass = true;
        bp.waistPos.x = 5.0f;
        const auto bpo = g.Update(bp);
        assert(bpo.valid && bpo.waist.bypassed && !bpo.waist.apply && bpo.chest.apply);
        t += 33;
        auto postBp = MakeCleanInput(t, 0.25f);
        postBp.waistPos.x = 1.5f; // would have been >0.45m spike if old waist state survived
        postBp.rawHip.x = 1.5f; postBp.rawSpine.x = 1.5f; postBp.chestPos.x = 1.5f;
        const auto pbo = g.Update(postBp);
        assert(pbo.waist.decision.state == JointState::Measured && pbo.waist.decision.isMeasured);
        assert(std::fabs(pbo.waist.decision.position.x - 1.5f) < 1e-5f);
        // Chest was NOT bypassed, so its 1.5m jump IS spike-rejected!
        assert(pbo.chest.decision.spikeRejected && pbo.chest.decision.state == JointState::Held);
    }

    // 7. Context / lifecycle / clock resets clear both spine calibration and tracker states.
    {
        for (int kind = 0; kind < 9; ++kind) {
            TorsoConfidenceGuard g;
            uint64_t t = 30000;
            Calibrate(g, t, 0.25f);
            auto next = MakeCleanInput(t, 0.25f);
            switch (kind) {
                case 0: next.trackingId = 99; break;
                case 1: next.lossEpoch = 2; break;
                case 2: next.tiltGeneration = 2; break;
                case 3: next.mirror = true; break;
                case 4: next.swapped = true; break;
                case 5: next.floorY = 0.15; break;
                case 6: next.seated = true; break;
                case 7: next.freezeActive = true; break;
                case 8: next.timestampMs = t - 100; break;
            }
            const auto ro = g.Update(next);
            assert(!g.IsSpineCalibrated());
            if (kind >= 6) assert(!ro.valid);
            else assert(ro.valid && ro.waist.decision.isMeasured);
        }
    }

    // 8. #706: Duplicate timestamp processes per-joint bypass/reset and clears uncommitted calibration.
    {
        TorsoConfidenceGuard g;
        uint64_t t = 40000;
        Calibrate(g, t, 0.25f);
        const uint64_t dupMs = t - 33;
        auto dupBypass = MakeCleanInput(dupMs, 0.25f);
        dupBypass.waistBypass = true;
        const auto db = g.Update(dupBypass);
        assert(db.valid && db.duplicate);
        assert(db.waist.bypassed && !db.waist.apply);
        assert(!db.chest.bypassed && !db.chest.apply);

        // Waist tracker was reset on duplicate ms; chest tracker kept its prior anchor.
        auto next = MakeCleanInput(dupMs + 33, 0.25f);
        next.waistPos.x = 1.5f;
        next.chestPos.x = 1.5f;
        next.rawHip.x = 1.5f;
        next.rawSpine.x = 1.5f;
        const auto no = g.Update(next);
        assert(no.waist.decision.state == JointState::Measured && no.waist.decision.isMeasured);
        assert(no.chest.decision.spikeRejected && no.chest.decision.state == JointState::Held);

        // Duplicate bypass while collecting clears uncommitted calibration window.
        TorsoConfidenceGuard gCal;
        uint64_t tc = 50000;
        for (std::size_t i = 0; i < TorsoConfidenceGuard::kSpineSamples - 1; ++i) {
            assert(!gCal.Update(MakeCleanInput(tc, 0.25f)).spineCalibrated);
            tc += 33;
        }
        auto dupCal = MakeCleanInput(tc - 33, 0.25f);
        dupCal.chestBypass = true;
        const auto dc = gCal.Update(dupCal);
        assert(dc.valid && dc.duplicate && dc.chest.bypassed && !dc.waist.bypassed);
        assert(!gCal.Update(MakeCleanInput(tc, 0.25f)).spineCalibrated);
    }

    return 0;
}
