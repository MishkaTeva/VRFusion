#!/usr/bin/env python3
"""Exercise isolated production driver math without Windows, SteamVR or hardware."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

root = Path(__file__).resolve().parents[1]
src = (root / "driver_vrfusion/src/driver_vrfusion.cpp").read_text(encoding="utf-8")


def section(start, end):
    return src[src.index(start):src.index(end, src.index(start))]


phone = section("class PhoneFrameGate {", "class CVRFusionMirrorPresenter")
slerp = section("static vr::HmdQuaternion_t SlerpQuat(", "static std::string g_phoneSenderIp")
pose = section("struct PoseInterpolator {", "class CVRFusionHMD").replace(
    "std::chrono::steady_clock", "FixtureClock"
)
hmd = section("class CVRFusionHMD", "bool ReceiveImu(")
hmd = hmd[hmd.index("DriverPose_t GetPose() override"):].replace(" override", "")
presence = section("    void RefreshPhonePresence(uint64_t nowMs)", "    void UpdatePosition(float px")
flip = section("if (hmdHorizValid &&", "g_isFacingBack.store(s_isFacingBack);")
raw_fwd = section("// Raw Kinect upper-body forward before swap,", "g_isFacingBack.store(s_isFacingBack);")
yaw = section("if (g_autoYawDriftFix.load() &&", "// Helper: build full 3D orientation")
frozen_pose = section("static bool TryFrozenFbtPose(size_t index,vr::DriverPose_t& pose) {", "static bool SaveFbtProfileLocked")
pad_globals = section("static std::atomic<float> g_stickDeadzone", "static std::atomic<float> g_hapticStrength")
pad_globals += section("static std::atomic<int>  g_stickAxisMap", "static void ResetPadMapDefaults")
pad_input = section("    void UpdateFromXInput(", "    bool IsActivated() const")
pad_members = section("    std::mutex m_inputMutex;", "\n};")
pad_publish = section("static void PublishGamepadInputs(", "static void GamepadThread()")
tilt_mailbox = section("static void CompleteKinectTiltRequest(", "static void KinectElevationThread(")
display_protocol = section("static void ExpirePhoneImuSessionLocked(", "static void UdpReceiverThread()")

fixture = r'''
#include <atomic>
#include <cassert>
#include <chrono>
#include <cmath>
#include <limits>
#include <cstdint>
#include <mutex>
#include <thread>
#include "hmd_imu.h"
#include "imu_session.h"
#include "display_settings_command.h"
#include "fbt_calibration.h"
#include "floor_geometry.h"

enum { TrackingResult_Uninitialized = 1, TrackingResult_Running_OK = 200, TrackingResult_Running_OutOfRange = 201 };
enum { VREvent_TrackedDeviceUserInteractionStarted = 103, VREvent_TrackedDeviceUserInteractionEnded = 104,
       VREvent_EnterStandbyMode = 106, VREvent_LeaveStandbyMode = 107 };
constexpr uint32_t k_unTrackedDeviceIndexInvalid = 0xffffffffu;
struct VREvent_t { uint32_t eventType, trackedDeviceIndex; };

namespace vr {
struct HmdQuaternion_t { double w, x, y, z; };
struct DriverPose_t {
    double vecPosition[3], vecVelocity[3], vecAngularVelocity[3], poseTimeOffset;
    HmdQuaternion_t qRotation, qWorldFromDriverRotation, qDriverFromHeadRotation;
    bool poseIsValid, deviceIsConnected, shouldApplyHeadModel, willDriftInYaw;
    int result;
};
}
struct FixtureClock {
    using time_point = std::chrono::steady_clock::time_point;
    inline static time_point value{};
    static time_point now() { return value; }
    static void step(int milliseconds) { value += std::chrono::milliseconds(milliseconds); }
};
''' + phone + slerp + pose + r'''
static bool near(double actual, double expected, double tolerance = 0.0001) {
    return std::abs(actual - expected) < tolerance;
}

static std::uint64_t fixtureTickMs=1000;
static std::uint64_t GetTickCount64() { return fixtureTickMs; }
constexpr int FreezeMarker=42;
static std::atomic<bool> g_running{true};
static std::mutex g_fbtMutex;
static vrfusion::FbtFreeze g_fbtFreeze;
static std::atomic<bool> g_fbtFreezeActive{false};
static void SyncFbtFreezeActiveLocked() {
    g_fbtFreezeActive.store(g_fbtFreeze.status == vrfusion::FbtFreezeStatus::Frozen, std::memory_order_release);
}
static vrfusion::FbtProfile g_fbtProfile;
static vrfusion::FbtOffsets g_fbtOffsets;
''' + frozen_pose + r'''
static void testFrozenDriverEntryPoint() {
    using namespace vrfusion;
    g_fbtFreeze.status=FbtFreezeStatus::Frozen;g_fbtFreeze.renewedAt=1000;
    SyncFbtFreezeActiveLocked();
    FbtFrame body{};assert(BuildFbtFrame({1,0,0},{0,1,0},body));
    for(size_t i=0;i<8;i++){g_fbtFreeze.snapshot.joints[i]={0,.5f,float(i)};g_fbtFreeze.snapshot.proximal[i]={0,.7f,float(i)};g_fbtFreeze.snapshot.axes[i]=body;}
    for(size_t i=0;i<8;i++) {
        vr::DriverPose_t p{};
        p.vecVelocity[0]=FreezeMarker;p.vecAngularVelocity[1]=FreezeMarker;
        assert(TryFrozenFbtPose(i,p));assert(p.poseIsValid&&p.result==TrackingResult_Running_OK);
        assert(near(p.vecPosition[1],.5)&&near(p.vecPosition[2],double(i))&&p.vecVelocity[0]==0&&p.vecAngularVelocity[1]==0);
    }
    vr::DriverPose_t p{};g_fbtProfile[3]=50;g_fbtOffsets[3]={10,0,0};
    assert(TryFrozenFbtPose(3,p)&&near(p.vecPosition[0],.1)&&near(p.vecPosition[1],.6)&&near(p.vecPosition[2],3));
    assert(!TryFrozenFbtPose(8,p));
    g_fbtFreeze.snapshot.desktopValid=true;
    for(size_t i=0;i<3;i++)g_fbtFreeze.snapshot.desktop[i]={{float(i),1.5f,.2f},{.8,0,.6,0}};
    assert(!TryFrozenDesktopPose(0,p));assert(g_fbtFreeze.LockDesktop(1000));
    for(size_t i=0;i<3;i++){p.vecVelocity[0]=42;p.vecAngularVelocity[1]=42;assert(TryFrozenDesktopPose(i,p));assert(p.poseIsValid&&p.deviceIsConnected&&near(p.vecPosition[0],double(i))&&near(p.qRotation.y,.6)&&p.vecVelocity[0]==0&&p.vecAngularVelocity[1]==0);}
    assert(!TryFrozenDesktopPose(3,p));
    g_running=false;assert(!TryFrozenFbtPose(0,p));g_running=true;g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();
    assert(!TryFrozenFbtPose(0,p));assert(!TryFrozenDesktopPose(0,p));
}
static std::atomic<float> g_hmdYawCorrectionRad{0.0f}, g_neckOffsetMeters{0.0f};
struct FakeHmd {
    using DriverPose_t = vr::DriverPose_t;
    std::mutex m_mutex;
    struct {
        vrfusion::ImuSample sample;
        vrfusion::ImuPhase status = vrfusion::ImuPhase::Live;
        auto Phase(std::uint64_t) const { return status; }
        const auto &Last() const { return sample; }
    } m_imu;
    float m_px = 0.8f, m_py = 1.65f, m_pz = 1.2f;
''' + hmd + r'''
};

static void testHmdWorldAlignment() {
    FakeHmd h;
    h.m_imu.sample.gx = 2.0f;
    h.m_imu.sample.gy = 3.0f;
    h.m_imu.sample.gz = 4.0f;
    constexpr float halfPi = 1.57079632679f;
    for (float yaw : {0.0f, 0.0872664626f, halfPi, -halfPi}) {
        g_hmdYawCorrectionRad = yaw;
        g_neckOffsetMeters = 0.0f;
        auto p = h.GetPose();
        assert(p.qWorldFromDriverRotation.w == 1 && p.qWorldFromDriverRotation.y == 0);
        assert(p.vecPosition[0] == h.m_px && p.vecPosition[1] == h.m_py && p.vecPosition[2] == h.m_pz);
        assert(near(p.qRotation.w, std::cos(yaw / 2.0)) && near(p.qRotation.y, std::sin(yaw / 2.0)));
        assert(near(p.vecAngularVelocity[0], 2.0*std::cos(yaw) + 4.0*std::sin(yaw)));
        assert(near(p.vecAngularVelocity[2], 4.0*std::cos(yaw) - 2.0*std::sin(yaw)));
        assert(p.vecAngularVelocity[1] == 3.0);
        double mag = 0.0;
        bool live = false;
        const auto q = h.GetRawRotation(mag, live);
        assert(live && near(mag, std::sqrt(29.0)) && p.qRotation.y == q.y && p.qRotation.w == q.w);
        g_neckOffsetMeters = 0.09f;
        p = h.GetPose();
        assert(near(p.vecPosition[0], h.m_px - 0.09*std::sin(yaw)));
        assert(near(p.vecPosition[1], h.m_py + 0.03));
        assert(near(p.vecPosition[2], h.m_pz - 0.09*std::cos(yaw)));
    }
    // Non-commuting rotations: pitch first in phone space, then yaw into VR space.
    h.m_imu.sample.qw = h.m_imu.sample.qx = float(std::sqrt(0.5));
    g_hmdYawCorrectionRad = halfPi;
    auto mixed = h.GetPose();
    assert(near(mixed.vecPosition[0], h.m_px + 0.03));
    assert(near(mixed.vecPosition[1], h.m_py + 0.09));
    assert(near(mixed.vecPosition[2], h.m_pz));
    h.m_imu.status = vrfusion::ImuPhase::Held;
    auto p = h.GetPose();
    assert(p.poseIsValid && p.vecAngularVelocity[0] == 0 && p.vecAngularVelocity[2] == 0);
    h.m_imu.status = vrfusion::ImuPhase::Stale;
    p = h.GetPose();
    assert(!p.poseIsValid && p.deviceIsConnected && p.result == TrackingResult_Running_OutOfRange);
}

static void testKinectSilenceExpiresWithoutEmptyFrames() {
    constexpr uint64_t latest = 10000;
    assert(!KinectObservationFresh(0, latest, 1150));
    assert(!KinectObservationFresh(latest, latest - 1, 1150));
    assert(KinectObservationFresh(latest, latest + 249, 250));
    assert(!KinectObservationFresh(latest, latest + 250, 250));
    assert(KinectObservationFresh(latest, latest + 1149, 1150));
    assert(!KinectObservationFresh(latest, latest + 1150, 1150));
    // The next true observation restores readiness without any empty SDK frames.
    assert(KinectObservationFresh(latest + 3000, latest + 3001, 1150));
}

static void testPose() {
    PoseInterpolator p;
    vr::DriverPose_t output{};
    const vr::HmdQuaternion_t identity{1, 0, 0, 0};
    const vr::HmdQuaternion_t turn{0.707106781187, 0, 0.707106781187, 0};
    p.OnKinectSample(0, 1, 2, identity, false, true, 6);
    FixtureClock::step(8);
    p.OnKinectSample(1, 1, 2, identity, false, true, 6); // Too fast to be a new Kinect sample.
    p.FillPose(output);
    assert(near(output.vecPosition[0], 0));
    FixtureClock::step(25);
    p.OnKinectSample(0.033f, 1, 2, turn, false, true, 6);
    FixtureClock::step(8);
    p.FillPose(output);
    assert(near(output.vecVelocity[0], 0.55));
    assert(near(output.vecPosition[0], 0.033 + 0.55 * 0.008));
    assert(output.qRotation.y > 0.0 && output.qRotation.y < turn.y);
    FixtureClock::step(25);
    p.OnKinectSample(0.066f, 1, 2, turn, true, true, 6);
    p.FillPose(output);
    assert(near(output.vecVelocity[0], 0));
    FixtureClock::step(8);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 0.066)); // Inferred joint shouldn't continue old drift.
    FixtureClock::step(25);
    p.OnKinectSample(0.099f, 1, 2, turn, false, true, 6);
    FixtureClock::step(60);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 0.099 + 0.55 * 0.045));
    assert(near(output.vecVelocity[0], 0));
    p.OnKinectSample(10, 10, 10, turn, false, false, 6);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 0.099));
    p.OnKinectSample(1, 1, 2, identity, false, true, 6);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 1) && near(output.vecVelocity[0], 0));
    FixtureClock::step(251);
    p.OnKinectSample(3, 1, 2, identity, false, true, 6);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 3) && near(output.vecVelocity[0], 0));
    PoseInterpolator sp;
    sp.OnKinectSample(0, 1, 2, identity, false, true, 6);
    FixtureClock::step(33);
    sp.OnKinectSample(5.0f, 1, 2, identity, false, true, 6);
    sp.FillPose(output);
    assert(near(output.vecPosition[0], 0) && near(output.vecVelocity[0], 0));
    FixtureClock::step(33);
    sp.OnKinectSample(0.05f, 1, 2, identity, false, true, 6);
    sp.FillPose(output);
    assert(near(output.vecPosition[0], 0.05));
    FixtureClock::step(33);
    sp.OnKinectSample(5.0f, 1, 2, identity, false, true, 6);
    sp.FillPose(output);
    assert(near(output.vecPosition[0], 0.05));
    FixtureClock::step(33);
    sp.OnKinectSample(5.0f, 1, 2, identity, false, true, 6);
    sp.FillPose(output);
    assert(near(output.vecPosition[0], 0.05));
    FixtureClock::step(33);
    sp.OnKinectSample(5.0f, 1, 2, identity, false, true, 6);
    sp.FillPose(output);
    assert(near(output.vecPosition[0], 5.0) && near(output.vecVelocity[0], 0));
    PoseInterpolator rot;
    const vr::HmdQuaternion_t smallTurn{std::cos(0.1), 0, std::sin(0.1), 0};
    rot.OnKinectSample(0, 1, 2, identity, false, true, 6);
    FixtureClock::step(33);
    rot.OnKinectSample(0.03f, 1, 2, smallTurn, false, true, 6);
    rot.FillPose(output);
    const double expectedY0 = rot.currQuat.y;
    assert(near(output.qRotation.y, expectedY0));
    FixtureClock::step(10);
    rot.FillPose(output);
    assert(output.qRotation.y > expectedY0 && output.qRotation.y < 1.0);
}

struct FacingFixture {
    bool s_isFacingBack = false;
    int s_flipConfirmFrames = 0;
    bool step(float dot, bool valid = true, bool hmdLive = true) {
        const bool hmdHorizValid = valid;
        constexpr int NUI_SKELETON_POSITION_TRACKED = 1;
        const int st_lsh = 1, st_rsh = 1;
        struct Point { float x, y = 0, z = 0; };
        const Point lshoulder{-0.2f}, rshoulder{0.2f};
        const float rawShHorizLen = std::hypot(rshoulder.x - lshoulder.x, rshoulder.z - lshoulder.z);

        const float rawBodyFwdX = 0, rawBodyFwdZ = -1;
        const float hmdUnitX = std::sqrt(1.0f - dot * dot), hmdUnitZ = -dot;
''' + flip + r'''
        return s_isFacingBack;
    }
};

struct MirrorFacingFixture {
    bool s_isFacingBack = false;
    int s_flipConfirmFrames = 0;
    bool step(float lx, float lz, float rx, float rz, bool mirror, float hmdUnitX = 0.0f, float hmdUnitZ = -1.0f) {
        const auto floorBasis = vrfusion::KinectFloorBasis::FromPlane(nullptr);
        constexpr int NUI_SKELETON_POSITION_TRACKED = 1;
        const int st_lsh = 1, st_rsh = 1;
        struct Point { float x, y, z; };
        const Point lshoulder{lx, 1.4f, lz}, rshoulder{rx, 1.4f, rz};
        const Point lhip{lx * 0.6f, 0.9f, lz}, rhip{rx * 0.6f, 0.9f, rz};
        const bool hmdHorizValid = true, hmdLive = true;
        (void)mirror;
''' + raw_fwd + r'''
        return s_isFacingBack;
    }
};
static void testMirrorFacingAndHypot() {
    MirrorFacingFixture normal, mirrored, side;
    for (int i = 0; i < 10; ++i) {
        assert(!normal.step(-0.2f, 2.0f, 0.2f, 2.0f, false));
        assert(!mirrored.step(-0.2f, 2.0f, 0.2f, 2.0f, true));
    }
    // User turned 90 deg facing +X: camera dx==0, dz==0.40, must use hypot and trigger back-facing when HMD opposes.
    for (int i = 0; i < 5; ++i) assert(!side.step(0.0f, 1.8f, 0.0f, 2.2f, true, -1.0f, 0.0f));
    assert(side.step(0.0f, 1.8f, 0.0f, 2.2f, true, -1.0f, 0.0f));
}
static void testFlip() {
    FacingFixture f;
    for (int i = 0; i < 10; ++i) assert(!f.step(0));
    for (int i = 0; i < 5; ++i) assert(!f.step(-0.7f));
    assert(!f.step(-0.9f, false));
    for (int i = 0; i < 5; ++i) assert(!f.step(-0.7f));
    assert(f.step(-0.7f));
    for (int i = 0; i < 8; ++i) assert(f.step(0.1f));
    for (int i = 0; i < 5; ++i) assert(f.step(0.6f));
    assert(!f.step(0.6f));
}

static void testFacingNeedsFreshImu() {
    FacingFixture f;
    // The fallback direction can be geometrically valid before any phone sample.
    for (int i = 0; i < 10; ++i) assert(!f.step(-0.9f, true, false));
    assert(f.s_flipConfirmFrames == 0);

    for (int i = 0; i < 5; ++i) assert(!f.step(-0.7f));
    assert(f.s_flipConfirmFrames == 5);
    assert(!f.step(-0.9f, true, false));
    assert(f.s_flipConfirmFrames == 0);
    for (int i = 0; i < 5; ++i) assert(!f.step(-0.7f));
    assert(f.step(-0.7f)); // Six fresh observations after the gap.

    // Tracking loss must not undo the already confirmed left/right assignment.
    for (int i = 0; i < 10; ++i) assert(f.step(0.9f, true, false));
    for (int i = 0; i < 5; ++i) assert(f.step(0.6f));
    assert(f.s_flipConfirmFrames == 5);
    assert(f.step(0.9f, true, false));
    assert(f.s_flipConfirmFrames == 0);
    for (int i = 0; i < 5; ++i) assert(f.step(0.6f));
    assert(!f.step(0.6f)); // The original exit rule still needs six fresh observations.
}

float yawStep(float correction, float bYaw, float hYaw, float hmdGyroMag = 0,
              bool tracked = true, bool s_isFacingBack = false, bool enabled = true,
              bool hmdLive = true) {
    std::atomic<float> g_hmdYawCorrectionRad{correction};
    std::atomic<bool> g_autoYawDriftFix{enabled};
    constexpr int NUI_SKELETON_POSITION_TRACKED = 1;
    const int st_lsh = 1, st_rsh = 1, st_head = int(tracked);
    struct Point { float x, y = 0, z = 0; };
    const Point lshoulder{-0.2f}, rshoulder{0.2f};
    const float rawShHorizLen = std::hypot(rshoulder.x - lshoulder.x, rshoulder.z - lshoulder.z);
    const bool hmdHorizValid = true;
    const float hmdFwdY = 0;
    const float rawBodyFwdX = -std::sin(bYaw), rawBodyFwdZ = -std::cos(bYaw);
    hYaw += correction; // GetRawRotation() returns the world-corrected quaternion.
    const float hmdUnitX = -std::sin(hYaw), hmdUnitZ = -std::cos(hYaw);
''' + yaw + r'''
    return g_hmdYawCorrectionRad.load();
}
static void testYaw() {
    assert(yawStep(0, 0.15f, 0.0f) > 0);
    assert(near(yawStep(0.0, 0.3f, 0.0f), 0.0)); // Large intended turn shouldn't be corrected.
    assert(near(yawStep(0.0, 0.1f, 0.0f, 0.10f), 0.0));
    assert(near(yawStep(0.0, 0.1f, 0.0f, 0.0f, false), 0.0));
    assert(near(yawStep(0.0, 0.1f, 0.0f, 0.0f, true, true), 0.0));
    assert(near(yawStep(0.0, 0.1f, 0.0f, 0.0f, true, false, false), 0.0));
    // A held/stale phone sample cannot steer the HMD yaw correction.
    assert(near(yawStep(0.0, 0.1f, 0.0f, 0.0f, true, false, true, false), 0.0));
    assert(near(yawStep(0, 3.13f, -3.13f), (6.26f - 6.28318530f) * 0.004f));
    float correction = 0;
    for (int i = 0; i < 1000; ++i) correction = yawStep(correction, 0.12f, 0.0f);
    assert(correction > 0.117f && correction <= 0.120f);
    assert(near(yawStep(0.35f, 0.45f, 0.0f), 0.35f));
    assert(near(yawStep(-0.35f, -0.45f, 0.0f), -0.35f));
}
static void testPhoneSceneRate() {
    PhoneSceneRate rate;
    for (int i = 0; i < 50; ++i)
        assert(rate.Observe(100 + i * 20000, 2, true) < 0);
    assert(rate.Observe(1000100, 2, true) == 50000);
    assert(rate.Observe(1020100, 2, true) == 50000);
    assert(rate.Observe(1040100, 3, false) < 0); // standby or camera-only
    assert(rate.Observe(1060100, 4, true) < 0); // no old FPS after wake
    assert(rate.Observe(4000100, 4, true) < 0); // long interruption starts fresh
}

static void testPhoneCaptureAge() {
    assert(PhoneFrameCursor::CaptureAgeAtWrite(10000, 18500, 2, 2) == 8500);
    assert(PhoneFrameCursor::CaptureAgeAtWrite(18000, 18500, 4, 4) == 500);
    assert(PhoneFrameCursor::CaptureAgeAtWrite(0, 18500, 3, 3) == -1);
    assert(PhoneFrameCursor::CaptureAgeAtWrite(10000, 18500, 2, 3) == -1);
    assert(PhoneFrameCursor::CaptureAgeAtWrite(18400, 18000, 2, 2) == -1);
}


using VRInputComponentHandle_t = uint64_t;
constexpr auto k_ulInvalidInputComponentHandle = uint64_t(0);
struct FakeVRInput {
    unsigned writes=0; bool latest=true;
    float values[64]{};
    void UpdateBooleanComponent(VRInputComponentHandle_t handle, bool present, double){
        ++writes; latest=present; assert(handle<64); values[handle]=present?1.0f:0.0f;
    }
    void UpdateScalarComponent(VRInputComponentHandle_t handle,float value,double){
        ++writes; assert(handle<64); values[handle]=value;
    }
};
static FakeVRInput testInput;
static FakeVRInput* VRDriverInput(){return &testInput;}
struct FakePresenceHmd {
    bool m_activated=true,m_userPresent=true;
    VRInputComponentHandle_t m_hProximity=1;
    std::mutex m_mutex;
    PhoneStandbyActivity m_phoneActivity;
    struct {PhoneFrameGate gate;void SetPhoneStandby(PhoneFrameGate::Reason r,bool asleep){gate.Set(r,asleep);}} m_mirrorPresenter;
''' + presence + r'''
};
static void testPresenceEntry() {
    using Reason=PhoneFrameGate::Reason;using Output=PhoneFrameCursor::Output;
    FakePresenceHmd h;h.m_phoneActivity.Reset(100);
    PhoneFrameCursor cursor;auto& gate=h.m_mirrorPresenter.gate;
    const auto at=[](int ms){return PhoneFrameCursor::Clock::time_point{}+std::chrono::milliseconds(ms);};
    const auto epoch=gate.Epoch();
    assert(cursor.Select(epoch,epoch,epoch,1,at(0))==Output::Frame);
    h.RefreshPhonePresence(20099);assert(gate.Epoch()==epoch&&testInput.writes==0);
    h.RefreshPhonePresence(20100);assert(gate.Epoch()!=epoch&&(gate.Epoch()&1)&&testInput.writes==1&&!testInput.latest);
    assert(cursor.Select(gate.Epoch(),epoch,epoch,2,at(1))==Output::Black);
    const auto asleep=gate.Epoch();h.RefreshPhonePresence(20110);assert(gate.Epoch()==asleep&&testInput.writes==1);
    gate.Set(Reason::Runtime,true);gate.Set(Reason::Device,true);
    h.m_phoneActivity.Reset(20120);h.RefreshPhonePresence(20120); // local presence restored
    assert(testInput.latest&&testInput.writes==2&&gate.Epoch()==asleep);
    gate.Set(Reason::Runtime,false);assert(gate.Epoch()==asleep);
    gate.Set(Reason::Device,false);assert(!(gate.Epoch()&1));
    const auto awake=gate.Epoch();assert(cursor.Select(awake,epoch,epoch,3,at(2))==Output::Black);
    assert(cursor.Select(awake,awake,awake,4,at(3))==Output::Frame);
    h.m_hProximity=k_ulInvalidInputComponentHandle;
    h.RefreshPhonePresence(40120);assert(gate.Epoch()&1);assert(testInput.writes==2);
    h.m_phoneActivity.Reset(40130);h.RefreshPhonePresence(40130);assert(!(gate.Epoch()&1));
    h.m_activated=false;h.RefreshPhonePresence(60130);assert(!(gate.Epoch()&1));
}
using DWORD = uint32_t;
using WORD = uint16_t;
enum : WORD {
    XINPUT_GAMEPAD_DPAD_UP=0x0001, XINPUT_GAMEPAD_DPAD_DOWN=0x0002,
    XINPUT_GAMEPAD_DPAD_LEFT=0x0004, XINPUT_GAMEPAD_DPAD_RIGHT=0x0008,
    XINPUT_GAMEPAD_START=0x0010, XINPUT_GAMEPAD_BACK=0x0020,
    XINPUT_GAMEPAD_LEFT_THUMB=0x0040, XINPUT_GAMEPAD_RIGHT_THUMB=0x0080,
    XINPUT_GAMEPAD_LEFT_SHOULDER=0x0100, XINPUT_GAMEPAD_RIGHT_SHOULDER=0x0200,
    XINPUT_GAMEPAD_A=0x1000, XINPUT_GAMEPAD_B=0x2000, XINPUT_GAMEPAD_X=0x4000, XINPUT_GAMEPAD_Y=0x8000
};
struct XINPUT_STATE {
    DWORD dwPacketNumber=0;
    struct {
        WORD wButtons=0;
        uint8_t bLeftTrigger=0,bRightTrigger=0;
        int16_t sThumbLX=0,sThumbLY=0,sThumbRX=0,sThumbRY=0;
    } Gamepad;
};
''' + pad_globals + r'''
struct FakePadController {
    std::atomic<bool> m_activated{true};
    std::atomic<uint32_t> m_deviceId{1};
''' + pad_members + pad_input + r'''
    bool IsActivated() const { return m_activated; }
    explicit FakePadController(VRInputComponentHandle_t base) {
        for(auto* handle : {&m_trigger,&m_triggerTouch,&m_grip,&m_gripTouch,
            &m_btnA,&m_btnATouch,&m_btnB,&m_btnBTouch,&m_system,&m_systemTouch,
            &m_btnX,&m_btnXTouch,&m_btnY,&m_btnYTouch,
            &m_joyClick,&m_joyTouch,&m_joyLegacyClick,&m_joyLegacyTouch,
            &m_triggerAxis,&m_gripValue,&m_gripForce,&m_joyX,&m_joyY,&m_joyLegacyX,&m_joyLegacyY})
            *handle=base++;
    }
};
static FakePadController* g_ctrlLeft=nullptr;
static FakePadController* g_ctrlRight=nullptr;
''' + pad_publish + r'''
static void testPadInputSourceChanges() {
    FakePadController left(1), right(32);
    g_ctrlLeft=&left; g_ctrlRight=&right;
    XINPUT_STATE pressed{};
    pressed.dwPacketNumber=7;
    pressed.Gamepad.wButtons=0xffff;
    pressed.Gamepad.bLeftTrigger=pressed.Gamepad.bRightTrigger=255;
    pressed.Gamepad.sThumbLX=pressed.Gamepad.sThumbLY=pressed.Gamepad.sThumbRX=pressed.Gamepad.sThumbRY=32767;
    const auto assertInputs=[&](float value) {
        for(unsigned base:{1u,32u}) {
            for(unsigned handle=base;handle<base+25;++handle) assert(testInput.values[handle]==value);
        }
    };
    PublishGamepadInputs(pressed,0); assertInputs(1.0f);
    const auto firstWrites=testInput.writes;
    PublishGamepadInputs(pressed,0); assert(testInput.writes==firstWrites);
    // Two physical controllers can legitimately have the same packet number.
    XINPUT_STATE released{};
    released.dwPacketNumber=pressed.dwPacketNumber;
    PublishGamepadInputs(released,1); assertInputs(0.0f);
    // Replacement in the same slot can go unnoticed between polls. Even an
    // equal packet number must not hide a changed physical snapshot.
    PublishGamepadInputs(pressed,1); assertInputs(1.0f);
    // The failed XInput poll may still carry an earlier physical snapshot.
    PublishGamepadInputs(pressed,-1); assertInputs(0.0f);
    const auto disconnectedWrites=testInput.writes;
    PublishGamepadInputs(pressed,-1); assert(testInput.writes==disconnectedWrites);
    PublishGamepadInputs(pressed,1); assertInputs(1.0f);
    // Remapping must still take effect without any new input packet.
    g_stickAxisInv[0].store(-1); ++g_padMapVersion;
    PublishGamepadInputs(pressed,1);
    assert(testInput.values[left.m_joyX]==-1.0f);
    assert(testInput.values[right.m_joyX]==1.0f);
    g_stickAxisInv[0].store(1); ++g_padMapVersion;
    g_ctrlLeft=nullptr;g_ctrlRight=nullptr;
}

''' + tilt_mailbox + r'''
static void testKinectTiltMailbox() {
    std::atomic<long> pending{12}, angle{0};
    const long moving=pending.load();
    pending.store(-8); // new manual request during motor settle
    CompleteKinectTiltRequest(pending,moving);
    assert(pending.load()==-8);
    assert(!QueueKinectAutoTilt(pending,0));
    assert(pending.load()==-8);
    CompleteKinectTiltRequest(pending,-8);
    assert(pending.load()==-999);
    assert(QueueKinectAutoTilt(pending,0));
    assert(pending.load()==0);
    RecordKinectTiltCommandResult(angle,12,false);
    assert(angle.load()==0);
    RecordKinectTiltCommandResult(angle,12,true);
    assert(angle.load()==12);
}

static std::mutex g_imuSessionMutex;
static vrfusion::ImuSession g_imuSession;
static std::atomic<int> g_viewportIpdShift{0};
static int fixtureCameraMode=0;
static unsigned fixtureResetCount=0;
// A second thread must not acquire the lease mutex during display mutation.
static void assertLeaseLocked() {
    std::thread probe([] {
        const bool available=g_imuSessionMutex.try_lock();
        if(available) g_imuSessionMutex.unlock();
        assert(!available);
    });
    probe.join();
}
static void ResetPhoneImuSessionLocked(uint64_t) {
    assertLeaseLocked();
    g_viewportIpdShift=0; fixtureCameraMode=0; ++fixtureResetCount;
}
struct KinectCameraSnapshot { int mode; int64_t frameAgeMs; };
static KinectCameraSnapshot GetKinectCameraSnapshot() {
    assertLeaseLocked();
    return {fixtureCameraMode,0};
}
static bool RequestKinectCameraMode(int mode,int& applied) {
    assertLeaseLocked();
    applied=fixtureCameraMode=mode<0?(fixtureCameraMode+1)%5:mode;
    return true;
}
''' + display_protocol + r'''
static void testDisplayLeaseDispatch() {
    uint32_t phoneIp=0, otherIp=0;
    assert(vrfusion::ParseImuSessionIp("192.0.2.1",phoneIp));
    assert(vrfusion::ParseImuSessionIp("192.0.2.2",otherIp));
    bool changed=false;
    assert(g_imuSession.Bind("192.0.2.1","0123456789abcdef0123456789abcdef",fixtureTickMs,changed) && changed);
    const auto command=[](const char* text,uint32_t source,bool local=false) {
        return HandleDisplayCommand(vrfusion::ParseDisplayCommand(text),source,local);
    };
    assert(command("SET_IPD_SHIFT 42",phoneIp)=="OK:IPD_SHIFT=42");
    assert(command("SET_CAM_MODE 2",phoneIp)=="OK:CAM_MODE=2");
    assert(command("GET_DISPLAY_CONTROLS",phoneIp)=="DISPLAY_CONTROLS:SHIFT=42;CAM_MODE=2;CAM_READY=1");
    assert(command("SET_IPD_SHIFT 7",otherIp)=="ERROR:imu-session-not-selected");
    fixtureTickMs+=vrfusion::ImuSession::kTtlMs;
    // The old request must not restore display state after this expiry.
    assert(command("SET_IPD_SHIFT 69",phoneIp)=="ERROR:imu-session-not-selected");
    assert(fixtureResetCount==1 && g_viewportIpdShift.load()==0 && fixtureCameraMode==0);
    assert(command("SET_CAM_MODE 4",phoneIp)=="ERROR:imu-session-not-selected");
    assert(fixtureCameraMode==0 && g_imuSession.cmdRejected==3);
    assert(command("SET_CAM_MODE 4",0,true)=="OK:CAM_MODE=4");
    assert(command("SET_IPD_SHIFT 11",0,true)=="OK:IPD_SHIFT=11");
    assert(command("SET_IPD_SHIFT broken",0,true)=="ERROR:invalid-display-setting");
    fixtureTickMs=1000;
}

static void testPhoneStandby() {
    using Reason = PhoneFrameGate::Reason;
    using Output = PhoneFrameCursor::Output;
    PhoneFrameGate gate;
    PhoneFrameCursor phone;
    uint64_t staged = 0, ready = 0, count = 0;
    const auto at = [](int ms) { return PhoneFrameCursor::Clock::time_point{} + std::chrono::milliseconds(ms); };
    const auto step = [&](int ms) { return phone.Select(gate.Epoch(), ready, staged, count, at(ms)); };

    assert(step(0) == Output::Wait); // No synthetic black on normal startup.
    staged = ready = gate.Epoch();
    ++count;
    assert(step(1) == Output::Frame && step(2) == Output::Wait);
    const auto oldEpoch = staged;
    assert(gate.Set(Reason::Device, true));
    const auto asleepEpoch = gate.Epoch();
    assert(step(5) == Output::Black);
    assert(!gate.Set(Reason::Device, true) && gate.Epoch() == asleepEpoch);
    assert(step(104) == Output::Wait && step(105) == Output::Black); // No Present at all.
    ++count;
    assert(step(106) == Output::Wait); // Compositor activity doesn't wake or reset cadence.
    PhoneFrameCursor reconnect;
    assert(reconnect.Select(gate.Epoch(), ready, staged, count, at(106)) == Output::Black);

    assert(!gate.Set(Reason::Runtime, true));
    assert(!gate.Set(Reason::Runtime, false)); // Runtime wakes; HMD can still be asleep.
    assert(gate.Epoch() == asleepEpoch);
    assert(!PhoneFrameGate::IsHmdWakeEvent({VREvent_LeaveStandbyMode, 8}, 9));
    assert(!PhoneFrameGate::IsHmdWakeEvent({VREvent_LeaveStandbyMode, k_unTrackedDeviceIndexInvalid},
                                           k_unTrackedDeviceIndexInvalid));
    assert(!PhoneFrameGate::IsHmdWakeEvent({VREvent_TrackedDeviceUserInteractionEnded, 9}, 9));
    assert(!PhoneFrameGate::IsHmdWakeEvent({VREvent_EnterStandbyMode, 9}, 9));
    assert(PhoneFrameGate::IsHmdWakeEvent({VREvent_LeaveStandbyMode, 9}, 9));
    assert(PhoneFrameGate::IsHmdWakeEvent({VREvent_TrackedDeviceUserInteractionStarted, 9}, 9));

    assert(gate.Set(Reason::Device, false));
    assert(step(110) == Output::Black); // Awake, no new capture.
    staged = oldEpoch; ++count; // A late pre-standby staging map.
    assert(step(209) == Output::Wait && step(210) == Output::Black);
    staged = asleepEpoch; ++count; // A frame captured while asleep.
    assert(step(310) == Output::Black);
    staged = 0; ++count; // Failed copy/recreated staging has no valid tag.
    assert(step(410) == Output::Black);
    staged = ready = gate.Epoch(); ++count;
    assert(step(411) == Output::Frame && step(412) == Output::Wait);
    staged = 0; ++count;
    assert(step(413) == Output::Wait); // No extra black flash after a valid wake.

    assert(gate.Set(Reason::Runtime, true));
    assert(!gate.Set(Reason::Device, true));
    assert(!gate.Set(Reason::Device, false)); // A local wake doesn't clear provider standby.
    assert(step(414) == Output::Black);
    assert(gate.Set(Reason::Runtime, false));
    assert(step(415) == Output::Black); // Every wake must stage a new frame.
}
static void testPhoneActivityAndHeadTranslation() {
    using Reason = PhoneFrameGate::Reason;
    using Output = PhoneFrameCursor::Output;
    const auto at = [](int ms) { return PhoneFrameCursor::Clock::time_point{} + std::chrono::milliseconds(ms); };
    const auto yaw = [](double degrees) {
        const double half = degrees * 0.008726646259972;
        return vr::HmdQuaternion_t{std::cos(half), 0, std::sin(half), 0};
    };

    PhoneStandbyActivity activity;
    activity.Reset(100);
    assert(activity.PresentAt(20099) && !activity.PresentAt(20100)); // Even without another packet.
    assert(!activity.Observe(yaw(0), 0.0, 20000, false));
    assert(!activity.Observe({-1, 0, 0, 0}, 0.4, 20015, true));   // q / -q is identical.
    assert(!activity.Observe(yaw(0.2), 0.4, 20030, true));          // Noisy gyro alone.
    assert(!activity.Observe(yaw(3), 0.0, 20070, true));            // No physical angular speed.
    assert(!activity.Observe(yaw(80), 0.5, 20090, false));          // Recenter or resumed IMU.
    assert(!activity.Observe(yaw(80.1), 0.5, 20105, true));
    assert(!activity.PresentAt(20105));

    PhoneFrameGate gate;
    PhoneFrameCursor cursor;
    const auto oldEpoch = gate.Epoch();
    assert(gate.Set(Reason::Device, true));
    const auto sleep = gate.Epoch();
    assert(cursor.Select(sleep, 0, oldEpoch, 1, at(0)) == Output::Black);
    activity.Reset(21000);                                       // Proximity already true.
    assert(!activity.Observe(yaw(80), 0.6, 21000, false));
    activity.ResetMotion();                                      // An explicit new EnterStandby.
    assert(activity.PresentAt(21001));
    assert(!activity.Observe(yaw(90), 0.6, 21001, true));
    if (activity.Observe(yaw(92), 0.6, 21031, true)) {
        assert(gate.Set(Reason::Device, false));                  // No Valve wake event or proximity edge.
    }
    assert(!(gate.Epoch() & 1) && gate.Epoch() != sleep);
    assert(activity.PresentAt(41030) && !activity.PresentAt(41031));
    assert(cursor.Select(gate.Epoch(), 0, oldEpoch, 2, at(30)) == Output::Black);
    assert(cursor.Select(gate.Epoch(), gate.Epoch(), gate.Epoch(), 3, at(31)) == Output::Frame);

    assert(gate.Set(Reason::Runtime, true));
    assert(!gate.Set(Reason::Device, true));
    activity.ResetMotion();
    assert(!activity.Observe(yaw(93), 0.5, 21061, true));
    assert(activity.Observe(yaw(95), 0.5, 21095, true));
    assert(!gate.Set(Reason::Device, false));                       // Still genuine runtime standby.
    assert(gate.Epoch() & 1);

    float heldX = 0.0f;
    const auto publish = [&](bool tracked, float x, float y, float z) {
        if (HasMeasuredHeadPosition(tracked, x, y, z)) heldX = x;
    };
    publish(true, 1.0f, 1.6f, 0.5f);
    assert(heldX == 1.0f);
    publish(false, 20.0f, 10.0f, 0.4f);                            // Inferred spike.
    publish(false, 0.0f, 0.0f, 0.0f);                              // Missing joint.
    publish(true, 5.0f, std::numeric_limits<float>::quiet_NaN(), 1.0f);
    assert(heldX == 1.0f);
    publish(true, 2.0f, 1.7f, 0.5f);
    assert(heldX == 2.0f);
}
static void testMeasuredKinectLeg() {
    using Phase = KinectLegPhase;
    const vr::HmdQuaternion_t identity{1, 0, 0, 0}, rotated{0.8, 0.0, 0.6, 0.0};
    MeasuredKinectLeg leg, otherLeg;
    PoseInterpolator current, legacy, other;
    vr::DriverPose_t output{}, expected{};
    const auto at = [](uint64_t ms) { FixtureClock::value = FixtureClock::time_point{} + std::chrono::milliseconds(ms); };

    at(0);
    leg.Update(current, 0, true, false, 39.0f, 20.0f, 5.0f, rotated);
    leg.FillPose(current, output, 0, true);
    assert(!output.poseIsValid && leg.Phase(0) == Phase::Missing);

    // Every ordinary 30 Hz measured update and prediction is bit-for-bit unchanged.
    for (uint64_t frame = 1; frame <= 4; ++frame) {
        const auto ms = frame * 33;
        const float x = 0.018f * float(frame);
        const auto q = (frame > 2) ? rotated : identity;
        at(ms);
        leg.Update(current, ms, true, true, x, 0.46f, 0.30f, q);
        legacy.OnKinectSample(x, 0.46f, 0.30f, q, false, true, 4.5f);
        at(ms+10);
        leg.FillPose(current, output, ms+10, true);
        legacy.FillPose(expected);
        assert(output.poseIsValid && output.result == TrackingResult_Running_OK);
        for (int i = 0; i < 3; ++i) {
            assert(output.vecPosition[i] == expected.vecPosition[i]);
            assert(output.vecVelocity[i] == expected.vecVelocity[i]);
        }
        assert(output.qRotation.w == expected.qRotation.w && output.qRotation.y == expected.qRotation.y);
    }

    // Negative control: old inferred input replaces the knee coordinates outright.
    at(165);
    current.FillPose(expected);
    legacy.OnKinectSample(0.08f, 0.74f, 0.30f, identity, true, true, 4.5f);
    vr::DriverPose_t old{};
    legacy.FillPose(old);
    assert(old.vecPosition[1] - expected.vecPosition[1] > 0.27); // Plausible 28 cm inferred leap.
    otherLeg.Update(other, 165, true, true, -0.07f, 0.46f, 0.30f, identity);
    leg.Update(current, 165, true, false, 0.08f, 0.74f, 0.30f, identity);
    leg.FillPose(current, output, 165, true);
    assert(leg.Phase(165) == Phase::Held && output.poseIsValid && output.result == TrackingResult_Running_OK);
    assert(near(output.vecPosition[0], expected.vecPosition[0], 0.00001));
    assert(near(output.vecPosition[1], expected.vecPosition[1], 0.00001));
    assert(otherLeg.Phase(165) == Phase::Measured && output.vecVelocity[0] == 0.0);
    const auto frozenX = output.vecPosition[0], frozenYaw = output.qRotation.y;

    for (uint64_t ms : {180ULL, 210ULL, 290ULL, 381ULL, 382ULL, 420ULL}) {
        at(ms);
        leg.Update(current, ms, true, false, -12.0f, 8.0f, 0.0f, identity);
        leg.FillPose(current, output, ms, true);
        assert(output.vecPosition[0] == frozenX && output.qRotation.y == frozenYaw);
        assert(output.vecVelocity[0] == 0.0);
        const bool held = ms < 132 + 250;
        assert(leg.Phase(ms) == (held ? Phase::Held : Phase::Expired));
        assert(output.poseIsValid == held && output.result ==
            (held ? TrackingResult_Running_OK : TrackingResult_Running_OutOfRange));
    }

    at(430);
    leg.Update(current, 430, true, true, 0.22f, 0.47f, 0.33f, identity);
    leg.FillPose(current, output, 430, true);
    assert(leg.Phase(430) == Phase::Measured && output.vecPosition[0] == double(0.22f));
    assert(output.vecVelocity[0] == 0.0 && output.qRotation.w == 1.0);

    // A separate short hold also restarts prediction; bad numeric data is not a measurement.
    at(448);
    leg.Update(current, 448, true, true, std::numeric_limits<float>::quiet_NaN(), 0.4f, 0.6f, identity);
    leg.FillPose(current, output, 448, true);
    assert(leg.Phase(448) == Phase::Held && output.vecPosition[0] == double(0.22f));
    at(455);
    leg.Update(current, 455, true, true, 0.31f, 0.47f, 0.33f, rotated);
    leg.FillPose(current, output, 455, true);
    assert(leg.Phase(455) == Phase::Measured && output.vecPosition[0] == double(0.31f));
    assert(output.vecVelocity[0] == 0.0 && output.qRotation.y == 0.6);

    // Total camera silence is timed by publication, not by unsuccessful frames.
    at(505);
    leg.FillPose(current, output, 505, true);
    assert(leg.Phase(505) == Phase::Held && output.poseIsValid);
    at(705);
    leg.FillPose(current, output, 705, true);
    assert(leg.Phase(705) == Phase::Expired && !output.poseIsValid);

    at(710);
    leg.Update(current, 710, true, true, 0.32f, 0.45f, 0.3f, identity);
    leg.FillPose(current, output, 710, false); // Seated; don't wait for another Kinect frame.
    assert(leg.Phase(710) == Phase::Missing && !output.poseIsValid);
    leg.FillPose(current, output, 711, true);
    assert(!output.poseIsValid);                // Standing again doesn't revive the old pose.
    at(713);
    leg.Update(current, 713, true, true, 0.33f, 0.48f, 0.3f, identity);
    leg.FillPose(current, output, 713, true);
    assert(output.poseIsValid && output.vecPosition[0] == double(0.33f) && output.vecVelocity[0] == 0.0);
}

int main() {
    testHmdWorldAlignment(); testFrozenDriverEntryPoint();
    testKinectSilenceExpiresWithoutEmptyFrames();
    testPose(); testFlip(); testMirrorFacingAndHypot(); testFacingNeedsFreshImu(); testYaw();
    testPhoneSceneRate(); testPhoneCaptureAge(); testPresenceEntry(); testPhoneStandby(); testPhoneActivityAndHeadTranslation(); testMeasuredKinectLeg();
    testPadInputSourceChanges(); testKinectTiltMailbox(); testDisplayLeaseDispatch();
}
'''

class DriverPoseTests(unittest.TestCase):
    def test_isolated_driver_pose(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None
        )
        if compiler is None:
            self.skipTest("C++17 compiler required (on Windows, run from a Visual Studio Developer Shell)")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        with tempfile.TemporaryDirectory(prefix="vrfusion-pose-") as temp:
            path = Path(temp)
            source = path / "pose-fixture.cpp"
            source.write_text(fixture, encoding="utf-8")
            binary = path / ("pose-fixture.exe" if os.name == "nt" else "pose-fixture")
            if msvc:
                flags = ["/nologo", "/std:c++17", "/EHsc", "/utf-8", f"/I{root / 'driver_vrfusion/src'}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-pthread",
                         "-I", str(root / "driver_vrfusion/src"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)


if __name__ == "__main__":
    unittest.main()
