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
presence = section("    void RefreshPhonePresence(uint64_t nowMs)", "    void UpdatePosition(float px") + section("    void RetireProximityLocked()", "    void SetDeviceStandbyLocked(bool standby)")
hmd_pos = section("    void UpdatePosition(float px", "    bool IsActivated() const")
flip = section("if (hmdHorizValid &&", "g_isFacingBack.store(s_isFacingBack);")
raw_fwd = section("// Raw Kinect upper-body forward before swap,", "g_isFacingBack.store(s_isFacingBack);")
yaw = section("if (g_autoYawDriftFix.load() &&", "const bool frameFlipped =")
yaw_state = section("static std::mutex g_hmdYawCorrectionMutex;", "static std::atomic<bool>  g_isFacingBack")
controller = section("class CVRFusionController", "class CVRFusionTracker")
controller_updates = controller[controller.index("    void UpdatePosition(float x"):controller.index("    bool UpdateFromXInput(")]
desktop_v2 = section("static vrfusion::FbtCaptureSequence g_fbtCaptureSequence;", "static bool TryFrozenFbtPose(size_t index,vr::DriverPose_t& pose) {")
frozen_pose = section("static bool TryFrozenFbtPose(size_t index,vr::DriverPose_t& pose) {", "// Caller holds the pose mutex.")
fbt_persistence = section("static bool SaveFbtOffsets(", "static bool FbtDiagnosticFresh") + section("static void InvalidateFbtProfileWriteLocked() {", "static std::atomic<bool>  g_kinectAutoTilt")
radar_globals = section("static std::mutex g_obstacleSampleMutex;", "static std::string g_phoneSenderIp;")
radar_lifecycle = section("static void RetireRadarObstacleSample()", "static std::mutex g_kinectSensorMutex;")
pad_globals = section("static std::atomic<int>  g_activePadSlot", "static std::atomic<int>   g_ctrlOrientMode")
pad_globals += section("struct PadMapping {", "class CVRFusionController")
pad_input = section("    bool UpdateFromXInput(", "    bool IsActivated() const")
pad_members = section("    std::mutex m_inputMutex;", "\n};")
pad_publish = section("static bool PublishGamepadInputs(", "static vrfusion::c5::LocalMenuOwner g_menuOwner;")
vsync_query = section("    bool GetTimeSinceLastVsync(", "\nprivate:").replace(" override", "")
tracker_class = section("class CVRFusionTracker : public ITrackedDeviceServerDriver", "class CVRFusionBaseStation")
tracker_pose = tracker_class[tracker_class.index("    DriverPose_t GetPose() override"):tracker_class.index("    void UpdateMeasuredLeg(")].replace(" override", "")
base_station = section("class CVRFusionBaseStation", "// Global device instances")
base_pose = base_station[base_station.index("    DriverPose_t GetPose() override"):base_station.index("    bool IsActivated() const")].replace(" override", "")
base_fields = base_station[base_station.index("    std::atomic<bool> m_connected"):base_station.rindex("};")]
tracker_updates = section("    void UpdateMeasuredLeg(uint64_t frameMs,", "    bool IsActivated() const")
display_protocol = section("static void ExpirePhoneImuSessionLocked(", "static void UdpReceiverThread()")
capture_device_loss = section("    void ClearPhonePipeTimingLocked()", "    void ThreadProc()")
capture_present = section("    void PresentTexture(SharedTextureHandle_t handle,", "    std::string PresentCadenceReply()")
capture_staging = section("    bool CreateStagingTextures()", "    static bool WriteOverlappedAll(")
capture_native_init = section("    void EnsureNativeMapping(uint64_t epoch)", "    bool PublishNative(")
capture_native_copy = section("    bool PublishNative(", "\n    // Caller holds m_frameMutex.")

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
#include <memory>
#include <thread>
#include "hmd_imu.h"
#include "present_cadence.h"
#include "render_timing_evidence.h"
#include "latency_alignment.h"
#include "neutral_yaw_confirmation.h"
#include "imu_session.h"
#include "display_settings_command.h"
#include "driver_command_dispatch.h"
#include <cstring>
#include <array>
#include <string>
#include <vector>
#include "fbt_calibration.h"
#include "floor_geometry.h"
#include "depth_stability.h"
#include "kinect_pair_cadence.h"
#include "raw_pip_handoff.h"
#include "sole_reference.h"
#include "fbt_submission.h"

