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


hmd = section("class CVRFusionHMD", "bool ReceiveImu(")
hmd = hmd[hmd.index("DriverPose_t GetPose() override"):].replace(" override", "")
presence = section("    void RefreshPhonePresence(uint64_t nowMs)", "    void UpdatePosition(float px")
flip = section("if (hmdHorizValid &&", "g_isFacingBack.store(s_isFacingBack);")
raw_fwd = section("// Raw Kinect upper-body forward before swap,", "g_isFacingBack.store(s_isFacingBack);")
yaw = section("if (g_autoYawDriftFix.load() &&", "const bool frameFlipped =")
yaw_state = section("static std::mutex g_hmdYawCorrectionMutex;", "static std::atomic<bool>  g_isFacingBack")
controller = section("class CVRFusionController", "class CVRFusionTracker")
controller_updates = controller[controller.index("    void UpdatePosition(float x"):controller.index("    void UpdateFromXInput(")]
frozen_pose = section("static bool TryFrozenFbtPose(size_t index,vr::DriverPose_t& pose) {", "// Caller holds the pose mutex.")
fbt_persistence = section("static bool SaveFbtOffsets(", "static bool FbtDiagnosticFresh") + section("static void InvalidateFbtProfileWriteLocked(", "static std::atomic<bool>  g_kinectAutoTilt")
pad_globals = section("static std::atomic<float> g_stickDeadzone", "static std::atomic<float> g_hapticStrength")
pad_globals += section("static std::atomic<int>  g_stickAxisMap", "static void ResetPadMapDefaults")
pad_input = section("    void UpdateFromXInput(", "    bool IsActivated() const")
pad_members = section("    std::mutex m_inputMutex;", "\n};")
pad_publish = section("static void PublishGamepadInputs(", "static void GamepadThread()")
tracker_updates = section("    void UpdateMeasuredLeg(uint64_t frameMs,", "    bool IsActivated() const")
display_protocol = section("static void ExpirePhoneImuSessionLocked(", "static void UdpReceiverThread()")

