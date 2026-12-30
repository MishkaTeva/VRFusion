#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cfloat>
#include <cmath>
#include <cstdint>
#include <iostream>
#include <limits>
#include "joint_confidence.h"
#include "kinect_joint_shadow.h"

static void TestSelectedRawJointShadow() {
    using namespace vrfusion;
    using namespace vrfusion_fbt;
    KinectJointShadow shadow;
    std::array<KinectShadowJoint,kShadowJoints> raw{};
    for(auto& joint:raw) joint={{0.1f,1.2f,2.f},JointTrackKind::Tracked};
    const auto unknown="JOINT_CONFIDENCE_V1:STATE=unknown;AGE_MS=99999;JOINTS=--------------------";
    const auto states=[&](){return std::string(shadow.Snapshot().states.begin(),shadow.Snapshot().states.end());};
    assert(shadow.Snapshot().Format(100,true,0,false)==unknown);
    assert(shadow.Observe(123,1,100,0,false,raw));
    assert(states()==std::string(20,'M'));
    assert(shadow.Snapshot().Format(249,true,0,false)=="JOINT_CONFIDENCE_V1:STATE=observed;AGE_MS=149;JOINTS=MMMMMMMMMMMMMMMMMMMM");
    assert(shadow.Snapshot().Format(250,true,0,false)==unknown);
    assert(shadow.Snapshot().Format(99,true,0,false)==unknown);
    assert(shadow.Snapshot().Format(101,false,0,false)==unknown);
    assert(shadow.Snapshot().Format(101,true,1,false)==unknown);
    assert(shadow.Snapshot().Format(101,true,std::nullopt,false)==unknown);
    assert(shadow.Snapshot().Format(101,true,0,true)==unknown);
    raw[3].kind=JointTrackKind::Inferred;raw[4].kind=JointTrackKind::NotTracked;
    assert(shadow.Observe(123,2,130,0,false,raw));
    assert(states()[3]=='H'&&states()[4]=='H'&&states()[2]=='M');
    raw[3].kind=JointTrackKind::Tracked;
    assert(shadow.Observe(123,3,160,0,false,raw));
    assert(states()[3]=='R'&&states()[4]=='H');
    assert(shadow.Observe(123,4,451,0,false,raw));
    assert(states()[4]=='L');
    // Foreign selection and sensor tilt/seated epochs must not inherit history.
    assert(shadow.Observe(124,5,480,0,false,raw));assert(states()[4]=='L'&&states()[3]=='M');
    assert(shadow.Observe(124,6,510,1,false,raw));assert(states()[3]=='M');
    assert(shadow.Observe(124,7,540,1,true,raw));assert(states()[3]=='M');
    // A duplicated SDK frame cannot advance fresh evidence even at a new receipt.
    assert(!shadow.Observe(124,7,570,1,true,raw));
    assert(shadow.Snapshot().Format(570,true,1,true)==unknown);
    assert(!shadow.Observe(124,6,600,1,true,raw));
    assert(!shadow.Observe(124,8,599,1,true,raw));
    assert(!shadow.Observe(124,8,630,1,true,raw));
    assert(shadow.Observe(124,9,660,1,true,raw));
    shadow.RetireAt(10,690);
    assert(!shadow.Observe(124,10,720,1,true,raw));
    assert(shadow.Observe(124,11,750,1,true,raw));
    shadow.Retire();
    assert(shadow.Snapshot().Format(751,true,1,true)==unknown);
    assert(!shadow.Observe(124,11,780,1,true,raw));
    assert(!shadow.Observe(124,12,810,std::nullopt,true,raw));
    assert(!shadow.Observe(124,12,840,1,true,raw));
    assert(shadow.Observe(124,13,870,1,true,raw));
}