#include "mirror_lifecycle.h"
#include "gpu_device_loss.h"
#include "kinect_tilt_mailbox.h"
#include "kinect_smoothing.h"
#include "kinect_body_selection.h"
#include "pose_math.h"
#include "fbt_leg_kinematics.h"
#include "torso_confidence_guard.h"
#include "throw_velocity_history.h"
static std::atomic<bool> g_optInThrowVelocity{false};
#include "input_publish_retry.h"
#include "pad_route.h"
using vr::VRInputError_None;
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
static std::atomic<bool> g_kinectSelectedActive{false},g_kinectTracking{false};
static std::mutex g_fbtMutex,g_kinectSensorMutex;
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
            bool gotSelector=g_kinectSensorMutex.try_lock();
            assert(gotSelector);g_kinectSensorMutex.unlock(); // no selector across SDK writer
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
    g_kinectSelectedActive=true;g_running=true;
    g_fbtProfile=initial;g_fbtOffsets={};g_fbtAuto.status=FbtStatus::Ready;g_fbtAuto.generation=1;
    fixtureFbtSettings.expectedProfile=initial;fixtureFbtSettings.expectedOffsets={};
    uint64_t revision=0;
    {
        std::lock_guard<std::mutex> poseLock(g_fbtMutex);
        revision=BeginFbtProfileWriteLocked();
        assert(g_fbtProfileSaving && g_fbtProfile==initial);
    }
    assert(SaveFbtAutoCandidate(candidate,revision,1));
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
    assert(!SaveFbtAutoCandidate(initial,revision,1) && fixtureFbtSettings.writes==writes);
    assert(g_fbtProfile==newer && fixtureFbtSettings.storedProfile==FormatFbtProfile(newer));
    fixtureFbtSettings.expectedProfile=newer;fixtureFbtSettings.fail=true;
    {
        std::lock_guard<std::mutex> poseLock(g_fbtMutex);
        g_fbtAuto.status=FbtStatus::Ready;g_fbtAuto.generation=2;revision=BeginFbtProfileWriteLocked();
    }
    assert(!SaveFbtAutoCandidate(candidate,revision,1)&&fixtureFbtSettings.writes==writes);
    g_running=false;assert(!SaveFbtAutoCandidate(candidate,revision,2)&&fixtureFbtSettings.writes==writes);
    g_running=true;g_kinectSelectedActive=false;
    assert(!SaveFbtAutoCandidate(candidate,revision,2)&&fixtureFbtSettings.writes==writes);
    g_kinectSelectedActive=true;
    assert(!SaveFbtAutoCandidate(candidate,revision,2));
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
    g_fbtProfile={};g_fbtOffsets={};g_kinectSelectedActive=false; // isolate subsequent existing fixture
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
static std::atomic<bool> g_optInLatencyAlign{false};
static KinectTiltMailbox g_kinectTiltMailbox;
struct FakeHmd {
    using DriverPose_t = vr::DriverPose_t;
    std::mutex m_mutex;
    struct {
        vrfusion::ImuSample sample;
        vrfusion::ImuPhase status = vrfusion::ImuPhase::Live;
        bool gyroUsable=true;
        auto Phase(std::uint64_t) const { return status; }
        const auto &Last() const { return sample; }
        bool LastGyroUsable() const { return gyroUsable; }
    } m_imu;
    float m_px = 0.8f, m_py = 1.65f, m_pz = 1.2f;
    vrfusion::FloorVec3 m_headVelocity{};
    uint64_t m_headVelocityMs=0;
    std::optional<uint64_t> m_headVelocityTiltGeneration;
    vrfusion::KinectLatencyAligner m_latencyAligner;
''' + hmd + hmd_pos + r'''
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
    // Opt-in E5 latency alignment shifts position and attenuates forwarded velocity.
    g_optInLatencyAlign=true;g_neckOffsetMeters=0.0f;
    const auto oldTiltEpoch=g_kinectTiltMailbox.StableGeneration();
    h.UpdatePosition(h.m_px,h.m_py,h.m_pz,{1.0f,0.0f,0.0f},fixtureTickMs,oldTiltEpoch);
    fixtureTickMs+=30;
    auto e5On=h.GetPose();
    assert(e5On.vecPosition[0]>h.m_px+0.01 && e5On.vecPosition[0]<h.m_px+0.03);
    assert(e5On.vecVelocity[0]>0.0 && e5On.vecVelocity[0]<1.0);
    assert(g_kinectTiltMailbox.QueueManual(0));
    auto e5Tilt=h.GetPose(); // pending (the elevation worker has not dispatched)
    assert(e5Tilt.vecPosition[0]==h.m_px);
    assert(near(e5Tilt.vecVelocity[0],0.0));
    g_optInLatencyAlign=false; // legacy path must preserve its raw head velocity
    auto legacyDuringTilt=h.GetPose();
    assert(legacyDuringTilt.vecPosition[0]==h.m_px && near(legacyDuringTilt.vecVelocity[0],1.0));
    g_optInLatencyAlign=true;
    const auto move=g_kinectTiltMailbox.Claim();
    assert(g_kinectTiltMailbox.BeginDispatch(move));
    e5Tilt=h.GetPose();
    assert(e5Tilt.vecPosition[0]==h.m_px && near(e5Tilt.vecVelocity[0],0.0));
    g_kinectTiltMailbox.Complete(move); // same-angle cycle, old sample is still fresh by age
    assert(g_kinectTiltMailbox.StableGeneration()!=oldTiltEpoch);
    e5Tilt=h.GetPose();
    assert(e5Tilt.vecPosition[0]==h.m_px && near(e5Tilt.vecVelocity[0],0.0));
    // Reversal suppresses position shift and raw head velocity across repeated polls
    // of the same sample, while keeping HMD lever-arm velocity.
    g_neckOffsetMeters=.09f;
    h.UpdatePosition(h.m_px,h.m_py,h.m_pz,{1.0f,0.0f,0.0f},fixtureTickMs-30,
                     g_kinectTiltMailbox.StableGeneration());
    auto e5Seed=h.GetPose();
    assert(e5Seed.vecPosition[0]>h.m_px+0.01);
    h.m_headVelocityMs=fixtureTickMs;
    h.m_headVelocity={-1.0f,0.0f,0.0f};
    fixtureTickMs+=20;
    auto e5Rev1=h.GetPose();
    assert(near(e5Rev1.vecPosition[0],h.m_px));
    assert(near(e5Rev1.vecVelocity[0],lever.x));
    assert(near(e5Rev1.vecVelocity[1],lever.y));
    assert(near(e5Rev1.vecVelocity[2],lever.z));
    fixtureTickMs+=15;
    auto e5Rev2=h.GetPose();
    assert(near(e5Rev2.vecPosition[0],h.m_px));
    assert(near(e5Rev2.vecVelocity[0],lever.x));
    assert(near(e5Rev2.vecVelocity[1],lever.y));
    assert(near(e5Rev2.vecVelocity[2],lever.z));
    // Actual GetPose path: a regressing poll or conflicting camera receipt
    // must not become eligible again when the clock catches up. The HMD
    // gyro lever-arm remains independent and poseTimeOffset is unchanged.
    const auto acceptedSample=fixtureTickMs;
    const auto e5Generation=g_kinectTiltMailbox.StableGeneration();
    h.UpdatePosition(h.m_px,h.m_py,h.m_pz,{-1.0f,0.0f,0.0f},acceptedSample,e5Generation);
    fixtureTickMs=acceptedSample+20;
    auto freshE5=h.GetPose();
    assert(freshE5.vecPosition[0]<h.m_px-0.01 && freshE5.poseTimeOffset==0.0);
    fixtureTickMs=acceptedSample+10;
    auto rolledE5=h.GetPose();
    assert(near(rolledE5.vecPosition[0],h.m_px) && near(rolledE5.vecVelocity[0],lever.x));
    fixtureTickMs=acceptedSample+25;
    auto sameE5=h.GetPose();
    assert(near(sameE5.vecPosition[0],h.m_px) && near(sameE5.vecVelocity[0],lever.x));
    h.UpdatePosition(h.m_px,h.m_py,h.m_pz,{-1.0f,0.0f,0.0f},acceptedSample+1,e5Generation);
    assert(h.GetPose().vecPosition[0]<h.m_px-0.01);
    h.UpdatePosition(h.m_px,h.m_py,h.m_pz,{-0.9f,0.0f,0.0f},acceptedSample+1,e5Generation);
    auto conflictE5=h.GetPose();
    assert(near(conflictE5.vecPosition[0],h.m_px)&&near(conflictE5.vecVelocity[0],lever.x));
    h.UpdatePosition(h.m_px,h.m_py,h.m_pz,{-1.0f,0.0f,0.0f},acceptedSample+1,e5Generation);
    assert(near(h.GetPose().vecPosition[0],h.m_px));
    h.UpdatePosition(h.m_px,h.m_py,h.m_pz,{-1.0f,0.0f,0.0f},acceptedSample+2,e5Generation);
    assert(h.GetPose().vecPosition[0]<h.m_px-0.01);
    g_optInLatencyAlign=false;g_neckOffsetMeters=.09f;
    fixtureTickMs=h.m_headVelocityMs-30;
    h.HoldHeadVelocity();
    assert(!h.m_headVelocityTiltGeneration);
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

static vrfusion::KinectSensorSelector g_kinectSensorSelector;
''' + desktop_v2 + r'''
static void testDesktopV2() {
    using namespace vrfusion;
    const std::string nonce="0123456789abcdef",epoch=nonce+nonce;
    const std::string query="GET_FBT_DESKTOP_V2 "+nonce;
    const std::string prefix="FBT_FREEZE_DESKTOP_V2 "+nonce+" "+epoch+" ";
    const std::string confirm=" CONFIRM_HEADSET_REMOVED";
    const std::string unavailable="FBT_DESKTOP_V2:"+nonce+",UNAVAILABLE";
    auto reply=[](const std::string& command,bool local=true) {
        return DesktopV2Reply(ParseDriverCommand(command),local);
    };
    const auto select=[](const std::string& token) {
        KinectInventory inventory{};
        inventory.complete=true;inventory.count=1;inventory.entries[0]={L"fixture",true};
        g_kinectSensorSelector={};
        g_kinectSensorSelector.Observe(inventory,token);
        assert(!g_kinectSensorSelector.ActiveRoute().slot);
        assert(!g_kinectSensorSelector.CommitPending(inventory,{}).empty());
        g_kinectSensorSelector.Finish(true);
        g_kinectSelectedActive=true;
    };
    fixtureTickMs=1000;
    assert(reply(query)==unavailable);
    select(epoch);
    const auto owner=g_kinectSensorSelector.ActiveRoute();
    assert(owner.slot==1&&reply(query)==unavailable);
    // Actual production auto ownership helpers; identical tick replacement and
    // cancel/rebegin cannot accept a frame captured before the new request.
    const FbtLengths lengths{.20f,.30f,.15f,.15f,.40f,.35f,.28f,.30f};
    FbtAutoPose physical{};physical.head={0,1.65f,0};
    physical.joints={{{0,.90f,0},{0,1.20f,0},{-.12f,.03f,0},{.12f,.03f,0},
        {-.12f,.49f,0},{.12f,.49f,0},{-.46f,1.40f,0},{.46f,1.40f,0}}};
    physical.proximal={{{0,1.20f,0},{0,1.40f,0},{-.12f,.10f,0},{.12f,.10f,0},
        {-.12f,.90f,0},{.12f,.90f,0},{-.20f,1.40f,0},{.20f,1.40f,0}}};
    assert(ValidFbtAutoTpose(physical,false));
    FbtProfile profile{};const auto initialProfile=profile;
    const auto beginAuto=[&](const FbtAvatarTargets* target=nullptr) {
        std::lock_guard<std::mutex> sensorLock(g_kinectSensorMutex);
        std::lock_guard<std::mutex> settings(g_fbtSettingsMutex);
        std::lock_guard<std::mutex> fbtLock(g_fbtMutex);
        return std::string(BeginFbtAutoLocked(target));
    };
    const auto observeAuto=[&](uint64_t token,uint64_t sample) {
        std::lock_guard<std::mutex> sensorLock(g_kinectSensorMutex);
        std::lock_guard<std::mutex> fbtLock(g_fbtMutex);
        return AcceptFbtAutoFrameLocked(token,sample,true,lengths,profile,physical,nullptr);
    };
    assert(!PendingFbtAutoGeneration());
    assert(beginAuto()=="OK");const auto firstAuto=PendingFbtAutoGeneration();assert(firstAuto);
    assert(!observeAuto(firstAuto,fixtureTickMs-1)&&g_fbtAuto.count==0);
    FbtAvatarTargets avatarTarget{};
    assert(beginAuto(&avatarTarget)=="OK");const auto secondAuto=PendingFbtAutoGeneration();
    assert(secondAuto!=firstAuto&&g_fbtAuto.avatarMode);
    assert(!observeAuto(firstAuto,fixtureTickMs)&&g_fbtAuto.count==0);
    {std::lock_guard<std::mutex> fbtLock(g_fbtMutex);InvalidateFbtProfileWriteLocked();g_fbtAuto={};}
    assert(beginAuto()=="OK");const auto thirdAuto=PendingFbtAutoGeneration();assert(thirdAuto!=secondAuto);
    const auto revisionBeforeMalformed=g_fbtProfileRevision;
    assert(!ParseFbtAvatarTargets("VRFAV1:broken",avatarTarget));
    assert(PendingFbtAutoGeneration()==thirdAuto&&g_fbtProfileRevision==revisionBeforeMalformed);
    assert(!observeAuto(secondAuto,fixtureTickMs)&&g_fbtAuto.count==0);
    g_kinectSelectedActive=false;assert(!PendingFbtAutoGeneration()&&!observeAuto(thirdAuto,fixtureTickMs)&&g_fbtAuto.count==0);
    g_kinectSelectedActive=true;g_running=false;
    assert(!PendingFbtAutoGeneration()&&!observeAuto(thirdAuto,fixtureTickMs)&&g_fbtAuto.count==0);
    g_running=true;
    assert(!observeAuto(thirdAuto,fixtureTickMs)&&g_fbtAuto.count==1&&profile==initialProfile);
    const auto revisionBeforeExhaustion=g_fbtProfileRevision;
    g_fbtAutoCaptureSequence.last=UINT64_MAX;
    assert(beginAuto()=="ERROR:capture-generation-exhausted"&&g_fbtProfileRevision==revisionBeforeExhaustion&&PendingFbtAutoGeneration()==thirdAuto);
    const auto beforeRetire=g_fbtProfileRevision;
    {std::lock_guard<std::mutex> fbtLock(g_fbtMutex);BeginFbtProfileWriteLocked();}
    StopFbtProvider();assert(!g_fbtProfileSaving&&g_fbtProfileRevision!=beforeRetire&&!PendingFbtAutoGeneration());
    assert(!SaveFbtAutoCandidate(profile,beforeRetire,thirdAuto));
    g_running=true; // isolate subsequent original DesktopV2 fixture
    assert(!PendingFbtGeneration());
    const auto begin=[&]() {
        g_fbtFreeze.Begin(fixtureTickMs,true,owner,g_fbtCaptureSequence.Next());
        return PendingFbtGeneration();
    };
    FbtFreezeFrame frame{};
    frame.desktopValid=true;
    for(size_t i=0;i<8;i++){
        frame.proximal[i]={0,.2f,0};
        assert(BuildFbtFrame({1,0,0},{0,1,0},frame.axes[i]));
    }
    const auto first=begin();
    assert(first==1&&!AcceptFbtFrame(0,&frame,1000,true));
    assert(AcceptFbtFrame(first));
    g_fbtFreeze.Release();
    assert(!g_fbtFreeze.generation&&!g_fbtFreeze.route.slot);
    const auto second=begin();
    assert(second==2&&!AcceptFbtFrame(first)&&!AcceptFbtFrame(first,&frame,1000,true));
    assert(!g_fbtFreeze.count);
    g_kinectSelectedActive=false;
    assert(!AcceptFbtFrame(second)&&!AcceptFbtFrame(second,&frame,1000,true));
    g_kinectSelectedActive=true;
    for(unsigned i=0;i<6;++i) {
        fixtureTickMs=1000+i*30;
        assert(AcceptFbtFrame(second)&&AcceptFbtFrame(second,&frame,fixtureTickMs,true));
    }
    assert(g_fbtFreeze.DesktopAvailable()&&!PendingFbtGeneration());
    // Actual scoped preview handler: the same frozen ID with wrong route,
    // deadline or settings must never publish a comparison, and success is
    // observational only. This is the extracted production helper.
    const auto profiles=FormatFbtProfile(g_fbtProfile)+" "+FormatFbtOffsets(g_fbtOffsets);
    const auto previewArgs=epoch+" 1 77 1150 "+profiles+" "+profiles;
    const auto priorRenewal=g_fbtFreeze.renewedAt;
    const auto preview=FbtPreviewV2Reply(previewArgs,true);
    std::string expectedPreview="FBT_PREVIEW_V2:"+epoch+",1,77,1150";
    for(size_t i=0;i<8;i++)expectedPreview+=",0,0";
    assert(preview==expectedPreview&&g_fbtFreeze.renewedAt==priorRenewal);
    assert(FbtPreviewV2Reply(previewArgs,false)=="ERROR:local-only");
    assert(FbtPreviewV2Reply(std::string(32,'b')+previewArgs.substr(32),true)=="ERROR:stale-preview-v2");
    assert(FbtPreviewV2Reply(epoch+" 2"+previewArgs.substr(34),true)=="ERROR:stale-preview-v2");
    g_kinectSelectedActive=false;assert(FbtPreviewV2Reply(previewArgs,true)=="ERROR:stale-preview-v2");g_kinectSelectedActive=true;
    fixtureTickMs=1150+kFbtFreezeHoldMs;assert(FbtPreviewV2Reply(previewArgs,true)=="ERROR:stale-preview-v2");fixtureTickMs=1150;
    g_fbtProfileSaving=true;assert(FbtPreviewV2Reply(previewArgs,true)=="ERROR:stale-preview-v2");g_fbtProfileSaving=false;
    assert(g_fbtFreeze.renewedAt==priorRenewal&&g_fbtFreeze.status==FbtFreezeStatus::Frozen);
    const std::string tuple=nonce+","+epoch+",1,2,1150";
    const std::string lock=prefix+"1 2 1150"+confirm;
    const std::string ack="FBT_DESKTOP_ACK_V2:"+tuple+",";
    assert(reply(query)=="FBT_DESKTOP_V2:"+tuple+",300000,READY");
    assert(reply(query,false).empty()&&reply(lock,false).empty());
    for(const auto& malformed:{" "+query,"GET_FBT_DESKTOP_V2\t"+nonce," "+lock,lock+" "}) {
        const auto parsed=ParseDriverCommand(malformed);
        assert(IsDesktopV2Envelope(parsed,malformed)&&!parsed.valid&&reply(malformed).empty());
    }
    assert(!IsDesktopV2Envelope(ParseDriverCommand("GET_STAT"),"GET_STAT"));
    assert(ParseDriverCommand(query).loopbackOnly&&ParseDriverCommand(lock).loopbackOnly);
    assert(RequiresActiveKinectSensor(ParseDriverCommand(lock)));
    assert(!RequiresActiveKinectSensor(ParseDriverCommand("FBT_FREEZE_RELEASE")));
    for(const auto& bad:{query+" x",query+" ",std::string("GET_FBT_DESKTOP_V2 0000000000000000"),
            prefix+"0 2 1150"+confirm,prefix+"9 2 1150"+confirm,prefix+"1 0 1150"+confirm,
            prefix+"1 02 1150"+confirm,prefix+"1 2 01150"+confirm,prefix+"1 2 +1150"+confirm,
            prefix+"1 2 0"+confirm,prefix+"1 2 18446744073709551616"+confirm,
            prefix+"1 18446744073709551616 1"+confirm,lock+" x",lock+std::string(256,'x'),
            lock+std::string(1,'\0'),prefix+"1 2 1150",prefix+"1  2 1150"+confirm,
            "FBT_FREEZE_DESKTOP_V2 "+nonce+" "+std::string(32,'0')+" 1 2 1150"+confirm,
            "FBT_FREEZE_DESKTOP_V2 "+nonce+" "+std::string(32,'A')+" 1 2 1150"+confirm}) {
        assert(!ParseDriverCommand(bad).valid&&reply(bad).empty());
    }
    assert(ParseDriverCommand(prefix+"8 18446744073709551615 18446744073709551615"+confirm).valid);
    for(const auto& stale:{prefix+"2 2 1150"+confirm,prefix+"1 1 1150"+confirm,
            prefix+"1 2 1151"+confirm,"FBT_FREEZE_DESKTOP_V2 "+nonce+" "+std::string(32,'a')+" 1 2 1150"+confirm}) {
        const auto text=reply(stale);
        assert(text.size()>=6&&text.substr(text.size()-6)==",STALE");
    }
    assert(!g_fbtFreeze.desktopLocked&&g_fbtFreeze.renewedAt==1150);
    fixtureTickMs=1160;
    assert(reply(lock)==ack+"OK"&&g_fbtFreeze.renewedAt==1160);
    fixtureTickMs=1170;
    assert(reply(lock)==ack+"STALE"&&g_fbtFreeze.renewedAt==1160);
    assert(reply(query)=="FBT_DESKTOP_V2:"+tuple+",299990,LOCKED");
    g_fbtFreeze.Release();
    assert(reply(lock)==ack+"UNAVAILABLE"&&!g_fbtFreeze.desktopLocked);
    // Deliberately reuse the same tick; the new generation must fence the old request.
    const auto frozen=[&]() {
        begin();
        g_fbtFreeze.status=FbtFreezeStatus::Frozen;
        g_fbtFreeze.frozenAt=g_fbtFreeze.renewedAt=1150;
        g_fbtFreeze.snapshot.desktopValid=true;
    };
    frozen();
    assert(reply(lock)==ack+"STALE");
    const auto third=prefix+"1 3 1150"+confirm;
    g_kinectSensorSelector.Disconnect();
    assert(reply(query)==unavailable&&reply(third).find(",UNAVAILABLE")!=std::string::npos);
    select(std::string(32,'a'));
    assert(reply(query)==unavailable&&!g_fbtFreeze.desktopLocked);
    select(epoch);
    fixtureTickMs=1150+kFbtFreezeHoldMs;
    assert(reply(third).find(",UNAVAILABLE")!=std::string::npos&&g_fbtFreeze.status==FbtFreezeStatus::Expired);
    fixtureTickMs=1200;
    frozen();
    StopFbtProvider();
    assert(reply(query)==unavailable&&!g_fbtFreeze.generation&&!g_fbtFreeze.desktopLocked);
    FbtCaptureSequence exhausted{UINT64_MAX-1};
    assert(exhausted.Next()==UINT64_MAX&&!exhausted.Next()&&!exhausted.Next());
    g_running=true;g_kinectSelectedActive=false;g_kinectSensorSelector={};fixtureTickMs=1000;
}
''' + radar_globals + radar_lifecycle + r'''
static void testRadarLifecycleRetirement() {
    constexpr uint64_t now=1000;
    const auto fill=[&] {
        g_lastRadarFloorSampleMs=now;
        g_radarFloorPlane[0]=0.f;g_radarFloorPlane[1]=1.f;g_radarFloorPlane[2]=0.f;g_radarFloorPlane[3]=1.25f;
        g_lastObstacleSampleMs=now;g_nearestObstacleDist=.42f;
        g_lastDepthCoverageMs=now;std::fill_n(g_depthCoverage,3,80);
        std::fill_n(g_depthCoverage3x3,9,90);g_depthLowEdgeBits=3;
    };
    fill();g_kinectSelectedActive=true;g_kinectTracking=true;
    auto sample=ReadRadarTelemetry(now);
    assert(sample.floorAgeMs==0&&near(sample.floorDistM,1.25));
    assert(sample.obstacleAgeMs==0&&near(sample.obstacleDist,.42));
    assert(sample.depthCoverageAgeMs==0&&sample.depthCoverage[0]==80&&sample.depthCoverage3x3[8]==90&&sample.depthLowEdgeBits==3);
    // Body validity alone never renews the old obstacle sample.
    g_kinectTracking=false;sample=ReadRadarTelemetry(now);
    assert(sample.obstacleAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.obstacleDist==99);
    assert(sample.floorAgeMs==0&&sample.depthCoverageAgeMs==0);
    RetireRadarObstacleSample();g_kinectTracking=true;sample=ReadRadarTelemetry(now);
    assert(sample.obstacleAgeMs==vrfusion::kUnknownFloorAgeMs);
    assert(sample.floorAgeMs==0&&sample.depthCoverageAgeMs==0);
    // Known selected retirement hides data immediately even before timestamp cleanup.
    fill();g_kinectSelectedActive=false;sample=ReadRadarTelemetry(now);
    assert(sample.floorAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.floorDistM==0&&sample.floorSideDeg==0);
    assert(sample.obstacleAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.obstacleDist==99);
    assert(sample.depthCoverageAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.depthCoverage[0]==-1&&sample.depthCoverage3x3[8]==-1&&sample.depthLowEdgeBits==0);
    RetireRadarSensorSamples();g_kinectSelectedActive=true;sample=ReadRadarTelemetry(now);
    assert(sample.floorAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.obstacleAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.depthCoverageAgeMs==vrfusion::kUnknownFloorAgeMs);
    assert(g_lastRadarFloorSampleMs==0&&g_lastObstacleSampleMs==0&&g_lastDepthCoverageMs==0);
    for(int c:g_depthCoverage)assert(c==-1);
    for(int c:g_depthCoverage3x3)assert(c==-1);
    assert(g_depthLowEdgeBits==0);
    // Fresh aggregate is valid only on the current active sensor and stable tilt generation.
    int cells[9]={};
    for(uint64_t i=0;i<8;++i)assert(g_depthStability.Observe(now+i*110,now+i*110,0,cells));
    assert(ReadDepthStability(now+770,0));assert(!ReadDepthStability(now+770,1));
    vrfusion::KinectActiveRoute pairRoute;pairRoute.slot=1;pairRoute.epoch.fill('a');
    for(uint64_t i=0;i<8;++i){assert(g_depthPair.Skeleton(pairRoute,3,0,false,1000+i,now+i*80));assert(g_depthPair.Depth(pairRoute,0,false,1000+i,now+i*80+1));}
    assert(g_depthPair.Read(pairRoute,0,false,now+561));
    RetireDepthPair();assert(!g_depthPair.Read(pairRoute,0,false,now+561));
    g_kinectSelectedActive=false;assert(!ReadDepthStability(now+770,0));
    RetireRadarSensorSamples();g_kinectSelectedActive=true;assert(!ReadDepthStability(now+770,0));
    fill();sample=ReadRadarTelemetry(now+1);
    assert(sample.floorAgeMs==1&&sample.obstacleAgeMs==1&&sample.depthCoverageAgeMs==1);
    sample=ReadRadarTelemetry(now+999);
    assert(sample.floorAgeMs==999&&sample.obstacleAgeMs==999&&sample.depthCoverageAgeMs==999);
    sample=ReadRadarTelemetry(now+1000);
    assert(sample.floorAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.obstacleAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.depthCoverageAgeMs==vrfusion::kUnknownFloorAgeMs);
    assert(sample.floorDistM==0&&sample.obstacleDist==99&&sample.depthCoverage[0]==-1&&sample.depthCoverage3x3[8]==-1&&sample.depthLowEdgeBits==0);
    // Depth is independent of valid floor or body; a measured zero is not unknown.
    g_lastRadarFloorSampleMs=0;g_kinectTracking=false;g_depthCoverage[0]=0;g_depthCoverage3x3[8]=0;
    sample=ReadRadarTelemetry(now+1);
    assert(sample.floorAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.obstacleAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.depthCoverageAgeMs==1&&sample.depthCoverage[0]==0&&sample.depthCoverage3x3[8]==0);
    fill();sample=ReadRadarTelemetry(now-1);
    assert(sample.floorAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.obstacleAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.depthCoverageAgeMs==vrfusion::kUnknownFloorAgeMs);
    g_running=false;sample=ReadRadarTelemetry(now);
    assert(sample.floorAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.obstacleAgeMs==vrfusion::kUnknownFloorAgeMs&&sample.depthCoverageAgeMs==vrfusion::kUnknownFloorAgeMs);
    g_running=true;RetireRadarSensorSamples();g_kinectSelectedActive=false;g_kinectTracking=false;
    std::array<char,8> submissions{'V','I','F','H','D','L','-','V'};
    assert(g_fbtSubmission.Commit(now,now+1,submissions));assert(ReadFbtSubmission(now+1));
    g_running=false;assert(!ReadFbtSubmission(now+1));g_fbtSubmission.Reset();g_running=true;
    assert(!ReadFbtSubmission(now+1));
    RetireSoleReference();assert(!ReadSoleReference({},0,now+1));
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
              bool hmdLive = true, bool explicitConfirm = false, bool yawBasisStable = true) {
    const auto previousCorrection=g_hmdYawCorrectionRad.exchange(correction);
    SetHmdYawConfirmationEnabled(enabled);
    fixtureTickMs += 20;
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
    if (explicitConfirm) {
        fixtureTickMs += 10;
        ConfirmHmdYawNeutral(hmdYawEpoch,fixtureTickMs,inputHmdYaw,hmdLive);
    }
    return g_hmdYawCorrectionRad.exchange(previousCorrection);
}
static void testYawEpoch() {
    FakeHmd h;
    ResetHmdYawCorrection();
    fixtureTickMs += 20;
    const auto initial=SnapshotHmdYawCorrection();
    ObserveHmdYawNeutral(initial.epoch,.15f,0,true);
    assert(HmdYawNeutralReady(fixtureTickMs));
    fixtureTickMs += 10;
    assert(h.ConfirmNeutralYawClick(fixtureTickMs,true));
    const auto applied=SnapshotHmdYawCorrection();
    assert(applied.epoch!=initial.epoch&&near(applied.radians,.15f));
    double mag=0;bool live=false;uint64_t observed=0;
    const auto corrected=h.GetRawRotation(mag,live,&observed);
    assert(observed==applied.epoch&&corrected.y!=0);
    std::thread resetter([]{ResetHmdYawCorrection();});resetter.join();
    const auto reset=SnapshotHmdYawCorrection();
    assert(reset.radians==0&&reset.epoch!=observed);
    fixtureTickMs += 20;
    ObserveHmdYawNeutral(observed,.15f,0,true); // stale producer must not repopulate candidate
    assert(!HmdYawNeutralReady(fixtureTickMs));
    assert(!ConfirmHmdYawNeutral(observed,fixtureTickMs,0,true));
    assert(SnapshotHmdYawCorrection().radians==0);
    const auto fresh=h.GetRawRotation(mag,live,&observed);
    assert(fresh.y==0&&observed==reset.epoch);
    ObserveHmdYawNeutral(observed,.15f,0,true);
    fixtureTickMs += 10;
    assert(ConfirmHmdYawNeutral(observed,fixtureTickMs,0,true));
    ResetHmdYawCorrection();
}
static void testNeutralYawClickQuality() {
    // Exercise the real production CVRFusionHMD::ConfirmNeutralYawClick method.
    // Motion and tilt are changed after a ready observation, not just at observation time.
    for(int caseId=0;caseId<4;++caseId){
        FakeHmd h;ResetHmdYawCorrection();fixtureTickMs+=20;
        const auto initial=SnapshotHmdYawCorrection();
        ObserveHmdYawNeutral(initial.epoch,.15f,0,true);
        assert(HmdYawNeutralReady(fixtureTickMs));
        if(caseId==0) h.m_imu.sample.gx=.2f;
        else if(caseId==3) {
            // Production decoder retains a valid quaternion and clamps
            // rate outliers to zero; zero must not imply physical stillness.
            h.m_imu.gyroUsable=false;
            double mag=0;bool live=false;
            const auto raw=h.GetRawRotation(mag,live);
            assert(live&&std::isinf(mag)&&near(raw.w,1));
            const auto pose=h.GetPose();
            assert(pose.poseIsValid&&near(pose.qRotation.w,1));
            for(int i=0;i<3;++i)assert(near(pose.vecAngularVelocity[i],0));
        } else {
            const float angle=caseId==1?.8f:-.8f;
            h.m_imu.sample.qw=std::cos(angle/2);
            h.m_imu.sample.qx=std::sin(angle/2);
        }
        fixtureTickMs+=10;const auto click=fixtureTickMs;
        assert(!h.ConfirmNeutralYawClick(click,true));
        assert(!HmdYawNeutralReady(fixtureTickMs));
        assert(near(SnapshotHmdYawCorrection().radians,0));
        // Recover quality, but the burned click must not become a queued action.
        h.m_imu.gyroUsable=true;h.m_imu.sample.gx=0;h.m_imu.sample.qw=1;h.m_imu.sample.qx=0;
        fixtureTickMs+=10;ObserveHmdYawNeutral(initial.epoch,.15f,0,true);
        assert(!h.ConfirmNeutralYawClick(click,true));
        fixtureTickMs+=10;
        assert(h.ConfirmNeutralYawClick(fixtureTickMs,true));
        assert(near(SnapshotHmdYawCorrection().radians,.15f));
    }
    ResetHmdYawCorrection();
}
static void testYaw() {
    // A held intentional +8 degree look must remain untouched, no matter how
    // many stationary observations arrive.
    float correction=0;
    for (int i=0;i<1000;++i) correction=yawStep(correction,0,.13962634f);
    assert(near(correction,0));
    // Explicit neutral confirmation (operator actually faces forward) can
    // correct the same indistinguishable residual, without automatic drift inference.
    assert(near(yawStep(0,.15f,0,0,true,false,true,true,true),.15f));
    assert(near(yawStep(0, .3f, 0,0,true,false,true,true,true), 0)); // large residual rejected
    assert(near(yawStep(0, .1f, 0, .10f,true,false,true,true,true),0)); // motion
    assert(near(yawStep(0, .1f, 0,0,false,false,true,true,true),0)); // missing skeleton
    assert(near(yawStep(0, .1f, 0,0,true,true,true,true,true),0)); // back-facing
    assert(near(yawStep(0, .1f, 0,0,true,false,false,true,true),0)); // disabled
    assert(near(yawStep(0, .1f, 0,0,true,false,true,false,true),0)); // stale phone
    assert(near(yawStep(0, .1f, 0,0,true,false,true,true,true,false),0)); // changed body/basis
    assert(near(yawStep(0, 3.13f,-3.13f,0,true,false,true,true,true),6.26f-6.28318530f));
    assert(near(yawStep(.35f,.45f,0,0,true,false,true,true,true),.35f)); // bounded
    assert(near(yawStep(-.35f,-.45f,0,0,true,false,true,true,true),-.35f));
}
static void testNeutralYawOneShot() {
    using vrfusion::NeutralYawConfirmation;
    NeutralYawConfirmation g;
    float correction=0;
    constexpr uint64_t epoch=42;
    g.Invalidate(1000);
    g.Observe(epoch,1010,0,.13962634f,true);
    assert(!g.Confirm(epoch,1000,1011,.13962634f,true,correction)); // equal to reset
    assert(!g.Confirm(epoch,999,1011,.13962634f,true,correction)); // pre-reset
    assert(!g.Confirm(epoch,1012,1011,.13962634f,true,correction)); // future
    assert(!g.Confirm(epoch,1010,1011,.13962634f,true,correction)); // equal sample; no pre-click proof
    assert(near(correction,0));
    g.Observe(epoch,1020,0,.13962634f,true);
    g.Observe(epoch,1030,0,.13962634f,true); // post-click observation may only validate movement
    assert(g.Confirm(epoch,1025,1031,.13962634f,true,correction));
    assert(near(correction,-.13962634f));
    g.Observe(epoch+1,1040,0,0,true);
    assert(!g.Confirm(epoch+1,1025,1041,0,true,correction)); // duplicate click in newer observation
    g.Invalidate(1100);
    g.Observe(epoch+1,1110,0,0,true);
    assert(!g.Confirm(epoch+1,1210,1211,0,true,correction)); // stale candidate
    g.Observe(epoch+1,1220,0,0,true);
    assert(!g.Confirm(epoch+1,1221,1421,0,true,correction)); // delayed click
    g.Observe(epoch+1,1430,0,0,true);
    g.Observe(epoch+1,1440,.08f,.08f,true);
    assert(!g.Confirm(epoch+1,1435,1441,.08f,true,correction)); // body turned after click
    g.Observe(epoch+1,1450,0,0,true);
    g.Observe(epoch+1,1460,0,.08f,true);
    g.Observe(epoch+1,1470,0,0,true);
    assert(!g.Confirm(epoch+1,1455,1471,0,true,correction)); // intermediate excursion even if returned
    g.Observe(epoch+1,1480,0,0,true);
    g.Observe(epoch+1,1490,0,0,false); // skeleton lost
    g.Observe(epoch+1,1500,0,0,true);
    assert(!g.Confirm(epoch+1,1485,1501,0,true,correction)); // cannot use later reacquisition
    assert(!g.Confirm(epoch+1,1501,1502,0,false,correction)); // current IMU stale
    assert(near(correction,-.13962634f));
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
    using A=PhoneFrameCursor::WriteAdmission;
    assert(PhoneFrameCursor::AdmitWrite(true,false,2,2,true,1000,101000)==A::Ready);
    assert(PhoneFrameCursor::AdmitWrite(true,false,2,2,true,1000,101001)==A::StaleScene);
    assert(PhoneFrameCursor::AdmitWrite(true,false,2,2,true,0,101001)==A::StaleScene);
    assert(PhoneFrameCursor::AdmitWrite(true,false,2,2,true,1001,1000)==A::StaleScene);
    assert(PhoneFrameCursor::AdmitWrite(true,false,2,2,false,0,101001)==A::Ready);
    assert(PhoneFrameCursor::AdmitWrite(true,false,2,3,false,0,101001)==A::Retired);
    assert(PhoneFrameCursor::AdmitWrite(true,true,2,2,true,1000,1001)==A::Retired);
    assert(PhoneFrameCursor::AdmitWrite(false,false,2,2,true,1000,1001)==A::Stopped);
}


using VRInputComponentHandle_t = uint64_t;
constexpr auto k_ulInvalidInputComponentHandle = uint64_t(0);
struct FakeVRInput {
    unsigned writes=0; bool latest=true;
    VRInputComponentHandle_t failHandle=0;
    vr::EVRInputError failCode=vr::VRInputError_InvalidHandle;
    vr::EVRInputError afterCallbackCode=vr::VRInputError_None;
    void (*onUpdate)(VRInputComponentHandle_t)=nullptr;
    float values[64]{};
    vr::EVRInputError UpdateBooleanComponent(VRInputComponentHandle_t handle, bool present, double){
        ++writes; assert(handle<64); if(handle==failHandle)return failCode;
        latest=present;values[handle]=present?1.0f:0.0f;
        const auto result=afterCallbackCode;
        if(onUpdate)onUpdate(handle);
        return result;
    }
    vr::EVRInputError UpdateScalarComponent(VRInputComponentHandle_t handle,float value,double){
        ++writes; assert(handle<64); if(handle==failHandle)return vr::VRInputError_InvalidHandle;
        values[handle]=value;
        if(onUpdate)onUpdate(handle);
        return VRInputError_None;
    }
};
static FakeVRInput testInput;
static bool testInputAvailable=true;
static FakeVRInput* VRDriverInput(){return testInputAvailable?&testInput:nullptr;}
struct FakePresenceHmd {
    std::atomic<bool> m_activated{true};bool m_userPresent=true;
    VRInputComponentHandle_t m_hProximity=1;
    uint64_t m_proximityGeneration=1,m_proximityRevision=0;
    bool m_proximityPending=false,m_proximityInFlight=false;
    vrfusion::InputPublishRetry m_proximityRetry;
    std::mutex m_mutex;
    PhoneStandbyActivity m_phoneActivity;
    struct {PhoneFrameGate gate;void SetPhoneStandby(PhoneFrameGate::Reason r,bool asleep){gate.Set(r,asleep);}} m_mirrorPresenter;
''' + presence + r'''
    void ActivateFake(VRInputComponentHandle_t handle,uint64_t now){
        uint64_t generation;
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            m_activated=false;
            generation=BeginProximityActivationLocked();
            m_userPresent=false;m_phoneActivity.ClearPresence();
            m_mirrorPresenter.SetPhoneStandby(PhoneFrameGate::Reason::Presence,true);
            CompleteProximityActivationLocked(generation,handle);
        }
        if(generation)PublishProximityAttempt(now,generation);
        m_activated=true;
    }
    void DeactivateFake(){
        std::lock_guard<std::mutex> lk(m_mutex);
        RetireProximityLocked();m_activated=false;
    }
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
static FakePresenceHmd* callbackPresence=nullptr;
static void testPresencePublicationRetry(){
    using Reason=PhoneFrameGate::Reason;
    testInput={};testInputAvailable=true;
    // Genuine transient rejection: local frame gate blacks immediately, same
    // desired value retries only at the existing 100 ms boundary.
    {
        FakePresenceHmd h;h.m_phoneActivity.Reset(100);
        testInput.failHandle=1;testInput.failCode=vr::VRInputError_IPCError;
        h.RefreshPhonePresence(20100);
        assert(!h.m_userPresent&&(h.m_mirrorPresenter.gate.Epoch()&1)&&testInput.latest&&testInput.writes==1);
        const auto asleep=h.m_mirrorPresenter.gate.Epoch();
        testInput.failHandle=0;
        h.RefreshPhonePresence(20199);assert(testInput.writes==1);
        h.RefreshPhonePresence(20200);assert(testInput.writes==2&&!testInput.latest&&h.m_mirrorPresenter.gate.Epoch()==asleep);
        h.RefreshPhonePresence(20300);assert(testInput.writes==2);
    }
    // Initial false write is subject to identical retry rules, and a new desired
    // value overrides an older failed false publication immediately.
    {
        testInput={};FakePresenceHmd h;testInput.failHandle=1;testInput.failCode=vr::VRInputError_IPCError;
        h.ActivateFake(1,100);assert(testInput.writes==1&&testInput.latest);
        testInput.failHandle=0;h.RefreshPhonePresence(199);assert(testInput.writes==1);
        h.RefreshPhonePresence(200);assert(testInput.writes==2&&!testInput.latest);
        testInput.failHandle=1;h.ActivateFake(1,300);assert(testInput.writes==3);
        testInput.failHandle=0;h.m_phoneActivity.Reset(301);
        h.RefreshPhonePresence(301);assert(testInput.writes==4&&testInput.latest&&!h.m_proximityInFlight);
        h.RefreshPhonePresence(302);assert(testInput.writes==4);
    }
    // Temporarily unavailable runtime interface is retried only when valid handle
    // exists. Explicit invalid handle/device is retired, not blindly reused.
    {
        testInput={};FakePresenceHmd h;testInputAvailable=false;h.ActivateFake(1,100);
        assert(testInput.writes==0);testInputAvailable=true;
        h.RefreshPhonePresence(199);assert(testInput.writes==0);
        h.RefreshPhonePresence(200);assert(testInput.writes==1&&!testInput.latest);
        h.ActivateFake(k_ulInvalidInputComponentHandle,300);h.m_phoneActivity.Reset(301);
        h.RefreshPhonePresence(301);assert(testInput.writes==1&&!(h.m_mirrorPresenter.gate.Epoch()&1));
        testInput.failHandle=1;testInput.failCode=vr::VRInputError_InvalidHandle;
        h.ActivateFake(1,400);assert(testInput.writes==2&&h.m_hProximity==k_ulInvalidInputComponentHandle);
        testInput.failHandle=0;h.RefreshPhonePresence(600);assert(testInput.writes==2);
    }
    // Reentrant desired ABA during an entered Update must not start another
    // native call, or let its stale completion acknowledge the latest revision.
    {
        testInput={};FakePresenceHmd h;h.m_phoneActivity.Reset(100);callbackPresence=&h;
        testInput.onUpdate=[](VRInputComponentHandle_t){
            testInput.onUpdate=nullptr;
            assert(callbackPresence->m_proximityInFlight); // no pose mutex held
            callbackPresence->m_phoneActivity.Reset(20101);callbackPresence->RefreshPhonePresence(20101);
            callbackPresence->m_phoneActivity.ClearPresence();callbackPresence->RefreshPhonePresence(20102);
            assert(testInput.writes==1);
        };
        h.RefreshPhonePresence(20100);assert(!h.m_proximityInFlight&&h.m_proximityPending&&testInput.writes==1);
        h.RefreshPhonePresence(20103);assert(testInput.writes==2&&!testInput.latest&&!h.m_proximityPending);
        h.RefreshPhonePresence(20104);assert(testInput.writes==2);
    }
    // In-flight old activation cannot block local state or acknowledge/re-enter
    // publication on a newly activated same numerical handle.
    {
        testInput={};FakePresenceHmd h;h.m_phoneActivity.Reset(100);callbackPresence=&h;
        testInput.onUpdate=[](VRInputComponentHandle_t){
            testInput.onUpdate=nullptr;
            callbackPresence->DeactivateFake();
            callbackPresence->ActivateFake(1,20101); // same handle, new generation
            callbackPresence->m_phoneActivity.Reset(20102);callbackPresence->RefreshPhonePresence(20102);
            assert(testInput.writes==1&&callbackPresence->m_proximityInFlight&&callbackPresence->m_proximityPending);
        };
        h.RefreshPhonePresence(20100);
        assert(!h.m_proximityInFlight&&h.m_proximityPending&&h.m_userPresent&&testInput.writes==1&&!testInput.latest);
        h.RefreshPhonePresence(20103);assert(testInput.writes==2&&testInput.latest&&!h.m_proximityPending);
        h.RefreshPhonePresence(20104);assert(testInput.writes==2);
    }
    // Invalidity is activation-owned even when a desired revision changes
    // inside the call. A stale completion from a retired activation must
    // never retire its replacement, even when the numeric handle is reused.
    for(const auto invalidCode:{vr::VRInputError_InvalidHandle,vr::VRInputError_InvalidDevice}){
        testInput={};FakePresenceHmd h;h.m_phoneActivity.Reset(100);callbackPresence=&h;
        testInput.afterCallbackCode=invalidCode;
        testInput.onUpdate=[](VRInputComponentHandle_t){
            testInput.onUpdate=nullptr;
            callbackPresence->m_phoneActivity.Reset(20101);callbackPresence->RefreshPhonePresence(20101);
            assert(callbackPresence->m_proximityPending&&testInput.writes==1);
        };
        h.RefreshPhonePresence(20100);
        assert(h.m_userPresent&&!(h.m_mirrorPresenter.gate.Epoch()&1));
        assert(!h.m_proximityInFlight&&!h.m_proximityPending&&h.m_hProximity==k_ulInvalidInputComponentHandle);
        testInput.afterCallbackCode=vr::VRInputError_None;
        h.RefreshPhonePresence(20200);assert(testInput.writes==1);
        testInput={};FakePresenceHmd replacement;replacement.m_phoneActivity.Reset(100);callbackPresence=&replacement;
        testInput.afterCallbackCode=invalidCode;
        testInput.onUpdate=[](VRInputComponentHandle_t){
            testInput.onUpdate=nullptr;
            callbackPresence->DeactivateFake();
            callbackPresence->ActivateFake(1,20101);
            callbackPresence->m_phoneActivity.Reset(20102);callbackPresence->RefreshPhonePresence(20102);
            assert(callbackPresence->m_proximityPending&&testInput.writes==1);
        };
        replacement.RefreshPhonePresence(20100);
        assert(!replacement.m_proximityInFlight&&replacement.m_proximityPending&&replacement.m_hProximity==1);
        testInput.afterCallbackCode=vr::VRInputError_None;
        replacement.RefreshPhonePresence(20103);assert(testInput.writes==2&&testInput.latest&&!replacement.m_proximityPending);
    }
    // A delayed Create result stages only its matching generation.
    {
        testInput={};FakePresenceHmd h;
        uint64_t staleGeneration;
        {
            std::lock_guard<std::mutex> lk(h.m_mutex);
            staleGeneration=h.BeginProximityActivationLocked();
        }
        h.DeactivateFake();h.ActivateFake(2,100);
        h.m_phoneActivity.Reset(101);h.RefreshPhonePresence(101);
        {
            std::lock_guard<std::mutex> lk(h.m_mutex);
            h.CompleteProximityActivationLocked(staleGeneration,1);
        }
        assert(h.m_hProximity==2&&h.m_userPresent&&!(h.m_mirrorPresenter.gate.Epoch()&1));
        h.RefreshPhonePresence(102);assert(testInput.writes==2&&testInput.latest);
    }
    // Independent runtime/device reasons are not cleared by a proximity wake retry.
    {
        testInput={};FakePresenceHmd h;h.ActivateFake(1,100);
        h.m_mirrorPresenter.gate.Set(Reason::Runtime,true);h.m_mirrorPresenter.gate.Set(Reason::Device,true);
        const auto asleep=h.m_mirrorPresenter.gate.Epoch();
        h.m_phoneActivity.Reset(101);h.RefreshPhonePresence(101);
        assert(testInput.latest&&h.m_mirrorPresenter.gate.Epoch()==asleep);
        h.m_mirrorPresenter.gate.Set(Reason::Runtime,false);assert(h.m_mirrorPresenter.gate.Epoch()==asleep);
        h.m_mirrorPresenter.gate.Set(Reason::Device,false);assert(h.m_mirrorPresenter.gate.Epoch()!=asleep);
    }
    callbackPresence=nullptr;testInput={};testInputAvailable=true;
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
    int gripPressedEdges=0, gripReleasedEdges=0, throwHistoryResets=0;
    uint64_t lastGripEdgeMs=0;
    void ResetThrowHistory(){ ++throwHistoryResets; }
    void HandleGripEdge(bool pressed, bool released, uint64_t nowMs){
        if(pressed) ++gripPressedEdges;
        if(released) ++gripReleasedEdges;
        lastGripEdgeMs=nowMs;
    }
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
    assert(PublishGamepadInputs(pressed,-1)); assertInputs(0.0f);
    const auto disconnectedWrites=testInput.writes;
    assert(PublishGamepadInputs(pressed,-1)); assert(testInput.writes==disconnectedWrites);
    PublishGamepadInputs(pressed,1); assertInputs(1.0f);
    // Remapping must still take effect without any new input packet.
    SetLegacyPadAxis(0,0,-1,true);
    PublishGamepadInputs(pressed,1);
    assert(testInput.values[left.m_joyX]==-1.0f);
    assert(testInput.values[right.m_joyX]==1.0f);
    SetLegacyPadAxis(0,0,1,true);
    PublishGamepadInputs(pressed,1);assertInputs(1.0f);
    // Normal worker retirement must release held buttons, scalar axes and
    // touches, and retire status even if no subsequent XInput poll occurs.
    g_lastPadMask.store(0xffff);g_activePadSlot.store(1);
    RetireGamepadInputs();assertInputs(0.0f);assert(g_lastPadMask.load()==0&&g_activePadSlot.load()==-1);
    // A previous failed neutral is dirty but still within the 100ms retry
    // delay. Terminal force must repair using neutral, never failed old input.
    fixtureTickMs=1000;PublishGamepadInputs(pressed,1);assertInputs(1.0f);
    testInput.failHandle=left.m_trigger;
    fixtureTickMs=1010;assert(!PublishGamepadInputs(pressed,-1));
    assert(testInput.values[left.m_trigger]==1.0f&&testInput.values[left.m_triggerAxis]==0.0f);
    const auto pendingWrites=testInput.writes;
    testInput.failHandle=0;fixtureTickMs=1011;assert(!PublishGamepadInputs(pressed,-1));
    assert(testInput.writes==pendingWrites&&testInput.values[left.m_trigger]==1.0f);
    RetireGamepadInputs();assertInputs(0.0f);assert(testInput.writes>pendingWrites);
    assert(PublishGamepadInputs(pressed,-1)); // clean neutral skip is positive
    right.m_activated=false;assert(!PublishGamepadInputs(pressed,-1));right.m_activated=true;
    g_ctrlRight=nullptr;assert(!PublishGamepadInputs(pressed,-1));
    g_ctrlLeft=nullptr;g_ctrlRight=nullptr;
}


static void testPadMappingSnapshot() {
    ResetPadMapDefaults();
    const auto initial=ReadPadMapping();
    assert(initial.axes[0]==0&&initial.axes[2]==2&&initial.invert[0]==1);
    // Exact legacy fields, including no inversion change when omitted and
    // SWAP's idempotence; reset preserves shaping as before.
    SetLegacyPadAxis(0,4,-1,true);
    SetLegacyPadAxis(0,5,1,false);
    SetPadStickSource(1,3);
    const auto beforeSwap=ReadPadMapping();
    assert(beforeSwap.axes[0]==5&&beforeSwap.invert[0]==-1&&beforeSwap.axes[2]==4&&beforeSwap.axes[3]==5);
    SetPadSwap(true);
    const auto swapped=ReadPadMapping();
    assert(swapped.version==beforeSwap.version+1&&swapped.swap&&swapped.leftSrc==2&&swapped.rightSrc==1);
    assert(swapped.axes[0]==4&&swapped.axes[1]==5&&swapped.axes[2]==5&&swapped.axes[3]==1);
    assert(swapped.invert[0]==1&&swapped.invert[2]==-1);
    SetPadSwap(true);assert(ReadPadMapping().version==swapped.version);
    SetPadSwap(false);
    const auto unswapped=ReadPadMapping();
    assert(unswapped.axes[0]==5&&unswapped.axes[2]==4&&unswapped.invert[0]==-1);
    SetPadShaping(0.2f,true);SetPadShaping(1.5f,false);
    const auto shaped=ReadPadMapping();
    SetPadShaping(-1.0f,true);SetPadShaping(std::numeric_limits<float>::quiet_NaN(),false);
    assert(ReadPadMapping().version==shaped.version);
    ResetPadMapDefaults();
    const auto reset=ReadPadMapping();
    assert(reset.version==shaped.version+1&&!reset.swap&&reset.leftSrc==1&&reset.rightSrc==2);
    assert(reset.axes[0]==0&&reset.invert[0]==1&&reset.deadzone==0.2f&&reset.sensitivity==1.5f);
    SetPadShaping(0.08f,true);SetPadShaping(1.0f,false);

    FakePadController left(1),right(32);
    g_ctrlLeft=&left;g_ctrlRight=&right;
    XINPUT_STATE pressed{};
    pressed.dwPacketNumber=8;pressed.Gamepad.wButtons=0xffff;
    pressed.Gamepad.sThumbLX=32767;pressed.Gamepad.sThumbRX=16384;
    const float rightExpected=(16384.0f/32767.0f-0.08f)/(1.0f-0.08f);
    const auto before=ReadPadMapping();
    // Remap inside the first controller's actual mock OpenVR call. Any
    // lock held across OpenVR would deadlock. Both controllers must
    // publish only values derived from the same pre-remap snapshot.
    testInput.onUpdate=+[](VRInputComponentHandle_t handle){
        assert(handle>=1&&handle<32);
        testInput.onUpdate=nullptr;
        {
            std::lock_guard<std::mutex> lock(g_padMapMutex);
            SetPadAxisLocked(0,2,-1,true);
            SetPadAxisLocked(2,0,-1,true);
        }
        SetLegacyPadButton(0,0);
    };
    PublishGamepadInputs(pressed,0);
    assert(testInput.onUpdate==nullptr);
    assert(testInput.values[left.m_joyX]==1.0f&&fabsf(testInput.values[right.m_joyX]-rightExpected)<1e-6f);
    assert(testInput.values[right.m_btnA]==1.0f);
    const auto after=ReadPadMapping();
    assert(after.version==before.version+3);
    assert(FormatPadMappingStatus(before,0,-1,65535)==
           "PAD:SLOT=0;REQ=-1;MASK=65535;SWAP=0;LSTK=1;RSTK=2;AXES=0,1,2,3;AINV=1,1,1,1;MAP=8,9,3,4,2,7,10,5,11,12,0,0,0,0,1,6");
    assert(FormatPadMappingStatus(after,0,-1,65535)==
           "PAD:SLOT=0;REQ=-1;MASK=65535;SWAP=0;LSTK=1;RSTK=2;AXES=2,1,0,3;AINV=-1,1,-1,1;MAP=0,9,3,4,2,7,10,5,11,12,0,0,0,0,1,6");
    // Identical XInput packet, but a new mapping revision must republish
    // both controllers; same revision thereafter does not resend.
    PublishGamepadInputs(pressed,0);
    assert(fabsf(testInput.values[left.m_joyX]+rightExpected)<1e-6f&&testInput.values[right.m_joyX]==-1.0f);
    assert(testInput.values[right.m_btnA]==0.0f);
    const auto writes=testInput.writes;
    PublishGamepadInputs(pressed,0);assert(testInput.writes==writes);
    RetireGamepadInputs();assert(testInput.values[left.m_joyX]==0.0f&&testInput.values[right.m_joyX]==0.0f);
    g_ctrlLeft=nullptr;g_ctrlRight=nullptr;
    ResetPadMapDefaults();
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

// The query method is extracted from the real HMD; the timing helper used
// here is exactly the production member, with no display or native timer.
struct FakeVirtualDisplay {
    VirtualVsyncTiming m_vsyncTiming;
''' + vsync_query + r'''
};
static void testVirtualVsyncTiming() {
    using namespace std::chrono;
    VirtualVsyncTiming timing;
    const auto at=[](int64_t us){return VirtualVsyncTiming::Clock::time_point{}+microseconds(us);};
    const auto initial=timing.Read();
    assert(!initial.active&&initial.counter==0&&initial.anchorNs==0);
    assert(!timing.Commit(initial,at(8333)));
    timing.Activate(at(100000));
    const auto old=timing.Read();
    assert(old.active&&old.counter==0&&VirtualVsyncTiming::Anchor(old)==at(100000));
    assert(timing.Commit(old,at(108333)));
    const auto next=timing.Read();
    assert(next.counter==1&&VirtualVsyncTiming::Anchor(next)==at(108333));
    assert(old.counter==0&&VirtualVsyncTiming::Anchor(old)==at(100000)); // immutable old pair
    assert(!timing.Commit(old,at(116666))); // concurrent waiter with old observation
    assert(!timing.Commit(next,at(108333))); // no forward scheduled target
    assert(VirtualVsyncTiming::PhaseSeconds(next,at(108332))==0.0f);
    assert(fabsf(VirtualVsyncTiming::PhaseSeconds(next,at(109333))-0.001f)<1e-7f);
    assert(fabsf(VirtualVsyncTiming::PhaseSeconds(next,at(128333))-
                 fmodf(0.020f,1.0f/120.0f))<1e-7f); // preserve late modulo phase
    timing.Deactivate();
    assert(!timing.Commit(next,at(116666))&&!timing.Read().active);
    timing.Activate(at(108333)); // even same anchor/counter cannot revive old wait
    const auto restarted=timing.Read();
    assert(restarted.active&&restarted.counter==1&&restarted.anchorNs==next.anchorNs);
    assert(restarted.generation!=next.generation&&!timing.Commit(next,at(116666)));
    assert(timing.Commit(restarted,at(116666))&&timing.Read().counter==2);

    // Independent writer and reader: every observed pair follows exactly
    // anchor=base+counter*period. The start barrier gives a known baseline.
    VirtualVsyncTiming samples;
    samples.Activate(at(500000));
    std::atomic<bool> go{false},done{false};
    std::thread writer([&]{
        while(!go.load())std::this_thread::yield();
        for(int i=1;i<=2000;++i){
            const auto prior=samples.Read();
            assert(samples.Commit(prior,at(500000+int64_t(i)*8333)));
        }
        done=true;
    });
    const auto coherent=[&]{
        const auto pair=samples.Read();
        assert(pair.active&&pair.counter<=2000);
        assert(pair.anchorNs==500000000+int64_t(pair.counter)*8333000);
    };
    coherent();go=true;
    while(!done.load()){coherent();std::this_thread::yield();}
    writer.join();coherent();assert(samples.Read().counter==2000);

    FakeVirtualDisplay display;
    const auto now=VirtualVsyncTiming::Clock::now();
    display.m_vsyncTiming.Activate(now);
    assert(display.m_vsyncTiming.Commit(display.m_vsyncTiming.Read(),now+microseconds(8333)));
    uint64_t counter=0;
    float phase=-1.0f;
    assert(display.GetTimeSinceLastVsync(&phase,&counter)&&counter==1);
    assert(phase>=0.0f&&phase<1.0f/120.0f);
    assert(display.GetTimeSinceLastVsync(nullptr,nullptr));
}

// Extract the actual capture retirement and handoff gates, using fake D3D
// allocation results and no Windows/SteamVR calls. Device-loss constants are
// also checked against the real DXGI headers in the production translation unit.
using HRESULT = uint32_t;
using SharedTextureHandle_t = uint64_t;
static constexpr HRESULT removed=0x887A0005u, hung=0x887A0006u, reset=0x887A0007u;
static constexpr HRESULT invalidCall=0x887A0001u;
static std::atomic<int64_t> g_phonePipeWriteStartedUs{0},g_phonePipeWriteEndedUs{0},g_phonePipeWriteDurationUs{-1};
static std::atomic<int64_t> g_phonePipeCaptureAgeUs{-1},g_phonePipeSceneFpsMilli{-1};
static std::atomic<uint64_t> g_phonePipeStaleDrops{0};
static std::atomic<int64_t> g_nativeSceneFpsMilli{-1},g_nativeSceneUs{0};
static std::atomic<uint64_t> g_nativePublished{0},g_nativeDrops{0},g_nativeSceneEpoch{0};
static std::atomic<int> g_viewportIpdShift{0};
static std::atomic<bool> g_kinectCamPipeActive{false};
static std::atomic<uint64_t> g_kinectCamSelection{4};
struct FakeCaptureSignal {int notifications=0;void notify_all(){++notifications;}void notify_one(){++notifications;}};
static FakeCaptureSignal g_kinectCamCv;
struct FakeCaptureLog {int notices=0;void Log(const char*){++notices;}};
static FakeCaptureLog captureLog;
static FakeCaptureLog* VRDriverLog(){return &captureLog;}
static int64_t fakePhoneNowUs=123;
static int64_t PhonePipeNowUs(){return fakePhoneNowUs;}
struct FakeCaptureCounts {std::atomic<uint64_t> present{0},overwritten{0};};
static FakeCaptureCounts g_capture;
static void CountCapture(std::atomic<uint64_t>& value){++value;}
struct D3D11_TEXTURE2D_DESC {
    uint32_t Width=0,Height=0,MipLevels=0,ArraySize=0,Format=0;
    struct {uint32_t Count=0;} SampleDesc;
    uint32_t Usage=0,CPUAccessFlags=0;
};
static constexpr uint32_t D3D11_USAGE_STAGING=3,D3D11_CPU_ACCESS_READ=0x20000u;
struct FakeCaptureTexture {int releases=0;void Release(){++releases;}};
struct FakeCaptureDevice {
    std::array<HRESULT,2> results{};
    std::array<FakeCaptureTexture,2> textures{};
    size_t calls=0;
    HRESULT CreateTexture2D(const D3D11_TEXTURE2D_DESC* desc,void*,FakeCaptureTexture** out){
        assert(calls<results.size()&&desc->Width==2160&&desc->Height==1080&&desc->SampleDesc.Count==1);
        const size_t i=calls++;
        *out=results[i]==0?&textures[i]:nullptr;
        return results[i];
    }
};
struct ID3D11DeviceContext {};
struct ID3D11Texture2D {};
struct IDXGIKeyedMutex {};
struct FakeNativeProducer {
    HRESULT result=0;
    bool mapping=false,mappingAfter=false,initialized=false;
    int calls=0,closes=0,updates=0;
    int copies=0;
    HRESULT copyResult=0;
    bool copied=false;
    uint64_t updatedEpoch=0;
    bool HasMapping(){return mapping;}
    bool Init(FakeCaptureDevice*,uint64_t,vrfusion::CaptureDeviceLossObservation<HRESULT>* loss){
        assert(loss);++calls;loss->Reset();loss->Observe(result);mapping=mappingAfter;
        return initialized;
    }
    void Close(){++closes;mapping=false;}
    void UpdateEpoch(uint64_t epoch){++updates;updatedEpoch=epoch;}
    bool Copy(ID3D11DeviceContext*,ID3D11Texture2D*,uint64_t,int,bool,
              IDXGIKeyedMutex*,vrfusion::CaptureDeviceLossObservation<HRESULT>* loss){
        assert(loss);++copies;loss->Reset();loss->Observe(copyResult);return copied;
    }
};
struct CaptureLossFixture {
    std::atomic<bool> m_running{true},m_nativeActive{false};
    std::mutex m_presentMutex,m_frameMutex;
    vrfusion::PresentCadence m_presentCadence;
    vrfusion::render_evidence::PresentRing m_renderTimingPresents;
    vrfusion::RawPipHandoff m_rawPip;
    uint64_t CadenceGeneration() const{return 1;}
    SharedTextureHandle_t m_pendingHandle=9;uint64_t m_pendingEpoch=2;int64_t m_pendingPresentedUs=21;
    std::shared_ptr<int> m_frameBuffer=std::make_shared<int>(17);
    uint64_t m_frameEpoch=2,m_readyEpoch=2;int64_t m_framePresentedUs=20;bool m_frameHasScene=true;
    uint64_t m_stagingEpoch[2]={2,2};int64_t m_stagingPresentedUs[2]={20,21};
    PhoneFrameGate m_phoneGate;
    FakeCaptureSignal m_presentCv,m_frameCv;
    uint32_t m_width=2160,m_height=1080,m_format=28;
    FakeCaptureDevice* m_pDevice=nullptr;FakeCaptureTexture* m_pStagingTex[2]={};
    FakeNativeProducer m_native;
    ID3D11DeviceContext* m_pContext=nullptr;
    PhoneSceneRate m_nativeRate;
    bool nativeAllowed=true;
    int nativeRetires=0;
    bool NativeAllowed()const{return nativeAllowed;}
    void RetireNative(const char* reason){
        assert(std::string(reason)=="capture device loss"&&!m_running);
        assert(!m_pendingHandle&&!m_frameBuffer&&!m_readyEpoch);
        assert(m_presentCv.notifications==1&&m_frameCv.notifications==1&&g_kinectCamCv.notifications==1);
        std::thread probe([&]{
            assert(m_presentMutex.try_lock());m_presentMutex.unlock();
            assert(m_frameMutex.try_lock());m_frameMutex.unlock();
        });probe.join();
        ++nativeRetires;m_native.Close();
    }
''' + capture_device_loss + capture_present + capture_staging + capture_native_init + capture_native_copy + r'''
};

static void testCaptureDeviceLossRetirement(){
    static_assert(vrfusion::IsCaptureDeviceLoss(removed)&&vrfusion::IsCaptureDeviceLoss(hung)&&vrfusion::IsCaptureDeviceLoss(reset));
    static_assert(!vrfusion::IsCaptureDeviceLoss(0)&&!vrfusion::IsCaptureDeviceLoss(258)&&!vrfusion::IsCaptureDeviceLoss(128));
    static_assert(!vrfusion::IsCaptureDeviceLoss(invalidCall)&&!vrfusion::IsCaptureDeviceLoss(0x80004002u)&&!vrfusion::IsCaptureDeviceLoss(0x80004005u));
    for(HRESULT failure:{removed,hung,reset}){
        CaptureLossFixture c;PhoneSceneRate rate;
        g_kinectCamCv.notifications=0;
        g_kinectSelectedActive=false;g_kinectCamPipeActive=false;
        assert(!c.BeginKinectCameraPipe()&&!g_kinectCamPipeActive);
        g_kinectSelectedActive=true;assert(c.BeginKinectCameraPipe()&&g_kinectCamPipeActive);
        g_nativeSceneFpsMilli=120000;g_nativeSceneUs=900;
        using Admission=PhoneFrameCursor::WriteAdmission;
        int64_t started=0;fakePhoneNowUs=30;g_phonePipeStaleDrops=0;
        assert(c.BeginPhonePipeWrite(2,true,20,started)==Admission::Ready&&started==30);
        c.FinishPhonePipeWrite(true,30,40,20,2,rate,vrfusion::RawPipTag{4,true});
        assert(c.m_rawPip.Read(2,4,40)->copied);
        assert(!c.m_rawPip.Read(2,12,40));
        assert(g_phonePipeWriteEndedUs==40&&g_phonePipeCaptureAgeUs==10&&g_phonePipeWriteDurationUs==10);
        fakePhoneNowUs=100021;
        assert(c.BeginPhonePipeWrite(2,true,20,started)==Admission::StaleScene);
        assert(g_phonePipeStaleDrops==1&&!g_phonePipeWriteStartedUs);
        assert(c.BeginPhonePipeWrite(2,false,0,started)==Admission::Ready); // camera-only bypass
        c.FinishPhonePipeWrite(true,started,started+1,0,2,rate);
        c.m_nativeActive=true;assert(c.BeginPhonePipeWrite(2,true,100020,started)==Admission::Retired);c.m_nativeActive=false;
        assert(c.BeginPhonePipeWrite(3,true,100020,started)==Admission::Retired);
        fakePhoneNowUs=50;
        assert(c.BeginPhonePipeWrite(2,true,20,started)==Admission::Ready); // already-entered write may finish late
        assert(!c.RetireCaptureDeviceLoss(invalidCall)&&c.m_running&&c.m_readyEpoch==2&&c.nativeRetires==0);
        assert(c.RetireCaptureDeviceLoss(failure)&&!c.m_running&&c.nativeRetires==1);
        assert(!c.m_pendingHandle&&!c.m_pendingEpoch&&!c.m_pendingPresentedUs);
        assert(!c.m_frameBuffer&&!c.m_readyEpoch&&!c.m_frameEpoch&&!c.m_framePresentedUs&&!c.m_frameHasScene);
        for(int i=0;i<2;++i)assert(!c.m_stagingEpoch[i]&&!c.m_stagingPresentedUs[i]);
        assert(!g_nativeSceneUs&&g_nativeSceneFpsMilli==-1&&!g_kinectCamPipeActive);
        c.FinishPhonePipeWrite(true,50,60,20,2,rate); // no resurrection after observed loss
        fakePhoneNowUs=70;assert(c.BeginPhonePipeWrite(2,true,20,started)==Admission::Stopped);fakePhoneNowUs=123;c.PresentTexture(10,2,1,true,1);
        assert(!c.BeginKinectCameraPipe()&&!g_kinectCamPipeActive);
        assert(!c.m_pendingHandle&&!g_phonePipeWriteStartedUs&&!g_phonePipeWriteEndedUs);
        assert(!c.m_rawPip.Read(2,4,60));
        assert(g_phonePipeWriteDurationUs==-1&&g_phonePipeCaptureAgeUs==-1&&g_phonePipeSceneFpsMilli==-1);
    }
    // A just-completed camera connection may arrive while retirement is
    // waiting for an existing Present owner. It cannot publish active again.
    {
        CaptureLossFixture c;g_kinectCamCv.notifications=0;
        g_kinectCamPipeActive=false;g_kinectSelectedActive=true;
        std::unique_lock<std::mutex> pending(c.m_presentMutex);
        std::thread retire([&]{assert(c.RetireCaptureDeviceLoss(removed));});
        while(c.m_running.load())std::this_thread::yield();
        assert(!c.BeginKinectCameraPipe()&&!g_kinectCamPipeActive);
        pending.unlock();retire.join();
        assert(c.nativeRetires==1&&!g_kinectCamPipeActive);
    }
    g_kinectSelectedActive=false;
    // Ordinary allocation failure still tries the other staging texture;
    // confirmed device loss stops immediately (partial texture owned by tail).
    CaptureLossFixture ordinary;FakeCaptureDevice device;
    device.results={invalidCall,0};ordinary.m_pDevice=&device;
    assert(ordinary.CreateStagingTextures()&&ordinary.m_running&&device.calls==2);
    assert(!ordinary.m_pStagingTex[0]&&ordinary.m_pStagingTex[1]==&device.textures[1]);
    for(size_t failAt:{0u,1u}){
        CaptureLossFixture c;FakeCaptureDevice d;
        g_kinectCamCv.notifications=0;d.results[failAt]=removed;c.m_pDevice=&d;
        assert(!c.CreateStagingTextures()&&!c.m_running&&d.calls==failAt+1&&c.nativeRetires==1);
        if(failAt==1)assert(c.m_pStagingTex[0]==&d.textures[0]&&d.textures[0].releases==0);
        assert(!c.m_pStagingTex[failAt]);
    }
}

static void testNativeInitDeviceLossEvidence(){
    // Keep exact type/bit evidence, never turn a generic failure or wait into
    // a loss. Each attempt resets; later reports cannot overwrite the first.
    using Key=vrfusion::ProducerKeyAcquire;
    assert(vrfusion::ClassifyProducerKeyAcquire(0)==Key::Acquired);
    assert(vrfusion::ClassifyProducerKeyAcquire(258)==Key::Retry);
    assert(vrfusion::ProducerKeyReleased(0));
    for(HRESULT result:{1u,128u,258u,removed,hung,reset,invalidCall}){
        assert(!vrfusion::ProducerKeyReleased(static_cast<uint32_t>(result)));
        if(result!=258)assert(vrfusion::ClassifyProducerKeyAcquire(static_cast<uint32_t>(result))==Key::Retire);
    }
    vrfusion::CaptureDeviceLossObservation<HRESULT> loss;
    assert(loss.First()==0);
    for(HRESULT ordinary:{0u,invalidCall,258u,128u,0x80004002u})loss.Observe(ordinary);
    assert(loss.First()==0);loss.Observe(removed);loss.Observe(hung);loss.Observe(invalidCall);
    assert(loss.First()==removed);loss.Reset();assert(loss.First()==0);loss.Observe(reset);assert(loss.First()==reset);
    // Actual Windows HRESULT is signed; no sign-based guessing of the class.
    vrfusion::CaptureDeviceLossObservation<int32_t> signedLoss;
    constexpr int32_t signedReset=-2005270521; // 0x887A0007
    static_assert(static_cast<uint32_t>(signedReset)==reset);
    signedLoss.Observe(-1);assert(signedLoss.First()==0);
    signedLoss.Observe(signedReset);assert(signedLoss.First()==signedReset);

    CaptureLossFixture c;FakeCaptureDevice d;c.m_pDevice=&d;
    c.nativeAllowed=false;c.EnsureNativeMapping(2);assert(c.m_native.calls==0&&c.m_running);
    c.nativeAllowed=true;
    c.m_native.result=invalidCall;c.m_native.mappingAfter=true;
    int notices=captureLog.notices;
    c.EnsureNativeMapping(2); // ordinary failed attempt follows the old close/fallback
    assert(c.m_running&&c.m_native.calls==1&&c.m_native.closes==1&&!c.m_native.mapping);
    assert(c.nativeRetires==0&&c.m_readyEpoch==2&&c.m_native.updates==0&&captureLog.notices==notices);
    c.m_native.result=0;c.m_native.initialized=true;
    c.EnsureNativeMapping(2); // later ordinary retry can succeed
    assert(c.m_running&&c.m_native.calls==2&&c.m_native.mapping&&c.m_native.updates==1);
    assert(c.m_native.updatedEpoch==c.m_phoneGate.Epoch()&&captureLog.notices==notices+1);
    c.EnsureNativeMapping(2);assert(c.m_native.calls==2); // existing mapping not reopened

    for(HRESULT failure:{removed,hung,reset}){
        CaptureLossFixture f;f.m_pDevice=&d;g_kinectCamCv.notifications=0;
        f.m_native.result=failure;f.m_native.mappingAfter=false;
        f.EnsureNativeMapping(2);
        assert(!f.m_running&&f.nativeRetires==1&&f.m_native.calls==1&&f.m_native.updates==0);
        assert(!f.m_frameBuffer&&!f.m_readyEpoch&&f.m_native.closes==1);
    }
}

static void testNativeCopyDeviceLossEvidence(){
    ID3D11DeviceContext ctx;ID3D11Texture2D source;IDXGIKeyedMutex key;
    CaptureLossFixture c;c.m_pContext=&ctx;c.m_native.mapping=true;
    g_nativePublished=0;g_nativeDrops=0;g_nativeSceneUs=0;g_nativeSceneFpsMilli=-1;g_nativeSceneEpoch=0;
    c.m_native.copyResult=258; // ordinary ring WAIT_TIMEOUT
    assert(!c.PublishNative(&source,2,true,&key)&&c.m_running&&c.m_native.mapping);
    assert(c.nativeRetires==0&&c.m_native.copies==1&&g_nativeDrops==1&&g_nativePublished==0&&!g_nativeSceneUs);
    c.m_native.copyResult=invalidCall; // generic failure remains a drop, not diagnosed loss
    assert(!c.PublishNative(&source,2)&&c.m_running&&g_nativeDrops==2&&c.nativeRetires==0);
    c.m_native.copyResult=0;c.m_native.copied=true;
    assert(c.PublishNative(&source,2)&&c.m_running&&g_nativePublished==1&&g_nativeDrops==2);
    assert(g_nativeSceneEpoch==2&&g_nativeSceneUs==PhonePipeNowUs());
    assert(c.m_phoneGate.Set(PhoneFrameGate::Reason::Presence,true));
    assert(c.PublishNative(nullptr,3)&&g_nativePublished==2&&g_nativeDrops==2);
    assert(!g_nativeSceneUs&&g_nativeSceneFpsMilli==-1); // ordinary black parity

    for(HRESULT failure:{removed,hung,reset}){
        // Both normal and standby callers share the exact PublishNative path.
        for(bool black:{false,true}){
            CaptureLossFixture f;f.m_pContext=&ctx;f.m_native.mapping=true;
            if(black)assert(f.m_phoneGate.Set(PhoneFrameGate::Reason::Presence,true));
            g_kinectCamCv.notifications=0;g_nativePublished=7;g_nativeDrops=4;
            g_nativeSceneUs=900;g_nativeSceneFpsMilli=120000;
            f.m_native.copyResult=failure;
            assert(!f.PublishNative(black?nullptr:&source,black?3:2));
            assert(!f.m_running&&f.nativeRetires==1&&f.m_native.copies==1&&f.m_native.closes==1);
            assert(g_nativeDrops==5&&g_nativePublished==7&&!g_nativeSceneUs&&g_nativeSceneFpsMilli==-1);
            assert(!f.m_frameBuffer&&!f.m_readyEpoch&&!f.m_native.mapping);
        }
    }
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

    assert(!gate.WouldChange(Reason::Device,false)&&gate.WouldChange(Reason::Device,true));
    assert(step(0) == Output::Wait); // No synthetic black on normal startup.
    staged = ready = gate.Epoch();
    ++count;
    assert(step(1) == Output::Frame && step(2) == Output::Wait);
    const auto oldEpoch = staged;
    assert(gate.Set(Reason::Device, true));
    const auto asleepEpoch = gate.Epoch();
    assert(step(5) == Output::Black);
    assert(!gate.WouldChange(Reason::Device,true)&&!gate.WouldChange(Reason::Runtime,true));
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
static std::atomic<uint64_t> g_torsoLossEpoch{1};
struct FixtureTrackerUpdates {
    using DriverPose_t = vr::DriverPose_t;
    size_t m_fbtIndex=6;
    std::mutex m_mutex;
    std::atomic<bool> m_tracked{false};
    std::atomic<bool> seated{false};
    const std::atomic<bool>* m_legSeated=&seated;
    FixturePoseInterpolator m_interp;
    FixtureMeasuredKinectLeg m_leg;
    bool m_xyzStrict=false;
    uint64_t m_xyzLastMeasured=0;
    uint64_t m_lastPoseReceipt=0;
    uint64_t m_nonLegLastAccepted=0;
    bool m_nonLegHolding=false;
    uint64_t m_guardedLastMeasuredMs=0;
    uint64_t m_guardedLossEpoch=0;
    bool m_guardedTorsoActive=false;
    bool m_guardedTorsoHold=false;
    bool m_guardedLost=false;
''' + tracker_pose + tracker_updates + r'''
};
struct FixtureBaseStation {
    using DriverPose_t = vr::DriverPose_t;
''' + base_fields + base_pose + r'''
};
static void testBaseStationSelectionValidity() {
    FixtureBaseStation station;
    auto pose=station.GetPose();
    assert(!pose.poseIsValid&&!pose.deviceIsConnected&&pose.result==TrackingResult_Uninitialized);
    station.UpdatePose(0,1,-2,{1,0,0,0},true);
    pose=station.GetPose();assert(pose.poseIsValid&&pose.deviceIsConnected&&pose.result==TrackingResult_Running_OK);
    station.SetConnected(false);pose=station.GetPose();
    assert(!pose.poseIsValid&&!pose.deviceIsConnected&&pose.result==TrackingResult_Uninitialized);
}
static void testNonLegExplicitHoldExpiry() {
    using namespace vrfusion;
    const vr::HmdQuaternion_t identity{1,0,0,0},zero{0,0,0,0};
    const auto at=[](uint64_t ms){fixtureTickMs=ms;FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(ms);};
    const auto held=[](const vr::DriverPose_t& pose){
        for(size_t i=0;i<3;i++)assert(pose.vecVelocity[i]==0&&pose.vecAngularVelocity[i]==0);
    };
    // Exercise actual production GetPose plus common Update/Hold paths for all
    // non-leg roles. Whole-body loss without explicit segment hold keeps grace.
    for(size_t joint:{0,1,6,7}) {
        FixtureTrackerUpdates role;
        role.m_legSeated=nullptr;role.m_fbtIndex=joint;
        const uint64_t t=5000+1000*joint;
        at(t);role.UpdatePose(fixtureTickMs,0,0,0,identity,true);
        assert(role.m_tracked&&!role.m_nonLegHolding&&role.m_nonLegLastAccepted==t);
        at(t+33);role.UpdatePose(fixtureTickMs,.03f,0,0,identity,true);
        assert(role.m_nonLegLastAccepted==t+33&&role.GetPose().poseIsValid);
        at(t+65);role.HoldPoseZeroVel();
        assert(role.m_nonLegHolding&&role.m_nonLegLastAccepted==t+33);
        at(t+100);role.HoldPoseZeroVel();
        vrfusion::FbtOutputFlags output;
        at(t+282);auto pose=role.PoseForPublication(&output); // 249ms since last accepted pose
        assert(output.held&&!output.frozen&&pose.poseIsValid&&pose.result==TrackingResult_Running_OK);held(pose);
        at(t+283);pose=role.PoseForPublication(&output); // exact 250ms deadline, not first hold
        assert(output.held&&!output.frozen&&!pose.poseIsValid&&pose.result==TrackingResult_Running_OutOfRange);held(pose);
        at(t+400);role.HoldPoseZeroVel();pose=role.GetPose();
        assert(!pose.poseIsValid&&role.m_nonLegLastAccepted==t+33);held(pose);
        at(t+433);role.UpdatePose(fixtureTickMs,.4f,0,0,identity,true);
        assert(role.PoseForPublication(&output).poseIsValid&&!output.held&&!output.frozen&&!role.m_nonLegHolding&&role.m_nonLegLastAccepted==t+433);
        // No explicit loss observation: preserve pre-existing whole-body grace.
        at(t+700);assert(role.GetPose().poseIsValid&&!role.m_nonLegHolding);
        role.SetTracked(false);assert(!role.GetPose().poseIsValid&&!role.m_nonLegHolding&&role.m_nonLegLastAccepted==0);
    }
    FixtureTrackerUpdates rejected;rejected.m_legSeated=nullptr;
    at(20000);rejected.UpdatePose(fixtureTickMs,0,0,0,identity,true);
    at(20033);rejected.UpdatePose(fixtureTickMs,.02f,0,0,identity,true);
    at(20066);rejected.UpdatePose(fixtureTickMs,0,0,0,zero,true); // invalid pose, old tracked bit remains
    at(20100);rejected.UpdatePosition(fixtureTickMs,std::numeric_limits<float>::quiet_NaN(),0,0,true);
    assert(rejected.m_nonLegHolding&&rejected.m_nonLegLastAccepted==20033);
    at(20282);assert(rejected.GetPose().poseIsValid);held(rejected.GetPose());
    at(20283);assert(!rejected.GetPose().poseIsValid);held(rejected.GetPose());
    at(20333);rejected.UpdatePose(fixtureTickMs,.3f,0,0,identity,true,true); // preserve accepted inferred legacy semantics
    assert(rejected.GetPose().poseIsValid&&!rejected.m_nonLegHolding&&rejected.m_nonLegLastAccepted==20333);
    at(20366);rejected.HoldPoseZeroVel();rejected.InvalidateOffsetPose();
    assert(!rejected.GetPose().poseIsValid&&!rejected.m_nonLegHolding&&rejected.m_nonLegLastAccepted==0);
    at(21000);rejected.UpdatePose(fixtureTickMs,0,0,0,identity,true,false,false,true);
    at(21033);rejected.HoldPoseZeroVel();
    at(21149);assert(rejected.GetPose().poseIsValid);
    at(21150);assert(!rejected.GetPose().poseIsValid&&rejected.GetPose().result==TrackingResult_Running_OutOfRange);
    // Exact real frozen-pose branch must still win, then releasing it exposes
    // the same expired non-leg pose rather than refreshing the live baseline.
    at(21250);
    g_fbtFreeze.status=FbtFreezeStatus::Frozen;g_fbtFreeze.renewedAt=fixtureTickMs;
    FbtFrame body{};assert(BuildFbtFrame({1,0,0},{0,1,0},body));
    g_fbtFreeze.snapshot.joints[6]={0,.5f,6};g_fbtFreeze.snapshot.proximal[6]={0,.7f,6};g_fbtFreeze.snapshot.axes[6]=body;
    SyncFbtFreezeActiveLocked();
    vrfusion::FbtOutputFlags flags;auto frozen=rejected.PoseForPublication(&flags);assert(flags.frozen&&!flags.held&&frozen.poseIsValid&&frozen.result==TrackingResult_Running_OK&&near(frozen.vecPosition[2],6));held(frozen);
    g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();
    assert(!rejected.PoseForPublication(&flags).poseIsValid&&!flags.frozen&&flags.held&&rejected.m_nonLegHolding&&rejected.m_nonLegLastAccepted==21000);
    FixtureTrackerUpdates leg;leg.m_fbtIndex=2;
    at(22000);leg.UpdateMeasuredLeg(22000,true,0,.4f,0,identity);
    assert(leg.PoseForPublication(&flags).poseIsValid&&!flags.held&&!flags.frozen);
    at(22050);assert(leg.PoseForPublication(&flags).poseIsValid&&flags.held&&!flags.frozen);
    at(22250);assert(!leg.PoseForPublication(&flags).poseIsValid&&!flags.held&&!flags.frozen);
    at(22283);leg.UpdateMeasuredLeg(22283,true,0,.5f,0,identity);leg.seated=true;
    assert(!leg.PoseForPublication(&flags).poseIsValid&&!flags.held&&!flags.frozen);
}
static void testNonLegReceiptAndIndependentExpiry() {
    const vr::HmdQuaternion_t identity{1,0,0,0};
    const auto at=[](uint64_t ms){fixtureTickMs=ms;FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(ms);};
    for(int joint:{0,1,6,7}) {
        FixtureTrackerUpdates role;role.m_legSeated=nullptr;role.m_fbtIndex=joint;
        const uint64_t t=30000+uint64_t(joint)*2000;
        at(t+20);role.UpdatePose(t,0,0,0,identity,true);
        assert(role.m_nonLegLastAccepted==t&&role.m_lastPoseReceipt==t);
        at(t+53);role.UpdatePose(t+33,.03f,0,0,identity,true);
        assert(role.m_nonLegLastAccepted==t+33&&role.m_lastPoseReceipt==t+33);
        const auto before=role.m_interp.currPos[0];
        // Producer is blocked: no hold/loss callback arrives. The runtime
        // still invalidates precisely at the pre-existing body grace limit.
        vrfusion::FbtOutputFlags flags{};
        at(t+33+1149);auto pose=role.PoseForPublication(&flags);
        assert(pose.poseIsValid&&!flags.held&&!flags.frozen&&!role.m_nonLegHolding);
        at(t+33+1150);pose=role.PoseForPublication(&flags);
        assert(!pose.poseIsValid&&pose.result==TrackingResult_Running_OutOfRange&&!flags.held&&!flags.frozen);
        for(int i=0;i<3;++i)assert(pose.vecVelocity[i]==0&&pose.vecAngularVelocity[i]==0);
        // A late duplicate, reordered receipt or impossible future cannot
        // move the baseline or resurrect a stale pose. A new measured sample can.
        at(t+33+1151);const auto now=fixtureTickMs;
        role.UpdatePose(t+33,7,0,0,identity,true);
        role.UpdatePose(t+32,7,0,0,identity,true);
        role.UpdatePose(now+1,7,0,0,identity,true);
        role.UpdatePose(0,7,0,0,identity,true);
        assert(role.m_interp.currPos[0]==before&&role.m_nonLegLastAccepted==t+33&&role.m_lastPoseReceipt==t+33);
        assert(!role.GetPose().poseIsValid);
        role.UpdatePose(now,.04f,0,0,identity,true);
        assert(role.GetPose().poseIsValid&&role.m_nonLegLastAccepted==now&&role.m_lastPoseReceipt==now);
        // A valid but rejected geometry observation consumes the receipt;
        // sending different geometry at the same timestamp cannot bless it.
        at(now+33);role.UpdatePose(fixtureTickMs,0,0,0,{0,0,0,0},true);
        role.UpdatePose(fixtureTickMs,.05f,0,0,identity,true);
        assert(role.m_nonLegLastAccepted==now&&role.m_lastPoseReceipt==now+33&&role.m_nonLegHolding);
        role.UpdatePosition(now,0,0,0,false); // an old loss frame cannot retire newer authority
        assert(role.m_tracked&&role.m_nonLegLastAccepted==now);
        role.SetTracked(false);
        role.UpdatePose(fixtureTickMs,.05f,0,0,identity,true);
        assert(!role.GetPose().poseIsValid&&role.m_lastPoseReceipt==now+33);
        at(now+34);role.UpdatePose(fixtureTickMs,.05f,0,0,identity,true);
        assert(role.GetPose().poseIsValid&&role.m_nonLegLastAccepted==now+34);
    }
    FixtureTrackerUpdates strict;strict.m_legSeated=nullptr;
    at(60100);strict.UpdatePose(60000,0,0,0,identity,true,false,false,true);
    assert(strict.m_xyzLastMeasured==60000&&strict.GetPose().poseIsValid);
    at(60149);assert(strict.GetPose().poseIsValid);
    at(60150);auto pose=strict.GetPose();assert(!pose.poseIsValid);
    for(int i=0;i<3;++i)assert(pose.vecVelocity[i]==0&&pose.vecAngularVelocity[i]==0);
    at(60200);strict.UpdatePose(60050,7,0,0,identity,true,false,false,true); // exactly expired input
    assert(strict.m_xyzLastMeasured==60000&&strict.m_lastPoseReceipt==60050&&!strict.GetPose().poseIsValid);
    at(60201);strict.UpdatePose(60050,7,0,0,identity,true,false,false,true);
    assert(strict.m_xyzLastMeasured==60000&&strict.m_interp.currPos[0]==0);
    strict.UpdatePose(60201,0,0,0,identity,true,false,false,true);
    assert(strict.GetPose().poseIsValid&&strict.m_xyzLastMeasured==60201);
}
static void testTrackerAcceptance() {
    const vr::HmdQuaternion_t identity{1,0,0,0},zero{0,0,0,0};
    const float nan=std::numeric_limits<float>::quiet_NaN();
    const auto at=[](uint64_t ms){fixtureTickMs=ms;FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(ms);};
    FixtureTrackerUpdates tracker;
    at(100);tracker.UpdatePose(fixtureTickMs,0,0,0,zero,true,false,false,true);
    assert(!tracker.m_tracked && tracker.m_xyzLastMeasured==0);
    at(133);tracker.UpdatePose(fixtureTickMs,0,0,0,identity,true,false,false,true);
    assert(tracker.m_tracked && tracker.m_xyzLastMeasured==133);
    at(138);tracker.UpdatePose(fixtureTickMs,1,0,0,identity,true,false,false,true);
    assert(tracker.m_xyzLastMeasured==133);
    at(166);tracker.UpdatePosition(fixtureTickMs,nan,0,0,true);
    assert(tracker.m_xyzLastMeasured==133 && tracker.m_tracked);
    at(199);tracker.UpdatePosition(fixtureTickMs,4,0,0,true);
    assert(tracker.m_xyzLastMeasured==133 && tracker.m_tracked);
    at(232);tracker.UpdatePosition(fixtureTickMs,0,0,0,false);
    assert(!tracker.m_tracked && tracker.m_xyzLastMeasured==0);
    at(265);tracker.UpdatePosition(fixtureTickMs,nan,0,0,true);
    assert(!tracker.m_tracked && tracker.m_xyzLastMeasured==0);
    at(298);tracker.UpdatePose(fixtureTickMs,.1f,0,0,identity,true,false,true,true);
    assert(tracker.m_tracked&&tracker.m_xyzLastMeasured==298);
    at(331);tracker.UpdatePose(fixtureTickMs,0,0,0,zero,true,false,true,true);
    assert(!tracker.m_tracked&&tracker.m_xyzLastMeasured==0);
    // The common nonleg path serves waist, chest and BOTH elbows. A small
    // user placement change otherwise yields fake linear/rotational velocity.
    for(int joint:{0,1,6,7}) {
        FixtureTrackerUpdates role;
        const uint64_t t=1000+uint64_t(joint)*100;
        at(t);role.UpdatePose(fixtureTickMs,0,0,0,identity,true);
        at(t+33);role.UpdatePose(fixtureTickMs,.03f,0,0,identity,true);
        assert(role.m_interp.vel[0]>0);
        at(t+66);role.UpdatePose(fixtureTickMs,.12f,0,0,{0,0,1,0},true,false,true,false);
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
    // Measured leg receipts must reject stale, duplicate, and regressing timestamps
    // identically to waist/chest/elbows (never extend xyzStrict 150ms freshness).
    {
        FixtureTrackerUpdates receipt;
        at(400);receipt.UpdateMeasuredLeg(400,true,0,0,0,identity,false,true);
        assert(receipt.m_xyzLastMeasured==400 && receipt.m_interp.currPos[0]==0);
        // Duplicate timestamp must be rejected.
        at(450);receipt.UpdateMeasuredLeg(400,true,0.1f,0,0,identity,false,true);
        assert(receipt.m_xyzLastMeasured==400 && receipt.m_interp.currPos[0]==0);
        // Regressing timestamp (including loss frame) must not overwrite newer state.
        at(450);receipt.UpdateMeasuredLeg(399,false,0,0,0,identity,false,true);
        assert(receipt.m_xyzLastMeasured==400 && receipt.m_leg.Phase(450)==KinectLegPhase::Held);
        // Stale timestamp (>150ms old for xyzStrict) must be rejected without refreshing.
        at(560);receipt.UpdateMeasuredLeg(401,true,0.2f,0,0,identity,false,true);
        assert(receipt.m_xyzLastMeasured==400 && receipt.m_interp.currPos[0]==0);
        // Strictly newer fresh receipt succeeds.
        at(560);receipt.UpdateMeasuredLeg(560,true,0.2f,0,0,identity,false,true);
        assert(receipt.m_xyzLastMeasured==560 && receipt.m_interp.currPos[0]==0.2f);
        // Future clock timestamp must be rejected.
        at(580);receipt.UpdateMeasuredLeg(600,true,0.3f,0,0,identity,false,true);
        assert(receipt.m_xyzLastMeasured==560 && receipt.m_interp.currPos[0]==0.2f);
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
    static constexpr uint64_t kReleaseHoldMs = 60;
    vrfusion_fbt::ThrowVelocityHistory m_throwHistory;
    uint64_t m_throwEpoch = 1;
    bool m_hasReleaseHold = false;
    vrfusion_fbt::VelVec3d m_releaseVel{};
    uint64_t m_releaseAtMs = 0;
    uint64_t m_releaseEpoch = 0;
    bool m_throwHasBaseline = false;
    uint64_t m_throwPrevSampleMs = 0;
    uint64_t m_throwLastSeenSampleMs = 0;
    float m_throwPrevPos[3] = {0.0f, 0.0f, 0.0f};
''' + controller_updates + r'''
};
static void testSdkSmoothingRebase() {
    const vr::HmdQuaternion_t identity{1,0,0,0}, turn{0.98,0,0.1989974874,0};
    const auto at=[](uint64_t t){fixtureTickMs=t;FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(t);};
    for(float first:{0.f,.35f}) { // both raw->SDK and SDK->raw
        vrfusion::KinectSdkSmoothing mode;
        assert(!mode.Observe(first, [](float){return true;}).modeChanged);
        FixtureController hands[2];
        FixtureTrackerUpdates roles[8];
        at(1000);
        for(auto& c:hands)c.UpdatePose(0,0,0,1,0,0,0);
        for(int i=0;i<8;i++) {
            if(i>=2&&i<=5)roles[i].UpdateMeasuredLeg(1000,true,0,0,0,identity,false,true);
            else roles[i].UpdatePose(fixtureTickMs,0,0,0,identity,true,false,false,true);
        }
        at(1033);
        for(auto& c:hands)c.UpdatePose(.03f,0,0,1,0,0,0);
        for(int i=0;i<8;i++) {
            if(i>=2&&i<=5)roles[i].UpdateMeasuredLeg(1033,true,.03f,0,0,identity,false,true);
            else roles[i].UpdatePose(fixtureTickMs,.03f,0,0,identity,true,false,false,true);
        }
        at(1066);
        // Counterfactual: .09 m filter phase shift below the velocity guard.
        FixturePoseInterpolator old=hands[0].m_interp;
        assert(old.OnKinectSample(.12f,0,0,turn,false,true,4.5f));
        assert(old.vel[0]>1.f);
        assert(mode.Observe(first==0.f?.35f:0.f, [](float){return true;}).modeChanged);
        for(auto& c:hands) {
            vr::DriverPose_t before{}, held{};
            c.m_interp.FillPose(before);
            c.RebaseSmoothingMode();
            c.m_interp.FillPose(held);
            assert(near(before.vecPosition[0],held.vecPosition[0])&&held.vecVelocity[0]==0);
            assert(!c.m_interp.initialized&&c.m_interp.holdRotVel);
        }
        for(int i=0;i<8;i++) {
            auto& role=roles[i];
            role.RebaseSmoothingMode();
            assert(!role.m_interp.initialized&&role.m_interp.vel[0]==0&&role.m_interp.outlierFrames==0);
            assert(role.m_xyzStrict&&role.m_xyzLastMeasured==1033);
            if(i>=2&&i<=5) {
                vr::DriverPose_t held{};
                role.m_leg.FillPose(role.m_interp,held,1066,true);
                assert(held.poseIsValid&&held.vecVelocity[0]==0);
            } else assert(role.m_tracked);
        }
        // Missing/invalid samples cannot cause an old-domain velocity; one
        // controller, one nonleg and one leg remain missing beyond this frame.
        hands[0].UpdatePose(.12f,0,0,float(turn.w),0,float(turn.y),0);
        hands[1].HoldPoseZeroVel();
        hands[1].UpdatePose(.12f,0,0,0,0,0,0); // invalid orientation must not consume baseline
        assert(!hands[1].m_interp.initialized);
        for(int i=0;i<8;i++) {
            if(i>=2&&i<=5)roles[i].UpdateMeasuredLeg(1066,i!=3,.12f,0,0,turn,false,true);
            else if(i!=6)roles[i].UpdatePose(fixtureTickMs,.12f,0,0,turn,true,false,false,true);
            else {
                roles[i].HoldPoseZeroVel();
                roles[i].UpdatePose(fixtureTickMs,.12f,0,0,{0,0,0,0},true,false,false,true);
                assert(!roles[i].m_interp.initialized&&roles[i].m_xyzLastMeasured==1033);
            }
        }
        const auto rebased=[](const auto& device) {
            assert(device.m_interp.currPos[0]==.12f&&device.m_interp.vel[0]==0&&device.m_interp.holdRotVel);
        };
        rebased(hands[0]);
        for(int i=0;i<8;i++)if(i!=3&&i!=6)rebased(roles[i]);
        at(1099);
        // Keep ordinary measured cadence for the roles that never went missing.
        for(auto& c:hands)c.UpdatePose(.12f,0,0,float(turn.w),0,float(turn.y),0);
        for(int i=0;i<8;i++) {
            if(i>=2&&i<=5)roles[i].UpdateMeasuredLeg(1099,true,.12f,0,0,turn,false,true);
            else roles[i].UpdatePose(fixtureTickMs,.12f,0,0,turn,true,false,false,true);
        }
        rebased(hands[1]);rebased(roles[3]);rebased(roles[6]);
        at(1132);
        for(auto& c:hands)c.UpdatePose(.15f,0,0,float(turn.w),0,float(turn.y),0);
        for(int i=0;i<8;i++) {
            if(i>=2&&i<=5)roles[i].UpdateMeasuredLeg(1132,true,.15f,0,0,turn,false,true);
            else roles[i].UpdatePose(fixtureTickMs,.15f,0,0,turn,true,false,false,true);
        }
        for(auto& c:hands)assert(c.m_interp.vel[0]>0);
        // First fresh-domain sample followed by ordinary prediction (no lasting disable).
        for(auto& role:roles)assert(role.m_interp.vel[0]>0);
    }
}
static void testAdaptiveElbowOutputRawGate(){
    const vr::HmdQuaternion_t q{1,0,0,0};
    FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(1000);
    FixturePoseInterpolator f,legacy;
    f.SetAdaptivePosition(true);assert(f.OnKinectSample(0,0,0,q,false,true,4.5f));assert(legacy.OnKinectSample(0,0,0,q,false,true,4.5f));
    FixtureClock::step(33);assert(f.OnKinectSample(.05f,0,0,q,false,true,4.5f));assert(legacy.OnKinectSample(.05f,0,0,q,false,true,4.5f));
    assert(f.currPos[0]>0&&f.currPos[0]<legacy.currPos[0]&&near(f.adaptiveRaw[0],.05));
    FixtureClock::step(33);assert(f.OnKinectSample(.10f,0,0,q,false,true,4.5f));assert(near(f.adaptiveRaw[0],.10));
    const float prior=f.currPos[0];FixtureClock::step(33);assert(!f.OnKinectSample(1.0f,0,0,q,false,true,4.5f));assert(near(f.currPos[0],prior)&&near(f.adaptiveRaw[0],.10)&&near(f.vel[0],0));
    FixtureClock::step(33);assert(!f.OnKinectSample(1.0f,0,0,q,false,true,4.5f));
    FixtureClock::step(33);assert(f.OnKinectSample(1.0f,0,0,q,false,true,4.5f));assert(near(f.currPos[0],1)&&near(f.adaptiveRaw[0],1)&&near(f.vel[0],0));
    FixtureClock::step(33);assert(!f.OnKinectSample(2.0f,0,0,q,true,true,4.5f));assert(!f.initialized&&near(f.vel[0],0));
    FixtureClock::step(33);assert(f.OnKinectSample(.30f,0,0,q,false,true,4.5f));assert(near(f.currPos[0],.30)&&near(f.vel[0],0));
    FixtureClock::step(-50);assert(!f.OnKinectSample(.31f,0,0,q,false,true,4.5f));assert(!f.initialized&&near(f.vel[0],0));FixtureClock::step(100);assert(f.OnKinectSample(.30f,0,0,q,false,true,4.5f));
    f.SetAdaptivePosition(false);assert(!f.initialized);FixtureClock::step(33);assert(!f.OnKinectSample(2.f,0,0,q,true,true,4.5f));assert(!f.initialized&&f.awaitMeasuredAfterAdaptive);FixtureClock::step(33);assert(!f.OnKinectSample(2.f,0,0,q,true,true,4.5f));FixtureClock::step(33);assert(f.OnKinectSample(.25f,0,0,q,false,true,4.5f));assert(!f.awaitMeasuredAfterAdaptive);assert(near(f.currPos[0],.25)&&near(f.vel[0],0));
    FixtureTrackerUpdates t;t.m_legSeated=nullptr;t.m_fbtIndex=6;assert(t.SetAdaptiveElbowOutput(true));assert(!t.SetAdaptiveElbowOutput(true));t.SetTracked(false);assert(!t.m_interp.adaptivePosition);FixtureClock::step(33);fixtureTickMs+=33;t.UpdatePose(fixtureTickMs,1.f,0,0,q,true,true,true);assert(!t.m_tracked&&t.m_interp.awaitMeasuredAfterAdaptive);FixtureClock::step(33);fixtureTickMs+=33;t.UpdatePose(fixtureTickMs,.2f,0,0,q,true,false,true);assert(t.m_tracked&&!t.m_interp.awaitMeasuredAfterAdaptive);
    t.m_fbtIndex=0;assert(!t.SetAdaptiveElbowOutput(true));assert(!t.m_interp.adaptivePosition);
}
static void testSdkSmoothingRebaseInferredAndPendingSpike() {
    const vr::HmdQuaternion_t identity{1,0,0,0}, turn{0,0,1,0};
    const auto at=[](uint64_t t){fixtureTickMs=t;FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(t);};
    for(float first:{0.f,.35f}) {
        vrfusion::KinectSdkSmoothing mode;
        assert(!mode.Observe(first, [](float){return true;}).modeChanged);
        FixtureController controller;
        FixtureTrackerUpdates elbow, leg;
        at(2000);
        controller.UpdatePose(0,0,0,1,0,0,0);
        elbow.UpdatePose(fixtureTickMs,0,0,0,identity,true);
        leg.UpdateMeasuredLeg(2000,true,0,0,0,identity,false,true);
        at(2033);
        controller.UpdatePose(.03f,0,0,1,0,0,0);
        elbow.UpdatePose(fixtureTickMs,.03f,0,0,identity,true);
        // A measured outlier is rejected and cannot refresh leg freshness.
        leg.UpdateMeasuredLeg(2033,true,2.f,0,0,identity,false,true);
        assert(leg.m_interp.outlierFrames==1&&leg.m_xyzLastMeasured==2000);
        at(2066);
        assert(leg.m_leg.Phase(2066)==KinectLegPhase::Held);
        assert(mode.Observe(first==0.f?.35f:0.f, [](float){return true;}).modeChanged);
        controller.RebaseSmoothingMode();
        elbow.RebaseSmoothingMode();
        leg.RebaseSmoothingMode();
        assert(!leg.m_interp.initialized&&leg.m_interp.outlierFrames==0&&leg.m_xyzLastMeasured==2000);
        assert(leg.m_leg.Phase(2066)==KinectLegPhase::Held);
        vr::DriverPose_t held{};
        leg.m_leg.FillPose(leg.m_interp,held,2066,true);
        assert(held.poseIsValid&&held.vecVelocity[0]==0&&leg.m_xyzLastMeasured==2000);
        // A first inferred sample is accepted on the new baseline exactly,
        // with neither old-domain position damping nor orientation slerp.
        controller.UpdatePose(.9f,0,0,0,0,1,0,true);
        elbow.UpdatePose(fixtureTickMs,.9f,0,0,turn,true,true,false,false);
        for(const auto* interp:{&controller.m_interp,&elbow.m_interp}) {
            assert(interp->currPos[0]==.9f&&interp->prevPos[0]==.9f&&interp->vel[0]==0);
            assert(interp->currQuat.y==1&&interp->prevQuat.y==1&&interp->holdRotVel);
        }
        assert(elbow.m_tracked&&!elbow.m_xyzStrict&&elbow.m_xyzLastMeasured==0);
        // First real leg sample is accepted despite the prior-domain spike,
        // only now refreshing measured age. No stale velocity or orientation.
        leg.UpdateMeasuredLeg(2066,true,.9f,0,0,turn,false,true);
        assert(leg.m_leg.Phase(2066)==KinectLegPhase::Measured&&leg.m_xyzLastMeasured==2066);
        assert(leg.m_interp.currPos[0]==.9f&&leg.m_interp.vel[0]==0&&leg.m_interp.outlierFrames==0);
        assert(leg.m_interp.currQuat.y==1&&leg.m_interp.prevQuat.y==1&&leg.m_interp.holdRotVel);
    }
}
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
        // Circle a pole at a fixed 25-degree separation. Crossing atan2's Р вЂ™Р’В±pi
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

static void testPoseOutlierConsistency() {
    const vr::HmdQuaternion_t identity{1,0,0,0}, turn{0,0,1,0};
    const auto at=[](uint64_t ms){FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(ms);};
    for(bool adaptive:{false,true})for(float maxVel:{4.5f,11.0f}) {
        FixturePoseInterpolator f;
        f.SetAdaptivePosition(adaptive);at(1000);
        assert(f.OnKinectSample(0,0,0,identity,false,true,maxVel));
        // All of these are far beyond plausible motion from the published
        // baseline. Three unrelated positions used to authorize a jump.
        for(int i=1;i<=5;++i){
            at(1000+33*i);
            assert(!f.OnKinectSample(i%2?3.f:-3.f,0,0,turn,false,true,maxVel));
            assert(f.outlierFrames==1&&f.currPos[0]==0&&f.vel[0]==0&&f.holdRotVel);
        }
        at(1198);assert(!f.OnKinectSample(3.05f,0,0,turn,false,true,maxVel));
        assert(f.outlierFrames==2&&f.currPos[0]==0);
        at(1231);assert(f.OnKinectSample(3.10f,0,0,turn,false,true,maxVel));
        assert(f.currPos[0]==3.10f&&f.outlierFrames==0&&f.vel[0]==0&&f.holdRotVel&&f.currQuat.y==1);
        if(adaptive)assert(f.adaptiveRaw[0]==3.10f);
        // Equal/rollback/too-close host receipts cannot confirm a chain.
        at(2000);assert(f.Reset(0,0,0,identity));
        at(2033);assert(!f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        assert(!f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        at(2032);assert(!f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        at(2034);assert(!f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        assert(f.outlierFrames==1);
        at(2066);assert(!f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        at(2099);assert(f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        // A missing >100ms candidate interval must start over, while the
        // established 250ms explicit baseline-reset horizon is unchanged.
        at(3000);assert(f.Reset(0,0,0,identity));
        at(3033);assert(!f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        at(3150);assert(!f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        assert(f.outlierFrames==1);
        at(3183);assert(!f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        at(3216);assert(f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        at(3500);assert(f.OnKinectSample(-3,0,0,identity,false,true,maxVel));
        assert(f.currPos[0]==-3&&f.outlierFrames==0&&f.vel[0]==0);
        // A normal measured point near the old baseline immediately ends
        // the transient spike hold, without waiting for more candidates.
        at(4000);assert(f.Reset(0,0,0,identity));
        at(4033);assert(!f.OnKinectSample(3,0,0,turn,false,true,maxVel));
        at(4066);assert(f.OnKinectSample(.03f,0,0,identity,false,true,maxVel));
        assert(f.outlierFrames==0&&f.currPos[0]<.05f);
    }
    // Inferred or invalid geometry cannot confirm or bridge the pending
    // tracked chain. The legacy held marker remains until actual recovery.
    for(bool inferred:{false,true}) {
        FixturePoseInterpolator f;at(5000);assert(f.Reset(0,0,0,identity));
        at(5033);assert(!f.OnKinectSample(3,0,0,turn,false,true,4.5f));
        at(5066);assert(!f.OnKinectSample(3,0,0,turn,false,true,4.5f));
        at(5099);assert(!f.OnKinectSample(3,0,0,inferred?turn:vr::HmdQuaternion_t{0,0,0,0},inferred,true,4.5f));
        assert(f.outlierFrames>0&&f.currPos[0]==0&&f.vel[0]==0);
        at(5132);assert(!f.OnKinectSample(3,0,0,turn,false,true,4.5f));
        assert(f.outlierFrames==1);
        at(5165);assert(!f.OnKinectSample(3,0,0,turn,false,true,4.5f));
        at(5198);assert(f.OnKinectSample(3,0,0,turn,false,true,4.5f));
        assert(f.currPos[0]==3&&f.vel[0]==0&&f.outlierFrames==0);
    }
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

static void testSdkSmoothingMode() {
    vrfusion::KinectSdkSmoothing mode;
    auto d = mode.Observe(0.35f, [](float){return true;});
    assert(d.enabled && !d.modeChanged && near(d.amount, 0.35f));
    d = mode.Observe(0.9f, [](float){return true;});
    assert(d.enabled && !d.modeChanged && near(d.amount, 0.9f));
    d = mode.Observe(0.f, [](float){return true;});
    assert(!d.enabled && d.modeChanged && d.amount == 0.f);
    d = mode.Observe(0.f, [](float){return true;});
    assert(!d.enabled && !d.modeChanged);
    d = mode.Observe(0.05f, [](float){return true;});
    assert(d.enabled && d.modeChanged && near(d.amount, 0.05f));
    d = mode.Observe(0.05f, [](float){return true;});
    assert(d.enabled && !d.modeChanged);
    vrfusion::KinectSdkSmoothing rawStartup;
    d = rawStartup.Observe(0.f, [](float){return true;});
    assert(!d.enabled && !d.modeChanged);
    d = rawStartup.Observe(-0.f, [](float){return true;});
    assert(!d.enabled && !d.modeChanged);
    d = rawStartup.Observe(-.1f, [](float){return true;});
    assert(!d.enabled && !d.modeChanged);
    d = rawStartup.Observe(std::numeric_limits<float>::quiet_NaN(), [](float){return true;});
    assert(d.enabled && d.modeChanged && near(d.amount, 0.35f));
    d = rawStartup.Observe(std::numeric_limits<float>::infinity(), [](float){return true;});
    assert(d.enabled && !d.modeChanged && near(d.amount, 0.35f));
}
static void testThrowVelocityController() {
    const auto savedTick = fixtureTickMs;
    const auto savedClock = FixtureClock::value;
    const bool savedOptIn = g_optInThrowVelocity.load();
    const auto at=[](uint64_t t){fixtureTickMs=t;FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(t);};
    auto readPose=[](FixtureController& c, uint64_t nowMs){
        vr::DriverPose_t pose{};
        std::lock_guard<std::mutex> lk(c.m_mutex);
        c.m_interp.FillPose(pose);
        c.ApplyReleaseHoldLocked(pose, nowMs);
        return pose;
    };
    // Default OFF never alters FillPose velocity even on grip release.
    {
        g_optInThrowVelocity = false;
        FixtureController c;
        at(1000); c.UpdatePose(0.0f, 1.0f, 0.0f, 1, 0, 0, 0, false, 1000);
        at(1033); c.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 1033);
        at(1066); c.UpdatePose(0.132f, 1.0f, 0.0f, 1, 0, 0, 0, false, 1066);
        assert(c.m_throwHistory.Size() == 0);
        at(1126); c.HandleGripEdge(false, true, 1126);
        assert(readPose(c, 1126).vecVelocity[0] == 0.0);
    }
    // Opt-in ON bridges 45..100ms release gap with recency-weighted measured velocity, then expires at 60ms.
    {
        g_optInThrowVelocity = true;
        FixtureController c;
        at(2000); c.UpdatePose(0.000f, 1.0f, 0.0f, 1, 0, 0, 0, false, 2000);
        at(2033); c.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 2033);
        at(2066); c.UpdatePose(0.132f, 1.0f, 0.0f, 1, 0, 0, 0, false, 2066);
        // Benign sub-12ms burst does not wipe history.
        at(2070); c.UpdatePose(0.135f, 1.0f, 0.0f, 1, 0, 0, 0, false, 2070);
        assert(c.m_throwHistory.Size() >= 2);
        // At 2126 (60ms after 2066), FillPose alone zeros velocity, while release hold preserves it.
        at(2126);
        vr::DriverPose_t raw{};
        c.m_interp.FillPose(raw);
        assert(raw.vecVelocity[0] == 0.0);
        c.HandleGripEdge(false, true, 2126);
        const auto held = readPose(c, 2126);
        assert(held.vecVelocity[0] > 0.5 && held.vecVelocity[0] <= 2.5);
        assert(readPose(c, 2185).vecVelocity[0] == held.vecVelocity[0]); // 59ms valid
        assert(readPose(c, 2186).vecVelocity[0] == 0.0);                  // 60ms expired
        // Clock rollback clears hold immediately.
        c.HandleGripEdge(false, true, 2126);
        assert(readPose(c, 2125).vecVelocity[0] == 0.0);
    }
    // Fail-closed on inferred, outlier spike, sampleMs==0, re-grab, epoch resets, and opt-in toggle off.
    {
        g_optInThrowVelocity = true;
        FixtureController c;
        at(3000); c.UpdatePose(0.000f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3000);
        at(3033); c.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3033);
        at(3066); c.UpdatePose(0.132f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3066);
        c.HandleGripEdge(false, true, 3066);
        assert(c.m_hasReleaseHold);
        // Single inferred frame clears history & hold.
        at(3099); c.UpdatePose(0.198f, 1.0f, 0.0f, 1, 0, 0, 0, true, 3099);
        assert(c.m_throwHistory.Size() == 0 && !c.m_hasReleaseHold);
        // Re-seed and confirm re-grab clears hold.
        at(3132); c.UpdatePose(0.264f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3132);
        at(3165); c.UpdatePose(0.330f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3165);
        at(3198); c.UpdatePose(0.396f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3198);
        c.HandleGripEdge(false, true, 3198);
        assert(c.m_hasReleaseHold);
        c.HandleGripEdge(true, false, 3205);
        assert(!c.m_hasReleaseHold);
        // sampleMs == 0 clears history cleanly.
        at(3231); c.UpdatePose(0.462f, 1.0f, 0.0f, 1, 0, 0, 0, false, 0);
        assert(c.m_throwHistory.Size() == 0);
        // Toggle off clears active hold.
        at(3264); c.UpdatePose(0.528f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3264);
        at(3297); c.UpdatePose(0.594f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3297);
        c.HandleGripEdge(false, true, 3297);
        assert(c.m_hasReleaseHold);
        g_optInThrowVelocity = false;
        at(3298);
        vr::DriverPose_t rawOff{};
        c.m_interp.FillPose(rawOff);
        assert(readPose(c, 3298).vecVelocity[0] == rawOff.vecVelocity[0] && !c.m_hasReleaseHold && c.m_throwHistory.Size() == 0);
        at(3357);
        assert(readPose(c, 3357).vecVelocity[0] == 0.0);
        // Reset methods bump epoch and drop history.
        g_optInThrowVelocity = true;
        at(3400); c.UpdatePose(0.0f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3400);
        at(3433); c.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 3433);
        const uint64_t e0 = c.m_throwEpoch;
        c.HoldPoseZeroVel(); assert(c.m_throwEpoch != e0 && c.m_throwHistory.Size() == 0);
        const uint64_t e1 = c.m_throwEpoch;
        c.RebaseSmoothingMode(); assert(c.m_throwEpoch != e1);
        const uint64_t e2 = c.m_throwEpoch;
        c.InvalidatePoseBaseline(); assert(c.m_throwEpoch != e2);
        const uint64_t e3 = c.m_throwEpoch;
        c.ResetPose(0, 1, 0, 1, 0, 0, 0); assert(c.m_throwEpoch != e3);
        const uint64_t e4 = c.m_throwEpoch;
        c.ResetThrowHistory(); assert(c.m_throwEpoch != e4);
        // HIGH #1a: inferred spike -> stationary measured (<=250ms) must not inject cross-gap or EMA-leaked velocity.
        {
            FixtureController cInf;
            at(4000); cInf.UpdatePose(0.000f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4000);
            at(4033); cInf.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4033);
            at(4066); cInf.UpdatePose(0.132f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4066);
            at(4099); cInf.UpdatePose(0.350f, 1.0f, 0.0f, 1, 0, 0, 0, true, 4099);
            assert(cInf.m_throwHistory.Size() == 0 && !cInf.m_hasReleaseHold);
            at(4132); cInf.UpdatePose(0.132f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4132);
            assert(cInf.m_throwHistory.Size() == 0);
            cInf.HandleGripEdge(false, true, 4132);
            assert(!cInf.m_hasReleaseHold);
            at(4165); cInf.UpdatePose(0.132f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4165);
            cInf.HandleGripEdge(false, true, 4165);
            assert(cInf.m_hasReleaseHold && std::fabs(readPose(cInf, 4165).vecVelocity[0]) < 1e-4);
        }
        // HIGH #1b: HoldPoseZeroVel() -> measured (<=250ms) re-seeds baseline without cross-gap velocity.
        {
            FixtureController cHold;
            at(4300); cHold.UpdatePose(0.000f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4300);
            at(4333); cHold.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4333);
            cHold.HoldPoseZeroVel();
            at(4366); cHold.UpdatePose(0.198f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4366);
            assert(cHold.m_throwHistory.Size() == 0);
            cHold.HandleGripEdge(false, true, 4366);
            assert(!cHold.m_hasReleaseHold);
            at(4399); cHold.UpdatePose(0.198f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4399);
            cHold.HandleGripEdge(false, true, 4399);
            assert(cHold.m_hasReleaseHold && std::fabs(readPose(cHold, 4399).vecVelocity[0]) < 1e-4);
        }
        // HIGH #1c: sampleMs == 0 (!guardRoomStable) -> measured (<=250ms) re-seeds baseline cleanly.
        {
            FixtureController cUnst;
            at(4500); cUnst.UpdatePose(0.000f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4500);
            at(4533); cUnst.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4533);
            at(4566); cUnst.UpdatePose(0.250f, 1.0f, 0.0f, 1, 0, 0, 0, false, 0);
            assert(cUnst.m_throwHistory.Size() == 0);
            at(4599); cUnst.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4599);
            assert(cUnst.m_throwHistory.Size() == 0);
            at(4632); cUnst.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4632);
            cUnst.HandleGripEdge(false, true, 4632);
            assert(cUnst.m_hasReleaseHold && std::fabs(readPose(cUnst, 4632).vecVelocity[0]) < 1e-4);
        }
        // LOW #4a: regressing sampleMs during benign sub-12ms burst faults history instead of bypassing.
        {
            FixtureController cBack;
            at(4700); cBack.UpdatePose(0.000f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4700);
            at(4733); cBack.UpdatePose(0.066f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4733);
            at(4766); cBack.UpdatePose(0.132f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4766);
            assert(cBack.m_throwHistory.Size() == 2);
            at(4770); cBack.UpdatePose(0.135f, 1.0f, 0.0f, 1, 0, 0, 0, false, 4760);
            assert(cBack.m_throwHistory.Size() == 0);
            cBack.HandleGripEdge(false, true, 4770);
            assert(!cBack.m_hasReleaseHold);
        }
        g_optInThrowVelocity = false;
    }
    // Genuine stop/reversal must not inherit the earlier throw, even when
    // interpolation itself is still carrying a smoothed residual velocity.
    {
        g_optInThrowVelocity = true;
        FixtureController stopped;
        at(5000); stopped.UpdatePose(0.000f,1,0,1,0,0,0,false,5000);
        at(5033); stopped.UpdatePose(0.066f,1,0,1,0,0,0,false,5033);
        at(5066); stopped.UpdatePose(0.132f,1,0,1,0,0,0,false,5066);
        at(5099); stopped.UpdatePose(0.132f,1,0,1,0,0,0,false,5099);
        vr::DriverPose_t raw{}; stopped.m_interp.FillPose(raw);
        assert(raw.vecVelocity[0]>.1); // legacy interpolation still moving
        stopped.HandleGripEdge(false,true,5099);
        assert(stopped.m_hasReleaseHold&&readPose(stopped,5099).vecVelocity[0]==0.0);
        assert(readPose(stopped,5158).vecVelocity[0]==0.0);
        FixtureController reverse;
        at(5200); reverse.UpdatePose(0.000f,1,0,1,0,0,0,false,5200);
        at(5233); reverse.UpdatePose(0.066f,1,0,1,0,0,0,false,5233);
        at(5266); reverse.UpdatePose(0.132f,1,0,1,0,0,0,false,5266);
        at(5299); reverse.UpdatePose(0.099f,1,0,1,0,0,0,false,5299);
        reverse.HandleGripEdge(false,true,5299);
        assert(reverse.m_hasReleaseHold&&near(readPose(reverse,5299).vecVelocity[0],-1.,1e-4));
    }
    // Constant 2 m/s physical motion, acquisition every 33ms, worker
    // completions separated by 60ms then 16ms. Release must remain 2 m/s,
    // not the old misleading processing-clock average.
    {
        g_optInThrowVelocity = true;
        FixtureController delayed;
        at(6010); delayed.UpdatePose(0.000f,1,0,1,0,0,0,false,6000);
        at(6070); delayed.UpdatePose(0.066f,1,0,1,0,0,0,false,6033);
        at(6086); delayed.UpdatePose(0.132f,1,0,1,0,0,0,false,6066);
        assert(delayed.m_throwHistory.Size()==2);
        delayed.HandleGripEdge(false,true,6086);
        assert(delayed.m_hasReleaseHold&&near(readPose(delayed,6086).vecVelocity[0],2.,1e-4));
    }
    // A real acquisition gap must not manufacture a derivative across
    // the missing period merely because worker completions are close.
    {
        g_optInThrowVelocity = true;
        FixtureController missing;
        at(7100); missing.UpdatePose(0.000f,1,0,1,0,0,0,false,7000);
        at(7133); missing.UpdatePose(0.066f,1,0,1,0,0,0,false,7033);
        const auto previousEpoch=missing.m_throwEpoch;
        at(7166); missing.UpdatePose(0.132f,1,0,1,0,0,0,false,7134);
        assert(missing.m_throwHistory.Size()==0&&missing.m_throwEpoch!=previousEpoch);
        missing.HandleGripEdge(false,true,7166);
        assert(!missing.m_hasReleaseHold);
        at(7199); missing.UpdatePose(0.198f,1,0,1,0,0,0,false,7167);
        missing.HandleGripEdge(false,true,7199);
        assert(missing.m_hasReleaseHold&&near(readPose(missing,7199).vecVelocity[0],2.,1e-4));
    }
    fixtureTickMs = savedTick;
    FixtureClock::value = savedClock;
    g_optInThrowVelocity = savedOptIn;
}
static void testPadGripReleaseEdges() {
    const auto savedInput = testInput;
    const auto savedTick = fixtureTickMs;
    const bool savedOptIn = g_optInThrowVelocity.load();
    testInput = {};
    g_optInThrowVelocity = true;
    FakePadController ctrl(1);
    PadMapping map{}; map.version = 1;
    XINPUT_STATE held{}, released{};
    held.dwPacketNumber = 1; held.Gamepad.wButtons = 0xffff; held.Gamepad.bLeftTrigger = held.Gamepad.bRightTrigger = 255;
    released.dwPacketNumber = 2; released.Gamepad.wButtons = 0;
    // Initial press is not a release.
    fixtureTickMs = 100;
    assert(ctrl.UpdateFromXInput(held, map, true, 0));
    assert(ctrl.gripPressedEdges == 1 && ctrl.gripReleasedEdges == 0);
    // Same slot, same map, true -> false emits release edge.
    fixtureTickMs = 133;
    assert(ctrl.UpdateFromXInput(released, map, true, 0));
    assert(ctrl.gripReleasedEdges == 1);
    // Re-hold and disconnect (slot = -1): must NOT emit release edge, MUST reset active hold/history.
    fixtureTickMs = 166; held.dwPacketNumber = 3;
    const int rBeforeDisc = ctrl.throwHistoryResets;
    assert(ctrl.UpdateFromXInput(held, map, true, 0));
    fixtureTickMs = 199;
    assert(ctrl.UpdateFromXInput(released, map, true, -1, true));
    assert(ctrl.gripReleasedEdges == 1 && ctrl.throwHistoryResets > rBeforeDisc);
    // Re-hold on slot 0, then swap to slot 1 released: must NOT emit release edge, MUST reset.
    fixtureTickMs = 232; held.dwPacketNumber = 4;
    assert(ctrl.UpdateFromXInput(held, map, true, 0));
    const int rBeforeSwap = ctrl.throwHistoryResets;
    fixtureTickMs = 265; released.dwPacketNumber = 5;
    assert(ctrl.UpdateFromXInput(released, map, true, 1));
    assert(ctrl.gripReleasedEdges == 1 && ctrl.throwHistoryResets > rBeforeSwap);
    // Re-hold on slot 1, then remap version change while releasing: must NOT emit release edge, MUST reset.
    fixtureTickMs = 298; held.dwPacketNumber = 6;
    assert(ctrl.UpdateFromXInput(held, map, true, 1));
    const int rBeforeRemap = ctrl.throwHistoryResets;
    fixtureTickMs = 331; map.version = 2; released.dwPacketNumber = 7;
    assert(ctrl.UpdateFromXInput(released, map, true, 1));
    assert(ctrl.gripReleasedEdges == 1 && ctrl.throwHistoryResets > rBeforeRemap);
    // Failed OpenVR publish on grip release must NOT arm release hold and MUST reset.
    fixtureTickMs = 450; held.dwPacketNumber = 8;
    assert(ctrl.UpdateFromXInput(held, map, true, 1));
    const int rBeforeFail = ctrl.throwHistoryResets;
    const int gBeforeFail = ctrl.gripReleasedEdges;
    testInput.failHandle = ctrl.m_grip; testInput.failCode = vr::VRInputError_IPCError;
    fixtureTickMs = 483; released.dwPacketNumber = 9;
    assert(!ctrl.UpdateFromXInput(released, map, true, 1));
    testInput.failHandle = 0;
    assert(ctrl.gripReleasedEdges == gBeforeFail && ctrl.throwHistoryResets > rBeforeFail);
    // Missing VRDriverInput() must reset active hold/history.
    const bool savedAvail = testInputAvailable;
    const int rBeforeNull = ctrl.throwHistoryResets;
    testInputAvailable = false;
    assert(!ctrl.UpdateFromXInput(released, map, true, 1));
    testInputAvailable = savedAvail;
    assert(ctrl.throwHistoryResets > rBeforeNull);
    g_optInThrowVelocity = savedOptIn;
    fixtureTickMs = savedTick;
    testInput = savedInput;
}
static void testGuardedTorsoPublicationProvenance() {
    const auto at=[](uint64_t t){fixtureTickMs=t;FixtureClock::value=FixtureClock::time_point{}+std::chrono::milliseconds(t);};
    const vr::HmdQuaternion_t id{1,0,0,0};
    struct Pub { vr::DriverPose_t p; vrfusion::FbtOutputFlags fl; char code; };
    auto pub=[](FixtureTrackerUpdates& tr){
        vrfusion::FbtOutputFlags fl{};
        auto p=tr.PoseForPublication(&fl);
        const char code=vrfusion::FbtSubmissionCode(p.deviceIsConnected,p.poseIsValid,p.result==TrackingResult_Running_OK,fl);
        return Pub{p,fl,code};
    };
    FixtureTrackerUpdates w;
    w.m_fbtIndex=0; w.m_legSeated=nullptr;
    // Measured receipt establishes true measurement clock and publishes V.
    at(30000);
    w.UpdateGuardedTorso(30000,0.0f,0.9f,2.0f,id,vrfusion_fbt::JointState::Measured,true,false);
    {
        const auto r=pub(w);
        assert(r.p.poseIsValid && !r.fl.held && r.code=='V' && w.m_nonLegLastAccepted==30000 && w.m_guardedLastMeasuredMs==30000);
    }
    // Held and Reacquiring never refresh true measured clock, zero velocity, and publish H (NOT V!).
    at(30033);
    const vr::HmdQuaternion_t rejectedRotation{0,0,1,0};
    w.UpdateGuardedTorso(30033,4.0f,0.9f,2.0f,rejectedRotation,vrfusion_fbt::JointState::Held,false,true);
    {
        const auto r=pub(w);
        assert(r.p.poseIsValid && r.fl.held && r.code=='H' && r.p.vecVelocity[0]==0 && w.m_nonLegLastAccepted==30000 && w.m_guardedLastMeasuredMs==30000);
        // Bad ratio/occlusion does not change the held orientation or actual pose.
        assert(near(r.p.qRotation.w,1)&&near(r.p.qRotation.y,0)&&near(r.p.vecPosition[0],0));
    }
    at(30066);
    w.UpdateGuardedTorso(30066,0.05f,0.9f,2.0f,id,vrfusion_fbt::JointState::Reacquiring,false,true);
    {
        const auto r=pub(w);
        assert(r.p.poseIsValid && r.fl.held && r.code=='H' && r.p.vecVelocity[0]==0 && w.m_nonLegLastAccepted==30000 && w.m_guardedLastMeasuredMs==30000);
    }
    // Exact 350ms boundary from true measured 30000 stays H; 351ms expires (never V/H).
    at(30350);
    {
        const auto r=pub(w);
        assert(r.p.poseIsValid && r.fl.held && r.code=='H' && r.p.vecVelocity[0]==0);
    }
    at(30351);
    {
        const auto r=pub(w);
        assert(!r.p.poseIsValid && !r.fl.held && r.p.result==TrackingResult_Running_OutOfRange && r.code!='V' && r.code!='H' && r.p.vecVelocity[0]==0);
    }
    // Synthetic Reacquiring after expiry stays invalid (no fake clock revival).
    at(30384);
    w.UpdateGuardedTorso(30384,0.08f,0.9f,2.0f,id,vrfusion_fbt::JointState::Reacquiring,false,true);
    {
        const auto r=pub(w);
        assert(!r.p.poseIsValid && !r.fl.held && r.code!='V' && r.code!='H' && w.m_guardedLastMeasuredMs==0);
    }
    // Clean Measured recovers V; #709 stall expires at 351ms (NOT 1150ms!).
    at(30417);
    w.UpdateGuardedTorso(30417,0.10f,0.9f,2.0f,id,vrfusion_fbt::JointState::Measured,true,false);
    assert(pub(w).code=='V' && w.m_guardedLastMeasuredMs==30417);
    at(30767); // 350ms
    assert(pub(w).code=='V');
    at(30768); // 351ms
    {
        const auto r=pub(w);
        assert(!r.p.poseIsValid && !r.fl.held && r.p.result==TrackingResult_Running_OutOfRange && r.code!='V' && r.code!='H' && r.p.vecVelocity[0]==0);
    }
    // #709: acquisition-loss epoch bump (empty/read-failed/timeout) retires guarded torso immediately!
    at(30800);
    w.UpdateGuardedTorso(30800,0.10f,0.9f,2.0f,id,vrfusion_fbt::JointState::Measured,true,false);
    assert(pub(w).code=='V');
    g_torsoLossEpoch.fetch_add(1);
    at(30801);
    {
        const auto r=pub(w);
        assert(!r.p.poseIsValid && !r.fl.held && r.p.result==TrackingResult_Running_OutOfRange && r.code!='V' && r.code!='H' && r.p.vecVelocity[0]==0);
    }
    // Synthetic Reacquiring after loss epoch bump stays invalid.
    at(30833);
    w.UpdateGuardedTorso(30833,0.10f,0.9f,2.0f,id,vrfusion_fbt::JointState::Reacquiring,false,true);
    assert(!pub(w).p.poseIsValid && w.m_guardedLastMeasuredMs==0);
    // Clean Measured in new epoch recovers V; Lost immediately invalidates (NO 250ms synthetic validity!).
    at(30866);
    w.UpdateGuardedTorso(30866,0.10f,0.9f,2.0f,id,vrfusion_fbt::JointState::Measured,true,false);
    assert(pub(w).code=='V' && w.m_guardedLastMeasuredMs==30866);
    at(30899);
    w.UpdateGuardedTorso(30899,0.10f,0.9f,2.0f,id,vrfusion_fbt::JointState::Lost,false,false);
    {
        const auto r=pub(w);
        assert(!r.p.poseIsValid && !r.fl.held && r.p.result==TrackingResult_Running_OutOfRange && r.code!='V' && r.code!='H' && r.p.vecVelocity[0]==0 && w.m_guardedLastMeasuredMs==0);
    }
    // Legacy default-OFF UpdatePose remains unchanged and clears guarded flags.
    at(30932);
    w.UpdatePose(30932,0.12f,0.9f,2.0f,id,true,false,false,false);
    {
        const auto r=pub(w);
        assert(r.p.poseIsValid && !r.fl.held && r.code=='V' && !w.m_guardedTorsoActive && !w.m_guardedTorsoHold && w.m_guardedLastMeasuredMs==0);
    }
    // Explicit bypass after guarded expiry can never revive the old pose by
    // dropping the short guarded lease. An ordered legacy measurement recovers.
    FixtureTrackerUpdates bypass; bypass.m_fbtIndex=1; bypass.m_legSeated=nullptr;
    at(40000);bypass.UpdateGuardedTorso(40000,0,.9f,2,id,vrfusion_fbt::JointState::Measured,true,false);
    at(40033);bypass.UpdateGuardedTorso(40033,0,.9f,2,id,vrfusion_fbt::JointState::Held,false,true);
    at(40351);assert(!pub(bypass).p.poseIsValid);
    bypass.LeaveGuardedTorso();bypass.HoldPoseZeroVel();
    assert(!pub(bypass).p.poseIsValid&&!bypass.m_guardedTorsoActive&&bypass.m_nonLegLastAccepted==0);
    at(40384);bypass.UpdatePose(40384,.1f,.9f,2,id,true);
    assert(pub(bypass).code=='V');
    // Profile !measured can hold a fresh prior pose but only the legacy 250ms
    // expiry from the true measured receipt survives the policy handoff.
    at(41000);bypass.UpdateGuardedTorso(41000,0,.9f,2,id,vrfusion_fbt::JointState::Measured,true,false);
    at(41033);bypass.LeaveGuardedTorso();bypass.HoldPoseZeroVel();
    assert(!bypass.m_guardedTorsoActive&&pub(bypass).code=='H'&&bypass.m_nonLegLastAccepted==41000);
    at(41249);assert(pub(bypass).code=='H');
    at(41250);assert(!pub(bypass).p.poseIsValid);
    // New acquisition epoch must rebase a true measured candidate, even if a
    // large relocation would have been rejected across the old motion baseline.
    FixtureTrackerUpdates rebase;rebase.m_fbtIndex=0;rebase.m_legSeated=nullptr;
    at(42000);rebase.UpdateGuardedTorso(42000,0,.9f,2,id,vrfusion_fbt::JointState::Measured,true,false);
    at(42033);rebase.UpdateGuardedTorso(42033,.03f,.9f,2,id,vrfusion_fbt::JointState::Measured,true,false);
    g_torsoLossEpoch.fetch_add(1);
    at(42066);rebase.UpdateGuardedTorso(42066,2,.9f,2,id,vrfusion_fbt::JointState::Measured,true,false);
    const auto relocated=pub(rebase);
    assert(relocated.code=='V'&&near(relocated.p.vecPosition[0],2)&&near(relocated.p.vecVelocity[0],0));
    at(42100);rebase.UpdateGuardedTorso(42100,2,.9f,2,id,vrfusion_fbt::JointState::Held,true,false);
    assert(!pub(rebase).p.poseIsValid); // contradictory provenance fails closed
    at(42300);rebase.UpdateGuardedTorso(42199,2,.9f,2,id,vrfusion_fbt::JointState::Measured,true,false);
    assert(!pub(rebase).p.poseIsValid); // stale after vendor work, even though ordered
}
int main() {
    testCaptureDeviceLossRetirement();
    testNativeInitDeviceLossEvidence();
    testNativeCopyDeviceLossEvidence();
    testSdkSmoothingMode();
    testSdkSmoothingRebase();
    testAdaptiveElbowOutputRawGate();
    testSdkSmoothingRebaseInferredAndPendingSpike();
    testDesktopV2();
    testHmdWorldAlignment(); testFbtPersistenceWithoutPoseLock(); testFrozenDriverEntryPoint();
    testKinectSilenceExpiresWithoutEmptyFrames(); testRadarLifecycleRetirement();
    testPose(); testFlip(); testMirrorFacingAndHypot(); testFacingNeedsFreshImu(); testYaw(); testYawEpoch(); testNeutralYawClickQuality(); testNeutralYawOneShot();
    testPhoneSceneRate(); testPhoneCaptureAge(); testPresenceEntry(); testPresencePublicationRetry(); testPhoneStandby(); testPhoneActivityAndHeadTranslation(); testMeasuredKinectLeg(); testForwardUpPoleContinuity(); testTrustedParallelPole(); testControllerFlipMissing(); testPoseValidation(); testPoseOutlierConsistency(); testTrackerAcceptance(); testNonLegExplicitHoldExpiry(); testNonLegReceiptAndIndependentExpiry(); testBaseStationSelectionValidity();
    testPadInputSourceChanges(); testPadMappingSnapshot(); testKinectTiltMailbox(); testSynchronizedTimerAndWorkerRestart(); testMirrorReadinessAndVsyncFallback(); testVirtualVsyncTiming(); testDisplayLeaseDispatch();
    testThrowVelocityController();
    testPadGripReleaseEdges();
    testGuardedTorsoPublicationProvenance();
}
'''

gamepad_route_fixture = r'''
#include <atomic>
#include <cassert>
#include <chrono>
#include <cstdint>
#include <mutex>
#include <string>
#include <vector>
#include "pad_route.h"
#include "gamepad_input_owner.h"
#include "haptic_output.h"
#include "haptic_arbiter.h"
#include "floor_geometry.h"
#include <algorithm>
#include <cmath>
#include <thread>
#include <cstdio>
using DWORD=std::uint32_t;
using WORD=std::uint16_t;
constexpr DWORD ERROR_SUCCESS=0;
constexpr WORD XINPUT_GAMEPAD_DPAD_UP=1,XINPUT_GAMEPAD_DPAD_DOWN=2,
 XINPUT_GAMEPAD_DPAD_LEFT=4,XINPUT_GAMEPAD_DPAD_RIGHT=8,XINPUT_GAMEPAD_START=16,
 XINPUT_GAMEPAD_BACK=32,XINPUT_GAMEPAD_LEFT_THUMB=64,XINPUT_GAMEPAD_RIGHT_THUMB=128,
 XINPUT_GAMEPAD_LEFT_SHOULDER=256,XINPUT_GAMEPAD_RIGHT_SHOULDER=512,
 XINPUT_GAMEPAD_A=4096,XINPUT_GAMEPAD_B=8192,XINPUT_GAMEPAD_X=16384,XINPUT_GAMEPAD_Y=32768;
struct XINPUT_STATE {struct {WORD wButtons=0;std::uint8_t bLeftTrigger=0,bRightTrigger=0;std::int16_t sThumbLX=0,sThumbLY=0,sThumbRX=0,sThumbRY=0;} Gamepad;};
struct XINPUT_VIBRATION {WORD wLeftMotorSpeed=0,wRightMotorSpeed=0;};
static std::atomic<bool> g_running{true};
static std::atomic<int> g_xinputSlot{0},g_activePadSlot{-1};
static std::atomic<std::uint32_t> g_lastPadMask{0};
static std::atomic<float> g_hapticStrength{1},g_hapticLeftAmp{0},g_hapticRightAmp{0};
static std::atomic<std::uint64_t> g_hapticLeftEndMs{0},g_hapticRightEndMs{0};
static std::atomic<bool> g_optInRadarHaptic{false};
struct RadarTelemetrySnapshot { float obstacleDist=99.0f; int obstacleAgeMs=vrfusion::kUnknownFloorAgeMs; };
static RadarTelemetrySnapshot fixtureRadar{};
static RadarTelemetrySnapshot ReadRadarTelemetry(std::uint64_t){ return fixtureRadar; }
static std::mutex g_padRouteMutex,g_hapticMutex;
static vrfusion::PadRoute g_padRoute;
struct Input {int slot,status;std::uint32_t mask;WORD buttons;};
struct Motor {int round,slot;WORD left,right;};
static std::vector<Input> inputs;
static std::vector<Motor> motors;
static int scenario=0,roundNo=0,epochCounter=0,retired=0;
static bool fixtureLost=false;
static std::uint64_t GetTickCount64(){return 1000+static_cast<std::uint64_t>(roundNo)*10;}
static void Request(int slot){std::lock_guard<std::mutex> l(g_padRouteMutex);g_padRoute.Request(slot);g_xinputSlot=slot;}
static void Pulse(){if(scenario<3){g_hapticLeftAmp=1;g_hapticRightAmp=1;g_hapticLeftEndMs=4000;g_hapticRightEndMs=4000;}}
static DWORD XInputGetState(DWORD slot,XINPUT_STATE* out){
    out->Gamepad.wButtons=XINPUT_GAMEPAD_A;
    if(scenario==8){
        const bool held=roundNo<4||(roundNo>=6&&roundNo<=67)||(roundNo>=71&&roundNo<=140);
        out->Gamepad.wButtons=held?static_cast<WORD>(XINPUT_GAMEPAD_BACK|XINPUT_GAMEPAD_START|XINPUT_GAMEPAD_A):static_cast<WORD>(roundNo>=144?XINPUT_GAMEPAD_A:0);
    }
    if(scenario==7&&roundNo==2&&slot==0){if(!fixtureLost){fixtureLost=true;return 1167;} }
    if(scenario==7&&roundNo==3)out->Gamepad.wButtons=0;
    if(scenario==7&&roundNo==4)out->Gamepad.wButtons=0;
    if(scenario==0&&roundNo==2&&slot==0)Request(1); // real read in flight
    return ERROR_SUCCESS;
}
static DWORD XInputSetState(DWORD slot,XINPUT_VIBRATION* out){
    motors.push_back({roundNo,static_cast<int>(slot),out->wLeftMotorSpeed,out->wRightMotorSpeed});
    return ERROR_SUCCESS;
}
static std::string NewOpaqueDriverEpoch(){
    if(scenario==1&&roundNo==0){Request(1);Request(0);} // RNG in flight: same slot ABA
    std::string result(32,'1');result.back()=static_cast<char>('1'+epochCounter++);return result;
}
''' + section("struct PadMapping {", "static std::mutex g_padMapMutex;") + section("static vrfusion::PhysicalPadInput ReadPhysicalPadInput(", "class CVRFusionController") + r'''
static PadMapping g_padMap;
static std::mutex g_padMapMutex;
// Exact pure lease; the synthetic client renews only in scenario 8.
static vrfusion::c5::Identity menuPeer{{1,100},10,20};
static uint64_t menuHeartbeat=1;
static std::vector<int> menuVisibleRounds;
struct FixtureMenuOwner {
    vrfusion::c5::Lease lease;
    vrfusion::c5::Ticket Observe(const vrfusion::c5::Scope& s,uint64_t now){return lease.Observe(s,now);}
    void Confirm(vrfusion::c5::Ticket t,const vrfusion::c5::Scope& s,bool v,uint64_t now){
        if(lease.Confirm(t,s,v,now)){assert(!inputs.empty()&&inputs.back().slot==-1&&inputs.back().buttons==0);menuVisibleRounds.push_back(roundNo);}
    }
    void Retire(){lease.Retire();}
};
static FixtureMenuOwner g_menuOwner;
static bool PublishGamepadInputs(const XINPUT_STATE& state,int slot,bool,const PadMapping*){
    inputs.push_back({slot,g_activePadSlot.load(),g_lastPadMask.load(),state.Gamepad.wButtons});
    return !(scenario==7&&roundNo==3)&&!(scenario==8&&roundNo==66);
}
static void RetireGamepadInputs(){++retired;}
static void Sleep(unsigned){
    if(scenario==7&&roundNo==1)std::this_thread::sleep_for(std::chrono::milliseconds(510));
    if(scenario==2&&roundNo==1){Request(1);Request(0);} // entirely between polls
    if(scenario==3){
        if(roundNo==0)fixtureRadar={0.30f,0}; // round 1: fresh close obstacle -> pulse slot 0
        if(roundNo==1){fixtureRadar={99.0f,vrfusion::kUnknownFloorAgeMs};Request(1);} // round 2: loss/switch -> neutral slot 0, zero slot 1
    }
    if(scenario==5&&roundNo==1){g_hapticStrength=0.0f;}
    if(scenario==6&&roundNo==1){g_hapticLeftAmp=1;g_hapticRightAmp=1;g_hapticLeftEndMs=4000;g_hapticRightEndMs=4000;}
    if(scenario==8){
        if(roundNo==132){g_menuOwner.lease.Close(menuPeer);menuPeer.nonceHigh++;menuHeartbeat=1;assert(g_menuOwner.lease.Start(menuPeer,0,GetTickCount64()));}
        else if(roundNo%10==0)assert(g_menuOwner.lease.Renew(menuPeer,++menuHeartbeat,GetTickCount64()));
    }
    if(++roundNo==(scenario==8?146:(scenario==7?6:5)))g_running=false;
    else Pulse();
}
''' + section("static void GamepadThread()", "// ════════════════════════════════════════════════════════════════════\n//  Server Driver Provider") + r'''
static void Reset(int which){
    scenario=which;roundNo=epochCounter=retired=0;fixtureLost=false;inputs.clear();motors.clear();
    g_padMap=PadMapping{};g_menuOwner=FixtureMenuOwner{};menuVisibleRounds.clear();menuHeartbeat=1;menuPeer={{1,100},10,20};
    g_padRoute=vrfusion::PadRoute{};Request(0);g_running=true;g_activePadSlot=-1;g_lastPadMask=0;g_optInRadarHaptic=false;g_hapticStrength=1.0f;g_hapticLeftAmp=0;g_hapticRightAmp=0;g_hapticLeftEndMs=0;g_hapticRightEndMs=0;fixtureRadar={};Pulse();
}
static bool Nonzero(int round,int slot){for(auto m:motors)if(m.round==round&&m.slot==slot&&(m.left||m.right))return true;return false;}
static bool Neutral(int round,int slot){for(auto m:motors)if(m.round==round&&m.slot==slot&&!m.left&&!m.right)return true;return false;}
static void Expect(int round,int input,int status,std::uint32_t mask){
    const auto v=inputs.at(static_cast<std::size_t>(round));
    if(v.slot!=input||v.status!=status||v.mask!=mask)std::fprintf(stderr,"scenario %d round %d: actual %d %d %u expected %d %d %u\n",scenario,round,v.slot,v.status,v.mask,input,status,mask);
    assert(v.slot==input&&v.status==status&&v.mask==mask);
    assert(v.buttons==(input<0?0:XINPUT_GAMEPAD_A));
}
int main(){
    Reset(0);GamepadThread();
    assert(inputs.size()==5&&retired==1);
    Expect(0,0,0,1);Expect(1,0,0,1);assert(Nonzero(1,0));
    Expect(2,-1,-1,0);assert(Neutral(2,0)&&!Nonzero(2,0)&&!Nonzero(2,1));
    Expect(3,-1,1,1);assert(Neutral(3,1)&&!Nonzero(3,1));
    Expect(4,-1,1,1);assert(Nonzero(4,1));
    Reset(1);GamepadThread();
    assert(inputs.size()==5&&retired==1);
    Expect(0,-1,-1,0);assert(!Nonzero(0,0)&&!Nonzero(0,1));
    Expect(1,-1,0,1);assert(Neutral(1,0)&&!Nonzero(1,0));
    Expect(2,-1,0,1);assert(Nonzero(2,0));
    Reset(2);GamepadThread();
    assert(inputs.size()==5&&retired==1);
    Expect(0,0,0,1);Expect(1,0,0,1);assert(Nonzero(1,0));
    Expect(2,-1,0,1);assert(Neutral(2,0)&&!Nonzero(2,0));
    Expect(3,-1,0,1);assert(Nonzero(3,0));
    // Opt-in R3 on extracted GamepadThread: stale depth stays silent, fresh close obstacle pulses, slot switch clears.
    Reset(3);g_optInRadarHaptic=true;g_hapticLeftAmp=0;g_hapticRightAmp=0;g_hapticLeftEndMs=0;g_hapticRightEndMs=0;
    fixtureRadar={0.30f,vrfusion::kMaxFloorAgeMs};
    GamepadThread();
    assert(!Nonzero(0,0));
    assert(Nonzero(1,0));
    assert(Neutral(2,0)&&!Nonzero(2,0)&&!Nonzero(2,1));
    assert(!Nonzero(3,1)&&!Nonzero(4,1));
    auto HasMotor=[](int round,int slot,WORD l,WORD r){for(auto m:motors)if(m.round==round&&m.slot==slot&&m.left==l&&m.right==r)return true;return false;};
    // Scenario 4: strength=0 before obstacle -> zero radar output.
    Reset(4);g_optInRadarHaptic=true;g_hapticStrength=0.0f;fixtureRadar={0.30f,0};GamepadThread();
    for(int r=0;r<5;++r)assert(!Nonzero(r,0));
    // Scenario 5: strength 1.0 -> 0.0 mid-pulse immediately clears active radar pulse.
    Reset(5);g_optInRadarHaptic=true;g_hapticStrength=1.0f;fixtureRadar={0.30f,0};GamepadThread();
    assert(HasMotor(0,0,12000,12000)||HasMotor(1,0,12000,12000));
    assert(Neutral(2,0)&&!Nonzero(2,0)&&!Nonzero(3,0));
    // Scenario 6: strength=0.5 scales radar to 6000 (sent once on round 1); game pulse at 0.5 preempts with 32767.
    Reset(6);g_optInRadarHaptic=true;g_hapticStrength=0.5f;fixtureRadar={0.30f,0};GamepadThread();
    assert(HasMotor(0,0,6000,6000)||HasMotor(1,0,6000,6000));
    assert(HasMotor(2,0,32767,32767));
    // Same-slot sticky loss, immediate rescan, dirty neutral retry, and real release.
    Reset(7);GamepadThread();
    assert(inputs.size()==6&&retired==1);
    Expect(0,0,0,1);Expect(1,0,0,1);
    Expect(2,-1,0,1);Expect(3,-1,0,0);Expect(4,-1,0,0);Expect(5,0,0,1);
    // C5 actual extracted GamepadThread: occupied chord, failed neutral at the opening edge,
    // a fresh successful hold, and a new connection while the chord stays held.
    Reset(8);g_padMap.buttons[6]=0;g_padMap.buttons[7]=0;
    assert(g_menuOwner.lease.Start(menuPeer,0,GetTickCount64()));GamepadThread();
    assert(inputs.size()==146&&retired==1);
    assert((menuVisibleRounds==std::vector<int>{131,132}));
    for(int r:{0,1,2,3,6,66,67,71,131,132,133,140})assert(inputs.at(static_cast<size_t>(r)).slot==-1&&inputs.at(static_cast<size_t>(r)).buttons==0);
    assert(inputs.at(144).slot==0&&inputs.at(144).buttons==XINPUT_GAMEPAD_A);
    g_optInRadarHaptic=false;fixtureRadar={};g_hapticStrength=1.0f;
}
'''


coupled_hands_fixture = r'''
#include <atomic>
#include <cassert>
#include <cmath>
#include <cstdint>
#include "coupled_hands_guard.h"
enum TrackingState { NUI_SKELETON_POSITION_NOT_TRACKED, NUI_SKELETON_POSITION_INFERRED, NUI_SKELETON_POSITION_TRACKED };
struct Rot { double w=1,x=0,y=0,z=0; };
struct Call {
    float x=0,y=0,z=0;bool inferred=false;int updates=0,holds=0,resets=0;
    void UpdatePose(float a,float b,float c,float,float,float,float,bool i,uint64_t=0){x=a;y=b;z=c;inferred=i;++updates;}
    void ResetPose(float a,float b,float c,float,float,float,float){x=a;y=b;z=c;inferred=false;++resets;}
    void InvalidatePoseBaseline(){++resets;}
    void HoldPoseZeroVel(){++holds;}
    int throwResets=0;
    void ResetThrowHistory(){++throwResets;}
};
static Call left{},right{};
static Call* g_ctrlLeft=&left;static Call* g_ctrlRight=&right;
static std::atomic<bool> g_optInCoupledHandsGuard{false};
static vrfusion_fbt::CoupledHandsGuard coupledHandsGuard;
static uint64_t fixtureTick=0;
static uint64_t GetTickCount64(){return fixtureTick;}
static bool KinectObservationFresh(uint64_t at,uint64_t now,uint64_t ttl){return now>=at&&now-at<ttl;}
static void Sample(uint64_t skeletonSampleMs,TrackingState st_lhand,TrackingState st_rhand,float lhx,float rhx,
                   bool guardRoomStable=true,bool frameFlipped=false,uint64_t delay=0){
    fixtureTick=skeletonSampleMs+delay;
    float lhy=1.2f,lhz=-.3f,rhy=1.2f,rhz=-.3f;
    Rot lrot{},rrot{};
''' + section("bool ctrlLeftInferred =", "// Physical tracked points only") + r'''
}
static bool near(float a,float b){return std::fabs(a-b)<1e-5f;}
int main(){
    Sample(100,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_TRACKED,-.05f,.05f);
    Sample(133,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_INFERRED,-.04f,.01f);
    assert(left.x==-.04f&&!left.inferred&&right.x==.01f&&right.inferred); // opt-in off
    g_optInCoupledHandsGuard=true;
    Sample(200,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_TRACKED,-.05f,.05f);
    assert(!left.inferred&&!right.inferred&&left.x==-.05f&&right.x==.05f);
    Sample(233,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_INFERRED,-.04f,.01f);
    assert(left.x==-.04f&&!left.inferred&&left.y==1.2f&&left.z==-.3f);
    assert(near(right.x,.0475f)&&right.inferred);
    Sample(266,NUI_SKELETON_POSITION_INFERRED,NUI_SKELETON_POSITION_TRACKED,-.01f,.04f);
    assert(right.x==.04f&&!right.inferred&&right.y==1.2f&&right.z==-.3f);
    assert(near(left.x,-.0475f)&&left.inferred);
    Sample(299,NUI_SKELETON_POSITION_INFERRED,NUI_SKELETON_POSITION_INFERRED,-.001f,.001f);
    assert(left.inferred&&right.inferred&&near(left.x,-.03775f)&&near(right.x,.03775f));
    Sample(449,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_INFERRED,-.04f,.01f);
    assert(left.x==-.04f&&!left.inferred&&near(right.x,.0475f));
    Sample(450,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_INFERRED,-.04f,.01f);
    assert(left.x==-.04f&&!left.inferred&&right.x==.01f&&right.inferred);
    Sample(500,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_TRACKED,-.05f,.05f);
    Sample(533,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_INFERRED,-.04f,.01f,false);
    assert(left.x==-.04f&&!left.inferred&&right.x==.01f&&right.inferred);
    Sample(566,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_INFERRED,-.04f,.01f);
    assert(right.x==.01f); // room reset retired prior anchor
    Sample(600,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_TRACKED,-.05f,.05f);
    Sample(633,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_INFERRED,-.04f,.01f,true,false,100);
    assert(left.x==-.04f&&!left.inferred&&right.x==.01f&&right.inferred);
    Sample(666,NUI_SKELETON_POSITION_TRACKED,NUI_SKELETON_POSITION_NOT_TRACKED,-.04f,.01f);
    assert(right.holds==1&&left.x==-.04f&&!left.inferred);
}
'''


chair_sit_fixture = r'''
#include <array>
#include <atomic>
#include <cassert>
#include <cmath>
#include <cstdint>
#include <limits>
#include "chair_sit_guard.h"
#include "fbt_calibration.h"
#include "floor_geometry.h"
enum TrackingState { NOT_TRACKED, INFERRED, TRACKED };
struct Vector4 {float x=0,y=0,z=0;};
struct WaistCall {
    float x=0,y=0,z=0;bool inferred=false;int updates=0,holds=0;uint64_t receipt=0;
    void UpdatePose(uint64_t frameMs,float a,float b,float c,int,bool,bool i,bool,bool){receipt=frameMs;x=a;y=b;z=c;inferred=i;++updates;}
    void InvalidateOffsetPose(){++holds;}
    void HoldPoseZeroVel(){++holds;}
};
static WaistCall waist{};static WaistCall* g_trackerWaist=&waist;
static std::atomic<bool> g_optInChairSitGuard{true};
static vrfusion_fbt::ChairSitSessionTracker chairSitSession;
static bool chairBlendApplied=false;
static uint64_t fixtureTick=0;
static uint64_t GetTickCount64(){return fixtureTick;}
static bool KinectObservationFresh(uint64_t at,uint64_t now,uint64_t ttl){return at>0&&now>=at&&now-at<ttl;}
static void ResetCase(){chairSitSession.Reset();waist={};chairBlendApplied=false;g_optInChairSitGuard=true;}
enum Lower { Full, HipOccluded, BothOffFloor, OneUnknown, KnownGroundedOtherMissing, OneNonfinite, LeftStraightRightOccluded, RightStraightLeftOccluded };
static void Sample(uint64_t skeletonSampleMs,bool sitting,bool lowConfidence,Lower lower=Full,
                   float headOverride=0.f,bool headMeasured=true,bool shoulderCenterMeasured=true,bool g_kinectSeated=false,uint64_t processingDelayMs=0){
    fixtureTick=skeletonSampleMs+processingDelayMs;
    const int before=waist.updates;
    const bool guardRoomStable=true;const double heightOffset=0;
    struct {bool measured;} floorBasis{true};
    const uint64_t lastMeasuredFloorMs=skeletonSampleMs;
    const float hy=headOverride!=0.f?headOverride:(sitting?1.30f:1.70f),hx=0,hz=0;
    const float hipY=sitting?.70f:.90f;
    const vrfusion::FbtPoint3 waistP{0,lowConfidence?.72f:.85f,.05f},chestP{0,hipY+.3f,0};
    const Vector4 hip{0,hipY,0},shCenter{0,hipY+.3f,0};
    const Vector4 lhip{-.12f,hipY,0},rhip{.12f,hipY,0};
    const bool leftBent=sitting&&lower!=LeftStraightRightOccluded,rightBent=sitting&&lower!=RightStraightLeftOccluded;
    const Vector4 lknee{-.12f,leftBent?hipY:.45f,leftBent?.4f:0.f},rknee{.12f,rightBent?hipY:.45f,rightBent?.4f:0.f};
    const Vector4 lankle{-.12f,leftBent?.30f:.05f,leftBent?.4f:0.f},rankle{.12f,rightBent?.30f:.05f,rightBent?.4f:0.f};
    const Vector4 lfoot{-.12f,lower==BothOffFloor||lower==OneUnknown||lower==OneNonfinite?.3f:.05f,0};
    const Vector4 rfoot{.12f,lower==OneNonfinite?std::numeric_limits<float>::quiet_NaN():(lower==BothOffFloor?.3f:.05f),0};
    const TrackingState st_lhip=lower==HipOccluded||lower==RightStraightLeftOccluded?INFERRED:TRACKED,
        st_rhip=lower==LeftStraightRightOccluded?INFERRED:TRACKED;
    const TrackingState st_lknee=TRACKED,st_rknee=TRACKED,st_lankle=TRACKED,st_rankle=TRACKED;
    const TrackingState st_lfoot=TRACKED,st_rfoot=lower==OneUnknown||lower==KnownGroundedOtherMissing?NOT_TRACKED:TRACKED;
    const bool hipMeasured=true;
    const float hipConf=lowConfidence?0.f:1.f;
    const auto tracked=[](TrackingState s){return s==TRACKED;};
    const auto pointOf=[](Vector4 v){return vrfusion::FbtPoint3{v.x,v.y,v.z};};
    const auto configured=[](size_t){return false;};const auto fresh=[](size_t){return true;};
    std::array<bool,8> placementChanged{};std::array<bool,8> measured{};measured.fill(true);
    std::array<int,8> profile{};const int waistQuat=0;
    const auto resetChairSit=[](){chairSitSession.Reset();};
''' + section("vrfusion::FbtPoint3 waistOut = waistP;", "// B2 torso confidence guard") + section("                        // Legacy waist publication", "                        }\n                        if (!chestGuardApplied)") + r'''
    // The production B2 guard uses this per-frame marker, not merely the
    // chair posture latch. This fixture's cached confident pelvis is at
    // .85m and its low-confidence pelvis at .72m, so an actual blend must
    // change Y and mark the output inferred; a rejected/absent blend must
    // leave the raw placement and clear the marker.
    chairBlendApplied=waistChairSitActive;
    assert(chairBlendApplied==(waistOut.y!=waistP.y));
    if(chairBlendApplied)assert(lowConfidence&&waistInferred&&chairSitSession.guard.IsChairSitActive());
    if(waist.updates!=before)assert(waist.receipt==skeletonSampleMs);
}
static void Stand(){for(uint64_t t=10;t<=274;t+=33)Sample(t,false,false);}
static void Chair(){ResetCase();Stand();Sample(400,true,false);Sample(600,true,false);}
int main(){
    Chair();assert(waist.y==.85f&&!waist.inferred&&chairSitSession.guard.IsChairSitActive()&&!chairBlendApplied);
    Sample(633,true,true,HipOccluded,0.f,true,true,false,20);
    assert(waist.receipt==633&&fixtureTick==653&&chairBlendApplied); // completion is not acquisition
    Chair();Sample(633,true,true,HipOccluded);assert(waist.y>.72f&&waist.y<.85f&&waist.inferred&&chairBlendApplied);
    Sample(849,true,true,HipOccluded);assert(waist.y>.72f&&waist.inferred&&chairBlendApplied);
    Sample(850,true,true,HipOccluded);assert(waist.y==.72f&&waist.inferred&&!chairSitSession.guard.IsChairSitActive()&&!chairBlendApplied);
    Chair();Sample(633,true,true,BothOffFloor);assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive()&&!chairBlendApplied);
    Chair();Sample(633,true,true,LeftStraightRightOccluded);assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive()&&!chairBlendApplied);
    Chair();Sample(633,true,true,RightStraightLeftOccluded);assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive()&&!chairBlendApplied);
    ResetCase();Stand();Sample(400,true,false);Sample(650,true,false);
    assert(!chairSitSession.guard.IsChairSitActive());
    Sample(849,true,false);assert(!chairSitSession.guard.IsChairSitActive());
    Sample(850,true,false);assert(chairSitSession.guard.IsChairSitActive());
    Chair();Sample(633,true,true,OneUnknown);assert(waist.y>.72f&&chairSitSession.guard.IsChairSitActive());
    Chair();Sample(633,true,true,OneNonfinite);assert(waist.y>.72f&&chairSitSession.guard.IsChairSitActive());
    Chair();Sample(800,true,false,KnownGroundedOtherMissing);assert(waist.y==.85f&&!waist.inferred);
    Sample(1049,true,true,HipOccluded);assert(waist.y>.72f);
    Sample(1050,true,true,HipOccluded);assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive());
    Chair();Sample(633,true,true,HipOccluded,.95f);assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive());
    Chair();Sample(633,true,true,HipOccluded,0.f,true,false);assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive());
    Chair();Sample(633,true,true,HipOccluded,0.f,false);assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive());
    assert(std::fabs(chairSitSession.standingHeadM-1.70)<1e-5);
    Chair();Sample(633,true,true,HipOccluded,0.f,true,true,true);assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive());
    Chair();Sample(633,false,true,Full);assert(waist.y==.72f&&chairSitSession.guard.IsChairSitActive()&&!chairBlendApplied);
    Sample(783,false,true,Full);assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive()&&!chairBlendApplied);
    // Actual callsite: no one-frame max, no one-foot qualification, no speculative
    // sit while the baseline is still being acquired, and recovery after outlier.
    ResetCase();Sample(10,false,false,Full,2.4f);
    assert(chairSitSession.standingHeadM==0.0);
    for(uint64_t t=43;t<=307;t+=33)Sample(t,false,false,KnownGroundedOtherMissing);
    assert(chairSitSession.standingHeadM==0.0);
    for(uint64_t t=340;t<=604;t+=33)Sample(t,false,false);
    assert(std::fabs(chairSitSession.standingHeadM-1.70)<1e-5);
    Sample(637,false,false,Full,2.4f);
    assert(std::fabs(chairSitSession.standingHeadM-1.70)<1e-5);
    Sample(670,true,false);Sample(870,true,false);
    assert(chairSitSession.guard.IsChairSitActive());
    Sample(903,true,true,HipOccluded);assert(waist.y>.72f&&waist.inferred&&chairBlendApplied);
    Sample(936,true,true,HipOccluded,0.f,false);
    assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive()&&!chairBlendApplied);
    assert(std::fabs(chairSitSession.standingHeadM-1.70)<1e-5);
    for(uint64_t t=969;t<=1233;t+=33)Sample(t,false,false,Full,1.64f);
    assert(std::fabs(chairSitSession.standingHeadM-1.64)<1e-5);
    ResetCase();g_optInChairSitGuard=false;Stand();Sample(400,true,false);Sample(600,true,true,HipOccluded);
    assert(waist.y==.72f&&!chairSitSession.guard.IsChairSitActive()&&!chairBlendApplied);
}
'''


torso_collision_fixture = r'''
#include <array>
#include <atomic>
#include <cassert>
#include <cmath>
#include <cstdint>
#include <limits>
#include <optional>
#include <mutex>
#include "fbt_calibration.h"
#include "floor_geometry.h"
#include "torso_collision_guard.h"
enum TrackingState { NUI_SKELETON_POSITION_NOT_TRACKED, NUI_SKELETON_POSITION_INFERRED, NUI_SKELETON_POSITION_TRACKED };
constexpr auto measuredState=NUI_SKELETON_POSITION_TRACKED;
constexpr auto inferredState=NUI_SKELETON_POSITION_INFERRED;
constexpr auto missingState=NUI_SKELETON_POSITION_NOT_TRACKED;
struct Vector4 {float x=0,y=0,z=0;};
struct ElbowCall {
    float x=0,y=0,z=0;bool inferred=false,strict=false;int updates=0,holds=0,invalid=0;uint64_t receipt=0;
    void UpdatePose(uint64_t frameMs,float a,float b,float c,int,bool,bool i,bool,bool config){receipt=frameMs;x=a;y=b;z=c;inferred=i;strict=config;++updates;}
    void InvalidateOffsetPose(){++invalid;}
    void HoldPoseZeroVel(){++holds;}
    bool SetAdaptiveElbowOutput(bool enabled){assert(!enabled);return false;}
};
static ElbowCall left{},right{};
static ElbowCall* g_trackerLeftElbow=&left;static ElbowCall* g_trackerRightElbow=&right;
static std::atomic<bool> g_optInTorsoCollisionGuard{true};
static uint64_t fixtureTick=0;
static uint64_t GetTickCount64(){return fixtureTick;}
static bool KinectObservationFresh(uint64_t at,uint64_t now,uint64_t ttl){return at>0&&now>=at&&now-at<ttl;}
struct FakeTiltMailbox {
    std::optional<uint64_t> generation=7;
    bool retireAfterFirst=false;
    uint64_t expireAfterFirst=0;
    int calls=0;
    std::optional<uint64_t> StableGeneration(){
        ++calls;
        if(calls>1&&expireAfterFirst)fixtureTick=expireAfterFirst;
        if(calls>1&&retireAfterFirst)return 8;
        return generation;
    }
};
static FakeTiltMailbox g_kinectTiltMailbox;
struct Case {
    TrackingState hip=measuredState,center=measuredState,lsh=measuredState,rsh=measuredState,left=inferredState,right=inferredState;
    bool mirror=false,room=true,floor=true,sameFrameFloor=true,frameEnabled=true,liveEnabled=true,offset=false,placement=false,profileApplied=false,measured=false;
    int corruptAnchor=-1,corruptAxis=0;
    bool mappedOverflow=false;
    uint64_t receipt=1000,now=1000,floorAt=1000;
    std::optional<uint64_t> before=7,atReceipt=7,current=7;
    bool retireAfterFirst=false;
    uint64_t expireAfterFirst=0;
};
static void Sample(Case c={}){
    left={};right={};fixtureTick=c.now;
    g_kinectTiltMailbox={c.current,c.retireAfterFirst,c.expireAfterFirst,0};
    g_optInTorsoCollisionGuard=c.liveEnabled;
    const bool p1OptIn=c.frameEnabled,guardRoomStable=c.room,mirror=c.mirror,floorMeasuredThisFrame=c.sameFrameFloor;
    const auto skeletonSampleMs=c.receipt,lastMeasuredFloorMs=c.floorAt;
    const auto tiltBeforeFrame=c.before,tiltAtReceipt=c.atReceipt;
    const float plane[]={0,1,0,1};
    const auto floorBasis=vrfusion::KinectFloorBasis::FromPlane(c.floor?plane:nullptr);
    const auto pointOf=[&](Vector4 v){
        auto room=floorBasis.Point({v.x,v.y,v.z},mirror,2.f,0.f);
        if(c.mappedOverflow && v.x==.2f)room.y=std::numeric_limits<float>::infinity();
        return room;
    };
    const auto tracked=[](TrackingState s){return s==measuredState;};
    const bool hipMeasured=tracked(c.hip),shoulderCenterMeasured=tracked(c.center);
    const auto st_lsh=c.lsh,st_rsh=c.rsh,st_lelbow=c.left,st_relbow=c.right;
    Vector4 hip{0,0,2},shCenter{0,.5f,2},lshoulder{-.2f,.5f,2},rshoulder{.2f,.5f,2};
    std::array<Vector4*,4> anchors{&hip,&shCenter,&lshoulder,&rshoulder};
    if(c.corruptAnchor>=0){
        auto& a=*anchors[static_cast<std::size_t>(c.corruptAnchor)];
        std::array<float*,3> coordinates{&a.x,&a.y,&a.z};
        *coordinates[static_cast<std::size_t>(c.corruptAxis)]=std::numeric_limits<float>::quiet_NaN();
    }
    const float shWidthXZ=.4f;
    const vrfusion::FbtPoint3 leP{mirror?.04f:-.04f,1.25f,0},reP{mirror?-.04f:.04f,1.25f,0};
    const auto configured=[&](size_t){return c.offset;};
    const auto fresh=[&](size_t i){return i==6?tracked(st_lelbow):tracked(st_relbow);};
    std::array<bool,8> placementChanged{};placementChanged.fill(c.placement);
    std::array<bool,8> measured{};measured.fill(c.measured);
    std::array<int,8> profile{};profile.fill(c.profileApplied?25:0);
    const int lelbQuat=0,relbQuat=0;
    const auto proximalQuat=[](size_t,int q){return q;};
    const bool elbowAdaptive=false;std::unique_lock<std::mutex> elbowOwner;
''' + section("auto applyElbowTorsoGuard =", "                        {\n                            std::lock_guard<std::mutex> lock(g_fbtMutex);") + r'''
    if(left.updates)assert(left.receipt==skeletonSampleMs);
    if(right.updates)assert(right.receipt==skeletonSampleMs);
}
static void raw(bool mirror=false){
    assert(left.updates==1&&right.updates==1&&left.x==(mirror?.04f:-.04f)&&right.x==(mirror?-.04f:.04f));
    assert(left.y==1.25f&&right.y==1.25f&&left.z==0&&right.z==0);
}
int main(){
    Case c;Sample(c);assert(left.x<-.04f&&left.inferred&&right.x>.04f&&right.inferred);
    const float l=left.x,r=right.x;
    c.mirror=true;Sample(c);assert(left.x==-l&&right.x==-r&&left.inferred&&right.inferred);
    c={};c.left=measuredState;Sample(c);assert(left.x==-.04f&&!left.inferred&&right.x>.04f&&right.inferred);
    c={};c.right=measuredState;Sample(c);assert(right.x==.04f&&!right.inferred&&left.x<-.04f&&left.inferred);
    c={};c.left=missingState;Sample(c);assert(left.holds==1&&left.updates==0&&right.x>.04f);
    c={};c.right=missingState;Sample(c);assert(right.holds==1&&right.updates==0&&left.x<-.04f);
    for(auto state:{missingState,inferredState}){
        c={};c.hip=state;Sample(c);raw();
        c={};c.center=state;Sample(c);raw();
        c={};c.lsh=state;Sample(c);raw();
        c={};c.rsh=state;Sample(c);raw();
    }
    for(int anchor=0;anchor<4;++anchor){
        for(int axis=0;axis<3;++axis){
            c={};c.corruptAnchor=anchor;c.corruptAxis=axis;Sample(c);raw();
        }
    }
    c={};c.mappedOverflow=true;Sample(c);raw();
    c={};c.frameEnabled=false;Sample(c);raw();
    c={};c.liveEnabled=false;Sample(c);raw();
    c={};c.room=false;Sample(c);raw();
    c={};c.floor=false;Sample(c);raw();
    c={};c.floorAt=0;Sample(c);raw();
    c={};c.floorAt=1000;c.receipt=c.now=2000;Sample(c);raw();
    c={};c.now=1099;Sample(c);assert(left.x<-.04f&&right.x>.04f);
    assert(left.receipt==1000&&right.receipt==1000&&fixtureTick==1099); // delayed processing
    c={};c.now=1100;Sample(c);raw();
    c={};c.now=999;Sample(c);raw();
    c={};c.before.reset();Sample(c);raw();
    c={};c.atReceipt=8;Sample(c);raw();
    c={};c.current.reset();Sample(c);raw();
    c={};c.current=8;Sample(c);raw();
    // Cached pre-tilt floor can still be within TTL after two stable frames
    // of the new generation, but P1 requires the floor measured THIS frame.
    c={};c.before=c.atReceipt=c.current=8;c.sameFrameFloor=false;c.floorAt=967;
    Sample(c);raw();
    c.sameFrameFloor=true;c.floorAt=c.receipt;
    Sample(c);assert(left.x<-.04f&&right.x>.04f);
    c={};c.retireAfterFirst=true;Sample(c);raw();
    c={};c.expireAfterFirst=1100;Sample(c);raw();
    // Floor validity expires independently from the skeleton publication
    // window: a floor aged 999ms at capture crosses its limit one ms later.
    c={};c.floorAt=1;Sample(c);assert(left.x<-.04f&&right.x>.04f);
    c.now=1001;Sample(c);raw();
    c.now=1000;c.expireAfterFirst=1001;Sample(c);raw();
    c={};c.floorAt=1001;Sample(c);raw(); // floor cannot postdate skeleton
    c={};c.offset=true;Sample(c);assert(left.invalid==1&&right.invalid==1&&left.updates==0&&right.updates==0);
    c={};c.placement=true;Sample(c);assert(left.invalid==1&&right.invalid==1);
    c={};c.profileApplied=true;Sample(c);assert(left.holds==1&&right.holds==1);
    c={};c.offset=true;c.left=measuredState;Sample(c);assert(left.x==-.04f&&!left.inferred&&left.strict&&right.invalid==1);
}
'''


class DriverPoseTests(unittest.TestCase):
    def test_joint_shadow_scope_is_raw_selected_and_diagnostic_only(self):
        capture = section("const NUI_SKELETON_FRAME rawConfidenceFrame=frame", "bool found = false;")
        self.assertLess(capture.index("rawConfidenceFrame=frame"),capture.index("SafeSmoothSkeleton"))
        shadow = capture[capture.index("// B2: use exactly"):]
        for token in ("selection.index", "!selection.invalidate", "shadowTiltBefore==currentShadowTilt",
                      "raw.dwTrackingID==selected.dwTrackingID", "raw.eSkeletonPositionTrackingState",
                      "shadowSeated==g_kinectSeated.load()", "jointShadow.Observe", "jointShadow.RetireAt"):
            self.assertIn(token,shadow)
        for token in ("UpdatePose(", "UpdatePosition(", "SetTracked(", "sendto(", "g_fbtDiagnostic="):
            self.assertNotIn(token,shadow)
        query = section("dispatch.Is(Command::GET_JOINT_CONFIDENCE)", "dispatch.Is(Command::GET_CAPTURE_STAT)")
        for token in ("g_kinectDiagnosticMutex", "g_kinectSelectedActive.load()", "g_kinectTracking.load()",
                      "g_pendingSeatedChange.load()", "snapshot.Format"):
            self.assertIn(token,query)
        self.assertNotIn("SkeletonPositions",query)
        self.assertIn("jointShadow.Retire();skeletonDiag.jointShadow={};",
                      section("const auto invalidateBody = [&]()", "const auto acquireCamSlot"))

    def test_present_cadence_uses_only_real_virtual_display_callback_metadata(self):
        present=section("void Present(const PresentInfo_t", "std::optional<vrfusion::RawPipReport> RawPipReply()")
        for token in ("unPresentInfoSize>=sizeof(PresentInfo_t)", "fullMetadata?pPresentInfo->nFrameId:0", "CadenceGeneration()", "PhoneEpoch()", "PresentTexture("):
            self.assertIn(token,present)
        mailbox=section("void PresentTexture(", "// Only the capture worker changes active state")
        for token in ("m_presentMutex", "epoch==m_phoneGate.Epoch()", "cadenceGeneration==CadenceGeneration()", "m_presentCadence.Observe", "std::try_to_lock", "sample.Read(epoch", "m_pendingHandle = handle;"):
            self.assertIn(token,mailbox)
        for token in ("GetPose(", "GetFrameTiming(", "GetFrameTimings("):
            self.assertNotIn(token,present+mailbox)
        query=section("dispatch.Is(Command::GET_PRESENT_CADENCE)", "dispatch.Is(Command::GET_CAPTURE_STAT)")
        self.assertIn("PresentCadenceReply()",query)
        self.assertNotIn("SetPhoneStandby",query)

    def test_render_timing_query_is_observational_and_runtime_thread_only(self):
        present=section("void Present(const PresentInfo_t", "std::optional<vrfusion::RawPipReport> RawPipReply()")
        self.assertIn("fullMetadata?pPresentInfo->flVSyncTimeInSeconds:0.0",present)
        self.assertNotIn("GetFrameTimings",present)
        poll=section("void PollRenderTimingEvidence()", "void WaitForPresent()")
        for token in ("m_renderTimingPending.exchange(false)", "m_renderTimingQuery.Take", "VRServerDriverHost()->GetFrameTimings",
                      "t.m_HmdPose", "properPose", "Compare(presents,timings)", "m_renderTimingQuery.Complete"):
            self.assertIn(token,poll)
        for token in ("TrackedDevicePoseUpdated", "SetPhoneStandby", "SetDisplay", "SetFloatProperty", "SendPose"):
            self.assertNotIn(token,poll)
        provider=section("void RunFrame() override", "// Preserve the actual host-call order")
        self.assertIn("g_hmd->PollRenderTimingEvidence()",provider)

    def test_gamepad_request_generation_ownership(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        with tempfile.TemporaryDirectory(prefix="vrfusion-pad-route-") as temp:
            path = Path(temp)
            source = path / "pad-route-fixture.cpp"
            source.write_text(gamepad_route_fixture, encoding="utf-8")
            binary = path / ("pad-route-fixture.exe" if os.name == "nt" else "pad-route-fixture")
            if msvc:
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", f"/I{root / 'driver_vrfusion/src'}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-pthread",
                         "-I", str(root / "driver_vrfusion/src"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True, timeout=60)
            subprocess.run([binary], cwd=path, check=True, timeout=10)

    def test_native_copy_device_loss_evidence_wiring(self):
        producer=(root/"driver_vrfusion/src/gpu_stream_producer.h").read_text(encoding="utf-8")
        copy=producer[producer.index("    bool Copy(ID3D11DeviceContext* ctx"):]
        self.assertIn("CaptureDeviceLossObservation<HRESULT>* loss=nullptr",copy)
        self.assertLess(copy.index("if(loss)loss->Reset();"),copy.index("if(!state||"))
        self.assertIn("if(loss)loss->Observe(result);return result;",copy)
        # Exact failure policy: no second key return after an ambiguous
        # source operation, and failed rollback into key 0 retires the ring.
        self.assertEqual(copy.count("observed("),7)
        self.assertEqual(copy.count("observed(mutexes[i]->ReleaseSync(0))"),2)
        self.assertIn("HRESULT hr=observed(mutexes[i]->AcquireSync(0,0));\n            if(acquire(hr)==KeyAcquire::Retry)continue;\n            if(acquire(hr)!=KeyAcquire::Acquired){Stop();return false;}",copy)
        self.assertIn("observed(source->QueryInterface(IID_PPV_ARGS(&queriedSourceKey)))",copy)
        self.assertIn("else if(qhr!=E_NOINTERFACE){Stop();return false;}",copy)
        self.assertIn("hr=observed(sourceKey->AcquireSync(0,0));",copy)
        self.assertIn("if(acquire(hr)!=KeyAcquire::Retry)Stop();\n                    else if(!released(observed(mutexes[i]->ReleaseSync(0))))Stop();",copy)
        self.assertIn("if(sourceKey&&!released(observed(sourceKey->ReleaseSync(0)))){Stop();return false;}",copy)
        self.assertIn("if(!released(observed(mutexes[i]->ReleaseSync(0))))Stop();\n                return false;",copy)
        self.assertLess(copy.index("ctx->Flush();"),copy.index("observed(sourceKey->ReleaseSync(0))"))
        publish="if(!released(observed(mutexes[i]->ReleaseSync(1)))){Stop();return false;}"
        self.assertLess(copy.index("const auto frameSequence=++sequence"),copy.index("geometry::MakeFrame(frameSequence"))
        self.assertLess(copy.index("geometry::MakeFrame(frameSequence"),copy.index("Store64(&slot.seq,frameSequence)"))
        self.assertLess(copy.index("Store64(&slot.seq,frameSequence)"),copy.index(publish))
        self.assertLess(copy.index(publish),copy.index("InterlockedIncrement64(&state->published)"))
        self.assertNotIn("GetDeviceRemovedReason",copy)
        self.assertNotIn("observed(ctx->",copy)
        self.assertLess(capture_native_copy.index("m_native.Copy("),capture_native_copy.index("g_nativeDrops.fetch_add("))
        self.assertLess(capture_native_copy.index("g_nativeDrops.fetch_add("),capture_native_copy.index("RetireCaptureDeviceLoss(loss.First())"))
        self.assertLess(capture_native_copy.index("RetireCaptureDeviceLoss(loss.First())"),capture_native_copy.index("g_nativePublished.fetch_add("))
        capture=section("    void ThreadProc()", "    bool CreateStagingTextures()")
        self.assertIn("if(PublishNative(nullptr,liveEpoch))m_nativeGate.BlackPublished(nowMs);\n                    }\n                    if(!m_running)break;\n                    continue;",capture)
        self.assertIn("PublishNative(pSharedTex,curEpoch,sharedKeyChecked,pSharedKeyed);\n                            }\n                            if(!m_running)break;\n                            continue;",capture)

    def test_native_init_device_loss_evidence_wiring(self):
        producer=(root/"driver_vrfusion/src/gpu_stream_producer.h").read_text(encoding="utf-8")
        init=producer[producer.index("    bool Init(ID3D11Device* device"):producer.index("    void Stop()")]
        self.assertIn("CaptureDeviceLossObservation<HRESULT>* loss=nullptr",init)
        self.assertLess(init.index("if(loss)loss->Reset();"),init.index("std::lock_guard<std::mutex> lk(mapLock)"))
        self.assertIn("if(loss)loss->Observe(result);return FAILED(result);",init)
        self.assertEqual(init.count("FAILED("),1)
        self.assertEqual(init.count("failed("),8)
        calls=("failed(device->QueryInterface(","failed(dxgi->GetAdapter(","failed(adapter->GetDesc(",
               "failed(device->CreateTexture2D(","failed(textures[i].As(&mutexes[i]))", "failed(textures[i].As(&resource))",
               "failed(device->CreateRenderTargetView(","failed(resource->CreateSharedHandle(")
        self.assertEqual(sorted(init.index(call) for call in calls),[init.index(call) for call in calls])
        self.assertIn("CloseLocked();return false;",init)
        self.assertLess(init.index(calls[-1]),init.index("Store32(&state->status,kReady)"))
        self.assertNotIn("GetDeviceRemovedReason",init)
        self.assertLess(capture_native_init.index("m_native.Init(m_pDevice,epoch,&loss)"),capture_native_init.index("RetireCaptureDeviceLoss(loss.First())"))
        self.assertLess(capture_native_init.index("RetireCaptureDeviceLoss(loss.First())"),capture_native_init.index("m_native.Close()"))
        self.assertLess(capture_native_init.index("RetireCaptureDeviceLoss(loss.First())"),capture_native_init.index("m_native.UpdateEpoch("))
        capture=section("    void ThreadProc()", "    bool CreateStagingTextures()")
        self.assertEqual(capture.count("EnsureNativeMapping("),2)
        self.assertIn("EnsureNativeMapping(liveEpoch);\n                if(!m_running)break;",capture)
        self.assertIn("EnsureNativeMapping(curEpoch);\n                        if(!m_running)break;",capture)

    def test_confirmed_capture_device_loss_wiring(self):
        capture=section("    void ThreadProc()", "    bool CreateStagingTextures()")
        self.assertIn("if (RetireCaptureDeviceLoss(openHr)) break;",capture)
        self.assertIn("if (RetireCaptureDeviceLoss(mapHr)) break;",capture)
        self.assertLess(capture.index("CreateStagingTextures();"),capture.index("while (m_running)"))
        self.assertIn("if (!CreateStagingTextures()) break;",capture)
        self.assertIn("const HRESULT result = m_pDevice->CreateTexture2D",capture_staging)
        self.assertIn("if (RetireCaptureDeviceLoss(result)) return false;",capture_staging)
        self.assertLess(capture.rindex("RetireNative(\"capture worker exit\")"),capture.rindex("releaseSharedSource();"))
        self.assertLess(capture.rindex("releaseSharedSource();"),capture.rindex("m_pDevice->Release()"))
        retire=capture_device_loss[capture_device_loss.index("    bool RetireCaptureDeviceLoss("):]
        self.assertLess(retire.index("m_running.store(false)"),retire.index("m_presentMutex"))
        self.assertLess(retire.index("m_frameCv.notify_all()"),retire.index("RetireNative("))
        self.assertNotIn("StopLocked(",retire)
        self.assertNotIn(".join(",retire)
        self.assertNotIn("GetDeviceRemovedReason",capture)
        self.assertLess(capture_present.index("m_presentMutex"),capture_present.index("if (!m_running) return;"))
        pipe=section("    void PipeThreadProc()", "    void MirrorPipeThreadProc()")
        self.assertLess(pipe.index("if(admission!=PhoneFrameCursor::WriteAdmission::Ready)continue;"),pipe.index("WriteOverlappedAll(pipe"))
        self.assertLess(pipe.index("WriteOverlappedAll(pipe"),pipe.index("FinishPhonePipeWrite(writeOk,"))
        self.assertIn("pipTag=m_framePipTag;",pipe)
        self.assertIn("sceneRate,pipTag",pipe)
        self.assertIn("m_rawPip.Finish(pipTag,epoch,m_phoneGate.Epoch(),g_kinectCamSelection.load(),writeOk",capture_device_loss)
        self.assertIn("m_rawPip.Clear()",capture_device_loss)
        self.assertIn("m_framePipTag=camMode==4?",section("void ThreadProc()", "bool CreateStagingTextures()"))
        self.assertIn("if (local&&g_hmd) {\n                    if(const auto pip=g_hmd->RawPipReply())",src)
        camera=section("    void KinectCamPipeThreadProc()", "    std::atomic<bool> m_running")
        self.assertLess(camera.index("if(!BeginKinectCameraPipe())"),camera.index("while (m_running && g_kinectSelectedActive.load())"))
        self.assertNotIn("g_kinectCamPipeActive.store(true)",camera)

    def test_worker_failure_and_wait_wiring(self):
        mirror = section("    void MirrorPipeThreadProc()", "    void KinectCamPipeThreadProc()")
        self.assertIn("return MirrorFrameReady(m_nativeActive.load(),m_frameCounter,lastMirrorCounter)", mirror)
        self.assertLess(mirror.index("if (!sendBuf)"), mirror.index("GetNamedPipeClientProcessId"))
        self.assertIn("RemainingVsyncUs(target, steady_clock::now())", src)
        wait = section("    void WaitForPresent() override", "    bool GetTimeSinceLastVsync(")
        self.assertLess(wait.index("m_vsyncTiming.Read()"), wait.index("SetWaitableTimer("))
        self.assertLess(wait.index("CountCapture(g_capture.vsyncWaitUs"), wait.index("m_vsyncTiming.Commit(observed,target)"))
        self.assertIn("VirtualVsyncTiming::Anchor(observed) + microseconds(8333)", wait)
        self.assertIn("now > target + microseconds(16666)", wait)
        self.assertIn("if (target <= now) CountCapture(g_capture.vsyncLate)", wait)
        self.assertEqual(vsync_query.count("m_vsyncTiming.Read()"),1)
        self.assertLess(vsync_query.index("m_vsyncTiming.Read()"),vsync_query.index("steady_clock::now()"))
        self.assertIn("VirtualVsyncTiming::PhaseSeconds(timing,now)",vsync_query)
        self.assertIn("*pulFrameCounter = timing.counter",vsync_query)
        activation = section("        m_vsyncTimer.CreateIfEmpty(", "    ~CVRFusionHMD()")
        self.assertLess(activation.index("m_vsyncTiming.Activate("),activation.index("m_activated = true"))
        deactivate = section("    void Deactivate() override {\n        // Retire outstanding waits", "    void EnterStandby() override")
        self.assertLess(deactivate.index("m_vsyncTiming.Deactivate()"),deactivate.index("m_mirrorPresenter.Stop()"))
        command = section("static void DriverCommandThread()", "static bool PublishGamepadInputs(")
        gamepad = section("static void GamepadThread()", "class CVRFusionServerDriver")
        self.assertIn("const PadMapping mapping=snapshot?*snapshot:ReadPadMapping();", pad_publish)
        self.assertIn("UpdateFromXInput(state, mapping, true", pad_publish)
        self.assertIn("UpdateFromXInput(state, mapping, false", pad_publish)
        self.assertIn("const PadMapping mapping=ReadPadMapping();", command)
        self.assertIn("reply=FormatPadMappingStatus(mapping", command)
        self.assertIn("SetPadAxisLocked(request.first,request.second,request.inv,true)", command)
        self.assertIn("CapturePadButton(g_padMap.buttons,request.first,request.second)", command)
        self.assertIn("SetLegacyPadAxis(vrAx,physAx,inv,n==3)", command)
        self.assertIn("SetLegacyPadButton(phys,act)", command)
        self.assertIn("SetPadSwap(dispatch.ints[0] != 0)", command)
        self.assertIn("SetPadStickSource(dispatch.ints[0],dispatch.ints[1])", command)
        self.assertIn("SetPadShaping(v,true)", command)
        self.assertIn("SetPadShaping(v,false)", command)
        self.assertIn("const uint64_t mapVer = mapping.version;", pad_input)
        self.assertNotIn("g_padMap", pad_input)
        stat = command[command.index("dispatch.Is(Command::GET_STAT) ||"):command.rindex("sendto(sock, reply.c_str()")]
        self.assertEqual(stat.count(";YAW_NEUTRAL_READY="),1)
        self.assertLess(stat.index("reply = std::string(statBuf)"),stat.index(";YAW_NEUTRAL_READY="))
        self.assertIn("if (local) {\n                    bool yawImuAlive=false;",stat)
        self.assertEqual(stat.count(";DEPTH_STABILITY="),1)
        self.assertLess(stat.index("reply = std::string(statBuf)"),stat.index(";DEPTH_STABILITY="))
        local_depth=stat[stat.index("if (local) {\n                    // Read the aggregate"):stat.index("if (local) {\n                    bool yawImuAlive=false;")]
        self.assertIn("depthRouteOwner.lock()",local_depth)
        self.assertIn("ReadDepthStability(GetTickCount64(),depthTilt)",local_depth)
        self.assertIn("g_kinectSensorSelector.Active()",local_depth)
        self.assertIn(";DEPTH_STABILITY=",local_depth)
        self.assertEqual(stat.count(";DEPTH_PAIR="),1)
        self.assertIn("g_depthPair.Read(g_kinectSensorSelector.ActiveRoute(),depthTilt,seated,GetTickCount64())",local_depth)
        self.assertIn(";DEPTH_PAIR=",local_depth)
        self.assertIn("g_kinectTracking.load()&&!g_pendingSeatedChange.load()",local_depth)
        self.assertIn("ReadSoleReference(g_kinectSensorSelector.ActiveRoute(),depthTilt,GetTickCount64())",local_depth)
        self.assertIn(";SOLE_REFERENCE=",local_depth)
        self.assertEqual(stat.count(";FBT_SUBMISSION="),1)
        self.assertIn("if (local) {\n                    if(const auto submitted=ReadFbtSubmission(GetTickCount64()))",stat)
        run=section("    void RunFrame() override {", "    bool ShouldBlockStandbyMode() override")
        self.assertLess(run.index("TrackedDevicePoseUpdated(tracker->GetDeviceId(),pose,sizeof(DriverPose_t));"),run.index("submitted[i]=vrfusion::FbtSubmissionCode"))
        self.assertEqual(run.count("tracker->PoseForPublication(&flags)"),1)
        for i,name in enumerate(("Waist","Chest","LeftFoot","RightFoot","LeftKnee","RightKnee","LeftElbow","RightElbow")):
            self.assertIn(f"publishFbt({i},g_tracker{name})",run)
        self.assertIn("submissionEpoch==g_fbtSubmissionEpoch.load()",run)
        self.assertIn("g_fbtSubmission.Commit(submissionStart,submissionFinished,submitted)",run)
        self.assertIn("yawImuAge < vrfusion::HmdImuStream::kGyroHoldMs",stat)
        session_branch=command[command.index("if (isSessionCmd)"):command.index("if(dispatch.kind==Command::SET_IPD_SHIFT")]
        self.assertIn("HandleImuSessionControl(g_imuSession,cmd,local,",session_branch)
        self.assertIn("sessionNow,routeEpoch,g_lastImuPacketTime.load()",session_branch)
        self.assertLess(session_branch.index("ExpirePhoneImuSessionLocked(sessionNow)"),session_branch.index("HandleImuSessionControl("))
        self.assertLess(session_branch.index("if(result.reset)ResetPhoneImuSessionLocked(sessionNow)"),session_branch.index("sendto(sock,reply.c_str()"))
        self.assertIn("g_lastImuPacketTime.store(0);",section("static void ResetPhoneImuSessionLocked", "static void ExpirePhoneImuSessionLocked"))
        receiver=section("static void UdpReceiverThread()", "//  Isolated SEH Helpers")
        self.assertLess(receiver.index("sessionLock(g_imuSessionMutex)"),receiver.index("if (!accepted)"))
        self.assertLess(receiver.index("if (!accepted)"),receiver.index("g_lastImuPacketTime.store(receivedMs)"))
        self.assertIn("g_padRoute.Lose(routePoll)",gamepad)
        self.assertLess(gamepad.index("const uint64_t routeStamp=GetTickCount64()"),gamepad.index("XInputGetState("))
        self.assertEqual(gamepad.count("PadRoute::ReadWindowCurrent(routeStamp,GetTickCount64())"),2)
        self.assertLess(gamepad.index("PadRoute::ReadWindowCurrent(routeStamp,GetTickCount64())"),gamepad.index("g_padRoute.PrepareObservation(routePoll"))
        self.assertLess(gamepad.rindex("PadRoute::ReadWindowCurrent(routeStamp,GetTickCount64())"),gamepad.index("g_padRoute.Observe(routePoll"))
        self.assertIn("g_padRoute.PrepareObservation(routePoll",gamepad)
        self.assertIn("g_padRoute.Observe(routePoll",gamepad)
        self.assertIn("g_padRoute.Request(dispatch.ints[0])",command)
        self.assertIn("g_padRoute.Authorizes(request,GetTickCount64())",command)
        self.assertIn("vrfusion::CapturePadButton(g_padMap",command)
        haptic_clear = gamepad[gamepad.index("if (foundSlot != lastSlot || observedLoss)"):
                              gamepad.index("const XINPUT_STATE neutral{};")]
        self.assertIn("std::lock_guard<std::mutex> lk(g_hapticMutex)",haptic_clear)
        for cleared in ("g_hapticLeftAmp.store(0.0f)", "g_hapticRightAmp.store(0.0f)",
                        "g_hapticLeftEndMs.store(0)", "g_hapticRightEndMs.store(0)"):
            self.assertIn(cleared,haptic_clear)
        self.assertLess(gamepad.index("observedLoss=true"),gamepad.index(haptic_clear))
        gate = gamepad.index("if(g_running&&g_padRoute.Current(routePoll)&&\n                vrfusion::PadRoute::ReadWindowCurrent(routeStamp,GetTickCount64()))")
        self.assertLess(gamepad.index("NewOpaqueDriverEpoch()"),gate)
        self.assertLess(gate,gamepad.index("g_activePadSlot.store(foundSlot)"))
        self.assertLess(gamepad.index("g_activePadSlot.store(foundSlot)"),gamepad.index("PublishGamepadInputs(neutral,-1,false,&mapping)"))
        self.assertIn("foundSlot=-1;mask=0;state={};observedLoss=true;",gamepad)
        self.assertIn("routePoll.generation!=lastRequestGeneration",gamepad)
        self.assertIn("if (foundSlot >= 0 && !observedLoss)",gamepad)
        self.assertLess(gamepad.index("if (foundSlot >= 0 && !observedLoss)"),
                        gamepad.index("motorOutput.Update(foundSlot, curL, curR, sendMotors, observedLoss)"))
        self.assertIn("RetireGamepadInputs();",gamepad)
        self.assertLess(gamepad.index("RetireGamepadInputs();"),gamepad.index("motorOutput.Update(-1, 0, 0, sendMotors)"))
        guard = command.index("if (setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO")
        self.assertLess(guard, command.index("while (g_running)"))
        self.assertIn("closesocket(sock);", command[guard:command.index("while (g_running)")])
        kinect = section("static void KinectThread()", "static void DriverCommandThread()")
        self.assertIn("RetireRadarObstacleSample();", kinect)
        self.assertEqual(kinect.count("RetireRadarSensorSamples();"),2)
        self.assertIn("ReadRadarTelemetry(GetTickCount64())", command)
        self.assertIn("g_lastRadarFloorSampleMs = skeletonSampleMs;",kinect)
        self.assertIn("lastMeasuredRadarHeadMs = skeletonSampleMs;",kinect)
        self.assertIn("lastRadarHeadFloorMs = floorBasis.measured ? lastMeasuredFloorMs : 0;",kinect)
        self.assertLess(kinect.index("const uint64_t skeletonSampleMs=GetTickCount64();"),kinect.index("SafeSmoothSkeleton(sensor, &candidate"))
        admission=kinect.index("if (alignmentFrameCurrent) {")
        self.assertLess(kinect.index("const bool alignmentFrameCurrent=skeletonRead && alignmentFrames.Observe("),admission)
        self.assertLess(admission,kinect.index("skeletonDiag.Acquisition(vrfusion::KinectAcquisition::Frame,skeletonSampleMs);"))
        self.assertLess(admission,kinect.index("g_lastRadarFloorSampleMs = skeletonSampleMs;"))
        self.assertLess(admission,kinect.index("lastTrackedBodyMs = skeletonSampleMs;"))
        for tracker in ("g_trackerWaist", "g_trackerChest", "g_trackerLeftElbow", "g_trackerRightElbow"):
            self.assertIn(f"{tracker}->UpdatePose(skeletonSampleMs,",kinect)
        self.assertLess(admission,kinect.index("frameBudget.ObserveSkeletonWorkMs(GetTickCount64(), skeletonWorkMs);"))
        radar=kinect[kinect.index("if (SafeGetImageFrame(sensor, hDepthStream, &imgFrame))"):kinect.index("if ((activeMode == 1 || activeMode == 4)")]
        self.assertLess(radar.index("const uint64_t depthSampleMs = GetTickCount64();"),radar.index("pTex->LockRect"))
        self.assertIn("gridFloorMs = g_lastRadarFloorSampleMs;",radar)
        self.assertIn("std::equal(lastRadarHeadPlane,lastRadarHeadPlane+4,fp)",radar)
        self.assertIn("lastMeasuredRadarHeadMs,lastRadarHeadFloorMs",radar)
        self.assertIn("g_running.load()&&g_kinectSelectedActive.load()",radar)
        self.assertIn("g_kinectMirror.load()==radarMirror&&currentCenterZ==centerZ",radar)
        self.assertLess(radar.index("for (int dy = 0;"),radar.index("published=evidenceAt(GetTickCount64()"))
        self.assertIn("g_lastDepthCoverageMs=published.coverage?depthSampleMs:0;",radar)
        self.assertIn("published.coverage&&depthTiltBefore==depthTiltAfter",radar)
        self.assertIn("g_depthStability.Observe(depthSampleMs,GetTickCount64(),depthTiltAfter,g_depthCoverage3x3)",radar)
        compare=section("// F7: compare raw SDK metadata", "// T4/R7 contextual raw ankle/foot clearance")
        for gate in ("shadowObserved&&alignmentFrameCurrent&&selection.index","rawConfidenceFrame.SkeletonData[*selection.index]","tilt==shadowTiltBefore","g_depthPair.Skeleton(g_kinectSensorSelector.ActiveRoute(),raw.dwTrackingID","RetireDepthPair()"):
            self.assertIn(gate,compare)
        self.assertIn("g_depthPair.Depth(g_kinectSensorSelector.ActiveRoute(),tilt,g_kinectSeated.load()",radar)
        self.assertIn("std::try_to_lock",compare)
        self.assertIn("g_depthPairRetired.store(true)",compare)
        self.assertIn("std::try_to_lock",radar)
        self.assertIn("g_depthPairRetired.store(true)",radar)
        self.assertIn("if(pair&&!g_depthPairRetired.load()",command)
        self.assertIn("g_depthStability.Reset();g_depthPair.Reset();",radar)
        self.assertEqual(radar.count("SafeGetImageFrame(sensor, hDepthStream, &imgFrame)"),1)
        self.assertNotIn("BuildCalibrationSilhouette",compare+radar)
        reference=section("// T4/R7 contextual raw ankle/foot clearance", "bool found = false;")
        for evidence in ("shadowObserved&&alignmentFrameCurrent&&!shadowSeated&&selection.index","rawConfidenceFrame.SkeletonData[*selection.index]","raw.eSkeletonPositionTrackingState[index]==NUI_SKELETON_POSITION_TRACKED","rawConfidenceFrame.vFloorClipPlane","tilt==shadowTiltBefore","!g_pendingSeatedChange.load()&&!g_kinectSeated.load()","g_soleReference.Observe(g_kinectSensorSelector.ActiveRoute(),raw.dwTrackingID"):
            self.assertIn(evidence,reference)
        self.assertNotIn("pointOf(",reference);self.assertNotIn("heightOffset",reference);self.assertNotIn("mirror",reference)
        self.assertIn("else RetireSoleReference();",reference)
        self.assertIn("if(!usableDepth)",radar)
        self.assertIn("g_lastObstacleSampleMs=published.obstacleStamp;",radar)
        self.assertIn("if(!published.grid)std::fill_n(rp.grid",radar)
        self.assertIn("rp.headX=rp.headY=rp.headZ=rp.floorY=0.f;",radar)
        self.assertIn("rp.minObstacleDist=99.f;rp.nearestObsX=rp.nearestObsZ=0.f;",radar)
        self.assertLess(radar.index("const auto sendEvidence=evidenceAt(GetTickCount64()"),radar.index("published.coverage&&sendEvidence.coverage"))
        self.assertLess(radar.index("published.coverage&&sendEvidence.coverage"),radar.index("sendto(radarSock"))
        self.assertIn("(!published.obstacleStamp||sendEvidence.obstacleStamp==published.obstacleStamp)",radar)

        provider=section("class CVRFusionServerDriver", "void Cleanup() override")
        self.assertIn("RetireRadarSensorSamples();",provider)
        self.assertIn("if (skeletonWait == WAIT_FAILED) Sleep(40);", kinect)
        self.assertLess(kinect.index("if (skeletonWait == WAIT_FAILED)"), kinect.index("auto nowRadar"))
        # Production activation cannot advertise a synthetic floor station or
        # arm FBT from a command that arrives after selected-device retirement.
        self.assertIn("if (g_baseStation && floorMeasuredThisFrame)", kinect)
        self.assertEqual(kinect.count("g_baseStation->SetConnected(false)"), 2)
        self.assertIn("g_kinectSensorSelector.Disconnect();", kinect)
        # Last owned identity/readiness observation happens after initial
        # streams and before selected hardware actions/ACTIVE publication.
        last_gate=kinect.index("const bool finalReady=setupReady&&g_running&&vrfusion::KinectReadyForOwnedActions(api,sensor,chosen)")
        commit_lock=kinect.index("std::lock_guard<std::mutex> lock(g_kinectSensorMutex);",last_gate)
        self.assertLess(kinect.index("sensor->NuiImageStreamOpen("),last_gate)
        self.assertLess(last_gate,commit_lock)
        self.assertLess(commit_lock,kinect.index("activated=finalReady&&g_running&&g_kinectSensorSelector.CanFinish()"))
        self.assertLess(last_gate,kinect.index("g_kinectSensorSelector.Finish(activated)"))
        self.assertLess(last_gate,kinect.index("SetKinectSelectedActive(activated)"))
        selected_scope=section("static void SetKinectSelectedActive(", "static void SetKinectCameraMode(")
        self.assertIn("g_l4Capture.ScopeChange([&]{g_kinectSelectedActive.store(active);});",selected_scope)
        # Diagnostic publication is short and split around the native call;
        # the pending/blocked phase remains observable without the SDK lock.
        phase_call=section("static auto ObserveKinectSdkCall(", "static void PublishKinectDiagnostic(")
        self.assertIn("EnterKinectSdkPhase(phase);const auto result=call();CompleteKinectSdkPhase(success(result));",phase_call)
        self.assertNotIn("lock_guard",phase_call)
        self.assertIn("sdkPhase.Format(diagNow)",command)
        self.assertIn("SdkPhase::FinalReadyId",kinect)
        self.assertIn("SdkPhase::RuntimeReadyId",kinect)
        for phase in ("InventoryCount","InventoryCreate","InventoryId","InventoryStatus","InventoryRelease","InventoryFinalCount","OpenById","SelectedId","SelectedStatus","InitializeFull","InitializeSkeleton","EnableSkeleton","OpenColor","OpenDepth","PreIrId","PreIrStatus","IrOn","FinalReadyId","FinalReadyStatus","RuntimeReadyId","RuntimeReadyStatus","CleanupReadyId","CleanupReadyStatus","IrOff","WorkerJoin","Shutdown","Release"):
            self.assertIn("SdkPhase::"+phase,src)
        self.assertIn("if(!activated)", kinect)
        self.assertIn("const bool ready=vrfusion::KinectReadyForOwnedActions(api,sensor,chosen)",kinect)
        self.assertIn("readinessLost=true;sensorRunning.store(false);",kinect)
        self.assertIn("if(irRequested&&!readinessLost&&vrfusion::KinectReadyForOwnedActions",kinect)
        self.assertIn("g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();", kinect)
        self.assertIn("selectedActionLock.lock();", command)
        self.assertLess(command.index("selectedActionLock.lock();"), command.index("g_fbtFreeze.Begin("))
        self.assertLess(command.index("selectedActionLock.lock();"), command.index("BeginFbtAutoLocked("))
        self.assertEqual(command.count('if(vrfusion::RequiresActiveKinectSensor(dispatch)&&!g_kinectSelectedActive.load())reply="ERROR:kinect-not-selected";'), 2)

    def test_kinect_inventory_scan_must_begin_after_pending_choice(self):
        kinect=section("static void KinectThread()", "static void DriverCommandThread()")
        loop=kinect[kinect.index("while(g_running) {"):kinect.index("KinectSdkOpenApi api;")]
        # Each receipt/commit access owns the selector lock, but the SDK scan
        # between them is outside it. A late SELECT cannot use a pre-SELECT scan.
        expected=r"\{\s*std::lock_guard<std::mutex> lock\(g_kinectSensorMutex\);\s*begun=g_kinectSensorSelector.BeginInventoryObservation\(\);\s*\}\s*auto next=EnumerateKinectSensors\(\);\s*\{\s*std::lock_guard<std::mutex> lock\(g_kinectSensorMutex\);"
        self.assertRegex(loop,expected)
        self.assertLess(loop.index("EnumerateKinectSensors()"),loop.index("CompleteInventoryObservation(begun,std::move(next),epoch)"))
        self.assertNotIn("CommitPending(",loop)

    def test_desktop_v2_capture_and_retirement_wiring(self):
        kinect = section("static void KinectThread()", "static void DriverCommandThread()")
        stages = ["frameGeneration=PendingFbtGeneration()", "SafeGetSkeletonFrame(sensor,",
                  "if(AcceptFbtFrame(frameGeneration))", "AcceptFbtFrame(frameGeneration,&sample"]
        order = [kinect.index(stage) for stage in stages]
        self.assertEqual(order, sorted(order))
        self.assertNotIn("g_fbtFreeze.Observe(", kinect)
        for block in desktop_v2.split("static ")[1:]:
            if "freezeLock(g_fbtMutex)" in block:
                self.assertLess(block.index("sensorLock(g_kinectSensorMutex)"), block.index("freezeLock(g_fbtMutex)"))
        self.assertNotIn("sendto(", desktop_v2)
        command = section("static void DriverCommandThread()", "static bool PublishGamepadInputs(")
        self.assertIn("DesktopV2Reply(dispatch,local)", command)
        self.assertIn("g_fbtCaptureSequence.Next()", command)
        self.assertIn("StopFbtProvider();", command)
        self.assertIn("StopFbtProvider();", src[src.index("void Cleanup() override"):])
        for retirement in ("g_kinectSensorSelector.Disconnect();", "g_kinectSensorSelector.Stop();"):
            tail = kinect[kinect.rindex(retirement):]
            self.assertLess(tail.index("g_fbtFreeze.Release();"), tail.index("RetireRadarSensorSamples();"))

    def test_auto_capture_ownership_wiring(self):
        kinect=section("static void KinectThread()", "static void DriverCommandThread()")
        self.assertLess(kinect.index("autoFrameGeneration=PendingFbtAutoGeneration()"),kinect.index("SafeGetSkeletonFrame(sensor,"))
        auto=section("std::unique_lock<std::mutex> sensorLock(g_kinectSensorMutex);\n                            std::unique_lock<std::mutex> lock(g_fbtMutex);", "profile = g_fbtProfile; offsets=g_fbtOffsets;")
        self.assertLess(auto.index("sensorLock(g_kinectSensorMutex)"),auto.index("lock(g_fbtMutex)"))
        self.assertLess(auto.index("AcceptsFrame(CurrentFbtRouteLocked(),autoFrameGeneration)"),auto.index("AcceptFbtAutoFrameLocked(autoFrameGeneration,skeletonSampleMs"))
        self.assertLess(auto.index("lock.unlock();sensorLock.unlock();"),auto.index("SaveFbtAutoCandidate(candidate,revision,autoFrameGeneration)"))
        self.assertNotIn("g_fbtAuto.Observe(",kinect)
        self.assertIn("ObserveOwned(CurrentFbtRouteLocked(),generation,sampleTime,GetTickCount64()",desktop_v2)
        self.assertIn("g_fbtAutoCaptureSequence.Next()",desktop_v2)
        self.assertIn('if(!serial)return "ERROR:capture-generation-exhausted";',desktop_v2)
        command=section("static void DriverCommandThread()", "static bool PublishGamepadInputs(")
        self.assertLess(command.index("ParseFbtAvatarTargets(cmd.substr(16),target)"),command.index("BeginFbtAutoLocked(&target)"))
        self.assertIn("RetireFbtAutoLocked();",section("static void StopFbtProvider()", "static std::string DesktopV2Reply("))
        for transition in ("g_kinectSensorSelector.Disconnect();", "g_kinectSensorSelector.Stop();"):
            self.assertIn("RetireFbtAutoLocked();",kinect[kinect.rindex(transition):])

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
        for name in ("g_trackerWaist", "g_trackerChest", "g_trackerLeftElbow", "g_trackerRightElbow"):
            self.assertIn(f"{name}->HoldPoseZeroVel();", updates)
        self.assertIn("placementChanged[i],configured(i)", updates)
        self.assertIn("(configured(i)||placementChanged[i])&&!fresh(i)", updates)
        elevation = section("static void KinectElevationThread", "static void KinectThread")
        self.assertLess(elevation.index("!g_kinectSelectedActive.load())Sleep(10)"),elevation.index("SafeGetElevation(sensor, &initialAngle)"))
        self.assertLess(elevation.index("BeginDispatch(requested)"), elevation.index("SafeSetElevation(sensor, target)"))
        self.assertLess(elevation.index("SafeGetElevation(sensor, &phys)"), elevation.index("Complete(requested)"))
        self.assertIn("motionStableAtSample&&g_kinectTiltMailbox.MotionStable()", src)
        self.assertIn("jointRollMemory={};sFallbackRight={1,0,0};", src)
        smoothing = section("const auto smoothing = sdkSmoothing.Observe(", "const auto& floor = frame.vFloorClipPlane;")
        self.assertEqual(smoothing.count("g_kinectSmooth.load()"), 1)
        self.assertIn("ApplyKinectSdkSmoothing(rawConfidenceFrame, frame, amount", smoothing)
        self.assertLess(smoothing.index("SafeSmoothSkeleton(sensor, &candidate, sm)"), smoothing.index("if (smoothing.modeChanged)"))
        for reset in ("headMotion.Reset();", "g_hmd->HoldHeadVelocity();", "InvalidateHmdYawObservation();"):
            self.assertGreater(smoothing.index(reset), smoothing.index("if (smoothing.modeChanged)"))
        selection = section("std::array<vrfusion::KinectBodyCandidate,NUI_SKELETON_COUNT> candidates{};", "// B2: use exactly")
        self.assertIn("const auto& skel=rawConfidenceFrame.SkeletonData[i]", selection)
        self.assertNotIn("const auto& skel=frame.SkeletonData[i]", selection)
        for name in ("g_ctrlLeft","g_ctrlRight","g_trackerWaist","g_trackerChest","g_trackerLeftFoot",
                     "g_trackerRightFoot","g_trackerLeftKnee","g_trackerRightKnee","g_trackerLeftElbow","g_trackerRightElbow"):
            self.assertIn(name, smoothing)
        self.assertIn("if(tracker)tracker->RebaseSmoothingMode();", smoothing)
        self.assertGreater(smoothing.index("g_ctrlRight->RebaseSmoothingMode()"), smoothing.index("if (smoothing.modeChanged)"))
        guarded_rebase = section("    void UpdateGuardedTorso(", "    // Caller holds m_mutex. This is the worker's acquisition receipt")
        self.assertEqual(guarded_rebase.count("m_interp.HoldPublishedAndInvalidateBaseline();"), 2)
        self.assertEqual(src.count("m_interp.HoldPublishedAndInvalidateBaseline();") -
                         guarded_rebase.count("m_interp.HoldPublishedAndInvalidateBaseline();"), 3)
        self.assertIn("if(m_interp.adaptivePosition)m_interp.HoldPublishedAndInvalidateBaseline();",src)
        sdk = section("static bool SafeSmoothSkeleton(", "static bool SafeGetImageFrame(")
        self.assertLess(sdk.index("sm <= 0.0f"), sdk.index("NuiTransformSmooth("))
        self.assertIn("sp.fPrediction = 0.25f * (1.0f - sm * 0.5f);", sdk)
        hips = section("const auto hipRight=vecOf(rhip,lhip)", "// 2. Chest")
        self.assertLess(hips.index("if (hipConf > 0.5f)"), hips.index("UpdateTrustedPelvisRight"))
        self.assertEqual(src.count("if(frameFlipped) g_ctrlLeft->InvalidatePoseBaseline();"),1)
        self.assertEqual(src.count("if(frameFlipped) g_ctrlRight->InvalidatePoseBaseline();"),1)
        self.assertIn("GetRawRotation(hmdGyroMag,hmdLive,&hmdYawEpoch)", src)
        self.assertIn("ObserveHmdYawNeutral(hmdYawEpoch,bYaw,hYaw,true)", src)
        self.assertIn("g_hmd->ConfirmNeutralYawClick(dispatch.clickMs,roomValid)", src)

    def test_opt_in_alignment_and_physical_guard_evidence(self):
        self.assertNotIn("g_kinectTiltStableForAlign", src)
        self.assertLess(hmd.index("lin.tiltMoving = !m_headVelocityTiltGeneration"),
                        hmd.index("m_latencyAligner.Align(lin)"))
        self.assertLess(hmd.index("m_latencyAligner.Align(lin)"),
                        hmd.index("if (lin.tiltMoving || !m_headVelocityTiltGeneration"))
        self.assertEqual(hmd.count("g_kinectTiltMailbox.StableGeneration()"),2)
        self.assertIn("m_headVelocityTiltGeneration != stableTiltGeneration",hmd_pos)
        self.assertIn("m_headVelocityTiltGeneration.reset();",hmd_pos)
        capture = section("const bool alignOptIn = g_optInLatencyAlign.load", "radarSkeleton.ClearHands()")
        self.assertLess(capture.index("tiltBeforeFrame"),capture.index("SafeGetSkeletonFrame("))
        self.assertLess(capture.index("SafeGetSkeletonFrame("),capture.index("tiltAtReceipt"))
        velocity = section("std::optional<uint64_t> velocityTiltGeneration;", "bool ctrlLeftInferred")
        self.assertLess(capture.index("SafeGetSkeletonFrame("),capture.index("alignmentFrames.Observe("))
        self.assertLess(capture.index("alignmentFrames.Observe("),capture.index("rawConfidenceFrame=frame"))
        self.assertIn("frame.liTimeStamp.QuadPart>0",capture)
        self.assertIn("alignmentFrameCurrent && tiltBeforeFrame",velocity)
        self.assertIn("tiltBeforeFrame == tiltAtReceipt",velocity)
        self.assertIn("headMotionTiltGeneration != velocityTiltGeneration",velocity)
        self.assertIn("!alignOptIn || velocityTiltGeneration.has_value()",velocity)
        self.assertLess(velocity.index("velocityTiltGeneration != g_kinectTiltMailbox.StableGeneration()"),
                        velocity.index("g_hmd->UpdatePosition("))
        self.assertIn("hout.isFresh && hout.coupled",src)
        self.assertIn("sdec.isFresh && !p2HipConf",src)
        self.assertIn("ChairFootGrounded(tracked(st_lfoot),leftFootFloorY)",src)
        self.assertIn("leftFootFloorY=pointOf(lfoot).y-heightOffset",src)
        self.assertIn("ChairFootGrounded(tracked(st_rfoot),rightFootFloorY)",src)
        self.assertIn("rightFootFloorY=pointOf(rfoot).y-heightOffset",src)
        self.assertIn("sin.feetBothMeasured = feetBothMeasured",src)
        self.assertIn("sin.leftKneeMeasured = leftKneeMeasured",src)
        self.assertIn("sin.rightKneeMeasured = rightKneeMeasured",src)
        self.assertIn("shCP2.x - rawPelvisP2.x",src)

    def test_isolated_torso_collision_callsite(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        with tempfile.TemporaryDirectory(prefix="vrfusion-torso-collision-") as temp:
            path = Path(temp)
            source = path / "torso-fixture.cpp"
            source.write_text(torso_collision_fixture, encoding="utf-8")
            binary = path / ("torso-fixture.exe" if os.name == "nt" else "torso-fixture")
            if msvc:
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", "/O2", f"/I{root / 'driver_vrfusion/src'}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2", "-I", str(root / "driver_vrfusion/src"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)

    def test_isolated_chair_sit_callsite(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        with tempfile.TemporaryDirectory(prefix="vrfusion-chair-sit-") as temp:
            path = Path(temp)
            source = path / "chair-fixture.cpp"
            source.write_text(chair_sit_fixture, encoding="utf-8")
            binary = path / ("chair-fixture.exe" if os.name == "nt" else "chair-fixture")
            if msvc:
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", "/O2", f"/I{root / 'driver_vrfusion/src'}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2", "-I", str(root / "driver_vrfusion/src"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)

    def test_isolated_coupled_hands_callsite(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        with tempfile.TemporaryDirectory(prefix="vrfusion-coupled-hands-") as temp:
            path = Path(temp)
            source = path / "coupled-fixture.cpp"
            source.write_text(coupled_hands_fixture, encoding="utf-8")
            binary = path / ("coupled-fixture.exe" if os.name == "nt" else "coupled-fixture")
            if msvc:
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", "/O2", f"/I{root / 'driver_vrfusion/src'}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2", "-I", str(root / "driver_vrfusion/src"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)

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


    def test_auto_tilt_fallback_pelvf_and_chest_pitch_guards(self):
        self.assertIn("const uint64_t legFrameMs = skeletonSampleMs;", src)
        self.assertNotIn("const uint64_t legFrameMs = diagnostic.time;", src)
        updates = section("    void UpdateMeasuredLeg(uint64_t frameMs,", "    bool IsActivated() const")
        self.assertIn("AcceptPoseReceipt(frameMs,measured,xyzStrict)", updates)
        tilt_call = section("float midAngleDeg = 0.0f;", "Vector4 lhip")
        self.assertIn("shadowSeated || g_kinectSeated.load() || g_pendingSeatedChange.load()", tilt_call)
        self.assertIn("tiltUpFrames = 0;", tilt_call[tilt_call.index("} else {"):])
        self.assertIn("tiltDownFrames = 0;", tilt_call[tilt_call.index("} else {"):])
        chest_guard = section("cin.headTracked =", "cin.spine =")
        self.assertIn("NUI_SKELETON_POSITION_SHOULDER_CENTER] == NUI_SKELETON_POSITION_TRACKED", chest_guard)
        # A4/D4 and R2/U2 opt-in defaults and reset wiring.
        self.assertIn("g_optInFootLock{ false };", src)
        self.assertIn("g_optInThrowVelocity{ false };", src)
        load_cfg = section("static void LoadOptionalGuardSettings()", "static HANDLE")
        self.assertIn("opt_in_foot_lock_v1", load_cfg)
        self.assertIn("opt_in_throw_velocity_history_v1", load_cfg)
        inv = section("const auto invalidateBody = [&]()", "if (!wasTracked) return;")
        self.assertIn("legKinematicsGuard.Reset();", inv)
        self.assertIn("g_ctrlLeft->ResetThrowHistory();", inv)
        self.assertIn("g_ctrlRight->ResetThrowHistory();", inv)
        seated_sw = section("if (g_pendingSeatedChange.exchange(false))", "DWORD flags =")
        self.assertIn("legKinematicsGuard.Reset();", seated_sw)
        self.assertIn("g_ctrlLeft->ResetThrowHistory();", seated_sw)
        hands = section("bool ctrlLeftInferred =", "// Physical tracked points only")
        self.assertEqual(hands.count("guardRoomStable ? skeletonSampleMs : 0"), 2)
        # MEDIUM #3: IK leg pass must use isolated ikLegRollMemory (no double-stepping jointRollMemory).
        self.assertIn("std::array<FwdUpRollMemory,6> ikLegRollMemory{};", src)
        leg_block = section("auto applyLegOut =", "const uint64_t legFrameMs = skeletonSampleMs;")
        self.assertIn("ikQuatFromFwdUp(side,", leg_block)
        self.assertIn("ikQuatFromFwdUp(2 + side,", leg_block)
        self.assertIn("ikQuatFromFwdUp(4 + side,", leg_block)
        self.assertNotIn("quatFromFwdUp(4 + side", leg_block)
        self.assertNotIn("quatFromFwdUp(6 + side", leg_block)
        self.assertNotIn("quatFromFwdUp(8 + kneeIdx", leg_block)
        self.assertEqual(src.count("ikLegRollMemory={};") + src.count("ikLegRollMemory = {};"), 3)
        # B2 torso confidence guard (default-OFF parity, P2 chair-sit priority, lifecycle & bypass resets).
        self.assertIn("g_optInTorsoConfidence{ false };", src)
        self.assertIn("opt_in_torso_confidence_v1", load_cfg)
        self.assertIn("torsoConfidenceGuard.Reset();", inv)
        self.assertIn("torsoConfidenceGuard.Reset();", seated_sw)
        retire_fn = section("static void RetireElbowPreview()", "\nstatic void ")
        self.assertIn("g_torsoLossEpoch.fetch_add(1", retire_fn)
        b2_block = section("// B2 torso confidence guard", "auto lfOut=lfP, rfOut=rfP")
        self.assertIn("waistChairSitActive || chairSitSession.guard.IsChairSitActive()", b2_block)
        self.assertIn("configured(0) || placementChanged[0]", b2_block)
        self.assertIn("configured(1) || placementChanged[1]", b2_block)
        self.assertIn("profile[0] && !measured[0]", b2_block)
        self.assertIn("profile[1] && !measured[1]", b2_block)
        self.assertIn("rawConfidenceFrame", b2_block)
        self.assertIn("UpdateGuardedTorso(", b2_block)
        self.assertIn("waistGuardApplied = !tout.waist.bypassed;", b2_block)
        self.assertIn("chestGuardApplied = !tout.chest.bypassed;", b2_block)
        self.assertIn("g_optInTorsoConfidence.load(std::memory_order_relaxed)", b2_block)

        tilt_fn = section("static bool ComputeAutoTiltMidAngleDeg(", "// End pure tracking helpers.")
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        harness = "\n".join([
            "#ifdef NDEBUG", "#undef NDEBUG", "#endif",
            "#include <algorithm>", "#include <cassert>", "#include <cmath>", "#include <limits>",
            tilt_fn,
            "int main() {",
            "  const float nan = std::numeric_limits<float>::quiet_NaN();",
            "  const float inf = std::numeric_limits<float>::infinity();",
            "  float deg = 123.0f;",
            "  // Seated mode never commands physical motor.",
            "  assert(!ComputeAutoTiltMidAngleDeg(true, true, 0.5f, 2.0f, true, -0.8f, true, -0.8f, true, -0.3f, true, -0.3f, true, 0.0f, deg));",
            "  // Untracked/non-finite/out-of-range head rejected.",
            "  assert(!ComputeAutoTiltMidAngleDeg(false, false, 0.5f, 2.0f, true, -0.8f, true, -0.8f, false, 0, false, 0, true, 0, deg));",
            "  assert(!ComputeAutoTiltMidAngleDeg(false, true, nan, 2.0f, true, -0.8f, true, -0.8f, false, 0, false, 0, true, 0, deg));",
            "  assert(!ComputeAutoTiltMidAngleDeg(false, true, 0.5f, inf, true, -0.8f, true, -0.8f, false, 0, false, 0, true, 0, deg));",
            "  assert(!ComputeAutoTiltMidAngleDeg(false, true, 0.5f, 0.79f, true, -0.8f, true, -0.8f, false, 0, false, 0, true, 0, deg));",
            "  assert(!ComputeAutoTiltMidAngleDeg(false, true, 0.5f, 4.81f, true, -0.8f, true, -0.8f, false, 0, false, 0, true, 0, deg));",
            "  // Single tracked foot ignores untracked/glitch/NaN opposite foot.",
            "  assert(ComputeAutoTiltMidAngleDeg(false, true, 0.8f, 2.0f, true, -0.8f, false, -5.0f, false, 0, false, 0, true, 0, deg));",
            "  assert(std::fabs(deg - 0.0f) < 1e-4f);",
            "  assert(ComputeAutoTiltMidAngleDeg(false, true, 0.7f, 2.0f, false, nan, true, -0.7f, false, 0, false, 0, true, 0, deg));",
            "  assert(std::fabs(deg - 0.0f) < 1e-4f);",
            "  // Both feet tracked picks the lower valid foot.",
            "  assert(ComputeAutoTiltMidAngleDeg(false, true, 0.8f, 2.0f, true, -0.2f, true, -0.8f, false, 0, false, 0, true, 0, deg));",
            "  assert(std::fabs(deg - 0.0f) < 1e-4f);",
            "  // Single tracked knee ignores untracked opposite knee.",
            "  assert(ComputeAutoTiltMidAngleDeg(false, true, 0.75f, 2.0f, false, -5.0f, false, -5.0f, true, -0.3f, false, -4.0f, true, 0, deg));",
            "  assert(std::fabs(deg - 0.0f) < 1e-4f);",
            "  // Fallback requires TRACKED finite hip.",
            "  assert(!ComputeAutoTiltMidAngleDeg(false, true, 0.8f, 2.0f, false, 0, false, 0, false, 0, false, 0, false, 0.0f, deg));",
            "  assert(!ComputeAutoTiltMidAngleDeg(false, true, 0.8f, 2.0f, false, 0, false, 0, false, 0, false, 0, true, nan, deg));",
            "  assert(ComputeAutoTiltMidAngleDeg(false, true, 0.85f, 2.0f, false, 0, false, 0, false, 0, false, 0, true, 0.0f, deg));",
            "  assert(std::fabs(deg - 0.0f) < 1e-4f);",
            "  // Fallback pelvF seeds directly from HMD when no trusted pelvis forward exists (frameFlipped).",
            "  float fx = 0, fy = 0, fz = 0;",
            "  const float prev[3] = {0.0f, 0.0f, -1.0f};",
            "  SynthesizeFallbackPelvF(false, prev, 0.0f, 1.0f, fx, fy, fz);",
            "  assert(std::fabs(fx) < 1e-5f && std::fabs(fy) < 1e-5f && std::fabs(fz - 1.0f) < 1e-5f);",
            "  SynthesizeFallbackPelvF(false, prev, 0.6f, 0.8f, fx, fy, fz);",
            "  assert(std::fabs(fx - 0.6f) < 1e-5f && std::fabs(fy) < 1e-5f && std::fabs(fz - 0.8f) < 1e-5f);",
            "  SynthesizeFallbackPelvF(false, prev, 0.0f, 0.0f, fx, fy, fz);",
            "  assert(fx == 0.0f && fy == 0.0f && fz == -1.0f);",
            "  // Existing 0.7/0.3 blend retained when a trusted pelvis forward is active.",
            "  SynthesizeFallbackPelvF(true, prev, 0.0f, 1.0f, fx, fy, fz);",
            "  assert(std::fabs(fx) < 1e-5f && std::fabs(fy) < 1e-5f && std::fabs(fz + 1.0f) < 1e-5f);",
            "  // Non-finite HMD forward falls back safely.",
            "  SynthesizeFallbackPelvF(false, prev, nan, 1.0f, fx, fy, fz);",
            "  assert(fx == 0.0f && fy == 0.0f && fz == -1.0f);",
            "  return 0;",
            "}",
        ])
        with tempfile.TemporaryDirectory(prefix="vrfusion-tracking-guards-") as temp:
            path = Path(temp)
            source = path / "guards-fixture.cpp"
            source.write_text(harness, encoding="utf-8")
            binary = path / ("guards-fixture.exe" if os.name == "nt" else "guards-fixture")
            if msvc:
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", "/O2", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2", str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)

    def test_isolated_kinect_recenter_callsite(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        harness = r'''
