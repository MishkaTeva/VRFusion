// Keep test assertions active in optimized builds too.
#ifdef NDEBUG
#undef NDEBUG
#endif
#include "latency_alignment.h"
#include "kinect_tilt_mailbox.h"
#include <cassert>
#include <cmath>
#include <cstdio>

using namespace vrfusion;

int main() {
    KinectLatencyAligner aligner;

    // 1. Disabled returns exact unshifted position.
    {
        LatencyAlignInput in{};
        in.enabled = false;
        in.freshKinect = true;
        in.sampleTimeMs = 100;
        in.nowMs = 120;
        in.position = {1.0, 1.5, -0.5};
        in.velocityWorld = {1.0, 0.0, 0.0};
        const auto out = aligner.Align(in);
        assert(!out.compensated);
        assert(std::fabs(out.alignedPosition.x - 1.0) < 1e-12);
    }

    // 2. Normal lead compensates by bounded age with decay & attenuated residual velocity.
    {
        aligner.Reset();
        LatencyAlignInput in{};
        in.enabled = true;
        in.freshKinect = true;
        in.sampleTimeMs = 1000;
        in.nowMs = 1030;
        in.position = {0.0, 1.6, 0.0};
        in.velocityWorld = {1.0, 0.0, 0.0};
        const auto out = aligner.Align(in);
        assert(out.compensated);
        assert(std::fabs(out.appliedLeadMs - 30.0) < 1e-9);
        assert(out.alignedPosition.x > 0.01 && out.alignedPosition.x < 0.03);
        // Anti-double-prediction: residual velocity must be strictly < raw velocity.
        assert(out.residualVelocityForOpenVr.x > 0.0 && out.residualVelocityForOpenVr.x < 1.0);
    }

    // 3. Age capped at maxLeadMs (35 ms) and stale (>100 ms) drops to uncompensated.
    {
        aligner.Reset();
        LatencyAlignInput in{};
        in.enabled = true;
        in.freshKinect = true;
        in.sampleTimeMs = 1000;
        in.nowMs = 1070;
        in.position = {0.0, 1.6, 0.0};
        in.velocityWorld = {1.0, 0.0, 0.0};
        const auto out = aligner.Align(in);
        assert(out.compensated);
        assert(std::fabs(out.appliedLeadMs - 35.0) < 1e-9);
        assert(out.residualVelocityForOpenVr.x == 0.0);

        in.nowMs = 1120;
        const auto stale = aligner.Align(in);
        assert(!stale.compensated);
        assert(stale.residualVelocityForOpenVr.x == 0.0);
    }

    // 4. Step-stop reversal cancels extrapolation immediately.
    {
        aligner.Reset();
        LatencyAlignInput in{};
        in.enabled = true;
        in.freshKinect = true;
        in.sampleTimeMs = 1000;
        in.nowMs = 1020;
        in.position = {0.0, 1.6, 0.0};
        in.velocityWorld = {1.5, 0.0, 0.0};
        assert(aligner.Align(in).compensated);

        in.velocityWorld = {-0.8, 0.0, 0.0};
        const auto rev = aligner.Align(in);
        assert(!rev.compensated);
        assert(rev.alignedPosition.x == 0.0);
        in.nowMs += 5;
        const auto repeated = aligner.Align(in);
        assert(!repeated.compensated && repeated.residualVelocityForOpenVr.x == 0.0);
        in.sampleTimeMs += 20;
        assert(aligner.Align(in).compensated);

        in.sampleTimeMs += 20;
        in.nowMs += 20;
        in.velocityWorld.x = 0.04;
        assert(!aligner.Align(in).compensated);
        in.nowMs += 1;
        assert(aligner.Align(in).residualVelocityForOpenVr.x == 0.0);
        in.velocityWorld.x = 1.0;
        in.sampleTimeMs -= 10;
        assert(!aligner.Align(in).compensated);
        assert(!aligner.Align(in).compensated);
        ++in.sampleTimeMs;
        assert(!aligner.Align(in).compensated); // still older than accepted high-water
        in.sampleTimeMs += 9;
        assert(!aligner.Align(in).compensated); // equal to retired high-water
        ++in.sampleTimeMs;
        assert(aligner.Align(in).compensated);
    }

    // A retired observation cannot become fresh again by time regression,
    // and one timestamp cannot silently acquire a new velocity/position.
    {
        aligner.Reset();
        LatencyAlignInput in{};
        in.enabled=true;in.freshKinect=true;
        in.sampleTimeMs=2000;in.nowMs=2030;
        in.position={0.0,1.6,0.0};in.velocityWorld={1.0,0.0,0.0};
        assert(aligner.Align(in).compensated);
        in.nowMs=2020;
        assert(!aligner.Align(in).compensated);
        in.nowMs=2031;
        assert(!aligner.Align(in).compensated);
        in.sampleTimeMs=2032;in.nowMs=2042;
        assert(aligner.Align(in).compensated);
        in.velocityWorld.x=1.1;
        assert(!aligner.Align(in).compensated);
        in.velocityWorld.x=1.0;
        assert(!aligner.Align(in).compensated);
        in.sampleTimeMs=2043;in.nowMs=2055;
        assert(aligner.Align(in).compensated);
        in.position.x=0.1;
        assert(!aligner.Align(in).compensated);
        in.sampleTimeMs=2056;in.nowMs=2067;
        assert(aligner.Align(in).compensated);
        in.nowMs=2200;
        assert(!aligner.Align(in).compensated);
        in.nowMs=2070;
        assert(!aligner.Align(in).compensated);
        in.sampleTimeMs=2201;in.nowMs=2210;
        assert(aligner.Align(in).compensated);
        in.sampleTimeMs=2220;in.nowMs=2215;
        assert(!aligner.Align(in).compensated);
        in.nowMs=2225;
        assert(!aligner.Align(in).compensated);
        in.sampleTimeMs=2230;in.nowMs=2240;
        assert(aligner.Align(in).compensated);
        aligner.Reset(); // explicit coordinate-owner boundary permits new timeline
        in.sampleTimeMs=1000;in.nowMs=1030;
        assert(aligner.Align(in).compensated);
    }

    // 5. Tilt moving / mapping changed / NaN reset safely.
    {
        aligner.Reset();
        LatencyAlignInput in{};
        in.enabled = true;
        in.freshKinect = true;
        in.tiltMoving = true;
        in.sampleTimeMs = 1000;
        in.nowMs = 1020;
        in.position = {0.0, 1.6, 0.0};
        in.velocityWorld = {1.0, 0.0, 0.0};
        assert(!aligner.Align(in).compensated);

        in.tiltMoving = false;
        in.velocityWorld.x = NAN;
        assert(!aligner.Align(in).compensated);
    }

    // 6. Authoritative mailbox receipt: a cached true boolean loses to
    // pending/active motion, and even a rapid same-angle cycle must retire
    // the old sample's generation after motion becomes stable again.
    {
        KinectTiltMailbox mailbox;
        const auto initial = mailbox.StableGeneration();
        assert(initial && *initial == 0);
        const bool staleStable = mailbox.MotionStable();
        assert(staleStable && mailbox.QueueManual(0));
        assert(!mailbox.StableGeneration()); // pending before dispatch
        const auto request = mailbox.Claim();
        assert(mailbox.BeginDispatch(request));
        assert(staleStable && !mailbox.StableGeneration()); // cached true would be wrong
        mailbox.Complete(request);
        const auto afterSameAngle = mailbox.StableGeneration();
        assert(afterSameAngle && afterSameAngle != initial);

        LatencyAlignInput in{};
        in.enabled = true;
        in.freshKinect = true;
        in.sampleTimeMs = 1000;
        in.nowMs = 1020;
        in.position = {0.0,1.6,0.0};
        in.velocityWorld = {1.0,0.0,0.0};
        aligner.Reset();
        in.tiltMoving = !initial || initial != mailbox.StableGeneration();
        auto out = aligner.Align(in);
        assert(!out.compensated && out.residualVelocityForOpenVr.x == 0.0);
        in.tiltMoving = !afterSameAngle || afterSameAngle != mailbox.StableGeneration();
        aligner.Reset(); // the production caller resets on a verified new generation
        assert(aligner.Align(in).compensated);

        assert(mailbox.QueueManual(0));
        const auto active = mailbox.Claim();
        assert(mailbox.BeginDispatch(active));
        mailbox.SetLocked(true); // lock cancels pending, not dispatched motion
        assert(!mailbox.StableGeneration());
        mailbox.SetLocked(false);
        assert(!mailbox.StableGeneration());
        assert(mailbox.QueueManual(0)); // new same-target generation in flight
        mailbox.Complete(active);
        assert(!mailbox.StableGeneration()); // old completion must not retire newer request
        const auto next = mailbox.Claim();
        assert(mailbox.BeginDispatch(next));
        mailbox.Complete(next);
        const auto latest = mailbox.StableGeneration();
        assert(latest && latest != afterSameAngle);
        mailbox.SetLocked(true); // cancellation creates a distinct epoch
        assert(mailbox.StableGeneration() != latest);
        // The idle hardware angle may change without a queued motor request.
        // Equal readings retain the epoch; changed real readings retire it.
        mailbox.SetLocked(false);
        std::atomic<long> angle{0};
        const auto idleBefore=mailbox.StableGeneration();
        const auto idleClaim=mailbox.Claim();
        assert(mailbox.PublishIdleAngle(idleClaim,angle,0));
        assert(mailbox.StableGeneration()==idleBefore);
        assert(mailbox.PublishIdleAngle(idleClaim,angle,5));
        assert(angle.load()==5 && mailbox.StableGeneration()!=idleBefore);
        assert(!mailbox.PublishIdleAngle(idleClaim,angle,0));
        const auto newIdle=mailbox.StableGeneration();
        assert(mailbox.PublishIdleAngle(mailbox.Claim(),angle,5));
        assert(mailbox.StableGeneration()==newIdle);
    }

    // Independent source/receipt high-water; zero, duplicates and clock
    // regression never become current by renewing only the other clock.
    {
        KinectAlignmentFrameFence frame;
        assert(!frame.Observe(0,100));
        assert(!frame.Observe(1000,100));
        assert(frame.Observe(1001,101));
        assert(!frame.Observe(1001,102));
        assert(!frame.Observe(1002,101));
        assert(!frame.Observe(1002,103));
        assert(!frame.Observe(999,104));
        assert(frame.Observe(1003,105));
        assert(!frame.Observe(1003,105));
        KinectAlignmentFrameFence newSensor;
        assert(newSensor.Observe(1,1));
    }

    // Independent image streams share the same strict source/receipt
    // chronology, but not the same fence. A newer receipt alone cannot
    // make a repeated SDK image current for radar or camera publication.
    {
        KinectSourceFrameFence depth, color;
        assert(depth.Observe(100,10));
        assert(color.Observe(10,10));
        assert(!depth.Observe(100,20));
        assert(color.Observe(11,20));
        assert(!depth.Observe(101,19));
        assert(!depth.Observe(101,21));
        assert(depth.Observe(102,22));
        assert(!color.Observe(0,21));
        assert(!color.Observe(12,21));
        assert(color.Observe(13,22));
    }

    std::printf("LATENCY_ALIGNMENT_PASS\n");
    return 0;
}