int main() {
    TestSelectedRawJointShadow();
    using namespace vrfusion_fbt;

    JointConfidenceTracker jt;

    // 1. Initial invalid / NaN / NotTracked fails closed to Lost (never fabricated).
    const float nan = std::numeric_limits<float>::quiet_NaN();
    auto d = jt.Observe({100, {nan, 0.0f, 0.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Lost && !d.isMeasured && !d.isFresh && !d.isSynthetic && d.confidence == 0.0f);

    // 2. First valid Tracked sample with missing ratio -> Measured, isFresh=true, boneRatioVerified=false.
    d = jt.Observe({133, {0.1f, 1.2f, 2.0f}, JointTrackKind::Tracked, false, 0.0f});
    assert(d.state == JointState::Measured && d.isMeasured && d.isFresh && !d.boneRatioVerified && d.confidence == 1.0f);

    // 3. Duplicate timestamp returns immutable decision with isFresh=false!
    auto dup = jt.Observe({133, {9.0f, 9.0f, 9.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(dup.state == JointState::Measured && !dup.isFresh && std::fabs(dup.position.x - 0.1f) < 1e-6f);

    // 4. Exact hold boundary (kHoldMs = 350ms): inside -> Held; past kHoldMs -> Lost.
    d = jt.Observe({133 + JointConfidenceTracker::kHoldMs, {0.1f, 1.2f, 2.0f}, JointTrackKind::NotTracked, false, 0.0f});
    assert(d.state == JointState::Held && !d.isMeasured && !d.isFresh && d.isSynthetic);
    d = jt.Observe({133 + JointConfidenceTracker::kHoldMs + 1, {0.1f, 1.2f, 2.0f}, JointTrackKind::Inferred, false, 0.0f});
    assert(d.state == JointState::Lost && !d.isMeasured && !d.isFresh && !d.isSynthetic && d.confidence == 0.0f);

    // 5. Reacquiring blends smoothly across 4 frames against FIXED target (with verified ratio on commit).
    const Vec3f rePos{0.5f, 1.2f, 2.0f};
    d = jt.Observe({600, rePos, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Reacquiring && d.isSynthetic && !d.isMeasured && !d.isFresh);
    assert(d.position.x > 0.15f && d.position.x < 0.25f);
    assert(jt.Observe({633, rePos, JointTrackKind::Tracked, true, 1.0f}).state == JointState::Reacquiring);
    assert(jt.Observe({666, rePos, JointTrackKind::Tracked, true, 1.0f}).state == JointState::Reacquiring);
    d = jt.Observe({699, rePos, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Measured && d.isMeasured && d.isFresh && d.boneRatioVerified);
    assert(std::fabs(d.position.x - 0.5f) < 1e-6f);

    // 6. GPT 173: Lost / longGap MUST still enforce 3 coherent relocation confirmations!
    JointConfidenceTracker gapReloc;
    assert(gapReloc.Observe({100, {0.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f}).isMeasured);
    d = gapReloc.Observe({451, {100.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.spikeRejected && d.state == JointState::Lost && std::fabs(d.position.x - 0.0f) < 1e-6f);
    d = gapReloc.Observe({484, {100.05f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.spikeRejected && d.state == JointState::Lost);
    d = gapReloc.Observe({517, {100.02f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Reacquiring && d.isSynthetic && !d.spikeRejected);

    // 7. GPT 173: Sparse gap (> kMaxReacquireGapMs) during Reacquiring restarts blend (never commits early).
    d = gapReloc.Observe({800, {100.02f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Reacquiring && !d.isMeasured);
    d = gapReloc.Observe({833, {100.02f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Reacquiring && !d.isMeasured);
    d = gapReloc.Observe({866, {100.02f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Reacquiring && !d.isMeasured);
    d = gapReloc.Observe({899, {100.02f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Measured && d.isMeasured && d.isFresh);

    // 8. GPT 173: EXACT pairwise consistency <= 0.20m rejects (-0.19, +0.19, 0.0? No: -0.19 vs +0.19 is 0.38 > 0.20!).
    JointConfidenceTracker pairCheck;
    assert(pairCheck.Observe({100, {0.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f}).isMeasured);
    assert(pairCheck.Observe({133, {10.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f}).spikeRejected);
    // 10.19 is within 0.20 of 10.0, accepted as #2.
    assert(pairCheck.Observe({166, {10.19f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f}).spikeRejected);
    // 9.82 is within 0.20 of 10.0, BUT 0.37 > 0.20 from 10.19 -> MUST reject pairwise and reset streak!
    d = pairCheck.Observe({199, {9.82f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.spikeRejected && d.state == JointState::Held);

    // 8b. GPT 175: HandleSpike requires bounded adjacent candidate continuity (<= 100ms).
    JointConfidenceTracker spikeGap;
    assert(spikeGap.Observe({100, {0.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f}).isMeasured);
    assert(spikeGap.Observe({451, {100.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f}).spikeRejected);
    // 101ms gap resets candidate streak (does NOT count as #2).
    assert(spikeGap.Observe({552, {100.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f}).spikeRejected);
    // Exact 100ms gap counts as #2 (still rejected, waiting for #3).
    assert(spikeGap.Observe({652, {100.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f}).spikeRejected);
    // Exact 100ms gap counts as #3 -> enters Reacquiring!
    d = spikeGap.Observe({752, {100.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Reacquiring && d.isSynthetic && !d.spikeRejected);

    // 9. Backward timestamp resets AND rejects current observation as Lost.
    d = pairCheck.Observe({50, {0.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f});
    assert(d.state == JointState::Lost && !d.isMeasured && !d.isFresh && d.confidence == 0.0f);

    // 10. Bad limb-length ratio rejected.
    JointConfidenceTracker bone;
    assert(bone.Observe({100, {0.0f, 1.0f, 2.0f}, JointTrackKind::Tracked, true, 1.0f}).boneRatioVerified);
    d = bone.Observe({133, {0.0f, 1.05f, 2.0f}, JointTrackKind::Tracked, true, 1.90f});
    assert(d.spikeRejected && !d.isMeasured && !d.boneRatioVerified && d.state == JointState::Held);

    // 11. Extreme finite floats do not overflow Distance or LerpSafe.
    JointConfidenceTracker ext;
    const float big = FLT_MAX * 0.5f;
    assert(ext.Observe({100, {-big, 0.0f, 0.0f}, JointTrackKind::Tracked, false, 0.0f}).isMeasured);
    ext.Observe({133, {big, 0.0f, 0.0f}, JointTrackKind::Tracked, false, 0.0f});
    ext.Observe({166, {big, 0.0f, 0.0f}, JointTrackKind::Tracked, false, 0.0f});
    d = ext.Observe({199, {big, 0.0f, 0.0f}, JointTrackKind::Tracked, false, 0.0f});
    assert(std::isfinite(d.position.x) && std::isfinite(d.position.y) && std::isfinite(d.position.z));

    std::cout << "JOINT_CONFIDENCE_PASS\n";
    return 0;
}