#ifdef NDEBUG
#undef NDEBUG
#endif
#include <atomic>
#include <cassert>
#include <limits>
#include <mutex>
#include "floor_geometry.h"
#include "kinect_tilt_mailbox.h"
#include "kinect_diagnostic.h"
#include "driver_command_dispatch.h"
using namespace vrfusion;
using Command=DriverCommandKind;
static std::mutex g_kinectSensorMutex;
static KinectSensorSelector g_kinectSensorSelector;
static KinectRecenterSample g_kinectCenterObservation;
static KinectTiltMailbox g_kinectTiltMailbox;
static std::atomic<bool> g_running{true},g_kinectSelectedActive{false},g_kinectTracking{false},
    g_pendingSeatedChange{false},g_kinectSeated{false};
static std::atomic<float> g_kinectCenterZ{1.5f};
static uint64_t tick=0;
static unsigned yawResets=0;
static uint64_t GetTickCount64(){return tick;}
static void ResetHmdYawCorrection(){++yawResets;}
''' + section("static bool ApplyKinectRecenterLocked()", "static std::atomic<float> g_kinectHeightOffset") + r'''
static bool Dispatch(const char* command){
    std::lock_guard<std::mutex> selectedActionLock(g_kinectSensorMutex);
    const auto dispatch=ParseDriverCommand(command);
    bool applied=dispatch.valid;
''' + section("if (dispatch.Is(Command::RECENTER_KINECT)) {", " else if (dispatch.Is(Command::RESET_YAW_FIX))") + r'''
    else
''' + section("if (dispatch.Is(Command::SET_KINECT_SEATED)) {", " else if (dispatch.Is(Command::SET_KINECT_HEIGHT))") + r'''
    return applied;
}
static constexpr int NUI_SKELETON_TRACKED=2,NUI_SKELETON_POSITION_TRACKED=2,NUI_SKELETON_POSITION_HEAD=0;
struct RawBody {
    uint32_t dwTrackingID=7;int eTrackingState=NUI_SKELETON_TRACKED;
    FloorVec3 SkeletonPositions[1]{{0,.4f,2.f}};
    int eSkeletonPositionTrackingState[1]{NUI_SKELETON_POSITION_TRACKED};
};
static const float plane[4]={0,.8f,-.6f,1};
static const auto floorBasis=KinectFloorBasis::FromPlane(plane);
static std::optional<uint64_t> recenterFloorTilt;
static uint64_t lastMeasuredFloorMs=0;
static void Acquire(uint64_t skeletonSampleMs,bool newFloor=true,int kind=0){
    tick=skeletonSampleMs;
    const auto shadowTiltBefore=g_kinectTiltMailbox.StableGeneration();
    const auto shadowTiltAtReceipt=kind==6?std::optional<uint64_t>{999}:shadowTiltBefore;
    const bool motionStableAtSample=kind!=7, shadowSeated=g_kinectSeated.load();
    if(newFloor){
''' + section("recenterFloorTilt=motionStableAtSample", "s_hasLastFloor = true;") + r'''
        lastMeasuredFloorMs=skeletonSampleMs;
    }
    constexpr int i=0;
    struct {RawBody SkeletonData[1];} rawConfidenceFrame{};
    auto& inputRaw=rawConfidenceFrame.SkeletonData[i];
    RawBody skel{};
    const int st_head=kind==1?1:NUI_SKELETON_POSITION_TRACKED;
    if(kind==2) inputRaw.eSkeletonPositionTrackingState[0]=1;
    if(kind==3) inputRaw.SkeletonPositions[0].z=std::numeric_limits<float>::quiet_NaN();
    if(kind==4) inputRaw.dwTrackingID=8;
    const struct {bool invalidate;} selection{kind==5};
    const struct {KinectEnable enable;} skeletonDiag{kind==8?KinectEnable::Failed:KinectEnable::Enabled};
    const FloorVec3 rawHead{0,.42f,2.1f};
''' + section("// Manual recenter evidence:", "// ─── Auto-Tilt") + r'''
}
static void Select(char generation){
    KinectInventory inventory{};inventory.complete=true;inventory.count=1;
    inventory.entries[0]={L"fixture",true};
    g_kinectSensorSelector={};g_kinectSensorSelector.Observe(inventory,std::string(32,generation));
    assert(!g_kinectSensorSelector.CommitPending(inventory,{}).empty());
    g_kinectSensorSelector.Finish(true);g_kinectSelectedActive=true;g_kinectTracking=true;
}
static void Refuse(){
    const float old=g_kinectCenterZ.load();const unsigned yaw=yawResets;
    assert(!Dispatch("RECENTER_KINECT"));assert(g_kinectCenterZ.load()==old&&yawResets==yaw);
}
int main(){
    Select('a');tick=1000;Refuse(); // selected camera but no head has ever been measured
    Acquire(1000);tick=1249;assert(Dispatch("RECENTER_KINECT"));
    assert(std::abs(g_kinectCenterZ.load()-floorBasis.Vector({0,.42f,2.1f},false).z)<.00001f&&yawResets==1);
    tick=1250;Refuse(); // SDK stalled while ordinary body-tracked bit remains set
    for(int kind=1;kind<=8;++kind){Acquire(tick+1);Acquire(tick+1,true,kind);Refuse();}
    Acquire(tick+1);
    assert(g_kinectTiltMailbox.QueueManual(0));Refuse();
    auto move=g_kinectTiltMailbox.Claim();assert(g_kinectTiltMailbox.BeginDispatch(move));
    g_kinectTiltMailbox.Complete(move);Refuse(); // another same-angle generation
    Acquire(tick+1,false);Refuse(); // head fresh but floor belongs to prior tilt
    Acquire(tick+1);assert(Dispatch("RECENTER_KINECT"));assert(yawResets==2);
    Acquire(tick+1);Select('b');Refuse(); // old route even at a matching tick
    Acquire(tick+1);assert(Dispatch("TOGGLE_KINECT_SEATED"));Refuse();
    assert(Dispatch("TOGGLE_KINECT_SEATED"));g_pendingSeatedChange=false;Refuse(); // seat ABA
    Acquire(tick+1);assert(Dispatch("SET_KINECT_SEATED 1"));Refuse();
    g_pendingSeatedChange=false;Acquire(tick+1);assert(Dispatch("RECENTER_KINECT"));assert(yawResets==3);
    g_kinectTracking=false;Refuse();g_kinectTracking=true;
    g_kinectSelectedActive=false;Refuse();g_kinectSelectedActive=true;
    g_running=false;Refuse();g_running=true;
    g_kinectCenterObservation.Retire();Refuse();
    return 0;
}
'''
        self.assertIn("RetireKinectCenterObservation();", section("const auto invalidateBody =", "SOCKET radarSock"))
        self.assertIn("RetireKinectCenterObservation();", section("// A failed read and an unusable SDK frame", "// The SDK may stop delivering frames altogether"))
        self.assertIn("RetireKinectCenterObservation();", section("if (found) {", "const double skeletonWorkMs"))
        self.assertIn("selectedActionLock.lock();", section("if(vrfusion::RequiresActiveKinectSensor(dispatch)) {", "if(dispatch.Is(Command::FBT_FREEZE_CAPTURE)"))
        with tempfile.TemporaryDirectory(prefix="vrfusion-kinect-recenter-") as temp:
            path = Path(temp)
            source = path / "recenter.cpp"
            source.write_text(harness, encoding="utf-8")
            binary = path / ("recenter.exe" if os.name == "nt" else "recenter")
            if msvc:
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", "/O2", f"/I{root / 'driver_vrfusion/src'}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2", "-pthread", "-I", str(root / "driver_vrfusion/src"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)

    def test_isolated_fbt_auto_tpose_callsite(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        harness = r'''