fixture = r'''
#include <algorithm>
#include <atomic>
#include <cassert>
#include <stdexcept>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <limits>
#include <cstdint>
#include <mutex>
#include <thread>
#include "hmd_imu.h"
#include "imu_session.h"
#include "display_settings_command.h"
#include "driver_command_dispatch.h"
#include <cstring>
#include <array>
#include <string>
#include <vector>
#include "fbt_calibration.h"
#include "floor_geometry.h"

#include "mirror_lifecycle.h"
#include "kinect_tilt_mailbox.h"
#include "pose_math.h"
using vr::TrackingResult_Uninitialized;
using vr::TrackingResult_Running_OK;
using vr::TrackingResult_Running_OutOfRange;
using vr::VREvent_TrackedDeviceUserInteractionStarted;
using vr::VREvent_TrackedDeviceUserInteractionEnded;
using vr::VREvent_EnterStandbyMode;
using vr::VREvent_LeaveStandbyMode;
using vr::k_unTrackedDeviceIndexInvalid;

struct FixtureClock {
    using time_point = std::chrono::steady_clock::time_point;
    inline static time_point value{};
    static time_point now() { return value; }
    static void step(int milliseconds) { value += std::chrono::milliseconds(milliseconds); }
};
using FixturePoseInterpolator = BasicPoseInterpolator<FixtureClock>;
using FixtureMeasuredKinectLeg = BasicMeasuredKinectLeg<FixturePoseInterpolator>;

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
static std::mutex g_fbtSettingsMutex;
static uint64_t g_fbtProfileRevision=0,g_fbtOffsetRevision=0;
static bool g_fbtProfileSaving=false;
static vrfusion::FbtAuto g_fbtAuto;
static const char* g_fbtOffsetStatus="idle";
static int g_fbtDiagnostic=0;
enum EVRSettingsError { VRSettingsError_None, VRSettingsError_WriteFailed };
struct FakeFbtSettings {
    bool fail=false;
    unsigned writes=0,reads=0;
    vrfusion::FbtProfile expectedProfile{};
    vrfusion::FbtOffsets expectedOffsets{};
    std::string storedProfile,storedOffsets;
    void ProbeLocks() {
        std::thread probe([&]{
            bool gotPose=g_fbtMutex.try_lock();
            assert(gotPose); // production writer never holds the pose mutex
            assert(g_fbtProfile==expectedProfile && g_fbtOffsets==expectedOffsets);
            g_fbtMutex.unlock();
            bool gotSettings=g_fbtSettingsMutex.try_lock();
            if(gotSettings)g_fbtSettingsMutex.unlock();
            assert(!gotSettings); // serialize competing settings/lifecycle writes
        });
        probe.join();
    }
    void SetString(const char*,const char* key,const char* value,EVRSettingsError* error) {
        ProbeLocks();++writes;
        if(fail){*error=VRSettingsError_WriteFailed;return;}
        if(std::string(key)=="fbt_profile_v1")storedProfile=value;
        else {assert(std::string(key)=="fbt_offsets_cm_v1");storedOffsets=value;}
        *error=VRSettingsError_None;
    }
    void GetString(const char*,const char* key,char* out,size_t size,EVRSettingsError* error) {
        ProbeLocks();++reads;
        const auto& text=std::string(key)=="fbt_profile_v1"?storedProfile:storedOffsets;
        assert(text.size()<size);std::memcpy(out,text.c_str(),text.size()+1);
        *error=VRSettingsError_None;
    }
};
static FakeFbtSettings fixtureFbtSettings;
static FakeFbtSettings* VRSettings(){return &fixtureFbtSettings;}
''' + frozen_pose + fbt_persistence + r'''
static void testFbtPersistenceWithoutPoseLock() {
    using namespace vrfusion;
    const FbtProfile initial{{1,2,3,4,5,6,7,8}},candidate{{2,3,4,5,6,7,8,9}},newer{{5,5,5,5,5,5,5,5}};
    g_fbtProfile=initial;g_fbtOffsets={};g_fbtAuto.status=FbtStatus::Ready;
    fixtureFbtSettings.expectedProfile=initial;fixtureFbtSettings.expectedOffsets={};
    uint64_t revision=0;
    {
        std::lock_guard<std::mutex> poseLock(g_fbtMutex);
        revision=BeginFbtProfileWriteLocked();
        assert(g_fbtProfileSaving && g_fbtProfile==initial);
    }
    assert(SaveFbtAutoCandidate(candidate,revision));
    assert(!g_fbtProfileSaving && g_fbtProfile==candidate && g_fbtAuto.status==FbtStatus::Ready);
    assert(fixtureFbtSettings.storedProfile==FormatFbtProfile(candidate));
    fixtureFbtSettings.expectedProfile=candidate;
    // A real later lifecycle transition invalidates an older captured candidate.
    {
        std::lock_guard<std::mutex> poseLock(g_fbtMutex);
        revision=BeginFbtProfileWriteLocked();
    }
    {
        std::lock_guard<std::mutex> settings(g_fbtSettingsMutex);
        {
            std::lock_guard<std::mutex> poseLock(g_fbtMutex);
            InvalidateFbtProfileWriteLocked();g_fbtAuto={};
        }
        assert(WriteFbtProfileWithSettingsLock(newer));
    }
    const auto writes=fixtureFbtSettings.writes;
    assert(!SaveFbtAutoCandidate(initial,revision) && fixtureFbtSettings.writes==writes);
    assert(g_fbtProfile==newer && fixtureFbtSettings.storedProfile==FormatFbtProfile(newer));
    fixtureFbtSettings.expectedProfile=newer;fixtureFbtSettings.fail=true;
    {
        std::lock_guard<std::mutex> poseLock(g_fbtMutex);
        g_fbtAuto.status=FbtStatus::Ready;revision=BeginFbtProfileWriteLocked();
    }
    assert(!SaveFbtAutoCandidate(candidate,revision));
    assert(g_fbtProfile==newer && !g_fbtProfileSaving && g_fbtAuto.status==FbtStatus::SaveError);
    assert(fixtureFbtSettings.storedProfile==FormatFbtProfile(newer));

    FbtOffsets offsets{};offsets[3]={10,0,-5};
    const auto offsetRevision=g_fbtOffsetRevision;
    assert(!SaveFbtOffsets(offsets));
    assert(g_fbtOffsets==FbtOffsets{} && g_fbtOffsetRevision==offsetRevision);
    fixtureFbtSettings.fail=false;g_fbtDiagnostic=1;
    assert(SaveFbtOffsets(offsets));
    assert(g_fbtOffsets==offsets && g_fbtOffsetRevision==offsetRevision+1 && g_fbtDiagnostic==0);
    assert(fixtureFbtSettings.storedOffsets==FormatFbtOffsets(offsets));
    fixtureFbtSettings.expectedOffsets=offsets;
    LoadFbtProfile();
    assert(fixtureFbtSettings.reads==2 && g_fbtProfile==newer && g_fbtOffsets==offsets);
    assert(!g_fbtProfileSaving && g_fbtAuto.status==FbtStatus::Idle);
    g_fbtProfile={};g_fbtOffsets={}; // isolate subsequent existing fixture
}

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
''' + yaw_state + r'''
static std::atomic<float> g_neckOffsetMeters{0.0f};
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
    vrfusion::FloorVec3 m_headVelocity{};
    uint64_t m_headVelocityMs=0;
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
        // Runtime consumes body-local gyro. Rotating both world gyro and
        // orientation by yaw correction must leave body velocity invariant.
        assert(near(p.vecAngularVelocity[0],2.0));
        assert(near(p.vecAngularVelocity[2],4.0));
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
    // Fresh center velocity plus omega-cross-r (not confused with gyro coordinates).
    g_hmdYawCorrectionRad=0.f;g_neckOffsetMeters=.09f;
    h.m_headVelocity={.5f,.2f,-.1f};h.m_headVelocityMs=fixtureTickMs;
    auto translated=h.GetPose();
    const auto lever=vrfusion::HmdLeverArmVelocity({1,0,0,0},{2,3,4},.09f);
    assert(near(translated.vecVelocity[0],.5+lever.x));
    assert(near(translated.vecVelocity[1],.2+lever.y));
    assert(near(translated.vecVelocity[2],-.1+lever.z));
    h.m_imu.status=vrfusion::ImuPhase::Held;
    translated=h.GetPose();
    assert(near(translated.vecVelocity[0],.5)&&near(translated.vecVelocity[1],.2)&&near(translated.vecVelocity[2],-.1));
    h.m_imu.status=vrfusion::ImuPhase::Live;
    fixtureTickMs+=vrfusion::KinectHeadMotion::kFreshMs;
    translated=h.GetPose();
    assert(near(translated.vecVelocity[0],lever.x)&&near(translated.vecVelocity[1],lever.y)&&near(translated.vecVelocity[2],lever.z));
    fixtureTickMs-=vrfusion::KinectHeadMotion::kFreshMs;
    h.m_headVelocity={};h.m_headVelocityMs=0;
    // Non-commuting rotations: pitch first in phone space, then yaw into VR space.
    h.m_imu.sample.qw = h.m_imu.sample.qx = float(std::sqrt(0.5));
    g_hmdYawCorrectionRad = halfPi;
    auto mixed = h.GetPose();
    assert(near(mixed.vecAngularVelocity[0],2.)&&near(mixed.vecAngularVelocity[1],4.)&&near(mixed.vecAngularVelocity[2],-3.));
    assert(near(mixed.vecPosition[0], h.m_px + 0.03));
    assert(near(mixed.vecPosition[1], h.m_py + 0.09));
    assert(near(mixed.vecPosition[2], h.m_pz));
    // Replicate #1768 synthetic wire: body pitch +X at yaw 0/90/180
    // is encoded in WORLD as +X/-Z/-X respectively, but every submit is +X.
    for(double yaw:{0.,1.5707963267948966,3.141592653589793}) {
        h.m_imu.sample.qw=float(std::cos(yaw/2));h.m_imu.sample.qx=0;
        h.m_imu.sample.qy=float(std::sin(yaw/2));h.m_imu.sample.qz=0;
        h.m_imu.sample.gx=float(2*std::cos(yaw));h.m_imu.sample.gy=0;h.m_imu.sample.gz=float(-2*std::sin(yaw));
        g_hmdYawCorrectionRad=0.f;
        const auto predicted=h.GetPose();
        assert(near(predicted.vecAngularVelocity[0],2.)&&near(predicted.vecAngularVelocity[1],0.)&&near(predicted.vecAngularVelocity[2],0.));
        // Lever velocity remains in world; independent omega x r evaluation.
        const double rx=-.09*std::sin(yaw),rz=-.09*std::cos(yaw),ry=.03;
        const double gx=2*std::cos(yaw),gz=-2*std::sin(yaw);
        assert(near(predicted.vecVelocity[0],-gz*ry));
        assert(near(predicted.vecVelocity[1],gz*rx-gx*rz));
        assert(near(predicted.vecVelocity[2],gx*ry));
    }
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
    FixturePoseInterpolator p;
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
    FixturePoseInterpolator sp;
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
    FixturePoseInterpolator rot;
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
    // Inferred spike (>maxVel) damps position instead of jumping 100%.
    FixturePoseInterpolator inf;
    inf.OnKinectSample(0, 1, 2, identity, false, true, 6);
    FixtureClock::step(33);
    inf.OnKinectSample(0.8f, 1, 2, identity, true, true, 6);
    inf.FillPose(output);
    assert(near(output.vecPosition[0], 0.2f) && near(output.vecVelocity[0], 0));
}

struct FacingFixture {
    bool s_isFacingBack = false;
    int s_flipConfirmFrames = 0;
    bool step(float inputDot, bool valid = true, bool hmdLive = true) {
        const bool hmdHorizValid = valid;
        constexpr int NUI_SKELETON_POSITION_TRACKED = 1;
        const int st_lsh = 1, st_rsh = 1;
        struct Point { float x, y = 0, z = 0; };
        const Point lshoulder{-0.2f}, rshoulder{0.2f};
        const float rawShHorizLen = std::hypot(rshoulder.x - lshoulder.x, rshoulder.z - lshoulder.z);

        const float rawBodyFwdX = 0, rawBodyFwdZ = -1;
        const float hmdUnitX = std::sqrt(1.0f - inputDot * inputDot), hmdUnitZ = -inputDot;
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

float yawStep(float correction, float inputBodyYaw, float inputHmdYaw, float hmdGyroMag = 0,
              bool tracked = true, bool s_isFacingBack = false, bool enabled = true,
              bool hmdLive = true) {
    const auto previousCorrection=g_hmdYawCorrectionRad.exchange(correction);
    g_autoYawDriftFix.store(enabled);
    const auto hmdYawEpoch=SnapshotHmdYawCorrection().epoch;
    constexpr int NUI_SKELETON_POSITION_TRACKED = 1;
    const int st_lsh = 1, st_rsh = 1, st_head = int(tracked);
    struct Point { float x, y = 0, z = 0; };
    const Point lshoulder{-0.2f}, rshoulder{0.2f};
    const float rawShHorizLen = std::hypot(rshoulder.x - lshoulder.x, rshoulder.z - lshoulder.z);
    const bool hmdHorizValid = true;
    const float hmdFwdY = 0;
    const float rawBodyFwdX = -std::sin(inputBodyYaw), rawBodyFwdZ = -std::cos(inputBodyYaw);
    inputHmdYaw += correction; // GetRawRotation() returns the world-corrected quaternion.
    const float hmdUnitX = -std::sin(inputHmdYaw), hmdUnitZ = -std::cos(inputHmdYaw);
''' + yaw + r'''
    return g_hmdYawCorrectionRad.exchange(previousCorrection);
}
static void testYawEpoch() {
    FakeHmd h;
    ResetHmdYawCorrection();
    const auto initial=SnapshotHmdYawCorrection();
    assert(TryIntegrateHmdYawCorrection(initial.epoch,.15f));
    double mag=0;bool live=false;uint64_t observed=0;
    const auto corrected=h.GetRawRotation(mag,live,&observed);
    assert(observed==initial.epoch&&corrected.y!=0);
    std::thread resetter([]{ResetHmdYawCorrection();});resetter.join();
    const auto reset=SnapshotHmdYawCorrection();
    assert(reset.radians==0&&reset.epoch!=observed);
    assert(!TryIntegrateHmdYawCorrection(observed,.15f));
    assert(SnapshotHmdYawCorrection().radians==0);
    const auto fresh=h.GetRawRotation(mag,live,&observed);
    assert(fresh.y==0&&observed==reset.epoch&&TryIntegrateHmdYawCorrection(observed,.15f));
    ResetHmdYawCorrection();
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


static void testKinectTiltMailbox() {
    KinectTiltMailbox mailbox;
    std::atomic<long> angle{0};
    assert(mailbox.QueueManual(12));
    const auto moving=mailbox.Claim();
    assert(mailbox.ConfirmDispatch(moving));
    assert(mailbox.QueueManual(-8)); // new manual request during motor settle
    mailbox.Complete(moving);
    assert(mailbox.Pending()==-8 && !mailbox.ConfirmDispatch(moving));
    assert(!mailbox.QueueAuto(0));
    const auto second=mailbox.Claim();
    mailbox.Complete(second);
    assert(mailbox.Pending()==-999);
    assert(mailbox.QueueAuto(0));
    const auto old=mailbox.Claim();
    mailbox.SetLocked(true);
    assert(mailbox.Locked() && mailbox.Pending()==-999);
    assert(!mailbox.QueueManual(12) && !mailbox.QueueAuto(0) && !mailbox.QueueRelative(3,0));
    assert(!mailbox.ConfirmDispatch(old));
    mailbox.ToggleLock();
    assert(!mailbox.Locked() && mailbox.Pending()==-999);
    assert(mailbox.QueueAuto(0));
    const auto replacement=mailbox.Claim();
    mailbox.Complete(old); // same target, different generation
    assert(mailbox.Pending()==0 && mailbox.ConfirmDispatch(replacement));
    mailbox.Complete(replacement);
    assert(mailbox.QueueRelative(3,26) && mailbox.Pending()==27);
    assert(mailbox.QueueRelative(-3,0) && mailbox.Pending()==24);
    mailbox.ToggleLock();
    assert(mailbox.Locked() && mailbox.Pending()==-999);
    mailbox.SetLocked(false);
    auto idle=mailbox.Claim();
    assert(mailbox.QueueRelative((std::numeric_limits<long>::max)(),27)&&mailbox.Pending()==27);
    assert(!mailbox.PublishIdleAngle(idle,angle,-5));
    assert(mailbox.QueueRelative((std::numeric_limits<long>::min)(),27)&&mailbox.Pending()==-27);
    mailbox.Complete(mailbox.Claim());idle=mailbox.Claim();
    assert(mailbox.PublishIdleAngle(idle,angle,0));
    RecordKinectTiltCommandResult(angle,12,false);
    assert(angle.load()==0);
    RecordKinectTiltCommandResult(angle,12,true);
    assert(angle.load()==12);
    // Queue/lock state and the physical in-flight generation are distinct.
    assert(mailbox.MotionStable());
    assert(mailbox.QueueManual(20)&&!mailbox.MotionStable());
    const auto dispatch=mailbox.Claim();assert(mailbox.BeginDispatch(dispatch));
    mailbox.SetLocked(true); // Pending is dropped, motor is NOT stopped.
    assert(mailbox.Pending()==-999&&!mailbox.MotionStable());
    assert(!mailbox.BeginDispatch(dispatch));
    mailbox.SetLocked(false);
    assert(!mailbox.QueueAuto(0)); // unlocked but prior physical operation active
    assert(mailbox.QueueManual(-12)&&!mailbox.MotionStable());
    const auto newer=mailbox.Claim();
    assert(!mailbox.BeginDispatch(newer)); // old hardware operation still settling
    mailbox.Complete(dispatch);
    assert(mailbox.Pending()==-12&&!mailbox.MotionStable());
    assert(mailbox.BeginDispatch(newer));
    mailbox.Complete(dispatch); // stale completion cannot retire new active generation
    mailbox.SetLocked(true);
    assert(mailbox.Pending()==-999&&!mailbox.MotionStable());
    // Actual worker calls Complete after its settle/readback, including failed SDK sends.
    RecordKinectTiltCommandResult(angle,-12,false);
    assert(angle.load()==12&&!mailbox.MotionStable());
    mailbox.Complete(newer);assert(mailbox.MotionStable());
    mailbox.SetLocked(false);assert(mailbox.QueueAuto(0));mailbox.Complete(mailbox.Claim());
    mailbox.SetLocked(false);assert(mailbox.QueueManual(7));
    const auto dropped=mailbox.Claim();mailbox.SetLocked(true);
    assert(!mailbox.BeginDispatch(dropped)&&mailbox.MotionStable()); // canceled BEFORE dispatch
    mailbox.SetLocked(false);
}

static void testMirrorReadinessAndVsyncFallback() {
    // Native activation increments the raw frame counter but cannot make a
    // raw mirror waiter immediately ready; CPU handoff can wake it again.
    assert(!MirrorFrameReady(true,8,7));
    assert(!MirrorFrameReady(true,7,7));
    assert(!MirrorFrameReady(false,7,7));
    assert(MirrorFrameReady(false,8,7));
    const auto now=std::chrono::steady_clock::time_point{};
    const auto target=now+std::chrono::microseconds(8333);
    assert(RemainingVsyncUs(target,now)==8333);
    assert(RemainingVsyncUs(target,now+std::chrono::milliseconds(5))==3333);
    assert(RemainingVsyncUs(target,target)==0);
    assert(RemainingVsyncUs(target,now+std::chrono::milliseconds(50))==0);
}

static void testSynchronizedTimerAndWorkerRestart() {
    SynchronizedHandle<int> timer;
    timer.CreateIfEmpty([]{return 17;});
    timer.CreateIfEmpty([]{return 42;});
    std::atomic<bool> inside{false}, release{false}, closeAttempt{false}, closed{false};
    std::thread waiter([&]{
        assert(timer.WithHandle([&](int h){
            assert(h==17);inside=true;
            while(!release.load())std::this_thread::yield();
            assert(!closed.load());return true;
        }));
    });
    while(!inside.load())std::this_thread::yield();
    std::thread closer([&]{
        closeAttempt=true;
        timer.CloseHandleIfPresent([&](int h){assert(h==17);closed=true;});
    });
    while(!closeAttempt.load())std::this_thread::yield();
    assert(!closed.load());release=true;waiter.join();closer.join();
    assert(closed.load() && !timer.WithHandle([](int){assert(false);return true;}));
    timer.CloseHandleIfPresent([](int){assert(false);});
    timer.CreateIfEmpty([]{return 31;});assert(timer.WithHandle([](int h){return h==31;}));

    MirrorWorkerLifecycle life;
    std::atomic<bool> running{false};
    std::thread worker;
    int launches=0,joined=0;
    auto reap=[&]{running=false;if(worker.joinable()){worker.join();++joined;}};
    auto launch=[&]{assert(!worker.joinable());++launches;worker=std::thread([&]{
        while(running.load())std::this_thread::yield();
    });};
    using Result=MirrorWorkerLifecycle::StartResult;
    assert(life.Start(running,reap,launch)==Result::Started);
    assert(life.Start(running,reap,launch)==Result::AlreadyRunning && launches==1);
    running=false; // D3D startup failure; old worker can still be joinable
    assert(life.Start(running,reap,launch)==Result::Started && joined==1 && launches==2);
    life.Stop(reap);assert(joined==2 && !worker.joinable() && !running.load());
    assert(life.Start(running,reap,[&]{launch();throw std::runtime_error("fixture partial startup");})==Result::Failed);
    assert(joined==3 && !worker.joinable() && !running.load());
    assert(life.Start(running,reap,launch)==Result::Started);
    life.Stop(reap);assert(joined==4);

    const auto up=ElbowUpHint(.2f,.3f,.4f,.8f,-.6f);
    const auto yawed=ElbowUpHint(.4f,.3f,-.2f,-.6f,-.8f);
    const float norm=std::sqrt(.2f*.2f+.3f*.3f+.4f*.4f);
    assert(near(up.x,(.2f/norm)*.35f+.8f*.15f)&&near(up.y,(.3f/norm)*.35f+.65f)&&near(up.z,(.4f/norm)*.35f-.6f*.15f));
    assert(near(yawed.x,up.z)&&near(yawed.y,up.y)&&near(yawed.z,-up.x));
    assert(ElbowUpHint(0,-1,0,0,0).y>0.29f); // Overhead reach never cancels or inverts world-up.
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
    assert(!PhoneFrameGate::IsHmdWakeEvent({VREvent_LeaveStandbyMode, 8, 0.0f, {}}, 9));
    assert(!PhoneFrameGate::IsHmdWakeEvent({VREvent_LeaveStandbyMode, k_unTrackedDeviceIndexInvalid, 0.0f, {}},
                                           k_unTrackedDeviceIndexInvalid));
    assert(!PhoneFrameGate::IsHmdWakeEvent({VREvent_TrackedDeviceUserInteractionEnded, 9, 0.0f, {}}, 9));
    assert(!PhoneFrameGate::IsHmdWakeEvent({VREvent_EnterStandbyMode, 9, 0.0f, {}}, 9));
    assert(PhoneFrameGate::IsHmdWakeEvent({VREvent_LeaveStandbyMode, 9, 0.0f, {}}, 9));
    assert(PhoneFrameGate::IsHmdWakeEvent({VREvent_TrackedDeviceUserInteractionStarted, 9, 0.0f, {}}, 9));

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
struct FixtureTrackerUpdates {
    std::mutex m_mutex;
    std::atomic<bool> m_tracked{false};
    std::atomic<bool> seated{false};
    const std::atomic<bool>* m_legSeated=&seated;
    FixturePoseInterpolator m_interp;
    FixtureMeasuredKinectLeg m_leg;
    bool m_xyzStrict=false;
    uint64_t m_xyzLastMeasured=0;
''' + tracker_updates + r'''
};
static void testTrackerAcceptance() {
    const vr::HmdQuaternion_t identity{1,0,0,0},zero{0,0,0,0};
    const float nan=std::numeric_limits<float>::quiet_NaN();
    const auto at=[](uint64_t ms){fixtureTickMs=ms;FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(ms);};
    FixtureTrackerUpdates tracker;
    at(100);tracker.UpdatePose(0,0,0,zero,true,false,false,true);
    assert(!tracker.m_tracked && tracker.m_xyzLastMeasured==0);
    at(133);tracker.UpdatePose(0,0,0,identity,true,false,false,true);
    assert(tracker.m_tracked && tracker.m_xyzLastMeasured==133);
    at(138);tracker.UpdatePose(1,0,0,identity,true,false,false,true);
    assert(tracker.m_xyzLastMeasured==133);
    at(166);tracker.UpdatePosition(nan,0,0,true);
    assert(tracker.m_xyzLastMeasured==133 && tracker.m_tracked);
    at(199);tracker.UpdatePosition(4,0,0,true);
    assert(tracker.m_xyzLastMeasured==133 && tracker.m_tracked);
    at(232);tracker.UpdatePosition(0,0,0,false);
    assert(!tracker.m_tracked && tracker.m_xyzLastMeasured==0);
    at(265);tracker.UpdatePosition(nan,0,0,true);
    assert(!tracker.m_tracked && tracker.m_xyzLastMeasured==0);
    at(298);tracker.UpdatePose(.1f,0,0,identity,true,false,true,true);
    assert(tracker.m_tracked&&tracker.m_xyzLastMeasured==298);
    at(331);tracker.UpdatePose(0,0,0,zero,true,false,true,true);
    assert(!tracker.m_tracked&&tracker.m_xyzLastMeasured==0);
    // The common nonleg path serves waist, chest and BOTH elbows. A small
    // user placement change otherwise yields fake linear/rotational velocity.
    for(int joint:{0,1,6,7}) {
        FixtureTrackerUpdates role;
        const uint64_t t=1000+uint64_t(joint)*100;
        at(t);role.UpdatePose(0,0,0,identity,true);
        at(t+33);role.UpdatePose(.03f,0,0,identity,true);
        assert(role.m_interp.vel[0]>0);
        at(t+66);role.UpdatePose(.12f,0,0,{0,0,1,0},true,false,true,false);
        assert(role.m_interp.currPos[0]==.12f&&role.m_interp.vel[0]==0&&role.m_interp.holdRotVel);
        assert(role.m_interp.currQuat.y==1&&role.m_interp.prevQuat.y==1&&role.m_interp.outlierFrames==0);
        role.InvalidateOffsetPose();assert(!role.m_tracked&&!role.m_interp.initialized);
    }

    FixtureTrackerUpdates leg;
    at(400);leg.UpdateMeasuredLeg(400,true,0,0,0,identity,false,true);
    assert(leg.m_xyzLastMeasured==400);
    at(433);leg.UpdateMeasuredLeg(433,true,20,0,0,identity,false,true);
    assert(leg.m_xyzLastMeasured==400);
    vr::DriverPose_t output{};
    at(451);leg.m_leg.FillPose(leg.m_interp,output,451,true);
    assert(leg.m_leg.Phase(451)==KinectLegPhase::Held && output.vecPosition[0]==0);
    at(466);leg.UpdateMeasuredLeg(466,true,20,0,0,identity,false,true);
    assert(leg.m_xyzLastMeasured==400 && leg.m_interp.outlierFrames==2);
    leg.m_leg.FillPose(leg.m_interp,output,466,true);
    assert(output.vecPosition[0]==0 && output.vecVelocity[0]==0);
    at(499);leg.UpdateMeasuredLeg(499,true,20,0,0,identity,false,true);
    assert(leg.m_xyzLastMeasured==499 && leg.m_interp.outlierFrames==0);
    leg.m_leg.FillPose(leg.m_interp,output,499,true);
    assert(output.vecPosition[0]==20 && output.vecVelocity[0]==0);
    at(532);leg.UpdateMeasuredLeg(532,false,0,0,0,identity,false,true);
    assert(leg.m_xyzLastMeasured==0);
    at(565);leg.UpdateMeasuredLeg(565,true,2,0,0,identity,false,true);
    assert(leg.m_xyzLastMeasured==565);
    leg.seated=true;at(598);leg.UpdateMeasuredLeg(598,true,2,0,0,identity,false,true);
    assert(leg.m_xyzLastMeasured==565 && leg.m_leg.Phase(598)==KinectLegPhase::Missing);
    // All four leg roles share the clear -> Missing -> Reset entry point.
    for(int joint:{2,3,4,5}) {
        FixtureTrackerUpdates role;
        const uint64_t t=2000+uint64_t(joint)*100;
        at(t);role.UpdateMeasuredLeg(t,true,0,0,0,identity);
        at(t+33);role.UpdateMeasuredLeg(t+33,true,.03f,0,0,identity);
        assert(role.m_interp.vel[0]>0);
        at(t+66);role.UpdateMeasuredLeg(t+66,true,.12f,0,0,{0,0,1,0},true);
        assert(role.m_leg.Phase(t+66)==KinectLegPhase::Measured);
        assert(role.m_interp.currPos[0]==.12f&&role.m_interp.vel[0]==0&&role.m_interp.holdRotVel);
        assert(role.m_interp.currQuat.y==1&&role.m_interp.prevQuat.y==1&&role.m_interp.outlierFrames==0);
        role.InvalidateOffsetPose();assert(role.m_leg.Phase(t+66)==KinectLegPhase::Missing);
    }
}
static vrfusion::FbtPoint3 RotateFixture(vr::HmdQuaternion_t q,vrfusion::FbtPoint3 v) {
    using namespace vrfusion;
    const FbtPoint3 axis{float(q.x),float(q.y),float(q.z)};
    const auto t=FbtMul(FbtCross(axis,v),2.f);
    return FbtAdd(v,FbtAdd(FbtMul(t,float(q.w)),FbtCross(axis,t)));
}
static double QuatDeltaDeg(vr::HmdQuaternion_t a,vr::HmdQuaternion_t b) {
    const double dot=std::abs(a.w*b.w+a.x*b.x+a.y*b.y+a.z*b.z);
    return 2.0*std::acos(std::clamp(dot,0.0,1.0))*57.29577951308232;
}
struct FixtureController {
    std::mutex m_mutex;
    FixturePoseInterpolator m_interp;
''' + controller_updates + r'''
};
static void testControllerFlipMissing() {
    FixtureController c;
    c.UpdatePose(0,0,0,1,0,0,0);FixtureClock::step(33);
    c.UpdatePose(.03f,0,0,1,0,0,0);
    assert(c.m_interp.vel[0]>0);
    c.InvalidatePoseBaseline(); // mirror/role flip while no hand measurement
    assert(!c.m_interp.initialized&&c.m_interp.vel[0]==0&&c.m_interp.outlierFrames==0);
    FixtureClock::step(66);c.UpdatePose(.33f,0,0,0,0,1,0);
    assert(c.m_interp.currPos[0]==.33f&&c.m_interp.vel[0]==0&&c.m_interp.currQuat.y==1&&c.m_interp.prevQuat.y==1);
    c.ResetPose(.9f,0,0,0,0,0,0); // invalid reset cannot keep OLD coordinate frame baseline
    assert(!c.m_interp.initialized&&c.m_interp.vel[0]==0);
}
static void testForwardUpPoleContinuity() {
    using namespace vrfusion;
    FbtPoint3 trusted{1,0,0};
    assert(UpdateTrustedPelvisRight({.2f,0,.2f},trusted));
    const auto prior=trusted;
    assert(!UpdateTrustedPelvisRight({0,.03f,0},trusted));
    assert(near(FbtDot(prior,trusted),1.));
    assert(!UpdateTrustedPelvisRight({.3f,std::numeric_limits<float>::quiet_NaN(),0},trusted));
    assert(near(FbtDot(prior,trusted),1.));
    constexpr double rad=.01745329251994329577;
    double maxCore=0,maxTransition=0,maxSeam=0;
    for(bool mirror:{false,true}) for(int sign:{-1,1}) for(bool reverse:{false,true}) {
        FwdUpRollMemory memory{}; vr::HmdQuaternion_t previous{}; bool seen=false;
        for(int i=0;i<=700;i++) {
            // Sweep both poles and through the complete transition (55..125 degrees),
            // exercising opposite Right vectors and reversing direction as well.
            const double degrees=reverse?125.-i*.1:55.+i*.1;
            const double pitch=sign*degrees*rad;
            const FbtPoint3 f{0,float(std::sin(pitch)),float(-std::cos(pitch))};
            // Mirror X, and invert the anatomical right sign to keep det=+1.
            const FbtPoint3 anatomicalRight{1,0,0};
            const auto q=MakeQuatFromForwardUp(f,{0,mirror?2.f:1.f,0},anatomicalRight,memory);
            auto unit=q;assert(NormalizePoseQuat(unit));
            const auto actualFwd=RotateFixture(q,{0,0,-1});
            assert(FbtDot(f,actualFwd)>.99999f);
            const auto actualRight=RotateFixture(q,{1,0,0});
            if(degrees>=80&&degrees<=100) assert(FbtDot(actualRight,anatomicalRight)>.99999f);
            if(seen) {
                const auto change=QuatDeltaDeg(previous,q);
                maxTransition=std::max(maxTransition,change);
                if(degrees>80.11&&degrees<99.89) maxCore=std::max(maxCore,change);
            }
            previous=q;seen=true;
        }
        // Far from pole, preserve the original right/up basis exactly, including
        // for oblique UpHint and nonunit vectors.
        for(int angle=0;angle<360;angle++) {
            const float dx=float(std::sin(angle*rad)),dz=float(-std::cos(angle*rad));
            const FbtPoint3 f{mirror?-dx:dx,0,dz},u{0,3.f,.1f};
            const auto r=FbtCross(f,u),up=FbtCross(FbtMul(f,-1),r);
            const auto q=MakeQuatFromForwardUp(FbtMul(f,2.f),u,{1,0,0},memory);
            const auto expected=MakeQuatFromAxes(r.x,r.y,r.z,up.x,up.y,up.z);
            assert(QuatDeltaDeg(q,expected)<.03);
        }
        // Circle a pole at a fixed 25-degree separation. Crossing atan2's ±pi
        // branch IN the transition must not introduce a roll jump.
        memory={};seen=false;
        for(int i=0;i<=3600;i++) {
            const double az=i*.1*rad;
            const float s=float(std::sin(25*rad)),c=float(std::cos(25*rad));
            const FbtPoint3 f{s*float(std::sin(az)),sign*c,s*float(-std::cos(az))};
            const auto q=MakeQuatFromForwardUp(f,{0,1,0},{1,0,0},memory);
            if(seen)maxSeam=std::max(maxSeam,QuatDeltaDeg(previous,q));
            previous=q;seen=true;
        }
    }
    assert(maxCore<.12&&maxTransition<1.6&&maxSeam<.3);
    std::printf("zenith core max=%.6f deg, complete transition max=%.6f deg, azimuth seam max=%.6f deg\n",maxCore,maxTransition,maxSeam);
    // Multi-turn rings at inner, mid and outer blend strengths, followed by
    // radial approach to exact fallback and exit to exact ordinary basis.
    double maxMulti=0,maxRing=0,maxRadial=0;
    for(double cone:{12.1,15.,20.,25.,30.,34.9}) for(int turn:{-1,1}) {
        FwdUpRollMemory winding{};vr::HmdQuaternion_t prev{};bool has=false;
        auto step=[&](double angle,double az,bool ring) {
            const FbtPoint3 f{float(std::sin(angle*rad)*std::sin(az*rad)),float(std::cos(angle*rad)),float(-std::sin(angle*rad)*std::cos(az*rad))};
            const auto q=MakeQuatFromForwardUp(f,{0,1,0},{1,0,0},winding);
            assert(FbtDot(RotateFixture(q,{0,0,-1}),f)>.99999f);
            if(winding.blending) {
                assert(std::abs(winding.theta)<=3.141592653589794&&std::abs(winding.alpha)<=3.141592653589794);
                if(winding.blend<=.5)assert(std::abs(winding.theta)<=6.283185307179587*winding.blend+1e-10);
                else assert(std::abs(std::remainder(winding.theta-winding.alpha,6.283185307179586))<=6.283185307179587*(1.-winding.blend)+1e-10);
            }
            if(has) {const auto delta=QuatDeltaDeg(prev,q);maxMulti=std::max(maxMulti,delta);
                if(ring)maxRing=std::max(maxRing,delta);else maxRadial=std::max(maxRadial,delta);}
            prev=q;has=true;
        };
        for(int i=0;i<=10800;i++)step(cone,turn*i*.1,true);
        for(double a=cone-.1;a>12.;a-=.1)step(a,0,false);
        step(12,0,false);step(11.9,0,false);
        assert(FbtDot(RotateFixture(prev,{1,0,0}),{1,0,0})>.99999f);
        for(int i=120;i<=351;i++)step(i*.1,0,false);
        assert(!winding.blending);
    }
    std::printf("multi-turn max=%.6f deg, ring=%.6f deg, radial=%.6f deg\n",maxMulti,maxRing,maxRadial);
    assert(maxMulti<3.0&&maxRing<.5&&maxRadial<3.0);
    // Degenerate/missing UpHint and anatomical axis still return a finite proper frame.
    FwdUpRollMemory memory{};
    auto q=MakeQuatFromForwardUp({0,1,0},{0,0,0},{0,1,0},memory);
    assert(NormalizePoseQuat(q)&&vrfusion::FbtDot(RotateFixture(q,{0,0,-1}),{0,1,0})>.99999f);
}

static void testTrustedParallelPole() {
    using namespace vrfusion;
    // Real controller UpHint formula with a normalized upper arm and -Z pelvis.
    // Its direction can coincide with a confidently tracked hip delta: .31 m
    // measured span has >.14m horizontal width, so confidence alone is insufficient.
    const FbtPoint3 hint{.35f,.65f,-.1f};
    const float hlen=std::hypot(hint.x,hint.y,hint.z);
    FbtPoint3 anatomical{};assert(UpdateTrustedPelvisRight(FbtMul(hint,.31f/hlen),anatomical));
    FbtPoint3 tangent{};assert(FbtUnit(FbtCross(anatomical,{0,0,1}),tangent,.1f,1.1f));
    const auto tangent2=FbtCross(anatomical,tangent);
    constexpr double rad=.01745329251994329577;
    double maxCross=0,maxCore=0,maxRing=0;
    for(int poleSign:{-1,1}) for(int direction:{-1,1}) for(int bearing:{0,45,90,135,180,225,270,315}) {
        FwdUpRollMemory m{};vr::HmdQuaternion_t prev{};bool has=false;
        const auto axis=FbtAdd(FbtMul(tangent,float(std::cos(bearing*rad))),FbtMul(tangent2,float(std::sin(bearing*rad))));
        for(int i=0;i<=700;i++) {
            const double degrees=direction*(-35.+i*.1);
            const auto f=FbtAdd(FbtMul(anatomical,float(poleSign*std::cos(degrees*rad))),FbtMul(axis,float(std::sin(degrees*rad))));
            const auto q=MakeQuatFromForwardUp(f,hint,anatomical,m);
            assert(FbtDot(RotateFixture(q,{0,0,-1}),f)>.99999f);
            if(has){const double step=QuatDeltaDeg(prev,q);maxCross=std::max(maxCross,step);
                if(std::abs(degrees)<1.9)maxCore=std::max(maxCore,step);}
            prev=q;has=true;
        }
        // Double/triple winding around anatomical axis at varying separations;
        // independent secondary phase must remain bounded and continuous.
        for(double cone:{2.1,5.,12.,19.,25.}) {
            m={};has=false;
            for(int i=0;i<=10800;i++) {
                const double az=(bearing+direction*i*.1)*rad;
                const auto lateral=FbtAdd(FbtMul(tangent,float(std::cos(az))),FbtMul(tangent2,float(std::sin(az))));
                const auto f=FbtAdd(FbtMul(anatomical,float(poleSign*std::cos(cone*rad))),FbtMul(lateral,float(std::sin(cone*rad))));
                const auto q=MakeQuatFromForwardUp(f,hint,anatomical,m);
                assert(FbtDot(RotateFixture(q,{0,0,-1}),f)>.99999f);
                if(m.fallbackPhase.blending)assert(std::abs(m.fallbackPhase.theta)<=3.141592653589794);
                if(has)maxRing=std::max(maxRing,QuatDeltaDeg(prev,q));
                prev=q;has=true;
            }
        }
    }
    std::printf("trusted anatomical parallel pole crossing max=%.6f deg, core=%.6f deg, multi-turn ring=%.6f deg\n",maxCross,maxCore,maxRing);
    assert(maxCore<.15&&maxCross<4.0&&maxRing<.6);
}

static void testPoseValidation() {
    const vr::HmdQuaternion_t identity{1,0,0,0}, zero{0,0,0,0};
    const float nan=std::numeric_limits<float>::quiet_NaN();
    FixturePoseInterpolator p;FixtureMeasuredKinectLeg leg;vr::DriverPose_t output{};
    const auto at=[](uint64_t ms){FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(ms);};
    at(0);assert(p.OnKinectSample(0,0,0,identity,false,true,4.5f));
    at(33);assert(!p.OnKinectSample(20,0,0,identity,false,true,4.5f));
    at(66);assert(!p.OnKinectSample(20,0,0,identity,true,true,4.5f));
    assert(!p.OnKinectSample(nan,0,0,identity,false,true,4.5f));
    assert(!p.OnKinectSample(1,0,0,zero,false,true,4.5f));
    p.FillPose(output);assert(output.vecPosition[0]==0&&output.qRotation.w==1);
    assert(SlerpQuat(identity,zero,.5f).w==1);
    FixturePoseInterpolator l;at(100);leg.Update(l,100,true,true,0,0,0,identity);
    at(105);leg.Update(l,105,true,true,1,0,0,identity);
    at(133);leg.Update(l,133,true,true,20,0,0,identity);
    assert(leg.Phase(149)==KinectLegPhase::Measured);
    assert(leg.Phase(150)==KinectLegPhase::Held);
    assert(leg.Phase(350)==KinectLegPhase::Expired);
}
static void testMeasuredKinectLeg() {
    using Phase = KinectLegPhase;
    const vr::HmdQuaternion_t identity{1, 0, 0, 0}, rotated{0.8, 0.0, 0.6, 0.0};
    FixtureMeasuredKinectLeg leg, otherLeg;
    FixturePoseInterpolator current, legacy, other;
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

    // Legacy interpolator damps inferred spikes (> maxVel) to 25% of the jump.
    at(165);
    current.FillPose(expected);
    legacy.OnKinectSample(0.08f, 0.74f, 0.30f, identity, true, true, 4.5f);
    vr::DriverPose_t old{};
    legacy.FillPose(old);
    assert(old.vecPosition[1] - expected.vecPosition[1] > 0.06 && old.vecPosition[1] - expected.vecPosition[1] < 0.08); // Damped 25% of 28 cm inferred spike.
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
    testHmdWorldAlignment(); testFbtPersistenceWithoutPoseLock(); testFrozenDriverEntryPoint();
    testKinectSilenceExpiresWithoutEmptyFrames();
    testPose(); testFlip(); testMirrorFacingAndHypot(); testFacingNeedsFreshImu(); testYaw(); testYawEpoch();
    testPhoneSceneRate(); testPhoneCaptureAge(); testPresenceEntry(); testPhoneStandby(); testPhoneActivityAndHeadTranslation(); testMeasuredKinectLeg(); testForwardUpPoleContinuity(); testTrustedParallelPole(); testControllerFlipMissing(); testPoseValidation(); testTrackerAcceptance();
    testPadInputSourceChanges(); testKinectTiltMailbox(); testSynchronizedTimerAndWorkerRestart(); testMirrorReadinessAndVsyncFallback(); testDisplayLeaseDispatch();
}
'''

