// VRFusion SteamVR Driver
// Full HMD + 2 Controllers + Full Body Trackers (Waist, Feet, Knees) via Kinect 360 SDK v1.8
// S21 FE Phone sends IMU over UDP 9550
// Xbox Controller mapped to VR controllers with anti-sleep keep-alive

#define WIN32_LEAN_AND_MEAN
#include "virtual_projection.h"
#include <windows.h>
#include <ole2.h>
#include <oleauto.h>
#include <winsock2.h>
#include <ws2tcpip.h>
#include <openvr_driver.h>
#include <thread>
#include <functional>
#include <atomic>
#include <mutex>
#include <cmath>
#include <cstring>
#include <algorithm>
#include <array>
#include <memory>
#include <string>
#include <vector>
#include <condition_variable>
#include <type_traits>

#include <timeapi.h>
#include <d3d11.h>
#include <dxgi.h>

#pragma comment(lib, "ws2_32.lib")
#pragma comment(lib, "Kinect10.lib")
#pragma comment(lib, "xinput.lib")
#pragma comment(lib, "winmm.lib")
#pragma comment(lib, "d3d11.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "oleaut32.lib")

#include <NuiApi.h>
#include <Xinput.h>

#include "haptic_output.h"
#include "input_publish_retry.h"
#include "gamepad_input_owner.h"
#include "menu_owner_win.h"
#include "floor_geometry.h"
#include "fbt_calibration.h"
#include "kinect_body_selection.h"
#include "kinect_diagnostic.h"
#include "kinect_sensor_selection.h"
#include "kinect_camera.h"
#include "kinect_camera_pipe.h"
#include "kinect_frame_budget.h"
#include "latency_alignment.h"
#include "chest_pitch_guard.h"
#include "coupled_hands_guard.h"
#include "fbt_leg_kinematics.h"
#include "torso_confidence_guard.h"
#include "throw_velocity_history.h"
#include "torso_collision_guard.h"
#include "thread_worker_schedule_win.h"
#include "chair_sit_guard.h"
#include "haptic_arbiter.h"
#include "hmd_imu.h"
#include "neutral_yaw_confirmation.h"
#include "imu_session.h"
#include "stereo_layout.h"
#include "display_settings_command.h"
#include "driver_command_dispatch.h"
#include "imu_session_control.h"
#include "stereo_frame_pool.h"
#include "gpu_stream_producer.h"
#include "l4_capture_coordinator.h"
#include "gpu_stream_gate.h"
#include "gpu_device_loss.h"
#include "audio_endpoints_win.h"
#include "mirror_lifecycle.h"
#include "present_cadence.h"
#include "render_timing_evidence.h"
#include "kinect_tilt_mailbox.h"
#include "pose_math.h"
#include "kinect_smoothing.h"
#include "depth_stability.h"
#include "kinect_pair_cadence.h"
#include "raw_pip_handoff.h"
#include "sole_reference.h"
#include "fbt_submission.h"

using namespace vr;

static_assert(vrfusion::IsCaptureDeviceLoss(static_cast<uint32_t>(DXGI_ERROR_DEVICE_REMOVED)));
static_assert(vrfusion::IsCaptureDeviceLoss(static_cast<uint32_t>(DXGI_ERROR_DEVICE_HUNG)));
static_assert(vrfusion::IsCaptureDeviceLoss(static_cast<uint32_t>(DXGI_ERROR_DEVICE_RESET)));
static_assert(!vrfusion::IsCaptureDeviceLoss(static_cast<uint32_t>(DXGI_ERROR_INVALID_CALL)));

// Network constants
static const int IMU_PORT = 9550; // Phone UDP port
static const int DRIVER_CMD_PORT = 9555; // PC Control Center UDP port
static const int RADAR_UDP_PORT = 9556;  // Rust VR Overlay Radar UDP port

#pragma pack(push, 1)
struct VFRadarPacket {
    char     magic[4];         // "VFRD"
    uint32_t seq;
    float    headX, headY, headZ;
    float    lhandX, lhandY, lhandZ;
    float    rhandX, rhandY, rhandZ;
    float    minObstacleDist;  // meters to nearest non-player object (99.0 if none)
    float    nearestObsX;      // relative X (OpenVR)
    float    nearestObsZ;      // relative Z (OpenVR)
    float    floorY;           // head height above floor (m)
    float    tiltDeg;          // Kinect motor tilt
    uint8_t  kinectTracking;   // 0 or 1
    uint8_t  imuAlive;         // 0 or 1
    uint8_t  gridW;            // 64
    uint8_t  gridH;            // 64
    uint8_t  grid[64 * 64];    // 0=empty, 1=floor, 2..255=obstacle height/intensity
};
#pragma pack(pop)
static_assert(sizeof(VFRadarPacket) == 4164, "Preserve the VFRD wire layout");

// Read and publish distance plus sample time as one snapshot.
static std::mutex g_obstacleSampleMutex;
static float g_nearestObstacleDist = 99.0f;
static uint64_t g_lastObstacleSampleMs = 0;
static uint64_t g_lastDepthCoverageMs = 0;
static int g_depthCoverage[3] = { -1, -1, -1 };
static int g_depthCoverage3x3[9] = { -1, -1, -1, -1, -1, -1, -1, -1, -1 };
static uint8_t g_depthLowEdgeBits = 0;
static vrfusion::DepthStabilityWindow g_depthStability; // g_obstacleSampleMutex
static vrfusion::SoleReferenceWindow g_soleReference; // g_obstacleSampleMutex
static vrfusion::DepthPairWindow g_depthPair; // g_obstacleSampleMutex
static std::atomic<bool> g_depthPairRetired{true};
static void RetireDepthPair(){
    g_depthPairRetired.store(true);
    std::unique_lock<std::mutex> lock(g_obstacleSampleMutex,std::try_to_lock);
    if(lock.owns_lock())g_depthPair.Reset();
}
static void RetireSoleReference(){std::lock_guard<std::mutex> lock(g_obstacleSampleMutex);g_soleReference.Reset();}
static std::mutex g_radarStateMutex;
static float g_radarFloorPlane[4] = { 0.0f, 1.0f, 0.0f, 1.0f };
static uint64_t g_lastRadarFloorSampleMs = 0;

static std::string g_phoneSenderIp;
static std::atomic<uint64_t> g_lastImuPacketTime{ 0 };
static std::mutex g_phoneIpMutex;
static std::atomic<uint64_t> g_phoneIpResetGen{ 0 };

static uint64_t ImuPacketAgeMs(bool& alive) {
    const uint64_t lastImuMs = g_lastImuPacketTime.load();
    const uint64_t nowMs = GetTickCount64();
    if (lastImuMs == 0) {
        alive = false;
        return 99999;
    }
    const uint64_t age = nowMs >= lastImuMs ? (nowMs - lastImuMs) : 0;
    alive = age < 2000;
    return age;
}

static float g_userIpdMeters = 0.063f;
static std::atomic<int> g_viewportIpdShift{0};
static std::atomic<float> g_kinectCenterZ{ 0.0f };

// ── Kinect Camera Stream & Passthrough ──
static vrfusion::l4::session::local::CaptureCoordinator g_l4Capture;
static std::atomic<uint64_t> g_kinectCamSelection{ 0 }; // 0: OFF, 1: RGB, 2: DEPTH, 3: IR, 4: PIP
static std::atomic<bool> g_kinectCamPipeActive{ false };
static std::atomic<bool> g_kinectSelectedActive{false};
static std::atomic<float> g_kinectAccX{ 0.0f };
static std::atomic<float> g_kinectAccY{ -1.0f };
static std::atomic<float> g_kinectAccZ{ 0.0f };
static std::atomic<float> g_kinectPitch{ 0.0f };
static std::atomic<float> g_kinectRoll{ 0.0f };
static std::shared_ptr<const std::vector<uint8_t>> g_kinectCamFrame;
static std::mutex g_kinectCamMutex;
static vrfusion::CameraFrameStamp g_kinectCamStamp;
static std::condition_variable g_kinectCamCv;
// Protected by the same camera mutex as selection/stamp; successful SDK
// stream open is distinct from a fresh camera frame.
static bool g_kinectColorAvailable=false, g_kinectDepthAvailable=false;

static void PublishCameraSelection(uint64_t previous,uint64_t next){
    if(previous!=next)g_l4Capture.ScopeChange([&]{g_kinectCamSelection.store(next);});
}
static void SetKinectSelectedActive(bool active){
    if(g_kinectSelectedActive.load()!=active)g_l4Capture.ScopeChange([&]{g_kinectSelectedActive.store(active);});
}

static void SetKinectCameraMode(int mode) {
    std::lock_guard<std::mutex> lk(g_kinectCamMutex);
    const auto previous = g_kinectCamSelection.load();
    PublishCameraSelection(previous,vrfusion::SelectCameraMode(previous,
        mode < 0 ? (vrfusion::CameraMode(previous) + 1) % 5 : mode));
}

static bool RequestKinectCameraMode(int mode,int& applied) {
    std::lock_guard<std::mutex> lk(g_kinectCamMutex);
    const auto previous=g_kinectCamSelection.load();
    applied=vrfusion::CameraMode(previous);
    const int requested=mode<0?(applied+1)%5:mode;
    if(requested!=0&&!g_kinectSelectedActive.load())return false;
    if(!vrfusion::CameraModeAvailable(requested,g_kinectColorAvailable,g_kinectDepthAvailable))return false;
    PublishCameraSelection(previous,vrfusion::SelectCameraMode(previous,requested));
    applied=requested;
    return true;
}

struct KinectCameraSnapshot { int mode; int64_t frameAgeMs; };
static KinectCameraSnapshot GetKinectCameraSnapshot() {
    std::lock_guard<std::mutex> lk(g_kinectCamMutex);
    const auto selection=g_kinectCamSelection.load();
    const auto now=std::chrono::steady_clock::now();
    KinectCameraSnapshot state{vrfusion::CameraMode(selection),-1};
    if(state.mode!=0 && vrfusion::CameraModeAvailable(state.mode,g_kinectColorAvailable,g_kinectDepthAvailable) &&
       g_kinectCamStamp.Current(selection,now))
        state.frameAgeMs=std::chrono::duration_cast<std::chrono::milliseconds>(now-g_kinectCamStamp.captured).count();
    return state;
}

static void SetKinectCameraAvailability(bool color,bool depth) {
    std::lock_guard<std::mutex> lk(g_kinectCamMutex);
    g_kinectColorAvailable=color; g_kinectDepthAvailable=depth;
    const auto selection=g_kinectCamSelection.load();
    if(!vrfusion::CameraModeAvailable(vrfusion::CameraMode(selection),color,depth))
        PublishCameraSelection(selection,vrfusion::SelectCameraMode(selection,0));
}

// ════════════════════════════════════════════════════════════════════
//  DirectX 11 Headless Stereo Named Pipe Streamer (Zero Windows)
// ════════════════════════════════════════════════════════════════════
// Phone display only. Reasons change under m_frameMutex; Present can take a
// lock-free generation snapshot. Odd epochs are standby, even are awake.
// Timing of the Windows handoff only; these times do not include encode or display.
static std::atomic<int64_t> g_phonePipeWriteStartedUs{0}, g_phonePipeWriteEndedUs{0}, g_phonePipeWriteDurationUs{-1};

static std::atomic<int64_t> g_phonePipeCaptureAgeUs{-1}, g_phonePipeSceneFpsMilli{-1};
static std::atomic<uint64_t> g_phonePipeStaleDrops{0}; // driver-lifetime scene admission drops
static std::atomic<bool> g_nativeActive{false};
static std::atomic<int64_t> g_nativeSceneFpsMilli{-1},g_nativeSceneUs{0};
static std::atomic<uint64_t> g_nativePublished{0},g_nativeDrops{0},g_nativeEpoch{2},g_nativeSceneEpoch{0};

static int64_t PhonePipeNowUs() {
    return std::chrono::duration_cast<std::chrono::microseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
}

// Process-lifetime diagnostic totals; compare two GET_CAPTURE_STAT samples.
// Relaxed atomics keep the rendering/capture threads independent of telemetry.
struct CaptureDiagnostics {
    std::atomic<uint64_t> present{0}, overwritten{0}, dequeued{0}, openFailed{0};
    std::atomic<uint64_t> keyAttempts{0}, keyFailed{0}, keyUs{0}, copyQueued{0};
    std::atomic<uint64_t> mapAttempts{0}, mapFailed{0}, mapUs{0};
    std::atomic<uint64_t> composeUs{0}, poolDrops{0}, published{0};
    std::atomic<uint64_t> pipeWrites{0}, pipeWriteUs{0};
    std::atomic<uint64_t> vsyncCalls{0}, vsyncWaitUs{0}, vsyncSpinUs{0}, vsyncLate{0};
};
static CaptureDiagnostics g_capture;
static void CountCapture(std::atomic<uint64_t>& counter, uint64_t value = 1) {
    counter.fetch_add(value, std::memory_order_relaxed);
}
static uint64_t ReadCapture(const std::atomic<uint64_t>& counter) {
    return counter.load(std::memory_order_relaxed);
}

class CVRFusionMirrorPresenter {
public:
    static const uint32_t STREAM_FRAME_BYTES = static_cast<uint32_t>(vrfusion::kStereoFrameBytes);

    CVRFusionMirrorPresenter() = default;
    ~CVRFusionMirrorPresenter() { Stop(); }

    void Start(uint32_t width, uint32_t height) {
        const auto result=m_lifecycle.Start(m_running,[this]{StopLocked();},[&]{
            m_width = width;
            m_height = height;
            m_nativeGate={};
            m_nativeRate={};
            {
                std::lock_guard<std::mutex> lk(m_presentMutex);
                m_pendingHandle = 0;
                m_pendingEpoch = 0;
                m_pendingPresentedUs = 0;
                m_presentCadence.Clear();m_renderTimingPresents.Clear();
                AdvancePresentCadenceGeneration();
            }
            {
                std::lock_guard<std::mutex> lk(m_frameMutex);
                m_frameEpoch = m_readyEpoch = 0;
                m_framePresentedUs = 0;
                m_frameHasScene = false;
                m_frameBuffer.reset();
                m_frameCounter = 0;
                g_nativeEpoch.store(m_phoneGate.Epoch());
                ClearPhonePipeTimingLocked();
            }
            m_framePool.Prepare();
            m_thread = std::thread(&CVRFusionMirrorPresenter::ThreadProc, this);
            m_pipeThread = std::thread(&CVRFusionMirrorPresenter::PipeThreadProc, this);
            m_mirrorPipeThread = std::thread(&CVRFusionMirrorPresenter::MirrorPipeThreadProc, this);
            m_camPipeThread = std::thread(&CVRFusionMirrorPresenter::KinectCamPipeThreadProc, this);
            m_l4Thread = std::thread([this]{g_l4Capture.Worker(m_running);});
        });
        if(result==MirrorWorkerLifecycle::StartResult::Failed)
            if(auto log=VRDriverLog())log->Log("VRFusion mirror presenter worker startup failed");
    }

    void Stop() { m_lifecycle.Stop([this]{StopLocked();}); }

private:
    void StopLocked() {
        g_l4Capture.ScopeChange([this]{m_running.store(false);});
        AdvancePresentCadenceGeneration();
        {std::lock_guard<std::mutex> lk(m_presentMutex);m_presentCadence.Clear();m_renderTimingPresents.Clear();}
        g_kinectCamPipeActive.store(false);
        m_presentCv.notify_all();
        m_frameCv.notify_all();
        g_kinectCamCv.notify_all();
        if (m_thread.joinable()) m_thread.join();
        if (m_pipeThread.joinable()) m_pipeThread.join();
        if (m_mirrorPipeThread.joinable()) m_mirrorPipeThread.join();
        if (m_camPipeThread.joinable()) m_camPipeThread.join();
        if (m_l4Thread.joinable()) m_l4Thread.join();
        g_l4Capture.CaptureExit();
        {
            std::lock_guard<std::mutex> lk(m_frameMutex);
            m_frameBuffer.reset();
            ClearPhonePipeTimingLocked();
        }
        m_camCopySnap.reset();
        m_camCopySequence = 0;
        m_framePool.Clear();
    }

public:
    void SetPhoneStandby(PhoneFrameGate::Reason reason, bool standby) {
        bool changed = false;
        uint64_t epoch = 0;
        {
            std::lock_guard<std::mutex> lk(m_frameMutex);
            if(m_phoneGate.WouldChange(reason,standby))
                g_l4Capture.ScopeChange([&]{changed=m_phoneGate.Set(reason,standby);});
            else changed=m_phoneGate.Set(reason,standby);
            if (changed) {
                epoch = m_phoneGate.Epoch();
                g_nativeEpoch.store(epoch);
                g_nativeSceneFpsMilli.store(-1);
                g_nativeSceneUs.store(0);
                g_phonePipeCaptureAgeUs.store(-1);
                g_phonePipeSceneFpsMilli.store(-1);
            }
        }
        if (changed) {
            m_native.UpdateEpoch(epoch);
            m_frameCv.notify_all();
        }
    }

    uint64_t PhoneEpoch() const { return m_phoneGate.Epoch(); }
    uint64_t CadenceGeneration() const {return m_presentCadenceGeneration.load();}

    void PresentTexture(SharedTextureHandle_t handle, uint64_t epoch, uint64_t compositorFrameId, bool fullMetadata, uint64_t cadenceGeneration,double vsyncTime=0.0) {
        if (!m_running || !handle) return;
        const int64_t presentedUs = PhonePipeNowUs();
        {
            std::lock_guard<std::mutex> lk(m_presentMutex);
            if (!m_running) return; // device-loss retirement may have preceded this lock
            if (epoch==m_phoneGate.Epoch()&&cadenceGeneration!=UINT64_MAX&&cadenceGeneration==CadenceGeneration()) {
                const auto at=presentedUs>0?static_cast<uint64_t>(presentedUs):0;
                m_presentCadence.Observe(epoch,at,compositorFrameId,fullMetadata);
                m_renderTimingPresents.Observe({epoch,cadenceGeneration},at,compositorFrameId,vsyncTime,fullMetadata);
            }
            CountCapture(g_capture.present);
            if (m_pendingHandle) CountCapture(g_capture.overwritten);
            m_pendingHandle = handle;
            m_pendingEpoch = epoch;
            m_pendingPresentedUs = presentedUs;
        }
        m_presentCv.notify_one();
    }

    std::string PresentCadenceReply() {
        vrfusion::PresentCadence sample;uint64_t epoch=0,generation=0;int64_t now=0;
        {std::unique_lock<std::mutex> lk(m_presentMutex,std::try_to_lock);
            if(!lk.owns_lock()||!m_running)return vrfusion::PresentCadence::Format(std::nullopt);
            epoch=m_phoneGate.Epoch();generation=CadenceGeneration();sample=m_presentCadence;now=PhonePipeNowUs();}
        if(!m_running||epoch!=m_phoneGate.Epoch()||generation==UINT64_MAX||generation!=CadenceGeneration()||now<=0)return vrfusion::PresentCadence::Format(std::nullopt);
        return vrfusion::PresentCadence::Format(sample.Read(epoch,static_cast<uint64_t>(now)));
    }
    vrfusion::render_evidence::PresentBatch RenderTimingPresents(vrfusion::render_evidence::Scope s,uint64_t now) {
        std::unique_lock<std::mutex> lk(m_presentMutex,std::try_to_lock);
        if(!lk.owns_lock()||!m_running||s.epoch!=m_phoneGate.Epoch()||s.generation!=CadenceGeneration())return {};
        return m_renderTimingPresents.Read(s,now);
    }

    std::optional<vrfusion::RawPipReport> RawPipReply(){
        std::unique_lock<std::mutex> lk(m_frameMutex,std::try_to_lock);
        if(!lk.owns_lock()||!m_running||!m_pipeConnected.load()||m_nativeActive.load())return {};
        const auto epoch=m_phoneGate.Epoch(),selection=g_kinectCamSelection.load();
        const auto result=m_rawPip.Read(epoch,selection,PhonePipeNowUs());
        if(!m_running||!m_pipeConnected.load()||m_nativeActive.load()||epoch!=m_phoneGate.Epoch()||
            selection!=g_kinectCamSelection.load())return {};
        return result;
    }

private:
    // Start/Stop already serialize on the lifecycle mutex. Saturate rather than reuse.
    void AdvancePresentCadenceGeneration(){const uint64_t old=CadenceGeneration();if(old!=UINT64_MAX)m_presentCadenceGeneration.store(old+1);}
    // Only the capture worker changes active state and publication buffers.
    void SetNativeActive(bool active) {
        if(m_nativeActive.exchange(active)==active)return;
        g_nativeActive.store(active);
        g_nativeSceneFpsMilli.store(-1);g_nativeSceneUs.store(0);
        m_nativeRate={};
        if(active) {
            // A reader may claim long after the READY mapping was published.
            // Start the no-source watchdog at actual activation.
            m_nativeGate.StartInputGrace(GetTickCount64());
            m_stagingEpoch[0]=m_stagingEpoch[1]=0;
            m_stagingPresentedUs[0]=m_stagingPresentedUs[1]=0;
            {std::lock_guard<std::mutex> lk(m_frameMutex);m_frameBuffer.reset();m_frameEpoch=m_readyEpoch=0;m_rawPip.Clear();++m_frameCounter;}
            g_phonePipeCaptureAgeUs.store(-1);g_phonePipeSceneFpsMilli.store(-1);g_phonePipeWriteEndedUs.store(0);
        }
        m_frameCv.notify_all();
        if(auto log=VRDriverLog())log->Log(active?"VRFusion native GPU stream ACTIVE":
            (m_running.load()?"VRFusion native GPU stream stopped; CPU fallback":"VRFusion native GPU stream stopped"));
    }
    void RetireNative(const char* reason) {
        if(m_native.HasMapping()||m_nativeActive.load()){
            if(auto log=VRDriverLog()){
                char msg[256];snprintf(msg,sizeof(msg),"VRFusion native GPU retire: %s",reason);
                log->Log(msg);
            }
        }
        m_native.Stop();SetNativeActive(false);m_native.Close();
    }
    vrfusion::l4::session::local::CaptureCoordinator::Scope L4Scope()const{
        const auto selection=g_kinectCamSelection.load();
        return {selection,m_phoneGate.Epoch(),m_running.load()&&vrfusion::CameraMode(selection)==4&&
            g_kinectSelectedActive.load()&&!m_pipeConnected.load()&&!m_mirrorConnected.load()&&!m_nativeActive.load()};
    }
    vrfusion::l4::session::Result PublishL4(ID3D11Texture2D* source,uint64_t epoch,
            bool sourceKeyChecked,IDXGIKeyedMutex* sourceKey){
        const auto selection=g_kinectCamSelection.load();
        uint64_t cameraSequence=0,cameraAt=0;
        std::shared_ptr<const std::vector<uint8_t>> camera;
        std::chrono::steady_clock::time_point captured{};
        if(!(epoch&1)){
            std::lock_guard<std::mutex> lock(g_kinectCamMutex);
            if(selection!=g_kinectCamSelection.load()||
               !g_kinectCamStamp.Current(selection,std::chrono::steady_clock::now())||
               !g_kinectCamFrame||g_kinectCamFrame->size()!=vrfusion::l4::CameraBytes)
                return vrfusion::l4::session::Result::NotReady;
            camera=g_kinectCamFrame;cameraSequence=g_kinectCamStamp.sequence;captured=g_kinectCamStamp.captured;
        }
        if(camera){
            // Convert age conservatively to the same-boot millisecond clock.
            const auto steadyNow=std::chrono::steady_clock::now();
            if(steadyNow<captured)return vrfusion::l4::session::Result::NotReady;
            const auto age=std::chrono::duration_cast<std::chrono::milliseconds>(steadyNow-captured).count()+1;
            const auto now=GetTickCount64();
            if(age>=500||now<=static_cast<uint64_t>(age))return vrfusion::l4::session::Result::NotReady;
            cameraAt=now-static_cast<uint64_t>(age);
        }
        LARGE_INTEGER qpc{};if(!QueryPerformanceCounter(&qpc)||qpc.QuadPart<=0)return vrfusion::l4::session::Result::NotReady;
        return g_l4Capture.Publish(m_pContext,source,sourceKeyChecked,sourceKey,
            camera?camera->data():nullptr,camera?camera->size():0,selection,cameraSequence,cameraAt,
            epoch,static_cast<uint64_t>(qpc.QuadPart),g_viewportIpdShift.load(),[this]{return L4Scope();});
    }
    bool NativeAllowed() const {
        return vrfusion::CameraMode(g_kinectCamSelection.load())==0 &&
            !m_pipeConnected.load() && !m_mirrorConnected.load();
    }
    void EnsureNativeMapping(uint64_t epoch) {
        if(m_native.HasMapping()||!NativeAllowed())return;
        vrfusion::CaptureDeviceLossObservation<HRESULT> loss;
        const bool initialized=m_native.Init(m_pDevice,epoch,&loss);
        // Init has returned and released its map lock; ordinary false (busy,
        // unsupported or retry delay) remains the existing fallback path.
        if(loss.First()!=HRESULT{}&&RetireCaptureDeviceLoss(loss.First()))return;
        if(!initialized && m_native.HasMapping())m_native.Close();
        if(initialized){
            // A newer epoch may have been published while GPU resources were
            // created. Preserve the latest gate state before any reader claim.
            m_native.UpdateEpoch(m_phoneGate.Epoch());
            if(auto log=VRDriverLog())log->Log((epoch&1)?"VRFusion native GPU READY (standby black reconnect)":"VRFusion native GPU READY (scene)");
        }
    }
    bool PublishNative(ID3D11Texture2D* source,uint64_t epoch,bool sourceKeyChecked=false,IDXGIKeyedMutex* sourceKey=nullptr) {
        vrfusion::CaptureDeviceLossObservation<HRESULT> loss;
        if(!m_native.Copy(m_pContext,source,epoch,g_viewportIpdShift.load(),sourceKeyChecked,sourceKey,&loss)){
            g_nativeDrops.fetch_add(1,std::memory_order_relaxed);
            // Copy has finished the original key/cleanup path. A generic
            // drop is not device loss; only its exact observed HRESULT is.
            if(loss.First()!=HRESULT{})RetireCaptureDeviceLoss(loss.First());
            return false;
        }
        g_nativePublished.fetch_add(1,std::memory_order_relaxed);
        if(m_phoneGate.Epoch()!=epoch || (epoch&1)) {
            g_nativeSceneUs.store(0);g_nativeSceneFpsMilli.store(-1);m_nativeRate={};
        }else{
            const auto now=PhonePipeNowUs();
            g_nativeSceneUs.store(now);g_nativeSceneFpsMilli.store(m_nativeRate.Observe(now,epoch,true));
            g_nativeSceneEpoch.store(epoch);
        }
        return true;
    }

    // Caller holds m_frameMutex. A write already handed to the OS cannot be
    // recalled; its eventual completion cannot republish live timing after
    // confirmed device-loss retirement.
    void ClearPhonePipeTimingLocked() {
        m_rawPip.Clear();
        g_phonePipeWriteStartedUs.store(0);
        g_phonePipeWriteEndedUs.store(0);
        g_phonePipeWriteDurationUs.store(-1);
        g_phonePipeCaptureAgeUs.store(-1);
        g_phonePipeSceneFpsMilli.store(-1);
    }
    PhoneFrameCursor::WriteAdmission BeginPhonePipeWrite(uint64_t epoch,bool hasScene,int64_t presentedUs,int64_t& writeStartedUs) {
        std::lock_guard<std::mutex> lk(m_frameMutex);
        // Sample AFTER lock contention and recheck epoch/native ownership before
        // committing any timing or handing the first whole frame to the pipe.
        writeStartedUs=PhonePipeNowUs();
        const auto admission=PhoneFrameCursor::AdmitWrite(m_running.load(),m_nativeActive.load(),epoch,
            m_phoneGate.Epoch(),hasScene,presentedUs,writeStartedUs);
        if(admission==PhoneFrameCursor::WriteAdmission::StaleScene)g_phonePipeStaleDrops.fetch_add(1,std::memory_order_relaxed);
        if(admission==PhoneFrameCursor::WriteAdmission::Ready)g_phonePipeWriteStartedUs.store(writeStartedUs);
        return admission;
    }
    bool BeginKinectCameraPipe() {
        std::lock_guard<std::mutex> lk(m_frameMutex);
        if (!m_running || !g_kinectSelectedActive.load()) return false;
        g_kinectCamPipeActive.store(true);
        return true;
    }
    void FinishPhonePipeWrite(bool writeOk, int64_t writeStartedUs, int64_t writeEndedUs,
                              int64_t presentedUs, uint64_t epoch, PhoneSceneRate& sceneRate,
                              std::optional<vrfusion::RawPipTag> pipTag={}) {
        std::lock_guard<std::mutex> lk(m_frameMutex);
        if (!m_running) return; // retirement clears the published fields under this lock
        m_rawPip.Finish(pipTag,epoch,m_phoneGate.Epoch(),g_kinectCamSelection.load(),writeOk,writeStartedUs,writeEndedUs);
        if (writeOk) {
            const int64_t captureAge = PhoneFrameCursor::CaptureAgeAtWrite(presentedUs, writeStartedUs, epoch, m_phoneGate.Epoch());
            g_phonePipeCaptureAgeUs.store(captureAge);
            g_phonePipeSceneFpsMilli.store(sceneRate.Observe(writeEndedUs, epoch, captureAge >= 0));
            g_phonePipeWriteDurationUs.store(writeEndedUs - writeStartedUs);
            g_phonePipeWriteEndedUs.store(writeEndedUs);
        } else {
            g_phonePipeCaptureAgeUs.store(-1);
            g_phonePipeSceneFpsMilli.store(-1);
            g_phonePipeWriteEndedUs.store(0);
        }
        g_phonePipeWriteStartedUs.store(0);
    }

    // Capture thread only: existing API explicitly reported loss of its
    // device. Do not retry on the invalid device, guess from generic errors,
    // or self-join; ThreadProc exits through its ordinary owned release tail.
    bool RetireCaptureDeviceLoss(HRESULT error) {
        if (!vrfusion::IsCaptureDeviceLoss(static_cast<uint32_t>(error))) return false;
        m_running.store(false);
        {
            std::lock_guard<std::mutex> lk(m_presentMutex);
            m_pendingHandle = 0;
            m_pendingEpoch = 0;
            m_pendingPresentedUs = 0;
        }
        {
            std::lock_guard<std::mutex> lk(m_frameMutex);
            m_frameBuffer.reset();
            m_frameEpoch = m_readyEpoch = 0;
            m_framePresentedUs = 0;
            m_frameHasScene = false;
            ClearPhonePipeTimingLocked();
            g_kinectCamPipeActive.store(false);
        }
        m_stagingEpoch[0] = m_stagingEpoch[1] = 0;
        m_stagingPresentedUs[0] = m_stagingPresentedUs[1] = 0;
        g_nativeSceneFpsMilli.store(-1);
        g_nativeSceneUs.store(0);
        m_presentCv.notify_all();
        m_frameCv.notify_all();
        g_kinectCamCv.notify_all();
        RetireNative("capture device loss");
        if (auto log=VRDriverLog()) log->Log("VRFusion capture stopped: device loss reported; requires later HMD activation");
        return true;
    }
    void ThreadProc() {
        D3D_FEATURE_LEVEL featureLevels[] = { D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0 };
        D3D_FEATURE_LEVEL obtainedLevel;

        HRESULT hr = D3D11CreateDevice(
            nullptr,
            D3D_DRIVER_TYPE_HARDWARE,
            nullptr,
            0,
            featureLevels,
            3,
            D3D11_SDK_VERSION,
            &m_pDevice,
            &obtainedLevel,
            &m_pContext
        );

        if (FAILED(hr) || !m_pDevice || !m_pContext) {
            if(m_pContext){m_pContext->Release();m_pContext=nullptr;}
            if(m_pDevice){m_pDevice->Release();m_pDevice=nullptr;}
            m_running.store(false);
            m_frameCv.notify_all();
            g_kinectCamCv.notify_all();
            return;
        }

        SharedTextureHandle_t activeHandle = 0;
        ID3D11Texture2D* pSharedTex = nullptr;
        IDXGIKeyedMutex* pSharedKeyed = nullptr;
        bool sharedKeyChecked = false;
        bool l4ExactSource=false,l4RawCleared=false;
        uint64_t l4BlackAt=0;
        const auto clearL4Raw=[&]{
            if(l4RawCleared)return;
            {std::lock_guard<std::mutex> lk(m_frameMutex);m_frameBuffer.reset();m_frameEpoch=m_readyEpoch=0;m_rawPip.Clear();}
            l4RawCleared=true;
        };
        const auto releaseSharedSource = [&]() {
            if (pSharedKeyed) { pSharedKeyed->Release(); pSharedKeyed = nullptr; }
            if (pSharedTex) { pSharedTex->Release(); pSharedTex = nullptr; }
            activeHandle = 0;
            sharedKeyChecked = false;
            l4ExactSource=false;
        };

        // A terminal creation failure skips the loop but takes the same
        // owned release tail, including partly created staging textures.
        CreateStagingTextures();

        while (m_running) {
            SharedTextureHandle_t curHandle = 0;
            uint64_t curEpoch = 0;
            int64_t curPresentedUs = 0;
            {
                std::unique_lock<std::mutex> lk(m_presentMutex);
                m_presentCv.wait_for(lk, std::chrono::milliseconds(25), [this]() {
                    return m_pendingHandle != 0 || !m_running;
                });
                if (!m_running) break;
                curHandle = m_pendingHandle;
                curEpoch = m_pendingEpoch;
                curPresentedUs = m_pendingPresentedUs;
                m_pendingHandle = 0;
            }

            const auto liveEpoch=m_phoneGate.Epoch();
            const auto nowMs=GetTickCount64();
            if(m_nativeGate.Update(liveEpoch)){
                m_nativeGate.StartInputGrace(nowMs);m_nativeRate={};
                g_nativeSceneFpsMilli.store(-1);g_nativeSceneUs.store(0);
                m_native.UpdateEpoch(liveEpoch);
            }
            // After a native reader stops in standby SteamVR need not call
            // Present again. Recreate a generation from the last exact source
            // capability, generating black only on the already-existing device.
            if(m_nativeGate.CanRestoreBlack(liveEpoch)){
                EnsureNativeMapping(liveEpoch);
                if(!m_running)break;
            }
            if(m_native.HasMapping()){
                if(m_native.Status()==vrfusion_gpu_stream::kStopped || !NativeAllowed()){
                    RetireNative(!NativeAllowed()?"raw reader or camera composition":"producer or reader stopped");
                } else {
                    m_native.Tick(true,liveEpoch,false);
                    if(m_native.Status()==vrfusion_gpu_stream::kStopped) RetireNative("reader claim/heartbeat lost");
                    else SetNativeActive(m_native.Status()==vrfusion_gpu_stream::kActive);
                }
            }
            if(m_nativeActive.load()){
                if(liveEpoch&1){
                    // Runtime may stop calling Present in standby. Generate GPU
                    // black at 10 fps on this independent worker, no CPU staging.
                    if(m_nativeGate.BlackDue(nowMs)&&m_phoneGate.Epoch()==liveEpoch) {
                        if(PublishNative(nullptr,liveEpoch))m_nativeGate.BlackPublished(nowMs);
                    }
                    if(!m_running)break;
                    continue;
                }
                if(m_nativeGate.InputStale(nowMs))RetireNative("awake frame input timeout >1000ms");
            }
            // L4 is independent of the VGS2 map and default raw route. A
            // live reserved owner can submit only its matching selected PiP.
            const bool l4Reserved=g_l4Capture.Tick(m_pDevice,l4ExactSource,[this]{return L4Scope();});
            if(l4Reserved&&(liveEpoch&1)){
                clearL4Raw();
                if(!l4BlackAt||nowMs-l4BlackAt>=100){
                    if(PublishL4(nullptr,liveEpoch,true,nullptr)==vrfusion::l4::session::Result::Frame)l4BlackAt=nowMs;
                }
                continue;
            }
            if(!l4Reserved){l4BlackAt=0;l4RawCleared=false;}
            if (curHandle != 0 && m_pDevice && m_pContext) {
                CountCapture(g_capture.dequeued);
                if (!pSharedTex || curHandle != activeHandle) {
                    releaseSharedSource();
                    HRESULT openHr = m_pDevice->OpenSharedResource(
                        (HANDLE)curHandle,
                        __uuidof(ID3D11Texture2D),
                        (void**)&pSharedTex
                    );
                    if (SUCCEEDED(openHr) && pSharedTex) {
                        activeHandle = curHandle;
                        const HRESULT qhr = pSharedTex->QueryInterface(__uuidof(IDXGIKeyedMutex), (void**)&pSharedKeyed);
                        if (qhr == E_NOINTERFACE) {
                            pSharedKeyed = nullptr;
                            sharedKeyChecked = true;
                        } else if (SUCCEEDED(qhr) && pSharedKeyed) {
                            sharedKeyChecked = true;
                        } else {
                            pSharedKeyed = nullptr;
                            sharedKeyChecked = false;
                        }
                        D3D11_TEXTURE2D_DESC desc;
                        pSharedTex->GetDesc(&desc);
                        if (desc.Width != m_width || desc.Height != m_height || desc.Format != m_format) {
                            m_width = desc.Width;
                            m_height = desc.Height;
                            m_format = desc.Format;
                            m_cpuUnsupportedFormatLogged = false;
                            if (!CreateStagingTextures()) break;
                        }
                    } else {
                        CountCapture(g_capture.openFailed);
                        if (RetireCaptureDeviceLoss(openHr)) break;
                        m_nativeGate.RememberSource(false);
                        if(m_native.HasMapping())RetireNative("shared source open failed");
                    }
                }

                if (pSharedTex) {
                    // Only exact RGBA8 stereo (no implicit conversion), no
                    // camera composition and no raw mirror consumers. Optical
                    // shift is handled by clipped GPU copies in the producer.
                    const bool exact=vrfusion_gpu_stream::Producer::Exact(pSharedTex);
                    l4ExactSource=exact&&sharedKeyChecked;
                    m_nativeGate.RememberSource(exact);
                    if(!exact&&!m_nativeUnsupportedLogged){
                        m_nativeUnsupportedLogged=true;
                        D3D11_TEXTURE2D_DESC d{};pSharedTex->GetDesc(&d);char msg[192];
                        snprintf(msg,sizeof(msg),"VRFusion native GPU unsupported source %ux%u format=%u mip=%u array=%u samples=%u; CPU fallback",
                          d.Width,d.Height,(unsigned)d.Format,d.MipLevels,d.ArraySize,d.SampleDesc.Count);
                        if(auto log=VRDriverLog())log->Log(msg);
                    }else if(exact)m_nativeUnsupportedLogged=false;
                    const bool epochFresh=curEpoch==m_phoneGate.Epoch() && !(curEpoch&1);
                    if(!exact && m_native.HasMapping())RetireNative("non-exact RGBA source");
                    if(exact && epochFresh && NativeAllowed()){
                        EnsureNativeMapping(curEpoch);
                        if(!m_running)break;
                        if(m_native.HasMapping()){
                            m_native.UpdateEpoch(m_phoneGate.Epoch());
                            m_native.Tick(true,curEpoch,false);
                            if(m_native.Status()==vrfusion_gpu_stream::kStopped)RetireNative("reader claim/heartbeat lost during source publication");
                            else SetNativeActive(m_native.Status()==vrfusion_gpu_stream::kActive);
                        }
                    } else if(!NativeAllowed() && m_native.HasMapping()){
                        RetireNative("raw reader or camera composition during source publication");
                    }
                    if(m_nativeActive.load()){
                        if(!exact || !NativeAllowed()){
                            RetireNative("source no longer eligible");
                        } else {
                            if(m_nativeGate.Scene(curEpoch) && curEpoch==m_phoneGate.Epoch()){
                                m_nativeGate.RecordSceneInput(curEpoch,GetTickCount64());
                                PublishNative(pSharedTex,curEpoch,sharedKeyChecked,pSharedKeyed);
                            }
                            if(!m_running)break;
                            continue; // Stale epoch, busy ring or source = drop; no CPU staging.
                        }
                    }
                    if(g_l4Capture.Tick(m_pDevice,l4ExactSource,[this]{return L4Scope();})){
                        clearL4Raw();
                        // Capture remains single-owner. No staging, scene-only
                        // substitute or extra camera acquisition for this route.
                        if(epochFresh){
                            const auto result=PublishL4(pSharedTex,curEpoch,sharedKeyChecked,pSharedKeyed);
                            if(result==vrfusion::l4::session::Result::Retired)releaseSharedSource();
                        }
                        continue;
                    }
                    int writeStg = m_stagingIdx;
                    int readStg = 1 - m_stagingIdx;

                    m_stagingEpoch[writeStg] = 0;
                    m_stagingPresentedUs[writeStg] = 0;
                    const auto copyToStaging = [&]() {
                        if (!m_pStagingTex[writeStg]) return;
                        m_pContext->CopyResource(m_pStagingTex[writeStg], pSharedTex);
                        CountCapture(g_capture.copyQueued);
                        m_stagingEpoch[writeStg] = curEpoch;
                        m_stagingPresentedUs[writeStg] = curPresentedUs;
                    };
                    bool abandonedShared = false;
                    if (pSharedKeyed) {
                        const int64_t keyStartUs = PhonePipeNowUs();
                        const HRESULT keyHr = pSharedKeyed->AcquireSync(0, 10);
                        CountCapture(g_capture.keyAttempts);
                        CountCapture(g_capture.keyUs, PhonePipeNowUs() - keyStartUs);
                        if (keyHr == S_OK) {
                            copyToStaging();
                            if (pSharedKeyed->ReleaseSync(0) != S_OK) abandonedShared = true;
                        } else {
                            CountCapture(g_capture.keyFailed);
                            if (keyHr == WAIT_ABANDONED) abandonedShared = true;
                        }
                    } else if (sharedKeyChecked) {
                        copyToStaging();
                    }
                    if (abandonedShared) {
                        if (auto log = VRDriverLog()) log->Log("VRFusion capture: keyed mutex abandoned/release failed; reopening shared source");
                        releaseSharedSource();
                        m_stagingIdx = readStg;
                        continue;
                    }

                    // An allocated staging texture is not valid until a copy was queued.
                    // Map can still wait for the GPU; measure that in capture age.
                    if (m_pStagingTex[readStg] && m_stagingEpoch[readStg] != 0) {
                        D3D11_MAPPED_SUBRESOURCE mapped = {};
                        const int64_t mapStartUs = PhonePipeNowUs();
                        const HRESULT mapHr = m_pContext->Map(m_pStagingTex[readStg], 0, D3D11_MAP_READ, 0, &mapped);
                        CountCapture(g_capture.mapAttempts);
                        CountCapture(g_capture.mapUs, PhonePipeNowUs() - mapStartUs);
                        if (SUCCEEDED(mapHr)) {
                            const int64_t composeStartUs = PhonePipeNowUs();
                            const uint8_t* pSrc = (const uint8_t*)mapped.pData;

                            auto composed = m_framePool.TryAcquire();
                            if (composed) {
                                // Pixel work and camera scaling no longer hold m_frameMutex.
                                // In-flight consumers own separate immutable frame snapshots.
                                const auto camSelection = g_kinectCamSelection.load();
                                const int camMode = vrfusion::CameraMode(camSelection);
                                bool hasCamera = false;
                                if (camMode != 0) {
                                    std::lock_guard<std::mutex> camLk(g_kinectCamMutex);
                                    hasCamera = camSelection == g_kinectCamSelection.load() &&
                                        g_kinectCamStamp.Current(camSelection, std::chrono::steady_clock::now());
                                    if (hasCamera && m_camCopySequence != g_kinectCamStamp.sequence) {
                                        m_camCopySnap = g_kinectCamFrame;
                                        m_camCopySequence = g_kinectCamStamp.sequence;
                                    }
                                }
                                const uint8_t* camPtr = (hasCamera && m_camCopySnap && m_camCopySnap->size() == vrfusion::kCameraRgbaBytes)
                                    ? m_camCopySnap->data() : nullptr;

                                if (camMode >= 1 && camMode <= 3) {
                                    // Fit the unmodified 4:3 camera feed into each square eye.
                                    vrfusion::DrawStereoCamera(composed->data(), camPtr, false);
                                } else {
                                    const bool isRgba8 = (m_format == DXGI_FORMAT_R8G8B8A8_UNORM || m_format == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB);
                                    const bool isBgra8 = (m_format == DXGI_FORMAT_B8G8R8A8_UNORM || m_format == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB);
                                    if (isBgra8) {
                                        // One pass: crop/shift and swizzle together; raw wire remains RGBA.
                                        vrfusion::CopyStereoBgraAsRgba(composed->data(), pSrc,
                                            m_width, m_height, mapped.RowPitch, g_viewportIpdShift);
                                    } else if (isRgba8) {
                                        vrfusion::CopyStereoRgba(composed->data(), pSrc,
                                            m_width, m_height, mapped.RowPitch, g_viewportIpdShift);
                                    } else {
                                        std::memset(composed->data(), 0, STREAM_FRAME_BYTES);
                                        if (!m_cpuUnsupportedFormatLogged) {
                                            m_cpuUnsupportedFormatLogged = true;
                                            char msg[128];
                                            snprintf(msg, sizeof(msg), "VRFusion CPU fallback unsupported DXGI format=%u", static_cast<unsigned>(m_format));
                                            if (auto log = VRDriverLog()) log->Log(msg);
                                        }
                                    }
                                    if (camMode == 4 && camPtr) {
                                        vrfusion::DrawStereoCamera(composed->data(), camPtr, true);
                                    }
                                }

                                // Release the GPU staging mapping before touching the publication lock.
                                m_pContext->Unmap(m_pStagingTex[readStg], 0);
                                CountCapture(g_capture.composeUs, PhonePipeNowUs() - composeStartUs);
                                {
                                    std::lock_guard<std::mutex> lk(m_frameMutex);
                                    m_frameBuffer = std::move(composed);
                                    m_frameEpoch = m_stagingEpoch[readStg];
                                    // Set only from the actual branch which drew the
                                    // PiP into these immutable raw RGBA bytes.
                                    m_framePipTag=camMode==4?std::optional<vrfusion::RawPipTag>{vrfusion::RawPipTag{camSelection,camPtr!=nullptr}}:std::nullopt;
                                    // Full-screen passthrough does not show the SteamVR frame.
                                    m_frameHasScene = !(camMode >= 1 && camMode <= 3);
                                    m_framePresentedUs = m_frameHasScene ? m_stagingPresentedUs[readStg] : 0;
                                    if (m_frameEpoch == m_phoneGate.Epoch()) m_readyEpoch = m_frameEpoch;
                                    m_frameCounter++;
                                }
                                CountCapture(g_capture.published);
                                m_frameCv.notify_all();
                            } else {
                                m_pContext->Unmap(m_pStagingTex[readStg], 0);
                                CountCapture(g_capture.poolDrops);
                            }
                        } else {
                            CountCapture(g_capture.mapFailed);
                            if (RetireCaptureDeviceLoss(mapHr)) break;
                        }
                    }

                    m_stagingIdx = readStg;
                }
            }
        }

        g_l4Capture.CaptureExit();
        RetireNative("capture worker exit");
        releaseSharedSource();
        for (int i = 0; i < 2; i++) {
            if (m_pStagingTex[i]) { m_pStagingTex[i]->Release(); m_pStagingTex[i] = nullptr; }
        }
        if (m_pContext) { m_pContext->Release(); m_pContext = nullptr; }
        if (m_pDevice) { m_pDevice->Release(); m_pDevice = nullptr; }
    }

    bool CreateStagingTextures() {
        m_stagingEpoch[0] = m_stagingEpoch[1] = 0;
        m_stagingPresentedUs[0] = m_stagingPresentedUs[1] = 0;
        if (!m_pDevice) return true;
        for (int i = 0; i < 2; i++) {
            if (m_pStagingTex[i]) {
                m_pStagingTex[i]->Release();
                m_pStagingTex[i] = nullptr;
            }
            D3D11_TEXTURE2D_DESC stgDesc = {};
            stgDesc.Width = m_width;
            stgDesc.Height = m_height;
            stgDesc.MipLevels = 1;
            stgDesc.ArraySize = 1;
            stgDesc.Format = m_format;
            stgDesc.SampleDesc.Count = 1;
            stgDesc.Usage = D3D11_USAGE_STAGING;
            stgDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            const HRESULT result = m_pDevice->CreateTexture2D(&stgDesc, nullptr, &m_pStagingTex[i]);
            if (RetireCaptureDeviceLoss(result)) return false;
        }
        return true;
    }

    static bool WriteOverlappedAll(HANDLE pipe, HANDLE event, const uint8_t* data, DWORD totalBytes,
                                   const std::atomic<bool>& running) {
        DWORD offset = 0;
        while (offset < totalBytes) {
            if (!running.load()) return false;
            OVERLAPPED op{};
            op.hEvent = event;
            ResetEvent(event);
            DWORD written = 0;
            const DWORD remaining = totalBytes - offset;
            const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(500);
            if (WriteFile(pipe, data + offset, remaining, nullptr, &op)) {
                if (!GetOverlappedResult(pipe, &op, &written, FALSE)) return false;
            } else if (GetLastError() != ERROR_IO_PENDING ||
                       !vrfusion::FinishCameraPipeIo(pipe, op, written, running, deadline)) {
                return false;
            }
            if (written == 0 || written > remaining) return false;
            offset += written;
        }
        return true;
    }

    void PipeThreadProc() {
        const HANDLE event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        if (!event) return;
        HANDLE pipe = INVALID_HANDLE_VALUE;
        static const std::array<uint8_t, 64 * 1024> kZeroChunk{};
        while (m_running) {
            if (pipe == INVALID_HANDLE_VALUE) {
                pipe = CreateNamedPipeA(
                    "\\\\.\\pipe\\vrfusion_stream_sbs2160",
                    PIPE_ACCESS_OUTBOUND | FILE_FLAG_OVERLAPPED,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    1,
                    // Keep the byte-mode quota below one frame so a stalled reader
                    // does not replay a queue of old frames after resuming.
                    64 * 1024,
                    4096,
                    0,
                    nullptr
                );
            }

            if (pipe == INVALID_HANDLE_VALUE) {
                Sleep(200);
                continue;
            }

            if (!vrfusion::ConnectCameraPipe(pipe, event, m_running)) {
                DisconnectNamedPipe(pipe);
                if (m_running) Sleep(40);
                continue;
            }

            g_phonePipeWriteEndedUs.store(0);
            g_phonePipeCaptureAgeUs.store(-1);
            g_phonePipeSceneFpsMilli.store(-1);
            {std::lock_guard<std::mutex> lk(m_frameMutex);m_rawPip.Clear();}
            g_l4Capture.ScopeChange([this]{m_pipeConnected.store(true);});
            PhoneFrameCursor cursor;
            PhoneSceneRate sceneRate;

            while (m_running && m_pipeConnected.load()) {
                PhoneFrameCursor::Output output = PhoneFrameCursor::Output::Wait;
                uint64_t epoch = 0;
                int64_t presentedUs = 0;
                bool hasScene=false;
                vrfusion::StereoFramePool::Snapshot sendBuf;
                std::optional<vrfusion::RawPipTag> pipTag;
                {
                    std::unique_lock<std::mutex> lk(m_frameMutex);
                    for (;;) {
                        if (m_nativeActive.load()) {
                            m_frameCv.wait_for(lk, std::chrono::milliseconds(25));
                            if (!m_running) break;
                            continue;
                        }
                        epoch = m_phoneGate.Epoch();
                        output = cursor.Select(epoch, m_readyEpoch, m_frameEpoch, m_frameCounter, PhoneFrameCursor::Clock::now());
                        if (!m_running || output != PhoneFrameCursor::Output::Wait) break;
                        if (cursor.blackEpoch) m_frameCv.wait_until(lk, cursor.nextBlack);
                        else m_frameCv.wait_for(lk, std::chrono::milliseconds(25));
                    }
                    if (!m_running) break;
                    if (output == PhoneFrameCursor::Output::Frame) {
                        if (!m_frameBuffer || m_frameBuffer->size() != STREAM_FRAME_BYTES) continue;
                        sendBuf = m_frameBuffer;
                        presentedUs = m_framePresentedUs;
                        hasScene=m_frameHasScene;
                        pipTag=m_framePipTag;
                    }
                }

                // Recheck before handing off; once a raw frame starts, finish it
                // intact before the next selection, without any state lock held.
                int64_t writeStartedUs=0;
                const auto admission=BeginPhonePipeWrite(epoch,hasScene,presentedUs,writeStartedUs);
                if(admission==PhoneFrameCursor::WriteAdmission::Stopped)break;
                if(admission!=PhoneFrameCursor::WriteAdmission::Ready)continue;
                bool writeOk = false;
                if (sendBuf) {
                    writeOk = WriteOverlappedAll(pipe, event, sendBuf->data(), STREAM_FRAME_BYTES, m_running);
                } else {
                    DWORD offset = 0;
                    writeOk = true;
                    while (offset < STREAM_FRAME_BYTES) {
                        const DWORD remaining = STREAM_FRAME_BYTES - offset;
                        const DWORD chunk = (remaining < static_cast<DWORD>(kZeroChunk.size()))
                            ? remaining : static_cast<DWORD>(kZeroChunk.size());
                        if (!WriteOverlappedAll(pipe, event, kZeroChunk.data(), chunk, m_running)) {
                            writeOk = false;
                            break;
                        }
                        offset += chunk;
                    }
                }
                const int64_t writeEndedUs = PhonePipeNowUs();
                if (writeOk) {
                    CountCapture(g_capture.pipeWrites);
                    CountCapture(g_capture.pipeWriteUs, writeEndedUs - writeStartedUs);
                }
                FinishPhonePipeWrite(writeOk, writeStartedUs, writeEndedUs, presentedUs, epoch, sceneRate,pipTag);
                if (!writeOk) {
                    m_pipeConnected.store(false);
                    break;
                }
            }
            m_pipeConnected.store(false);
            DisconnectNamedPipe(pipe);
        }

        m_pipeConnected.store(false);
        if (pipe != INVALID_HANDLE_VALUE) CloseHandle(pipe);
        CloseHandle(event);
    }

    void MirrorPipeThreadProc() {
        const HANDLE event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        if (!event) return;
        HANDLE pipe = INVALID_HANDLE_VALUE;
        while (m_running) {
            if (pipe == INVALID_HANDLE_VALUE) {
                pipe = CreateNamedPipeA(
                    "\\\\.\\pipe\\vrfusion_mirror_sbs2160",
                    PIPE_ACCESS_OUTBOUND | FILE_FLAG_OVERLAPPED,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    1,
                    256 * 1024,
                    4096,
                    0,
                    nullptr
                );
            }

            if (pipe == INVALID_HANDLE_VALUE) {
                Sleep(200);
                continue;
            }

            if (!vrfusion::ConnectCameraPipe(pipe, event, m_running)) {
                DisconnectNamedPipe(pipe);
                if (m_running) Sleep(40);
                continue;
            }

            g_l4Capture.ScopeChange([this]{m_mirrorConnected.store(true);});
            uint64_t lastMirrorCounter = 0;

            while (m_running) {
                vrfusion::StereoFramePool::Snapshot sendBuf;
                {
                    std::unique_lock<std::mutex> lk(m_frameMutex);
                    m_frameCv.wait_for(lk, std::chrono::milliseconds(25), [this, lastMirrorCounter]() {
                        return MirrorFrameReady(m_nativeActive.load(),m_frameCounter,lastMirrorCounter) || !m_running;
                    });
                    if (!m_running) break;
                    if (MirrorFrameReady(m_nativeActive.load(),m_frameCounter,lastMirrorCounter)) {
                        lastMirrorCounter = m_frameCounter;
                        sendBuf = m_frameBuffer;
                    }
                }

                if (!sendBuf) {
                    // The client-state syscall must not hold the capture publication lock.
                    ULONG readerPid = 0;
                    if (!GetNamedPipeClientProcessId(pipe, &readerPid)) {
                        const DWORD error = GetLastError();
                        if (error == ERROR_PIPE_NOT_CONNECTED || error == ERROR_BROKEN_PIPE || error == ERROR_NO_DATA) break;
                    }
                    continue;
                }
                if (!sendBuf->empty() && !m_nativeActive.load()) {
                    if (!WriteOverlappedAll(pipe, event, sendBuf->data(), static_cast<DWORD>(sendBuf->size()), m_running)) {
                        break;
                    }
                }
            }
            m_mirrorConnected.store(false);
            DisconnectNamedPipe(pipe);
        }

        m_mirrorConnected.store(false);
        if (pipe != INVALID_HANDLE_VALUE) CloseHandle(pipe);
        CloseHandle(event);
    }

    void KinectCamPipeThreadProc() {
        const HANDLE event = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        if (!event) return;
        HANDLE pipe = INVALID_HANDLE_VALUE;
        std::shared_ptr<const std::vector<uint8_t>> sendBuf;
        while (m_running) {
            if (pipe == INVALID_HANDLE_VALUE) {
                pipe = CreateNamedPipeA(
                    "\\\\.\\pipe\\vrfusion_kinect_cam",
                    PIPE_ACCESS_OUTBOUND | FILE_FLAG_OVERLAPPED,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    1,
                    vrfusion::kCameraPipeQuota,
                    4096,
                    0,
                    nullptr
                );
            }
            if (pipe == INVALID_HANDLE_VALUE) {
                Sleep(40);
                continue;
            }
            if (!vrfusion::ConnectCameraPipe(pipe, event, m_running)) {
                DisconnectNamedPipe(pipe);
                if (m_running) Sleep(40);
                continue;
            }

            // Reject a reader attached before a sensor is explicitly/uniquely
            // selected; it cannot queue a camera request for a future device.
            if(!BeginKinectCameraPipe()) {
                DisconnectNamedPipe(pipe);
                if (m_running) Sleep(40);
                continue;
            }
            uint64_t lastCounter = 0;
            while (m_running && g_kinectSelectedActive.load()) {
                {
                    std::unique_lock<std::mutex> lk(g_kinectCamMutex);
                    g_kinectCamCv.wait_for(lk, std::chrono::milliseconds(40), [this, lastCounter]() {
                        return g_kinectCamStamp.sequence != lastCounter || !m_running;
                    });
                    if (!m_running || !g_kinectSelectedActive.load()) break;
                    if (g_kinectCamStamp.sequence == lastCounter) continue;
                    lastCounter = g_kinectCamStamp.sequence;
                    if (!g_kinectCamStamp.Current(g_kinectCamSelection.load(), std::chrono::steady_clock::now())) continue;
                    sendBuf = g_kinectCamFrame;
                }
                if(!g_kinectSelectedActive.load())break;
                if (!sendBuf || sendBuf->empty()) continue;
                if (!vrfusion::WriteCameraPipeFrame(pipe, event, sendBuf->data(),
                    static_cast<DWORD>(sendBuf->size()), m_running)) break;
            }
            g_kinectCamPipeActive.store(false);
            // A short/cancelled byte-stream frame cannot be followed by
            // another frame on this connection: let the reader reconnect.
            DisconnectNamedPipe(pipe);
        }
        if (pipe != INVALID_HANDLE_VALUE) CloseHandle(pipe);
        CloseHandle(event);
    }

    std::atomic<bool> m_running{false};
    MirrorWorkerLifecycle m_lifecycle;
    std::thread m_thread;
    std::thread m_pipeThread;
    std::thread m_mirrorPipeThread;
    std::thread m_camPipeThread;
    std::thread m_l4Thread;
    std::mutex m_presentMutex;
    vrfusion::PresentCadence m_presentCadence;
    vrfusion::render_evidence::PresentRing m_renderTimingPresents;
    std::atomic<uint64_t> m_presentCadenceGeneration{0};
    std::condition_variable m_presentCv;
    SharedTextureHandle_t m_pendingHandle = 0;
    uint64_t m_pendingEpoch = 0;
    int64_t m_pendingPresentedUs = 0;

    uint32_t m_width = vrfusion::kStereoWidth;
    uint32_t m_height = vrfusion::kStereoHeight;
    DXGI_FORMAT m_format = DXGI_FORMAT_R8G8B8A8_UNORM;

    ID3D11Device* m_pDevice = nullptr;
    ID3D11DeviceContext* m_pContext = nullptr;
    ID3D11Texture2D* m_pStagingTex[2] = { nullptr, nullptr };
    int m_stagingIdx = 0;
    uint64_t m_stagingEpoch[2] = {};
    int64_t m_stagingPresentedUs[2] = {};

    std::atomic<bool> m_pipeConnected{false},m_mirrorConnected{false},m_nativeActive{false};
    vrfusion_gpu_stream::Producer m_native;
    vrfusion_gpu_stream::FrameGate m_nativeGate;
    PhoneSceneRate m_nativeRate;
    bool m_nativeUnsupportedLogged=false;
    bool m_cpuUnsupportedFormatLogged=false;
    std::mutex m_frameMutex;
    std::condition_variable m_frameCv;
    uint64_t m_frameCounter = 0;
    PhoneFrameGate m_phoneGate;
    uint64_t m_frameEpoch = 0, m_readyEpoch = 0; // latest composed frame, first-ready generation
    int64_t m_framePresentedUs = 0;
    bool m_frameHasScene=false; // m_frameMutex, exact composed source
    vrfusion::StereoFramePool m_framePool{STREAM_FRAME_BYTES};
    vrfusion::StereoFramePool::Snapshot m_frameBuffer;
    std::optional<vrfusion::RawPipTag> m_framePipTag; // m_frameMutex
    vrfusion::RawPipHandoff m_rawPip; // m_frameMutex
    std::shared_ptr<const std::vector<uint8_t>> m_camCopySnap;
    uint64_t m_camCopySequence = 0;
};

// ════════════════════════════════════════════════════════════════════
//  HMD Device & Shared Pose Interpolator (30Hz -> 120Hz)
// ════════════════════════════════════════════════════════════════════
static std::atomic<float> g_neckOffsetMeters{ 0.09f }; // Eye-to-neck pivot offset (meters)
static std::atomic<bool>  g_optInLatencyAlign{ false };        // E5: opt_in_latency_align_v1
static std::atomic<bool>  g_optInChestPitchGuard{ false };     // T2: opt_in_chest_pitch_guard_v1
static std::atomic<bool>  g_optInCoupledHandsGuard{ false };   // P6: opt_in_coupled_hands_guard_v1
static std::atomic<bool>  g_optInTorsoCollisionGuard{ false }; // P1: opt_in_torso_collision_guard_v1
static std::atomic<bool>  g_optInThreadPriority{ false };      // L2: opt_in_thread_priority_v1
static std::atomic<bool>  g_optInChairSitGuard{ false };       // P2: opt_in_chair_sit_guard_v1
static std::atomic<bool>  g_optInRadarHaptic{ false };         // R3: opt_in_radar_haptic_v1
static std::atomic<bool>  g_optInFootLock{ false };            // A4/D4: opt_in_foot_lock_v1
static std::atomic<bool>  g_optInThrowVelocity{ false };       // R2/U2: opt_in_throw_velocity_history_v1
static std::atomic<bool>  g_optInTorsoConfidence{ false };     // B2: opt_in_torso_confidence_v1
static std::atomic<uint64_t> g_torsoLossEpoch{ 1 };            // B2: bumped on skeleton acquisition-loss sites.
static KinectTiltMailbox g_kinectTiltMailbox;
static std::mutex g_hmdYawCorrectionMutex;
static std::atomic<float> g_hmdYawCorrectionRad{ 0.0f };
static std::atomic<bool>  g_autoYawDriftFix{ true };
static uint64_t g_hmdYawCorrectionEpoch=0; // guarded by correction mutex
static vrfusion::NeutralYawConfirmation g_neutralYaw; // guarded by correction mutex
struct HmdYawSnapshot { float radians;uint64_t epoch; };
static HmdYawSnapshot SnapshotHmdYawCorrection() {
    std::lock_guard<std::mutex> lk(g_hmdYawCorrectionMutex);
    return {g_hmdYawCorrectionRad.load(),g_hmdYawCorrectionEpoch};
}
static void ResetHmdYawCorrection() {
    std::lock_guard<std::mutex> lk(g_hmdYawCorrectionMutex);
    g_hmdYawCorrectionRad.store(0.0f);++g_hmdYawCorrectionEpoch;
    g_neutralYaw.Invalidate(GetTickCount64());
}
static void SetHmdYawConfirmationEnabled(bool enabled) {
    std::lock_guard<std::mutex> lk(g_hmdYawCorrectionMutex);
    if(g_autoYawDriftFix.exchange(enabled)==enabled) return;
    ++g_hmdYawCorrectionEpoch;
    g_neutralYaw.Invalidate(GetTickCount64());
}
static void InvalidateHmdYawObservation() {
    std::lock_guard<std::mutex> lk(g_hmdYawCorrectionMutex);
    g_neutralYaw.Invalidate(GetTickCount64());
}
static void ObserveHmdYawNeutral(uint64_t epoch,float body,float hmd,bool valid) {
    std::lock_guard<std::mutex> lk(g_hmdYawCorrectionMutex);
    if(epoch!=g_hmdYawCorrectionEpoch) return; // stale pose snapshot, never re-arm after reset
    g_neutralYaw.Observe(epoch,GetTickCount64(),body,hmd,valid&&g_autoYawDriftFix.load());
}
static bool HmdYawNeutralReady(uint64_t now) {
    std::lock_guard<std::mutex> lk(g_hmdYawCorrectionMutex);
    return g_autoYawDriftFix.load()&&g_neutralYaw.Ready(g_hmdYawCorrectionEpoch,now);
}
static bool ConfirmHmdYawNeutral(uint64_t epoch,uint64_t clickMs,float hmd,bool live) {
    std::lock_guard<std::mutex> lk(g_hmdYawCorrectionMutex);
    if(epoch!=g_hmdYawCorrectionEpoch) return false;
    float correction=g_hmdYawCorrectionRad.load();
    if(!g_neutralYaw.Confirm(epoch,clickMs,GetTickCount64(),hmd,live&&g_autoYawDriftFix.load(),correction)) return false;
    g_hmdYawCorrectionRad.store(correction);++g_hmdYawCorrectionEpoch;
    return true;
}
static std::atomic<bool>  g_isFacingBack{ false };

static bool TryFrozenDesktopPose(size_t index,vr::DriverPose_t& pose);
class CVRFusionHMD : public ITrackedDeviceServerDriver, public IVRDisplayComponent, public IVRVirtualDisplay {
public:
    EVRInitError Activate(uint32_t unObjectId) override {
        m_deviceId = unObjectId;
        auto props = VRProperties();
        m_container = props->TrackedDeviceToPropertyContainer(m_deviceId);

        props->SetStringProperty(m_container, Prop_ManufacturerName_String,    "VRFusion");
        props->SetStringProperty(m_container, Prop_ModelNumber_String,         "VRFusion HMD");
        props->SetStringProperty(m_container, Prop_SerialNumber_String,        "vrfusion_hmd");
        props->SetStringProperty(m_container, Prop_TrackingSystemName_String,  "VRFusion");
        // SteamVR may switch to a real, dedicated HMD render/capture pair.
        // Never substitute default PC devices, a renamed cable, or an
        // invented endpoint ID when the VRFusion audio adapter is absent.
        props->EraseProperty(m_container,Prop_Audio_DefaultPlaybackDeviceId_String);
        props->EraseProperty(m_container,Prop_Audio_DefaultRecordingDeviceId_String);
        try {
            const auto dedicated=vrfusion::DiscoverDedicatedAudioEndpoints();
            if(dedicated.Valid()) {
                const auto playback=vrfusion::AudioEndpointUtf8(dedicated.playbackId);
                const auto recording=vrfusion::AudioEndpointUtf8(dedicated.recordingId);
                if(!playback.empty()&&!recording.empty() &&
                    props->SetStringProperty(m_container,Prop_Audio_DefaultPlaybackDeviceId_String,playback.c_str())==TrackedProp_Success &&
                    props->SetStringProperty(m_container,Prop_Audio_DefaultRecordingDeviceId_String,recording.c_str())==TrackedProp_Success) {
                    if(auto log=VRDriverLog())log->Log("VRFusion HMD: verified dedicated audio endpoints advertised");
                } else {
                    props->EraseProperty(m_container,Prop_Audio_DefaultPlaybackDeviceId_String);
                    props->EraseProperty(m_container,Prop_Audio_DefaultRecordingDeviceId_String);
                }
            } else if(auto log=VRDriverLog())log->Log("VRFusion HMD: dedicated audio adapter pair absent; audio properties not advertised");
        } catch(...) {
            props->EraseProperty(m_container,Prop_Audio_DefaultPlaybackDeviceId_String);
            props->EraseProperty(m_container,Prop_Audio_DefaultRecordingDeviceId_String);
            if(auto log=VRDriverLog())log->Log("VRFusion HMD: dedicated audio detection unavailable");
        }
        props->SetBoolProperty  (m_container, Prop_IsOnDesktop_Bool,           false);
        props->SetBoolProperty  (m_container, Prop_HasVirtualDisplayComponent_Bool, true);
        props->SetBoolProperty  (m_container, Prop_DisplayDebugMode_Bool,      false);
        props->SetBoolProperty  (m_container, Prop_DeviceProvidesBatteryStatus_Bool, true);
        props->SetFloatProperty (m_container, Prop_DeviceBatteryPercentage_Float,   1.0f);
        props->SetBoolProperty  (m_container, Prop_DeviceIsCharging_Bool,          false);
        props->SetBoolProperty  (m_container, Prop_DeviceCanPowerOff_Bool,     true);
        props->SetBoolProperty  (m_container, Prop_DeviceIsWireless_Bool,      true);
        props->SetBoolProperty  (m_container, Prop_ReportsTimeSinceVSync_Bool, true);
        props->SetBoolProperty  (m_container, Prop_DisplaySuppressed_Bool,     false);
        props->SetUint64Property(m_container, Prop_CurrentUniverseId_Uint64,   2);
        props->SetFloatProperty (m_container, Prop_SecondsFromVsyncToPhotons_Float, 0.004f);
        props->SetFloatProperty (m_container, Prop_DisplayFrequency_Float,     120.0f);
        props->SetFloatProperty (m_container, Prop_UserIpdMeters_Float,        0.063f);
        props->SetStringProperty(m_container, Prop_InputProfilePath_String,    "{vrfusion}/input/vrfusion_hmd_profile.json");

        auto proximity = k_ulInvalidInputComponentHandle;
        uint64_t proximityGeneration=0;
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            proximityGeneration=BeginProximityActivationLocked();
            m_userPresent = false;
            m_mirrorPresenter.SetPhoneStandby(PhoneFrameGate::Reason::Presence, true);
            m_phoneActivity.ClearPresence();
            SetDeviceStandbyLocked(false);
        }
        if (proximityGeneration) if (auto vrinput = VRDriverInput()) {
            // Valve reserves this exact input path for HMD standby/wake.
            if (vrinput->CreateBooleanComponent(m_container, "/proximity", &proximity) != VRInputError_None) {
                proximity = k_ulInvalidInputComponentHandle;
            }
        }
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            CompleteProximityActivationLocked(proximityGeneration,proximity);
        }
        if (proximityGeneration) PublishProximityAttempt(GetTickCount64(),proximityGeneration);

        m_vsyncTimer.CreateIfEmpty([] {
            return CreateWaitableTimerExW(nullptr, nullptr, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                                          TIMER_MODIFY_STATE | SYNCHRONIZE);
        });
        m_vsyncTiming.Activate(std::chrono::steady_clock::now());
        m_activated = true;
        m_mirrorPresenter.Start(vrfusion::kStereoWidth, vrfusion::kStereoHeight);
        return VRInitError_None;
    }

    ~CVRFusionHMD() {
        m_vsyncTimer.CloseHandleIfPresent([](HANDLE timer){CloseHandle(timer);});
    }

    void Deactivate() override {
        // Retire outstanding waits before teardown; stale publication cannot
        // overwrite a later activation's anchor.
        m_vsyncTiming.Deactivate();
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            RetireProximityLocked();
        }
        m_mirrorPresenter.Stop();
        m_activated = false;
        m_deviceId = k_unTrackedDeviceIndexInvalid;
        m_container = k_ulInvalidPropertyContainer;
        m_vsyncTimer.CloseHandleIfPresent([](HANDLE timer){CloseHandle(timer);});
    }

    void EnterStandby() override {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_phoneActivity.ResetMotion();
        SetDeviceStandbyLocked(true);
    }
    void LeaveDeviceStandby() {
        std::lock_guard<std::mutex> lk(m_mutex);
        SetDeviceStandbyLocked(false);
    }
    void SetRuntimeStandby(bool standby) {
        m_mirrorPresenter.SetPhoneStandby(PhoneFrameGate::Reason::Runtime, standby);
    }

    void* GetComponent(const char* pchComponentNameAndVersion) override {
        if (pchComponentNameAndVersion) {
            if (!strcmp(pchComponentNameAndVersion, IVRDisplayComponent_Version)) {
                return static_cast<IVRDisplayComponent*>(this);
            }
            if (!strcmp(pchComponentNameAndVersion, IVRVirtualDisplay_Version)) {
                return static_cast<IVRVirtualDisplay*>(this);
            }
        }
        return nullptr;
    }

    void DebugRequest(const char*, char*, uint32_t) override {}

    DriverPose_t GetPose() override {
        DriverPose_t pose{};if(TryFrozenDesktopPose(0,pose)) return pose;
        return GetLivePose();
    }
    DriverPose_t GetLivePose(bool* measured=nullptr) {
        DriverPose_t pose{};
        std::lock_guard<std::mutex> lk(m_mutex);
        const auto nowMs=GetTickCount64();
        const auto phase = m_imu.Phase(nowMs);
        const auto &sample = m_imu.Last();
        if(measured) *measured=phase==vrfusion::ImuPhase::Live;
        pose.poseIsValid = phase == vrfusion::ImuPhase::Live || phase == vrfusion::ImuPhase::Held;
        pose.result = pose.poseIsValid ? TrackingResult_Running_OK :
            (phase == vrfusion::ImuPhase::Missing ? TrackingResult_Uninitialized : TrackingResult_Running_OutOfRange);
        pose.deviceIsConnected = true; // The virtual display remains available without phone tracking.

        const double yaw = g_hmdYawCorrectionRad.load();
        // Only the phone's orientation needs aligning. A nonidentity world
        // transform also rotates the already-aligned Kinect position in OpenVR.
        pose.qWorldFromDriverRotation = { 1, 0, 0, 0 };
        pose.qDriverFromHeadRotation  = { 1, 0, 0, 0 };
        pose.poseTimeOffset = 0.0;
        pose.shouldApplyHeadModel = false;
        pose.willDriftInYaw = false;

        const auto rotation = vrfusion::CorrectHmdOrientation(sample, yaw);
        pose.qRotation = { rotation.w, rotation.x, rotation.y, rotation.z };
        const float neckOffset=g_neckOffsetMeters.load();
        const bool headVelFresh = pose.poseIsValid && KinectObservationFresh(m_headVelocityMs,nowMs,vrfusion::KinectHeadMotion::kFreshMs);
        vrfusion::HmdVector alignedHead{ m_px, m_py, m_pz };
        vrfusion::AlignVec3 outHeadVel{ m_headVelocity.x, m_headVelocity.y, m_headVelocity.z };
        if (g_optInLatencyAlign.load(std::memory_order_relaxed)) {
            vrfusion::LatencyAlignInput lin{};
            lin.enabled = true;
            lin.freshKinect = headVelFresh;
            // The camera sample carries its stable request generation; a
            // queued, active or even completed same-angle move retires it.
            lin.tiltMoving = !m_headVelocityTiltGeneration ||
                             m_headVelocityTiltGeneration != g_kinectTiltMailbox.StableGeneration();
            lin.sampleTimeMs = m_headVelocityMs;
            lin.nowMs = nowMs;
            lin.position = { m_px, m_py, m_pz };
            lin.velocityWorld = { m_headVelocity.x, m_headVelocity.y, m_headVelocity.z };
            const auto aligned = m_latencyAligner.Align(lin);
            // Revalidate after computing; do not publish a retired camera
            // generation or re-arm its reversal state. No hardware call runs
            // under this lock, and the IMU lever-arm below remains independent.
            if (lin.tiltMoving || !m_headVelocityTiltGeneration ||
                m_headVelocityTiltGeneration != g_kinectTiltMailbox.StableGeneration()) {
                m_latencyAligner.Reset();
                outHeadVel = {};
            } else {
                outHeadVel = aligned.residualVelocityForOpenVr;
                if (aligned.compensated) {
                    alignedHead = { static_cast<float>(aligned.alignedPosition.x),
                                    static_cast<float>(aligned.alignedPosition.y),
                                    static_cast<float>(aligned.alignedPosition.z) };
                }
            }
        } else {
            m_latencyAligner.Reset();
        }
        const auto eye = vrfusion::HmdEyePosition(alignedHead, rotation, neckOffset);
        pose.vecPosition[0] = eye.x;
        pose.vecPosition[1] = eye.y;
        pose.vecPosition[2] = eye.z;
        if(headVelFresh) {
            pose.vecVelocity[0]=outHeadVel.x;
            pose.vecVelocity[1]=outHeadVel.y;
            pose.vecVelocity[2]=outHeadVel.z;
        }
        if (phase == vrfusion::ImuPhase::Live && m_imu.LastGyroUsable()) {
            const auto gyroWorld = vrfusion::HmdWorldAngularVelocity(sample, vrfusion::coordinates::Radians{yaw});
            const auto gyroBody = vrfusion::HmdBodyAngularVelocity(rotation,gyroWorld);
            pose.vecAngularVelocity[0] = gyroBody.x;
            pose.vecAngularVelocity[1] = gyroBody.y;
            pose.vecAngularVelocity[2] = gyroBody.z;
            const auto leverVel = vrfusion::HmdWorldLeverArmVelocity(rotation, gyroWorld, neckOffset);
            pose.vecVelocity[0] += leverVel.x;
            pose.vecVelocity[1] += leverVel.y;
            pose.vecVelocity[2] += leverVel.z;
        }
        return pose;
    }

    vr::HmdQuaternion_t GetRawRotation(double &gyroMag, bool &live,uint64_t* yawEpoch=nullptr) {
        std::lock_guard<std::mutex> lk(m_mutex);
        const auto &sample = m_imu.Last();
        live = m_imu.Phase(GetTickCount64()) == vrfusion::ImuPhase::Live;
        // Preserve live orientation for forward-vector/flip logic, but an
        // outlier-clamped gyro cannot establish stationary yaw evidence.
        gyroMag = m_imu.LastGyroUsable() ?
            std::sqrt(double(sample.gx)*sample.gx + double(sample.gy)*sample.gy + double(sample.gz)*sample.gz) :
            std::numeric_limits<double>::infinity();
        // Same m_mutex -> yaw mutex order as ReceiveImu/ResetPhoneImu.
        const auto yaw=SnapshotHmdYawCorrection();
        if(yawEpoch)*yawEpoch=yaw.epoch;
        const auto q = vrfusion::CorrectHmdOrientation(sample,yaw.radians);
        return { q.w, q.x, q.y, q.z };
    }

    bool ConfirmNeutralYawClick(uint64_t clickMs,bool roomValid) {
        // Keep the accepted IMU sample and yaw update in the same lock order
        // as ReceiveImu/ResetPhoneImu, not an unlocked second snapshot.
        std::lock_guard<std::mutex> lk(m_mutex);
        const auto& sample=m_imu.Last();
        const auto yaw=SnapshotHmdYawCorrection();
        const auto hq=vrfusion::CorrectHmdOrientation(sample,yaw.radians);
        const double gyro=std::sqrt(double(sample.gx)*sample.gx+double(sample.gy)*sample.gy+double(sample.gz)*sample.gz);
        const float x=static_cast<float>(-2.0*(hq.x*hq.z+hq.w*hq.y));
        const float y=static_cast<float>(-2.0*(hq.y*hq.z-hq.w*hq.x));
        const float z=static_cast<float>(-(1.0-2.0*(hq.x*hq.x+hq.y*hq.y)));
        const bool quality=roomValid&&m_imu.Phase(GetTickCount64())==vrfusion::ImuPhase::Live&&
            m_imu.LastGyroUsable()&&gyro<0.08&&std::abs(y)<0.50f&&std::hypot(x,z)>=0.25f;
        return ConfirmHmdYawNeutral(yaw.epoch,clickMs,std::atan2(-x,-z),quality);
    }

    bool ReceiveImu(const void *data, int bytes, uint64_t peer, uint64_t nowMs, vrfusion::ImuSample &sample) {
        std::lock_guard<std::mutex> lk(m_mutex);
        const bool continuous = m_imu.Phase(nowMs) == vrfusion::ImuPhase::Live;
        if (!m_imu.Receive(data, bytes, peer, nowMs)) return false;
        if (!m_sessionHasSample) { m_phoneActivity.Reset(nowMs); m_sessionHasSample = true; }
        sample = m_imu.Last();
        const bool recenter = (sample.flags & 1) != 0;
        if (recenter) ResetHmdYawCorrection();
        const double gyroSq = double(sample.gx)*sample.gx + double(sample.gy)*sample.gy + double(sample.gz)*sample.gz;
        if (m_phoneActivity.Observe({sample.qw, sample.qx, sample.qy, sample.qz}, gyroSq, nowMs,
                                    continuous && !recenter) && m_activated) {
            // The runtime may omit a per-device wake event or already see
            // proximity=true. Never undo an independent provider standby.
            SetDeviceStandbyLocked(false);
        }
        return true;
    }

    void ResetPhoneImu() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_imu = {}; m_sessionHasSample = false; m_phoneActivity.ClearPresence();
        m_headVelocityTiltGeneration.reset();
        m_latencyAligner.Reset();
        ResetHmdYawCorrection();
        m_mirrorPresenter.SetPhoneStandby(PhoneFrameGate::Reason::Presence, true);
    }
    // Both session-control and UDP threads serialize proximity through the session mutex.
    void RefreshPhonePresence(uint64_t nowMs) {
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            if (!m_activated) return;
            const bool present = m_phoneActivity.PresentAt(nowMs);
            if (present != m_userPresent) {
                m_userPresent = present;
                // Black immediately even if the runtime publication fails.
                // Device and Runtime standby remain independent.
                m_mirrorPresenter.SetPhoneStandby(PhoneFrameGate::Reason::Presence, !present);
                if (m_proximityRevision == UINT64_MAX) {
                    RetireProximityLocked(); // fail closed on impossible revision exhaustion
                } else {
                    ++m_proximityRevision;
                    m_proximityPending=true;
                }
            }
        }
        PublishProximityAttempt(nowMs);
    }

    void UpdatePosition(float px, float py, float pz,vrfusion::FloorVec3 velocity,uint64_t sampleMs,
                        std::optional<uint64_t> stableTiltGeneration) {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_px = px;
        m_py = py;
        m_pz = pz;
        if (m_headVelocityTiltGeneration != stableTiltGeneration) m_latencyAligner.Reset();
        m_headVelocityTiltGeneration=stableTiltGeneration;
        m_headVelocity=velocity;m_headVelocityMs=sampleMs;
    }
    void HoldHeadVelocity() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_headVelocity={};m_headVelocityMs=0;
        m_headVelocityTiltGeneration.reset();
        m_latencyAligner.Reset();
    }

    bool IsActivated() const { return m_activated; }
    uint32_t GetDeviceId() const { return m_deviceId; }

    void SetIPD(float ipd) {
        const auto container = m_container.load();
        if (container != k_ulInvalidPropertyContainer) {
            VRProperties()->SetFloatProperty(container, Prop_UserIpdMeters_Float, ipd);
        }
    }

    void SetBattery(float pct01, bool charging) {
        const auto container = m_container.load();
        if (container != k_ulInvalidPropertyContainer) {
            if (pct01 < 0.0f) pct01 = 0.0f;
            if (pct01 > 1.0f) pct01 = 1.0f;
            VRProperties()->SetFloatProperty(container, Prop_DeviceBatteryPercentage_Float, pct01);
            VRProperties()->SetBoolProperty(container, Prop_DeviceIsCharging_Bool, charging);
        }
    }

    // ── IVRDisplayComponent ──────────────────────────────────────────
    void GetWindowBounds(int32_t* px, int32_t* py, uint32_t* pw, uint32_t* ph) override {
        *px = 0; *py = 0; *pw = vrfusion::kStereoWidth; *ph = vrfusion::kStereoHeight;
    }

    bool IsDisplayOnDesktop() override { return false; }
    bool IsDisplayRealDisplay() override { return false; }

    void GetRecommendedRenderTargetSize(uint32_t* pw, uint32_t* ph) override {
        *pw = vrfusion::kEyeWidth; *ph = vrfusion::kEyeHeight;
    }

    void GetEyeOutputViewport(EVREye eye, uint32_t* px, uint32_t* py, uint32_t* pw, uint32_t* ph) override {
        *py = 0; *ph = vrfusion::kEyeHeight;
        *pw = vrfusion::kEyeWidth;
        *px = (eye == Eye_Left) ? 0 : vrfusion::kEyeWidth;
    }

    void GetProjectionRaw(EVREye, float* pfLeft, float* pfRight, float* pfTop, float* pfBottom) override {
        *pfLeft = vrfusion::kRawProjection.left; *pfRight = vrfusion::kRawProjection.right;
        *pfTop = vrfusion::kRawProjection.top; *pfBottom = vrfusion::kRawProjection.bottom;
    }

    DistortionCoordinates_t ComputeDistortion(EVREye, float u, float v) override {
        DistortionCoordinates_t d{};
        d.rfRed[0] = u; d.rfRed[1] = v;
        d.rfGreen[0] = u; d.rfGreen[1] = v;
        d.rfBlue[0] = u; d.rfBlue[1] = v;
        return d;
    }

    bool ComputeInverseDistortion(HmdVector2_t *pResult, EVREye, uint32_t, float u, float v) override {
        if (pResult) {
            pResult->v[0] = u;
            pResult->v[1] = v;
            return true;
        }
        return false;
    }

    // ── IVRVirtualDisplay ─────────────────────────────────────────────
    void Present(const PresentInfo_t *pPresentInfo, uint32_t unPresentInfoSize) override {
        const uint64_t cadenceGeneration=m_mirrorPresenter.CadenceGeneration();
        const uint64_t epoch = m_mirrorPresenter.PhoneEpoch();
        if (pPresentInfo && unPresentInfoSize>=sizeof(SharedTextureHandle_t) && pPresentInfo->backbufferTextureHandle) {
            const bool fullMetadata=unPresentInfoSize>=sizeof(PresentInfo_t);
            m_mirrorPresenter.PresentTexture(pPresentInfo->backbufferTextureHandle, epoch,fullMetadata?pPresentInfo->nFrameId:0,fullMetadata,cadenceGeneration,fullMetadata?pPresentInfo->flVSyncTimeInSeconds:0.0);
        }
    }

    std::optional<vrfusion::RawPipReport> RawPipReply(){return m_activated?m_mirrorPresenter.RawPipReply():std::nullopt;}
    std::string PresentCadenceReply() {return m_activated?m_mirrorPresenter.PresentCadenceReply():vrfusion::PresentCadence::Format(std::nullopt);}

    vrfusion::render_evidence::Scope RenderTimingScope() const {
        return m_activated?vrfusion::render_evidence::Scope{m_mirrorPresenter.PhoneEpoch(),m_mirrorPresenter.CadenceGeneration()}:vrfusion::render_evidence::Scope{};
    }
    std::string RenderTimingReply(){
        std::unique_lock<std::mutex> lk(m_renderTimingMutex,std::try_to_lock);
        const auto now=PhonePipeNowUs();
        if(!lk.owns_lock()||now<=0)return "RENDER_TIMING_V1:UNKNOWN";
        auto reply=m_renderTimingQuery.Request(RenderTimingScope(),static_cast<uint64_t>(now));
        if(reply=="RENDER_TIMING_V1:PENDING") m_renderTimingPending.store(true);
        return reply;
    }
    // Called only on the provider's runtime RunFrame thread. No query in
    // Present, no lock held across GetFrameTimings, and no raw pose exported.
    void PollRenderTimingEvidence(){
        using namespace vrfusion::render_evidence;
        if(!m_renderTimingPending.exchange(false))return;
        const auto start=PhonePipeNowUs();if(start<=0)return;
        const auto scope=RenderTimingScope();std::optional<QueryGate::Ticket> ticket;
        {std::unique_lock<std::mutex> lk(m_renderTimingMutex,std::try_to_lock);if(!lk.owns_lock())return;ticket=m_renderTimingQuery.Take(scope,static_cast<uint64_t>(start));}
        if(!ticket)return;
        const auto presents=m_mirrorPresenter.RenderTimingPresents(scope,static_cast<uint64_t>(start));
        std::optional<Report> report;
        if(presents.count&&scope==RenderTimingScope()){
            std::array<Compositor_FrameTiming,kTimingCapacity> raw{};raw[0].m_nSize=sizeof(Compositor_FrameTiming);
            const auto count=VRServerDriverHost()->GetFrameTimings(raw.data(),static_cast<uint32_t>(raw.size()));
            TimingBatch timings{};
            if(count<=raw.size()){
                timings.count=count;
                for(size_t i=0;i<count;++i){const auto& t=raw[i];const auto& pose=t.m_HmdPose;
                    timings.entries[i]={t.m_nFrameIndex,t.m_flSystemTimeInSeconds,
                        properPose(pose.mDeviceToAbsoluteTracking.m,pose.bPoseIsValid,pose.bDeviceIsConnected,pose.eTrackingResult==TrackingResult_Running_OK),
                        t.m_nReprojectionFlags!=0,t.m_nNumFramePresents>1};
                }
                report=Compare(presents,timings);
            }
        }
        const auto done=PhonePipeNowUs();
        std::unique_lock<std::mutex> lk(m_renderTimingMutex,std::try_to_lock);
        if(lk.owns_lock()&&done>=start)m_renderTimingQuery.Complete(*ticket,RenderTimingScope(),static_cast<uint64_t>(done),report);
    }

    void WaitForPresent() override {
        // Locked 120 Hz (8333us) vsync grid using high-resolution waitable timer with fallback.
        using namespace std::chrono;
        const auto observed = m_vsyncTiming.Read();
        if (!observed.active) return;
        const auto now = steady_clock::now();
        auto target = VirtualVsyncTiming::Anchor(observed) + microseconds(8333);
        CountCapture(g_capture.vsyncCalls);
        if (now > target + microseconds(16666)) {
            target = now + microseconds(8333);
        }
        if (target <= now) CountCapture(g_capture.vsyncLate);
        if (target > now) {
            const auto diffNs = duration_cast<nanoseconds>(target - now).count();
            bool waitedWithTimer = false;
            if (diffNs > 100000) {
                waitedWithTimer=m_vsyncTimer.WithHandle([&](HANDLE timer) {
                    LARGE_INTEGER due{};
                    due.QuadPart = -(diffNs / 100);
                    return SetWaitableTimer(timer,&due,0,nullptr,nullptr,FALSE) &&
                        WaitForSingleObject(timer,50)==WAIT_OBJECT_0;
                });
            }
            if (!waitedWithTimer) {
                const auto diffUs = RemainingVsyncUs(target, steady_clock::now());
                if (diffUs > 2000) {
                    Sleep(static_cast<DWORD>((diffUs - 1500) / 1000));
                }
                const auto spinStart = steady_clock::now();
                while (steady_clock::now() < target) {
                    YieldProcessor();
                }
                CountCapture(g_capture.vsyncSpinUs, duration_cast<microseconds>(steady_clock::now() - spinStart).count());
            } else {
                const auto afterTimer = steady_clock::now();
                if (afterTimer < target && (target - afterTimer) <= microseconds(250)) {
                    const auto spinStart = afterTimer;
                    while (steady_clock::now() < target) {
                        YieldProcessor();
                    }
                    CountCapture(g_capture.vsyncSpinUs, duration_cast<microseconds>(steady_clock::now() - spinStart).count());
                }
            }
            CountCapture(g_capture.vsyncWaitUs, duration_cast<microseconds>(steady_clock::now() - now).count());
        }
        // A concurrent wait or lifecycle transition may already have retired
        // this observation. Publish only one current anchor/counter pair.
        m_vsyncTiming.Commit(observed,target);
    }

    bool GetTimeSinceLastVsync(float *pfSecondsSinceLastVsync, uint64_t *pulFrameCounter) override {
        const auto timing = m_vsyncTiming.Read();
        const auto now = std::chrono::steady_clock::now();
        if (pfSecondsSinceLastVsync) *pfSecondsSinceLastVsync = VirtualVsyncTiming::PhaseSeconds(timing,now);
        if (pulFrameCounter) *pulFrameCounter = timing.counter;
        return true;
    }

private:
    void RetireProximityLocked() noexcept {
        if (m_proximityGeneration != UINT64_MAX) ++m_proximityGeneration;
        m_proximityRevision=0;
        m_hProximity = k_ulInvalidInputComponentHandle;
        m_proximityPending=false;
        m_proximityRetry.Reset();
        // Never clear m_proximityInFlight here: an entered external call from
        // the old activation must return before even a reused handle is sent.
    }
    uint64_t BeginProximityActivationLocked() noexcept {
        RetireProximityLocked();
        return m_proximityGeneration == UINT64_MAX ? 0 : m_proximityGeneration;
    }
    void CompleteProximityActivationLocked(uint64_t generation,VRInputComponentHandle_t handle) noexcept {
        if (!generation||generation!=m_proximityGeneration)return;
        m_hProximity=handle;
        m_proximityRetry.Reset();
        m_proximityPending=handle!=k_ulInvalidInputComponentHandle;
    }
    void CompleteProximityAttemptLocked(std::optional<vr::EVRInputError> result,uint64_t nowMs) noexcept {
        // Explicit invalid handles/devices are not safe to reuse; a new
        // activation can create a new component. Other failures (including
        // temporarily unavailable interface) use the bounded current-value retry.
        if (result==vr::VRInputError_InvalidHandle||result==vr::VRInputError_InvalidDevice) {
            m_hProximity=k_ulInvalidInputComponentHandle;
            m_proximityPending=false;
            m_proximityRetry.Reset();
        } else {
            m_proximityRetry.Complete(result==vr::VRInputError_None,nowMs);
        }
    }
    void PublishProximityAttempt(uint64_t nowMs,uint64_t initialGeneration=0) {
        VRInputComponentHandle_t proximity;
        uint64_t generation,revision;
        bool present;
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            const bool eligible=initialGeneration?initialGeneration==m_proximityGeneration:m_activated.load();
            if (!eligible||m_proximityInFlight||m_hProximity==k_ulInvalidInputComponentHandle||
                m_proximityRetry.Decide(m_proximityPending,false,nowMs)==vrfusion::InputPublishDecision::Skip)return;
            proximity=m_hProximity;generation=m_proximityGeneration;revision=m_proximityRevision;present=m_userPresent;
            m_proximityInFlight=true;
            m_proximityPending=false;
        }
        // Snapshot checks and completion run under the pose mutex, but no
        // OpenVR calls do. Normal session callers are additionally serialized.
        const auto componentLocked=[&] {
            return generation==m_proximityGeneration&&proximity==m_hProximity;
        };
        const auto currentLocked=[&] {
            return (initialGeneration?initialGeneration==m_proximityGeneration:m_activated.load())&&
                componentLocked()&&revision==m_proximityRevision&&present==m_userPresent;
        };
        std::optional<vr::EVRInputError> result;
        if (auto vrinput=VRDriverInput()) {
            {
                std::lock_guard<std::mutex> lk(m_mutex);
                if (!currentLocked()) {m_proximityInFlight=false;return;}
            }
            // Once entered, the call cannot be recalled. A newer activation
            // or desired revision waits for this single flight to finish.
            result=vrinput->UpdateBooleanComponent(proximity,present,0.0);
        }
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            // Invalidity belongs to the component's activation, not the
            // rejected desired value. Never retire a newer reused handle.
            const bool invalid=result==vr::VRInputError_InvalidHandle||result==vr::VRInputError_InvalidDevice;
            if (currentLocked()||(invalid&&componentLocked()))
                CompleteProximityAttemptLocked(result,nowMs);
            m_proximityInFlight=false;
        }
    }
    void SetDeviceStandbyLocked(bool standby) {
        if (m_deviceStandby == standby) return; // Avoid the frame lock during ordinary head motion.
        m_deviceStandby = standby;
        m_mirrorPresenter.SetPhoneStandby(PhoneFrameGate::Reason::Device, standby);
    }

    std::atomic<uint32_t> m_deviceId{k_unTrackedDeviceIndexInvalid};
    std::atomic<PropertyContainerHandle_t> m_container{k_ulInvalidPropertyContainer};
    std::atomic<bool> m_activated{false};
    std::mutex m_mutex;
    bool m_deviceStandby = false; // Under m_mutex, like the motion detector.
    bool m_sessionHasSample = false;
    vrfusion::HmdImuStream m_imu; // guarded together with position by m_mutex
    float m_px = 0.0f, m_py = 1.65f, m_pz = 0.0f;
    vrfusion::FloorVec3 m_headVelocity{};
    uint64_t m_headVelocityMs=0;
    std::optional<uint64_t> m_headVelocityTiltGeneration; // same HMD mutex as velocity
    vrfusion::KinectLatencyAligner m_latencyAligner;
    VirtualVsyncTiming m_vsyncTiming;
    SynchronizedHandle<HANDLE> m_vsyncTimer;
    CVRFusionMirrorPresenter m_mirrorPresenter;
    std::atomic<bool> m_renderTimingPending{false};
    std::mutex m_renderTimingMutex;
    vrfusion::render_evidence::QueryGate m_renderTimingQuery;
    bool m_userPresent = false;
    PhoneStandbyActivity m_phoneActivity;
    VRInputComponentHandle_t m_hProximity = k_ulInvalidInputComponentHandle;
    uint64_t m_proximityGeneration=0,m_proximityRevision=0; // under m_mutex; no wrap
    bool m_proximityPending=false,m_proximityInFlight=false;
    vrfusion::InputPublishRetry m_proximityRetry;
};

// ════════════════════════════════════════════════════════════════════
//  Dynamic XInput -> OpenVR Controller Remapper
//  Physical idx: 0:A 1:B 2:X 3:Y 4:LB 5:RB 6:Back 7:Start 8:L3 9:R3 10:Up 11:Down 12:Left 13:Right 14:LT 15:RT
//  VR Action:    0:None 1:L_Trig 2:L_Grip 3:L_A 4:L_B 5:L_Sys 6:R_Trig 7:R_Grip 8:R_A 9:R_B 10:R_Sys
static std::atomic<int>  g_xinputSlot{ -1 }; // -1 = Auto (0..3)
static std::atomic<int>  g_activePadSlot{ -1 };
static std::atomic<uint32_t> g_lastPadMask{ 0 };
static std::mutex g_padRouteMutex;
static vrfusion::PadRoute g_padRoute;
static std::atomic<int>   g_ctrlOrientMode{ 0 };     // 0=Shoulder-Forearm-Hand, 1=Hand-Wrist only
static std::atomic<float> g_hapticStrength{ 0.85f };
static std::atomic<float> g_kinectSmooth{ 0.35f };
// Protect each amplitude/deadline pair and cancel pending pulses on slot change.
static std::mutex g_hapticMutex;
static std::atomic<uint64_t> g_hapticLeftEndMs{ 0 };
static std::atomic<uint64_t> g_hapticRightEndMs{ 0 };
static std::atomic<float> g_hapticLeftAmp{ 0.0f };
static std::atomic<float> g_hapticRightAmp{ 0.0f };
// A publication uses one immutable mapping/version for both controllers. The
// command thread and reset mutate all mapping fields only under this mutex.
// Never hold it across OpenVR calls or acquire the route lock from this lock.
struct PadMapping {
    uint64_t version = 1;
    float deadzone = 0.08f;
    float sensitivity = 1.0f;
    bool swap = false;
    int leftSrc = 1, rightSrc = 2; // legacy readback
    int axes[4] = { 0, 1, 2, 3 }; // LX,LY,RX,RY -> phys 0..5; -1=Off
    int invert[4] = { 1, 1, 1, 1 };
    int buttons[16] = { 8, 9, 3, 4, 2, 7, 10, 5, 11, 12, 0, 0, 0, 0, 1, 6 };
};
static std::mutex g_padMapMutex;
static PadMapping g_padMap;

static PadMapping ReadPadMapping() {
    std::lock_guard<std::mutex> lock(g_padMapMutex);
    return g_padMap;
}

// Requires g_padMapMutex. Route-authorized commands also hold g_padRouteMutex
// first, so authorization and mutation remain one transaction.
static void SetPadAxisLocked(int axis, int physical, int inv, bool changeInv) {
    g_padMap.axes[axis] = physical;
    if (changeInv) g_padMap.invert[axis] = inv < 0 ? -1 : 1;
    ++g_padMap.version;
}
static void SetLegacyPadAxis(int axis, int physical, int inv, bool changeInv) {
    std::lock_guard<std::mutex> lock(g_padMapMutex);
    SetPadAxisLocked(axis, physical, inv, changeInv);
}
static void SetPadSwap(bool swap) {
    std::lock_guard<std::mutex> lock(g_padMapMutex);
    if (g_padMap.swap == swap) return;
    g_padMap.swap = swap;
    g_padMap.leftSrc = swap ? 2 : 1;
    g_padMap.rightSrc = swap ? 1 : 2;
    std::swap(g_padMap.axes[0], g_padMap.axes[2]);
    std::swap(g_padMap.axes[1], g_padMap.axes[3]);
    std::swap(g_padMap.invert[0], g_padMap.invert[2]);
    std::swap(g_padMap.invert[1], g_padMap.invert[3]);
    ++g_padMap.version;
}
static void SetPadStickSource(int side, int source) {
    if (side != 0 && side != 1) return;
    const int ax = (source == 1) ? 0 : ((source == 2) ? 2 : ((source == 3) ? 4 : -1));
    const int ay = (source == 1) ? 1 : ((source == 2) ? 3 : ((source == 3) ? 5 : -1));
    std::lock_guard<std::mutex> lock(g_padMapMutex);
    (side == 0 ? g_padMap.leftSrc : g_padMap.rightSrc) = source;
    g_padMap.axes[side * 2] = ax; g_padMap.axes[side * 2 + 1] = ay;
    ++g_padMap.version;
}
static void SetPadShaping(float value, bool deadzone) {
    if (!std::isfinite(value) || (deadzone ? value < 0.0f || value > 0.4f
                                        : value < 0.3f || value > 2.0f)) return;
    std::lock_guard<std::mutex> lock(g_padMapMutex);
    (deadzone ? g_padMap.deadzone : g_padMap.sensitivity) = value;
    ++g_padMap.version;
}
static void SetLegacyPadButton(int physical, int action) {
    std::lock_guard<std::mutex> lock(g_padMapMutex);
    g_padMap.buttons[physical] = action;
    ++g_padMap.version;
}
static void ResetPadMapDefaults() {
    std::lock_guard<std::mutex> lock(g_padMapMutex);
    PadMapping defaults;
    // RESET_MAP historically preserves user deadzone and sensitivity.
    defaults.deadzone = g_padMap.deadzone;
    defaults.sensitivity = g_padMap.sensitivity;
    defaults.version = g_padMap.version + 1;
    g_padMap = defaults;
}
static std::string FormatPadMappingStatus(const PadMapping& mapping, int slot, int requested, unsigned mask) {
    char padBuf[256];
    snprintf(padBuf, sizeof(padBuf),
             "PAD:SLOT=%d;REQ=%d;MASK=%u;SWAP=%d;LSTK=%d;RSTK=%d;AXES=%d,%d,%d,%d;AINV=%d,%d,%d,%d;MAP=%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d",
             slot, requested, mask, mapping.swap ? 1 : 0, mapping.leftSrc, mapping.rightSrc,
             mapping.axes[0], mapping.axes[1], mapping.axes[2], mapping.axes[3],
             mapping.invert[0], mapping.invert[1], mapping.invert[2], mapping.invert[3],
             mapping.buttons[0], mapping.buttons[1], mapping.buttons[2], mapping.buttons[3],
             mapping.buttons[4], mapping.buttons[5], mapping.buttons[6], mapping.buttons[7],
             mapping.buttons[8], mapping.buttons[9], mapping.buttons[10], mapping.buttons[11],
             mapping.buttons[12], mapping.buttons[13], mapping.buttons[14], mapping.buttons[15]);
    return padBuf;
}

// ════════════════════════════════════════════════════════════════════
static vrfusion::PhysicalPadInput ReadPhysicalPadInput(const XINPUT_STATE& state) {
    float lt = state.Gamepad.bLeftTrigger  / 255.0f;
    float rt = state.Gamepad.bRightTrigger / 255.0f;
    float lx = state.Gamepad.sThumbLX / 32767.0f;
    float ly = state.Gamepad.sThumbLY / 32767.0f;
    float rx = state.Gamepad.sThumbRX / 32767.0f;
    float ry = state.Gamepad.sThumbRY / 32767.0f;
    WORD btn = state.Gamepad.wButtons;

    vrfusion::PhysicalPadInput physical{};
    const float physVal[16] = {
        (btn & XINPUT_GAMEPAD_A) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_B) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_X) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_Y) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_LEFT_SHOULDER) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_RIGHT_SHOULDER) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_BACK) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_START) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_LEFT_THUMB) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_RIGHT_THUMB) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_DPAD_UP) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_DPAD_DOWN) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_DPAD_LEFT) ? 1.0f : 0.0f,
        (btn & XINPUT_GAMEPAD_DPAD_RIGHT) ? 1.0f : 0.0f,
        lt,
        rt
    };

    std::copy_n(physVal,16,physical.buttons);
    const float axes[6]={lx,ly,rx,ry,lt,rt};
    std::copy_n(axes,6,physical.axes);
    return physical;
}

class CVRFusionController : public ITrackedDeviceServerDriver {
public:
    CVRFusionController(ETrackedControllerRole role) : m_role(role) {}

    EVRInitError Activate(uint32_t id) override {
        std::lock_guard<std::mutex> inputLock(m_inputMutex);
        m_deviceId = id;
        auto props = VRProperties();
        m_container = props->TrackedDeviceToPropertyContainer(m_deviceId);
        bool isLeft = (m_role == TrackedControllerRole_LeftHand);

        props->SetStringProperty(m_container, Prop_ManufacturerName_String,   "VRFusion");
        props->SetStringProperty(m_container, Prop_ModelNumber_String,        isLeft ? "VRFusion Left" : "VRFusion Right");
        props->SetStringProperty(m_container, Prop_SerialNumber_String,       isLeft ? "vrfusion_ctrl_left" : "vrfusion_ctrl_right");
        props->SetStringProperty(m_container, Prop_InputProfilePath_String,   "{vrfusion}/input/vrfusion_controller_profile.json");
        props->SetStringProperty(m_container, Prop_RenderModelName_String,    isLeft ? "{vrlink}/rendermodels/pico_4_controller_left" : "{vrlink}/rendermodels/pico_4_controller_right");
        props->SetStringProperty(m_container, Prop_ControllerType_String,     "knuckles");
        props->SetInt32Property (m_container, Prop_ControllerRoleHint_Int32,  m_role);
        props->SetUint64Property(m_container, Prop_CurrentUniverseId_Uint64,  2);
        props->SetBoolProperty  (m_container, Prop_DeviceIsWireless_Bool,     true);

        auto vrinput = VRDriverInput();
        if (vrinput) {
            vrinput->CreateBooleanComponent(m_container, "/input/trigger/click",    &m_trigger);
            vrinput->CreateBooleanComponent(m_container, "/input/trigger/touch",    &m_triggerTouch);
            vrinput->CreateBooleanComponent(m_container, "/input/grip/click",       &m_grip);
            vrinput->CreateBooleanComponent(m_container, "/input/grip/touch",       &m_gripTouch);
            vrinput->CreateBooleanComponent(m_container, "/input/a/click",          &m_btnA);
            vrinput->CreateBooleanComponent(m_container, "/input/a/touch",          &m_btnATouch);
            vrinput->CreateBooleanComponent(m_container, "/input/b/click",          &m_btnB);
            vrinput->CreateBooleanComponent(m_container, "/input/b/touch",          &m_btnBTouch);
            if (isLeft) {
                vrinput->CreateBooleanComponent(m_container, "/input/x/click",      &m_btnX);
                vrinput->CreateBooleanComponent(m_container, "/input/x/touch",      &m_btnXTouch);
                vrinput->CreateBooleanComponent(m_container, "/input/y/click",      &m_btnY);
                vrinput->CreateBooleanComponent(m_container, "/input/y/touch",      &m_btnYTouch);
            }
            vrinput->CreateBooleanComponent(m_container, "/input/system/click",     &m_system);
            vrinput->CreateBooleanComponent(m_container, "/input/system/touch",     &m_systemTouch);
            vrinput->CreateBooleanComponent(m_container, "/input/thumbstick/click", &m_joyClick);
            vrinput->CreateBooleanComponent(m_container, "/input/thumbstick/touch", &m_joyTouch);
            vrinput->CreateBooleanComponent(m_container, "/input/joystick/click",   &m_joyLegacyClick);
            vrinput->CreateBooleanComponent(m_container, "/input/joystick/touch",   &m_joyLegacyTouch);
            vrinput->CreateScalarComponent (m_container, "/input/trigger/value",    &m_triggerAxis, VRScalarType_Absolute, VRScalarUnits_NormalizedOneSided);
            vrinput->CreateScalarComponent (m_container, "/input/grip/value",       &m_gripValue,   VRScalarType_Absolute, VRScalarUnits_NormalizedOneSided);
            vrinput->CreateScalarComponent (m_container, "/input/grip/force",       &m_gripForce,   VRScalarType_Absolute, VRScalarUnits_NormalizedOneSided);
            vrinput->CreateScalarComponent (m_container, "/input/thumbstick/x",     &m_joyX, VRScalarType_Absolute, VRScalarUnits_NormalizedTwoSided);
            vrinput->CreateScalarComponent (m_container, "/input/thumbstick/y",     &m_joyY, VRScalarType_Absolute, VRScalarUnits_NormalizedTwoSided);
            vrinput->CreateScalarComponent (m_container, "/input/joystick/x",       &m_joyLegacyX, VRScalarType_Absolute, VRScalarUnits_NormalizedTwoSided);
            vrinput->CreateScalarComponent (m_container, "/input/joystick/y",       &m_joyLegacyY, VRScalarType_Absolute, VRScalarUnits_NormalizedTwoSided);
            VRInputComponentHandle_t haptic = k_ulInvalidInputComponentHandle;
            if (vrinput->CreateHapticComponent(m_container, "/output/haptic", &haptic) == VRInputError_None) {
                m_haptic.store(haptic);
            } else {
                m_haptic.store(k_ulInvalidInputComponentHandle);
            }
        }

        m_hasPrevInput = false;
        m_inputRetry.Reset();
        ResetThrowHistory();
        m_activated = true;
        return VRInitError_None;
    }

    void Deactivate() override {
        std::lock_guard<std::mutex> inputLock(m_inputMutex);
        m_activated = false;
        m_deviceId = k_unTrackedDeviceIndexInvalid;
        m_container = k_ulInvalidPropertyContainer;
        m_haptic = k_ulInvalidInputComponentHandle;
        m_hasPrevInput = false;
        m_inputRetry.Reset();
        ResetThrowHistory();
    }

    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*, char*, uint32_t) override {}

    DriverPose_t GetPose() override {
        DriverPose_t pose{};
        if(TryFrozenDesktopPose(m_role==TrackedControllerRole_LeftHand?1:2,pose)) return pose;
        pose.poseIsValid = true;
        pose.result = TrackingResult_Running_OK;
        pose.deviceIsConnected = true;
        pose.qWorldFromDriverRotation = { 1, 0, 0, 0 };
        pose.qDriverFromHeadRotation  = { 1, 0, 0, 0 };
        pose.poseTimeOffset = 0.0;
        pose.shouldApplyHeadModel = false;
        pose.willDriftInYaw = false;

        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.FillPose(pose);
        ApplyReleaseHoldLocked(pose, GetTickCount64());
        return pose;
    }

    void UpdatePosition(float x, float y, float z) {
        std::lock_guard<std::mutex> lk(m_mutex);
        vr::HmdQuaternion_t q = m_interp.currQuat;
        m_interp.OnKinectSample(x, y, z, q, false, true, 11.0f);
        BumpThrowEpochLocked();
    }

    void UpdatePose(float x, float y, float z, float qw, float qx, float qy, float qz, bool isInferred = false, uint64_t sampleMs = 0) {
        std::lock_guard<std::mutex> lk(m_mutex);
        const bool wasInitialized = m_interp.initialized;
        const int prevOutlierFrames = m_interp.outlierFrames;
        vr::HmdQuaternion_t q = { (double)qw, (double)qx, (double)qy, (double)qz };
        const bool accepted = m_interp.OnKinectSample(x, y, z, q, isInferred, true, 11.0f);
        if (!g_optInThrowVelocity.load(std::memory_order_relaxed)) {
            if (m_throwHistory.Size() > 0 || m_hasReleaseHold || m_throwHasBaseline || m_throwLastSeenSampleMs > 0)
                BumpThrowEpochLocked();
            return;
        }
        if (sampleMs == 0) {
            BumpThrowEpochLocked();
            return;
        }
        if (isInferred) {
            m_throwHistory.Observe(true, m_throwEpoch, sampleMs, {}, false);
            ClearReleaseHoldLocked();
            m_throwHasBaseline = false;
            m_throwPrevSampleMs = 0;
            if (sampleMs > m_throwLastSeenSampleMs) m_throwLastSeenSampleMs = sampleMs;
        } else if (!accepted) {
            // Benign sub-12ms burst leaves holdRotVel false; still fault on regressing sampleMs.
            if (wasInitialized && !m_interp.holdRotVel) {
                if (m_throwLastSeenSampleMs > 0 && sampleMs < m_throwLastSeenSampleMs) {
                    m_throwHistory.Observe(true, m_throwEpoch, sampleMs, {}, false);
                    ClearReleaseHoldLocked();
                    m_throwHasBaseline = false;
                    m_throwPrevSampleMs = 0;
                }
                return;
            }
            m_throwHistory.Observe(true, m_throwEpoch, sampleMs, {}, false);
            ClearReleaseHoldLocked();
            m_throwHasBaseline = false;
            m_throwPrevSampleMs = 0;
            if (sampleMs > m_throwLastSeenSampleMs) m_throwLastSeenSampleMs = sampleMs;
        } else if (!wasInitialized || prevOutlierFrames > 0 || m_interp.holdRotVel || !m_throwHasBaseline) {
            // First clean measured frame after init, outlier, inferred, hold, unstable room,
            // or Reset() (dt>0.25s / relocation) re-establishes baseline only.
            // A prior clean init's holdRotVel is cleared by m_throwHasBaseline tracking.
            BumpThrowEpochLocked();
            m_throwHasBaseline = true;
            m_throwPrevPos[0] = x;
            m_throwPrevPos[1] = y;
            m_throwPrevPos[2] = z;
            m_throwPrevSampleMs = sampleMs;
            m_throwLastSeenSampleMs = sampleMs;
        } else {
            if (m_throwLastSeenSampleMs > 0 && sampleMs < m_throwLastSeenSampleMs) {
                m_throwHistory.Observe(true, m_throwEpoch, sampleMs, {}, false);
                ClearReleaseHoldLocked();
                m_throwHasBaseline = false;
                m_throwPrevSampleMs = 0;
                return;
            }
            if (sampleMs == m_throwPrevSampleMs) return;
            // The producer's monotonic acquisition receipt measures the
            // hand displacement interval. Worker completion jitter is not
            // physical hand acceleration; leave interpolation's clock alone.
            const uint64_t sampleDeltaMs = sampleMs - m_throwPrevSampleMs;
            if (sampleDeltaMs > vrfusion_fbt::ThrowVelocityHistory::kMaxSegmentGapMs) {
                BumpThrowEpochLocked();
                m_throwHasBaseline = true;
                m_throwPrevPos[0] = x;
                m_throwPrevPos[1] = y;
                m_throwPrevPos[2] = z;
                m_throwPrevSampleMs = sampleMs;
                m_throwLastSeenSampleMs = sampleMs;
                return;
            }
            if (sampleDeltaMs < 12) {
                m_throwLastSeenSampleMs = sampleMs;
                return;
            }
            const double dt = static_cast<double>(sampleDeltaMs) / 1000.0;
            const double vx = (static_cast<double>(x) - static_cast<double>(m_throwPrevPos[0])) / dt;
            const double vy = (static_cast<double>(y) - static_cast<double>(m_throwPrevPos[1])) / dt;
            const double vz = (static_cast<double>(z) - static_cast<double>(m_throwPrevPos[2])) / dt;
            const bool ok = m_throwHistory.Observe(true, m_throwEpoch, sampleMs, {vx, vy, vz}, true);
            if (ok) {
                m_throwPrevPos[0] = x;
                m_throwPrevPos[1] = y;
                m_throwPrevPos[2] = z;
                m_throwPrevSampleMs = sampleMs;
                m_throwLastSeenSampleMs = sampleMs;
            } else if (m_throwHistory.Size() == 0) {
                ClearReleaseHoldLocked();
                m_throwHasBaseline = false;
                m_throwPrevSampleMs = 0;
                if (sampleMs > m_throwLastSeenSampleMs) m_throwLastSeenSampleMs = sampleMs;
            }
        }
    }

    void HoldPoseZeroVel() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.ZeroVelocity();
        BumpThrowEpochLocked();
    }

    void RebaseSmoothingMode() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.HoldPublishedAndInvalidateBaseline();
        BumpThrowEpochLocked();
    }

    void InvalidatePoseBaseline() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.initialized=false;m_interp.outlierFrames=0;m_interp.ZeroVelocity();
        BumpThrowEpochLocked();
    }
    void ResetPose(float x, float y, float z, float qw, float qx, float qy, float qz) {
        std::lock_guard<std::mutex> lk(m_mutex);
        if(!m_interp.Reset(x,y,z,{double(qw),double(qx),double(qy),double(qz)})) {
            m_interp.initialized=false;m_interp.outlierFrames=0;m_interp.ZeroVelocity();
        }
        BumpThrowEpochLocked();
    }
    void ClearReleaseHoldLocked() {
        m_hasReleaseHold = false;
        m_releaseVel = {};
        m_releaseAtMs = 0;
        m_releaseEpoch = 0;
    }
    void BumpThrowEpochLocked() {
        if (++m_throwEpoch == 0) m_throwEpoch = 1;
        m_throwHistory.Reset();
        ClearReleaseHoldLocked();
        m_throwHasBaseline = false;
        m_throwPrevSampleMs = 0;
        m_throwLastSeenSampleMs = 0;
        m_throwPrevPos[0] = m_throwPrevPos[1] = m_throwPrevPos[2] = 0.0f;
    }
    void ResetThrowHistory() {
        std::lock_guard<std::mutex> lk(m_mutex);
        BumpThrowEpochLocked();
    }
    void HandleGripEdge(bool gripPressed, bool gripReleased, uint64_t nowMs) {
        std::lock_guard<std::mutex> lk(m_mutex);
        if (!g_optInThrowVelocity.load(std::memory_order_relaxed)) {
            if (m_throwHistory.Size() > 0 || m_hasReleaseHold || m_throwHasBaseline || m_throwLastSeenSampleMs > 0)
                BumpThrowEpochLocked();
            return;
        }
        if (gripPressed) {
            ClearReleaseHoldLocked();
            return;
        }
        if (gripReleased) {
            const auto est = m_throwHistory.EstimateRelease(true, m_throwEpoch, nowMs);
            if (est.valid) {
                m_hasReleaseHold = true;
                m_releaseVel = est.velocity;
                m_releaseAtMs = nowMs;
                m_releaseEpoch = m_throwEpoch;
            } else {
                ClearReleaseHoldLocked();
            }
        }
    }
    void ApplyReleaseHoldLocked(vr::DriverPose_t& pose, uint64_t nowMs) {
        if (!g_optInThrowVelocity.load(std::memory_order_relaxed)) {
            if (m_throwHistory.Size() > 0 || m_hasReleaseHold || m_throwHasBaseline || m_throwLastSeenSampleMs > 0)
                BumpThrowEpochLocked();
            return;
        }
        if (!m_hasReleaseHold) return;
        if (m_releaseEpoch != m_throwEpoch || nowMs < m_releaseAtMs || (nowMs - m_releaseAtMs) >= kReleaseHoldMs) {
            ClearReleaseHoldLocked();
            return;
        }
        pose.vecVelocity[0] = m_releaseVel.x;
        pose.vecVelocity[1] = m_releaseVel.y;
        pose.vecVelocity[2] = m_releaseVel.z;
    }

    bool UpdateFromXInput(const XINPUT_STATE& physicalState, const PadMapping& mapping, bool isLeft, int slot,bool forceLifecycle=false) {
        std::lock_guard<std::mutex> inputLock(m_inputMutex);
        if (!m_activated || m_deviceId.load() == k_unTrackedDeviceIndexInvalid) return false;
        auto vrinput = VRDriverInput();
        if (!vrinput) {
            m_hasPrevInput = false;
            m_inputRetry.Reset();
            if (g_optInThrowVelocity.load(std::memory_order_relaxed)) ResetThrowHistory();
            return false;
        }

        // XInput's packet number is per device, not a global revision. A
        // disconnected source must also release held OpenVR inputs.
        const XINPUT_STATE neutral{};
        const XINPUT_STATE& state = slot < 0 ? neutral : physicalState;
        const uint64_t mapVer = mapping.version;
        const bool routeLostOrChanged = slot < 0 || (m_hasPrevInput && (slot != m_prevInputSlot || mapVer != m_prevMapVersion));
        if (g_optInThrowVelocity.load(std::memory_order_relaxed) && routeLostOrChanged) {
            ResetThrowHistory();
        }
        const bool lifecycleForce = forceLifecycle || !m_hasPrevInput || slot != m_prevInputSlot;
        const auto& pad = state.Gamepad;
        const auto& previous = m_prevInput.Gamepad;
        const bool rawChanged = !(state.dwPacketNumber == m_prevInput.dwPacketNumber && mapVer == m_prevMapVersion &&
            pad.wButtons == previous.wButtons && pad.bLeftTrigger == previous.bLeftTrigger &&
            pad.bRightTrigger == previous.bRightTrigger && pad.sThumbLX == previous.sThumbLX &&
            pad.sThumbLY == previous.sThumbLY && pad.sThumbRX == previous.sThumbRX &&
            pad.sThumbRY == previous.sThumbRY);
        const auto decision = m_inputRetry.Decide(lifecycleForce, rawChanged, GetTickCount64());
        if (decision == vrfusion::InputPublishDecision::Skip) return m_hasPrevInput&&m_lastInputSucceeded;
        const bool force = decision == vrfusion::InputPublishDecision::Full;

        const auto mapped=vrfusion::MapPadInput(ReadPhysicalPadInput(state),mapping,isLeft);
        const float trig=mapped.trig,sx=mapped.sx,sy=mapped.sy;
        const bool grip=mapped.grip,bA=mapped.bA,bB=mapped.bB,sys=mapped.sys;
        const bool joyClick=mapped.joyClick,joyTouch=mapped.joyTouch;
        const bool samePad = m_hasPrevInput && slot >= 0 && slot == m_prevInputSlot && mapVer == m_prevMapVersion;
        const bool gripReleased = samePad && m_prevGrip && !grip;
        const bool gripPressed = !m_prevGrip && grip && slot >= 0;
        double now = 0.0;
        vrfusion::InputPublishBatch batch;
        const auto setBool = [&](VRInputComponentHandle_t handle, bool value) {
            batch.Attempt(handle, [&](VRInputComponentHandle_t h) {
                return vrinput->UpdateBooleanComponent(h, value, now) == VRInputError_None;
            });
        };
        const auto setScalar = [&](VRInputComponentHandle_t handle, float value) {
            batch.Attempt(handle, [&](VRInputComponentHandle_t h) {
                return vrinput->UpdateScalarComponent(h, value, now) == VRInputError_None;
            });
        };

        const bool trigClick = trig > 0.5f;
        const bool trigTouch = trig > 0.1f;
        if (force || trig != m_prevTrig) {
            setScalar(m_triggerAxis, trig);
            m_prevTrig = trig;
        }
        if (force || trigClick != m_prevTrigClick) {
            setBool(m_trigger, trigClick);
            m_prevTrigClick = trigClick;
        }
        if (force || trigTouch != m_prevTrigTouch) {
            setBool(m_triggerTouch, trigTouch);
            m_prevTrigTouch = trigTouch;
        }
        if (force || grip != m_prevGrip) {
            setBool(m_grip, grip);
            setBool(m_gripTouch, grip);
            setScalar(m_gripValue, grip ? 1.0f : 0.0f);
            setScalar(m_gripForce, grip ? 1.0f : 0.0f);
            m_prevGrip = grip;
        }
        if (force || sx != m_prevSx) {
            setScalar(m_joyX, sx);
            setScalar(m_joyLegacyX, sx);
            m_prevSx = sx;
        }
        if (force || sy != m_prevSy) {
            setScalar(m_joyY, sy);
            setScalar(m_joyLegacyY, sy);
            m_prevSy = sy;
        }
        if (force || joyClick != m_prevJoyClick) {
            setBool(m_joyClick, joyClick);
            setBool(m_joyLegacyClick, joyClick);
            m_prevJoyClick = joyClick;
        }
        if (force || joyTouch != m_prevJoyTouch) {
            setBool(m_joyTouch, joyTouch);
            setBool(m_joyLegacyTouch, joyTouch);
            m_prevJoyTouch = joyTouch;
        }
        if (force || bA != m_prevBtnA) {
            setBool(m_btnA, bA);
            setBool(m_btnATouch, bA);
            setBool(m_btnX, bA);
            setBool(m_btnXTouch, bA);
            m_prevBtnA = bA;
        }
        if (force || bB != m_prevBtnB) {
            setBool(m_btnB, bB);
            setBool(m_btnBTouch, bB);
            setBool(m_btnY, bB);
            setBool(m_btnYTouch, bB);
            m_prevBtnB = bB;
        }
        if (force || sys != m_prevSys) {
            setBool(m_system, sys);
            setBool(m_systemTouch, sys);
            m_prevSys = sys;
        }
        m_prevInputSlot = slot;
        m_prevInput = state;
        m_prevMapVersion = mapVer;
        m_hasPrevInput = true;
        m_lastInputSucceeded=batch.Succeeded();
        const uint64_t edgeNowMs = GetTickCount64();
        m_inputRetry.Complete(m_lastInputSucceeded, edgeNowMs);
        if (g_optInThrowVelocity.load(std::memory_order_relaxed) && (gripPressed || gripReleased)) {
            if (m_lastInputSucceeded) {
                HandleGripEdge(gripPressed, gripReleased, edgeNowMs);
            } else {
                ResetThrowHistory();
            }
        }
        return m_lastInputSucceeded;
    }

    bool IsActivated() const { return m_activated; }
    uint32_t GetDeviceId() const { return m_deviceId.load(); }
    PropertyContainerHandle_t GetContainer() const { return m_container.load(); }
    VRInputComponentHandle_t GetHapticHandle() const { return m_haptic.load(); }

private:
    ETrackedControllerRole m_role;
    std::atomic<uint32_t> m_deviceId{k_unTrackedDeviceIndexInvalid};
    std::atomic<PropertyContainerHandle_t> m_container{k_ulInvalidPropertyContainer};
    std::atomic<bool> m_activated{false};
    std::mutex m_mutex;
    PoseInterpolator m_interp;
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
    std::mutex m_inputMutex; // Input component handles and cache; also held during activation.
    VRInputComponentHandle_t m_trigger = 0, m_triggerTouch = 0, m_grip = 0, m_gripTouch = 0;
    VRInputComponentHandle_t m_btnA = 0, m_btnATouch = 0, m_btnB = 0, m_btnBTouch = 0, m_system = 0, m_systemTouch = 0;
    VRInputComponentHandle_t m_btnX = 0, m_btnXTouch = 0, m_btnY = 0, m_btnYTouch = 0;
    VRInputComponentHandle_t m_joyClick = 0, m_joyTouch = 0, m_joyLegacyClick = 0, m_joyLegacyTouch = 0;
    VRInputComponentHandle_t m_triggerAxis = 0, m_gripValue = 0, m_gripForce = 0, m_joyX = 0, m_joyY = 0, m_joyLegacyX = 0, m_joyLegacyY = 0;
    std::atomic<VRInputComponentHandle_t> m_haptic{k_ulInvalidInputComponentHandle};
    bool m_hasPrevInput = false;
    bool m_lastInputSucceeded = false;
    vrfusion::InputPublishRetry m_inputRetry;
    int m_prevInputSlot = -1;
    XINPUT_STATE m_prevInput{};
    uint64_t m_prevMapVersion = 0;
    float m_prevTrig = 0.0f, m_prevSx = 0.0f, m_prevSy = 0.0f;
    bool m_prevTrigClick = false, m_prevTrigTouch = false, m_prevGrip = false;
    bool m_prevJoyClick = false, m_prevJoyTouch = false, m_prevBtnA = false, m_prevBtnB = false, m_prevSys = false;
};

// ════════════════════════════════════════════════════════════════════
//  Full Body Tracker Device (Waist, Feet, Knees)
// ════════════════════════════════════════════════════════════════════
static bool TryFrozenFbtPose(size_t index,vr::DriverPose_t& pose);
class CVRFusionTracker : public ITrackedDeviceServerDriver {
public:
    CVRFusionTracker(const std::string& serial, const std::string& roleStr,size_t fbtIndex,
                     const std::atomic<bool>* legSeated = nullptr)
        : m_serial(serial), m_roleStr(roleStr), m_fbtIndex(fbtIndex), m_legSeated(legSeated) {}

    EVRInitError Activate(uint32_t id) override {
        m_deviceId = id;
        auto props = VRProperties();
        m_container = props->TrackedDeviceToPropertyContainer(m_deviceId);

        props->SetStringProperty(m_container, Prop_TrackingSystemName_String, "VRFusion");
        props->SetStringProperty(m_container, Prop_ModelNumber_String,        "Vive Tracker Pro MV");
        props->SetStringProperty(m_container, Prop_SerialNumber_String,       m_serial.c_str());
        props->SetStringProperty(m_container, Prop_RenderModelName_String,    "{htc}/rendermodels/vr_tracker_vive_1_0");
        props->SetStringProperty(m_container, Prop_ControllerType_String,     "vive_tracker");
        props->SetInt32Property (m_container, Prop_DeviceClass_Int32,         TrackedDeviceClass_GenericTracker);
        props->SetInt32Property (m_container, Prop_ControllerRoleHint_Int32,  TrackedControllerRole_Invalid);
        props->SetStringProperty(m_container, Prop_InputProfilePath_String,   "{vrfusion}/input/vrfusion_tracker_profile.json");
        props->SetUint64Property(m_container, Prop_CurrentUniverseId_Uint64,  2);
        props->SetBoolProperty  (m_container, Prop_DeviceIsWireless_Bool,     true);

        m_activated = true;
        return VRInitError_None;
    }

    void Deactivate() override {
        m_activated = false;
        m_deviceId = k_unTrackedDeviceIndexInvalid;
        m_container = k_ulInvalidPropertyContainer;
    }

    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*, char*, uint32_t) override {}

    DriverPose_t GetPose() override { return PoseForPublication(nullptr); }
    DriverPose_t PoseForPublication(vrfusion::FbtOutputFlags* flags) {
        if(flags)*flags={};
        DriverPose_t pose{};
        pose.deviceIsConnected = true;
        pose.qWorldFromDriverRotation = { 1, 0, 0, 0 };
        pose.qDriverFromHeadRotation  = { 1, 0, 0, 0 };
        pose.poseTimeOffset = 0.0;
        pose.shouldApplyHeadModel = false;
        pose.willDriftInYaw = false;

        // Only FBT device classes publish a calibration hold, independent of live Kinect sampling.
        if(TryFrozenFbtPose(m_fbtIndex,pose)){if(flags)flags->frozen=true;return pose;}
        std::lock_guard<std::mutex> lk(m_mutex);
        const auto poseNow=GetTickCount64();
        if (m_legSeated) {
            const bool standing=!m_legSeated->load();
            if(flags)flags->held=standing&&m_leg.Phase(poseNow)==KinectLegPhase::Held;
            m_leg.FillPose(m_interp, pose, poseNow, standing);
        } else {
            pose.poseIsValid = m_tracked;
            pose.result = m_tracked ? TrackingResult_Running_OK : TrackingResult_Uninitialized;
            m_interp.FillPose(pose);
            if (m_guardedLost) {
                pose.poseIsValid = false;
                pose.result = TrackingResult_Running_OutOfRange;
                if (flags) flags->held = false;
                for (size_t i = 0; i < 3; i++) { pose.vecVelocity[i] = 0; pose.vecAngularVelocity[i] = 0; }
            } else if (m_guardedTorsoActive) {
                // Strictly bound guarded torso (Measured, Held, Reacquiring) to true last
                // measured receipt (<=350ms) and retire immediately on any acquisition-loss epoch.
                constexpr uint64_t kGuardedMaxAgeMs = vrfusion_fbt::JointConfidenceTracker::kHoldMs + 1;
                const bool lossRetired = m_guardedLossEpoch != g_torsoLossEpoch.load(std::memory_order_relaxed);
                const bool expired = lossRetired || (m_tracked && !KinectObservationFresh(m_guardedLastMeasuredMs, poseNow, kGuardedMaxAgeMs));
                if (expired) {
                    pose.poseIsValid = false;
                    pose.result = TrackingResult_Running_OutOfRange;
                    if (flags) flags->held = false;
                    for (size_t i = 0; i < 3; i++) { pose.vecVelocity[i] = 0; pose.vecAngularVelocity[i] = 0; }
                } else if (m_guardedTorsoHold) {
                    if (m_tracked && flags) flags->held = true;
                    for (size_t i = 0; i < 3; i++) { pose.vecVelocity[i] = 0; pose.vecAngularVelocity[i] = 0; }
                }
            } else {
                // Preserve the shorter explicit segment-loss hold, and independently
                // enforce the existing whole-body grace even if the Kinect worker
                // is blocked inside the SDK and cannot call SetTracked(false).
                const auto maxAge=m_nonLegHolding?uint64_t{250}:vrfusion::KinectBodySelection::kMaxGapMs;
                const bool expired=m_tracked&&!KinectObservationFresh(m_nonLegLastAccepted,poseNow,maxAge);
                if(expired) { pose.poseIsValid=false;pose.result=TrackingResult_Running_OutOfRange; }
                if(m_nonLegHolding || expired) {
                    if(flags)flags->held=m_nonLegHolding; // expiry alone is not a measured/held update
                    for(size_t i=0;i<3;i++){pose.vecVelocity[i]=0;pose.vecAngularVelocity[i]=0;}
                }
            }
        }
        if(m_xyzStrict && !KinectObservationFresh(m_xyzLastMeasured,poseNow,150)) {
            pose.poseIsValid=false; pose.result=TrackingResult_Running_OutOfRange;
            for(size_t i=0;i<3;i++){pose.vecVelocity[i]=0;pose.vecAngularVelocity[i]=0;}
        }
        return pose;
    }

    void UpdateMeasuredLeg(uint64_t frameMs, bool measured, float x, float y, float z,
                           const vr::HmdQuaternion_t& q, bool placementChanged=false, bool xyzStrict=false) {
        std::lock_guard<std::mutex> lk(m_mutex);
        if(!AcceptPoseReceipt(frameMs,measured,xyzStrict)) return;
        if(m_xyzStrict!=xyzStrict || placementChanged || !measured) m_xyzLastMeasured=0;
        m_xyzStrict=xyzStrict;
        if (placementChanged) m_leg.Clear(); // Never extrapolate a user placement change as body motion.
        if (m_legSeated && m_leg.Update(m_interp, frameMs, !m_legSeated->load(), measured, x, y, z, q)) {
            if(xyzStrict) m_xyzLastMeasured=frameMs;
        }
    }

    void RebaseSmoothingMode() {
        std::lock_guard<std::mutex> lk(m_mutex);
        // Keep measured-leg phase, last measured time and offset freshness.
        // OnKinectSample will reset on its first accepted new-domain input.
        m_interp.HoldPublishedAndInvalidateBaseline();
    }

    bool SetAdaptiveElbowOutput(bool enabled){
        std::lock_guard<std::mutex> lk(m_mutex);
        enabled=enabled&&!m_legSeated&&(m_fbtIndex==6||m_fbtIndex==7);
        const bool changed=m_interp.adaptivePosition!=enabled;
        m_interp.SetAdaptivePosition(enabled);return changed;
    }

    void InvalidateOffsetPose() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.SetAdaptivePosition(false);
        m_tracked = false; m_xyzLastMeasured=0; m_nonLegLastAccepted=0; m_nonLegHolding=false;
        m_guardedLastMeasuredMs=0; m_guardedLossEpoch=0; m_guardedTorsoActive=false; m_guardedTorsoHold=false; m_guardedLost=false;
        m_leg.Clear(); m_interp.initialized=false; m_interp.ZeroVelocity();
    }

    char LegStatusAt(uint64_t nowMs) {
        std::lock_guard<std::mutex> lk(m_mutex);
        if (!m_legSeated || m_legSeated->load()) return '-';
        switch (m_leg.Phase(nowMs)) {
            case KinectLegPhase::Measured: return 'M';
            case KinectLegPhase::Held: return 'H';
            default: return '-';
        }
    }

    void UpdatePosition(uint64_t frameMs, float x, float y, float z, bool tracked) {
        std::lock_guard<std::mutex> lk(m_mutex);
        if(!AcceptPoseReceipt(frameMs,tracked,m_xyzStrict))return;
        m_guardedLastMeasuredMs=0; m_guardedLossEpoch=0; m_guardedTorsoActive=false; m_guardedTorsoHold=false; m_guardedLost=false;
        vr::HmdQuaternion_t q = m_interp.currQuat;
        const bool accepted=m_interp.OnKinectSample(x, y, z, q, false, tracked, 4.5f);
        if (!tracked) m_tracked=false;
        else if(accepted) m_tracked=true;
        RecordNonLegAcceptance(accepted,frameMs);
        if(m_xyzStrict) {
            if(!tracked)m_xyzLastMeasured=0;
            else if(accepted)m_xyzLastMeasured=frameMs;
        }
    }

    void SetTracked(bool tracked) {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_tracked = tracked;
        if (!tracked) {
            m_interp.SetAdaptivePosition(false);
            m_interp.ZeroVelocity();
            m_leg.Clear(); m_xyzLastMeasured=0; m_nonLegLastAccepted=0; m_nonLegHolding=false;
            m_guardedLastMeasuredMs=0; m_guardedLossEpoch=0; m_guardedTorsoActive=false; m_guardedTorsoHold=false; m_guardedLost=false;
        }
    }

    void HoldPoseZeroVel() {
        std::lock_guard<std::mutex> lk(m_mutex);
        if(m_interp.adaptivePosition)m_interp.HoldPublishedAndInvalidateBaseline();
        else m_interp.ZeroVelocity();
        if(!m_legSeated && m_tracked)m_nonLegHolding=true;
    }

    void UpdatePose(uint64_t frameMs, float x, float y, float z, const vr::HmdQuaternion_t& qTarget, bool tracked, bool isInferred = false, bool placementChanged=false, bool xyzStrict=false) {
        std::lock_guard<std::mutex> lk(m_mutex);
        if(!AcceptPoseReceipt(frameMs,tracked,xyzStrict))return;
        m_guardedLastMeasuredMs=0; m_guardedLossEpoch=0; m_guardedTorsoActive=false; m_guardedTorsoHold=false; m_guardedLost=false;
        if(m_xyzStrict!=xyzStrict || placementChanged || !tracked || isInferred) m_xyzLastMeasured=0;
        m_xyzStrict=xyzStrict;
        const bool accepted=placementChanged && tracked && !(isInferred&&m_interp.awaitMeasuredAfterAdaptive) ? m_interp.Reset(x,y,z,qTarget) :
            m_interp.OnKinectSample(x, y, z, qTarget, isInferred, tracked, 4.5f);
        if(accepted&&!isInferred)m_interp.awaitMeasuredAfterAdaptive=false;
        if (!tracked || (placementChanged && !accepted)) m_tracked=false;
        else if(accepted) m_tracked=true;
        RecordNonLegAcceptance(accepted,frameMs);
        if(xyzStrict && tracked && !isInferred && accepted) m_xyzLastMeasured=frameMs;
    }

    // B2 opt-in torso publication with explicit provenance:
    //   - Measured (non-synthetic) updates m_guardedLastMeasuredMs & m_nonLegLastAccepted -> V.
    //   - Held/Reacquiring (synthetic) never refresh either clock -> H (<=350ms from true measured).
    //   - Lost invalidates immediately (OutOfRange, zero vel, no 250ms synthetic extension).
    void UpdateGuardedTorso(uint64_t frameMs, float x, float y, float z, const vr::HmdQuaternion_t& qTarget,
                            vrfusion_fbt::JointState state, bool isMeasured, bool isSynthetic) {
        std::lock_guard<std::mutex> lk(m_mutex);
        const bool measured = state == vrfusion_fbt::JointState::Measured && isMeasured && !isSynthetic;
        const bool held = state == vrfusion_fbt::JointState::Held && !isMeasured && isSynthetic;
        const bool reacquiring = state == vrfusion_fbt::JointState::Reacquiring && !isMeasured && isSynthetic;
        const bool isLost = (!measured && !held && !reacquiring) ||
            !KinectObservationFresh(frameMs, GetTickCount64(), 100);
        if (!AcceptPoseReceipt(frameMs, !isLost, false)) return;
        m_xyzStrict = false;
        m_xyzLastMeasured = 0;
        if (isLost) {
            m_tracked = false;
            m_guardedTorsoActive = true;
            m_guardedTorsoHold = false;
            m_guardedLost = true;
            m_nonLegHolding = false;
            m_nonLegLastAccepted = 0;
            m_guardedLastMeasuredMs = 0;
            m_guardedLossEpoch = g_torsoLossEpoch.load(std::memory_order_relaxed);
            m_interp.ZeroVelocity();
            return;
        }
        const uint64_t curLossEpoch = g_torsoLossEpoch.load(std::memory_order_relaxed);
        constexpr uint64_t kGuardedMaxAgeMs = vrfusion_fbt::JointConfidenceTracker::kHoldMs + 1;
        if (measured) {
            // No velocity baseline across a guard/legacy handoff, retired loss
            // epoch or expired true measurement. The guard has already accepted
            // this new measured candidate; initialize without fictitious motion.
            if (!m_guardedTorsoActive || m_guardedLost || !m_tracked || m_guardedLossEpoch != curLossEpoch ||
                !KinectObservationFresh(m_guardedLastMeasuredMs, frameMs, kGuardedMaxAgeMs))
                m_interp.HoldPublishedAndInvalidateBaseline();
            const bool accepted = m_interp.OnKinectSample(x, y, z, qTarget, false, true, 4.5f);
            if (accepted) {
                m_interp.awaitMeasuredAfterAdaptive = false;
                m_tracked = true;
                m_guardedLost = false;
                m_guardedTorsoActive = true;
                m_guardedTorsoHold = false;
                m_nonLegHolding = false;
                m_nonLegLastAccepted = frameMs;
                m_guardedLastMeasuredMs = frameMs;
                m_guardedLossEpoch = curLossEpoch;
            } else {
                m_interp.ZeroVelocity();
                m_guardedTorsoActive = true;
                m_guardedTorsoHold = true;
                m_nonLegHolding = true;
                if (m_guardedLastMeasuredMs == 0 || m_guardedLossEpoch != curLossEpoch ||
                    !KinectObservationFresh(m_guardedLastMeasuredMs, frameMs, vrfusion_fbt::JointConfidenceTracker::kHoldMs + 1)) {
                    m_tracked = false;
                    m_guardedTorsoHold = false;
                    m_guardedLost = true;
                    m_nonLegHolding = false;
                    m_nonLegLastAccepted = 0;
                    m_guardedLastMeasuredMs = 0;
                    m_guardedLossEpoch = curLossEpoch;
                }
            }
            return;
        }
        // Synthetic Held / Reacquiring: require a fresh true measured receipt within <=350ms
        // in the same acquisition-loss epoch.
        if (!m_tracked || m_guardedLastMeasuredMs == 0 || m_guardedLossEpoch != curLossEpoch ||
            !KinectObservationFresh(m_guardedLastMeasuredMs, frameMs, kGuardedMaxAgeMs)) {
            m_tracked = false;
            m_guardedTorsoActive = true;
            m_guardedTorsoHold = false;
            m_guardedLost = true;
            m_nonLegHolding = false;
            m_nonLegLastAccepted = 0;
            m_guardedLastMeasuredMs = 0;
            m_guardedLossEpoch = curLossEpoch;
            m_interp.ZeroVelocity();
            return;
        }
        // Held freezes the actual accepted pose, including its orientation.
        // A bad raw ratio must not rotate it from the same rejected sample.
        // Only a positively tracked synthetic reacquire may blend toward its candidate.
        if (reacquiring) m_interp.OnKinectSample(x, y, z, qTarget, true, true, 4.5f);
        m_interp.ZeroVelocity();
        m_guardedLost = false;
        m_guardedTorsoActive = true;
        m_guardedTorsoHold = true;
        m_nonLegHolding = true;
    }

    // Explicit placement/P2/profile/seated/frozen bypass owns legacy output
    // even if its next action is Hold or Invalidate rather than UpdatePose.
    // Never resurrect an expired guarded pose by dropping its stricter lease.
    void LeaveGuardedTorso() {
        std::lock_guard<std::mutex> lk(m_mutex);
        if (!m_guardedTorsoActive && !m_guardedLost) return;
        if (m_guardedLost || m_guardedLossEpoch != g_torsoLossEpoch.load(std::memory_order_relaxed) ||
            !KinectObservationFresh(m_guardedLastMeasuredMs, GetTickCount64(), vrfusion_fbt::JointConfidenceTracker::kHoldMs + 1)) {
            m_tracked = false; m_nonLegLastAccepted = 0; m_nonLegHolding = false;
        }
        m_interp.HoldPublishedAndInvalidateBaseline();
        m_guardedLastMeasuredMs=0; m_guardedLossEpoch=0; m_guardedTorsoActive=false; m_guardedTorsoHold=false; m_guardedLost=false;
    }

    // Caller holds m_mutex. This is the worker's acquisition receipt, not
    // the time its geometry processing happens to finish. A duplicate or
    // regressing observation cannot be accepted again after a rejection.
    bool AcceptPoseReceipt(uint64_t frameMs,bool tracked,bool xyzStrict) {
        const auto now=GetTickCount64();
        const bool ordered=frameMs!=0&&frameMs<=now&&frameMs>m_lastPoseReceipt;
        if(ordered)m_lastPoseReceipt=frameMs;
        // A loss frame is also ordered evidence. The separate SetTracked
        // lifecycle path remains authoritative without a frame receipt.
        if(!tracked)return ordered;
        const auto maxAge=xyzStrict?uint64_t{150}:vrfusion::KinectBodySelection::kMaxGapMs;
        if(ordered&&KinectObservationFresh(frameMs,now,maxAge))return true;
        RecordNonLegAcceptance(false,frameMs);
        return false;
    }

    // A real accepted update (including the existing inferred path) keeps
    // its validity semantics; rejection never grants a new measurement time.
    void RecordNonLegAcceptance(bool accepted,uint64_t frameMs) {
        if(m_legSeated)return;
        if(!m_tracked){m_nonLegLastAccepted=0;m_nonLegHolding=false;}
        else if(accepted){m_nonLegLastAccepted=frameMs;m_nonLegHolding=false;}
        else {m_nonLegHolding=true;m_interp.ZeroVelocity();}
    }

    bool IsActivated() const { return m_activated; }
    uint32_t GetDeviceId() const { return m_deviceId.load(); }

private:
    std::string m_serial;
    std::string m_roleStr;
    const size_t m_fbtIndex;
    const std::atomic<bool>* const m_legSeated;
    MeasuredKinectLeg m_leg;
    bool m_xyzStrict=false;
    uint64_t m_xyzLastMeasured=0;
    uint64_t m_lastPoseReceipt=0; // high-water mark, never lowered by a loss/hold
    uint64_t m_nonLegLastAccepted=0;
    bool m_nonLegHolding=false;
    uint64_t m_guardedLastMeasuredMs=0;
    uint64_t m_guardedLossEpoch=0;
    bool m_guardedTorsoActive=false;
    bool m_guardedTorsoHold=false;
    bool m_guardedLost=false;
    std::atomic<uint32_t> m_deviceId{k_unTrackedDeviceIndexInvalid};
    PropertyContainerHandle_t m_container = k_ulInvalidPropertyContainer;
    std::atomic<bool> m_activated{false};
    std::atomic<bool> m_tracked{false};
    std::mutex m_mutex;
    PoseInterpolator m_interp;
};

// ════════════════════════════════════════════════════════════════════
//  Kinect 360 Base Station / Tracking Reference (Visible in VR World)
// ════════════════════════════════════════════════════════════════════
class CVRFusionBaseStation : public ITrackedDeviceServerDriver {
public:
    EVRInitError Activate(uint32_t id) override {
        m_deviceId = id;
        auto props = VRProperties();
        m_container = props->TrackedDeviceToPropertyContainer(m_deviceId);

        props->SetStringProperty(m_container, Prop_TrackingSystemName_String, "VRFusion");
        props->SetStringProperty(m_container, Prop_ManufacturerName_String,   "Microsoft");
        props->SetStringProperty(m_container, Prop_ModelNumber_String,        "Kinect 360 Sensor");
        props->SetStringProperty(m_container, Prop_SerialNumber_String,       "vrfusion_kinect_basestation");
        props->SetStringProperty(m_container, Prop_RenderModelName_String,    "lh_basestation_valve_gen2");
        props->SetInt32Property (m_container, Prop_DeviceClass_Int32,         TrackedDeviceClass_TrackingReference);
        props->SetUint64Property(m_container, Prop_CurrentUniverseId_Uint64,  2);
        props->SetBoolProperty  (m_container, Prop_DeviceIsWireless_Bool,     false);
        props->SetFloatProperty (m_container, Prop_FieldOfViewLeftDegrees_Float,    28.5f);
        props->SetFloatProperty (m_container, Prop_FieldOfViewRightDegrees_Float,   28.5f);
        props->SetFloatProperty (m_container, Prop_FieldOfViewTopDegrees_Float,     21.5f);
        props->SetFloatProperty (m_container, Prop_FieldOfViewBottomDegrees_Float,  21.5f);
        props->SetFloatProperty (m_container, Prop_TrackingRangeMinimumMeters_Float, 0.8f);
        props->SetFloatProperty (m_container, Prop_TrackingRangeMaximumMeters_Float, 4.0f);

        m_activated = true;
        return VRInitError_None;
    }

    void Deactivate() override {
        m_activated = false;
        m_deviceId = k_unTrackedDeviceIndexInvalid;
        m_container = k_ulInvalidPropertyContainer;
    }

    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*, char*, uint32_t) override {}

    DriverPose_t GetPose() override {
        DriverPose_t pose{};
        std::lock_guard<std::mutex> lk(m_mutex);
        const bool connected=m_connected.load();
        pose.poseIsValid = connected;
        pose.result = connected ? TrackingResult_Running_OK : TrackingResult_Uninitialized;
        pose.deviceIsConnected = connected;
        pose.qWorldFromDriverRotation = { 1, 0, 0, 0 };
        pose.qDriverFromHeadRotation  = { 1, 0, 0, 0 };
        pose.poseTimeOffset = 0.0;
        pose.shouldApplyHeadModel = false;
        pose.willDriftInYaw = false;

        pose.qRotation = { m_qw, m_qx, m_qy, m_qz };
        pose.vecPosition[0] = m_x;
        pose.vecPosition[1] = m_y;
        pose.vecPosition[2] = m_z;
        return pose;
    }

    void UpdatePose(float x, float y, float z, const vr::HmdQuaternion_t& q, bool connected) {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_x = x; m_y = y; m_z = z;
        m_qw = q.w; m_qx = q.x; m_qy = q.y; m_qz = q.z;
        m_connected = connected;
    }
    void SetConnected(bool connected) {std::lock_guard<std::mutex> lk(m_mutex);m_connected=connected;}

    bool IsActivated() const { return m_activated; }
    uint32_t GetDeviceId() const { return m_deviceId.load(); }

private:
    std::atomic<uint32_t> m_deviceId{k_unTrackedDeviceIndexInvalid};
    PropertyContainerHandle_t m_container = k_ulInvalidPropertyContainer;
    std::atomic<bool> m_activated{false};
    std::atomic<bool> m_connected{false};
    std::mutex m_mutex;
    float m_x = 0.0f, m_y = 1.0f, m_z = -2.0f;
    double m_qw = 0.0, m_qx = 0.0, m_qy = 1.0, m_qz = 0.0; // Facing +Z toward user
};

// Global device instances
static CVRFusionHMD*        g_hmd              = nullptr;
static CVRFusionController* g_ctrlLeft         = nullptr;
static CVRFusionController* g_ctrlRight        = nullptr;
static CVRFusionTracker*    g_trackerWaist     = nullptr;
static CVRFusionTracker*    g_trackerChest     = nullptr;
static CVRFusionTracker*    g_trackerLeftFoot  = nullptr;
static CVRFusionTracker*    g_trackerRightFoot = nullptr;
static CVRFusionTracker*    g_trackerLeftKnee  = nullptr;
static CVRFusionTracker*    g_trackerRightKnee = nullptr;
static CVRFusionTracker*    g_trackerLeftElbow = nullptr;
static CVRFusionTracker*    g_trackerRightElbow= nullptr;
static CVRFusionBaseStation* g_baseStation      = nullptr;

static std::atomic<bool> g_running{false};
static std::atomic<float> g_telemYaw{0.0f};
static std::atomic<float> g_telemPitch{0.0f};
static std::atomic<float> g_telemRoll{0.0f};
static std::atomic<bool>  g_kinectTracking{false};
// Known lifecycle retirement, not a physical unplug prediction. Keep the
// floor and obstacle/depth locks separate; no selector/FBT lock is required.
static void RetireRadarObstacleSample() {
    std::lock_guard<std::mutex> lock(g_obstacleSampleMutex);
    g_nearestObstacleDist=99.0f;g_lastObstacleSampleMs=0;
}
static void RetireRadarSensorSamples() {
    {
        std::lock_guard<std::mutex> lock(g_radarStateMutex);
        g_lastRadarFloorSampleMs=0;
    }
    {
        std::lock_guard<std::mutex> lock(g_obstacleSampleMutex);
        g_nearestObstacleDist=99.0f;g_lastObstacleSampleMs=0;g_lastDepthCoverageMs=0;
        std::fill_n(g_depthCoverage,3,-1);std::fill_n(g_depthCoverage3x3,9,-1);
        g_depthLowEdgeBits=0;g_depthStability.Reset();g_soleReference.Reset();g_depthPair.Reset();g_depthPairRetired.store(true);
    }
}
struct RadarTelemetrySnapshot {
    int floorAgeMs=vrfusion::kUnknownFloorAgeMs;
    float floorDistM=0.0f,floorSideDeg=0.0f;
    float obstacleDist=99.0f;
    int obstacleAgeMs=vrfusion::kUnknownFloorAgeMs;
    int depthCoverageAgeMs=vrfusion::kUnknownFloorAgeMs;
    int depthCoverage[3]={-1,-1,-1};
    int depthCoverage3x3[9]={-1,-1,-1,-1,-1,-1,-1,-1,-1};
    uint8_t depthLowEdgeBits=0;
};
static RadarTelemetrySnapshot ReadRadarTelemetry(uint64_t now) {
    RadarTelemetrySnapshot sample;
    {
        std::lock_guard<std::mutex> lock(g_radarStateMutex);
        if(g_running.load()&&g_kinectSelectedActive.load()&&
            vrfusion::RadarSampleFresh(g_lastRadarFloorSampleMs,now,vrfusion::kMaxFloorAgeMs)) {
            sample.floorAgeMs=vrfusion::FloorSampleAgeMs(g_lastRadarFloorSampleMs,now);
            sample.floorDistM=vrfusion::CameraToFloorMeters(g_radarFloorPlane);
            sample.floorSideDeg=vrfusion::FloorSideTiltDegrees(g_radarFloorPlane);
        }
    }
    {
        std::lock_guard<std::mutex> lock(g_obstacleSampleMutex);
        if(g_running.load()&&g_kinectSelectedActive.load()) {
            if(g_kinectTracking.load()&&sample.floorAgeMs<vrfusion::kMaxFloorAgeMs&&
                vrfusion::RadarSampleFresh(g_lastObstacleSampleMs,now,vrfusion::kMaxFloorAgeMs)) {
                sample.obstacleDist=g_nearestObstacleDist;
                sample.obstacleAgeMs=vrfusion::FloorSampleAgeMs(g_lastObstacleSampleMs,now);
            }
            if(vrfusion::RadarSampleFresh(g_lastDepthCoverageMs,now,vrfusion::kMaxFloorAgeMs)) {
                sample.depthCoverageAgeMs=vrfusion::FloorSampleAgeMs(g_lastDepthCoverageMs,now);
                memcpy(sample.depthCoverage,g_depthCoverage,sizeof(sample.depthCoverage));
                memcpy(sample.depthCoverage3x3,g_depthCoverage3x3,sizeof(sample.depthCoverage3x3));
                sample.depthLowEdgeBits=g_depthLowEdgeBits;
            }
        }
    }
    // A selected retirement may race the separate sample-lock observations.
    // Never return the old sensor/body data after observing that retirement.
    if(!g_running.load()||!g_kinectSelectedActive.load())return {};
    if(!g_kinectTracking.load()) {
        sample.obstacleDist=99.0f;sample.obstacleAgeMs=vrfusion::kUnknownFloorAgeMs;
    }
    return sample;
}
static std::optional<vrfusion::DepthStabilityReport> ReadDepthStability(uint64_t now,std::optional<uint64_t> tilt){
    std::lock_guard<std::mutex> lock(g_obstacleSampleMutex);
    if(!g_running.load()||!g_kinectSelectedActive.load())return {};
    return g_depthStability.Report(now,tilt);
}
// Last completed RunFrame FBT host-call batch, independent of raw Kinect telemetry.
static std::mutex g_fbtSubmissionMutex;
static vrfusion::FbtSubmissionWindow g_fbtSubmission;
static std::atomic<uint64_t> g_fbtSubmissionEpoch{1};
static std::optional<vrfusion::FbtSubmissionReport> ReadFbtSubmission(uint64_t now){
    std::lock_guard<std::mutex> lock(g_fbtSubmissionMutex);
    return g_running.load()?g_fbtSubmission.Read(now):std::nullopt;
}
static std::optional<vrfusion::SoleReferenceReport> ReadSoleReference(const vrfusion::KinectActiveRoute& route,std::optional<uint64_t> tilt,uint64_t now){
    std::lock_guard<std::mutex> lock(g_obstacleSampleMutex);
    if(!g_running.load()||!g_kinectSelectedActive.load()||!g_kinectTracking.load())return {};
    return g_soleReference.Read(route,tilt,now);
}
static std::mutex g_kinectSensorMutex;
static vrfusion::KinectSensorSelector g_kinectSensorSelector;
static vrfusion::KinectRecenterSample g_kinectCenterObservation; // g_kinectSensorMutex
static void RetireKinectCenterObservation(){
    std::lock_guard<std::mutex> lock(g_kinectSensorMutex);
    g_kinectCenterObservation.Retire();
}
static vrfusion::ElbowPreviewLease g_elbowPreview; // g_kinectSensorMutex
static void RetireElbowPreview(){g_torsoLossEpoch.fetch_add(1,std::memory_order_relaxed);std::lock_guard<std::mutex> lock(g_kinectSensorMutex);g_elbowPreview.Retire();}
static std::mutex g_kinectDiagnosticMutex;
static vrfusion::KinectDiagnostic g_kinectDiagnostic;
static vrfusion::KinectSdkPhaseSnapshot g_kinectSdkPhase;
using SdkPhase=vrfusion::KinectSdkPhase;
static void EnterKinectSdkPhase(SdkPhase phase) {
    std::lock_guard<std::mutex> lock(g_kinectDiagnosticMutex);g_kinectSdkPhase.Enter(phase,GetTickCount64());
}
static void CompleteKinectSdkPhase(bool ok) {
    std::lock_guard<std::mutex> lock(g_kinectDiagnosticMutex);g_kinectSdkPhase.Complete(ok,GetTickCount64());
}
static void StopKinectSdkPhase() {
    std::lock_guard<std::mutex> lock(g_kinectDiagnosticMutex);g_kinectSdkPhase.Stopped(GetTickCount64());
}
// Deliberately separate entering/completion mutex acquisitions; the SDK call
// runs without any diagnostic lock. A stuck call remains observable as entering.
template<class Call,class Success>
static auto ObserveKinectSdkCall(SdkPhase phase,Call call,Success success) {
    EnterKinectSdkPhase(phase);const auto result=call();CompleteKinectSdkPhase(success(result));return result;
}
template<class Call>
static void ObserveKinectSdkVoid(SdkPhase phase,Call call) {
    EnterKinectSdkPhase(phase);call();CompleteKinectSdkPhase(true);
}
static void PublishKinectDiagnostic(vrfusion::KinectDiagnostic& value) {
    value.lastPoll=GetTickCount64();
    std::lock_guard<std::mutex> lock(g_kinectDiagnosticMutex);
    g_kinectDiagnostic=value;
}
static std::atomic<bool>  g_kinectMirror{false};
static std::atomic<long>  g_kinectTiltAngle{0};
static std::atomic<bool>  g_kinectSeated{false};
static std::atomic<bool>  g_pendingSeatedChange{false};
// Caller owns the existing selected-sensor action lock. Failure leaves both
// the world origin and the independent phone yaw correction unchanged.
static bool ApplyKinectRecenterLocked(){
    if(!g_running.load()||!g_kinectSelectedActive.load()||!g_kinectTracking.load()||
       g_pendingSeatedChange.load())return false;
    const auto center=g_kinectCenterObservation.Read(g_kinectSensorSelector.ActiveRoute(),
        g_kinectTiltMailbox.StableGeneration(),g_kinectSeated.load(),GetTickCount64());
    if(!center)return false;
    g_kinectCenterZ.store(*center);
    ResetHmdYawCorrection();
    return true;
}
static std::atomic<float> g_kinectHeightOffset{0.0f};
// The profile and capture state are shared by Kinect and the local command thread.
static std::mutex g_fbtMutex;
// Settings operations may block in SteamVR. Serialize writes and profile
// lifecycle transitions separately, always acquire settings before pose.
static std::mutex g_fbtSettingsMutex;
static uint64_t g_fbtProfileRevision=0; // guarded by g_fbtMutex
static bool g_fbtProfileSaving=false;
static vrfusion::FbtProfile g_fbtProfile{};
static vrfusion::FbtOffsets g_fbtOffsets{};
static const char* g_fbtOffsetStatus="idle";
static uint64_t g_fbtOffsetRevision=0;
struct FbtDiagnosticSample {
    uint64_t time=0;
    unsigned joints=0, segments=0, frames=0, applied=0, targets=0;
    bool swapped=false, mirror=false;
    std::array<vrfusion::FbtPoint3,8> positions{};
};
static FbtDiagnosticSample g_fbtDiagnostic{};
static bool SaveFbtOffsets(const vrfusion::FbtOffsets& offsets) {
    std::lock_guard<std::mutex> settings(g_fbtSettingsMutex);
    EVRSettingsError error=VRSettingsError_None;
    VRSettings()->SetString("driver_vrfusion","fbt_offsets_cm_v1",vrfusion::FormatFbtOffsets(offsets).c_str(),&error);
    std::lock_guard<std::mutex> lock(g_fbtMutex);
    if(error!=VRSettingsError_None) {g_fbtOffsetStatus="save_error";return false;}
    g_fbtOffsets=offsets; ++g_fbtOffsetRevision; g_fbtDiagnostic={}; g_fbtOffsetStatus="saved";
    return true;
}
static bool FbtDiagnosticFresh(uint64_t now) { return KinectObservationFresh(g_fbtDiagnostic.time,now,150); }
static vrfusion::FbtAuto g_fbtAuto;
static vrfusion::FbtFreeze g_fbtFreeze;
static std::atomic<bool> g_fbtFreezeActive{false};
static void SyncFbtFreezeActiveLocked() {
    g_fbtFreezeActive.store(g_fbtFreeze.status == vrfusion::FbtFreezeStatus::Frozen, std::memory_order_release);
}
// Never reset this sequence on Release or a provider restart in this process.
static vrfusion::FbtCaptureSequence g_fbtCaptureSequence;
static vrfusion::FbtCaptureSequence g_fbtAutoCaptureSequence;

// Caller owns g_kinectSensorMutex. Whenever both are needed take selector
// before FBT. Do not retain either over frame acquisition or packet I/O.
static vrfusion::KinectActiveRoute CurrentFbtRouteLocked() {
    if(!g_running.load()||!g_kinectSelectedActive.load())return {};
    return g_kinectSensorSelector.ActiveRoute();
}
static uint64_t PendingFbtGeneration() {
    std::lock_guard<std::mutex> sensorLock(g_kinectSensorMutex);
    std::lock_guard<std::mutex> freezeLock(g_fbtMutex);
    return g_fbtFreeze.CaptureGeneration(CurrentFbtRouteLocked());
}
static uint64_t PendingFbtAutoGeneration() {
    std::lock_guard<std::mutex> sensorLock(g_kinectSensorMutex);
    std::lock_guard<std::mutex> freezeLock(g_fbtMutex);
    return g_fbtAuto.CaptureGeneration(CurrentFbtRouteLocked());
}
// Caller owns selector then FBT; profile settings are not touched here.
static bool AcceptFbtAutoFrameLocked(uint64_t generation,uint64_t sampleTime,bool valid,
        const vrfusion::FbtLengths& lengths,vrfusion::FbtProfile& candidate,
        const vrfusion::FbtAutoPose& physical,const vrfusion::FbtAvatarPose* pose) {
    return g_fbtAuto.ObserveOwned(CurrentFbtRouteLocked(),generation,sampleTime,GetTickCount64(),valid,lengths,candidate,physical,pose);
}
static void InvalidateFbtProfileWriteLocked();
// Caller owns selector and FBT (and settings for a user start command).
static const char* BeginFbtAutoLocked(const vrfusion::FbtAvatarTargets* target=nullptr) {
    const auto owner=CurrentFbtRouteLocked();
    if(!owner.slot)return "ERROR:kinect-not-selected";
    const auto serial=g_fbtAutoCaptureSequence.Next();
    if(!serial)return "ERROR:capture-generation-exhausted";
    InvalidateFbtProfileWriteLocked();
    const auto now=GetTickCount64();
    if(target)g_fbtAuto.BeginAvatar(now,*target,owner,serial);
    else g_fbtAuto.Begin(now,owner,serial);
    return "OK";
}
static void RetireFbtAutoLocked() {
    if(g_fbtAuto.status==vrfusion::FbtStatus::Sampling||g_fbtProfileSaving) {
        InvalidateFbtProfileWriteLocked();g_fbtAuto={};
    }
}
static bool AcceptFbtFrame(uint64_t generation,const vrfusion::FbtFreezeFrame* frame=nullptr,
                           uint64_t sampleTime=0,bool valid=false) {
    std::lock_guard<std::mutex> sensorLock(g_kinectSensorMutex);
    std::lock_guard<std::mutex> freezeLock(g_fbtMutex);
    g_fbtFreeze.Tick(GetTickCount64());
    const bool accept=g_fbtFreeze.AcceptsFrame(CurrentFbtRouteLocked(),generation);
    if(accept&&frame)g_fbtFreeze.Observe(sampleTime,valid,*frame);
    SyncFbtFreezeActiveLocked();
    return accept;
}
static void StopFbtProvider() {
    std::lock_guard<std::mutex> sensorLock(g_kinectSensorMutex);
    std::lock_guard<std::mutex> freezeLock(g_fbtMutex);
    g_running=false;
    g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();RetireFbtAutoLocked();
}

static std::string DesktopV2Reply(const vrfusion::DriverCommandDispatch& dispatch,bool local) {
    using Kind=vrfusion::DriverCommandKind;
    const bool lock=dispatch.Is(Kind::FBT_FREEZE_DESKTOP_V2);
    if(!local||(!lock&&!dispatch.Is(Kind::GET_FBT_DESKTOP_V2)))return {};
    const auto& request=dispatch.desktop;
    auto route=request.route;
    uint64_t generation=request.generation,frozenAt=request.frozenAt,left=0;
    const char* result="UNAVAILABLE";
    {
        std::lock_guard<std::mutex> sensorLock(g_kinectSensorMutex);
        std::lock_guard<std::mutex> freezeLock(g_fbtMutex);
        const auto active=CurrentFbtRouteLocked();
        const uint64_t now=GetTickCount64();
        auto& freeze=g_fbtFreeze;
        freeze.Tick(now);
        SyncFbtFreezeActiveLocked();
        if(freeze.OwnedBy(active)&&freeze.DesktopAvailable()&&freeze.frozenAt&&
           now>=freeze.frozenAt&&freeze.LeftMs(now)>0) {
            if(!lock) {
                route=active;generation=freeze.generation;frozenAt=freeze.frozenAt;
                left=freeze.LeftMs(now);
                result=freeze.desktopLocked?"LOCKED":"READY";
            } else if(!(route==active)||generation!=freeze.generation||
                      frozenAt!=freeze.frozenAt||freeze.desktopLocked) {
                result="STALE";
            } else if(freeze.LockDesktop(now)) {
                result="OK";
            }
        }
    }
    std::string reply=lock?"FBT_DESKTOP_ACK_V2:":"FBT_DESKTOP_V2:";
    reply.append(request.nonce.data(),request.nonce.size());
    if(lock||left) {
        reply+=',';reply.append(route.epoch.data(),route.epoch.size());
        reply+=","+std::to_string(route.slot)+","+std::to_string(generation)+","+std::to_string(frozenAt);
        if(!lock)reply+=","+std::to_string(left);
    }
    reply+=',';reply+=result;
    return reply;
}

static std::string FbtPreviewV2Reply(std::string_view args,bool local) {
    if(!local)return "ERROR:local-only";
    vrfusion::FbtPreviewRequestV2 request{};
    if(!vrfusion::ParseFbtPreviewRequestV2(args,request))return "ERROR:invalid-preview-v2";
    // Selector before FBT, no lock retained over sendto.
    std::lock_guard<std::mutex> sensorLock(g_kinectSensorMutex);
    std::lock_guard<std::mutex> freezeLock(g_fbtMutex);
    const auto active=CurrentFbtRouteLocked();const auto now=GetTickCount64();
    vrfusion::FbtPreviewDeltas deltas{};const auto& p=request.preview;
    if(g_fbtProfileSaving||g_fbtProfile!=p.saved||g_fbtOffsets!=p.savedOffsets||
        !vrfusion::CompareFbtFrozenV2(g_fbtFreeze,active,now,request,deltas))return "ERROR:stale-preview-v2";
    std::string reply="FBT_PREVIEW_V2:"+std::string(active.epoch.data(),active.epoch.size())+","+std::to_string(active.slot)+","+std::to_string(p.nonce)+","+std::to_string(p.id);
    for(const auto& row:deltas)reply+=","+std::to_string(row.mm)+","+std::to_string(row.angleTenths);
    return reply;
}

static bool TryFrozenFbtPose(size_t index,vr::DriverPose_t& pose) {
    if(!g_running.load(std::memory_order_relaxed)||!g_fbtFreezeActive.load(std::memory_order_acquire)) return false;
    std::lock_guard<std::mutex> lock(g_fbtMutex);
    g_fbtFreeze.Tick(GetTickCount64());
    SyncFbtFreezeActiveLocked();
    vrfusion::FbtFrozenPose resolved{};
    if(!g_fbtFreeze.Resolve(index,g_fbtProfile,g_fbtOffsets,resolved)) return false;
    pose.poseIsValid=true;pose.result=TrackingResult_Running_OK;
    pose.vecPosition[0]=resolved.position.x;pose.vecPosition[1]=resolved.position.y;pose.vecPosition[2]=resolved.position.z;
    pose.qRotation={resolved.orientation.w,resolved.orientation.x,resolved.orientation.y,resolved.orientation.z};
    for(size_t i=0;i<3;i++){pose.vecVelocity[i]=0;pose.vecAngularVelocity[i]=0;}
    return true;
}
static bool TryFrozenDesktopPose(size_t index,vr::DriverPose_t& pose) {
    if(!g_running.load(std::memory_order_relaxed)||!g_fbtFreezeActive.load(std::memory_order_acquire)) return false;
    std::lock_guard<std::mutex> lock(g_fbtMutex);
    g_fbtFreeze.Tick(GetTickCount64());
    SyncFbtFreezeActiveLocked();
    vrfusion::FbtFrozenPose resolved{};
    if(!g_fbtFreeze.ResolveDesktop(index,resolved))return false;
    pose={};pose.deviceIsConnected=true;pose.poseIsValid=true;pose.result=TrackingResult_Running_OK;
    pose.qWorldFromDriverRotation={1,0,0,0};pose.qDriverFromHeadRotation={1,0,0,0};
    pose.vecPosition[0]=resolved.position.x;pose.vecPosition[1]=resolved.position.y;pose.vecPosition[2]=resolved.position.z;
    pose.qRotation={resolved.orientation.w,resolved.orientation.x,resolved.orientation.y,resolved.orientation.z};
    return true;
}
// Caller holds the pose mutex. Only a genuine accepted transition
// invalidates a candidate (not malformed commands or telemetry queries).
static void InvalidateFbtProfileWriteLocked() {
    ++g_fbtProfileRevision;
    g_fbtProfileSaving=false;
}
static uint64_t BeginFbtProfileWriteLocked() {
    g_fbtProfileSaving=true;
    return g_fbtProfileRevision;
}
// Caller holds the settings mutex, not the pose mutex. The previous working
// profile remains visible until SteamVR reports a successful settings write.
static bool WriteFbtProfileWithSettingsLock(const vrfusion::FbtProfile& profile) {
    EVRSettingsError error=VRSettingsError_None;
    VRSettings()->SetString("driver_vrfusion","fbt_profile_v1",vrfusion::FormatFbtProfile(profile).c_str(),&error);
    std::lock_guard<std::mutex> lock(g_fbtMutex);
    g_fbtProfileSaving=false;
    if(error!=VRSettingsError_None){g_fbtAuto.status=vrfusion::FbtStatus::SaveError;return false;}
    g_fbtProfile=profile;
    return true;
}
static bool SaveFbtAutoCandidate(const vrfusion::FbtProfile& profile,uint64_t revision,uint64_t generation) {
    std::lock_guard<std::mutex> settings(g_fbtSettingsMutex);
    {
        std::lock_guard<std::mutex> lock(g_fbtMutex);
        if(!g_running.load()||!g_kinectSelectedActive.load()||!g_fbtProfileSaving ||
            revision!=g_fbtProfileRevision||!generation||generation!=g_fbtAuto.generation)return false;
    }
    // A later profile command must either invalidate before the gate above
    // or wait to become the next writer. A stop/retirement before this gate
    // rejects the candidate; an already-entered SDK write cannot be recalled.
    return WriteFbtProfileWithSettingsLock(profile);
}
static void LoadFbtProfile() {
    std::lock_guard<std::mutex> settings(g_fbtSettingsMutex);
    char value[128]{}, offsets[192]{};
    EVRSettingsError error=VRSettingsError_None, offsetError=VRSettingsError_None;
    VRSettings()->GetString("driver_vrfusion","fbt_profile_v1",value,sizeof(value),&error);
    VRSettings()->GetString("driver_vrfusion","fbt_offsets_cm_v1",offsets,sizeof(offsets),&offsetError);
    std::lock_guard<std::mutex> lock(g_fbtMutex);
    InvalidateFbtProfileWriteLocked();
    g_fbtProfile={};
    if(error==VRSettingsError_None)vrfusion::ParseFbtProfile(value,g_fbtProfile);
    g_fbtAuto={};g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();
    g_fbtOffsets={};g_fbtDiagnostic={};g_fbtOffsetStatus="idle";++g_fbtOffsetRevision;
    if(offsetError==VRSettingsError_None && !vrfusion::ParseFbtOffsets(offsets,g_fbtOffsets))g_fbtOffsetStatus="invalid_saved";
}
static std::atomic<bool>  g_kinectAutoTilt{true};
static void LoadOptionalGuardSettings() {
    auto readBool = [](const char* key) {
        EVRSettingsError err = VRSettingsError_None;
        const bool v = VRSettings()->GetBool("driver_vrfusion", key, &err);
        return (err == VRSettingsError_None) && v;
    };
    g_optInLatencyAlign.store(readBool("opt_in_latency_align_v1"), std::memory_order_relaxed);
    g_optInChestPitchGuard.store(readBool("opt_in_chest_pitch_guard_v1"), std::memory_order_relaxed);
    g_optInCoupledHandsGuard.store(readBool("opt_in_coupled_hands_guard_v1"), std::memory_order_relaxed);
    g_optInTorsoCollisionGuard.store(readBool("opt_in_torso_collision_guard_v1"), std::memory_order_relaxed);
    g_optInThreadPriority.store(readBool("opt_in_thread_priority_v1"), std::memory_order_relaxed);
    g_optInChairSitGuard.store(readBool("opt_in_chair_sit_guard_v1"), std::memory_order_relaxed);
    g_optInRadarHaptic.store(readBool("opt_in_radar_haptic_v1"), std::memory_order_relaxed);
    g_optInFootLock.store(readBool("opt_in_foot_lock_v1"), std::memory_order_relaxed);
    g_optInThrowVelocity.store(readBool("opt_in_throw_velocity_history_v1"), std::memory_order_relaxed);
    g_optInTorsoConfidence.store(readBool("opt_in_torso_confidence_v1"), std::memory_order_relaxed);
}
static HANDLE             g_hKinectSkelEvent = nullptr;

// ════════════════════════════════════════════════════════════════════
//  UDP receiver thread — phone → PC (Port 9550)
// ════════════════════════════════════════════════════════════════════
// Serialize acceptance and externally visible telemetry with lease changes.
// No operation on an old lease can publish after a newer bind returns.
static std::mutex g_imuSessionMutex;
static vrfusion::ImuSession g_imuSession;
static void ResetPhoneImuSessionLocked(uint64_t now) {
    g_lastImuPacketTime.store(0);
    // A selected phone's optical/camera settings must never affect its successor.
    // The launcher restores the new phone's validated preferences after binding.
    g_viewportIpdShift.store(0);
    SetKinectCameraMode(0);
    { std::lock_guard<std::mutex> lock(g_phoneIpMutex); g_phoneSenderIp.clear(); g_phoneIpResetGen.fetch_add(1); }
    g_telemYaw=0; g_telemPitch=0; g_telemRoll=0;
    if(g_hmd) {
        g_hmd->ResetPhoneImu();
        g_hmd->RefreshPhonePresence(now);
        if(g_hmd->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_hmd->GetDeviceId(),g_hmd->GetPose(),sizeof(DriverPose_t));
    }
}
static void ExpirePhoneImuSessionLocked(uint64_t now) {
    if(g_imuSession.Expire(now)) ResetPhoneImuSessionLocked(now);
}
static bool AuthorizePhoneCommandLocked(uint32_t source, bool local, uint64_t now) {
    ExpirePhoneImuSessionLocked(now);
    if (!local && !g_imuSession.Allows(source, now)) {
        ++g_imuSession.cmdRejected;
        return false;
    }
    return true;
}

// Expiry resets these settings on the UDP worker. Keep the authorization
// and display mutation in the same lease critical section; send the ACK later.
static std::string HandleDisplayCommand(const vrfusion::DisplayCommand& display, uint32_t source, bool local) {
    std::lock_guard<std::mutex> sessionLock(g_imuSessionMutex);
    if (!AuthorizePhoneCommandLocked(source, local, GetTickCount64())) return "ERROR:imu-session-not-selected";
    if (!display.valid) return "ERROR:invalid-display-setting";
    if (display.kind == vrfusion::DisplayCommandKind::Shift) {
        g_viewportIpdShift.store(display.value);
        return "OK:IPD_SHIFT="+std::to_string(display.value);
    }
    if (display.kind == vrfusion::DisplayCommandKind::Query) {
        const auto camera=GetKinectCameraSnapshot();
        return vrfusion::FormatDisplayControls(g_viewportIpdShift.load(), camera.mode, camera.frameAgeMs>=0);
    }
    int applied=0;
    if (RequestKinectCameraMode(display.kind == vrfusion::DisplayCommandKind::ToggleCamera ? -1 : display.value, applied))
        return "OK:CAM_MODE="+std::to_string(applied);
    return "ERROR:camera-unavailable";
}

static void UdpReceiverThread() {
    SOCKET sock = socket(AF_INET, SOCK_DGRAM, 0);
    if (sock == INVALID_SOCKET) return;
    int optval = 1;
    setsockopt(sock, SOL_SOCKET, SO_REUSEADDR, (char*)&optval, sizeof(optval));

    sockaddr_in addr{};
    addr.sin_family      = AF_INET;
    addr.sin_addr.s_addr = INADDR_ANY;
    addr.sin_port        = htons(IMU_PORT);
    DWORD timeout = 200;
    if (bind(sock, (sockaddr*)&addr, sizeof(addr)) == SOCKET_ERROR ||
        setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, (char*)&timeout, sizeof(timeout)) == SOCKET_ERROR) {
        closesocket(sock);
        return;
    }

    char buf[256];
    sockaddr_in fromAddr{};
    ULONG lastIpNet = 0;
    uint64_t lastIpResetGen = g_phoneIpResetGen.load();
    while (g_running) {
        int fromLen = sizeof(fromAddr);
        const int bytes = recvfrom(sock, buf, sizeof(buf), 0, (sockaddr*)&fromAddr, &fromLen);
        if (!g_hmd) continue;
        const uint64_t receivedMs = GetTickCount64();
        std::lock_guard<std::mutex> sessionLock(g_imuSessionMutex);
        ExpirePhoneImuSessionLocked(GetTickCount64());
        vrfusion::ImuSample sample;
        const uint64_t peer = (uint64_t(fromAddr.sin_addr.s_addr) << 16) | fromAddr.sin_port;
        const bool accepted = bytes == vrfusion::kKvriBytes &&
            g_imuSession.Allows(ntohl(fromAddr.sin_addr.s_addr),receivedMs) &&
            g_hmd->ReceiveImu(buf, bytes, peer, receivedMs, sample);
        g_hmd->RefreshPhonePresence(GetTickCount64()); // Also expire presence when the phone stops sending.
        if (!accepted) { if(bytes>0) ++g_imuSession.rejected; continue; }
        ++g_imuSession.accepted;

        const uint64_t curResetGen = g_phoneIpResetGen.load();
        if (curResetGen != lastIpResetGen || fromAddr.sin_addr.s_addr != lastIpNet) {
            char ipStr[64] = {0};
            inet_ntop(AF_INET, &fromAddr.sin_addr, ipStr, sizeof(ipStr));
            if (ipStr[0] != '\0') {
                std::lock_guard<std::mutex> lock(g_phoneIpMutex);
                g_phoneSenderIp = ipStr;
            }
            lastIpNet = fromAddr.sin_addr.s_addr;
            lastIpResetGen = curResetGen;
        }
        g_lastImuPacketTime.store(receivedMs); // legacy radar/STAT liveness, never the pose's clock
        if (g_hmd->IsActivated()) {
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_hmd->GetDeviceId(), g_hmd->GetPose(), sizeof(DriverPose_t));
        }

        const auto display = vrfusion::GetImuDisplayAngles(sample);
        g_telemYaw = display.yaw;
        g_telemPitch = display.pitch;
        g_telemRoll = display.roll;
    }

    closesocket(sock);
}

// ════════════════════════════════════════════════════════════════════
//  Isolated SEH Helpers for Kinect Hardware Protection
// ════════════════════════════════════════════════════════════════════
static bool SafeSetElevation(INuiSensor* s, LONG angle) {
    if (!s) return false;
    __try {
        return SUCCEEDED(s->NuiCameraElevationSetAngle(angle));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

static bool SafeGetElevation(INuiSensor* s, LONG* pAngle) {
    if (!s || !pAngle) return false;
    __try {
        return SUCCEEDED(s->NuiCameraElevationGetAngle(pAngle));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

static bool SafeGetAccelerometer(INuiSensor* s, Vector4* pReading) {
    if (!s || !pReading) return false;
    __try {
        return SUCCEEDED(s->NuiAccelerometerGetCurrentReading(pReading));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

static bool SafeEnableSkeleton(INuiSensor* s, HANDLE hEvent, DWORD flags) {
    if (!s || !hEvent) return false;
    __try {
        return SUCCEEDED(s->NuiSkeletonTrackingEnable(hEvent, flags));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

static bool SafeGetSkeletonFrame(INuiSensor* s, DWORD ms, NUI_SKELETON_FRAME* pFrame) {
    if (!s || !pFrame) return false;
    __try {
        return SUCCEEDED(s->NuiSkeletonGetNextFrame(ms, pFrame));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

static bool SafeSmoothSkeleton(INuiSensor* s, NUI_SKELETON_FRAME* pFrame, float sm) {
    if (!s || !pFrame || sm <= 0.0f) return false;
    NUI_TRANSFORM_SMOOTH_PARAMETERS sp{};
    sp.fSmoothing = sm;
    sp.fCorrection = 0.35f + (1.0f - sm) * 0.45f;
    sp.fPrediction = 0.25f * (1.0f - sm * 0.5f);
    sp.fJitterRadius = 0.02f + sm * 0.08f;
    sp.fMaxDeviationRadius = 0.03f + sm * 0.07f;
    __try {
        return SUCCEEDED(s->NuiTransformSmooth(pFrame, &sp));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

static bool SafeGetImageFrame(INuiSensor* s, HANDLE hStream, NUI_IMAGE_FRAME* pFrame) {
    if (!s || hStream == INVALID_HANDLE_VALUE || !pFrame) return false;
    __try {
        return SUCCEEDED(s->NuiImageStreamGetNextFrame(hStream, 0, pFrame));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

static void SafeReleaseImageFrame(INuiSensor* s, HANDLE hStream, NUI_IMAGE_FRAME* pFrame) {
    if (!s || hStream == INVALID_HANDLE_VALUE || !pFrame) return;
    __try {
        s->NuiImageStreamReleaseFrame(hStream, pFrame);
    } __except (EXCEPTION_EXECUTE_HANDLER) {}
}

// ════════════════════════════════════════════════════════════════════
//  Dedicated Kinect Elevation Thread (Isolated Hardware Task)
//  Matches Microsoft Developer Toolkit NuiTiltAngleViewer architecture
//  Prevents PC reboots, USB controller stalls and power supply trips
// ════════════════════════════════════════════════════════════════════
static void KinectElevationThread(INuiSensor* sensor,const std::atomic<bool>& sensorRunning) {
    if (!sensor) return;
    // Thread creation may precede the final readiness observation, but no
    // hardware read/move is allowed until the selected owner is published.
    while(g_running && sensorRunning.load() && !g_kinectSelectedActive.load())Sleep(10);
    if(!g_running||!sensorRunning.load()||!g_kinectSelectedActive.load())return;

    LONG initialAngle = 0;
    if (SafeGetElevation(sensor, &initialAngle)) {
        g_kinectTiltAngle.store(initialAngle);
    }
    Vector4 initAcc{};
    if (SafeGetAccelerometer(sensor, &initAcc)) {
        g_kinectAccX = initAcc.x;
        g_kinectAccY = initAcc.y;
        g_kinectAccZ = initAcc.z;
        g_kinectPitch = atan2(initAcc.z, -initAcc.y) * 57.29578f;
        g_kinectRoll = atan2(initAcc.x, sqrt(initAcc.y * initAcc.y + initAcc.z * initAcc.z)) * 57.29578f;
    }

    auto lastAccCheck = std::chrono::steady_clock::now();

    while (g_running && sensorRunning.load()) {
        const auto requested = g_kinectTiltMailbox.Claim();
        long target = requested.target;
        long current = g_kinectTiltAngle.load();

        if (g_running && sensorRunning.load() && target != -999 && g_kinectTiltMailbox.BeginDispatch(requested)) {
            if (target < -27L) target = -27L;
            if (target > 27L) target = 27L;

            if (target != current) {
                // Direct smooth motion to target angle in one single sweep
                RecordKinectTiltCommandResult(g_kinectTiltAngle, target, SafeSetElevation(sensor, target));

                // Wait for hardware motor rotation to finish and electrical current to settle
                long diff = std::abs(target - current);
                int waitMs = 700 + (int)(diff * 80);
                int chunks = waitMs / 100;
                for (int i = 0; i < chunks && g_running && sensorRunning.load(); i++) {
                    std::this_thread::sleep_for(std::chrono::milliseconds(100));
                }

                LONG phys = 0;
                if (g_running && sensorRunning.load() && SafeGetElevation(sensor, &phys)) {
                    g_kinectTiltAngle.store(phys);
                }
            }
            g_kinectTiltMailbox.Complete(requested);
            lastAccCheck = std::chrono::steady_clock::now();
        } else {
            // Idle state: read accelerometer and angle at most once every 5 seconds
            auto now = std::chrono::steady_clock::now();
            auto elapsedSec = std::chrono::duration_cast<std::chrono::seconds>(now - lastAccCheck).count();
            if (elapsedSec >= 5) {
                lastAccCheck = now;
                Vector4 acc{};
                if (SafeGetAccelerometer(sensor, &acc)) {
                    g_kinectAccX = acc.x;
                    g_kinectAccY = acc.y;
                    g_kinectAccZ = acc.z;
                    g_kinectPitch = atan2(acc.z, -acc.y) * 57.29578f;
                    g_kinectRoll = atan2(acc.x, sqrt(acc.y * acc.y + acc.z * acc.z)) * 57.29578f;
                }
                LONG phys = 0;
                const auto idle=g_kinectTiltMailbox.Claim();
                if (idle.target == -999 && SafeGetElevation(sensor, &phys)) {
                    g_kinectTiltMailbox.PublishIdleAngle(idle,g_kinectTiltAngle,phys);
                }
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
        }
    }
}

// ════════════════════════════════════════════════════════════════════
//  Kinect 360 Full Body Tracking & Camera Stream Thread
// ════════════════════════════════════════════════════════════════════
// Kinect SDK owns the borrowed connection ID. Copy its bounded BSTR contents
// immediately; never expose or store it outside this acquisition lifetime.
static bool CopyKinectConnectionId(INuiSensor* sensor,wchar_t* out) {
    if(!sensor||!out)return false;
    __try {
        const BSTR id=sensor->NuiDeviceConnectionId();
        const UINT size=id?SysStringLen(id):0;
        if(!size||size>vrfusion::kMaxKinectConnectionId)return false;
        for(UINT i=0;i<size;++i){if(!id[i])return false;out[i]=id[i];}
        out[size]=0;return true;
    } __except(EXCEPTION_EXECUTE_HANDLER) {return false;}
}
static constexpr vrfusion::KinectSensorReason ClassifyKinectStatus(HRESULT hr) {
    using Reason=vrfusion::KinectSensorReason;
    switch(hr) {
    case S_NUI_INITIALIZING:return Reason::Initializing;
    case E_NUI_INSUFFICIENTBANDWIDTH:return Reason::Bandwidth;
    case E_NUI_NOTCONNECTED:return Reason::NotConnected;
    case E_NUI_NOTREADY:return Reason::NotReady;
    case E_NUI_NOTPOWERED:return Reason::NotPowered;
    case E_NUI_DEVICE_IN_USE:case E_NUI_SKELETAL_ENGINE_BUSY:return Reason::InUse;
    case E_NUI_NOTGENUINE:return Reason::NotGenuine;
    case E_NUI_NOTSUPPORTED:return Reason::NotSupported;
    default:return Reason::Unknown;
    }
}
static vrfusion::KinectInventory EnumerateKinectSensors() {
    using namespace vrfusion;
    KinectInventory next;
    int count=0;
    if(FAILED(ObserveKinectSdkCall(SdkPhase::InventoryCount,[&]{return NuiGetSensorCount(&count);},
        [&](HRESULT hr){return SUCCEEDED(hr)&&count>=0&&count<=static_cast<int>(kMaxKinectSensors);}))||
        count<0||count>static_cast<int>(kMaxKinectSensors))return {};
    next.count=static_cast<size_t>(count);
    for(int i=0;i<count;++i) {
        INuiSensor* metadata=nullptr;
        const HRESULT created=ObserveKinectSdkCall(SdkPhase::InventoryCreate,[&]{return NuiCreateSensorByIndex(i,&metadata);},
            [&](HRESULT hr){return SUCCEEDED(hr)&&metadata;});
        if(FAILED(created)||!metadata){if(metadata)ObserveKinectSdkVoid(SdkPhase::InventoryRelease,[&]{metadata->Release();});return {};}
        wchar_t id[kMaxKinectConnectionId+1]{};
        const bool valid=ObserveKinectSdkCall(SdkPhase::InventoryId,[&]{return CopyKinectConnectionId(metadata,id);},[](bool ok){return ok;});
        const HRESULT status=valid?ObserveKinectSdkCall(SdkPhase::InventoryStatus,[&]{return metadata->NuiStatus();},[](HRESULT hr){return hr==S_OK;}):E_FAIL;
        ObserveKinectSdkVoid(SdkPhase::InventoryRelease,[&]{metadata->Release();}); // metadata only, never Initialize
        if(!valid)return {};
        next.entries[static_cast<size_t>(i)]={id,status==S_OK,ClassifyKinectStatus(status)};
    }
    // Reject a changed count during enumeration instead of treating a partial
    // observation as a trustworthy singleton.
    int finalCount=0;
    if(FAILED(ObserveKinectSdkCall(SdkPhase::InventoryFinalCount,[&]{return NuiGetSensorCount(&finalCount);},
        [&](HRESULT hr){return SUCCEEDED(hr)&&finalCount==count;}))||finalCount!=count)return {};
    next.complete=true;return NormalizeKinectInventory(std::move(next));
}
static std::string NewOpaqueDriverEpoch() {
    GUID guid{};if(FAILED(CoCreateGuid(&guid)))return {};
    const auto* bytes=reinterpret_cast<const unsigned char*>(&guid);
    static constexpr char hex[]="0123456789abcdef";
    std::string epoch;epoch.reserve(32);
    for(size_t i=0;i<sizeof(guid);++i){epoch+=hex[bytes[i]>>4];epoch+=hex[bytes[i]&15];}
    return epoch;
}
struct KinectSdkOpenApi {
    using Handle=INuiSensor*;
    DWORD flags=NUI_INITIALIZE_FLAG_USES_SKELETON|NUI_INITIALIZE_FLAG_USES_COLOR|NUI_INITIALIZE_FLAG_USES_DEPTH_AND_PLAYER_INDEX;
    HRESULT lastStatus=E_FAIL;
    SdkPhase idPhase=SdkPhase::SelectedId,statusPhase=SdkPhase::SelectedStatus;
    Handle OpenById(const std::wstring& chosen) {
        Handle sensor=nullptr;
        if(FAILED(ObserveKinectSdkCall(SdkPhase::OpenById,[&]{return NuiCreateSensorById(chosen.c_str(),&sensor);},
            [&](HRESULT hr){return SUCCEEDED(hr)&&sensor;}))){if(sensor)Release(sensor);return nullptr;}
        return sensor;
    }
    bool MatchesReady(Handle sensor,const std::wstring& chosen) {
        wchar_t id[vrfusion::kMaxKinectConnectionId+1]{};
        lastStatus=E_FAIL;
        if(!ObserveKinectSdkCall(idPhase,[&]{return CopyKinectConnectionId(sensor,id)&&chosen==id;},[](bool ok){return ok;}))return false;
        lastStatus=ObserveKinectSdkCall(statusPhase,[&]{return sensor->NuiStatus();},[](HRESULT hr){return hr==S_OK;});return lastStatus==S_OK;
    }
    bool Initialize(Handle sensor) {
        if(SUCCEEDED(ObserveKinectSdkCall(SdkPhase::InitializeFull,[&]{return sensor->NuiInitialize(flags);},[](HRESULT hr){return SUCCEEDED(hr);})))return true;
        flags=NUI_INITIALIZE_FLAG_USES_SKELETON; // existing fallback, same verified sensor only
        return SUCCEEDED(ObserveKinectSdkCall(SdkPhase::InitializeSkeleton,[&]{return sensor->NuiInitialize(flags);},[](HRESULT hr){return SUCCEEDED(hr);}));
    }
    void Shutdown(Handle sensor){ObserveKinectSdkVoid(SdkPhase::Shutdown,[&]{sensor->NuiShutdown();});}
    void Release(Handle sensor){ObserveKinectSdkVoid(SdkPhase::Release,[&]{sensor->Release();});}
};
static bool ComputeAutoTiltMidAngleDeg(
    bool seated,
    bool headTracked, float headY, float headZ,
    bool lfootTracked, float lfootY,
    bool rfootTracked, float rfootY,
    bool lkneeTracked, float lkneeY,
    bool rkneeTracked, float rkneeY,
    bool hipTracked, float hipY,
    float& outMidAngleDeg) {
    if (seated || !headTracked || !std::isfinite(headY) || !std::isfinite(headZ)) return false;
    if (headZ < 0.8f || headZ > 4.8f) return false;
    float footY = 0.0f;
    const bool lfOk = lfootTracked && std::isfinite(lfootY);
    const bool rfOk = rfootTracked && std::isfinite(rfootY);
    const bool lkOk = lkneeTracked && std::isfinite(lkneeY);
    const bool rkOk = rkneeTracked && std::isfinite(rkneeY);
    if (lfOk || rfOk) {
        footY = (lfOk && rfOk) ? (std::min)(lfootY, rfootY) : (lfOk ? lfootY : rfootY);
    } else if (lkOk || rkOk) {
        const float lowestKneeY = (lkOk && rkOk) ? (std::min)(lkneeY, rkneeY) : (lkOk ? lkneeY : rkneeY);
        footY = lowestKneeY - 0.45f;
    } else if (hipTracked && std::isfinite(hipY)) {
        footY = hipY - 0.85f;
    } else {
        return false;
    }
    const float midY = (headY + footY) * 0.5f;
    const float angleDeg = std::atan2(midY, headZ) * 57.29578f;
    if (!std::isfinite(angleDeg)) return false;
    outMidAngleDeg = angleDeg;
    return true;
}
static void SynthesizeFallbackPelvF(
    bool hasValidPelvF, const float prevPelvF[3],
    float hmdUnitX, float hmdUnitZ,
    float& outFx, float& outFy, float& outFz) {
    if (!hasValidPelvF) {
        const float hLen = std::hypot(hmdUnitX, hmdUnitZ);
        if (std::isfinite(hLen) && hLen > 1e-4f) {
            outFx = hmdUnitX / hLen; outFy = 0.0f; outFz = hmdUnitZ / hLen;
        } else {
            outFx = 0.0f; outFy = 0.0f; outFz = -1.0f;
        }
        return;
    }
    outFx = prevPelvF[0] * 0.7f + hmdUnitX * 0.3f;
    outFy = prevPelvF[1] * 0.7f;
    outFz = prevPelvF[2] * 0.7f + hmdUnitZ * 0.3f;
    const float pLen = std::sqrt(outFx * outFx + outFy * outFy + outFz * outFz);
    if (std::isfinite(pLen) && pLen > 1e-4f) {
        outFx /= pLen; outFy /= pLen; outFz /= pLen;
    } else {
        outFx = 0.0f; outFy = 0.0f; outFz = -1.0f;
    }
}
// End pure tracking helpers.
static void KinectThread() {
    vrfusion::KinectDiagnostic skeletonDiag;
    skeletonDiag.init=vrfusion::KinectInit::Starting;PublishKinectDiagnostic(skeletonDiag);
    // Only the Kinect worker touches the SDK inventory/acquisition APIs.
    // UDP commands queue an opaque snapshot slot; the worker reobserves
    // the complete inventory before committing its exact private ID.
    std::wstring chosen;
    while(g_running) {
        vrfusion::KinectSensorSelector::InventoryObservation begun;
        {
            std::lock_guard<std::mutex> lock(g_kinectSensorMutex);
            begun=g_kinectSensorSelector.BeginInventoryObservation();
        }
        auto next=EnumerateKinectSensors();
        {
            std::lock_guard<std::mutex> lock(g_kinectSensorMutex);
            const auto epoch=g_kinectSensorSelector.NeedsEpoch(next)?NewOpaqueDriverEpoch():std::string{};
            chosen=g_kinectSensorSelector.CompleteInventoryObservation(begun,std::move(next),epoch);
        }
        if(!chosen.empty())break;
        Sleep(250);
    }
    if(!g_running) {
        std::lock_guard<std::mutex> lock(g_kinectSensorMutex);g_kinectSensorSelector.Stop();
        skeletonDiag.init=vrfusion::KinectInit::Stopped;PublishKinectDiagnostic(skeletonDiag);StopKinectSdkPhase();return;
    }
    KinectSdkOpenApi api;vrfusion::KinectOpenResult opened;
    INuiSensor* sensor=vrfusion::OpenChosenKinect(api,chosen,opened);
    // Keep only this private SDK ID in memory to revalidate the owned reference
    // before ACTIVE, during health polling, and before explicit IR cleanup.
    if(!sensor) {
        {std::lock_guard<std::mutex> lock(g_kinectSensorMutex);g_kinectSensorSelector.Finish(false);}
        skeletonDiag.init=opened==vrfusion::KinectOpenResult::OpenFailed||opened==vrfusion::KinectOpenResult::IdentityMismatch?
            vrfusion::KinectInit::CreateFailed:vrfusion::KinectInit::InitializeFailed;
        PublishKinectDiagnostic(skeletonDiag);StopKinectSdkPhase();return;
    }
    if(!g_running) {
        api.Shutdown(sensor);api.Release(sensor);
        {std::lock_guard<std::mutex> lock(g_kinectSensorMutex);g_kinectSensorSelector.Stop();}
        skeletonDiag.init=vrfusion::KinectInit::Stopped;PublishKinectDiagnostic(skeletonDiag);StopKinectSdkPhase();return;
    }
    const DWORD nuiFlags=api.flags;
    // Do not enable the emitter explicitly or start worker actions until the
    // setup below has completed and the owned identity/readiness is rechecked.
    std::atomic<bool> sensorRunning{true};
    std::thread elevThread;

    g_hKinectSkelEvent = CreateEvent(nullptr, TRUE, FALSE, nullptr);
    DWORD skelFlags = g_kinectSeated ? NUI_SKELETON_TRACKING_FLAG_ENABLE_SEATED_SUPPORT : 0;
    const auto enableSkeleton = [&](DWORD flags) {
        const bool enabled=ObserveKinectSdkCall(SdkPhase::EnableSkeleton,[&]{return SafeEnableSkeleton(sensor,g_hKinectSkelEvent,flags);},[](bool ok){return ok;});
        skeletonDiag.Enable(!g_hKinectSkelEvent?vrfusion::KinectEnable::EventMissing:
            (enabled?vrfusion::KinectEnable::Enabled:vrfusion::KinectEnable::Failed));
        PublishKinectDiagnostic(skeletonDiag);
    };
    enableSkeleton(skelFlags);

    HANDLE hColorStream = INVALID_HANDLE_VALUE;
    HANDLE hColorEvent = CreateEvent(nullptr, TRUE, FALSE, nullptr);
    HANDLE hDepthStream = INVALID_HANDLE_VALUE;
    HANDLE hDepthEvent = CreateEvent(nullptr, TRUE, FALSE, nullptr);
    bool colorOpened=false,depthOpened=false;

    if ((nuiFlags & NUI_INITIALIZE_FLAG_USES_COLOR) && hColorEvent) {
        colorOpened=SUCCEEDED(ObserveKinectSdkCall(SdkPhase::OpenColor,[&]{return sensor->NuiImageStreamOpen(NUI_IMAGE_TYPE_COLOR, NUI_IMAGE_RESOLUTION_640x480, 0, 2, hColorEvent, &hColorStream);},
            [&](HRESULT hr){return SUCCEEDED(hr)&&hColorStream!=INVALID_HANDLE_VALUE&&hColorStream!=nullptr;})) &&
            hColorStream!=INVALID_HANDLE_VALUE && hColorStream!=nullptr;
    }
    if ((nuiFlags & NUI_INITIALIZE_FLAG_USES_DEPTH_AND_PLAYER_INDEX) && hDepthEvent) {
        depthOpened=SUCCEEDED(ObserveKinectSdkCall(SdkPhase::OpenDepth,[&]{return sensor->NuiImageStreamOpen(NUI_IMAGE_TYPE_DEPTH_AND_PLAYER_INDEX, NUI_IMAGE_RESOLUTION_320x240, 0, 2, hDepthEvent, &hDepthStream);},
            [&](HRESULT hr){return SUCCEEDED(hr)&&hDepthStream!=INVALID_HANDLE_VALUE&&hDepthStream!=nullptr;})) &&
            hDepthStream!=INVALID_HANDLE_VALUE && hDepthStream!=nullptr;
    }
    if(!colorOpened)hColorStream=INVALID_HANDLE_VALUE;
    if(!depthOpened)hDepthStream=INVALID_HANDLE_VALUE;
    auto lastCameraStatus=std::chrono::steady_clock::now();
    const auto recordStatus=[&](HRESULT status) {
        skeletonDiag.connection=status==S_OK?vrfusion::KinectConnection::Connected:
            (status==E_NUI_DEVICE_NOT_CONNECTED?vrfusion::KinectConnection::Disconnected:vrfusion::KinectConnection::Other);
    };
    bool irRequested=false,readinessLost=false;
    const auto closeOwned=[&]() {
        // If readiness or identity has changed, do not issue an explicit IR
        // write; still shutdown/release only the initialized owned reference.
        api.idPhase=SdkPhase::CleanupReadyId;api.statusPhase=SdkPhase::CleanupReadyStatus;
        if(irRequested&&!readinessLost&&vrfusion::KinectReadyForOwnedActions(api,sensor,chosen))
            ObserveKinectSdkCall(SdkPhase::IrOff,[&]{return sensor->NuiSetForceInfraredEmitterOff(TRUE);},[](HRESULT hr){return SUCCEEDED(hr);});
        api.Shutdown(sensor);api.Release(sensor);
        if(g_hKinectSkelEvent){CloseHandle(g_hKinectSkelEvent);g_hKinectSkelEvent=nullptr;}
        if(hColorEvent)CloseHandle(hColorEvent);
        if(hDepthEvent)CloseHandle(hDepthEvent);
        StopKinectSdkPhase();
    };
    api.idPhase=SdkPhase::PreIrId;api.statusPhase=SdkPhase::PreIrStatus;
    bool setupReady=g_running&&vrfusion::KinectReadyForOwnedActions(api,sensor,chosen);
    readinessLost=g_running&&!setupReady;
    recordStatus(api.lastStatus);
    if(setupReady) {
        ObserveKinectSdkCall(SdkPhase::IrOn,[&]{return sensor->NuiSetForceInfraredEmitterOff(FALSE);},[](HRESULT hr){return SUCCEEDED(hr);});irRequested=true;
        try {elevThread=std::thread(KinectElevationThread,sensor,std::cref(sensorRunning));}
        catch (...) {setupReady=false;}
    }
    // Final exact identity/readiness after stream/worker setup. This SDK
    // observation must be OUTSIDE the selector mutex: a blocked native call
    // must not prevent the local command thread from reporting its phase.
    api.idPhase=SdkPhase::FinalReadyId;api.statusPhase=SdkPhase::FinalReadyStatus;
    const bool finalReady=setupReady&&g_running&&vrfusion::KinectReadyForOwnedActions(api,sensor,chosen);
    if(setupReady&&g_running&&!finalReady)readinessLost=true;
    recordStatus(api.lastStatus);
    bool activated=false;
    {
        std::lock_guard<std::mutex> lock(g_kinectSensorMutex);
        // The committed choice is immutable to commands; only running/lifecycle
        // is rechecked under lock. A later unplug is still possible.
        activated=finalReady&&g_running&&g_kinectSensorSelector.CanFinish();
        if(!g_running)g_kinectSensorSelector.Stop();
        else g_kinectSensorSelector.Finish(activated);
        SetKinectSelectedActive(activated);
    }
    if(!activated) {
        sensorRunning.store(false);
        if(elevThread.joinable())ObserveKinectSdkVoid(SdkPhase::WorkerJoin,[&]{elevThread.join();});
        SetKinectCameraAvailability(false,false);
        skeletonDiag.init=g_running?vrfusion::KinectInit::InitializeFailed:vrfusion::KinectInit::Stopped;
        PublishKinectDiagnostic(skeletonDiag);closeOwned();return;
    }
    vrfusion::ScopedWorkerSchedule workerSchedule(vrfusion::WorkerThreadRole::KinectSkeleton,
        g_optInThreadPriority.load(std::memory_order_relaxed));
    SetKinectCameraAvailability(colorOpened,depthOpened);
    skeletonDiag.init=vrfusion::KinectInit::Running;PublishKinectDiagnostic(skeletonDiag);
    lastCameraStatus=std::chrono::steady_clock::now();

    int tiltUpFrames = 0;
    int tiltDownFrames = 0;
    int lostFrames = 0;
    uint64_t lastTrackedBodyMs = 0;
    uint64_t lastMeasuredRadarHeadMs = 0, lastRadarHeadFloorMs = 0;
    float lastRadarHeadPlane[4]{};
    bool lastRadarMirror=false; float lastRadarCenterZ=0.f;
    vrfusion::RadarSkeleton radarSkeleton;
    vrfusion::KinectHeadMotion headMotion;
    vrfusion::KinectAlignmentFrameFence alignmentFrames;
    // Independent SDK streams: a later host receipt cannot renew an old
    // depth or RGB frame, and one stream cannot advance the other's fence.
    vrfusion::KinectSourceFrameFence depthFrames, colorFrames;
    std::optional<uint64_t> headMotionTiltGeneration;
    vrfusion::KinectSdkSmoothing sdkSmoothing;
    vrfusion::KinectFrameBudget frameBudget;
    vrfusion_fbt::CoupledHandsGuard coupledHandsGuard;
    vrfusion_fbt::ChairSitSessionTracker chairSitSession;
    vrfusion_fbt::GuardRoomEpoch guardRoomEpoch;
    vrfusion_fbt::LegKinematicsGuard legKinematicsGuard;
    vrfusion_fbt::TorsoConfidenceGuard torsoConfidenceGuard;
    const auto resetChairSit = [&]() { chairSitSession.Reset(); };
    vrfusion::FbtProfile lastProfile{};
    vrfusion::FbtOffsets lastOffsets{};
    unsigned lastAppliedOffsets=0;
    bool lastRoleMirror=false,lastRoleSwapped=false;
    vrfusion::KinectJointShadow jointShadow;
    const auto invalidateBody = [&]() {
        RetireKinectCenterObservation();
        RetireElbowPreview();RetireSoleReference();RetireDepthPair();
        jointShadow.Retire();skeletonDiag.jointShadow={};
        InvalidateHmdYawObservation();
        coupledHandsGuard.Reset();
        resetChairSit();
        guardRoomEpoch.Reset();
        legKinematicsGuard.Reset();
        torsoConfidenceGuard.Reset();
        if (g_ctrlLeft) g_ctrlLeft->ResetThrowHistory();
        if (g_ctrlRight) g_ctrlRight->ResetThrowHistory();
        // Keep controller input and phone orientation available, but don't
        // continue moving or reporting body trackers on stale Kinect poses.
        const bool wasTracked=g_kinectTracking.exchange(false);
        RetireRadarObstacleSample();
        if (!wasTracked) return;
        { std::lock_guard<std::mutex> lock(g_fbtMutex); g_fbtDiagnostic={}; }
        if (g_ctrlLeft)  g_ctrlLeft->HoldPoseZeroVel();
        if (g_ctrlRight) g_ctrlRight->HoldPoseZeroVel();
        for (auto *tracker : {g_trackerWaist, g_trackerChest, g_trackerLeftFoot, g_trackerRightFoot,
                             g_trackerLeftKnee, g_trackerRightKnee, g_trackerLeftElbow, g_trackerRightElbow})
            if (tracker) tracker->SetTracked(false);
    };

    SOCKET radarSock = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    sockaddr_in radarDest{};
    radarDest.sin_family = AF_INET;
    radarDest.sin_port = htons(RADAR_UDP_PORT);
    inet_pton(AF_INET, "127.0.0.1", &radarDest.sin_addr);
    uint32_t radarSeq = 0;
    bool lastLegSeated = g_kinectSeated.load();
    auto lastRadarSend = std::chrono::steady_clock::now();
    std::array<std::shared_ptr<std::vector<uint8_t>>, 4> camPool;
    for (auto& slot : camPool) slot = std::make_shared<std::vector<uint8_t>>(vrfusion::kCameraRgbaBytes);
    const auto acquireCamSlot = [&]() -> std::shared_ptr<std::vector<uint8_t>> {
        for (auto& slot : camPool) {
            if (slot.use_count() == 1) return slot;
        }
        return std::make_shared<std::vector<uint8_t>>(vrfusion::kCameraRgbaBytes);
    };
    const auto publishCamera = [&](uint64_t selection, std::chrono::steady_clock::time_point acquired,
                                   std::shared_ptr<const std::vector<uint8_t>> frame) {
        {
            std::lock_guard<std::mutex> lk(g_kinectCamMutex);
            if (g_kinectCamSelection.load() != selection ||
                (vrfusion::CameraMode(selection) == 0 && !g_kinectCamPipeActive.load())) return;
            g_kinectCamFrame = std::move(frame);
            g_kinectCamStamp = {selection, g_kinectCamStamp.sequence + 1, acquired};
        }
        g_kinectCamCv.notify_all();
    };

    float s_lastFloorPlane[4] = { 0.0f, 1.0f, 0.0f, 1.0f };
    bool s_hasLastFloor = false;
    uint64_t lastMeasuredFloorMs = 0;
    std::optional<uint64_t> recenterFloorTilt;
    auto s_lastTiltTime = std::chrono::steady_clock::now();
    bool s_isFacingBack = false;
    bool s_prevFacingBack = false;
    bool s_prevMirror = false;
    bool s_hasValidPelvF = false;
    int s_flipConfirmFrames = 0;
    float s_validPelvF[3] = { 0.0f, 0.0f, -1.0f };
    vr::HmdQuaternion_t s_validWaistQ{ 1.0, 0.0, 0.0, 0.0 };
    vr::HmdQuaternion_t s_validChestQ{ 1.0, 0.0, 0.0, 0.0 };
    std::array<FwdUpRollMemory,16> jointRollMemory{}; // controllers, elbows, feet, knees, proximal
    std::array<FwdUpRollMemory,6> ikLegRollMemory{}; // IK-only: [0..1] feet, [2..3] knees, [4..5] proximal knees
    vrfusion::FbtPoint3 sFallbackRight{1,0,0};
    DWORD rollTrackingId=0;
    // One selection for this SDK/driver thread. No implicit reselect after expiry/disconnect.
    vrfusion::KinectBodySelection bodySelection;

    while (g_running) {
        const auto cameraStatusNow=std::chrono::steady_clock::now();
        if(cameraStatusNow-lastCameraStatus>=std::chrono::milliseconds(250)) {
            lastCameraStatus=cameraStatusNow;
            api.idPhase=SdkPhase::RuntimeReadyId;api.statusPhase=SdkPhase::RuntimeReadyStatus;
            const bool ready=vrfusion::KinectReadyForOwnedActions(api,sensor,chosen);
            recordStatus(api.lastStatus);
            if(!ready) {
                // Owned sensor no longer ready or identity changed: retire
                // the acquisition lifetime without guessing physical cause.
                // No automatic resume or takeover by another attached sensor.
                readinessLost=true;sensorRunning.store(false);
                {std::lock_guard<std::mutex> lock(g_kinectSensorMutex);
                    SetKinectSelectedActive(false);g_kinectSensorSelector.Disconnect();
                    const bool wasLocked=g_kinectTiltMailbox.Locked();g_kinectTiltMailbox.SetLocked(true);g_kinectTiltMailbox.SetLocked(wasLocked);
                    g_pendingSeatedChange.store(false);
                    std::lock_guard<std::mutex> freezeLock(g_fbtMutex);
                    g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();
                    RetireFbtAutoLocked();
                    g_fbtDiagnostic={};}
                RetireRadarSensorSamples();
                SetKinectCameraAvailability(false,false);
                bodySelection.Disconnect();invalidateBody();
                if(g_baseStation)g_baseStation->SetConnected(false);
                skeletonDiag.Selection(bodySelection);PublishKinectDiagnostic(skeletonDiag);break;
            }
        }
        // Safe single-threaded hardware settings update between frames
        if (g_pendingSeatedChange.exchange(false)) {
            RetireKinectCenterObservation();
            jointShadow.Retire();skeletonDiag.jointShadow={};
            coupledHandsGuard.Reset();
            resetChairSit();
            guardRoomEpoch.Reset();
            legKinematicsGuard.Reset();
            torsoConfidenceGuard.Reset();
            if (g_ctrlLeft) g_ctrlLeft->ResetThrowHistory();
            if (g_ctrlRight) g_ctrlRight->ResetThrowHistory();
            const bool seated = g_kinectSeated.load();
            if (lastLegSeated != seated) {
                for (auto *leg : {g_trackerLeftFoot, g_trackerRightFoot, g_trackerLeftKnee, g_trackerRightKnee})
                    if (leg) leg->SetTracked(false);
                lastLegSeated = seated;
            }
            DWORD flags = seated ? NUI_SKELETON_TRACKING_FLAG_ENABLE_SEATED_SUPPORT : 0;
            skeletonDiag.Selection(bodySelection);
            skelFlags=flags;
            enableSkeleton(flags);
        }

        const bool alignOptIn = g_optInLatencyAlign.load(std::memory_order_relaxed);
        const bool p1OptIn = g_optInTorsoCollisionGuard.load(std::memory_order_relaxed);
        const bool shadowSeated=(skelFlags&NUI_SKELETON_TRACKING_FLAG_ENABLE_SEATED_SUPPORT)!=0;
        const auto shadowTiltBefore=g_kinectTiltMailbox.StableGeneration();
        const auto tiltBeforeFrame = (alignOptIn || p1OptIn) ? shadowTiltBefore : std::optional<uint64_t>{};
        const DWORD skeletonWait = g_hKinectSkelEvent ? WaitForSingleObject(g_hKinectSkelEvent, 200) : WAIT_FAILED;
        // Missing/invalid skeleton event must not busy-spin. Preserve depth
        // and camera processing below even when skeleton tracking is unavailable.
        if (skeletonWait == WAIT_FAILED) Sleep(40);
        if (skeletonWait == WAIT_OBJECT_0) {
            const auto skeletonWorkStart = std::chrono::steady_clock::now();
            NUI_SKELETON_FRAME frame{};
            const auto frameGeneration=PendingFbtGeneration();
            const auto autoFrameGeneration=PendingFbtAutoGeneration();
            const bool skeletonRead=SafeGetSkeletonFrame(sensor, 100, &frame);
            const uint64_t skeletonSampleMs=GetTickCount64();
            // The raw SDK timestamp is an ordering witness, not a PC capture
            // timestamp. A later receipt cannot renew an old frame for ANY
            // consumer: floor, body selection, ordinary pose/motion, optional
            // calibration guards, or measured skeleton-budget work.
            const bool alignmentFrameCurrent=skeletonRead && alignmentFrames.Observe(
                frame.liTimeStamp.QuadPart>0?static_cast<uint64_t>(frame.liTimeStamp.QuadPart):0,
                skeletonSampleMs);
            if (alignmentFrameCurrent) {
                skeletonDiag.Acquisition(vrfusion::KinectAcquisition::Frame,skeletonSampleMs);
                const bool motionStableAtSample=g_kinectTiltMailbox.MotionStable();
                const auto shadowTiltAtReceipt=g_kinectTiltMailbox.StableGeneration();
                const auto tiltAtReceipt = (alignOptIn || p1OptIn) ? shadowTiltAtReceipt : std::optional<uint64_t>{};
                const NUI_SKELETON_FRAME rawConfidenceFrame=frame; // before SDK smoothing
                radarSkeleton.ClearHands(); // A newer inferred/empty frame must not retain old hands.
                // Read once per acquired frame. 0% bypasses the SDK transform, not
                // the independent downstream pose interpolation.
                const auto smoothing = sdkSmoothing.Observe(g_kinectSmooth.load(), [&](float amount) {
                    return vrfusion::ApplyKinectSdkSmoothing(rawConfidenceFrame, frame, amount,
                        [&](NUI_SKELETON_FRAME& candidate, float sm) {
                            return SafeSmoothSkeleton(sensor, &candidate, sm);
                        });
                });
                if (smoothing.modeChanged) {
                    coupledHandsGuard.Reset();
                    resetChairSit();
                    guardRoomEpoch.Reset();
                    legKinematicsGuard.Reset();
                    torsoConfidenceGuard.Reset();
                    headMotion.Reset();
                    if(g_hmd)g_hmd->HoldHeadVelocity();
                    InvalidateHmdYawObservation();
                    if(g_ctrlLeft)g_ctrlLeft->RebaseSmoothingMode();
                    if(g_ctrlRight)g_ctrlRight->RebaseSmoothingMode();
                    for(auto *tracker : {g_trackerWaist,g_trackerChest,g_trackerLeftFoot,g_trackerRightFoot,
                                         g_trackerLeftKnee,g_trackerRightKnee,g_trackerLeftElbow,g_trackerRightElbow})
                        if(tracker)tracker->RebaseSmoothingMode();
                }
                const auto& floor = frame.vFloorClipPlane;
                const bool floorMeasuredThisFrame=vrfusion::NormalizeKinectFloor(floor.x, floor.y, floor.z, floor.w, s_lastFloorPlane);
                if (floorMeasuredThisFrame) {
                    recenterFloorTilt=motionStableAtSample&&shadowTiltBefore&&shadowTiltBefore==shadowTiltAtReceipt&&
                        shadowTiltBefore==g_kinectTiltMailbox.StableGeneration()?shadowTiltBefore:std::optional<uint64_t>{};
                    s_hasLastFloor = true;
                    // Kinect estimates its floor even when no person is tracked.
                    std::lock_guard<std::mutex> rlk(g_radarStateMutex);
                    memcpy(g_radarFloorPlane, s_lastFloorPlane, sizeof(g_radarFloorPlane));
                    lastMeasuredFloorMs = skeletonSampleMs;
                    g_lastRadarFloorSampleMs = skeletonSampleMs;
                }
                const auto floorBasis=vrfusion::KinectFloorBasis::FromPlane(s_hasLastFloor?s_lastFloorPlane:nullptr);
                const bool mirror=g_kinectMirror.load();
                float heightOffset = g_kinectHeightOffset.load();

                const float frameRawCenterZ = g_kinectCenterZ.load();
                const float frameCenterZ = (frameRawCenterZ > 0.1f) ? frameRawCenterZ : 2.0f;
                if (g_baseStation && floorMeasuredThisFrame) {
                    float camY = floorBasis.distance + heightOffset;
                    float cz = frameCenterZ;
                    float pitchRad = g_kinectPitch.load() * 0.01745329f;
                    // g_kinectPitch = atan2(acc.z, -acc.y) is positive when tilted down; match measured floorBasis sign.
                    vr::HmdQuaternion_t camQ = MakeQuatFromAxes(-1.0f,0.0f,0.0f,0.0f,std::cos(pitchRad),std::sin(pitchRad));
                    if(floorBasis.measured) {
                        // Camera model faces +camera Z; mirror reflects forward/up, then
                        // compensates its right axis to preserve a proper rotation.
                        const auto r=floorBasis.Vector({mirror?1.f:-1.f,0,0},mirror);
                        const auto u=floorBasis.Vector({0,1,0},mirror);
                        camQ=MakeQuatFromAxes(r.x,r.y,r.z,u.x,u.y,u.z);
                    }
                    g_baseStation->UpdatePose(0.0f, camY, -cz, camQ, true);
                }
                auto vecOf = [&](const Vector4& a,const Vector4& b) {
                    return floorBasis.Vector({a.x-b.x,a.y-b.y,a.z-b.z},mirror);
                };
                auto pointOf = [&](const Vector4& p) {
                    return floorBasis.Point({p.x,p.y,p.z},mirror,frameCenterZ,heightOffset);
                };

                std::array<vrfusion::KinectBodyCandidate,NUI_SKELETON_COUNT> candidates{};
                int trackedCount=0,positionOnlyCount=0,invalidIdCount=0;
                for (int i=0;i<NUI_SKELETON_COUNT;++i) {
                    const auto& skel=rawConfidenceFrame.SkeletonData[i];
                    const bool tracked=skel.eTrackingState==NUI_SKELETON_TRACKED;
                    candidates[static_cast<std::size_t>(i)]={tracked,static_cast<std::uint32_t>(skel.dwTrackingID)};
                    if(tracked) {++trackedCount;if(skel.dwTrackingID==0)++invalidIdCount;}
                    else if(skel.eTrackingState==NUI_SKELETON_POSITION_ONLY)++positionOnlyCount;
                }
                const auto selection=bodySelection.Observe(candidates,skeletonSampleMs);
                skeletonDiag.Observe(bodySelection,trackedCount,positionOnlyCount,invalidIdCount,selection.index.has_value(),skeletonSampleMs);
                if(selection.invalidate) invalidateBody();
                // B2: use exactly the selected raw SDK body, before smoothing,
                // world transform, mirrored roles, or synthetic pose processing.
                static_assert(static_cast<std::size_t>(NUI_SKELETON_POSITION_COUNT)==vrfusion::kShadowJoints,"SDK joint order");
                bool shadowObserved=false;
                const auto currentShadowTilt=g_kinectTiltMailbox.StableGeneration();
                if(selection.index && !selection.invalidate && shadowTiltBefore &&
                    shadowTiltBefore==shadowTiltAtReceipt && shadowTiltBefore==currentShadowTilt &&
                    motionStableAtSample && skeletonDiag.enable==vrfusion::KinectEnable::Enabled &&
                    shadowSeated==g_kinectSeated.load() && !g_pendingSeatedChange.load() &&
                    rawConfidenceFrame.liTimeStamp.QuadPart>0) {
                    const auto& raw=rawConfidenceFrame.SkeletonData[*selection.index];
                    const auto& selected=frame.SkeletonData[*selection.index];
                    if(raw.eTrackingState==NUI_SKELETON_TRACKED && raw.dwTrackingID!=0 &&
                        raw.dwTrackingID==selected.dwTrackingID) {
                        std::array<vrfusion::KinectShadowJoint,vrfusion::kShadowJoints> observations{};
                        for(std::size_t j=0;j<observations.size();++j) {
                            const auto& pos=raw.SkeletonPositions[j];
                            const auto kind=raw.eSkeletonPositionTrackingState[j];
                            observations[j]={{pos.x,pos.y,pos.z},
                                kind==NUI_SKELETON_POSITION_TRACKED?vrfusion_fbt::JointTrackKind::Tracked:
                                kind==NUI_SKELETON_POSITION_INFERRED?vrfusion_fbt::JointTrackKind::Inferred:
                                vrfusion_fbt::JointTrackKind::NotTracked};
                        }
                        shadowObserved=jointShadow.Observe(raw.dwTrackingID,
                            static_cast<uint64_t>(rawConfidenceFrame.liTimeStamp.QuadPart),
                            skeletonSampleMs,shadowTiltBefore,shadowSeated,observations);
                    }
                }
                if(!shadowObserved)jointShadow.RetireAt(rawConfidenceFrame.liTimeStamp.QuadPart>0?
                    static_cast<uint64_t>(rawConfidenceFrame.liTimeStamp.QuadPart):0,skeletonSampleMs);
                skeletonDiag.jointShadow=jointShadow.Snapshot();
                // F7: compare raw SDK metadata for an already-selected body
                // with the next usable depth acquisition; no label inference.
                if(shadowObserved&&alignmentFrameCurrent&&selection.index){
                    const auto& raw=rawConfidenceFrame.SkeletonData[*selection.index];
                    std::unique_lock<std::mutex> owner(g_kinectSensorMutex,std::try_to_lock);
                    if(owner.owns_lock()){
                        const auto tilt=g_kinectTiltMailbox.StableGeneration();
                        std::unique_lock<std::mutex> sample(g_obstacleSampleMutex,std::try_to_lock);
                        if(sample.owns_lock()){
                            if(g_depthPairRetired.exchange(false))g_depthPair.Reset();
                            if(g_running.load()&&g_kinectSelectedActive.load()&&tilt==shadowTiltBefore&&
                                !g_pendingSeatedChange.load()&&shadowSeated==g_kinectSeated.load())
                                g_depthPair.Skeleton(g_kinectSensorSelector.ActiveRoute(),raw.dwTrackingID,tilt,shadowSeated,
                                    static_cast<uint64_t>(rawConfidenceFrame.liTimeStamp.QuadPart),skeletonSampleMs);
                            else g_depthPair.Reset();
                        }else g_depthPairRetired.store(true);
                    }else g_depthPairRetired.store(true);
                }else RetireDepthPair();
                // T4/R7 contextual raw ankle/foot clearance above the SDK's own
                // plane estimate, not sole contact or a calibrated floor fit.
                if(shadowObserved&&alignmentFrameCurrent&&!shadowSeated&&selection.index){
                    const auto& raw=rawConfidenceFrame.SkeletonData[*selection.index];
                    const std::array<NUI_SKELETON_POSITION_INDEX,4> indices{NUI_SKELETON_POSITION_ANKLE_LEFT,NUI_SKELETON_POSITION_ANKLE_RIGHT,NUI_SKELETON_POSITION_FOOT_LEFT,NUI_SKELETON_POSITION_FOOT_RIGHT};
                    std::array<vrfusion::FloorVec3,4> points{};bool measured=true;
                    for(size_t j=0;j<indices.size();++j){const auto index=indices[j];const auto& p=raw.SkeletonPositions[index];
                        measured=measured&&raw.eSkeletonPositionTrackingState[index]==NUI_SKELETON_POSITION_TRACKED;points[j]={p.x,p.y,p.z};}
                    const auto& plane=rawConfidenceFrame.vFloorClipPlane;const float rawPlane[4]={plane.x,plane.y,plane.z,plane.w};
                    std::lock_guard<std::mutex> owner(g_kinectSensorMutex);
                    const auto tilt=g_kinectTiltMailbox.StableGeneration();
                    std::lock_guard<std::mutex> sample(g_obstacleSampleMutex);
                    if(measured&&g_running.load()&&g_kinectSelectedActive.load()&&tilt==shadowTiltBefore&&!g_pendingSeatedChange.load()&&!g_kinectSeated.load())
                        g_soleReference.Observe(g_kinectSensorSelector.ActiveRoute(),raw.dwTrackingID,tilt,static_cast<uint64_t>(rawConfidenceFrame.liTimeStamp.QuadPart),skeletonSampleMs,GetTickCount64(),rawPlane,points);
                    else g_soleReference.Reset();
                }else RetireSoleReference();
                bool found = false;
                for (int i = 0; i < NUI_SKELETON_COUNT; i++) {
                    auto& skel = frame.SkeletonData[i];
                    if (skel.eTrackingState == NUI_SKELETON_TRACKED && selection.index &&
                        *selection.index==static_cast<std::size_t>(i)) {
                        Vector4 head   = skel.SkeletonPositions[NUI_SKELETON_POSITION_HEAD];
                        Vector4 lhand  = skel.SkeletonPositions[NUI_SKELETON_POSITION_HAND_LEFT];
                        Vector4 rhand  = skel.SkeletonPositions[NUI_SKELETON_POSITION_HAND_RIGHT];
                        Vector4 hip    = skel.SkeletonPositions[NUI_SKELETON_POSITION_HIP_CENTER];
                        Vector4 chest  = skel.SkeletonPositions[NUI_SKELETON_POSITION_SPINE];
                        Vector4 lfoot  = skel.SkeletonPositions[NUI_SKELETON_POSITION_FOOT_LEFT];
                        Vector4 rfoot  = skel.SkeletonPositions[NUI_SKELETON_POSITION_FOOT_RIGHT];
                        Vector4 lknee  = skel.SkeletonPositions[NUI_SKELETON_POSITION_KNEE_LEFT];
                        Vector4 rknee  = skel.SkeletonPositions[NUI_SKELETON_POSITION_KNEE_RIGHT];
                        Vector4 lelbow = skel.SkeletonPositions[NUI_SKELETON_POSITION_ELBOW_LEFT];
                        Vector4 relbow = skel.SkeletonPositions[NUI_SKELETON_POSITION_ELBOW_RIGHT];

                        auto st_head   = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HEAD];
                        auto st_lhand  = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HAND_LEFT];
                        auto st_rhand  = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HAND_RIGHT];
                        auto st_lfoot  = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_FOOT_LEFT];
                        auto st_rfoot  = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_FOOT_RIGHT];
                        auto st_lknee  = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_KNEE_LEFT];
                        auto st_rknee  = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_KNEE_RIGHT];
                        auto st_lelbow = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_ELBOW_LEFT];
                        auto st_relbow = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_ELBOW_RIGHT];

                        const vrfusion::FloorVec3 rawHead{head.x,head.y,head.z};
                        float levelHeadDepth=0.f;
                        if(st_head==NUI_SKELETON_POSITION_TRACKED &&
                            vrfusion::KinectCenterDepth(floorBasis,rawHead,levelHeadDepth)) {
                            float center=g_kinectCenterZ.load();
                            if(center<=.1f) g_kinectCenterZ.compare_exchange_strong(center,levelHeadDepth);
                        }

                        // Manual recenter evidence: original tracked raw head and the
                        // actual displayed smoothed level depth must both be valid.
                        {
                            std::lock_guard<std::mutex> owner(g_kinectSensorMutex);
                            const auto tilt=g_kinectTiltMailbox.StableGeneration();
                            const auto& original=rawConfidenceFrame.SkeletonData[i];
                            const auto& originalHead=original.SkeletonPositions[NUI_SKELETON_POSITION_HEAD];
                            const bool current=g_running.load()&&g_kinectSelectedActive.load()&&
                                !selection.invalidate&&motionStableAtSample&&tilt&&tilt==shadowTiltBefore&&tilt==shadowTiltAtReceipt&&
                                shadowSeated==g_kinectSeated.load()&&!g_pendingSeatedChange.load()&&
                                skeletonDiag.enable==vrfusion::KinectEnable::Enabled&&original.eTrackingState==NUI_SKELETON_TRACKED&&
                                original.dwTrackingID==skel.dwTrackingID&&
                                original.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HEAD]==NUI_SKELETON_POSITION_TRACKED&&
                                st_head==NUI_SKELETON_POSITION_TRACKED;
                            g_kinectCenterObservation.Observe(g_kinectSensorSelector.ActiveRoute(),original.dwTrackingID,
                                tilt,shadowSeated,skeletonSampleMs,GetTickCount64(),lastMeasuredFloorMs,recenterFloorTilt,
                                floorBasis,current,{originalHead.x,originalHead.y,originalHead.z},rawHead);
                        }

                        // ─── Auto-Tilt: Single-Target Body Midpoint Centering with Deadband & Cooldown ───
                        float midAngleDeg = 0.0f;
                        const bool autoTiltReady = g_kinectAutoTilt.load() && !g_kinectTiltMailbox.Locked() &&
                            ComputeAutoTiltMidAngleDeg(
                                shadowSeated || g_kinectSeated.load() || g_pendingSeatedChange.load(),
                                st_head == NUI_SKELETON_POSITION_TRACKED, head.y, head.z,
                                st_lfoot == NUI_SKELETON_POSITION_TRACKED, lfoot.y,
                                st_rfoot == NUI_SKELETON_POSITION_TRACKED, rfoot.y,
                                st_lknee == NUI_SKELETON_POSITION_TRACKED, lknee.y,
                                st_rknee == NUI_SKELETON_POSITION_TRACKED, rknee.y,
                                skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HIP_CENTER] == NUI_SKELETON_POSITION_TRACKED, hip.y,
                                midAngleDeg);
                        if (autoTiltReady) {
                            // Cooldown: at least 4.0 seconds between motor moves to prevent any oscillation
                            auto nowTilt = std::chrono::steady_clock::now();
                            auto timeSinceLastTilt = std::chrono::duration_cast<std::chrono::milliseconds>(nowTilt - s_lastTiltTime).count();

                            // Deadband: If body center is within +-5.5 deg of frame center, KEEP MOTOR COMPLETELY STILL
                            if (std::abs(midAngleDeg) > 5.5f && timeSinceLastTilt >= 4000 && g_kinectTiltMailbox.Pending() == -999) {
                                if (midAngleDeg > 0.0f) {
                                    tiltUpFrames++;
                                    tiltDownFrames = 0;
                                } else {
                                    tiltDownFrames++;
                                    tiltUpFrames = 0;
                                }

                                if (tiltUpFrames >= 15 || tiltDownFrames >= 15) {
                                    long cur = g_kinectTiltAngle.load();
                                    long desiredAngle = (long)std::round((float)cur + midAngleDeg);
                                    // Full physical range of Kinect 360 motor: -27 deg to +27 deg
                                    if (desiredAngle < -27L) desiredAngle = -27L;
                                    if (desiredAngle > 27L) desiredAngle = 27L;

                                    if (desiredAngle != cur && g_kinectTiltMailbox.QueueAuto(desiredAngle)) {
                                        s_lastTiltTime = nowTilt;
                                    }
                                    tiltUpFrames = 0;
                                    tiltDownFrames = 0;
                                }
                            } else {
                                tiltUpFrames = 0;
                                tiltDownFrames = 0;
                            }
                        } else {
                            tiltUpFrames = 0;
                            tiltDownFrames = 0;
                        }

                        Vector4 lhip      = skel.SkeletonPositions[NUI_SKELETON_POSITION_HIP_LEFT];
                        Vector4 rhip      = skel.SkeletonPositions[NUI_SKELETON_POSITION_HIP_RIGHT];
                        Vector4 lshoulder = skel.SkeletonPositions[NUI_SKELETON_POSITION_SHOULDER_LEFT];
                        Vector4 rshoulder = skel.SkeletonPositions[NUI_SKELETON_POSITION_SHOULDER_RIGHT];
                        Vector4 shCenter  = skel.SkeletonPositions[NUI_SKELETON_POSITION_SHOULDER_CENTER];
                        Vector4 lankle    = skel.SkeletonPositions[NUI_SKELETON_POSITION_ANKLE_LEFT];
                        Vector4 rankle    = skel.SkeletonPositions[NUI_SKELETON_POSITION_ANKLE_RIGHT];
                        Vector4 lwrist    = skel.SkeletonPositions[NUI_SKELETON_POSITION_WRIST_LEFT];
                        Vector4 rwrist    = skel.SkeletonPositions[NUI_SKELETON_POSITION_WRIST_RIGHT];

                        auto st_lhip   = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HIP_LEFT];
                        auto st_rhip   = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HIP_RIGHT];
                        auto st_lsh    = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_SHOULDER_LEFT];
                        auto st_rsh    = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_SHOULDER_RIGHT];
                        auto st_lankle = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_ANKLE_LEFT];
                        auto st_rankle = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_ANKLE_RIGHT];
                        auto st_lwrist = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_WRIST_LEFT];
                        auto st_rwrist = skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_WRIST_RIGHT];


                        // ── 2.1 Back-Facing Auto-Flip (180 deg) & 2.4 Auto Yaw-Drift Fix ──
                        float hmdFwdX = 0.0f, hmdFwdY = 0.0f, hmdFwdZ = -1.0f;
                        double hmdGyroMag = 0.0;
                        bool hmdLive = false;
                        uint64_t hmdYawEpoch=0;
                        if (g_hmd) {
                            vr::HmdQuaternion_t hq = g_hmd->GetRawRotation(hmdGyroMag,hmdLive,&hmdYawEpoch);
                            hmdFwdX = (float)(-2.0 * (hq.x * hq.z + hq.w * hq.y));
                            hmdFwdY = (float)(-2.0 * (hq.y * hq.z - hq.w * hq.x));
                            hmdFwdZ = (float)(-(1.0 - 2.0 * (hq.x * hq.x + hq.y * hq.y)));
                        }
                        float hmdXZLen = std::sqrt(hmdFwdX * hmdFwdX + hmdFwdZ * hmdFwdZ);
                        bool hmdHorizValid = (hmdXZLen >= 0.25f);
                        float hmdUnitX = hmdHorizValid ? (hmdFwdX / hmdXZLen) : 0.0f;
                        float hmdUnitZ = hmdHorizValid ? (hmdFwdZ / hmdXZLen) : -1.0f;

                        // Raw Kinect upper-body forward before swap, ALWAYS unmirrored so mirror mode
                        // never flips rawShRx alone and falsely triggers back-facing joint swapping.
                        const auto rawShoulderRight = vrfusion::KinectUnmirroredRoomVector(floorBasis,
                            {rshoulder.x - lshoulder.x, rshoulder.y - lshoulder.y, rshoulder.z - lshoulder.z});
                        float rawShRx = static_cast<float>(rawShoulderRight.x);
                        float rawShRz = static_cast<float>(rawShoulderRight.z);
                        const float rawShHorizLen = std::hypot(rawShRx, rawShRz);
                        float rawBodyFwdX = rawShRz;
                        float rawBodyFwdZ = -rawShRx;
                        if (rawShHorizLen < 0.20f) {
                            const auto rawHipRight = vrfusion::KinectUnmirroredRoomVector(floorBasis,
                                {rhip.x - lhip.x, rhip.y - lhip.y, rhip.z - lhip.z});
                            rawBodyFwdX += static_cast<float>(rawHipRight.z);
                            rawBodyFwdZ -= static_cast<float>(rawHipRight.x);
                        }
                        float rawBodyLen = std::sqrt(rawBodyFwdX * rawBodyFwdX + rawBodyFwdZ * rawBodyFwdZ);
                        if (rawBodyLen > 1e-4f) {
                            rawBodyFwdX /= rawBodyLen;
                            rawBodyFwdZ /= rawBodyLen;
                        } else {
                            rawBodyFwdX = 0.0f;
                            rawBodyFwdZ = -1.0f;
                        }

                        if (hmdHorizValid && hmdLive &&
                            st_lsh == NUI_SKELETON_POSITION_TRACKED &&
                            st_rsh == NUI_SKELETON_POSITION_TRACKED &&
                            rawShHorizLen > 0.18f)
                        {
                            float dot = rawBodyFwdX * hmdUnitX + rawBodyFwdZ * hmdUnitZ;
                            if (!s_isFacingBack) {
                                if (dot < -0.64f) {
                                    if (++s_flipConfirmFrames >= 6) {
                                        s_isFacingBack = true;
                                        s_flipConfirmFrames = 0;
                                    }
                                } else {
                                    s_flipConfirmFrames = 0;
                                }
                            } else {
                                if (dot > 0.35f) {
                                    if (++s_flipConfirmFrames >= 6) {
                                        s_isFacingBack = false;
                                        s_flipConfirmFrames = 0;
                                    }
                                } else {
                                    s_flipConfirmFrames = 0;
                                }
                            }
                        } else {
                            s_flipConfirmFrames = 0;
                        }
                        g_isFacingBack.store(s_isFacingBack);

                        if (s_isFacingBack) {
                            std::swap(lhip, rhip);           std::swap(st_lhip, st_rhip);
                            std::swap(lshoulder, rshoulder); std::swap(st_lsh, st_rsh);
                            std::swap(lelbow, relbow);       std::swap(st_lelbow, st_relbow);
                            std::swap(lwrist, rwrist);       std::swap(st_lwrist, st_rwrist);
                            std::swap(lhand, rhand);         std::swap(st_lhand, st_rhand);
                            std::swap(lknee, rknee);         std::swap(st_lknee, st_rknee);
                            std::swap(lankle, rankle);       std::swap(st_lankle, st_rankle);
                            std::swap(lfoot, rfoot);         std::swap(st_lfoot, st_rfoot);
                        }

                        // 2.4 Neutral yaw candidate: no correction without an explicit
                        // user confirmation. A stable head turn is not proof of drift.
                        const bool yawBasisStable = (s_isFacingBack == s_prevFacingBack) && (mirror == s_prevMirror) &&
                            rollTrackingId==skel.dwTrackingID && KinectObservationFresh(lastTrackedBodyMs,GetTickCount64(),150) &&
                            KinectObservationFresh(skeletonSampleMs,GetTickCount64(),100) && motionStableAtSample &&
                            g_kinectTiltMailbox.MotionStable() && !g_fbtFreezeActive.load();
                        if (g_autoYawDriftFix.load() && hmdLive && !s_isFacingBack &&
                            st_lsh == NUI_SKELETON_POSITION_TRACKED &&
                            st_rsh == NUI_SKELETON_POSITION_TRACKED &&
                            st_head == NUI_SKELETON_POSITION_TRACKED &&
                            rawShHorizLen > 0.24f &&
                            hmdGyroMag < 0.08f && std::abs(hmdFwdY) < 0.50f && hmdHorizValid && yawBasisStable)
                        {
                            float bYaw = std::atan2(-rawBodyFwdX, -rawBodyFwdZ);
                            float hYaw = std::atan2(-hmdUnitX, -hmdUnitZ);
                            ObserveHmdYawNeutral(hmdYawEpoch,bYaw,hYaw,true);
                        } else {
                            InvalidateHmdYawObservation();
                        }

                        const bool frameFlipped = (s_isFacingBack != s_prevFacingBack) || (mirror != s_prevMirror);
                        s_prevFacingBack = s_isFacingBack;
                        s_prevMirror = mirror;
                        const bool guardBodyChanged = frameFlipped || rollTrackingId!=skel.dwTrackingID ||
                            !KinectObservationFresh(lastTrackedBodyMs,GetTickCount64(),150);
                        if (guardBodyChanged) {
                            jointRollMemory={};sFallbackRight={1,0,0};ikLegRollMemory={};
                            guardRoomEpoch.Reset();
                            legKinematicsGuard.Reset();
                            torsoConfidenceGuard.Reset();
                        }
                        const bool guardRoomStable = guardRoomEpoch.Observe(
                            motionStableAtSample && g_kinectTiltMailbox.MotionStable(),
                            floorBasis.measured, {floorBasis.up.x,floorBasis.up.y,floorBasis.up.z},
                            floorBasis.distance,frameCenterZ,heightOffset,g_kinectTiltAngle.load());
                        if (!guardRoomStable) {
                            coupledHandsGuard.Reset();
                            resetChairSit();
                            legKinematicsGuard.ReleaseLocks();
                            torsoConfidenceGuard.Reset();
                            if (g_ctrlLeft) g_ctrlLeft->ResetThrowHistory();
                            if (g_ctrlRight) g_ctrlRight->ResetThrowHistory();
                        }
                        rollTrackingId=skel.dwTrackingID;
                        if (frameFlipped) {
                            s_hasValidPelvF = false;
                            s_validPelvF[0] = 0.0f; s_validPelvF[1] = 0.0f; s_validPelvF[2] = -1.0f;
                            s_validWaistQ = { 1.0, 0.0, 0.0, 0.0 };
                            s_validChestQ = { 1.0, 0.0, 0.0, 0.0 };
                        }
                        // Horizontal mirror reflects X (det=-1); flip lateral basis axes to keep det=+1.
                        const float mSign = mirror ? -1.0f : 1.0f;
                        // Helper: build full 3D orientation with Forward (-Z) as primary axis and Up (+Y) as hint
                        auto quatFromFwdUp = [&](size_t joint,float fx, float fy, float fz, float ux, float uy, float uz) -> vr::HmdQuaternion_t {
                            return MakeQuatFromForwardUp({fx,fy,fz},{ux,uy,uz},
                                sFallbackRight,jointRollMemory[joint]);
                        };

                        // ── 2.2 INFERRED Joint Protection (side-turn +-90 deg) ──

                        // 1. Waist (Pelvis) 3D orientation with hipConf check
                        const auto hipRight=vecOf(rhip,lhip), hipUp=vecOf(chest,hip);
                        float hipWidthXZ = std::hypot(hipRight.x,hipRight.z);
                        float hipConf = (st_lhip == NUI_SKELETON_POSITION_TRACKED &&
                                         st_rhip == NUI_SKELETON_POSITION_TRACKED &&
                                         hipWidthXZ > 0.14f) ? 1.0f : 0.0f;

                        float hipRx=hipRight.x*mSign,hipRy=hipRight.y*mSign,hipRz=hipRight.z*mSign;
                        float hipUx=hipUp.x,hipUy=hipUp.y,hipUz=hipUp.z;
                        float pelvFx, pelvFy, pelvFz;
                        vr::HmdQuaternion_t waistQuat;
                        if (hipConf > 0.5f) {
                            // Side-on/inferred hips must not redefine anatomical roll.
                            UpdateTrustedPelvisRight({hipRx,hipRy,hipRz},sFallbackRight);
                            waistQuat = MakeQuatFromAxes(hipRx, hipRy, hipRz, hipUx, hipUy, hipUz);
                            s_validWaistQ = waistQuat;
                            float pfx = hipUy * hipRz - hipUz * hipRy;
                            float pfy = hipUz * hipRx - hipUx * hipRz;
                            float pfz = hipUx * hipRy - hipUy * hipRx;
                            float pLen = std::sqrt(pfx * pfx + pfy * pfy + pfz * pfz);
                            if (pLen > 1e-4f) {
                                pfx /= pLen; pfy /= pLen; pfz /= pLen;
                                const float pDot = s_validPelvF[0]*pfx + s_validPelvF[1]*pfy + s_validPelvF[2]*pfz;
                                // Snap on opposite hemisphere to avoid the 0.65/0.35 antipodal trap on 180-degree flips.
                                if (!s_hasValidPelvF || pDot < 0.0f) {
                                    s_validPelvF[0] = pfx; s_validPelvF[1] = pfy; s_validPelvF[2] = pfz;
                                    s_hasValidPelvF = true;
                                } else {
                                    s_validPelvF[0] = s_validPelvF[0] * 0.65f + pfx * 0.35f;
                                    s_validPelvF[1] = s_validPelvF[1] * 0.65f + pfy * 0.35f;
                                    s_validPelvF[2] = s_validPelvF[2] * 0.65f + pfz * 0.35f;
                                    float sl = std::sqrt(s_validPelvF[0]*s_validPelvF[0] + s_validPelvF[1]*s_validPelvF[1] + s_validPelvF[2]*s_validPelvF[2]);
                                    if (sl > 1e-4f) { s_validPelvF[0] /= sl; s_validPelvF[1] /= sl; s_validPelvF[2] /= sl; }
                                }
                            }
                            pelvFx = s_validPelvF[0];
                            pelvFy = s_validPelvF[1];
                            pelvFz = s_validPelvF[2];
                        } else {
                            // Seed from horizontal HMD forward when no trusted pelvF exists (e.g. post-flip).
                            SynthesizeFallbackPelvF(s_hasValidPelvF, s_validPelvF, hmdUnitX, hmdUnitZ, pelvFx, pelvFy, pelvFz);
                            waistQuat = s_validWaistQ;
                        }

                        // 2. Chest (Torso) 3D orientation with chestConf check
                        const auto shoulderRight=vecOf(rshoulder,lshoulder), shoulderUp=vecOf(shCenter,chest);
                        float shWidthXZ = std::hypot(shoulderRight.x,shoulderRight.z);
                        float chestConf = (st_lsh == NUI_SKELETON_POSITION_TRACKED &&
                                           st_rsh == NUI_SKELETON_POSITION_TRACKED &&
                                           shWidthXZ > 0.20f) ? 1.0f : 0.0f;
                        float shRx=shoulderRight.x*mSign,shRy=shoulderRight.y*mSign,shRz=shoulderRight.z*mSign;
                        float shUx=shoulderUp.x,shUy=shoulderUp.y,shUz=shoulderUp.z;
                        vr::HmdQuaternion_t chestQuat;
                        if (chestConf > 0.5f) {
                            if (g_optInChestPitchGuard.load(std::memory_order_relaxed)) {
                                auto toUnmirrored = [&](const Vector4& pt) -> vrfusion_fbt::ChestVec3d {
                                    const auto u = vrfusion::KinectUnmirroredRoomPoint(floorBasis, {pt.x, pt.y, pt.z}, frameCenterZ, heightOffset);
                                    return {u.x, u.y, u.z};
                                };
                                vrfusion_fbt::ChestPitchInput cin{};
                                cin.enabled = true;
                                cin.armsTracked = (st_lsh == NUI_SKELETON_POSITION_TRACKED && st_rsh == NUI_SKELETON_POSITION_TRACKED &&
                                                   st_lelbow == NUI_SKELETON_POSITION_TRACKED && st_relbow == NUI_SKELETON_POSITION_TRACKED);
                                cin.headTracked = (st_head == NUI_SKELETON_POSITION_TRACKED &&
                                                   skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_SPINE] == NUI_SKELETON_POSITION_TRACKED &&
                                                   skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_SHOULDER_CENTER] == NUI_SKELETON_POSITION_TRACKED);
                                cin.spine = toUnmirrored(chest);
                                cin.shoulderCenter = toUnmirrored(shCenter);
                                cin.leftShoulder = toUnmirrored(lshoulder);
                                cin.rightShoulder = toUnmirrored(rshoulder);
                                cin.leftElbow = toUnmirrored(lelbow);
                                cin.rightElbow = toUnmirrored(relbow);
                                cin.head = toUnmirrored(head);
                                const auto cres = vrfusion_fbt::EvaluateChestPitchGuard(cin);
                                if (cres.applied) {
                                    shUx = static_cast<float>(mirror ? -cres.shoulderUp.x : cres.shoulderUp.x);
                                    shUy = static_cast<float>(cres.shoulderUp.y);
                                    shUz = static_cast<float>(cres.shoulderUp.z);
                                }
                            }
                            chestQuat = MakeQuatFromAxes(shRx, shRy, shRz, shUx, shUy, shUz);
                            s_validChestQ = chestQuat;
                        } else {
                            chestQuat = s_validChestQ;
                        }

                        // 3. Left & Right Controllers (0 = Shoulder-Forearm-Hand, 1 = Hand-Wrist only)
                        int cmode = g_ctrlOrientMode.load();
                        auto calcCtrlRot = [&](size_t joint,const Vector4& sh, const Vector4& el, const Vector4& wr, const Vector4& ha, float& outFx, float& outFy, float& outFz, float& outUx, float& outUy, float& outUz) -> vr::HmdQuaternion_t {
                            auto forearm=vecOf(ha,el); float fx=forearm.x,fy=forearm.y,fz=forearm.z;
                            float fl = std::sqrt(fx*fx + fy*fy + fz*fz);
                            if (fl > 1e-4f) { fx /= fl; fy /= fl; fz /= fl; }
                            auto handDelta=vecOf(ha,wr); float wx=handDelta.x,wy=handDelta.y,wz=handDelta.z;
                            float wl = std::sqrt(wx*wx + wy*wy + wz*wz);
                            if (wl > 0.025f) {
                                wx /= wl; wy /= wl; wz /= wl;
                                if (cmode == 1) {
                                    fx = wx; fy = wy; fz = wz;
                                } else {
                                    fx = fx * 0.65f + wx * 0.35f;
                                    fy = fy * 0.65f + wy * 0.35f;
                                    fz = fz * 0.65f + wz * 0.35f;
                                }
                            }
                            outFx = fx; outFy = fy; outFz = fz;
                            const auto upperArm=vecOf(sh,el);
                            const float uLen = std::sqrt(upperArm.x*upperArm.x + upperArm.y*upperArm.y + upperArm.z*upperArm.z);
                            if (uLen > 1e-4f) { outUx=upperArm.x/uLen; outUy=upperArm.y/uLen; outUz=upperArm.z/uLen; }
                            else { outUx = 0.0f; outUy = 1.0f; outUz = 0.0f; }
                            return quatFromFwdUp(joint,fx, fy, fz, outUx * 0.35f + pelvFx * 0.1f, outUy * 0.35f + 0.65f, outUz * 0.35f + pelvFz * 0.1f);
                        };
                        float lFwdX=0, lFwdY=0, lFwdZ=0, lArmUx=0, lArmUy=0, lArmUz=0;
                        float rFwdX=0, rFwdY=0, rFwdZ=0, rArmUx=0, rArmUy=0, rArmUz=0;
                        vr::HmdQuaternion_t lrot = calcCtrlRot(0,lshoulder, lelbow, lwrist, lhand, lFwdX, lFwdY, lFwdZ, lArmUx, lArmUy, lArmUz);
                        vr::HmdQuaternion_t rrot = calcCtrlRot(1,rshoulder, relbow, rwrist, rhand, rFwdX, rFwdY, rFwdZ, rArmUx, rArmUy, rArmUz);

                        // 4. Left & Right Elbows
                        const auto lElbowUp=ElbowUpHint(lArmUx,lArmUy,lArmUz,pelvFx,pelvFz);
                        const auto rElbowUp=ElbowUpHint(rArmUx,rArmUy,rArmUz,pelvFx,pelvFz);
                        vr::HmdQuaternion_t lelbQuat = quatFromFwdUp(2,lFwdX + pelvFx * 0.15f, lFwdY, lFwdZ + pelvFz * 0.15f, lElbowUp.x,lElbowUp.y,lElbowUp.z);
                        vr::HmdQuaternion_t relbQuat = quatFromFwdUp(3,rFwdX + pelvFx * 0.15f, rFwdY, rFwdZ + pelvFz * 0.15f, rElbowUp.x,rElbowUp.y,rElbowUp.z);

                        // 5. Left & Right Feet (ankle -> foot direction + sanity check against backwards noise)
                        const auto lFootDelta=vecOf(lfoot,lankle), lShinDelta=vecOf(lknee,lankle);
                        float lfFx=lFootDelta.x,lfFy=lFootDelta.y,lfFz=lFootDelta.z;
                        float lShinLen=std::sqrt(lShinDelta.x*lShinDelta.x+lShinDelta.y*lShinDelta.y+lShinDelta.z*lShinDelta.z);
                        float lShinUx=(lShinLen>1e-4f)?(lShinDelta.x/lShinLen):0.0f;
                        float lShinUy=(lShinLen>1e-4f)?(lShinDelta.y/lShinLen):1.0f;
                        float lShinUz=(lShinLen>1e-4f)?(lShinDelta.z/lShinLen):0.0f;
                        float lfLen = std::sqrt(lfFx*lfFx + lfFy*lfFy + lfFz*lfFz);
                        bool lfValid = (lfLen > 0.04f) && ((lfFx * pelvFx + lfFy * pelvFy + lfFz * pelvFz) / lfLen > -0.2f);
                        vr::HmdQuaternion_t lfootQuat = lfValid
                            ? quatFromFwdUp(4,lfFx, lfFy, lfFz, lShinUx * 0.4f, lShinUy * 0.4f + 0.6f, lShinUz * 0.4f)
                            : quatFromFwdUp(4,pelvFx, pelvFy * 0.3f - 0.15f, pelvFz, lShinUx * 0.4f, lShinUy * 0.4f + 0.6f, lShinUz * 0.4f);

                        const auto rFootDelta=vecOf(rfoot,rankle), rShinDelta=vecOf(rknee,rankle);
                        float rfFx=rFootDelta.x,rfFy=rFootDelta.y,rfFz=rFootDelta.z;
                        float rShinLen=std::sqrt(rShinDelta.x*rShinDelta.x+rShinDelta.y*rShinDelta.y+rShinDelta.z*rShinDelta.z);
                        float rShinUx=(rShinLen>1e-4f)?(rShinDelta.x/rShinLen):0.0f;
                        float rShinUy=(rShinLen>1e-4f)?(rShinDelta.y/rShinLen):1.0f;
                        float rShinUz=(rShinLen>1e-4f)?(rShinDelta.z/rShinLen):0.0f;
                        float rfLen = std::sqrt(rfFx*rfFx + rfFy*rfFy + rfFz*rfFz);
                        bool rfValid = (rfLen > 0.04f) && ((rfFx * pelvFx + rfFy * pelvFy + rfFz * pelvFz) / rfLen > -0.2f);
                        vr::HmdQuaternion_t rfootQuat = rfValid
                            ? quatFromFwdUp(5,rfFx, rfFy, rfFz, rShinUx * 0.4f, rShinUy * 0.4f + 0.6f, rShinUz * 0.4f)
                            : quatFromFwdUp(5,pelvFx, pelvFy * 0.3f - 0.15f, pelvFz, rShinUx * 0.4f, rShinUy * 0.4f + 0.6f, rShinUz * 0.4f);

                        // 6. Left & Right Knees (thigh up + normalized pelvis/shin forward)
                        const auto lThighDelta=vecOf(lhip,lknee);
                        float lkUx=lThighDelta.x,lkUy=lThighDelta.y,lkUz=lThighDelta.z;
                        float lkFx=lShinUx*0.4f+pelvFx*0.7f;
                        float lkFy=pelvFy*0.7f;
                        float lkFz=lShinUz*0.4f+pelvFz*0.7f;
                        vr::HmdQuaternion_t lkneeQuat = quatFromFwdUp(6,lkFx, lkFy, lkFz, lkUx, lkUy, lkUz);

                        const auto rThighDelta=vecOf(rhip,rknee);
                        float rkUx=rThighDelta.x,rkUy=rThighDelta.y,rkUz=rThighDelta.z;
                        float rkFx=rShinUx*0.4f+pelvFx*0.7f;
                        float rkFy=pelvFy*0.7f;
                        float rkFz=rShinUz*0.4f+pelvFz*0.7f;
                        vr::HmdQuaternion_t rkneeQuat = quatFromFwdUp(7,rkFx, rkFy, rkFz, rkUx, rkUy, rkUz);

                        const auto headP=pointOf(head), lhandP=pointOf(lhand), rhandP=pointOf(rhand);
                        float hx=headP.x,hy=headP.y,hz=headP.z;
                        float lhx=lhandP.x,lhy=lhandP.y,lhz=lhandP.z;
                        float rhx=rhandP.x,rhy=rhandP.y,rhz=rhandP.z;

                        const bool headMeasured = HasMeasuredHeadPosition(st_head == NUI_SKELETON_POSITION_TRACKED, hx, hy, hz);
                        if (headMeasured) {
                            lastMeasuredRadarHeadMs = skeletonSampleMs; lastRadarMirror=mirror; lastRadarCenterZ=frameCenterZ;
                            // Remember exactly the measured plane used to project this head.
                            lastRadarHeadFloorMs = floorBasis.measured ? lastMeasuredFloorMs : 0;
                            memcpy(lastRadarHeadPlane, s_lastFloorPlane, sizeof(lastRadarHeadPlane));
                            // Store physical floor-relative heights so FLOOR CLOSE matches the unshifted depth grid.
                            radarSkeleton.Observe({hx, hy - heightOffset, hz}, {lhx, lhy - heightOffset, lhz},
                                st_lhand == NUI_SKELETON_POSITION_TRACKED, {rhx, rhy - heightOffset, rhz},
                                st_rhand == NUI_SKELETON_POSITION_TRACKED);
                        }

                        if(headMeasured) {
                            // Role/mirror changes and pending physical camera motion must not be extrapolated.
                            std::optional<uint64_t> velocityTiltGeneration;
                            if (alignOptIn) {
                                if (alignmentFrameCurrent && tiltBeforeFrame && tiltBeforeFrame == tiltAtReceipt &&
                                    tiltBeforeFrame == g_kinectTiltMailbox.StableGeneration())
                                    velocityTiltGeneration=tiltBeforeFrame;
                                // Same-angle queue/complete also changes the epoch:
                                // never derive velocity across unrelated camera samples.
                                if (!velocityTiltGeneration || headMotionTiltGeneration != velocityTiltGeneration)
                                    headMotion.Reset();
                                headMotionTiltGeneration=velocityTiltGeneration;
                            }
                            auto velocity=headMotion.Observe(rawHead,floorBasis,mirror,skel.dwTrackingID,
                                g_kinectTiltAngle.load(),!frameFlipped&&motionStableAtSample&&g_kinectTiltMailbox.MotionStable() &&
                                (!alignOptIn || velocityTiltGeneration.has_value()),skeletonSampleMs);
                            if (alignOptIn && (!velocityTiltGeneration ||
                                velocityTiltGeneration != g_kinectTiltMailbox.StableGeneration())) {
                                velocityTiltGeneration.reset();
                                headMotionTiltGeneration.reset();
                                headMotion.Reset();
                                velocity={};
                            }
                            if(g_hmd) g_hmd->UpdatePosition(hx,hy,hz,velocity,skeletonSampleMs,velocityTiltGeneration);
                        } else {
                            headMotion.Reset();if(g_hmd)g_hmd->HoldHeadVelocity();
                        }

                        // P6: a later host receipt cannot renew an old SDK frame.
                        // Same-angle camera moves also retire the measured pair.
                        if (g_optInCoupledHandsGuard.load(std::memory_order_relaxed)) {
                            coupledHandsGuard.BeginFrame(alignmentFrameCurrent && shadowTiltBefore &&
                                shadowTiltBefore == shadowTiltAtReceipt &&
                                shadowTiltBefore == g_kinectTiltMailbox.StableGeneration(),
                                shadowTiltBefore.value_or(0));
                        }
                        bool ctrlLeftInferred = (st_lhand == NUI_SKELETON_POSITION_INFERRED);
                        bool ctrlRightInferred = (st_rhand == NUI_SKELETON_POSITION_INFERRED);
                        if (!guardRoomStable) {
                            coupledHandsGuard.Reset();
                        } else if (g_optInCoupledHandsGuard.load(std::memory_order_relaxed) &&
                                   KinectObservationFresh(skeletonSampleMs,GetTickCount64(),100) &&
                                   st_lhand != NUI_SKELETON_POSITION_NOT_TRACKED &&
                                   st_rhand != NUI_SKELETON_POSITION_NOT_TRACKED) {
                            vrfusion_fbt::CoupledHandsInput hin{};
                            hin.enabled = true;
                            hin.timestampMs = skeletonSampleMs;
                            hin.left = {lhx, lhy, lhz};
                            hin.right = {rhx, rhy, rhz};
                            hin.leftConfident = (st_lhand == NUI_SKELETON_POSITION_TRACKED);
                            hin.rightConfident = (st_rhand == NUI_SKELETON_POSITION_TRACKED);
                            const auto hout = coupledHandsGuard.Observe(hin);
                            if (hout.isFresh && hout.coupled &&
                                KinectObservationFresh(skeletonSampleMs,GetTickCount64(),100)) {
                                // A coupled output may synthesize only one hand. Preserve
                                // the SDK-tracked counterpart's coordinates and provenance.
                                if (hout.leftSynthetic && !hin.leftConfident) {
                                    lhx = static_cast<float>(hout.left.x);
                                    lhy = static_cast<float>(hout.left.y);
                                    lhz = static_cast<float>(hout.left.z);
                                    ctrlLeftInferred = true;
                                }
                                if (hout.rightSynthetic && !hin.rightConfident) {
                                    rhx = static_cast<float>(hout.right.x);
                                    rhy = static_cast<float>(hout.right.y);
                                    rhz = static_cast<float>(hout.right.z);
                                    ctrlRightInferred = true;
                                }
                            }
                        } else {
                            coupledHandsGuard.Reset();
                        }
                        if (g_ctrlLeft) {
                            if (st_lhand == NUI_SKELETON_POSITION_NOT_TRACKED) {
                                if(frameFlipped) g_ctrlLeft->InvalidatePoseBaseline();
                                else g_ctrlLeft->HoldPoseZeroVel();
                            }
                            else if (frameFlipped) g_ctrlLeft->ResetPose(lhx, lhy, lhz, (float)lrot.w, (float)lrot.x, (float)lrot.y, (float)lrot.z);
                            else g_ctrlLeft->UpdatePose(lhx, lhy, lhz, (float)lrot.w, (float)lrot.x, (float)lrot.y, (float)lrot.z, ctrlLeftInferred, guardRoomStable ? skeletonSampleMs : 0);
                        }
                        if (g_ctrlRight) {
                            if (st_rhand == NUI_SKELETON_POSITION_NOT_TRACKED) {
                                if(frameFlipped) g_ctrlRight->InvalidatePoseBaseline();
                                else g_ctrlRight->HoldPoseZeroVel();
                            }
                            else if (frameFlipped) g_ctrlRight->ResetPose(rhx, rhy, rhz, (float)rrot.w, (float)rrot.x, (float)rrot.y, (float)rrot.z);
                            else g_ctrlRight->UpdatePose(rhx, rhy, rhz, (float)rrot.w, (float)rrot.x, (float)rrot.y, (float)rrot.z, ctrlRightInferred, guardRoomStable ? skeletonSampleMs : 0);
                        }

                        // Physical tracked points only; profile never alters room origin, HMD or controllers.
                        const auto tracked = [](auto state) { return state == NUI_SKELETON_POSITION_TRACKED; };
                        const bool hipMeasured = tracked(skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HIP_CENTER]);
                        const bool chestMeasured = tracked(skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_SPINE]);
                        const bool shoulderCenterMeasured = tracked(skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_SHOULDER_CENTER]);
                        const Vector4 joints[] = {hip,chest,lfoot,rfoot,lknee,rknee,lelbow,relbow};
                        const Vector4 proximal[] = {chest,shCenter,lankle,rankle,lhip,rhip,lshoulder,rshoulder};
                        const bool measured[] = {hipMeasured && chestMeasured, chestMeasured && shoulderCenterMeasured,
                            tracked(st_lfoot) && tracked(st_lankle), tracked(st_rfoot) && tracked(st_rankle),
                            tracked(st_lknee) && tracked(st_lhip), tracked(st_rknee) && tracked(st_rhip),
                            tracked(st_lelbow) && tracked(st_lsh), tracked(st_relbow) && tracked(st_rsh)};
                        vrfusion::FbtProfile profile{};
                        vrfusion::FbtOffsets offsets{};
                        uint64_t offsetRevision=0;
                        auto upright = [&](const Vector4& p) { const auto v=pointOf(p); return vrfusion::FbtPoint3{v.x,v.y,v.z}; };
                        {
                            std::unique_lock<std::mutex> sensorLock(g_kinectSensorMutex);
                            std::unique_lock<std::mutex> lock(g_fbtMutex);
                            if (g_fbtAuto.AcceptsFrame(CurrentFbtRouteLocked(),autoFrameGeneration)) {
                                vrfusion::FbtLengths lengths{};
                                // The upper-arm fit does not depend on hand visibility (a controller or
                                // phone can occlude hands). Only the segments actually calibrated matter.
                                bool valid = !g_kinectSeated && !g_pendingSeatedChange.load() &&
                                    guardRoomStable && headMeasured;
                                vrfusion::FbtAutoPose physical{};
                                physical.head=upright(head);physical.mirror=mirror;physical.swapped=s_isFacingBack;
                                for (size_t jointIndex=0;jointIndex<8;jointIndex++) {
                                    if (!vrfusion::FbtAutoPhysicalRole(jointIndex,g_fbtAuto.avatarMode)) continue;
                                    valid = valid && measured[jointIndex];
                                    physical.joints[jointIndex]=upright(joints[jointIndex]);
                                    physical.proximal[jointIndex]=upright(proximal[jointIndex]);
                                    if(g_fbtAuto.avatarMode || jointIndex==1 || jointIndex>=4)
                                        lengths[jointIndex]=vrfusion::FbtLength(joints[jointIndex],proximal[jointIndex]);
                                }
                                vrfusion::FbtAvatarPose avatarPose{};
                                if (g_fbtAuto.avatarMode) valid=valid && vrfusion::FbtNormalisePose(physical.head,physical.joints[0],
                                    physical.proximal[6],physical.proximal[7],physical.joints,physical.proximal,avatarPose);
                                vrfusion::FbtProfile candidate = g_fbtProfile;
                                if(AcceptFbtAutoFrameLocked(autoFrameGeneration,skeletonSampleMs,valid,lengths,candidate,physical,g_fbtAuto.avatarMode?&avatarPose:nullptr)) {
                                    const uint64_t revision=BeginFbtProfileWriteLocked();
                                    lock.unlock();sensorLock.unlock();
                                    SaveFbtAutoCandidate(candidate,revision,autoFrameGeneration);
                                    lock.lock();
                                }
                            }
                            profile = g_fbtProfile; offsets=g_fbtOffsets; offsetRevision=g_fbtOffsetRevision;
                        }
                        const bool jointMeasured[]={hipMeasured,chestMeasured,tracked(st_lfoot),tracked(st_rfoot),
                            tracked(st_lknee),tracked(st_rknee),tracked(st_lelbow),tracked(st_relbow)};
                        auto unmirrored=[&](const Vector4& p) {
                            const auto v=vrfusion::KinectUnmirroredRoomPoint(floorBasis,
                                {p.x,p.y,p.z},frameCenterZ,heightOffset);
                            return vrfusion::FbtPoint3{static_cast<float>(v.x),static_cast<float>(v.y),static_cast<float>(v.z)};
                        };
                        vrfusion::FbtFrame pelvisFrame{},chestFrame{};
                        using vrfusion::FbtSub; using vrfusion::FbtMul;
                        const bool pelvisValid=hipMeasured && chestMeasured && tracked(st_lhip) && tracked(st_rhip) &&
                            vrfusion::BuildFbtFrame(FbtSub(unmirrored(rhip),unmirrored(lhip)),FbtSub(unmirrored(chest),unmirrored(hip)),pelvisFrame);
                        const bool chestValid=chestMeasured && shoulderCenterMeasured && tracked(st_lsh) && tracked(st_rsh) &&
                            vrfusion::BuildFbtFrame(FbtSub(unmirrored(rshoulder),unmirrored(lshoulder)),FbtSub(unmirrored(shCenter),unmirrored(chest)),chestFrame);
                        std::array<vrfusion::FbtFrame,8> axes{};
                        axes[0]=pelvisFrame; axes[1]=chestFrame;
                        const bool axisValid[]={measured[0]&&pelvisValid,measured[1]&&chestValid,
                            measured[2]&&pelvisValid&&vrfusion::SwingFbtFrame(pelvisFrame,pelvisFrame.forward,FbtSub(unmirrored(lfoot),unmirrored(lankle)),axes[2]),
                            measured[3]&&pelvisValid&&vrfusion::SwingFbtFrame(pelvisFrame,pelvisFrame.forward,FbtSub(unmirrored(rfoot),unmirrored(rankle)),axes[3]),
                            measured[4]&&pelvisValid&&vrfusion::SwingFbtFrame(pelvisFrame,pelvisFrame.up,FbtSub(unmirrored(lhip),unmirrored(lknee)),axes[4]),
                            measured[5]&&pelvisValid&&vrfusion::SwingFbtFrame(pelvisFrame,pelvisFrame.up,FbtSub(unmirrored(rhip),unmirrored(rknee)),axes[5]),
                            measured[6]&&chestValid&&vrfusion::SwingFbtFrame(chestFrame,FbtMul(chestFrame.right,-1.f),FbtSub(unmirrored(lelbow),unmirrored(lshoulder)),axes[6]),
                            measured[7]&&chestValid&&vrfusion::SwingFbtFrame(chestFrame,chestFrame.right,FbtSub(unmirrored(relbow),unmirrored(rshoulder)),axes[7])};
                        FbtDiagnosticSample diagnostic{}; diagnostic.time=GetTickCount64(); diagnostic.swapped=s_isFacingBack; diagnostic.mirror=mirror;
                        std::array<vrfusion::FbtPoint3,8> points{};
                        bool placementChanged[8]{};
                        for(size_t jointIndex=0;jointIndex<8;jointIndex++) {
                            const auto base=unmirrored(measured[jointIndex]?vrfusion::FbtPoint(joints[jointIndex],proximal[jointIndex],profile[jointIndex]):joints[jointIndex]);
                            bool applied=false;
                            points[jointIndex]=vrfusion::ApplyFbtOffset(base,offsets[jointIndex],axes[jointIndex],axisValid[jointIndex]&&jointMeasured[jointIndex],applied,mirror);
                            const unsigned bit=1u<<jointIndex;
                            if(jointMeasured[jointIndex]&&vrfusion::FbtFinite(points[jointIndex])&&(jointIndex<2||jointIndex>5||!g_kinectSeated)) {
                                diagnostic.joints|=bit; diagnostic.positions[jointIndex]=points[jointIndex];
                                if(measured[jointIndex]) diagnostic.segments|=bit;
                                if(axisValid[jointIndex]) diagnostic.frames|=bit;
                                if(applied) diagnostic.applied|=bit;
                                if(!profile[jointIndex]||measured[jointIndex]||vrfusion::HasFbtOffset(offsets[jointIndex])||lastOffsets[jointIndex]!=offsets[jointIndex]) diagnostic.targets|=bit;
                            }
                            placementChanged[jointIndex]=lastProfile[jointIndex]!=profile[jointIndex] ||
                                lastOffsets[jointIndex]!=offsets[jointIndex] || ((lastAppliedOffsets&bit)!=(diagnostic.applied&bit))
                                || lastRoleMirror!=mirror || lastRoleSwapped!=s_isFacingBack;
                        }
                        lastProfile=profile; lastOffsets=offsets; lastAppliedOffsets=diagnostic.applied; lastRoleMirror=mirror; lastRoleSwapped=s_isFacingBack;
                        const auto waistP=points[0], chestP=points[1], lfP=points[2], rfP=points[3],
                            lkP=points[4], rkP=points[5], leP=points[6], reP=points[7];
                        const auto configured=[&](size_t i){return vrfusion::HasFbtOffset(offsets[i]);};
                        const auto fresh=[&](size_t i){return (diagnostic.joints&(1u<<i))!=0;};
                        // A tracker placed on a proximal segment follows that segment's rotation.
                        auto makeProximalQuat = [&](size_t i, vr::HmdQuaternion_t legacy) {
                            if (!measured[i]) {jointRollMemory[8+i]={};return legacy;}
                            const auto v=vecOf(proximal[i],joints[i]);
                            return quatFromFwdUp(8+i,pelvFx, pelvFy, pelvFz,v.x,v.y,v.z);
                        };
                        auto proximalQuat = [&](size_t i, vr::HmdQuaternion_t legacy) {
                            if(!profile[i]) {jointRollMemory[8+i]={};return legacy;}
                            return makeProximalQuat(i,legacy);
                        };
                        // Begin/Release may race the SDK call or the following pose calculations.
                        if(AcceptFbtFrame(frameGeneration)) {
                            vrfusion::FbtFreezeFrame sample{};
                            sample.axes=axes;sample.mirror=mirror;sample.swapped=s_isFacingBack;
                            const vr::HmdQuaternion_t legacy[]={waistQuat,chestQuat,lfootQuat,rfootQuat,lkneeQuat,rkneeQuat,lelbQuat,relbQuat};
                            bool valid=!g_kinectSeated && !s_isFacingBack && headMeasured && pelvisValid && chestValid
                                && hipConf>.5f && chestConf>.5f && std::abs(chestFrame.right.x)>.8f;
                            const auto armL=FbtSub(unmirrored(lelbow),unmirrored(lshoulder));
                            const auto armR=FbtSub(unmirrored(relbow),unmirrored(rshoulder));
                            valid=valid && std::abs(armL.y)<.19f && std::abs(armR.y)<.19f
                                && vrfusion::FbtDot(armL,chestFrame.right)<-.10f && vrfusion::FbtDot(armR,chestFrame.right)>.10f;
                            auto copyQ=[](vr::HmdQuaternion_t q) {return vrfusion::FbtQuaternion{q.w,q.x,q.y,q.z};};
                            for(size_t jointIndex=0;jointIndex<8;jointIndex++) {
                                sample.joints[jointIndex]=unmirrored(joints[jointIndex]); sample.proximal[jointIndex]=unmirrored(proximal[jointIndex]);
                                sample.legacyOrientation[jointIndex]=copyQ(legacy[jointIndex]);
                                sample.proximalOrientation[jointIndex]=copyQ(jointIndex>=4?makeProximalQuat(jointIndex,legacy[jointIndex]):legacy[jointIndex]);
                                valid=valid&&jointMeasured[jointIndex]&&measured[jointIndex]&&axisValid[jointIndex];
                            }
                            bool liveHead=false;
                            if(g_hmd&&g_ctrlLeft&&g_ctrlRight) {
                                const auto h=g_hmd->GetLivePose(&liveHead);
                                sample.desktop[0]={{float(h.vecPosition[0]),float(h.vecPosition[1]),float(h.vecPosition[2])},copyQ(h.qRotation)};
                                const auto lp=g_ctrlLeft->GetPose(), rp=g_ctrlRight->GetPose();
                                sample.desktop[1]={{float(lp.vecPosition[0]),float(lp.vecPosition[1]),float(lp.vecPosition[2])},copyQ(lp.qRotation)};
                                sample.desktop[2]={{float(rp.vecPosition[0]),float(rp.vecPosition[1]),float(rp.vecPosition[2])},copyQ(rp.qRotation)};
                                const bool leftFresh=st_lhand!=NUI_SKELETON_POSITION_NOT_TRACKED&&lp.poseIsValid&&lp.deviceIsConnected;
                                const bool rightFresh=st_rhand!=NUI_SKELETON_POSITION_NOT_TRACKED&&rp.poseIsValid&&rp.deviceIsConnected;
                                sample.desktopMask=(liveHead&&headMeasured?1u:0u)|(leftFresh?2u:0u)|(rightFresh?4u:0u);
                                sample.desktopValid=sample.desktopMask==7;
                            }
                            vrfusion::FbtAvatarPose unused{};
                            valid=valid&&vrfusion::FbtNormalisePose(unmirrored(head),unmirrored(hip),unmirrored(lshoulder),unmirrored(rshoulder),sample.joints,sample.proximal,unused);
                            AcceptFbtFrame(frameGeneration,&sample,diagnostic.time,valid);
                        }
                        vrfusion::FbtPoint3 waistOut = waistP;
                        bool waistInferred = configured(0) ? false : (hipConf < 0.5f);
                        bool waistChairSitActive = false;
                        if (!g_optInChairSitGuard.load(std::memory_order_relaxed) || !guardRoomStable ||
                            !floorBasis.measured || !KinectObservationFresh(lastMeasuredFloorMs,skeletonSampleMs,vrfusion::kMaxFloorAgeMs) ||
                            configured(0) || placementChanged[0] || g_kinectSeated ||
                            !chairSitSession.SyncHeightOffset(heightOffset)) {
                            resetChairSit();
                        } else if (!headMeasured || !KinectObservationFresh(skeletonSampleMs,GetTickCount64(),100)) {
                            // Current posture is unknown, but a qualified
                            // standing reference for this body/room remains.
                            chairSitSession.InterruptPosture();
                        } else {
                            const bool p2HipConf = (hipConf > 0.5f) && fresh(0);
                            if (p2HipConf) {
                                chairSitSession.RememberConfidentPelvis({waistP.x,waistP.y,waistP.z},skeletonSampleMs);
                            }
                            auto toSitV = [](const Vector4& v) -> vrfusion_fbt::SitVec3d { return {v.x, v.y, v.z}; };
                            const auto lKneeFlex = vrfusion_fbt::ComputeSegmentBendDeg(
                                toSitV(lhip), toSitV(lknee), toSitV(lknee), toSitV(lankle));
                            const auto rKneeFlex = vrfusion_fbt::ComputeSegmentBendDeg(
                                toSitV(rhip), toSitV(rknee), toSitV(rknee), toSitV(rankle));
                            const auto shCP2 = pointOf(shCenter);
                            const auto rawPelvisP2 = pointOf(hip);
                            const double tUx = shCP2.x - rawPelvisP2.x, tUy = shCP2.y - rawPelvisP2.y, tUz = shCP2.z - rawPelvisP2.z;
                            const double tLen = std::hypot(std::hypot(tUx, tUy), tUz);
                            const double torsoPitch = (std::isfinite(tLen) && tLen > 0.05)
                                ? std::acos(std::clamp(tUy / tLen, -1.0, 1.0)) * 57.2957795130823208768 : 90.0;
                            const bool hipsAndKneesOk = tracked(st_lhip) && tracked(st_rhip) && tracked(st_lknee) && tracked(st_rknee);
                            const bool anklesOk = tracked(st_lankle) && tracked(st_rankle);
                            const bool leftKneeMeasured=tracked(st_lhip)&&tracked(st_lknee)&&tracked(st_lankle)&&lKneeFlex.has_value();
                            const bool rightKneeMeasured=tracked(st_rhip)&&tracked(st_rknee)&&tracked(st_rankle)&&rKneeFlex.has_value();
                            const bool torsoOk = hipMeasured && shoulderCenterMeasured;
                            // Physical floor evidence must not depend on avatar placement/offsets.
                            const double leftFootFloorY=pointOf(lfoot).y-heightOffset;
                            const double rightFootFloorY=pointOf(rfoot).y-heightOffset;
                            const bool feetBothMeasured=tracked(st_lfoot)&&tracked(st_rfoot)&&
                                std::isfinite(leftFootFloorY)&&std::isfinite(rightFootFloorY);
                            const bool leftFootGrounded=vrfusion_fbt::ChairFootGrounded(tracked(st_lfoot),leftFootFloorY);
                            const bool rightFootGrounded=vrfusion_fbt::ChairFootGrounded(tracked(st_rfoot),rightFootFloorY);
                            const bool feetGrounded=leftFootGrounded || rightFootGrounded;
                            const double physicalHeadY = hy-heightOffset;
                            chairSitSession.MaybeSeedStanding(skeletonSampleMs, g_kinectSeated, headMeasured, torsoOk,
                                hipsAndKneesOk, anklesOk, lKneeFlex, rKneeFlex,
                                leftFootGrounded && rightFootGrounded, physicalHeadY, torsoPitch);
                            if (chairSitSession.standingHeadM > 0.9 && headMeasured) {
                                vrfusion_fbt::ChairSitInput sin{};
                                sin.enabled = true;
                                sin.mode = vrfusion_fbt::TrackingPostureMode::SeatedFull;
                                sin.timestampMs = skeletonSampleMs;
                                sin.standingHeadHeightM = chairSitSession.standingHeadM;
                                sin.head = {hx, physicalHeadY, hz};
                                sin.shoulderCenter = {shCP2.x, shCP2.y, shCP2.z};
                                sin.spine = {chestP.x, chestP.y, chestP.z};
                                sin.pelvis = {waistP.x, waistP.y, waistP.z};
                                sin.pelvisConfident = p2HipConf;
                                sin.torsoTracked = torsoOk;
                                sin.leftKneeMeasured = leftKneeMeasured;
                                sin.rightKneeMeasured = rightKneeMeasured;
                                sin.feetGrounded = feetGrounded;
                                sin.feetBothMeasured = feetBothMeasured;
                                sin.leftKneeFlexDeg = lKneeFlex.value_or(0.0);
                                sin.rightKneeFlexDeg = rKneeFlex.value_or(0.0);
                                sin.torsoForwardPitchDeg = torsoPitch;
                                const auto fallback = chairSitSession.FreshConfidentPelvis(skeletonSampleMs);
                                sin.kinematicPelvisFallback = fallback.value_or(vrfusion_fbt::SitVec3d{});
                                sin.hasKinematicFallback = fallback.has_value();
                                const auto sdec = chairSitSession.guard.Observe(sin);
                                if (sdec.isFresh && !p2HipConf && sdec.pelvisWeight < 0.999 &&
                                    KinectObservationFresh(skeletonSampleMs,GetTickCount64(),100)) {
                                    waistOut = {static_cast<float>(sdec.pelvis.x),
                                                static_cast<float>(sdec.pelvis.y),
                                                static_cast<float>(sdec.pelvis.z)};
                                    waistInferred = true;
                                    waistChairSitActive = true;
                                }
                            }
                        }
                        // B2 torso confidence guard (default-OFF; preserves legacy and P2 chair-sit priority)
                        bool waistGuardApplied = false, chestGuardApplied = false;
                        const bool torsoOptIn = g_optInTorsoConfidence.load(std::memory_order_relaxed);
                        if (torsoOptIn) {
                            const auto toTorsoKind = [](auto state) {
                                return state == NUI_SKELETON_POSITION_TRACKED ? vrfusion_fbt::JointTrackKind::Tracked
                                    : (state == NUI_SKELETON_POSITION_INFERRED ? vrfusion_fbt::JointTrackKind::Inferred
                                                                               : vrfusion_fbt::JointTrackKind::NotTracked);
                            };
                            const auto minKind = [](vrfusion_fbt::JointTrackKind a, vrfusion_fbt::JointTrackKind b) {
                                return static_cast<uint8_t>(a) < static_cast<uint8_t>(b) ? a : b;
                            };
                            // Match exact unique raw body from rawConfidenceFrame before SDK smoothing.
                            using RawTorsoSkel = std::decay_t<decltype(rawConfidenceFrame.SkeletonData[0])>;
                            const RawTorsoSkel* rawTorso = [&]() -> const RawTorsoSkel* {
                                if (skel.dwTrackingID == 0) return nullptr;
                                const RawTorsoSkel* match = nullptr;
                                int matches = 0;
                                for (int ri = 0; ri < NUI_SKELETON_COUNT; ++ri) {
                                    const auto& cand = rawConfidenceFrame.SkeletonData[ri];
                                    if (cand.eTrackingState == NUI_SKELETON_TRACKED && cand.dwTrackingID != 0 &&
                                        cand.dwTrackingID == skel.dwTrackingID) {
                                        match = &cand;
                                        ++matches;
                                    }
                                }
                                return matches == 1 ? match : nullptr;
                            }();
                            const auto smHipKind = toTorsoKind(skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HIP_CENTER]);
                            const auto smSpineKind = toTorsoKind(skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_SPINE]);
                            const auto rawFinite = [](const Vector4& p) {
                                return std::isfinite(p.x) && std::isfinite(p.y) && std::isfinite(p.z);
                            };
                            const auto rawHipKind = rawTorso && rawFinite(rawTorso->SkeletonPositions[NUI_SKELETON_POSITION_HIP_CENTER])
                                ? toTorsoKind(rawTorso->eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_HIP_CENTER])
                                : vrfusion_fbt::JointTrackKind::NotTracked;
                            const auto rawSpineKind = rawTorso && rawFinite(rawTorso->SkeletonPositions[NUI_SKELETON_POSITION_SPINE])
                                ? toTorsoKind(rawTorso->eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_SPINE])
                                : vrfusion_fbt::JointTrackKind::NotTracked;
                            const bool torsoFloorOk = floorBasis.measured &&
                                KinectObservationFresh(lastMeasuredFloorMs, skeletonSampleMs, vrfusion::kMaxFloorAgeMs);
                            const bool torsoTiltOk = motionStableAtSample && shadowTiltBefore &&
                                shadowTiltBefore == shadowTiltAtReceipt &&
                                shadowTiltBefore == g_kinectTiltMailbox.StableGeneration();
                            const bool torsoFreshOk = alignmentFrameCurrent &&
                                KinectObservationFresh(skeletonSampleMs, GetTickCount64(), 100);
                            const auto rawRoomPoint = [&](const Vector4& p) {
                                // Preserve malformed raw evidence for the shared
                                // torso-chain gate, rather than laundering it
                                // through any coordinate transform/fallback.
                                return rawFinite(p) ? unmirrored(p) : vrfusion::FbtPoint3{p.x, p.y, p.z};
                            };
                            const auto uHip = rawTorso ? rawRoomPoint(rawTorso->SkeletonPositions[NUI_SKELETON_POSITION_HIP_CENTER]) : vrfusion::FbtPoint3{};
                            const auto uSpine = rawTorso ? rawRoomPoint(rawTorso->SkeletonPositions[NUI_SKELETON_POSITION_SPINE]) : vrfusion::FbtPoint3{};
                            vrfusion_fbt::TorsoConfidenceInput tin{};
                            tin.enabled = true;
                            tin.frameFresh = torsoFreshOk;
                            tin.roomStable = guardRoomStable;
                            tin.floorValid = torsoFloorOk;
                            tin.tiltStable = torsoTiltOk;
                            tin.seated = shadowSeated || g_kinectSeated.load() || g_pendingSeatedChange.load();
                            tin.freezeActive = g_fbtFreezeActive.load();
                            tin.mirror = mirror;
                            tin.swapped = s_isFacingBack;
                            tin.trackingId = skel.dwTrackingID;
                            tin.lossEpoch = g_torsoLossEpoch.load(std::memory_order_relaxed);
                            tin.tiltGeneration = shadowTiltBefore.value_or(0);
                            tin.timestampMs = skeletonSampleMs;
                            tin.floorY = static_cast<double>(heightOffset);
                            tin.rawHip = {uHip.x, uHip.y, uHip.z};
                            tin.rawSpine = {uSpine.x, uSpine.y, uSpine.z};
                            tin.hipKind = rawHipKind;
                            tin.spineKind = rawSpineKind;
                            tin.waistPos = {waistOut.x, waistOut.y, waistOut.z};
                            tin.chestPos = {chestP.x, chestP.y, chestP.z};
                            tin.waistKind = rawTorso ? minKind(minKind(rawHipKind, smHipKind),
                                waistInferred ? vrfusion_fbt::JointTrackKind::Inferred : vrfusion_fbt::JointTrackKind::Tracked)
                                                     : vrfusion_fbt::JointTrackKind::NotTracked;
                            tin.chestKind = rawTorso ? minKind(minKind(rawSpineKind, smSpineKind),
                                chestConf < 0.5f ? vrfusion_fbt::JointTrackKind::Inferred : vrfusion_fbt::JointTrackKind::Tracked)
                                                     : vrfusion_fbt::JointTrackKind::NotTracked;
                            tin.waistBypass = configured(0) || placementChanged[0] ||
                                waistChairSitActive || chairSitSession.guard.IsChairSitActive() ||
                                (profile[0] && !measured[0]);
                            tin.chestBypass = configured(1) || placementChanged[1] ||
                                (profile[1] && !measured[1]);
                            const auto tout = torsoConfidenceGuard.Update(tin);
                            if (tout.valid) {
                                if (tout.duplicate) {
                                    // Suppress duplicate publication only when NOT bypassed so
                                    // config/placement/profile/P2 handoffs run immediately.
                                    waistGuardApplied = !tout.waist.bypassed;
                                    chestGuardApplied = !tout.chest.bypassed;
                                } else {
                                    if (tout.waist.apply && g_trackerWaist) {
                                        waistGuardApplied = true;
                                        const auto& d = tout.waist.decision;
                                        g_trackerWaist->UpdateGuardedTorso(skeletonSampleMs,
                                            d.position.x, d.position.y, d.position.z,
                                            waistQuat, d.state, d.isMeasured, d.isSynthetic);
                                    }
                                    if (tout.chest.apply && g_trackerChest) {
                                        chestGuardApplied = true;
                                        const auto& d = tout.chest.decision;
                                        g_trackerChest->UpdateGuardedTorso(skeletonSampleMs,
                                            d.position.x, d.position.y, d.position.z,
                                            chestQuat, d.state, d.isMeasured, d.isSynthetic);
                                    }
                                }
                            } else if (!tin.seated && !tin.freezeActive) {
                                // An invalid guard context is a retired observation,
                                // not permission to refresh the old 1150ms legacy lease.
                                // Explicit per-joint bypasses still win immediately.
                                if (!tin.waistBypass && g_trackerWaist) {
                                    waistGuardApplied = true;
                                    g_trackerWaist->UpdateGuardedTorso(skeletonSampleMs, 0, 0, 0, waistQuat,
                                        vrfusion_fbt::JointState::Lost, false, false);
                                }
                                if (!tin.chestBypass && g_trackerChest) {
                                    chestGuardApplied = true;
                                    g_trackerChest->UpdateGuardedTorso(skeletonSampleMs, 0, 0, 0, chestQuat,
                                        vrfusion_fbt::JointState::Lost, false, false);
                                }
                            }
                        } else {
                            torsoConfidenceGuard.Reset();
                        }
                        if (!waistGuardApplied) {
                        if (torsoOptIn && g_trackerWaist) g_trackerWaist->LeaveGuardedTorso();
                        // Legacy waist publication
                        if (g_trackerWaist) {
                            if ((configured(0)||placementChanged[0])&&!fresh(0)) g_trackerWaist->InvalidateOffsetPose();
                            else if (!configured(0) && !placementChanged[0] && profile[0] && !measured[0]) g_trackerWaist->HoldPoseZeroVel();
                            else g_trackerWaist->UpdatePose(skeletonSampleMs,waistOut.x,waistOut.y,waistOut.z,waistQuat,true,waistInferred,placementChanged[0],configured(0));
                        }
                        }
                        if (!chestGuardApplied) {
                        if (torsoOptIn && g_trackerChest) g_trackerChest->LeaveGuardedTorso();
                        if (g_trackerChest) {
                            if ((configured(1)||placementChanged[1])&&!fresh(1)) g_trackerChest->InvalidateOffsetPose();
                            else if (!configured(1) && !placementChanged[1] && profile[1] && !measured[1]) g_trackerChest->HoldPoseZeroVel();
                            else g_trackerChest->UpdatePose(skeletonSampleMs,chestP.x,chestP.y,chestP.z,chestQuat,true,configured(1)?false:chestConf < 0.5f,placementChanged[1],configured(1));
                        }
                        }
                        auto lfOut=lfP, rfOut=rfP, lkOut=lkP, rkOut=rkP;
                        auto lfQOut=lfootQuat, rfQOut=rfootQuat;
                        auto lkQOut=proximalQuat(4,lkneeQuat), rkQOut=proximalQuat(5,rkneeQuat);
                        if (g_optInFootLock.load(std::memory_order_relaxed)) {
                            const bool floorOk = floorBasis.measured &&
                                KinectObservationFresh(lastMeasuredFloorMs, skeletonSampleMs, vrfusion::kMaxFloorAgeMs);
                            const bool tiltOk = motionStableAtSample && shadowTiltBefore &&
                                shadowTiltBefore == shadowTiltAtReceipt &&
                                shadowTiltBefore == g_kinectTiltMailbox.StableGeneration();
                            const bool frameFreshOk = alignmentFrameCurrent &&
                                KinectObservationFresh(skeletonSampleMs, GetTickCount64(), 100);
                            auto toLegVec = [&](const Vector4& pt) -> vrfusion_fbt::LegVec3d {
                                const auto u = unmirrored(pt);
                                return {u.x, u.y, u.z};
                            };
                            vrfusion_fbt::LegKinematicsInput lin{};
                            lin.enabled = true;
                            lin.frameFresh = frameFreshOk;
                            lin.roomStable = guardRoomStable;
                            lin.floorValid = floorOk;
                            lin.tiltStable = tiltOk;
                            lin.seated = shadowSeated || g_kinectSeated.load() || g_pendingSeatedChange.load();
                            lin.freezeActive = g_fbtFreezeActive.load();
                            lin.pelvisValid = pelvisValid;
                            lin.timestampMs = skeletonSampleMs;
                            lin.floorY = static_cast<double>(heightOffset);
                            const auto rHipUnm = FbtSub(unmirrored(rhip), unmirrored(lhip));
                            lin.hipRight = {rHipUnm.x, rHipUnm.y, rHipUnm.z};
                            lin.pelvisForward = pelvisValid
                                ? vrfusion_fbt::LegVec3d{pelvisFrame.forward.x, pelvisFrame.forward.y, pelvisFrame.forward.z}
                                : vrfusion_fbt::LegVec3d{pelvFx * mSign, pelvFy, pelvFz};
                            lin.legs[0].tracked = tracked(st_lhip) && tracked(st_lknee) && tracked(st_lankle) && tracked(st_lfoot);
                            lin.legs[0].configured = configured(2) || configured(4) || placementChanged[2] || placementChanged[4];
                            lin.legs[0].hip = toLegVec(lhip);
                            lin.legs[0].knee = toLegVec(lknee);
                            lin.legs[0].ankle = toLegVec(lankle);
                            lin.legs[0].foot = toLegVec(lfoot);
                            lin.legs[1].tracked = tracked(st_rhip) && tracked(st_rknee) && tracked(st_rankle) && tracked(st_rfoot);
                            lin.legs[1].configured = configured(3) || configured(5) || placementChanged[3] || placementChanged[5];
                            lin.legs[1].hip = toLegVec(rhip);
                            lin.legs[1].knee = toLegVec(rknee);
                            lin.legs[1].ankle = toLegVec(rankle);
                            lin.legs[1].foot = toLegVec(rfoot);
                            const auto lout = legKinematicsGuard.Update(lin);
                            auto fromLegPt = [&](vrfusion_fbt::LegVec3d v) -> vrfusion::FbtPoint3 {
                                return {static_cast<float>(mirror ? -v.x : v.x), static_cast<float>(v.y), static_cast<float>(v.z)};
                            };
                            auto ikQuatFromFwdUp = [&](size_t slot, float fx, float fy, float fz, float ux, float uy, float uz) -> vr::HmdQuaternion_t {
                                return MakeQuatFromForwardUp({fx, fy, fz}, {ux, uy, uz}, sFallbackRight, ikLegRollMemory[slot]);
                            };
                            auto applyLegOut = [&](size_t side, size_t footIdx, size_t kneeIdx,
                                                   vrfusion::FbtPoint3& fOut, vrfusion::FbtPoint3& kOut,
                                                   vr::HmdQuaternion_t& fQOut, vr::HmdQuaternion_t& kQOut) {
                                const auto& lo = lout.legs[side];
                                if (!lout.valid || !lo.ikApplied) {
                                    ikLegRollMemory[side] = jointRollMemory[4 + side];
                                    ikLegRollMemory[2 + side] = jointRollMemory[6 + side];
                                    ikLegRollMemory[4 + side] = jointRollMemory[8 + kneeIdx];
                                    return;
                                }
                                const auto& ji = lin.legs[side];
                                const vrfusion::FbtPoint3 ikHip{static_cast<float>(ji.hip.x), static_cast<float>(ji.hip.y), static_cast<float>(ji.hip.z)};
                                const vrfusion::FbtPoint3 ikKnee{static_cast<float>(lo.knee.x), static_cast<float>(lo.knee.y), static_cast<float>(lo.knee.z)};
                                const vrfusion::FbtPoint3 ikAnkle{static_cast<float>(lo.ankle.x), static_cast<float>(lo.ankle.y), static_cast<float>(lo.ankle.z)};
                                const vrfusion::FbtPoint3 ikFoot{static_cast<float>(lo.foot.x), static_cast<float>(lo.foot.y), static_cast<float>(lo.foot.z)};
                                const auto footUnm = measured[footIdx] ? vrfusion::FbtPoint(ikFoot, ikAnkle, profile[footIdx]) : ikFoot;
                                const auto kneeUnm = measured[kneeIdx] ? vrfusion::FbtPoint(ikKnee, ikHip, profile[kneeIdx]) : ikKnee;
                                fOut = fromLegPt({footUnm.x, footUnm.y, footUnm.z});
                                kOut = fromLegPt({kneeUnm.x, kneeUnm.y, kneeUnm.z});
                                const float sDx = (ikKnee.x - ikAnkle.x) * mSign, sDy = ikKnee.y - ikAnkle.y, sDz = ikKnee.z - ikAnkle.z;
                                const float sLen = std::sqrt(sDx*sDx + sDy*sDy + sDz*sDz);
                                const float sUx = (sLen > 1e-4f) ? (sDx / sLen) : 0.0f;
                                const float sUy = (sLen > 1e-4f) ? (sDy / sLen) : 1.0f;
                                const float sUz = (sLen > 1e-4f) ? (sDz / sLen) : 0.0f;
                                const float fDx = (ikFoot.x - ikAnkle.x) * mSign, fDy = ikFoot.y - ikAnkle.y, fDz = ikFoot.z - ikAnkle.z;
                                const float fLen = std::sqrt(fDx*fDx + fDy*fDy + fDz*fDz);
                                const bool fValid = (fLen > 0.04f) && ((fDx*pelvFx + fDy*pelvFy + fDz*pelvFz) / fLen > -0.2f);
                                fQOut = fValid
                                    ? ikQuatFromFwdUp(side, fDx, fDy, fDz, sUx*0.4f, sUy*0.4f + 0.6f, sUz*0.4f)
                                    : ikQuatFromFwdUp(side, pelvFx, pelvFy*0.3f - 0.15f, pelvFz, sUx*0.4f, sUy*0.4f + 0.6f, sUz*0.4f);
                                const float tDx = (ikHip.x - ikKnee.x) * mSign, tDy = ikHip.y - ikKnee.y, tDz = ikHip.z - ikKnee.z;
                                const vr::HmdQuaternion_t legKneeQ = ikQuatFromFwdUp(2 + side, sUx*0.4f + pelvFx*0.7f, pelvFy*0.7f, sUz*0.4f + pelvFz*0.7f, tDx, tDy, tDz);
                                if (!profile[kneeIdx]) { ikLegRollMemory[4 + side] = {}; kQOut = legKneeQ; }
                                else if (!measured[kneeIdx]) { ikLegRollMemory[4 + side] = {}; kQOut = legKneeQ; }
                                else { kQOut = ikQuatFromFwdUp(4 + side, pelvFx, pelvFy, pelvFz, tDx, tDy, tDz); }
                            };
                            applyLegOut(0, 2, 4, lfOut, lkOut, lfQOut, lkQOut);
                            applyLegOut(1, 3, 5, rfOut, rkOut, rfQOut, rkQOut);
                        } else {
                            ikLegRollMemory={};
                            legKinematicsGuard.Reset();
                        }
                        const uint64_t legFrameMs = skeletonSampleMs;
                        auto updateLeg=[&](CVRFusionTracker* tracker,size_t i,vrfusion::FbtPoint3 p,const vr::HmdQuaternion_t& q) {
                            if(!tracker) return;
                            if((configured(i)||placementChanged[i])&&!fresh(i)) tracker->InvalidateOffsetPose();
                            else tracker->UpdateMeasuredLeg(legFrameMs,jointMeasured[i]&&(!profile[i]||measured[i]||configured(i)||placementChanged[i]),p.x,p.y,p.z,q,placementChanged[i],configured(i));
                        };
                        updateLeg(g_trackerLeftFoot,2,lfOut,lfQOut);
                        updateLeg(g_trackerRightFoot,3,rfOut,rfQOut);
                        updateLeg(g_trackerLeftKnee,4,lkOut,lkQOut);
                        updateLeg(g_trackerRightKnee,5,rkOut,rkQOut);
                        // A4/R1: explicit short measured-only elbow-output preview.
                        // No SDK smoothing (including change in flight), no configured/profiled elbows,
                        // no inferred input, no body/coordinate/tilt transition or calibration work.
                        const bool elbowEligible=!smoothing.enabled&&g_kinectSmooth.load()==0.f&&
                            alignmentFrameCurrent&&!selection.invalidate&&!frameFlipped&&!shadowSeated&&
                            motionStableAtSample&&shadowTiltBefore&&shadowTiltBefore==shadowTiltAtReceipt&&
                            shadowTiltBefore==g_kinectTiltMailbox.StableGeneration()&&!g_pendingSeatedChange.load()&&
                            KinectObservationFresh(skeletonSampleMs,GetTickCount64(),100)&&!g_fbtFreezeActive.load()&&
                            !frameGeneration&&!autoFrameGeneration&&!p1OptIn&&!configured(6)&&!configured(7)&&
                            !profile[6]&&!profile[7]&&!placementChanged[6]&&!placementChanged[7]&&
                            st_lelbow==NUI_SKELETON_POSITION_TRACKED&&st_relbow==NUI_SKELETON_POSITION_TRACKED;
                        // Hold selector only across an active preview publication; cancel and
                        // ownership change cannot complete while a stale preview publishes.
                        std::unique_lock<std::mutex> elbowOwner(g_kinectSensorMutex);
                        bool elbowStillEligible=elbowEligible&&g_kinectSelectedActive.load()&&g_kinectSmooth.load()==0.f;
                        if(elbowStillEligible){std::lock_guard<std::mutex> freezeLock(g_fbtMutex);
                            elbowStillEligible=g_fbtOffsetRevision==offsetRevision&&g_fbtProfile[6]==0&&g_fbtProfile[7]==0&&
                                !g_fbtFreezeActive.load()&&!g_fbtFreeze.CaptureGeneration(CurrentFbtRouteLocked())&&!g_fbtAuto.CaptureGeneration(CurrentFbtRouteLocked());}
                        const bool elbowAdaptive=g_elbowPreview.ObserveFrame(g_kinectSensorSelector.ActiveRoute(),GetTickCount64(),skeletonSampleMs,elbowStillEligible);
                        if(!elbowAdaptive)elbowOwner.unlock();
                        auto applyElbowTorsoGuard = [&](vrfusion::FbtPoint3 p, auto elbowState) {
                            // Only a current measured torso may displace an inferred
                            // elbow. Plausible coordinates alone do not prove a capsule.
                            const auto freshGeometry = [&] {
                                const uint64_t now = GetTickCount64();
                                return KinectObservationFresh(skeletonSampleMs,now,100) &&
                                    KinectObservationFresh(lastMeasuredFloorMs,now,vrfusion::kMaxFloorAgeMs);
                            };
                            if (!p1OptIn || !g_optInTorsoCollisionGuard.load(std::memory_order_relaxed) ||
                                elbowState != NUI_SKELETON_POSITION_INFERRED || !guardRoomStable ||
                                !floorMeasuredThisFrame || !floorBasis.measured || !hipMeasured || !shoulderCenterMeasured ||
                                !tracked(st_lsh) || !tracked(st_rsh) ||
                                !KinectObservationFresh(lastMeasuredFloorMs,skeletonSampleMs,vrfusion::kMaxFloorAgeMs) ||
                                !tiltBeforeFrame || tiltBeforeFrame != tiltAtReceipt ||
                                tiltBeforeFrame != g_kinectTiltMailbox.StableGeneration() ||
                                !freshGeometry()) return p;
                            const auto finitePoint = [](const Vector4& v) {
                                return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
                            };
                            if (!finitePoint(hip) || !finitePoint(shCenter) ||
                                !finitePoint(lshoulder) || !finitePoint(rshoulder)) return p;
                            const auto shCP = pointOf(shCenter);
                            const auto pelP = pointOf(hip);
                            const auto lsP = pointOf(lshoulder), rsP = pointOf(rshoulder);
                            const auto finiteRoomPoint = [](const vrfusion::FloorVec3& v) {
                                return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
                            };
                            if (!finiteRoomPoint(shCP) || !finiteRoomPoint(pelP) ||
                                !finiteRoomPoint(lsP) || !finiteRoomPoint(rsP)) return p;
                            vrfusion_fbt::TorsoCollisionInput tin{};
                            tin.enabled = true;
                            tin.confidentMeasured = false;
                            tin.joint = {p.x, p.y, p.z};
                            tin.pelvis = {pelP.x, pelP.y, pelP.z};
                            tin.shoulderCenter = {shCP.x, shCP.y, shCP.z};
                            tin.shoulderWidthMeters = shWidthXZ;
                            const auto tres = vrfusion_fbt::EvaluateTorsoCollisionGuard(tin);
                            return tres.applied &&
                                tiltBeforeFrame == g_kinectTiltMailbox.StableGeneration() &&
                                freshGeometry() ?
                                vrfusion::FbtPoint3{static_cast<float>(tres.joint.x), static_cast<float>(tres.joint.y), static_cast<float>(tres.joint.z)} : p;
                        };
                        if (g_trackerLeftElbow) {
                            const bool changed=g_trackerLeftElbow->SetAdaptiveElbowOutput(elbowAdaptive);
                            const auto elOut = applyElbowTorsoGuard(leP, st_lelbow);
                            if ((configured(6)||placementChanged[6])&&!fresh(6)) g_trackerLeftElbow->InvalidateOffsetPose();
                            else if ((changed&&st_lelbow!=NUI_SKELETON_POSITION_TRACKED)||st_lelbow == NUI_SKELETON_POSITION_NOT_TRACKED || (!configured(6)&&!placementChanged[6]&&profile[6]&&!measured[6])) g_trackerLeftElbow->HoldPoseZeroVel();
                            else g_trackerLeftElbow->UpdatePose(skeletonSampleMs,elOut.x,elOut.y,elOut.z,proximalQuat(6,lelbQuat),true,st_lelbow == NUI_SKELETON_POSITION_INFERRED,placementChanged[6],configured(6));
                        }
                        if (g_trackerRightElbow) {
                            const bool changed=g_trackerRightElbow->SetAdaptiveElbowOutput(elbowAdaptive);
                            const auto erOut = applyElbowTorsoGuard(reP, st_relbow);
                            if ((configured(7)||placementChanged[7])&&!fresh(7)) g_trackerRightElbow->InvalidateOffsetPose();
                            else if ((changed&&st_relbow!=NUI_SKELETON_POSITION_TRACKED)||st_relbow == NUI_SKELETON_POSITION_NOT_TRACKED || (!configured(7)&&!placementChanged[7]&&profile[7]&&!measured[7])) g_trackerRightElbow->HoldPoseZeroVel();
                            else g_trackerRightElbow->UpdatePose(skeletonSampleMs,erOut.x,erOut.y,erOut.z,proximalQuat(7,relbQuat),true,st_relbow == NUI_SKELETON_POSITION_INFERRED,placementChanged[7],configured(7));
                        }
                        if(elbowOwner.owns_lock())elbowOwner.unlock();
                        {
                            std::lock_guard<std::mutex> lock(g_fbtMutex);
                            if(g_fbtOffsetRevision==offsetRevision) g_fbtDiagnostic=diagnostic;
                        }

                        found = true;
                        break;
                    }
                }

                if (found) {
                    // Freshness belongs to the acquired body measurement,
                    // not the later completion of potentially expensive work.
                    lastTrackedBodyMs = skeletonSampleMs;
                    g_kinectTracking = true;
                    lostFrames = 0;
                } else {
                    RetireKinectCenterObservation();
                    RetireElbowPreview();RetireSoleReference();RetireDepthPair();
                    if(g_trackerLeftElbow)g_trackerLeftElbow->SetAdaptiveElbowOutput(false);
                    if(g_trackerRightElbow)g_trackerRightElbow->SetAdaptiveElbowOutput(false);
                    coupledHandsGuard.Reset();
                    chairSitSession.InterruptPosture();
                    legKinematicsGuard.ReleaseLocks();
                    if (g_ctrlLeft) g_ctrlLeft->ResetThrowHistory();
                    if (g_ctrlRight) g_ctrlRight->ResetThrowHistory();
                    InvalidateHmdYawObservation();
                    headMotion.Reset();if(g_hmd)g_hmd->HoldHeadVelocity();
                    jointRollMemory={};sFallbackRight={1,0,0};ikLegRollMemory={};
                    tiltUpFrames = 0;
                    tiltDownFrames = 0;
                    if (g_kinectAutoTilt.load() && !g_kinectTiltMailbox.Locked()) {
                        lostFrames++;
                        // At ~30 FPS, 120 frames = ~4-5 seconds of sustained lost tracking
                        if (lostFrames >= 120) {
                            long cur = g_kinectTiltAngle.load();
                            // If tilted away from 0 deg, automatically level back to 0 deg horizon
                            if (cur != 0L) g_kinectTiltMailbox.QueueAuto(0L);
                            lostFrames = 0;
                        }
                    }
                }
                const double skeletonWorkMs = std::chrono::duration<double, std::milli>(
                    std::chrono::steady_clock::now() - skeletonWorkStart).count();
                frameBudget.ObserveSkeletonWorkMs(GetTickCount64(), skeletonWorkMs);
            } else {
                // A failed read and an unusable SDK frame share the existing
                // acquisition-loss path. The old frame cannot renew any body,
                // floor, pose or measurement receipt. Elapsed-time expiry
                // below still applies, rather than fabricating a new sample.
                RetireKinectCenterObservation();
                RetireElbowPreview();RetireSoleReference();RetireDepthPair();
                if(g_trackerLeftElbow)g_trackerLeftElbow->SetAdaptiveElbowOutput(false);
                if(g_trackerRightElbow)g_trackerRightElbow->SetAdaptiveElbowOutput(false);
                frameBudget.InterruptSkeletonWork();
                skeletonDiag.Acquisition(vrfusion::KinectAcquisition::ReadFailed,0);
                coupledHandsGuard.Reset();
                chairSitSession.InterruptPosture();
                legKinematicsGuard.ReleaseLocks();
                if (g_ctrlLeft) g_ctrlLeft->ResetThrowHistory();
                if (g_ctrlRight) g_ctrlRight->ResetThrowHistory();
                jointShadow.Retire();skeletonDiag.jointShadow={};
                InvalidateHmdYawObservation();
            }
        } else {
            RetireKinectCenterObservation();
            RetireElbowPreview();RetireSoleReference();RetireDepthPair();
            if(g_trackerLeftElbow)g_trackerLeftElbow->SetAdaptiveElbowOutput(false);
            if(g_trackerRightElbow)g_trackerRightElbow->SetAdaptiveElbowOutput(false);
            frameBudget.InterruptSkeletonWork();
            coupledHandsGuard.Reset();
            chairSitSession.InterruptPosture();
            legKinematicsGuard.ReleaseLocks();
            if (g_ctrlLeft) g_ctrlLeft->ResetThrowHistory();
            if (g_ctrlRight) g_ctrlRight->ResetThrowHistory();
            jointShadow.Retire();skeletonDiag.jointShadow={};
            skeletonDiag.Acquisition(skeletonWait==WAIT_TIMEOUT?vrfusion::KinectAcquisition::Timeout:
                vrfusion::KinectAcquisition::WaitFailed,0);
            InvalidateHmdYawObservation();
        }
        // The SDK may stop delivering frames altogether. A frame counter would
        // never advance in that case; use elapsed time in the polling loop.
        const uint64_t bodyNow=GetTickCount64();
        if (bodySelection.Expire(bodyNow) ||
            !KinectObservationFresh(lastTrackedBodyMs, bodyNow, vrfusion::KinectBodySelection::kMaxGapMs)) invalidateBody();
        skeletonDiag.budget=frameBudget.Snapshot();
        skeletonDiag.Selection(bodySelection);PublishKinectDiagnostic(skeletonDiag);

        // ── Continuous 3D Depth Room Radar & Obstacle Detection (for Rust VR Overlay) ──
        auto nowRadar = std::chrono::steady_clock::now();
        bool radarDue = (std::chrono::duration_cast<std::chrono::milliseconds>(nowRadar - lastRadarSend).count() >= 40);
        const auto camSelection = g_kinectCamSelection.load();
        const int camMode = vrfusion::CameraMode(camSelection);
        const int activeMode = camMode ? camMode : (g_kinectCamPipeActive.load() ? 1 : 0);
        // The skeleton event is created manual-reset above. A zero-time
        // observation cannot consume its signal. Do not start new optional
        // work if a newer skeleton is waiting; missing events still permit
        // the depth-only diagnostic path. SDK calls already entered are not
        // preempted. Measure the real conversion attempt, not bodyNow.
        const auto skeletonPending = [&] {
            return g_hKinectSkelEvent && WaitForSingleObject(g_hKinectSkelEvent, 0) == WAIT_OBJECT_0;
        };
        const auto allowAuxiliary = [&](bool commit) {
            const bool waiting = skeletonPending();
            return frameBudget.AllowAuxiliary(GetTickCount64(), commit, waiting);
        };
        const bool depthPreview = activeMode == 2 || activeMode == 3;
        // The radar and the preview share a single depth read, so neither consumes
        // a frame from under the other when depth preview is active.
        if ((radarDue || (depthPreview && allowAuxiliary(false))) && !skeletonPending() && hDepthStream != INVALID_HANDLE_VALUE &&
            WaitForSingleObject(hDepthEvent, 0) == WAIT_OBJECT_0) {
            const auto depthTiltBefore=g_kinectTiltMailbox.StableGeneration();
            bool usableDepth=false;
            NUI_IMAGE_FRAME imgFrame{};
            if (SafeGetImageFrame(sensor, hDepthStream, &imgFrame)) {
                const uint64_t depthSampleMs = GetTickCount64();
                const bool freshDepth = depthFrames.Observe(
                    imgFrame.liTimeStamp.QuadPart>0?static_cast<uint64_t>(imgFrame.liTimeStamp.QuadPart):0,depthSampleMs);
                INuiFrameTexture* pTex = freshDepth ? imgFrame.pFrameTexture : nullptr;
                if (pTex) {
                    NUI_LOCKED_RECT lockedRect{};
                    const bool depthLocked = SUCCEEDED(pTex->LockRect(0, &lockedRect, nullptr, 0));
                    if (depthLocked && lockedRect.pBits &&
                        vrfusion::HasKinectDepthCapacity(lockedRect.Pitch, lockedRect.size)) {
                        usableDepth=true;
                        {
                            std::unique_lock<std::mutex> owner(g_kinectSensorMutex,std::try_to_lock);
                            if(owner.owns_lock()){
                                const auto tilt=g_kinectTiltMailbox.StableGeneration();
                                std::unique_lock<std::mutex> sample(g_obstacleSampleMutex,std::try_to_lock);
                                if(sample.owns_lock()){
                                    if(g_depthPairRetired.exchange(false))g_depthPair.Reset();
                                    if(g_running.load()&&g_kinectSelectedActive.load()&&g_kinectTracking.load()&&
                                        !g_pendingSeatedChange.load()&&tilt==depthTiltBefore)
                                        g_depthPair.Depth(g_kinectSensorSelector.ActiveRoute(),tilt,g_kinectSeated.load(),
                                            static_cast<uint64_t>(imgFrame.liTimeStamp.QuadPart),depthSampleMs);
                                    else g_depthPair.Reset();
                                }else g_depthPairRetired.store(true);
                            }else g_depthPairRetired.store(true);
                        }
                        if (radarDue && !skeletonPending()) {
                            // Build VFRadarPacket
                            VFRadarPacket rp{};
                            memcpy(rp.magic, "VFRD", 4);
                            rp.gridW = 64;
                            rp.gridH = 64;
                            rp.minObstacleDist = 99.0f;
                            rp.tiltDeg = (float)g_kinectTiltAngle.load();
                            bool radarImuAlive = false;
                            (void)ImuPacketAgeMs(radarImuAlive);
                            rp.imuAlive = radarImuAlive ? 1 : 0;

                            float fp[4];
                            uint64_t gridFloorMs;
                            {
                                std::lock_guard<std::mutex> rlk(g_radarStateMutex);
                                gridFloorMs = g_lastRadarFloorSampleMs;
                                memcpy(fp, g_radarFloorPlane, sizeof(fp));
                            }
                            const auto radarBasis=vrfusion::KinectFloorBasis::FromPlane(fp);
                            const bool radarMirror=g_kinectMirror.load();
                            const float curCenterZ = g_kinectCenterZ.load();
                            float centerZ = (curCenterZ > 0.1f) ? curCenterZ : 2.0f;
                            const bool matchingHeadBasis=lastRadarHeadFloorMs==gridFloorMs &&
                                std::equal(lastRadarHeadPlane,lastRadarHeadPlane+4,fp) &&
                                radarMirror==lastRadarMirror && centerZ==lastRadarCenterZ;
                            const auto evidenceAt=[&](uint64_t now,bool hasGridData,bool validHeadHeight) {
                                const float currentRawCenterZ=g_kinectCenterZ.load();
                                const float currentCenterZ=currentRawCenterZ>0.1f?currentRawCenterZ:2.0f;
                                return vrfusion::EvaluateRadarEvidence(now,depthSampleMs,gridFloorMs,
                                    lastMeasuredRadarHeadMs,lastRadarHeadFloorMs,
                                    g_running.load()&&g_kinectSelectedActive.load(),
                                    g_kinectMirror.load()==radarMirror&&currentCenterZ==centerZ,
                                    radarBasis.measured,matchingHeadBasis,g_kinectTracking.load(),hasGridData,validHeadHeight);
                            };
                            const auto initialEvidence=evidenceAt(GetTickCount64(),false,false);
                            const bool floorFresh=initialEvidence.grid;
                            rp.kinectTracking=initialEvidence.tracking?1:0;
                            if (!rp.kinectTracking) radarSkeleton.ClearHands();
                            const auto& hp = radarSkeleton.head;
                            const auto& lp = radarSkeleton.left;
                            const auto& rhp = radarSkeleton.right;
                            rp.headX = hp[0]; rp.headY = hp[1]; rp.headZ = hp[2];
                            rp.lhandX = lp[0]; rp.lhandY = lp[1]; rp.lhandZ = lp[2];
                            rp.rhandX = rhp[0]; rp.rhandY = rhp[1]; rp.rhandZ = rhp[2];
                            rp.floorY = hp[1];

                            float minDistSq = 99.0f * 99.0f;
                            bool hasGridData = false;
                            vrfusion::DepthCoverage coverage;
                            vrfusion::DepthCoverageGrid3x3 coverage3x3;

                            // Depth coverage is diagnostic even without a floor or skeleton;
                            // classify floor and obstacles only with a recent measured plane.
                            for (int dy = 0; dy < 240; dy += 2) {
                                for (int dx = 0; dx < 320; dx += 2) {
                                    USHORT raw = vrfusion::KinectDepthPixel(lockedRect.pBits, lockedRect.Pitch, dx, dy);
                                    int player = raw & 7;
                                    int depthMm = raw >> 3;
                                    coverage.Add(dx, depthMm);
                                    coverage3x3.Add(dx, dy, depthMm);
                                    if (!floorFresh || player > 0 || !vrfusion::DepthInRadarRange(depthMm)) continue;

                                    // Classify the representative 2x2 depth cell above the physical floor,
                                    // not the avatar height offset.
                                    const auto world=radarBasis.Point(vrfusion::KinectRadarBlockPoint(dx,dy,depthMm),radarMirror,centerZ,0.f);
                                    float h=world.y,vrX=world.x,vrZ=world.z;

                                    // Map to 64x64 square grid: vrX in [-2.0, 2.0], vrZ in [-2.0, 2.0] (4m x 4m)
                                    int gx = vrfusion::RadarGridAxis(vrX);
                                    int gz = vrfusion::RadarGridAxis(vrZ);
                                    if (gx >= 0 && gz >= 0) {
                                        int idx = gz * 64 + gx;
                                        if (h >= -0.15f && h < 0.09f) {
                                            hasGridData = true;
                                            if (rp.grid[idx] == 0) rp.grid[idx] = 1; // Floor
                                        } else if (h >= 0.09f && h <= 2.15f) {
                                            hasGridData = true;
                                            int hVal = (int)(h * 110.0f);
                                            if (hVal > 175) hVal = 175;
                                            uint8_t val = (uint8_t)(80 + hVal);
                                            if (val > rp.grid[idx]) rp.grid[idx] = val;

                                            // Squared distance to user (head or either hand in XZ) - avoid sqrt per pixel
                                            if (!rp.kinectTracking) continue;
                                            const float dMinSq = radarSkeleton.DistanceSquared(vrX, vrZ);
                                            if (dMinSq < minDistSq) {
                                                minDistSq = dMinSq;
                                                rp.nearestObsX = vrX;
                                                rp.nearestObsZ = vrZ;
                                            }
                                        }
                                    }
                                }
                            }

                            rp.minObstacleDist = (minDistSq < 9000.0f) ? std::sqrt(minDistSq) : 99.0f;

                            vrfusion::RadarEvidence published;
                            const bool validHeadHeight=std::isfinite(rp.headY)&&rp.headY>0.1f;
                            const auto depthTiltAfter=g_kinectTiltMailbox.StableGeneration();
                            {
                                std::lock_guard<std::mutex> lk(g_obstacleSampleMutex);
                                published=evidenceAt(GetTickCount64(),hasGridData,validHeadHeight);
                                // Final authorization cannot create evidence that was not computed.
                                published.grid=published.grid&&floorFresh;
                                published.tracking=published.tracking&&published.grid&&rp.kinectTracking;
                                if(!published.tracking)published.obstacleStamp=0;
                                if(!published.grid)std::fill_n(rp.grid,64*64,uint8_t{0});
                                if(!published.tracking) {
                                    rp.kinectTracking=0;
                                    rp.headX=rp.headY=rp.headZ=rp.floorY=0.f;
                                    rp.lhandX=rp.lhandY=rp.lhandZ=0.f;
                                    rp.rhandX=rp.rhandY=rp.rhandZ=0.f;
                                }
                                if(!published.obstacleStamp) {
                                    rp.minObstacleDist=99.f;rp.nearestObsX=rp.nearestObsZ=0.f;
                                }
                                g_nearestObstacleDist=rp.minObstacleDist;
                                g_lastObstacleSampleMs=published.obstacleStamp;
                                g_lastDepthCoverageMs=published.coverage?depthSampleMs:0;
                                for (int i = 0; i < 3; ++i) g_depthCoverage[i] = published.coverage?coverage.Percent(i):-1;
                                for (int i = 0; i < 9; ++i) g_depthCoverage3x3[i] = published.coverage?coverage3x3.Percent(i):-1;
                                g_depthLowEdgeBits=published.coverage?coverage3x3.LowCoverageEdgeBits():0;
                                if(published.coverage&&depthTiltBefore==depthTiltAfter)
                                    g_depthStability.Observe(depthSampleMs,GetTickCount64(),depthTiltAfter,g_depthCoverage3x3);
                                else g_depthStability.Reset();
                            }
                            // No lock over UDP/SDK. If evidence expires between publication
                            // and send, withhold this packet; an entered send cannot be recalled.
                            const auto sendEvidence=evidenceAt(GetTickCount64(),hasGridData,validHeadHeight);
                            if(published.coverage&&sendEvidence.coverage&&
                                (!published.grid||sendEvidence.grid)&&(!published.tracking||sendEvidence.tracking)&&
                                (!published.obstacleStamp||sendEvidence.obstacleStamp==published.obstacleStamp)) {
                                rp.seq=++radarSeq;
                                if (radarSock != INVALID_SOCKET) {
                                    sendto(radarSock, (const char*)&rp, sizeof(rp), 0, (sockaddr*)&radarDest, sizeof(radarDest));
                                }
                                lastRadarSend = nowRadar;
                            }
                        }
                        if (depthPreview && allowAuxiliary(true)) {
                            auto slot = acquireCamSlot();
                            if (vrfusion::ConvertKinectDepth(lockedRect.pBits,
                                lockedRect.Pitch, lockedRect.size, activeMode == 3,
                                slot->data(), slot->size())) { publishCamera(camSelection, nowRadar, std::move(slot)); }
                        }
                    }
                    if (depthLocked) pTex->UnlockRect(0);
                }
                SafeReleaseImageFrame(sensor, hDepthStream, &imgFrame);
            }
            // A failed/invalid acquisition cannot bridge the diagnostic window.
            if(!usableDepth){std::lock_guard<std::mutex> lk(g_obstacleSampleMutex);g_depthStability.Reset();g_depthPair.Reset();g_depthPairRetired.store(true);}
        }

        if ((activeMode == 1 || activeMode == 4) && allowAuxiliary(false) && hColorStream != INVALID_HANDLE_VALUE &&
            WaitForSingleObject(hColorEvent, 0) == WAIT_OBJECT_0) {
            const auto acquired = std::chrono::steady_clock::now();
            NUI_IMAGE_FRAME imgFrame{};
            if (SafeGetImageFrame(sensor, hColorStream, &imgFrame)) {
                const bool freshColor = colorFrames.Observe(
                    imgFrame.liTimeStamp.QuadPart>0?static_cast<uint64_t>(imgFrame.liTimeStamp.QuadPart):0,GetTickCount64());
                if (auto* tex = freshColor ? imgFrame.pFrameTexture : nullptr) {
                    NUI_LOCKED_RECT rect{};
                    if (SUCCEEDED(tex->LockRect(0, &rect, nullptr, 0))) {
                        decltype(acquireCamSlot()) slot;
                        bool converted = false;
                        if (allowAuxiliary(true)) {
                            slot = acquireCamSlot();
                            converted = vrfusion::ConvertKinectColor(rect.pBits,
                                rect.Pitch, rect.size, slot->data(), slot->size());
                        }
                        tex->UnlockRect(0);
                        if (converted) { publishCamera(camSelection, acquired, std::move(slot)); }
                    }
                }
                SafeReleaseImageFrame(sensor, hColorStream, &imgFrame);
            }
        }
    }

    sensorRunning.store(false);
    {std::lock_guard<std::mutex> lock(g_kinectSensorMutex);
        SetKinectSelectedActive(false);g_kinectSensorSelector.Stop();
        const bool wasLocked=g_kinectTiltMailbox.Locked();g_kinectTiltMailbox.SetLocked(true);g_kinectTiltMailbox.SetLocked(wasLocked);
        g_pendingSeatedChange.store(false);
        std::lock_guard<std::mutex> freezeLock(g_fbtMutex);
        g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();RetireFbtAutoLocked(); }
    RetireRadarSensorSamples();
    invalidateBody();
    if(g_baseStation)g_baseStation->SetConnected(false);
    SetKinectCameraAvailability(false,false);
    skeletonDiag.init=vrfusion::KinectInit::Stopped;PublishKinectDiagnostic(skeletonDiag);
    if (elevThread.joinable()) ObserveKinectSdkVoid(SdkPhase::WorkerJoin,[&]{elevThread.join();});
    if (radarSock != INVALID_SOCKET) closesocket(radarSock);
    closeOwned();
}

// ════════════════════════════════════════════════════════════════════
//  Driver UDP Command Receiver Thread (Port 9555)
// ════════════════════════════════════════════════════════════════════
static void DriverCommandThread() {
    SOCKET sock = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    if (sock == INVALID_SOCKET) return;

    sockaddr_in addr{};
    addr.sin_family = AF_INET;
    addr.sin_port = htons(DRIVER_CMD_PORT);
    addr.sin_addr.s_addr = INADDR_ANY;

    if (bind(sock, (sockaddr*)&addr, sizeof(addr)) == SOCKET_ERROR) {
        closesocket(sock);
        return;
    }

    DWORD timeout = 200;
    if (setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, (char*)&timeout, sizeof(timeout)) == SOCKET_ERROR) {
        closesocket(sock); // Never enter an unbounded recvfrom that Cleanup cannot stop.
        return;
    }

    char buf[512];
    while (g_running) {
        sockaddr_in clientAddr{};
        int clientLen = sizeof(clientAddr);
        int r = recvfrom(sock, buf, sizeof(buf) - 1, 0, (sockaddr*)&clientAddr, &clientLen);
        if (r > 0) {
            buf[r] = '\0';
            std::string cmd(buf, static_cast<size_t>(r));
            const uint32_t source = ntohl(clientAddr.sin_addr.s_addr);
            const bool local = source == INADDR_LOOPBACK;
            const auto dispatch = vrfusion::ParseDriverCommand(cmd);
            using Command = vrfusion::DriverCommandKind;
            // V2 has its own typed unavailable reply even without an active sensor.
            // Malformed or off-host requests receive no response.
            if(vrfusion::IsDesktopV2Envelope(dispatch,cmd)) {
                if(!local||!dispatch.valid||cmd.size()>=256)continue;
                const auto reply=DesktopV2Reply(dispatch,local);
                if(!reply.empty())sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            const bool isSessionCmd = dispatch.kind == Command::GET_IMU_SESSION ||
                dispatch.kind == Command::BIND_IMU_SESSION || dispatch.kind == Command::BIND_IMU_SESSION_EXCLUSIVE || dispatch.kind == Command::RENEW_IMU_SESSION ||
                dispatch.kind == Command::UNBIND_IMU_SESSION;
            if (!local && dispatch.loopbackOnly) {
                {
                    std::lock_guard<std::mutex> sessionLock(g_imuSessionMutex);
                    ++g_imuSession.cmdRejected;
                }
                const char reply[] = "ERROR:local-only";
                sendto(sock, reply, sizeof(reply) - 1, 0, (sockaddr*)&clientAddr, clientLen);
                continue;
            }
            if(dispatch.kind==Command::GET_PAD_ROUTE||dispatch.kind==Command::MAP_BTN_ROUTE||dispatch.kind==Command::MAP_AXIS_ROUTE) {
                std::string reply="ERROR:invalid-command";
                if(dispatch.valid&&local) {
                    const std::string_view args=std::string_view(cmd).substr(cmd.find(' ')+1);
                    std::lock_guard<std::mutex> routeLock(g_padRouteMutex);
                    if(dispatch.Is(Command::GET_PAD_ROUTE)) {
                        reply=g_padRoute.Format(args,GetTickCount64());
                    } else {
                        const bool axis=dispatch.Is(Command::MAP_AXIS_ROUTE);
                        vrfusion::PadRouteCommand request;
                        if(vrfusion::ParsePadRouteMap(args,axis,request)) {
                            bool applied=false;
                            {
                                std::lock_guard<std::mutex> mapLock(g_padMapMutex);
                                if(g_running&&g_padRoute.Authorizes(request,GetTickCount64())) {
                                    if(axis) {
                                        SetPadAxisLocked(request.first,request.second,request.inv,true);
                                    } else {
                                        vrfusion::CapturePadButton(g_padMap.buttons,request.first,request.second);
                                        ++g_padMap.version;
                                    }
                                    applied=true;
                                }
                            }
                            reply=vrfusion::FormatPadRouteMap(request,applied);
                        }
                    }
                }
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            if(dispatch.kind==Command::PREVIEW_ELBOW_FILTER||dispatch.kind==Command::CANCEL_ELBOW_PREVIEW) {
                std::string reply="ERROR:invalid-command";
                if(dispatch.valid&&local){
                    const std::string_view args=std::string_view(cmd).substr(cmd.find(' ')+1);
                    std::lock_guard<std::mutex> lock(g_kinectSensorMutex);
                    const auto route=g_kinectSensorSelector.ActiveRoute();
                    if(dispatch.Is(Command::PREVIEW_ELBOW_FILTER)){
                        vrfusion::ElbowPreviewCommand request;
                        if(vrfusion::ParseElbowPreview(args,request)){
                            const bool eligible=g_running.load()&&g_kinectSelectedActive.load()&&g_kinectTracking.load()&&
                                g_kinectSmooth.load()==0.f&&!g_kinectSeated.load()&&!g_pendingSeatedChange.load()&&
                                g_kinectTiltMailbox.MotionStable()&&!g_fbtFreezeActive.load()&&!g_optInTorsoCollisionGuard.load();
                            const auto result=g_elbowPreview.Start(route,request,GetTickCount64(),eligible);
                            reply="ELBOW_PREVIEW_V1:"+std::string(request.target.nonce)+","+std::string(request.target.epoch)+","+vrfusion::ElbowPreviewReply(result);
                        }
                    }else{
                        vrfusion::KinectSelectionCommand request;
                        if(vrfusion::ParseKinectSensorSelect(args,request)){
                            const auto result=g_elbowPreview.Cancel(route,request);
                            reply="ELBOW_PREVIEW_V1:"+std::string(request.nonce)+","+std::string(request.epoch)+","+vrfusion::ElbowPreviewReply(result);
                        }
                    }
                }
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);continue;
            }
            if(dispatch.kind==Command::GET_KINECT_SENSORS||dispatch.kind==Command::GET_KINECT_SENSORS_V2||dispatch.kind==Command::SELECT_KINECT) {
                std::string reply="ERROR:invalid-command";
                if(dispatch.valid&&local) {
                    vrfusion::KinectSelectionCommand request;
                    const std::string_view args=std::string_view(cmd).substr(cmd.find(' ')+1);
                    std::lock_guard<std::mutex> lock(g_kinectSensorMutex);
                    if((dispatch.Is(Command::GET_KINECT_SENSORS)||dispatch.Is(Command::GET_KINECT_SENSORS_V2))&&vrfusion::ParseKinectSensorQuery(args,request))
                        reply=g_kinectSensorSelector.Format(request.nonce,dispatch.Is(Command::GET_KINECT_SENSORS_V2));
                    else if(dispatch.Is(Command::SELECT_KINECT)&&vrfusion::ParseKinectSensorSelect(args,request))
                        reply=vrfusion::FormatKinectSelection(request,g_kinectSensorSelector.Select(request.epoch,request.slot));
                }
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            if (isSessionCmd) {
                std::string reply = "ERROR:local-only";
                // Independent random candidate, outside the lease mutex. A
                // duplicate/rejected bind discards it; RNG failure does not
                // change the underlying tracking lease or renewal semantics.
                std::string routeEpoch;
                if(local&&(dispatch.Is(Command::BIND_IMU_SESSION)||dispatch.Is(Command::BIND_IMU_SESSION_EXCLUSIVE))) {
                    try {routeEpoch=NewOpaqueDriverEpoch();}catch(...){routeEpoch.clear();}
                }
                {
                    std::lock_guard<std::mutex> sessionLock(g_imuSessionMutex);
                    const uint64_t sessionNow = GetTickCount64();
                    ExpirePhoneImuSessionLocked(sessionNow);
                    const auto result=vrfusion::HandleImuSessionControl(g_imuSession,cmd,local,
                        sessionNow,routeEpoch,g_lastImuPacketTime.load());
                    if(result.reset)ResetPhoneImuSessionLocked(sessionNow);
                    reply=result.reply;
                }
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            if(dispatch.kind==Command::SET_IPD_SHIFT || dispatch.kind==Command::SET_CAM_MODE ||
                dispatch.kind==Command::GET_DISPLAY_CONTROLS || dispatch.kind==Command::TOGGLE_CAM_MODE) {
                const auto display=vrfusion::DisplayCommandFromDispatch(dispatch);
                const auto reply=HandleDisplayCommand(display, source, local);
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            bool authorized;
            {
                std::lock_guard<std::mutex> sessionLock(g_imuSessionMutex);
                authorized=AuthorizePhoneCommandLocked(source, local, GetTickCount64());
            }
            if (!authorized) {
                const char reply[] = "ERROR:imu-session-not-selected";
                sendto(sock, reply, sizeof(reply) - 1, 0, (sockaddr*)&clientAddr, clientLen);
                continue;
            }
            // Serialize hardware-action authorization and its small state
            // mutation with selected-sensor retirement. No stale pending tilt
            // or capture command can pass after the selected lifetime ends.
            std::unique_lock<std::mutex> selectedActionLock(g_kinectSensorMutex,std::defer_lock);
            if(vrfusion::RequiresActiveKinectSensor(dispatch)) {
                selectedActionLock.lock();
                if(!g_kinectSensorSelector.Active()) {
                    selectedActionLock.unlock();
                    const char reply[]="ERROR:kinect-not-selected";
                    sendto(sock,reply,sizeof(reply)-1,0,(sockaddr*)&clientAddr,clientLen);continue;
                }
            }
            if(dispatch.Is(Command::FBT_FREEZE_CAPTURE)||dispatch.Is(Command::FBT_FREEZE_CAPTURE_ALL)||dispatch.Is(Command::FBT_FREEZE_RELEASE)||dispatch.Is(Command::FBT_FREEZE_RENEW)||dispatch.Is(Command::FBT_FREEZE_DESKTOP)||dispatch.Is(Command::GET_FBT_FREEZE)) {
                std::string reply="ERROR:local-only";
                if(ntohl(clientAddr.sin_addr.s_addr)==INADDR_LOOPBACK) {
                    std::lock_guard<std::mutex> lock(g_fbtMutex); const uint64_t now=GetTickCount64();
                    g_fbtFreeze.Tick(now);SyncFbtFreezeActiveLocked();g_fbtAuto.Tick(now);
                    if(vrfusion::RequiresActiveKinectSensor(dispatch)&&!g_kinectSelectedActive.load())reply="ERROR:kinect-not-selected";
                    else if(dispatch.Is(Command::FBT_FREEZE_CAPTURE)||dispatch.Is(Command::FBT_FREEZE_CAPTURE_ALL)) {
                        if(g_fbtProfileSaving||g_fbtAuto.status==vrfusion::FbtStatus::Sampling||g_fbtFreeze.Busy()) reply="ERROR:calibration-busy";
                        else {
                            const auto owner=CurrentFbtRouteLocked();
                            if(!owner.slot)reply="ERROR:kinect-not-selected";
                            else if(const auto serial=g_fbtCaptureSequence.Next()) {
                                g_fbtFreeze.Begin(now,dispatch.Is(Command::FBT_FREEZE_CAPTURE_ALL),owner,serial);
                                SyncFbtFreezeActiveLocked();reply="OK";
                            } else reply="ERROR:capture-generation-exhausted";
                        }
                    } else if(dispatch.Is(Command::FBT_FREEZE_RELEASE)) {g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();reply="OK";}
                    else if(dispatch.Is(Command::FBT_FREEZE_RENEW)) {reply=g_fbtFreeze.Renew(now)?"OK":"ERROR:not-frozen";SyncFbtFreezeActiveLocked();}
                    else if(dispatch.Is(Command::FBT_FREEZE_DESKTOP)) {reply=g_fbtFreeze.LockDesktop(now)?"OK":"ERROR:no-stable-desktop-snapshot";SyncFbtFreezeActiveLocked();}
                    else {
                        reply=std::string("FBT_FREEZE_V1:STATE=")+vrfusion::FbtFreezeStatusName(g_fbtFreeze.status)
                            +";SAMPLES="+std::to_string(g_fbtFreeze.count)+";DESKTOP_SAMPLES="+std::to_string(g_fbtFreeze.desktopCount)+";DESKTOP_MASK="+std::to_string(g_fbtFreeze.desktopMask)+";LEFT_MS="+std::to_string(g_fbtFreeze.LeftMs(now))+";REASON="+g_fbtFreeze.reason+";DESKTOP_READY="+(g_fbtFreeze.DesktopAvailable()?"1":"0")+";DESKTOP_LOCKED="+(g_fbtFreeze.desktopLocked?"1":"0");
                        if(g_fbtFreeze.status==vrfusion::FbtFreezeStatus::Frozen) {
                            reply+=";POS_MM=";
                            for(size_t i=0;i<8;i++) {
                                if(i)reply+=',';
                                vrfusion::FbtFrozenPose v{};
                                if(!g_fbtFreeze.Resolve(i,g_fbtProfile,g_fbtOffsets,v)||std::abs(v.position.x)>100.f||std::abs(v.position.y)>100.f||std::abs(v.position.z)>100.f) reply+="-,-,-";
                                else reply+=std::to_string(std::lround(1000*v.position.x))+','+std::to_string(std::lround(1000*v.position.y))+','+std::to_string(std::lround(1000*v.position.z));
                            }
                        }
                    }
                }
                if(selectedActionLock.owns_lock())selectedActionLock.unlock();
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            if(dispatch.Is(Command::GET_FBT_PREVIEW_V2)) {
                const auto reply=FbtPreviewV2Reply(cmd.substr(19),local);
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            if(dispatch.Is(Command::GET_FBT_PREVIEW)) {
                std::string reply="ERROR:local-only";
                if(ntohl(clientAddr.sin_addr.s_addr)==INADDR_LOOPBACK) {
                    vrfusion::FbtPreviewRequest request{};
                    if(!vrfusion::ParseFbtPreviewRequest(cmd.substr(16),request)) reply="ERROR:invalid-preview";
                    else {
                        std::lock_guard<std::mutex> lock(g_fbtMutex);
                        vrfusion::FbtPreviewDeltas deltas{};
                        if(g_fbtProfileSaving||g_fbtProfile!=request.saved||g_fbtOffsets!=request.savedOffsets||
                            !vrfusion::CompareFbtFrozen(g_fbtFreeze,GetTickCount64(),request.id,request.saved,request.savedOffsets,request.draft,request.draftOffsets,deltas)) reply="ERROR:stale-preview";
                        else {
                            reply="FBT_PREVIEW_V1:"+std::to_string(request.nonce)+","+std::to_string(request.id);
                            for(const auto& row:deltas) reply+=","+std::to_string(row.mm)+","+std::to_string(row.angleTenths);
                        }
                    }
                }
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            if (dispatch.Is(Command::GET_FBT_OFFSETS) || dispatch.Is(Command::RESET_FBT_OFFSETS) || dispatch.Is(Command::GET_FBT_POSES) || dispatch.Is(Command::SET_FBT_OFFSETS)) {
                std::string reply="ERROR:local-only";
                if(ntohl(clientAddr.sin_addr.s_addr)==INADDR_LOOPBACK) {
                    std::unique_lock<std::mutex> lock(g_fbtMutex);
                    if(dispatch.Is(Command::GET_FBT_OFFSETS)) reply="FBT_OFFSETS_V1:"+vrfusion::FormatFbtOffsets(g_fbtOffsets);
                    else if(dispatch.Is(Command::GET_FBT_POSES)) {
                        const uint64_t now=GetTickCount64();
                        if(!FbtDiagnosticFresh(now)) reply="FBT_POSES_V1:STALE";
                        else {
                            reply="FBT_POSES_V1:AGE_MS="+std::to_string(now-g_fbtDiagnostic.time)+";JOINTS="+std::to_string(g_fbtDiagnostic.joints)
                                +";SEGMENTS="+std::to_string(g_fbtDiagnostic.segments)+";FRAMES="+std::to_string(g_fbtDiagnostic.frames)+";APPLIED="+std::to_string(g_fbtDiagnostic.applied)+";TARGETS="+std::to_string(g_fbtDiagnostic.targets)
                                +";SWAPPED="+(g_fbtDiagnostic.swapped?"1":"0")+";MIRROR="+(g_fbtDiagnostic.mirror?"1":"0")+";POS_MM=";
                            for(size_t i=0;i<8;i++) {
                                if(i) reply+=',';
                                const auto p=g_fbtDiagnostic.positions[i];
                                if(!(g_fbtDiagnostic.targets&(1u<<i))||std::abs(p.x)>100.f||std::abs(p.y)>100.f||std::abs(p.z)>100.f) reply+="-,-,-";
                                else reply+=std::to_string(std::lround(1000*p.x))+','+std::to_string(std::lround(1000*p.y))+','+std::to_string(std::lround(1000*p.z));
                            }
                        }
                    } else {
                        vrfusion::FbtOffsets next{};
                        if(!dispatch.Is(Command::RESET_FBT_OFFSETS)&&!vrfusion::ParseFbtOffsets(cmd.substr(16),next)) reply="ERROR:invalid-offsets";
                        else {
                            lock.unlock();
                            reply=SaveFbtOffsets(next)?"OK":"ERROR:offset-save";
                        }
                    }
                }
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            if (dispatch.Is(Command::FBT_AUTO) || dispatch.Is(Command::FBT_RESET) || dispatch.Is(Command::FBT_CANCEL) || dispatch.Is(Command::SET_FBT_PROFILE) || dispatch.Is(Command::FBT_AUTO_AVATAR)) {
                std::string reply = "OK";
                if (ntohl(clientAddr.sin_addr.s_addr) != INADDR_LOOPBACK) {
                    reply = "ERROR:local-only";
                } else {
                    std::lock_guard<std::mutex> settings(g_fbtSettingsMutex);
                    std::unique_lock<std::mutex> lock(g_fbtMutex);
                    g_fbtFreeze.Tick(GetTickCount64()); SyncFbtFreezeActiveLocked();
                    if(vrfusion::RequiresActiveKinectSensor(dispatch)&&!g_kinectSelectedActive.load())reply="ERROR:kinect-not-selected";
                    else if((dispatch.Is(Command::FBT_AUTO)||dispatch.Is(Command::FBT_AUTO_AVATAR))&&g_fbtFreeze.Busy()) reply="ERROR:freeze-busy";
                    else if (dispatch.Is(Command::FBT_AUTO)) {
                        reply=BeginFbtAutoLocked();
                    }
                    else if (dispatch.Is(Command::FBT_AUTO_AVATAR)) {
                        vrfusion::FbtAvatarTargets target{};
                        if (!vrfusion::ParseFbtAvatarTargets(cmd.substr(16),target)) reply="ERROR:invalid-avatar-profile";
                        else reply=BeginFbtAutoLocked(&target);
                    }
                    else if (dispatch.Is(Command::FBT_CANCEL)) {
                        InvalidateFbtProfileWriteLocked();
                        g_fbtAuto={};
                    }
                    else {
                        vrfusion::FbtProfile candidate{};
                        if (!dispatch.Is(Command::FBT_RESET) && !vrfusion::ParseFbtProfile(cmd.substr(16), candidate))
                            reply = "ERROR:invalid-profile";
                        else {
                            InvalidateFbtProfileWriteLocked();
                            g_fbtAuto={};
                            lock.unlock();
                            if(!WriteFbtProfileWithSettingsLock(candidate))reply="ERROR:profile-save";
                        }
                    }
                }
                if(selectedActionLock.owns_lock())selectedActionLock.unlock();
                sendto(sock, reply.c_str(), static_cast<int>(reply.size()), 0, (sockaddr*)&clientAddr, clientLen);
                continue;
            }
            bool applied = dispatch.valid;
            if (dispatch.Is(Command::RECENTER_KINECT)) {
                applied=ApplyKinectRecenterLocked();
            } else if (dispatch.Is(Command::RESET_YAW_FIX)) {
                ResetHmdYawCorrection();
            } else if (dispatch.Is(Command::CONFIRM_YAW_NEUTRAL)) {
                const bool roomValid=g_kinectTracking.load() && !g_isFacingBack.load() &&
                    g_kinectTiltMailbox.MotionStable() && !g_fbtFreezeActive.load();
                applied=g_hmd ? g_hmd->ConfirmNeutralYawClick(dispatch.clickMs,roomValid) :
                    ConfirmHmdYawNeutral(SnapshotHmdYawCorrection().epoch,dispatch.clickMs,0.0f,false);
            } else if (dispatch.Is(Command::KINECT_TILT_UP)) {
                applied=g_kinectTiltMailbox.QueueRelative(3L,g_kinectTiltAngle.load());
            } else if (dispatch.Is(Command::KINECT_TILT_DOWN)) {
                applied=g_kinectTiltMailbox.QueueRelative(-3L,g_kinectTiltAngle.load());
            } else if (dispatch.Is(Command::KINECT_TILT_ZERO)) {
                applied=g_kinectTiltMailbox.QueueManual(0);
            } else if (dispatch.Is(Command::SET_KINECT_TILT)) {
                applied=g_kinectTiltMailbox.QueueManual(dispatch.ints[0]);
            } else if (dispatch.Is(Command::TOGGLE_KINECT_MOTOR_LOCK)) {
                g_kinectTiltMailbox.ToggleLock();
            } else if (dispatch.Is(Command::SET_KINECT_MOTOR_LOCK)) {
                try {g_kinectTiltMailbox.SetLocked(dispatch.ints[0]!=0);}catch(...) {applied=false;}
            } else if (dispatch.Is(Command::SET_KINECT_SEATED)) {
                try {
                    bool seated = (dispatch.ints[0] != 0);
                    g_kinectSeated = seated;
                    g_pendingSeatedChange.store(true);
                    g_kinectCenterObservation.Retire();
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::TOGGLE_KINECT_SEATED)) {
                g_kinectSeated = !g_kinectSeated;
                g_pendingSeatedChange.store(true);
                g_kinectCenterObservation.Retire();
            } else if (dispatch.Is(Command::SET_KINECT_HEIGHT)) {
                try {
                    float h = dispatch.number;
                    if (std::isfinite(h)) {
                        if (h < -2.0f) h = -2.0f;
                        if (h > 2.0f) h = 2.0f;
                        g_kinectHeightOffset.store(h);
                    }
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::KINECT_HEIGHT_UP)) {
                float h = g_kinectHeightOffset.load() + 0.05f;
                if (h > 2.0f) h = 2.0f;
                g_kinectHeightOffset.store(h);
            } else if (dispatch.Is(Command::KINECT_HEIGHT_DOWN)) {
                float h = g_kinectHeightOffset.load() - 0.05f;
                if (h < -2.0f) h = -2.0f;
                g_kinectHeightOffset.store(h);
            } else if (dispatch.Is(Command::KINECT_HEIGHT_ZERO)) {
                g_kinectHeightOffset = 0.0f;
            } else if (dispatch.Is(Command::SET_IPD)) {
                try {
                    float ipd = dispatch.number;
                    if (g_hmd && ipd >= 0.050f && ipd <= 0.080f) {
                        g_userIpdMeters = ipd;
                        g_hmd->SetIPD(ipd);
                    } else applied=false;
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::TOGGLE_KINECT_AUTO_TILT)) {
                g_kinectAutoTilt = !g_kinectAutoTilt;
            } else if (dispatch.Is(Command::SET_KINECT_AUTO_TILT)) {
                try {
                    g_kinectAutoTilt = (dispatch.ints[0] != 0);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::TOGGLE_KINECT_MIRROR)) {
                g_kinectMirror = !g_kinectMirror;
            } else if (dispatch.Is(Command::SET_KINECT_MIRROR)) {
                try {
                    g_kinectMirror = (dispatch.ints[0] != 0);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SET_NECK_OFFSET)) {
                try {
                    float v = dispatch.number;
                    if (v >= 0.0f && v <= 0.25f) g_neckOffsetMeters.store(v);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SET_CTRL_MODE)) {
                try {
                    int m = dispatch.ints[0];
                    g_ctrlOrientMode.store(m == 1 ? 1 : 0);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SET_DEADZONE)) {
                try {
                    float v = dispatch.number;
                    SetPadShaping(v,true);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SET_STICK_SENS)) {
                try {
                    float v = dispatch.number;
                    SetPadShaping(v,false);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SET_AUTO_YAW_FIX)) {
                try {
                    SetHmdYawConfirmationEnabled(dispatch.ints[0] != 0);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SET_CENTER_Z)) {
                try {
                    float v = dispatch.number;
                    if (std::isfinite(v) && v >= 0.8f && v <= 4.0f) g_kinectCenterZ.store(v);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SET_HAPTIC)) {
                try {
                    float v = dispatch.number;
                    if (v >= 0.0f && v <= 1.0f) g_hapticStrength.store(v);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::TEST_HAPTIC_L)) {
                std::lock_guard<std::mutex> lk(g_hapticMutex);
                g_hapticLeftAmp.store(1.0f);
                g_hapticLeftEndMs.store(GetTickCount64() + 300);
            } else if (dispatch.Is(Command::TEST_HAPTIC_R)) {
                std::lock_guard<std::mutex> lk(g_hapticMutex);
                g_hapticRightAmp.store(1.0f);
                g_hapticRightEndMs.store(GetTickCount64() + 300);
            } else if (dispatch.Is(Command::TEST_HAPTIC)) {
                uint64_t endMs = GetTickCount64() + 300;
                std::lock_guard<std::mutex> lk(g_hapticMutex);
                g_hapticLeftAmp.store(1.0f);
                g_hapticRightAmp.store(1.0f);
                g_hapticLeftEndMs.store(endMs);
                g_hapticRightEndMs.store(endMs);
            } else if (dispatch.Is(Command::SET_SMOOTH)) {
                try {
                    float v = dispatch.number;
                    if (v >= 0.0f && v <= 0.9f) g_kinectSmooth.store(v);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SET_XINPUT_IDX)) {
                try { std::lock_guard<std::mutex> routeLock(g_padRouteMutex);g_padRoute.Request(dispatch.ints[0]);g_xinputSlot.store(dispatch.ints[0]); } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SWAP_STICKS)) {
                try {
                    SetPadSwap(dispatch.ints[0] != 0);
                } catch (...) {applied=false;}
            } else if (dispatch.Is(Command::SET_STICK_SRC)) {
                SetPadStickSource(dispatch.ints[0],dispatch.ints[1]);
            } else if (dispatch.Is(Command::MAP_AXIS)) {
                const int vrAx=dispatch.ints[0], physAx=dispatch.ints[1], inv=dispatch.ints[2];
                const int n=dispatch.count;
                if (n >= 2 && vrAx >= 0 && vrAx < 4 && physAx >= -1 && physAx < 6) {
                    SetLegacyPadAxis(vrAx,physAx,inv,n==3);
                }
            } else if (dispatch.Is(Command::MAP_BTN)) {
                const int phys=dispatch.ints[0], act=dispatch.ints[1];
                {
                    if (phys >= 0 && phys < 16 && act >= 0 && act <= 12) {
                        SetLegacyPadButton(phys,act);
                    }
                }
            } else if (dispatch.Is(Command::RESET_MAP)) {
                ResetPadMapDefaults();
            } else if (dispatch.Is(Command::SHUTDOWN_KINECT)) {
                StopFbtProvider();
            } else if (dispatch.Is(Command::PHONE_BATT)) {
                try {
                    const int pct=dispatch.ints[0], chg=dispatch.ints[1];
                    if (g_hmd) {
                        g_hmd->SetBattery((float)pct / 100.0f, chg != 0);
                    } else applied=false;
                } catch (...) {applied=false;}
            }
            std::string reply = dispatch.valid && !applied ? "ERROR:command-not-applied" : vrfusion::DefaultDriverCommandReply(dispatch.valid);
            if (dispatch.Is(Command::GET_PAD)) {
                const PadMapping mapping=ReadPadMapping();
                reply=FormatPadMappingStatus(mapping,g_activePadSlot.load(),g_xinputSlot.load(),g_lastPadMask.load());
            } else if (dispatch.Is(Command::GET_KINECT_DIAG)) {
                // Bounded category-only snapshot. The exact route is loopback-only.
                vrfusion::KinectDiagnostic snapshot;vrfusion::KinectSdkPhaseSnapshot sdkPhase;
                {std::lock_guard<std::mutex> lock(g_kinectDiagnosticMutex);snapshot=g_kinectDiagnostic;sdkPhase=g_kinectSdkPhase;}
                // Independent current FBT mask freshness (same criterion as GET_STAT).
                // Never nest the diagnostic and FBT locks or expose any pose fields.
                bool maskFresh=false;uint64_t diagNow=0;
                {std::lock_guard<std::mutex> lock(g_fbtMutex);diagNow=GetTickCount64();maskFresh=FbtDiagnosticFresh(diagNow);}
                reply=snapshot.Format(diagNow,maskFresh)+sdkPhase.Format(diagNow);
            } else if (dispatch.Is(Command::GET_KINECT_BUDGET)) {
                vrfusion::KinectDiagnostic snapshot;
                {std::lock_guard<std::mutex> lock(g_kinectDiagnosticMutex);snapshot=g_kinectDiagnostic;}
                const bool current=g_running.load()&&g_kinectSelectedActive.load()&&g_kinectTracking.load();
                reply=snapshot.FormatBudget(GetTickCount64(),current);
            } else if (dispatch.Is(Command::GET_JOINT_CONFIDENCE)) {
                vrfusion::KinectJointShadowSnapshot snapshot;
                {std::lock_guard<std::mutex> lock(g_kinectDiagnosticMutex);snapshot=g_kinectDiagnostic.jointShadow;}
                const auto tilt=g_kinectTiltMailbox.StableGeneration();
                const bool current=g_running.load()&&g_kinectSelectedActive.load()&&g_kinectTracking.load()
                    &&!g_pendingSeatedChange.load();
                reply=snapshot.Format(GetTickCount64(),current,tilt,g_kinectSeated.load());
            } else if (dispatch.Is(Command::GET_PRESENT_CADENCE)) {
                reply=g_hmd?g_hmd->PresentCadenceReply():vrfusion::PresentCadence::Format(std::nullopt);
            } else if (dispatch.Is(Command::GET_RENDER_TIMING_EVIDENCE)) {
                reply=g_hmd?g_hmd->RenderTimingReply():"RENDER_TIMING_V1:UNKNOWN";
            } else if (dispatch.Is(Command::GET_CAPTURE_STAT)) {
                // Separate query: no expansion/truncation of legacy GET_STAT replies.
                reply = "CAPTURE:US=" + std::to_string(PhonePipeNowUs());
                const auto add = [&](const char* name, const std::atomic<uint64_t>& value) {
                    reply += ";" + std::string(name) + "=" + std::to_string(ReadCapture(value));
                };
                add("PRESENT", g_capture.present);
                add("OVERWRITTEN", g_capture.overwritten);
                add("DEQUEUED", g_capture.dequeued);
                add("OPEN_FAILED", g_capture.openFailed);
                add("KEY_ATTEMPTS", g_capture.keyAttempts);
                add("KEY_FAILED", g_capture.keyFailed);
                add("KEY_US", g_capture.keyUs);
                add("COPY_QUEUED", g_capture.copyQueued);
                add("MAP_ATTEMPTS", g_capture.mapAttempts);
                add("MAP_FAILED", g_capture.mapFailed);
                add("MAP_US", g_capture.mapUs);
                add("COMPOSE_US", g_capture.composeUs);
                add("POOL_DROPS", g_capture.poolDrops);
                add("PUBLISHED", g_capture.published);
                add("PIPE_WRITES", g_capture.pipeWrites);
                add("PIPE_WRITE_US", g_capture.pipeWriteUs);
                add("VSYNC_CALLS", g_capture.vsyncCalls);
                add("VSYNC_WAIT_US", g_capture.vsyncWaitUs);
                add("VSYNC_SPIN_US", g_capture.vsyncSpinUs);
                add("VSYNC_LATE", g_capture.vsyncLate);
                add("GPU_NATIVE_PUBLISHED",g_nativePublished);
                add("GPU_NATIVE_DROPS",g_nativeDrops);
            } else if (dispatch.Is(Command::GET_STAT) || dispatch.Is(Command::GET_TELEMETRY) || dispatch.Is(Command::PING)) {
                std::string currentPhoneIp;
                {
                    std::lock_guard<std::mutex> lock(g_phoneIpMutex);
                    currentPhoneIp = g_phoneSenderIp;
                }
                bool imuAliveBool = false;
                const uint64_t imuAgeRaw = ImuPacketAgeMs(imuAliveBool);
                const uint64_t nowMs = GetTickCount64();
                const int imuAlive = imuAliveBool ? 1 : 0;
                const int imuAgeMs = imuAgeRaw < 2147483647ULL ? static_cast<int>(imuAgeRaw) : 2147483647;

                // A selected passthrough mode is not proof of an available
                // camera image. Report only a fresh frame from this revision.
                const auto camera=GetKinectCameraSnapshot();

                const auto radar=ReadRadarTelemetry(GetTickCount64());
                const auto& [floorAgeMs,floorDistM,floorSideDeg,obstacleDist,obstacleAgeMs,
                    depthCoverageAgeMs,depthCoverage,depthCoverage3x3,depthLowEdgeBits]=radar;

                // Feet then knees, left then right. Each value is the current driver
                // quality at this poll, not proof the game has consumed the pose.
                const uint64_t legNow = GetTickCount64();
                const char legStatus[] = {
                    g_trackerLeftFoot ? g_trackerLeftFoot->LegStatusAt(legNow) : '-',
                    g_trackerRightFoot ? g_trackerRightFoot->LegStatusAt(legNow) : '-',
                    g_trackerLeftKnee ? g_trackerLeftKnee->LegStatusAt(legNow) : '-',
                    g_trackerRightKnee ? g_trackerRightKnee->LegStatusAt(legNow) : '-',
                    '\0'
                };
                const int64_t pipeEnded = g_phonePipeWriteEndedUs.load();
                const int64_t pipeStarted = g_phonePipeWriteStartedUs.load();
                const int64_t pipeNow = PhonePipeNowUs();
                char statBuf[1024];
                snprintf(statBuf, sizeof(statBuf),
                         "STAT:YAW=%.1f;PITCH=%.1f;ROLL=%.1f;IPD=%.1f;SHIFT=%d;KINECT=%d;KMIRROR=%d;TILT=%ld;SEATED=%d;HEIGHT=%.2f;AUTOTILT=%d;CAM=%d;KX=%.2f;KY=%.2f;KZ=%.2f;KPITCH=%.1f;KROLL=%.1f;MLOCK=%d;PHONE_IP=%s;IMU_ALIVE=%d;IMU_AGE=%d;OBS=%.2f;OBS_AGE=%d;NECK=%.2f;CMODE=%d;BACK=%d;YAWFIX=%.1f;FLOOR_AGE=%d;FLOOR_DIST=%.3f;FBT_LEGS=%s;PIPE_WRITE_US=%lld;PIPE_BUSY_US=%lld;PIPE_AGE_MS=%lld;PIPE_CAPTURE_US=%lld;PIPE_SCENE_FPS_MILLI=%lld;FLOOR_SIDE_DEG=%.2f;DEPTH_COV=%d,%d,%d;DEPTH_AGE=%d",
                         g_telemYaw.load(), g_telemPitch.load(), g_telemRoll.load(),
                         g_userIpdMeters * 1000.0f, g_viewportIpdShift.load(),
                         g_kinectTracking ? 1 : 0, g_kinectMirror ? 1 : 0,
                         g_kinectTiltAngle.load(), g_kinectSeated ? 1 : 0, g_kinectHeightOffset.load(),
                         g_kinectAutoTilt.load() ? 1 : 0,
                         camera.mode,
                         g_kinectAccX.load(), g_kinectAccY.load(), g_kinectAccZ.load(),
                         g_kinectPitch.load(), g_kinectRoll.load(),
                         g_kinectTiltMailbox.Locked() ? 1 : 0,
                         currentPhoneIp.c_str(), imuAlive, imuAgeMs, obstacleDist, obstacleAgeMs, g_neckOffsetMeters.load(), g_ctrlOrientMode.load(),
                         g_isFacingBack.load() ? 1 : 0, g_hmdYawCorrectionRad.load() * 57.29578f, floorAgeMs, floorDistM, legStatus,
                         static_cast<long long>(pipeEnded ? g_phonePipeWriteDurationUs.load() : -1),
                         static_cast<long long>(pipeStarted ? pipeNow - pipeStarted : -1),
                         static_cast<long long>(pipeEnded ? (pipeNow - pipeEnded) / 1000 : -1),
                         static_cast<long long>(pipeEnded ? g_phonePipeCaptureAgeUs.load() : -1),
                         static_cast<long long>(pipeEnded>0 && pipeNow>=pipeEnded && pipeNow-pipeEnded<=1500000 ? g_phonePipeSceneFpsMilli.load() : -1),
                         floorSideDeg, depthCoverage[0], depthCoverage[1], depthCoverage[2], depthCoverageAgeMs);
                {
                    std::lock_guard<std::mutex> lock(g_fbtMutex);
                    g_fbtAuto.Tick(nowMs);
                    const bool nativeActive=g_nativeActive.load();
                    const auto nativeUs=g_nativeSceneUs.load(), nativeNow=PhonePipeNowUs();
                    const auto nativeEpoch=g_nativeEpoch.load();
                    const auto nativeAge=nativeActive && !(nativeEpoch&1) && g_nativeSceneEpoch.load()==nativeEpoch &&
                        nativeUs>0 && nativeNow>=nativeUs ? (nativeNow-nativeUs)/1000 : -1;
                    const auto nativeFps=nativeAge>=0 && nativeAge<=1500?g_nativeSceneFpsMilli.load():-1;
                    reply = std::string(statBuf)+";GPU_NATIVE_ACTIVE="+(nativeActive?"1":"0")
                        +";GPU_NATIVE_SCENE_FPS_MILLI="+std::to_string(nativeFps)
                        +";GPU_NATIVE_AGE_MS="+std::to_string(nativeAge)
                        +";GPU_NATIVE_PUBLISHED="+std::to_string(g_nativePublished.load())
                        +";GPU_NATIVE_DROPS="+std::to_string(g_nativeDrops.load())
                        +";PIPE_STALE_DROPS="+std::to_string(g_phonePipeStaleDrops.load())
                        +";CAM_READY="+(camera.frameAgeMs>=0?"1":"0")
                        +";CAM_FRAME_AGE_MS="+std::to_string(camera.frameAgeMs)
                        + ";FBT_PROFILE=" + vrfusion::FormatFbtProfile(g_fbtProfile)
                         + ";FBT_CAL=" + vrfusion::FbtStatusName(g_fbtProfileSaving?vrfusion::FbtStatus::Sampling:g_fbtAuto.status)
                        + ";FBT_SAMPLES=" + std::to_string(g_fbtAuto.count)
                        + ";FBT_REASON=" + (g_fbtProfileSaving?"saving":g_fbtAuto.reason)
                        + ";FBT_MODE=" + (g_fbtAuto.avatarMode?"avatar":"body")
                        + ";FBT_ERROR_PM=" + std::to_string(g_fbtAuto.fit.errorPermille)
                        + ";FBT_LIMITS=" + std::to_string(g_fbtAuto.fit.limited)
                        + ";FBT_ERRORS_PM=" + vrfusion::FormatFbtProfile(g_fbtAuto.fit.errors);
                    {
                        const bool depthGridFresh = depthCoverageAgeMs >= 0 && depthCoverageAgeMs < vrfusion::kMaxFloorAgeMs;
                        reply += ";DEPTH_GRID9=";
                        for (int i = 0; i < 9; ++i) {
                            if (i > 0) reply += ',';
                            reply += std::to_string(depthGridFresh ? depthCoverage3x3[i] : -1);
                        }
                        reply += ";DEPTH_EDGE_BITS=" + std::to_string(depthGridFresh ? static_cast<unsigned>(depthLowEdgeBits) : 0U);
                    }
                    if(ntohl(clientAddr.sin_addr.s_addr)==INADDR_LOOPBACK) {
                        const bool fresh=FbtDiagnosticFresh(nowMs);
                        const uint64_t freezeNow=GetTickCount64();g_fbtFreeze.Tick(freezeNow);SyncFbtFreezeActiveLocked();
                        reply+=std::string(";FBT_FREEZE=")+vrfusion::FbtFreezeStatusName(g_fbtFreeze.status)+";FBT_FREEZE_SAMPLES="+std::to_string(g_fbtFreeze.count)
                             +";FBT_FREEZE_LEFT_MS="+std::to_string(g_fbtFreeze.LeftMs(freezeNow))+";FBT_FREEZE_REASON="+g_fbtFreeze.reason+";FBT_DESKTOP_READY="+(g_fbtFreeze.DesktopAvailable()?"1":"0")+";FBT_DESKTOP_LOCKED="+(g_fbtFreeze.desktopLocked?"1":"0");
                        if(g_fbtFreeze.status==vrfusion::FbtFreezeStatus::Frozen) reply+=";FBT_FREEZE_ID="+std::to_string(g_fbtFreeze.frozenAt);
                        reply += ";FBT_OFFSETS_CM="+vrfusion::FormatFbtOffsets(g_fbtOffsets)+";FBT_XYZ_STATUS="+g_fbtOffsetStatus
                                +";FBT_JOINTS="+std::to_string(fresh?g_fbtDiagnostic.joints:0)
                                +";FBT_SEGMENTS="+std::to_string(fresh?g_fbtDiagnostic.segments:0)
                                +";FBT_FRAMES="+std::to_string(fresh?g_fbtDiagnostic.frames:0)
                                +";FBT_XYZ_APPLIED="+std::to_string(fresh?g_fbtDiagnostic.applied:0)
                                +";FBT_POSE_AGE_MS="+std::to_string(fresh?nowMs-g_fbtDiagnostic.time:99999);
                    }
                }
                // Append only after the final STAT assignment and outside the
                // FBT lock. This is a local readiness hint, not authorization.
                if (local) {
                    // Read the aggregate against one selected sensor lifetime. No
                    // SDK/network call inside the selector lock.
                    std::unique_lock<std::mutex> depthRouteOwner(g_kinectSensorMutex,std::defer_lock);
                    if(!selectedActionLock.owns_lock())depthRouteOwner.lock();
                    const auto depthTilt=g_kinectTiltMailbox.StableGeneration();
                    const auto depthStability=ReadDepthStability(GetTickCount64(),depthTilt);
                    if(depthStability&&g_kinectSensorSelector.Active()&&g_running.load()&&g_kinectSelectedActive.load()&&depthTilt==g_kinectTiltMailbox.StableGeneration())
                        reply += ";DEPTH_STABILITY="+vrfusion::FormatDepthStability(*depthStability);
                    const auto seated=g_kinectSeated.load();
                    std::optional<vrfusion::DepthPairReport> pair;
                    {
                        std::lock_guard<std::mutex> sample(g_obstacleSampleMutex);
                        if(!g_depthPairRetired.load()&&g_kinectSensorSelector.Active()&&g_running.load()&&g_kinectSelectedActive.load()&&
                            g_kinectTracking.load()&&!g_pendingSeatedChange.load())
                            pair=g_depthPair.Read(g_kinectSensorSelector.ActiveRoute(),depthTilt,seated,GetTickCount64());
                    }
                    if(pair&&!g_depthPairRetired.load()&&depthTilt==g_kinectTiltMailbox.StableGeneration()&&seated==g_kinectSeated.load()&&
                        !g_pendingSeatedChange.load()&&g_running.load()&&g_kinectSelectedActive.load()&&g_kinectTracking.load())
                        reply += ";DEPTH_PAIR="+vrfusion::FormatDepthPair(*pair);
                    const auto sole=ReadSoleReference(g_kinectSensorSelector.ActiveRoute(),depthTilt,GetTickCount64());
                    if(sole&&g_kinectSensorSelector.Active()&&!g_kinectSeated.load()&&!g_pendingSeatedChange.load()&&depthTilt==g_kinectTiltMailbox.StableGeneration())
                        reply += ";SOLE_REFERENCE="+vrfusion::FormatSoleReference(*sole);
                }
                if (local&&g_hmd) {
                    if(const auto pip=g_hmd->RawPipReply())reply += ";RAW_PIP="+vrfusion::FormatRawPip(*pip);
                }
                if (local) {
                    if(const auto submitted=ReadFbtSubmission(GetTickCount64()))
                        reply += ";FBT_SUBMISSION="+vrfusion::FormatFbtSubmission(*submitted);
                }
                if (local) {
                    bool yawImuAlive=false;
                    const auto yawImuAge=ImuPacketAgeMs(yawImuAlive);
                    reply += std::string(";YAW_NEUTRAL_READY=")+
                        (yawImuAlive && yawImuAge < vrfusion::HmdImuStream::kGyroHoldMs &&
                         g_kinectTracking.load() && !g_isFacingBack.load() &&
                         g_kinectTiltMailbox.MotionStable() && !g_fbtFreezeActive.load() &&
                         HmdYawNeutralReady(GetTickCount64()) ? "1" : "0");
                }
            }
            if(selectedActionLock.owns_lock())selectedActionLock.unlock();
            sendto(sock, reply.c_str(), (int)reply.size(), 0, (sockaddr*)&clientAddr, clientLen);
        }
    }
    closesocket(sock);
}

// ════════════════════════════════════════════════════════════════════
//  Gamepad Polling + Keep-Alive Thread
// ════════════════════════════════════════════════════════════════════
static bool PublishGamepadInputs(const XINPUT_STATE& state, int slot,bool forceLifecycle=false,const PadMapping* snapshot=nullptr) {
    const PadMapping mapping=snapshot?*snapshot:ReadPadMapping();
    const bool left=g_ctrlLeft&&g_ctrlLeft->IsActivated()&&g_ctrlLeft->UpdateFromXInput(state, mapping, true, slot,forceLifecycle);
    const bool right=g_ctrlRight&&g_ctrlRight->IsActivated()&&g_ctrlRight->UpdateFromXInput(state, mapping, false, slot,forceLifecycle);
    return left&&right;
}
static void RetireGamepadInputs() {
    // Best-effort terminal neutral publication while the existing components
    // still belong to this driver. Force even if a recent neutral failed and
    // the runtime retry timer would otherwise skip it. No retry loop on exit.
    const XINPUT_STATE neutral{};
    PublishGamepadInputs(neutral,-1,true);
    g_lastPadMask.store(0);g_activePadSlot.store(-1);
}

static vrfusion::c5::LocalMenuOwner g_menuOwner;
static void GamepadThread() {
    vrfusion::MotorOutput motorOutput;
    vrfusion::HapticArbiter hapticArbiter;
    vrfusion::GamepadInputOwner inputGate;
    uint64_t lastMenuSession=0;
    int lastSlot = -1;
    uint64_t lastRequestGeneration;
    {std::lock_guard<std::mutex> lock(g_padRouteMutex);lastRequestGeneration=g_padRoute.BeginPoll().generation;}
    auto nextRescan = std::chrono::steady_clock::time_point{};
    auto sendMotors = [](int slot, std::uint16_t left, std::uint16_t right) {
        XINPUT_VIBRATION vib{};
        vib.wLeftMotorSpeed = left;
        vib.wRightMotorSpeed = right;
        return XInputSetState(static_cast<DWORD>(slot), &vib) == ERROR_SUCCESS;
    };
    while (g_running) {
        vrfusion::PadRoute::Poll routePoll;
        {std::lock_guard<std::mutex> routeLock(g_padRouteMutex);routePoll=g_padRoute.BeginPoll();}
        const int reqSlot = routePoll.req;
        const uint64_t routeStamp=GetTickCount64(); // before entering any native XInput read
        const auto pollNow = std::chrono::steady_clock::now();
        const bool requestChanged=routePoll.generation!=lastRequestGeneration;
        if (requestChanged) {
            lastRequestGeneration=routePoll.generation;
            nextRescan = pollNow;
        }
        int foundSlot = -1;
        bool observedLoss=requestChanged;
        XINPUT_STATE state{};
        if (lastSlot >= 0 && (reqSlot < 0 || reqSlot == lastSlot)) {
            if (XInputGetState(static_cast<DWORD>(lastSlot), &state) == ERROR_SUCCESS) {
                foundSlot = lastSlot;
            } else {
                observedLoss=true;
                std::lock_guard<std::mutex> lock(g_padRouteMutex);g_padRoute.Lose(routePoll);
            }
        }
        if (foundSlot < 0 && pollNow >= nextRescan) {
            nextRescan = pollNow + std::chrono::milliseconds(500);
            if (reqSlot >= 0 && reqSlot <= 3) {
                if (XInputGetState(static_cast<DWORD>(reqSlot), &state) == ERROR_SUCCESS) {
                    foundSlot = reqSlot;
                }
            } else {
                for (DWORD sIdx = 0; sIdx < 4; sIdx++) {
                    if (XInputGetState(sIdx, &state) == ERROR_SUCCESS) {
                        foundSlot = static_cast<int>(sIdx);
                        break;
                    }
                }
            }
        }
        if (!vrfusion::PadRoute::ReadWindowCurrent(routeStamp,GetTickCount64())) {
            foundSlot=-1; state={}; observedLoss=true; nextRescan={};
        }
        // Revoke an observed loss/transition before any RNG, motor or input work.
        bool needsEpoch=false;
        {std::lock_guard<std::mutex> lock(g_padRouteMutex);needsEpoch=g_padRoute.PrepareObservation(routePoll,foundSlot,observedLoss,routeStamp);}
        std::uint16_t curL = 0, curR = 0;
        uint32_t mask = 0;
        if (foundSlot >= 0) {
            WORD b = state.Gamepad.wButtons;
            if (b & XINPUT_GAMEPAD_A) mask |= (1u << 0);
            if (b & XINPUT_GAMEPAD_B) mask |= (1u << 1);
            if (b & XINPUT_GAMEPAD_X) mask |= (1u << 2);
            if (b & XINPUT_GAMEPAD_Y) mask |= (1u << 3);
            if (b & XINPUT_GAMEPAD_LEFT_SHOULDER) mask |= (1u << 4);
            if (b & XINPUT_GAMEPAD_RIGHT_SHOULDER) mask |= (1u << 5);
            if (b & XINPUT_GAMEPAD_BACK) mask |= (1u << 6);
            if (b & XINPUT_GAMEPAD_START) mask |= (1u << 7);
            if (b & XINPUT_GAMEPAD_LEFT_THUMB) mask |= (1u << 8);
            if (b & XINPUT_GAMEPAD_RIGHT_THUMB) mask |= (1u << 9);
            if (b & XINPUT_GAMEPAD_DPAD_UP) mask |= (1u << 10);
            if (b & XINPUT_GAMEPAD_DPAD_DOWN) mask |= (1u << 11);
            if (b & XINPUT_GAMEPAD_DPAD_LEFT) mask |= (1u << 12);
            if (b & XINPUT_GAMEPAD_DPAD_RIGHT) mask |= (1u << 13);
            if (state.Gamepad.bLeftTrigger > 120) mask |= (1u << 14);
            if (state.Gamepad.bRightTrigger > 120) mask |= (1u << 15);
        }

        // A failed sticky-slot poll invalidates the old route even if this
        // iteration immediately rescans and sees the same numeric slot.
        std::string epoch;
        if(needsEpoch) {try {epoch=NewOpaqueDriverEpoch();} catch (...) {}}
        {
            std::lock_guard<std::mutex> lock(g_padRouteMutex);
            if(g_running&&g_padRoute.Current(routePoll)&&
                vrfusion::PadRoute::ReadWindowCurrent(routeStamp,GetTickCount64())) {
                g_padRoute.Observe(routePoll,foundSlot,mask,observedLoss,routeStamp,epoch);
            } else {
                // The native read/RNG may have crossed a new request, even
                // A->B->A, or exceeded the original read window. If this is
                // still the same owned route, retire its old proof too.
                g_padRoute.Lose(routePoll);
                foundSlot=-1;mask=0;state={};observedLoss=true;
                lastRequestGeneration=g_padRoute.BeginPoll().generation;
                nextRescan={};
            }
            g_activePadSlot.store(foundSlot);g_lastPadMask.store(mask);
        }

        // A failed sticky poll or changed request generation is a motor
        // ownership boundary even when the numeric slot has not changed.
        if (foundSlot != lastSlot || observedLoss) {
            hapticArbiter.Reset();
            std::lock_guard<std::mutex> lk(g_hapticMutex);
            g_hapticLeftAmp.store(0.0f);
            g_hapticRightAmp.store(0.0f);
            g_hapticLeftEndMs.store(0);
            g_hapticRightEndMs.store(0);
            lastSlot = foundSlot;
        }

        // A route loss, request transition or stale epoch cannot publish held
        // game input, even if a rescan found the same numeric slot immediately.
        // One mapping snapshot governs the neutral proof and both publications.
        PadMapping mapping{};
        vrfusion::c5::Ticket ticket{};
        // Lock order matches the route-authorized map commands. No OpenVR
        // call while these locks are held. One exact source snapshot binds
        // the local lease and the real two-controller publication.
        {
            std::lock_guard<std::mutex> routeLock(g_padRouteMutex);
            std::lock_guard<std::mutex> mapLock(g_padMapMutex);
            mapping=g_padMap;
            const auto checked=GetTickCount64();
            const auto scope=g_running&&foundSlot>=0&&g_padRoute.Current(routePoll)&&
                vrfusion::PadRoute::ReadWindowCurrent(routeStamp,checked)?g_padRoute.MenuScope(mapping.version,
                    mapping.buttons[6]==0&&mapping.buttons[7]==0,checked):vrfusion::c5::Scope{};
            ticket=g_menuOwner.Observe(scope,checked);
        }
        const auto physical=ReadPhysicalPadInput(state);
        const bool menuSessionChanged=lastMenuSession!=ticket.session;
        lastMenuSession=ticket.session;
        const auto ownership=inputGate.Begin(foundSlot>=0,requestChanged||observedLoss||menuSessionChanged,
            needsEpoch,static_cast<bool>(ticket),routeStamp,physical,mapping);
        bool menuVisible=false;
        if(ownership.publishGame) {
            PublishGamepadInputs(state,foundSlot,false,&mapping);
        } else {
            const XINPUT_STATE neutral{};
            const bool published=PublishGamepadInputs(neutral,-1,false,&mapping);
            menuVisible=inputGate.CompleteNeutral(ownership.mappedNeutral,published);
        }
        if(ticket){
            // Revalidate after the actual publication. A racing map/route
            // change can never produce a visible receipt from old input.
            std::lock_guard<std::mutex> routeLock(g_padRouteMutex);
            std::lock_guard<std::mutex> mapLock(g_padMapMutex);
            const auto checked=GetTickCount64();
            const auto current=g_running&&g_padRoute.Current(routePoll)&&
                vrfusion::PadRoute::ReadWindowCurrent(routeStamp,checked)?g_padRoute.MenuScope(g_padMap.version,
                    g_padMap.buttons[6]==0&&g_padMap.buttons[7]==0,checked):vrfusion::c5::Scope{};
            g_menuOwner.Confirm(ticket,current,menuVisible,checked);
        }

        // Never send a nonzero pulse in the observed-loss iteration, even
        // if a new event arrived after clearing the previous pending state.
        if (foundSlot >= 0 && !observedLoss) {
            uint64_t nowH = GetTickCount64();
            const float str = g_hapticStrength.load();
            const float radarStr = std::isfinite(str) ? std::clamp(str, 0.0f, 1.0f) : 0.0f;
            {
                std::lock_guard<std::mutex> lk(g_hapticMutex);
                float lAmp = (nowH < g_hapticLeftEndMs.load()) ? g_hapticLeftAmp.load() * str : 0.0f;
                float rAmp = (nowH < g_hapticRightEndMs.load()) ? g_hapticRightAmp.load() * str : 0.0f;
                if (lAmp > 1.0f) lAmp = 1.0f;
                if (rAmp > 1.0f) rAmp = 1.0f;
                curL = static_cast<std::uint16_t>(lAmp * 65535.0f);
                curR = static_cast<std::uint16_t>(rAmp * 65535.0f);
            }
            // Evaluate R3 arbiter outside g_hapticMutex (no nested locks).
            // Only confirmed sources: game haptics and fresh radar distance.
            // Zero strength disables radarOptIn immediately (cancels any active pulse).
            const bool radarOptIn = g_optInRadarHaptic.load(std::memory_order_relaxed) && (radarStr > 0.0f);
            bool depthKnown = false;
            bool radarNear = false;
            if (radarOptIn) {
                const auto rad = ReadRadarTelemetry(nowH);
                depthKnown = (rad.obstacleAgeMs >= 0 && rad.obstacleAgeMs < vrfusion::kMaxFloorAgeMs &&
                              std::isfinite(rad.obstacleDist) && rad.obstacleDist >= 0.0f && rad.obstacleDist < 90.0f);
                radarNear = depthKnown && (rad.obstacleDist <= 0.45f);
            }
            vrfusion::HapticArbiterInput hin{};
            hin.connected = true;
            hin.stopped = !g_running.load(std::memory_order_relaxed);
            hin.cancelled = observedLoss;
            hin.radarOptIn = radarOptIn;
            hin.menuOptIn = false;
            hin.menuPulseRequested = false;
            hin.depthKnown = depthKnown;
            hin.timestampMs = nowH;
            hin.gameLeft = curL;
            hin.gameRight = curR;
            hin.radarObstacleNear = radarNear;
            hin.radarSide = 0;
            const auto hout = hapticArbiter.Evaluate(hin);
            if (hout.owner == vrfusion::HapticSource::Radar) {
                curL = static_cast<std::uint16_t>(static_cast<float>(hout.left) * radarStr);
                curR = static_cast<std::uint16_t>(static_cast<float>(hout.right) * radarStr);
            } else {
                curL = hout.left;
                curR = hout.right;
            }
        }
        motorOutput.Update(foundSlot, curL, curR, sendMotors, observedLoss);
        Sleep(foundSlot >= 0 ? 10 : 50);
    }
    {std::lock_guard<std::mutex> lock(g_padRouteMutex);g_padRoute.Reset(g_xinputSlot.load());}
    g_menuOwner.Retire();
    RetireGamepadInputs();
    motorOutput.Update(-1, 0, 0, sendMotors);
}

// ════════════════════════════════════════════════════════════════════
//  Server Driver Provider
// ════════════════════════════════════════════════════════════════════
class CVRFusionServerDriver : public IServerTrackedDeviceProvider {
public:
    EVRInitError Init(IVRDriverContext* ctx) override {
        VR_INIT_SERVER_DRIVER_CONTEXT(ctx);
        WSADATA wsa{};
        m_wsaStarted = (WSAStartup(MAKEWORD(2, 2), &wsa) == 0);
        timeBeginPeriod(1);
        LoadFbtProfile();
        LoadOptionalGuardSettings();

        // 1. Register HMD
        { std::lock_guard<std::mutex> lock(g_imuSessionMutex); g_imuSession = {}; }
        { std::lock_guard<std::mutex> lock(g_phoneIpMutex); g_phoneSenderIp.clear(); }
        g_lastImuPacketTime.store(0);
        g_hmd = new CVRFusionHMD();
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_hmd", TrackedDeviceClass_HMD, g_hmd);

        // 2. Register Controllers
        g_ctrlLeft  = new CVRFusionController(TrackedControllerRole_LeftHand);
        g_ctrlRight = new CVRFusionController(TrackedControllerRole_RightHand);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_ctrl_left",  TrackedDeviceClass_Controller, g_ctrlLeft);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_ctrl_right", TrackedDeviceClass_Controller, g_ctrlRight);

        // 3. Register Full Body Trackers (Waist, Chest, Feet, Knees, Elbows)
        g_trackerWaist      = new CVRFusionTracker("vrfusion_tracker_waist", "TrackerRole_Waist", 0);
        g_trackerChest      = new CVRFusionTracker("vrfusion_tracker_chest", "TrackerRole_Chest", 1);
        g_trackerLeftFoot   = new CVRFusionTracker("vrfusion_tracker_left_foot", "TrackerRole_LeftFoot", 2, &g_kinectSeated);
        g_trackerRightFoot  = new CVRFusionTracker("vrfusion_tracker_right_foot", "TrackerRole_RightFoot", 3, &g_kinectSeated);
        g_trackerLeftKnee   = new CVRFusionTracker("vrfusion_tracker_left_knee", "TrackerRole_LeftKnee", 4, &g_kinectSeated);
        g_trackerRightKnee  = new CVRFusionTracker("vrfusion_tracker_right_knee", "TrackerRole_RightKnee", 5, &g_kinectSeated);
        g_trackerLeftElbow  = new CVRFusionTracker("vrfusion_tracker_left_elbow", "TrackerRole_LeftElbow", 6);
        g_trackerRightElbow = new CVRFusionTracker("vrfusion_tracker_right_elbow", "TrackerRole_RightElbow", 7);

        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_tracker_waist",       TrackedDeviceClass_GenericTracker, g_trackerWaist);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_tracker_chest",       TrackedDeviceClass_GenericTracker, g_trackerChest);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_tracker_left_foot",   TrackedDeviceClass_GenericTracker, g_trackerLeftFoot);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_tracker_right_foot",  TrackedDeviceClass_GenericTracker, g_trackerRightFoot);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_tracker_left_knee",   TrackedDeviceClass_GenericTracker, g_trackerLeftKnee);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_tracker_right_knee",  TrackedDeviceClass_GenericTracker, g_trackerRightKnee);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_tracker_left_elbow",  TrackedDeviceClass_GenericTracker, g_trackerLeftElbow);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_tracker_right_elbow", TrackedDeviceClass_GenericTracker, g_trackerRightElbow);

        // 4. Register Kinect 360 Sensor as a SteamVR Tracking Reference (Base Station visible in VR)
        g_baseStation = new CVRFusionBaseStation();
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_kinect_basestation", TrackedDeviceClass_TrackingReference, g_baseStation);

        // Start a fresh selection lifetime before the command receiver can
        // accept a stale request. Retire queued motor/seated/camera work.
        {std::lock_guard<std::mutex> lock(g_kinectSensorMutex);g_kinectSensorSelector={};g_elbowPreview={};g_kinectCenterObservation.Retire();}
        SetKinectSelectedActive(false);g_pendingSeatedChange.store(false);
        RetireRadarSensorSamples();
        {std::lock_guard<std::mutex> lock(g_fbtSubmissionMutex);g_fbtSubmission.Reset();g_fbtSubmissionEpoch.fetch_add(1);}
        {std::lock_guard<std::mutex> lock(g_kinectDiagnosticMutex);g_kinectSdkPhase={};}
        const bool motorWasLocked=g_kinectTiltMailbox.Locked();g_kinectTiltMailbox.SetLocked(true);g_kinectTiltMailbox.SetLocked(motorWasLocked);
        SetKinectCameraAvailability(false,false);SetKinectCameraMode(0);
        // Start threads
        {std::lock_guard<std::mutex> lock(g_padRouteMutex);g_padRoute.Reset(g_xinputSlot.load());}
        g_running = true;
        m_udpThread     = std::thread(UdpReceiverThread);
        m_kinectThread  = std::thread(KinectThread);
        m_gamepadThread = std::thread(GamepadThread);
        m_menuThread    = std::thread([]{g_menuOwner.Worker(g_running);});
        m_cmdThread     = std::thread(DriverCommandThread);

        return VRInitError_None;
    }

    void Cleanup() override {
        StopFbtProvider();
        {std::lock_guard<std::mutex> lock(g_padRouteMutex);g_padRoute.Reset(g_xinputSlot.load());}
        if (m_udpThread.joinable())     m_udpThread.join();
        if (m_kinectThread.joinable())  m_kinectThread.join();
        if (m_gamepadThread.joinable()) m_gamepadThread.join();
        if (m_menuThread.joinable())    m_menuThread.join();
        if (m_cmdThread.joinable())     m_cmdThread.join();
        {std::lock_guard<std::mutex> lock(g_fbtMutex);g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();}
        delete g_hmd;               g_hmd = nullptr;
        delete g_ctrlLeft;          g_ctrlLeft = nullptr;
        delete g_ctrlRight;         g_ctrlRight = nullptr;
        delete g_trackerWaist;      g_trackerWaist = nullptr;
        delete g_trackerChest;      g_trackerChest = nullptr;
        delete g_trackerLeftFoot;   g_trackerLeftFoot = nullptr;
        delete g_trackerRightFoot;  g_trackerRightFoot = nullptr;
        delete g_trackerLeftKnee;   g_trackerLeftKnee = nullptr;
        delete g_trackerRightKnee;  g_trackerRightKnee = nullptr;
        delete g_trackerLeftElbow;  g_trackerLeftElbow = nullptr;
        delete g_trackerRightElbow; g_trackerRightElbow = nullptr;
        delete g_baseStation;       g_baseStation = nullptr;
        if (m_wsaStarted) { WSACleanup(); m_wsaStarted = false; }
        timeEndPeriod(1);
    }

    const char* const* GetInterfaceVersions() override { return k_InterfaceVersions; }

    void RunFrame() override {
        if(g_hmd&&g_hmd->IsActivated())g_hmd->PollRenderTimingEvidence();
        // Drain events & dispatch VR haptic vibration to XInput gamepad
        VREvent_t vrEvent;
        while (VRServerDriverHost()->PollNextEvent(&vrEvent, sizeof(vrEvent))) {
            if (g_hmd && g_hmd->IsActivated() && PhoneFrameGate::IsHmdWakeEvent(vrEvent, g_hmd->GetDeviceId())) {
                g_hmd->LeaveDeviceStandby();
            }
            if (vrEvent.eventType == VREvent_Input_HapticVibration) {
                auto& hv = vrEvent.data.hapticVibration;
                uint64_t durMs = vrfusion::HapticDurationMs(hv.fDurationSeconds);
                uint64_t endMs = GetTickCount64() + durMs;
                float amp = hv.fAmplitude;
                if (!(amp >= 0.0f)) amp = 0.0f;
                if (amp > 1.0f) amp = 1.0f;
                std::lock_guard<std::mutex> lk(g_hapticMutex);
                const auto matchCtrl = [&](const CVRFusionController* ctrl) {
                    if (!ctrl) return false;
                    const auto h = ctrl->GetHapticHandle();
                    const auto c = ctrl->GetContainer();
                    return (h != k_ulInvalidInputComponentHandle && hv.componentHandle == h) ||
                           (c != k_ulInvalidPropertyContainer && hv.containerHandle == c);
                };
                if (matchCtrl(g_ctrlLeft)) {
                    g_hapticLeftAmp.store(amp);
                    g_hapticLeftEndMs.store(endMs);
                } else if (matchCtrl(g_ctrlRight)) {
                    g_hapticRightAmp.store(amp);
                    g_hapticRightEndMs.store(endMs);
                }
            }
        }

        if (g_hmd && g_hmd->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_hmd->GetDeviceId(), g_hmd->GetPose(), sizeof(DriverPose_t));

        if (g_ctrlLeft && g_ctrlLeft->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_ctrlLeft->GetDeviceId(), g_ctrlLeft->GetPose(), sizeof(DriverPose_t));

        if (g_ctrlRight && g_ctrlRight->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_ctrlRight->GetDeviceId(), g_ctrlRight->GetPose(), sizeof(DriverPose_t));

        // Preserve the actual host-call order and evaluate each final pose once.
        // Sample completion, not a second diagnostic GetPose or a raw joint guess.
        const auto submissionEpoch=g_fbtSubmissionEpoch.load();
        const auto submissionStart=GetTickCount64();
        std::array<char,8> submitted{};submitted.fill('-');
        const auto publishFbt=[&](size_t i,CVRFusionTracker* tracker){
            if(!tracker||!tracker->IsActivated())return;
            vrfusion::FbtOutputFlags flags;
            const auto pose=tracker->PoseForPublication(&flags);
            VRServerDriverHost()->TrackedDevicePoseUpdated(tracker->GetDeviceId(),pose,sizeof(DriverPose_t));
            submitted[i]=vrfusion::FbtSubmissionCode(pose.deviceIsConnected,pose.poseIsValid,pose.result==TrackingResult_Running_OK,flags);
        };
        publishFbt(0,g_trackerWaist);publishFbt(1,g_trackerChest);
        publishFbt(2,g_trackerLeftFoot);publishFbt(3,g_trackerRightFoot);
        publishFbt(4,g_trackerLeftKnee);publishFbt(5,g_trackerRightKnee);
        publishFbt(6,g_trackerLeftElbow);publishFbt(7,g_trackerRightElbow);
        const auto submissionFinished=GetTickCount64();
        {std::lock_guard<std::mutex> lock(g_fbtSubmissionMutex);
            if(g_running.load()&&submissionEpoch==g_fbtSubmissionEpoch.load())
                g_fbtSubmission.Commit(submissionStart,submissionFinished,submitted);
        }

        if (g_baseStation && g_baseStation->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_baseStation->GetDeviceId(), g_baseStation->GetPose(), sizeof(DriverPose_t));
    }

    bool ShouldBlockStandbyMode() override { return false; }
    void EnterStandby() override {
        if (g_hmd) g_hmd->SetRuntimeStandby(true);
    }
    void LeaveStandby() override {
        if (g_hmd) g_hmd->SetRuntimeStandby(false);
    }

private:
    bool m_wsaStarted = false;
    std::thread m_udpThread;
    std::thread m_kinectThread;
    std::thread m_gamepadThread;
    std::thread m_menuThread;
    std::thread m_cmdThread;
};

// ════════════════════════════════════════════════════════════════════
//  DLL exports
// ════════════════════════════════════════════════════════════════════
static CVRFusionServerDriver g_driverProvider;

extern "C" __declspec(dllexport)
void CALLBACK ShutdownKinectIR(HWND, HINSTANCE, LPSTR, int) {
    // Legacy rundll32 export cannot prove which sensor the owning driver
    // selected. Deliberately do nothing; the owned worker turns off its own IR.
}

extern "C" __declspec(dllexport)
void* HmdDriverFactory(const char* pInterfaceName, int* pReturnCode) {
    if (pInterfaceName && !strcmp(pInterfaceName, IServerTrackedDeviceProvider_Version)) {
        if (pReturnCode) *pReturnCode = VRInitError_None;
        return static_cast<IServerTrackedDeviceProvider*>(&g_driverProvider);
    }
    if (pReturnCode) *pReturnCode = VRInitError_Init_InterfaceNotFound;
    return nullptr;
}
