import shutil
import importlib.util
import json
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

CPP_HARNESS = r'''
#include <cassert>
#include <cstdint>
#include <iostream>
#include <string>
#include "imu_session.h"
#include "mirror_lifecycle.h"
#include "haptic_output.h"
#include "stream_policy.h"
#include "error_catalog.h"
#include "diagnostic_adapters.h"

int main() {
    using namespace vrfusion;
    using namespace vrfusion_native;

    const std::string ipA = "198.51.100.10";
    const std::string ipB = "198.51.100.11";
    const std::string nonceA = "0000000000000000000000000000000a";
    const std::string nonceB = "0000000000000000000000000000000b";
    const std::string nonceC = "0000000000000000000000000000000c";
    uint32_t rawA = 0, rawB = 0;
    assert(ParseImuSessionIp(ipA, rawA) && ParseImuSessionIp(ipB, rawB));

    // 1. connect -> active (non-neutral) -> graceful stop -> neutral/standby.
    ImuSession s;
    PhoneFrameGate gate;
    PhoneFrameCursor cursor;
    EpochPolicy ep;
    MotorOutput motor;
    uint16_t lastLeft = 0, lastRight = 0;
    int lastSlot = -99, sendCount = 0;
    auto sendMotor = [&](int slot, uint16_t l, uint16_t r) {
        lastSlot = slot; lastLeft = l; lastRight = r; ++sendCount; return true;
    };
    const auto t0 = PhoneFrameCursor::Clock::time_point{};
    // Drive real MotorOutput to non-neutral state on slot 0.
    motor.Update(0, 42000, 18000, sendMotor);
    assert(lastSlot == 0 && lastLeft == 42000 && lastRight == 18000 && sendCount == 1);

    bool changed = false;
    assert(s.Bind(ipA, nonceA, 1000, changed) && changed);
    s.accepted = 12;
    assert(s.Allows(rawA, 1100));
    const uint64_t sceneEpoch = gate.Epoch();
    ep.Commit(sceneEpoch);
    assert(!ep.NeedsIdr(sceneEpoch));
    // Verify DiscardEncoded() forces IDR on the SAME epoch (independent of epoch change).
    ep.DiscardEncoded();
    assert(ep.NeedsIdr(sceneEpoch));
    ep.Commit(sceneEpoch);
    assert(!ep.NeedsIdr(sceneEpoch));
    // Active scene frame accepted by PhoneFrameCursor on even epoch 2.
    assert(cursor.Select(sceneEpoch, sceneEpoch, sceneEpoch, 1, t0) == PhoneFrameCursor::Output::Frame);
    // Duplicate counter or stale frame epoch must wait.
    assert(cursor.Select(sceneEpoch, sceneEpoch, sceneEpoch, 1, t0) == PhoneFrameCursor::Output::Wait);
    assert(cursor.Select(sceneEpoch, sceneEpoch, sceneEpoch - 1, 2, t0) == PhoneFrameCursor::Output::Wait);

    assert(s.Unbind(nonceA, 1200));
    assert(!s.Bound() && !s.Allows(rawA, 1200));
    // Disconnect/stop resets hardware motor output to (0, 0).
    motor.Update(-1, 0, 0, sendMotor);
    assert(lastSlot == 0 && lastLeft == 0 && lastRight == 0 && sendCount == 2);

    assert(gate.Set(PhoneFrameGate::Reason::Presence, true));
    assert((gate.Epoch() & 1) == 1);
    // Standby forces PhoneFrameCursor to emit Black, then Wait within 100ms throttle window.
    assert(cursor.Select(gate.Epoch(), gate.Epoch(), sceneEpoch, 3, t0) == PhoneFrameCursor::Output::Black);
    assert(cursor.Select(gate.Epoch(), gate.Epoch(), sceneEpoch, 4, t0 + std::chrono::milliseconds(50)) == PhoneFrameCursor::Output::Wait);
    std::cout << "S1_STOP:bound=" << s.Bound() << ",gate=" << gate.Epoch()
              << ",idr=" << ep.NeedsIdr(gate.Epoch())
              << ",motor_zero=" << (lastLeft == 0 && lastRight == 0) << "\n";

    // 2. timeout/disconnect -> stay in odd standby while unbound -> reconnect with strictly new nonce.
    assert(!s.Bind(ipA, nonceA, 1500, changed)); // retired nonce must fail closed.
    assert(s.Bind(ipA, nonceB, 1500, changed) && changed);
    const uint64_t leftBefore = s.LeftMs(1500);
    assert(leftBefore == ImuSession::kTtlMs);
    // Exact TTL boundary: TTL-1 still live, TTL expires.
    assert(!s.Expire(1500 + ImuSession::kTtlMs - 1));
    assert(s.Bound());
    assert(s.Expire(1500 + ImuSession::kTtlMs));
    assert(!s.Bound());
    // Keep odd standby epoch while unbound: stale scene frames must NEVER be emitted.
    assert((gate.Epoch() & 1) == 1);
    assert(cursor.Select(gate.Epoch(), gate.Epoch(), sceneEpoch, 5, t0 + std::chrono::milliseconds(150)) == PhoneFrameCursor::Output::Black);
    assert(cursor.Select(gate.Epoch(), gate.Epoch(), sceneEpoch, 6, t0 + std::chrono::milliseconds(180)) == PhoneFrameCursor::Output::Wait);
    // Reconnect with fresh nonceC before lifting standby: readyEpoch still lags, so Black (not stale scene).
    assert(s.Bind(ipA, nonceC, 10000, changed) && changed);
    assert(gate.Set(PhoneFrameGate::Reason::Presence, false)); // even epoch 4
    const uint64_t reconnectEpoch = gate.Epoch();
    assert(cursor.Select(reconnectEpoch, sceneEpoch, sceneEpoch, 7, t0 + std::chrono::milliseconds(200)) == PhoneFrameCursor::Output::Black);
    // Once readyEpoch catches up to E, stale sceneEpoch stays Wait, first fresh frame emits Frame, duplicate emits Wait.
    assert(cursor.Select(reconnectEpoch, reconnectEpoch, sceneEpoch, 8, t0 + std::chrono::milliseconds(301)) == PhoneFrameCursor::Output::Wait);
    assert(cursor.Select(reconnectEpoch, reconnectEpoch, reconnectEpoch, 9, t0 + std::chrono::milliseconds(301)) == PhoneFrameCursor::Output::Frame);
    assert(cursor.Select(reconnectEpoch, reconnectEpoch, reconnectEpoch, 9, t0 + std::chrono::milliseconds(301)) == PhoneFrameCursor::Output::Wait);
    assert((reconnectEpoch & 1) == 0 && ep.NeedsIdr(reconnectEpoch));
    std::cout << "S2_TIMEOUT:bound=" << s.Bound() << ",gate=" << gate.Epoch()
              << ",code=" << DiagnosticSymbolChecked(static_cast<int64_t>(DiagnosticCode::LEASE_EXPIRED), kDiagnosticSchemaVersion) << "\n";

    // 3. foreign owner & stale stop/renew must not alter live owner or expiry.
    s.accepted = 7;
    const uint64_t expiryBefore = s.LeftMs(10100);
    assert(!s.Allows(rawB, 10100));
    assert(!s.Renew(nonceA, 10100));
    assert(!s.Unbind(nonceB, 10100)); // Stop A/B repeated after C owns session.
    assert(s.Bound() && s.Ip() == rawA && s.accepted == 7);
    assert(s.LeftMs(10100) == expiryBefore);
    std::cout << "S3_FOREIGN_STALE:bound=" << s.Bound() << ",accepted=" << s.accepted
              << ",left=" << s.LeftMs(10100)
              << ",code=" << DiagnosticSymbolChecked(static_cast<int64_t>(DiagnosticCode::FOREIGN_OWNER_DENIED), kDiagnosticSchemaVersion) << "\n";

    // 4. typed outcome -> I1 descriptor via production adapter header (Started is nullopt, NEVER UNKNOWN).
    static_assert(!MapMirrorStartResult(MirrorWorkerLifecycle::StartResult::Started).has_value());
    static_assert(MapMirrorStartResult(MirrorWorkerLifecycle::StartResult::AlreadyRunning) == DiagnosticCode::RESOURCE_BUSY);
    static_assert(MapMirrorStartResult(MirrorWorkerLifecycle::StartResult::Failed) == DiagnosticCode::OWNERSHIP_UNKNOWN);
    const auto busyCode = MapMirrorStartResult(MirrorWorkerLifecycle::StartResult::AlreadyRunning);
    assert(busyCode.has_value());
    const auto& busyEntry = LookupDiagnosticErrorChecked(
        static_cast<int64_t>(*busyCode),
        kDiagnosticSchemaVersion);
    assert(busyEntry.code == DiagnosticCode::RESOURCE_BUSY);
    assert(busyEntry.impact == DiagnosticCapabilityImpact::Unknown);
    assert(LookupDiagnosticErrorChecked(65636, kDiagnosticSchemaVersion).code == DiagnosticCode::UNKNOWN);
    assert(LookupDiagnosticErrorChecked(-1, kDiagnosticSchemaVersion).code == DiagnosticCode::UNKNOWN);
    assert(LookupDiagnosticErrorChecked(101, kDiagnosticSchemaVersion + 1).code == DiagnosticCode::UNKNOWN);
    std::cout << "S4_ERR:" << DiagnosticSymbolChecked(static_cast<int64_t>(DiagnosticCode::ACK_TIMEOUT), kDiagnosticSchemaVersion)
              << "," << DiagnosticSymbolChecked(static_cast<int64_t>(DiagnosticCode::LEASE_EXPIRED), kDiagnosticSchemaVersion)
              << "," << busyEntry.symbol
              << "," << DiagnosticSymbolChecked(65636, kDiagnosticSchemaVersion) << "\n";
    return 0;
}
'''