class DriverPoseTests(unittest.TestCase):
    def test_worker_failure_and_wait_wiring(self):
        mirror = section("    void MirrorPipeThreadProc()", "    void KinectCamPipeThreadProc()")
        self.assertIn("return MirrorFrameReady(m_nativeActive.load(),m_frameCounter,lastMirrorCounter)", mirror)
        self.assertLess(mirror.index("if (!sendBuf)"), mirror.index("GetNamedPipeClientProcessId"))
        self.assertIn("RemainingVsyncUs(target, steady_clock::now())", src)
        command = section("static void DriverCommandThread()", "static void PublishGamepadInputs(")
        guard = command.index("if (setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO")
        self.assertLess(guard, command.index("while (g_running)"))
        self.assertIn("closesocket(sock);", command[guard:command.index("while (g_running)")])
        kinect = section("static void KinectThread()", "static void DriverCommandThread()")
        self.assertIn("if (skeletonWait == WAIT_FAILED) Sleep(40);", kinect)
        self.assertLess(kinect.index("if (skeletonWait == WAIT_FAILED)"), kinect.index("auto nowRadar"))

    def test_math_lifecycle_wiring(self):
        start = src.index("placementChanged[jointIndex]=")
        end = src.index("lastProfile=profile;", start)
        changed = src[start:end]
        self.assertIn("lastProfile[jointIndex]!=profile[jointIndex]", changed)
        self.assertIn("lastRoleMirror!=mirror || lastRoleSwapped!=s_isFacingBack", changed)
        updates = section("                        if (g_trackerWaist) {", "                            if(g_fbtOffsetRevision==offsetRevision)")
        for joint in (0, 1, 6, 7):
            self.assertIn(f"placementChanged[{joint}],configured({joint})", updates)
            self.assertIn(f"(configured({joint})||placementChanged[{joint}])&&!fresh({joint})", updates)
        self.assertIn("placementChanged[i],configured(i)", updates)
        self.assertIn("(configured(i)||placementChanged[i])&&!fresh(i)", updates)
        elevation = section("static void KinectElevationThread", "static void KinectThread")
        self.assertLess(elevation.index("BeginDispatch(requested)"), elevation.index("SafeSetElevation(sensor, target)"))
        self.assertLess(elevation.index("SafeGetElevation(sensor, &phys)"), elevation.index("Complete(requested)"))
        self.assertIn("motionStableAtSample&&g_kinectTiltMailbox.MotionStable()", src)
        self.assertIn("jointRollMemory={};sFallbackRight={1,0,0};", src)
        hips = section("const auto hipRight=vecOf(rhip,lhip)", "// 2. Chest")
        self.assertLess(hips.index("if (hipConf > 0.5f)"), hips.index("UpdateTrustedPelvisRight"))
        self.assertEqual(src.count("if(frameFlipped) g_ctrlLeft->InvalidatePoseBaseline();"),1)
        self.assertEqual(src.count("if(frameFlipped) g_ctrlRight->InvalidatePoseBaseline();"),1)
        self.assertIn("GetRawRotation(hmdGyroMag,hmdLive,&hmdYawEpoch)", src)
        self.assertIn("TryIntegrateHmdYawCorrection(hmdYawEpoch,yawErr)", src)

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
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", f"/I{root / 'driver_vrfusion/src'}", f"/external:I{root / 'driver_vrfusion/openvr'}", "/external:W0", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-pthread",
                         "-I", str(root / "driver_vrfusion/src"), "-isystem", str(root / "driver_vrfusion/openvr"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)


if __name__ == "__main__":
    unittest.main()