#ifdef NDEBUG
#undef NDEBUG
#endif
#include <array>
#include <atomic>
#include <cassert>
#include <cstdint>
#include <mutex>
#include "fbt_calibration.h"
struct Vector4 {float x=0,y=0,z=0;};
enum TrackingState {NOT_TRACKED, TRACKED};
static std::mutex g_kinectSensorMutex,g_fbtMutex;
static vrfusion::KinectActiveRoute owner{};
static vrfusion::KinectActiveRoute CurrentFbtRouteLocked(){return owner;}
static vrfusion::FbtAuto g_fbtAuto;
static vrfusion::FbtProfile prior{1,2,3,4,5,6,7,8}, g_fbtProfile=prior;
static vrfusion::FbtOffsets g_fbtOffsets{};
static uint64_t g_fbtOffsetRevision=9, fixtureRevision=0, tick=0;
static uint64_t GetTickCount64(){return tick;}
static unsigned saves=0;
static uint64_t BeginFbtProfileWriteLocked(){return ++fixtureRevision;}
static bool SaveFbtAutoCandidate(const vrfusion::FbtProfile& candidate,uint64_t serial,uint64_t generation){
    assert(serial==fixtureRevision&&generation==g_fbtAuto.generation);
    g_fbtProfile=candidate;++saves;return true;
}
static std::atomic<bool> g_kinectSeated{false},g_pendingSeatedChange{false};
''' + section("static bool AcceptFbtAutoFrameLocked(", "static void InvalidateFbtProfileWriteLocked();") + r'''
static void Step(uint64_t skeletonSampleMs,int kind=0,bool mirror=false,float shift=0,bool feetTracked=false){
    tick=skeletonSampleMs;const auto autoFrameGeneration=g_fbtAuto.generation;
    g_kinectSeated=false;g_pendingSeatedChange=kind==6;
    const bool guardRoomStable=kind!=7,s_isFacingBack=kind==5;
    const bool headMeasured=true,hipMeasured=kind!=8,chestMeasured=true,shoulderCenterMeasured=true;
    Vector4 head{0,1.65f,0},hip{0,.90f,0},chest{0,1.20f,0},shCenter{0,1.40f,0};
    Vector4 lhip{-.12f,.90f,0},rhip{.12f,.90f,0},lknee{-.12f,.49f,0},rknee{.12f,.49f,0};
    Vector4 lshoulder{-.20f,1.40f,0},rshoulder{.20f,1.40f,0},lelbow{-.46f,1.40f,0},relbow{.46f,1.40f,0};
    Vector4 lfoot{-.12f,.03f,0},rfoot{.12f,.03f,0},lankle{-.12f,.10f,0},rankle{.12f,.10f,0};
    if(kind==1){lelbow.x=.06f;relbow.x=-.06f;}
    if(kind==2){lknee.y=rknee.y=.90f;lknee.z=rknee.z=.41f;}
    if(kind==3){for(auto* p:{&lshoulder,&rshoulder,&lelbow,&relbow}){p->z=p->x;p->x=0;}}
    if(kind==4){chest.z=.45f;}
    const TrackingState st_lhip=TRACKED,st_rhip=TRACKED,st_lknee=TRACKED,st_rknee=TRACKED;
    const TrackingState st_lelbow=TRACKED,st_relbow=TRACKED,st_lsh=TRACKED,st_rsh=TRACKED;
    const TrackingState st_lfoot=feetTracked?TRACKED:NOT_TRACKED,st_rfoot=st_lfoot,st_lankle=st_lfoot,st_rankle=st_lfoot;
    const auto tracked=[](TrackingState s){return s==TRACKED;};
    const auto pointOf=[&](Vector4 p){if(kind==9){p.x=-p.x;p.z=-p.z;}return Vector4{(mirror?-p.x:p.x)+shift,p.y,p.z};};
''' + section("const Vector4 joints[] = {hip,chest,lfoot,rfoot,lknee,rknee,lelbow,relbow};", "const bool jointMeasured[]=") + r'''
    assert(profile==g_fbtProfile&&offsets==g_fbtOffsets&&offsetRevision==g_fbtOffsetRevision);
}
static void Begin(uint64_t start,bool avatar=false){
    g_fbtProfile=prior;saves=0;
    if(avatar)g_fbtAuto.BeginAvatar(start,{},owner,1);
    else g_fbtAuto.Begin(start,owner,1);
}
int main(){
    owner.slot=1;owner.epoch.fill('a');
    uint64_t start=1000;
    for(int kind=1;kind<=9;++kind){
        Begin(start);
        for(unsigned i=0;i<24;++i)Step(start+i*33,kind);
        assert(!saves&&!g_fbtAuto.count&&g_fbtProfile==prior);
        start+=1500;
    }
    // A real length-only false positive: all relative segment lengths
    // are constant during translation; no automatic save until still.
    Begin(start);
    for(unsigned i=0;i<30;++i){Step(start+i*33,0,false,(i%2)?.10f:0.f);assert(!saves&&g_fbtAuto.count==1);}
    // The marker is measured in a frontal, mirrored anatomical frame.
    // Mapping change interrupts old sample accumulation.
    for(unsigned i=0;i<23;++i){Step(start+(30+i)*33,0,true);assert(!saves);}
    Step(start+53*33,0,true);
    assert(saves==1&&g_fbtAuto.status==vrfusion::FbtStatus::Ready&&g_fbtAuto.count==24);
    assert(g_fbtProfile[0]==prior[0]&&g_fbtProfile[2]==prior[2]&&g_fbtProfile[3]==prior[3]);
    // Unlike body-only fit, avatar fit retains the previous requirement
    // for measured feet/ankles. Missing geometry cannot commit.
    Begin(start+3000,true);
    for(unsigned i=0;i<24;++i)Step(start+3000+i*33);
    assert(!saves&&g_fbtAuto.count==0&&g_fbtProfile==prior);
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix="vrfusion-fbt-auto-tpose-") as temp:
            path = Path(temp)
            source = path / "auto_tpose.cpp"
            source.write_text(harness, encoding="utf-8")
            binary = path / ("auto_tpose.exe" if os.name == "nt" else "auto_tpose")
            if msvc:
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", "/O2", f"/I{root / 'driver_vrfusion/src'}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2", "-pthread", "-I", str(root / "driver_vrfusion/src"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)

    def test_isolated_sdk_smoothing_transaction_callsite(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        harness = r'''
#ifdef NDEBUG
#undef NDEBUG
#endif
#include <atomic>
#include <cassert>
#include <cstdint>
#include "kinect_smoothing.h"
#include "kinect_body_selection.h"
static constexpr int NUI_SKELETON_COUNT=6, NUI_SKELETON_TRACKED=2, NUI_SKELETON_POSITION_ONLY=1;
struct V {float x=0,y=0,z=0,w=0;};
struct Body {
    uint32_t eTrackingState=0,dwTrackingID=0,dwEnrollmentIndex=0,dwUserIndex=0,dwQualityFlags=0;
    uint32_t eSkeletonPositionTrackingState[2]{};
    V Position{},SkeletonPositions[2]{};
};
struct NUI_SKELETON_FRAME {
    struct{int64_t QuadPart=1;} liTimeStamp;
    uint32_t dwFrameNumber=1,dwFlags=0;
    V vFloorClipPlane{},vNormalToGravity{};
    Body SkeletonData[NUI_SKELETON_COUNT]{};
};
struct ResetSpy {int count=0;void Reset(){++count;}};
struct Tracker {int rebases=0;void RebaseSmoothingMode(){++rebases;}};
struct Hmd {int holds=0;void HoldHeadVelocity(){++holds;}};
static Tracker trackers[10]{};
static auto *g_ctrlLeft=&trackers[0],*g_ctrlRight=&trackers[1],*g_trackerWaist=&trackers[2],*g_trackerChest=&trackers[3];
static auto *g_trackerLeftFoot=&trackers[4],*g_trackerRightFoot=&trackers[5],*g_trackerLeftKnee=&trackers[6],*g_trackerRightKnee=&trackers[7];
static auto *g_trackerLeftElbow=&trackers[8],*g_trackerRightElbow=&trackers[9];
static Hmd hmd{}, *g_hmd=&hmd;
static ResetSpy coupledHandsGuard{},guardRoomEpoch{},legKinematicsGuard{},torsoConfidenceGuard{},headMotion{};
static int chairResets=0,yawInvalids=0,transforms=0,invalids=0,mutation=0;
static void resetChairSit(){++chairResets;}
static void InvalidateHmdYawObservation(){++yawInvalids;}
static std::atomic<float> g_kinectSmooth{.35f};
static vrfusion::KinectSdkSmoothing sdkSmoothing{};
static vrfusion::KinectBodySelection bodySelection{};
struct Diag{int tracked=0;bool accepted=false;
    void Observe(const vrfusion::KinectBodySelection&,int t,int,int,bool a,uint64_t){tracked=t;accepted=a;}
} skeletonDiag;
static void invalidateBody(){++invalids;}
static int *sensor=nullptr;
static bool SafeSmoothSkeleton(int*, NUI_SKELETON_FRAME* f,float sm){
    assert(sm==.35f);++transforms;
    f->SkeletonData[0].SkeletonPositions[0].x=.3f;
    if(mutation==1){f->SkeletonData[0].dwTrackingID=777;return false;}
    if(mutation==2){f->SkeletonData[0].dwTrackingID=123;}
    if(mutation==3){f->SkeletonData[1].eTrackingState=0;}
    return true;
}
static vrfusion::KinectBodyDecision Step(uint64_t skeletonSampleMs, float requested, int mut, uint32_t first, uint32_t second=0){
    g_kinectSmooth=requested;mutation=mut;NUI_SKELETON_FRAME frame{};
    frame.SkeletonData[0].dwTrackingID=first;frame.SkeletonData[0].eTrackingState=first?2:0;
    frame.SkeletonData[0].SkeletonPositions[0].x=.1f;
    frame.SkeletonData[1].dwTrackingID=second;frame.SkeletonData[1].eTrackingState=second?2:0;
    const NUI_SKELETON_FRAME rawConfidenceFrame=frame;
''' + section("const auto smoothing = sdkSmoothing.Observe(", "const auto& floor = frame.vFloorClipPlane;") + r'''
    assert(frame.SkeletonData[0].SkeletonPositions[0].x==(requested>0&&mut==0?.3f:.1f));
    assert(vrfusion::SameKinectSmoothingMetadata(rawConfidenceFrame,frame));
''' + section("std::array<vrfusion::KinectBodyCandidate,NUI_SKELETON_COUNT> candidates{};", "// B2: use exactly") + r'''
    return selection;
}
static void RebaseCount(int n){
    for(auto& t:trackers)assert(t.rebases==n);
    assert(coupledHandsGuard.count==n&&guardRoomEpoch.count==n&&legKinematicsGuard.count==n&&torsoConfidenceGuard.count==n&&headMotion.count==n);
    assert(hmd.holds==n&&chairResets==n&&yawInvalids==n);
}
int main(){
    auto d=Step(100,.35f,0,123);assert(d.index==0&&!d.invalidate);RebaseCount(0);
    d=Step(133,.35f,1,123);assert(d.index==0&&!d.invalidate);RebaseCount(1);
    d=Step(166,.35f,1,123);assert(d.index==0&&!d.invalidate);RebaseCount(1);
    d=Step(199,.35f,0,123);assert(d.index==0&&!d.invalidate);RebaseCount(2);
    // Transform tries to relabel foreign body as original selected tracking ID.
    d=Step(232,.35f,2,456);assert(!d.index&&d.invalidate&&invalids==1);RebaseCount(3);
    const int before=transforms;
    d=Step(265,0.f,0,123);assert(d.index==0&&!d.invalidate&&transforms==before);RebaseCount(3);
    d=Step(298,.35f,0,123);assert(d.index==0&&!d.invalidate);RebaseCount(4);
    // On new worker, transformed frame must not hide a second raw tracked body.
    bodySelection={};sdkSmoothing={};
    d=Step(331,.35f,3,123,456);assert(!d.index&&!d.invalidate&&!skeletonDiag.accepted&&skeletonDiag.tracked==2);
    d=Step(364,.35f,0,123);assert(d.index==0&&skeletonDiag.accepted&&skeletonDiag.tracked==1);
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix="vrfusion-sdk-smooth-") as temp:
            path = Path(temp)
            source = path / "sdk_smooth.cpp"
            source.write_text(harness, encoding="utf-8")
            binary = path / ("sdk_smooth.exe" if os.name == "nt" else "sdk_smooth")
            if msvc:
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", "/O2", f"/I{root / 'driver_vrfusion/src'}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2", "-I", str(root / "driver_vrfusion/src"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)

    def test_isolated_torso_confidence_callsite(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        msvc = Path(compiler).stem.lower() in ("cl", "clang-cl")
        harness = "\n".join([
            "#ifdef NDEBUG", "#undef NDEBUG", "#endif",
            "#include <atomic>", "#include <cassert>", "#include <cmath>", "#include <cstdint>", "#include <limits>", "#include <optional>",
            '#include "fbt_calibration.h"', '#include "floor_geometry.h"', '#include "torso_confidence_guard.h"',
            "enum TrackingState { NUI_SKELETON_POSITION_NOT_TRACKED, NUI_SKELETON_POSITION_INFERRED, NUI_SKELETON_POSITION_TRACKED };",
            "static constexpr int NUI_SKELETON_COUNT = 6;",
            "static constexpr int NUI_SKELETON_TRACKED = 2;",
            "static constexpr int NUI_SKELETON_POSITION_HIP_CENTER = 0;",
            "static constexpr int NUI_SKELETON_POSITION_SPINE = 3;",
            "struct Vector4 { float x=0,y=0,z=0; };",
            "struct Skel { uint32_t dwTrackingID=7; int eTrackingState=NUI_SKELETON_TRACKED; Vector4 SkeletonPositions[20]{}; TrackingState eSkeletonPositionTrackingState[20]{}; };",
            "struct RawFrame { Skel SkeletonData[NUI_SKELETON_COUNT]{}; };",
            "namespace vr { struct HmdQuaternion_t { double w=1,x=0,y=0,z=0; }; }",
            "struct TrackerSpy { float x=0,y=0,z=0; bool inferred=false,guarded=false,lost=false,isMeasured=false,isSynthetic=false; int updates=0,holds=0,invalids=0,leaves=0; uint64_t receipt=0;",
            "  void UpdatePose(uint64_t ms,float a,float b,float c,int,bool,bool i,bool,bool){receipt=ms;x=a;y=b;z=c;inferred=i;guarded=false;++updates;}",
            "  void UpdateGuardedTorso(uint64_t ms,float a,float b,float c,int,vrfusion_fbt::JointState st,bool meas,bool syn){",
            "    receipt=ms;x=a;y=b;z=c;guarded=true;lost=(st==vrfusion_fbt::JointState::Lost);isMeasured=meas;isSynthetic=syn;inferred=(syn||!meas);++updates;",
            "  }",
            "  void LeaveGuardedTorso(){++leaves;}",
            "  void HoldPoseZeroVel(){++holds;}",
            "  void InvalidateOffsetPose(){++invalids;}",
            "};",
            "static TrackerSpy waistSpy{}, chestSpy{};",
            "static TrackerSpy* g_trackerWaist=&waistSpy; static TrackerSpy* g_trackerChest=&chestSpy;",
            "static std::atomic<bool> g_optInTorsoConfidence{false}, g_kinectSeated{false}, g_pendingSeatedChange{false}, g_fbtFreezeActive{false};",
            "static std::atomic<uint64_t> g_torsoLossEpoch{1};",
            "static uint64_t fixtureTick=0; static uint64_t GetTickCount64(){return fixtureTick;}",
            "static bool KinectObservationFresh(uint64_t at,uint64_t now,uint64_t ttl){return at>0&&now>=at&&now-at<ttl;}",
            "struct TiltBox { std::optional<uint64_t> g=1; std::optional<uint64_t> StableGeneration() const { return g; } } g_kinectTiltMailbox;",
            "struct ChairGuard { bool active=false; bool IsChairSitActive() const { return active; } };",
            "struct ChairSession { ChairGuard guard; } chairSitSession;",
            "static vrfusion_fbt::TorsoConfidenceGuard torsoConfidenceGuard;",
            "struct Case {",
            "  uint64_t ms=1000; float rawSpineLen=0.25f, smoothSpineLen=0.25f; float waistX=0, chestX=0, rawX=0;",
            "  uint32_t skelId=7, rawId=7; int rawSlot=3; bool dupRawId=false;",
            "  int badRawAnchor=0; float badRawValue=0;",
            "  TrackingState stHip=NUI_SKELETON_POSITION_TRACKED, stSpine=NUI_SKELETON_POSITION_TRACKED;",
            "  TrackingState rawStHip=NUI_SKELETON_POSITION_TRACKED, rawStSpine=NUI_SKELETON_POSITION_TRACKED;",
            "  float chestConf=1.f; bool cfgW=false,cfgC=false,plcW=false,plcC=false,profW=false,profC=false,measW=true,measC=true,chair=false,room=true,floorOk=true,tiltOk=true,freshFrame=true;",
            "};",
            "static void Step(Case c){",
            "  fixtureTick=c.ms; waistSpy={}; chestSpy={}; chairSitSession.guard.active=c.chair;",
            "  const uint64_t skeletonSampleMs=c.ms, lastMeasuredFloorMs=c.floorOk?c.ms:0;",
            "  const bool guardRoomStable=c.room, motionStableAtSample=c.tiltOk, alignmentFrameCurrent=c.freshFrame;",
            "  const bool shadowSeated=false, mirror=false, s_isFacingBack=false;",
            "  const std::optional<uint64_t> shadowTiltBefore=1, shadowTiltAtReceipt=c.tiltOk?std::optional<uint64_t>(1):std::optional<uint64_t>(2);",
            "  const double heightOffset=0.0; struct{bool measured;} floorBasis{c.floorOk};",
            "  Skel skel{}; skel.dwTrackingID=c.skelId; skel.eSkeletonPositionTrackingState[0]=c.stHip; skel.eSkeletonPositionTrackingState[3]=c.stSpine;",
            "  RawFrame rawConfidenceFrame{};",
            "  for(int i=0;i<NUI_SKELETON_COUNT;++i){ rawConfidenceFrame.SkeletonData[i].eTrackingState=0; rawConfidenceFrame.SkeletonData[i].dwTrackingID=0; }",
            "  if(c.rawSlot>=0){",
            "    auto& r=rawConfidenceFrame.SkeletonData[c.rawSlot]; r.eTrackingState=NUI_SKELETON_TRACKED; r.dwTrackingID=c.rawId;",
            "    r.SkeletonPositions[0]={c.rawX,0.90f,2.0f}; r.SkeletonPositions[3]={c.rawX,0.90f+c.rawSpineLen,2.0f};",
            "    if(c.badRawAnchor==1) r.SkeletonPositions[0].z=c.badRawValue;",
            "    if(c.badRawAnchor==2) r.SkeletonPositions[3].z=c.badRawValue;",
            "    r.eSkeletonPositionTrackingState[0]=c.rawStHip; r.eSkeletonPositionTrackingState[3]=c.rawStSpine;",
            "  }",
            "  if(c.dupRawId){",
            "    auto& r2=rawConfidenceFrame.SkeletonData[5]; r2.eTrackingState=NUI_SKELETON_TRACKED; r2.dwTrackingID=c.rawId;",
            "    r2.SkeletonPositions[0]={c.rawX,0.90f,2.0f}; r2.SkeletonPositions[3]={c.rawX,0.90f+c.rawSpineLen,2.0f};",
            "    r2.eSkeletonPositionTrackingState[0]=c.rawStHip; r2.eSkeletonPositionTrackingState[3]=c.rawStSpine;",
            "  }",
            "  const auto unmirrored=[](const Vector4& v){return vrfusion::FbtPoint3{v.x,v.y,v.z};};",
            "  const vrfusion::FbtPoint3 waistOut{c.waistX,0.90f,2.0f}, chestP{c.chestX,0.90f+c.smoothSpineLen,2.0f};",
            "  const float chestConf=c.chestConf;",
            "  bool waistInferred=c.cfgW?false:false, waistChairSitActive=c.chair;",
            "  const int waistQuat=0, chestQuat=0;",
            "  const auto configured=[&](size_t i){return i==0?c.cfgW:c.cfgC;};",
            "  const auto fresh=[&](size_t i){return i==0?c.stHip==NUI_SKELETON_POSITION_TRACKED:c.stSpine==NUI_SKELETON_POSITION_TRACKED;};",
            "  const bool placementChanged[2]={c.plcW,c.plcC};",
            "  const int profile[2]={c.profW?20:0,c.profC?20:0};",
            "  const bool measured[2]={c.measW,c.measC};",
            section("// B2 torso confidence guard", "auto lfOut=lfP, rfOut=rfP"),
            "}",
            "int main(){",
            "  // Default OFF preserves exact legacy pass-through.",
            "  Case off; off.ms=100; off.rawSpineLen=0.10f; Step(off);",
            "  assert(waistSpy.updates==1 && !waistSpy.guarded && !waistSpy.inferred && chestSpy.updates==1 && !chestSpy.guarded && waistSpy.leaves==0 && chestSpy.leaves==0);",
            "  off.ms=133; off.badRawAnchor=1; off.badRawValue=std::numeric_limits<float>::quiet_NaN(); Step(off);",
            "  assert(waistSpy.updates==1 && !waistSpy.guarded && chestSpy.updates==1 && !chestSpy.guarded && waistSpy.leaves==0 && chestSpy.leaves==0);",
            "  g_optInTorsoConfidence=true;",
            "  // Tracked but malformed raw HIP/SPINE; finite smoothed pose cannot supply false evidence even before calibration.",
            "  for (int anchor : {1,2}) for(float bad : {std::numeric_limits<float>::quiet_NaN(), std::numeric_limits<float>::infinity(), -std::numeric_limits<float>::infinity()}){",
            "    torsoConfidenceGuard.Reset(); Case c; c.ms=200; c.badRawAnchor=anchor; c.badRawValue=bad; Step(c);",
            "    assert(!torsoConfidenceGuard.IsSpineCalibrated() && waistSpy.guarded && waistSpy.lost && !waistSpy.isMeasured && chestSpy.guarded && chestSpy.lost && !chestSpy.isMeasured);",
            "    Case good; good.ms=233; Step(good); assert(waistSpy.isMeasured && chestSpy.isMeasured && !torsoConfidenceGuard.IsSpineCalibrated());",
            "    for(uint64_t ms : {266ULL,583ULL,584ULL}){ c.ms=ms; Step(c);",
            "      assert(waistSpy.guarded && !waistSpy.isMeasured && chestSpy.guarded && !chestSpy.isMeasured);",
            "      assert(waistSpy.lost==(ms>583) && chestSpy.lost==(ms>583));",
            "      assert(waistSpy.isSynthetic==(ms<=583) && chestSpy.isSynthetic==(ms<=583)); }",
            "    c.ms=617; c.chair=true; c.plcC=true; Step(c);",
            "    assert(!waistSpy.guarded && !chestSpy.guarded && waistSpy.leaves==1 && chestSpy.leaves==1);",
            "  }",
            "  torsoConfidenceGuard.Reset();",
            "  // #708(2): raw (slot 3, len=0.25) calibrates & validates while smoothed output has len=0.10 (candidate room output kept smoothed).",
            "  for(uint64_t i=0;i<15;++i){ Case c; c.ms=1000+i*33; c.rawSpineLen=0.25f; c.smoothSpineLen=0.10f; Step(c); assert(waistSpy.guarded && waistSpy.isMeasured && !waistSpy.isSynthetic); }",
            "  assert(torsoConfidenceGuard.IsSpineCalibrated());",
            "  assert(std::fabs(chestSpy.y - 1.00f) < 1e-4f);",
            "  // #708(2): smoothed looks clean (0.25) but raw collapsed (0.10) -> rejected Held synthetic!",
            "  const uint64_t lastOk = 1000 + 14*33;",
            "  Case badRaw; badRaw.ms=lastOk+33; badRaw.rawSpineLen=0.10f; badRaw.smoothSpineLen=0.25f; Step(badRaw);",
            "  assert(waistSpy.guarded && waistSpy.isSynthetic && !waistSpy.isMeasured && chestSpy.isSynthetic && !chestSpy.isMeasured);",
            "  // #708(2): raw vs smoothed disagreement (raw Inferred, smoothed Tracked) downgrades to synthetic!",
            "  Case dis; dis.ms=lastOk+66; dis.rawStSpine=NUI_SKELETON_POSITION_INFERRED; dis.stSpine=NUI_SKELETON_POSITION_TRACKED; Step(dis);",
            "  assert(chestSpy.isSynthetic && !chestSpy.isMeasured);",
            "  // #708(2): raw ID mismatch or duplicate raw ID rejects/downgrades!",
            "  Case misId; misId.ms=lastOk+99; misId.rawId=99; Step(misId);",
            "  assert(!waistSpy.isMeasured && !chestSpy.isMeasured);",
            "  Case dupId; dupId.ms=lastOk+132; dupId.dupRawId=true; Step(dupId);",
            "  assert(!waistSpy.isMeasured && !chestSpy.isMeasured);",
            "  // #706: duplicate timestamp suppresses non-bypassed joint while executing legacy bypass immediately!",
            "  const uint64_t dupMs = lastOk+132;",
            "  Case normalDup; normalDup.ms=dupMs; Step(normalDup);",
            "  assert(waistSpy.updates==0 && waistSpy.holds==0 && waistSpy.invalids==0 && chestSpy.updates==0 && chestSpy.holds==0);",
            "  Case chairDup; chairDup.ms=dupMs; chairDup.chair=true; chairDup.waistX=2.0f; Step(chairDup);",
            "  assert(waistSpy.updates==1 && !waistSpy.guarded && waistSpy.x==2.0f && waistSpy.leaves==1 && chestSpy.updates==0 && chestSpy.leaves==0);",
            "  Case plcChestDup; plcChestDup.ms=dupMs; plcChestDup.plcC=true; plcChestDup.stSpine=NUI_SKELETON_POSITION_NOT_TRACKED; Step(plcChestDup);",
            "  assert(chestSpy.invalids==1 && chestSpy.leaves==1 && waistSpy.updates==0 && waistSpy.leaves==0);",
            "  Case profWaistDup; profWaistDup.ms=dupMs; profWaistDup.profW=true; profWaistDup.measW=false; Step(profWaistDup);",
            "  assert(waistSpy.holds==1 && waistSpy.leaves==1 && chestSpy.updates==0 && chestSpy.leaves==0);",
            "  // Waist and chest were both reset by duplicate bypass; fresh frame at +33 starts clean Measured.",
            "  Case postDup; postDup.ms=dupMs+33; postDup.waistX=1.8f; postDup.chestX=1.8f; postDup.rawX=1.8f; Step(postDup);",
            "  assert(waistSpy.guarded && waistSpy.isMeasured && waistSpy.x==1.8f);",
            "  assert(chestSpy.guarded && chestSpy.isMeasured && chestSpy.x==1.8f);",
            "  // Past 350ms hold from postDup emits Lost to UpdateGuardedTorso.",
            "  Case exp; exp.ms=postDup.ms+351; exp.rawSpineLen=0.10f; Step(exp);",
            "  assert(chestSpy.guarded && chestSpy.lost);",
            "  // Acquisition loss epoch bump resets spine calibration.",
            "  g_torsoLossEpoch.fetch_add(1);",
            "  Case afterLoss; afterLoss.ms=exp.ms+33; Step(afterLoss);",
            "  assert(!torsoConfidenceGuard.IsSpineCalibrated() && waistSpy.guarded && waistSpy.isMeasured);",
            "  // Invalid opt-in room/freshness context retires non-bypassed poses, never a legacy validity refresh.",
            "  Case badRoom; badRoom.ms=afterLoss.ms+33; badRoom.room=false; Step(badRoom);",
            "  assert(waistSpy.guarded && waistSpy.lost && chestSpy.guarded && chestSpy.lost && waistSpy.leaves==0);",
            "  Case badFloor; badFloor.ms=badRoom.ms+33; badFloor.floorOk=false; badFloor.cfgW=true; Step(badFloor);",
            "  assert(!waistSpy.guarded && waistSpy.leaves==1 && waistSpy.updates==1 && chestSpy.guarded && chestSpy.lost);",
            "  Case badTilt; badTilt.ms=badFloor.ms+33; badTilt.tiltOk=false; badTilt.chair=true; Step(badTilt);",
            "  assert(waistSpy.leaves==1 && !waistSpy.guarded && chestSpy.guarded && chestSpy.lost);",
            "  Case stale; stale.ms=badTilt.ms+33; stale.freshFrame=false; Step(stale);",
            "  assert(waistSpy.guarded && waistSpy.lost && chestSpy.guarded && chestSpy.lost);",
            "  // Unsupported explicit seated/frozen modes retain exact legacy authority.",
            "  Case seated; seated.ms=stale.ms+33; g_kinectSeated=true; Step(seated); g_kinectSeated=false;",
            "  assert(!waistSpy.guarded && !chestSpy.guarded && waistSpy.leaves==1 && chestSpy.leaves==1);",
            "  Case frozen; frozen.ms=seated.ms+33; g_fbtFreezeActive=true; Step(frozen); g_fbtFreezeActive=false;",
            "  assert(!waistSpy.guarded && !chestSpy.guarded && waistSpy.leaves==1 && chestSpy.leaves==1);",
            "  return 0;",
            "}",
        ])
        with tempfile.TemporaryDirectory(prefix="vrfusion-torso-conf-") as temp:
            path = Path(temp)
            source = path / "torso-conf-fixture.cpp"
            source.write_text(harness, encoding="utf-8")
            binary = path / ("torso-conf-fixture.exe" if os.name == "nt" else "torso-conf-fixture")
            if msvc:
                flags = ["/nologo", "/W4", "/WX", "/std:c++17", "/EHsc", "/utf-8", "/O2", f"/I{root / 'driver_vrfusion/src'}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2", "-I", str(root / "driver_vrfusion/src"), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)


if __name__ == "__main__":
    unittest.main()