JAVA_HARNESS = r'''
package com.vrfusion.tracker;

import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

public class SmokeHarnessI4 {
    public static void main(String[] args) {
        final String tokA = "0000000000000000000000000000000a";
        final String tokB = "0000000000000000000000000000000b";
        final String tokM = "0000000000000000000000000000000c";

        long now = 1000L;
        PcTrackingLease lease = new PcTrackingLease();

        // 1. Stop A (lost ACK) -> Connect B -> repeat Stop A keeps B alive.
        assertEq(lease.claim(tokA, true, now), PcTrackingLease.Claim.OWNED, "claim A");
        now += 100L;
        assertEq(lease.release(tokA), PcTrackingLease.Status.STOPPED, "stop A");
        now += 50L;
        assertEq(lease.claim(tokB, true, now), PcTrackingLease.Claim.OWNED, "claim B");
        final long bDeadline = now + PcTrackingLease.TTL_MS;
        now += 50L;
        assertEq(lease.release(tokA), PcTrackingLease.Status.STALE, "stale stop A");
        final boolean bAliveAfterStaleStop = lease.liveOwner(tokB, now);
        assertEq(bAliveAfterStaleStop, true, "B stays live");

        // 1b. Exact PcTrackingLease.expire TTL boundary (TTL-1 still live, TTL expires).
        assertEq(lease.expire(bDeadline - 1L), false, "lease live at TTL-1");
        assertEq(lease.liveOwner(tokB, bDeadline - 1L), true, "owner live at TTL-1");
        assertEq(lease.expire(bDeadline), true, "lease expires at TTL");
        assertEq(lease.liveOwner(tokB, bDeadline), false, "owner cleared at TTL");
        assertEq(lease.renew(tokB, bDeadline), PcTrackingLease.Status.STALE, "expired owner renew is STALE");

        // 2. MANUAL survives PC STOP; different destination conflicts.
        lease.manualStart();
        assertEq(lease.claim(tokA, true, now), PcTrackingLease.Claim.MANUAL, "borrow manual");
        assertEq(lease.release(tokA), PcTrackingLease.Status.MANUAL, "manual survives stop");
        assertEq(lease.renew(tokA, now + 10L), PcTrackingLease.Status.MANUAL, "manual renew");
        assertEq(lease.claim(tokA, false, now + 20L), PcTrackingLease.Claim.CONFLICT, "foreign manual conflict");

        // 3. Independent AudioLease lifetime + StartOrder IPv6 scope sensitivity.
        PcTrackingLease.AudioLease audioLease = new PcTrackingLease.AudioLease(tokM, now);
        assertEq(audioLease.matches(tokA, now + 10L), false, "foreign audio token");
        assertEq(audioLease.renew(tokM, now + 20L), true, "audio renew");
        long audioExp = now + 20L + PcTrackingLease.TTL_MS;
        assertEq(audioLease.expire(audioExp), true, "audio expire");
        assertEq(audioLease.live(audioExp), false, "audio dead after expire");

        PcTrackingLease.StartOrder order = new PcTrackingLease.StartOrder();
        long startTicket = order.begin("[fe80::1%eth0]");
        assertEq(order.matchesPendingTarget("FE80::1%eth0"), true, "ipv6 hex lower");
        assertEq(order.matchesPendingTarget("fe80::1%ETH0"), false, "ipv6 scope case");
        assertEq(order.canBorrowManual(true), false, "pending blocks borrow");
        assertEq(order.finish(startTicket), true, "finish start order");
        assertEq(order.canBorrowManual(true), true, "settled allows borrow");

        // 4. AudioCapture intent revoked mid-start (BETWEEN allocate and activate!) + release + quarantine.
        AudioCapture.Intent intent = new AudioCapture.Intent();
        intent.setWanted(true);
        final long midStamp = intent.stamp();
        AtomicInteger midAllocated = new AtomicInteger();
        AtomicInteger midActivated = new AtomicInteger();
        AtomicInteger midStopped = new AtomicInteger();
        AtomicInteger midReleased = new AtomicInteger();
        AudioCapture<Object> midCapture = new AudioCapture<>(
                c -> midStopped.incrementAndGet(),
                c -> midReleased.incrementAndGet(),
                () -> { throw new AssertionError("clean release must not quarantine"); });
        Object midResult = midCapture.start(
                () -> intent.current(midStamp),
                () -> { midAllocated.incrementAndGet(); return new Object(); },
                c -> {
                    // Simulate user revoking mic opt-in while native initialize runs.
                    intent.setWanted(false);
                    intent.setWanted(true); // even re-enabling must NOT resurrect midStamp!
                    return true;
                },
                c -> { midActivated.incrementAndGet(); return true; });
        assertEq(midResult, null, "mid-start revoked capture returns null");
        assertEq(midAllocated.get(), 1, "allocated once");
        assertEq(midActivated.get(), 0, "must NOT activate after mid-start revoke");
        assertEq(midStopped.get(), 1, "must stop aborted allocation");
        assertEq(midReleased.get(), 1, "must release aborted allocation");
        assertEq(intent.current(midStamp), false, "old stamp revoked after toggle");

        // 4b. Release fault quarantines capture & OwnershipAttempt busy window times out.
        AtomicInteger uncertainHits = new AtomicInteger();
        AudioCapture<Object> capture = new AudioCapture<>(
                c -> {},
                c -> { throw new RuntimeException("simulated release fault"); },
                uncertainHits::incrementAndGet);
        Object aborted = capture.start(() -> true, Object::new, c -> true, c -> false);
        assertEq(aborted, null, "aborted capture returns null");
        assertEq(capture.uncertain(), true, "release fault quarantines capture");
        assertEq(uncertainHits.get(), 1, "uncertain callback once");
        Object blocked = capture.start(() -> true, Object::new, c -> true, c -> true);
        assertEq(blocked, null, "quarantined capture blocks restart");

        AtomicBoolean occupied = new AtomicBoolean(false);
        AudioCapture.OwnershipAttempt attempt = new AudioCapture.OwnershipAttempt();
        final long ownershipNow = now;
        AudioCapture.Ownership res = attempt.attempt(
                occupied, () -> true, () -> true, capture::uncertain, () -> ownershipNow);
        assertEq(res, AudioCapture.Ownership.UNAVAILABLE, "uncertain ownership unavailable");

        AtomicBoolean busyFlag = new AtomicBoolean(true);
        AudioCapture.OwnershipAttempt busyAttempt = new AudioCapture.OwnershipAttempt();
        assertEq(busyAttempt.attempt(busyFlag, () -> true, () -> true, () -> false, () -> 1000L),
                AudioCapture.Ownership.BUSY, "initial busy");
        assertEq(busyAttempt.attempt(busyFlag, () -> true, () -> true, () -> false,
                () -> 1000L + AudioCapture.OwnershipAttempt.BUSY_RETRY_MS),
                AudioCapture.Ownership.UNAVAILABLE, "busy retry exhausted");

        // 5. VideoSession RecenterRequest + PacketFlags + SensorEpoch stale rejection.
        VideoSession.RecenterRequest local = new VideoSession.RecenterRequest();
        VideoSession.RecenterRequest remote = new VideoSession.RecenterRequest();
        VideoSession.RecenterRequest.PacketFlags flags = new VideoSession.RecenterRequest.PacketFlags();
        VideoSession.RecenterRequest.SensorEpoch epoch = new VideoSession.RecenterRequest.SensorEpoch();
        epoch.start(10000L);
        long g1 = epoch.capture(10050L);
        long gOld = epoch.capture(9999L);
        assertEq(g1 != VideoSession.RecenterRequest.SensorEpoch.INVALID, true, "valid epoch");
        assertEq(gOld, VideoSession.RecenterRequest.SensorEpoch.INVALID, "pre-start rejected");
        assertEq(epoch.current(g1), true, "epoch current");

        local.request();
        remote.request();
        assertEq(VideoSession.RecenterRequest.prepare(local, remote, 1e-6f, false), null, "vertical stays pending");
        VideoSession.RecenterRequest.Attempt recAttempt =
                VideoSession.RecenterRequest.prepare(local, remote, 0.9f, false);
        if (recAttempt == null) throw new AssertionError("expected recenter attempt");
        float[] q = { 1f, 0f, 0f, 0f };
        assertEq(VideoSession.RecenterRequest.commitQuaternion(q, Float.NaN, 0f, 0f, 0f, recAttempt, flags),
                false, "invalid quat leaves state untouched");
        assertEq(flags.peek().flags(), (short) 0, "no burst before valid commit");
        assertEq(VideoSession.RecenterRequest.commitQuaternion(q, 2f, 0f, 0f, 0f, recAttempt, flags),
                true, "valid quat commits");
        assertEq(q[0], 1f, "normalized qw");
        VideoSession.RecenterRequest.PacketFlags.Ticket firstPulse=flags.peek();
        short firstFlag=firstPulse.flags();flags.sent(firstPulse);
        epoch.stop();
        flags.clear();
        assertEq(firstFlag, (short) 1, "burst flag emitted");
        assertEq(flags.peek().flags(), (short) 0, "burst cleared");
        assertEq(epoch.current(g1), false, "stopped epoch rejects stale callback");

        System.out.println("JAVA_I4:b_alive=" + bAliveAfterStaleStop
                + ",manual_ok=" + (lease.release(tokA) == PcTrackingLease.Status.MANUAL)
                + ",revoked=" + (!intent.current(midStamp))
                + ",mid_aborted=" + (midActivated.get() == 0 && midReleased.get() == 1)
                + ",uncertain=" + capture.uncertain()
                + ",flags_cleared=" + (flags.peek().flags() == 0)
                + ",stale_rejected=" + (!epoch.current(g1)));
    }

    static void assertEq(Object a, Object b, String msg) {
        if (!java.util.Objects.equals(a, b)) throw new AssertionError(msg + ": " + a + " != " + b);
    }
}
'''


class SmokeHarnessI4Tests(unittest.TestCase):
    def test_synthetic_pose_replay_metrics(self):
        spec=importlib.util.spec_from_file_location("pose_replay",ROOT/"tools/diagnostics/run_pose_replay.py")
        replay=importlib.util.module_from_spec(spec)
        spec.loader.exec_module(replay)
        if not replay.compiler():
            self.skipTest("C++17 compiler not on PATH")
        # run_replay itself runs the exact same temporary executable twice and
        # refuses any byte difference before returning one report.
        result=json.loads(replay.run_replay())
        self.assertEqual(result["scope"],"synthetic_pose_replay")
        self.assertEqual(result["schema"],1)
        self.assertEqual(result["sample_ms"],33)
        self.assertEqual(result["presentation_offset_ms"],16)
        self.assertEqual(result["stationary"]["samples"],120)
        for key in ("raw_rms_um","presented_rms_um","raw_jitter_rms_um","presented_jitter_rms_um"):
            self.assertIs(type(result["stationary"][key]),int)
            self.assertGreaterEqual(result["stationary"][key],0)
        self.assertGreater(result["stationary"]["raw_rms_um"],0)
        self.assertGreaterEqual(result["step_stop"]["peak_overshoot_um"],0)
        self.assertIsNotNone(result["step_stop"]["settled_after_ms"])
        dropout=result["leg_dropout"]
        self.assertGreater(dropout["held_valid_samples"],0)
        self.assertGreater(dropout["expired_samples"],0)
        self.assertEqual(dropout["held_valid_samples"]+dropout["expired_samples"],12)
        self.assertGreaterEqual(dropout["first_expiry_age_ms"],250)
        self.assertEqual(dropout["reacquire_velocity_um_per_s"],0)
        orientation=result["orientation"]
        stationary=orientation["stationary"]
        self.assertEqual(stationary["samples"],120)
        self.assertEqual(stationary["jitter_samples"],119)
        self.assertEqual(stationary["sign_flip_samples"],60)
        self.assertEqual(stationary["sign_max_difference_mdeg"],0)
        for key in ("raw_rms_mdeg","presented_rms_mdeg","raw_jitter_rms_mdeg","presented_jitter_rms_mdeg"):
            self.assertIs(type(stationary[key]),int)
            self.assertGreaterEqual(stationary[key],0)
            self.assertLessEqual(stationary[key],180000)
        # Raw synthetic noise is intentionally nonzero and bounded, not a sensor measurement.
        self.assertGreater(stationary["raw_rms_mdeg"],0)
        self.assertLessEqual(stationary["raw_rms_mdeg"],500)
        self.assertGreater(stationary["raw_jitter_rms_mdeg"],0)
        self.assertLessEqual(stationary["raw_jitter_rms_mdeg"],1000)
        ramp=orientation["ramp_stop"]
        self.assertEqual((ramp["ramp_samples"],ramp["stop_samples"]),(10,30))
        self.assertEqual(ramp["target_yaw_mdeg"],30000)
        self.assertEqual((ramp["settle_error_mdeg"],ramp["settle_delta_mdeg"]),(100,100))
        self.assertIs(type(ramp["peak_error_mdeg"]),int)
        self.assertGreaterEqual(ramp["peak_error_mdeg"],0)
        self.assertLessEqual(ramp["peak_error_mdeg"],180000)
        self.assertIs(type(ramp["settled_after_ms"]),int)
        self.assertGreaterEqual(ramp["settled_after_ms"],16)
        self.assertLessEqual(ramp["settled_after_ms"],29*33+16)
        self.assertEqual((ramp["settled_after_ms"]-16)%33,0)

    def test_cpp_helpers_deterministic(self):
        cxx = shutil.which("cl") or shutil.which("g++")
        if not cxx:
            self.skipTest("C++17 compiler not on PATH")
        with tempfile.TemporaryDirectory(prefix="vrfusion-i4-cpp-") as tmp:
            src = Path(tmp) / "i4_cpp.cpp"
            exe = Path(tmp) / ("i4_cpp.exe" if Path(cxx).name.lower().startswith("cl") else "i4_cpp")
            src.write_text(CPP_HARNESS, encoding="utf-8")
            inc_drv = ROOT / "driver_vrfusion" / "src"
            inc_ovr = ROOT / "driver_vrfusion" / "openvr"
            inc_nvc = ROOT / "tools" / "native_nvenc"
            if Path(cxx).name.lower().startswith("cl"):
                cmd = [cxx, "/nologo", "/W4", "/WX", "/O2", "/EHsc", "/std:c++17", "/utf-8",
                       "/external:W0", f"/external:I{inc_ovr}",
                       f"/I{inc_drv}", f"/I{inc_nvc}", str(src),
                       f"/Fo:{Path(tmp) / 'i4_cpp.obj'}", f"/Fe:{exe}"]
            else:
                cmd = [cxx, "-std=c++17", "-Wall", "-Wextra", "-Werror", "-O2",
                       "-isystem", str(inc_ovr),
                       f"-I{inc_drv}", f"-I{inc_nvc}", str(src), "-o", str(exe)]
            res = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=60)
            if res.returncode != 0:
                self.fail(f"C++ compile failed ({res.returncode}):\n{res.stdout}")
            run1 = subprocess.run([str(exe)], check=True, capture_output=True, text=True, timeout=15).stdout
            run2 = subprocess.run([str(exe)], check=True, capture_output=True, text=True, timeout=15).stdout
            self.assertEqual(run1, run2)
            self.assertIn("S1_STOP:bound=0,gate=3,idr=1,motor_zero=1", run1)
            self.assertIn("S2_TIMEOUT:bound=1,gate=4,code=LEASE_EXPIRED", run1)
            self.assertIn("S3_FOREIGN_STALE:bound=1,accepted=7,left=5900,code=FOREIGN_OWNER_DENIED", run1)
            self.assertIn("S4_ERR:ACK_TIMEOUT,LEASE_EXPIRED,RESOURCE_BUSY,UNKNOWN", run1)

    def test_java_helpers_deterministic(self):
        javac = shutil.which("javac")
        java = shutil.which("java")
        if not javac or not java:
            self.skipTest("JDK (javac/java) not on PATH")
        src_dir = ROOT / "app_src" / "com" / "vrfusion" / "tracker"
        java_sources = [
            src_dir / "PcTrackingLease.java",
            src_dir / "AudioCapture.java",
            src_dir / "VideoSession.java",
            src_dir / "CompanionRole.java",
            src_dir / "AnnexBReader.java",
            src_dir / "DolbyP81Config.java",
        ]
        with tempfile.TemporaryDirectory(prefix="vrfusion-i4-java-") as tmp:
            tmp_path = Path(tmp)
            harness_src = tmp_path / "SmokeHarnessI4.java"
            out_dir = tmp_path / "classes"
            out_dir.mkdir()
            harness_src.write_text(JAVA_HARNESS, encoding="utf-8")
            cmd = [javac, "--release", "8", "-Xlint:all", "-d", str(out_dir), str(harness_src)] + [
                str(p) for p in java_sources
            ]
            res = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=60)
            if res.returncode != 0:
                self.fail(f"Java compile failed ({res.returncode}):\n{res.stdout}")
            run1 = subprocess.run(
                [java, "-cp", str(out_dir), "com.vrfusion.tracker.SmokeHarnessI4"],
                check=True, capture_output=True, text=True, timeout=15,
            ).stdout
            run2 = subprocess.run(
                [java, "-cp", str(out_dir), "com.vrfusion.tracker.SmokeHarnessI4"],
                check=True, capture_output=True, text=True, timeout=15,
            ).stdout
            self.assertEqual(run1, run2)
            self.assertIn(
                "JAVA_I4:b_alive=true,manual_ok=true,revoked=true,mid_aborted=true,uncertain=true,flags_cleared=true,stale_rejected=true",
                run1,
            )


if __name__ == "__main__":
    unittest.main()
