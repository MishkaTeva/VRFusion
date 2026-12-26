// VRFusion SteamVR Driver
// Full HMD + 2 Controllers + Full Body Trackers (Waist, Feet, Knees) via Kinect 360 SDK v1.8
// S21 FE Phone sends IMU over UDP 9550
// Xbox Controller mapped to VR controllers with anti-sleep keep-alive

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <ole2.h>
#include <winsock2.h>
#include <ws2tcpip.h>
#include <openvr_driver.h>
#include <thread>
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

#include <NuiApi.h>
#include <Xinput.h>

#include "haptic_output.h"
#include "floor_geometry.h"
#include "fbt_calibration.h"
#include "kinect_camera.h"
#include "kinect_camera_pipe.h"
#include "hmd_imu.h"
#include "imu_session.h"
#include "stereo_layout.h"
#include "display_settings_command.h"
#include "stereo_frame_pool.h"
#include "gpu_stream_producer.h"
#include "gpu_stream_gate.h"
#include "audio_endpoints_win.h"

using namespace vr;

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
static std::mutex g_radarStateMutex;
static float g_radarFloorPlane[4] = { 0.0f, 1.0f, 0.0f, 1.0f };
static uint64_t g_lastRadarFloorSampleMs = 0;

// Build a normalized OpenVR quaternion from Right (+X), Up (+Y) basis vectors
static vr::HmdQuaternion_t MakeQuatFromAxes(
    float rx, float ry, float rz,
    float ux, float uy, float uz)
{
    float rlen = std::sqrt(rx*rx + ry*ry + rz*rz);
    float ulen = std::sqrt(ux*ux + uy*uy + uz*uz);
    if (rlen < 1e-4f || ulen < 1e-4f) return { 1.0, 0.0, 0.0, 0.0 };
    rx /= rlen; ry /= rlen; rz /= rlen;
    ux /= ulen; uy /= ulen; uz /= ulen;

    // Z = X x Y (OpenVR +Z is back, -Z is forward)
    float zx = ry * uz - rz * uy;
    float zy = rz * ux - rx * uz;
    float zz = rx * uy - ry * ux;
    float zlen = std::sqrt(zx*zx + zy*zy + zz*zz);
    if (zlen < 1e-4f) return { 1.0, 0.0, 0.0, 0.0 };
    zx /= zlen; zy /= zlen; zz /= zlen;

    // Re-orthonormalize Y = Z x X
    ux = zy * rz - zz * ry;
    uy = zz * rx - zx * rz;
    uz = zx * ry - zy * rx;

    float trace = rx + uy + zz;
    vr::HmdQuaternion_t q{};
    if (trace > 0.0f) {
        float sc = 0.5f / std::sqrt(trace + 1.0f);
        q.w = 0.25f / sc;
        q.x = (uz - zy) * sc;
        q.y = (zx - rz) * sc;
        q.z = (ry - ux) * sc;
    } else if (rx > uy && rx > zz) {
        float sc = 2.0f * std::sqrt(1.0f + rx - uy - zz);
        q.w = (uz - zy) / sc;
        q.x = 0.25f * sc;
        q.y = (ux + ry) / sc;
        q.z = (zx + rz) / sc;
    } else if (uy > zz) {
        float sc = 2.0f * std::sqrt(1.0f + uy - rx - zz);
        q.w = (zx - rz) / sc;
        q.x = (ux + ry) / sc;
        q.y = 0.25f * sc;
        q.z = (zy + uz) / sc;
    } else {
        float sc = 2.0f * std::sqrt(1.0f + zz - rx - uy);
        q.w = (ry - ux) / sc;
        q.x = (zx + rz) / sc;
        q.y = (zy + uz) / sc;
        q.z = 0.25f * sc;
    }
    double norm = std::sqrt(q.w*q.w + q.x*q.x + q.y*q.y + q.z*q.z);
    if (norm > 1e-6) { q.w /= norm; q.x /= norm; q.y /= norm; q.z /= norm; }
    else { q = { 1.0, 0.0, 0.0, 0.0 }; }
    return q;
}

static vr::HmdQuaternion_t SlerpQuat(vr::HmdQuaternion_t a, vr::HmdQuaternion_t b, float t) {
    double dot = a.w*b.w + a.x*b.x + a.y*b.y + a.z*b.z;
    if (dot < 0.0) {
        b.w = -b.w; b.x = -b.x; b.y = -b.y; b.z = -b.z;
        dot = -dot;
    }
    if (dot > 0.9995) {
        vr::HmdQuaternion_t res = {
            a.w + t * (b.w - a.w),
            a.x + t * (b.x - a.x),
            a.y + t * (b.y - a.y),
            a.z + t * (b.z - a.z)
        };
        double n = std::sqrt(res.w*res.w + res.x*res.x + res.y*res.y + res.z*res.z);
        if (n > 1e-6) { res.w /= n; res.x /= n; res.y /= n; res.z /= n; }
        return res;
    }
    double theta0 = std::acos(dot);
    double theta = theta0 * t;
    double sinTheta = std::sin(theta);
    double sinTheta0 = std::sin(theta0);
    double s0 = std::cos(theta) - dot * sinTheta / sinTheta0;
    double s1 = sinTheta / sinTheta0;
    return {
        s0 * a.w + s1 * b.w,
        s0 * a.x + s1 * b.x,
        s0 * a.y + s1 * b.y,
        s0 * a.z + s1 * b.z
    };
}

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
static std::atomic<float> g_lastHeadZ{ 2.0f };

// ── Kinect Camera Stream & Passthrough ──
static std::atomic<uint64_t> g_kinectCamSelection{ 0 }; // 0: OFF, 1: RGB, 2: DEPTH, 3: IR, 4: PIP
static std::atomic<bool> g_kinectCamPipeActive{ false };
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

static void SetKinectCameraMode(int mode) {
    std::lock_guard<std::mutex> lk(g_kinectCamMutex);
    const auto previous = g_kinectCamSelection.load();
    g_kinectCamSelection.store(vrfusion::SelectCameraMode(previous,
        mode < 0 ? (vrfusion::CameraMode(previous) + 1) % 5 : mode));
}

static bool RequestKinectCameraMode(int mode,int& applied) {
    std::lock_guard<std::mutex> lk(g_kinectCamMutex);
    const auto previous=g_kinectCamSelection.load();
    applied=vrfusion::CameraMode(previous);
    const int requested=mode<0?(applied+1)%5:mode;
    if(!vrfusion::CameraModeAvailable(requested,g_kinectColorAvailable,g_kinectDepthAvailable))return false;
    g_kinectCamSelection.store(vrfusion::SelectCameraMode(previous,requested));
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
        g_kinectCamSelection.store(vrfusion::SelectCameraMode(selection,0));
}

// ════════════════════════════════════════════════════════════════════
//  DirectX 11 Headless Stereo Named Pipe Streamer (Zero Windows)
// ════════════════════════════════════════════════════════════════════
// Phone display only. Reasons change under m_frameMutex; Present can take a
// lock-free generation snapshot. Odd epochs are standby, even are awake.
// Timing of the Windows handoff only; these times do not include encode or display.
static std::atomic<int64_t> g_phonePipeWriteStartedUs{0}, g_phonePipeWriteEndedUs{0}, g_phonePipeWriteDurationUs{-1};

static std::atomic<int64_t> g_phonePipeCaptureAgeUs{-1}, g_phonePipeSceneFpsMilli{-1};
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

class PhoneFrameGate {
public:
    enum class Reason : unsigned { Device = 1, Runtime = 2, Presence = 4 };
    static constexpr uint64_t kInitialEpoch = 2;

    bool Set(Reason reason, bool standby) {
        const bool wasInStandby = m_reasons != 0;
        const unsigned bit = static_cast<unsigned>(reason);
        m_reasons = standby ? (m_reasons | bit) : (m_reasons & ~bit);
        if (wasInStandby == (m_reasons != 0)) return false;
        ++m_epoch;
        return true;
    }

    uint64_t Epoch() const { return m_epoch.load(); }

    static bool NeedsBlack(uint64_t epoch, uint64_t readyEpoch) {
        return (epoch & 1) != 0 || (epoch != kInitialEpoch && readyEpoch != epoch);
    }

    static bool IsHmdWakeEvent(const VREvent_t &event, uint32_t deviceId) {
        return deviceId != k_unTrackedDeviceIndexInvalid && event.trackedDeviceIndex == deviceId &&
            (event.eventType == VREvent_LeaveStandbyMode || event.eventType == VREvent_TrackedDeviceUserInteractionStarted);
    }

private:
    unsigned m_reasons = 0;
    std::atomic<uint64_t> m_epoch{kInitialEpoch};
};

struct PhoneFrameCursor {
    static int64_t CaptureAgeAtWrite(int64_t presentedUs, int64_t startedUs, uint64_t frameEpoch, uint64_t currentEpoch) {
        return presentedUs > 0 && presentedUs <= startedUs && frameEpoch == currentEpoch ? startedUs - presentedUs : -1;
    }

    using Clock = std::chrono::steady_clock;
    enum class Output { Wait, Frame, Black };
    uint64_t blackEpoch = 0, lastCounter = 0;
    Clock::time_point nextBlack{};

    Output Select(uint64_t epoch, uint64_t readyEpoch, uint64_t frameEpoch, uint64_t counter, Clock::time_point now) {
        if (PhoneFrameGate::NeedsBlack(epoch, readyEpoch)) {
            if (blackEpoch == epoch && now < nextBlack) return Output::Wait;
            blackEpoch = epoch;
            nextBlack = now + std::chrono::milliseconds(100);
            return Output::Black;
        }
        blackEpoch = 0;
        if (frameEpoch != epoch || lastCounter == counter) return Output::Wait;
        lastCounter = counter;
        return Output::Frame;
    }
};

// The proximity timer and the local wake fallback use recent physical motion,
// not per-packet quaternion jitter or its equivalent negative representation.
class PhoneStandbyActivity {
public:
    void Reset(uint64_t nowMs) {
        m_lastMovementMs = nowMs;
        m_hasPresence = true;
        ResetMotion();
    }

    void ClearPresence() { m_hasPresence = false; ResetMotion(); }
    void ResetMotion() { m_hasAnchor = false; }

    bool Observe(const vr::HmdQuaternion_t &q, double gyroSq, uint64_t nowMs, bool continuous) {
        if (!continuous || !m_hasAnchor || nowMs < m_anchorMs || nowMs - m_anchorMs > 200) {
            SetAnchor(q, nowMs);
            return false;
        }
        constexpr double kCosHalfDegree = 0.999961923; // 1 degree of actual rotation.
        const double dot = m_anchor.w*q.w + m_anchor.x*q.x + m_anchor.y*q.y + m_anchor.z*q.z;
        if (std::abs(dot) > kCosHalfDegree) return false;
        SetAnchor(q, nowMs);
        if (!(gyroSq >= 0.15 * 0.15)) return false;
        m_lastMovementMs = nowMs;
        m_hasPresence = true;
        return true;
    }

    bool PresentAt(uint64_t nowMs) const {
        return m_hasPresence && nowMs >= m_lastMovementMs && nowMs - m_lastMovementMs < 20000;
    }

private:
    void SetAnchor(const vr::HmdQuaternion_t &q, uint64_t nowMs) {
        m_anchor = q;
        m_anchorMs = nowMs;
        m_hasAnchor = true;
    }

    vr::HmdQuaternion_t m_anchor{1, 0, 0, 0};
    uint64_t m_anchorMs = 0, m_lastMovementMs = 0;
    bool m_hasAnchor = false, m_hasPresence = false;
};

// Only successful SteamVR scene writes count. A standby, camera-only frame,
// reconnect, or long pause starts a new window instead of reusing old FPS.
struct PhoneSceneRate {
    int64_t Observe(int64_t nowUs, uint64_t epoch, bool scene) {
        if (!scene || nowUs <= 0) {
            *this = {};
        } else if (epoch != epoch_ || startedUs_ == 0 || nowUs < startedUs_ || nowUs - startedUs_ > 2500000) {
            *this = {};
            epoch_ = epoch;
            startedUs_ = nowUs;
        } else {
            ++frames_;
            const int64_t elapsedUs = nowUs - startedUs_;
            if (elapsedUs >= 1000000) {
                last_ = frames_ * 1000000000LL / elapsedUs;
                frames_ = 0;
                startedUs_ = nowUs;
            }
        }
        return last_;
    }
private:
    uint64_t epoch_ = 0;
    int64_t startedUs_ = 0, frames_ = 0, last_ = -1;
};

class CVRFusionMirrorPresenter {
public:
    static const uint32_t STREAM_FRAME_BYTES = static_cast<uint32_t>(vrfusion::kStereoFrameBytes);

    CVRFusionMirrorPresenter() = default;
    ~CVRFusionMirrorPresenter() { Stop(); }

    void Start(uint32_t width, uint32_t height) {
        if (m_running.exchange(true)) return;
        m_width = width;
        m_height = height;
        m_nativeGate={};
        m_nativeRate={};
        {
            std::lock_guard<std::mutex> lk(m_presentMutex);
            m_pendingHandle = 0;
            m_pendingEpoch = 0;
            m_pendingPresentedUs = 0;
        }
        {
            std::lock_guard<std::mutex> lk(m_frameMutex);
            m_frameEpoch = m_readyEpoch = 0;
            m_framePresentedUs = 0;
            m_frameBuffer.reset();
            m_frameCounter = 0;
            g_nativeEpoch.store(m_phoneGate.Epoch());
        }
        m_framePool.Prepare();
        m_thread = std::thread(&CVRFusionMirrorPresenter::ThreadProc, this);
        m_pipeThread = std::thread(&CVRFusionMirrorPresenter::PipeThreadProc, this);
        m_mirrorPipeThread = std::thread(&CVRFusionMirrorPresenter::MirrorPipeThreadProc, this);
        m_camPipeThread = std::thread(&CVRFusionMirrorPresenter::KinectCamPipeThreadProc, this);
    }

    void Stop() {
        m_running.store(false);
        g_kinectCamPipeActive.store(false);
        m_presentCv.notify_all();
        m_frameCv.notify_all();
        g_kinectCamCv.notify_all();
        if (m_thread.joinable()) m_thread.join();
        if (m_pipeThread.joinable()) m_pipeThread.join();
        if (m_mirrorPipeThread.joinable()) m_mirrorPipeThread.join();
        if (m_camPipeThread.joinable()) m_camPipeThread.join();
        {
            std::lock_guard<std::mutex> lk(m_frameMutex);
            m_frameBuffer.reset();
        }
        m_camCopySnap.reset();
        m_framePool.Clear();
    }

    void SetPhoneStandby(PhoneFrameGate::Reason reason, bool standby) {
        bool changed = false;
        uint64_t epoch = 0;
        {
            std::lock_guard<std::mutex> lk(m_frameMutex);
            changed = m_phoneGate.Set(reason, standby);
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

    void PresentTexture(SharedTextureHandle_t handle, uint64_t epoch) {
        if (!m_running || !handle) return;
        const int64_t presentedUs = PhonePipeNowUs();
        {
            std::lock_guard<std::mutex> lk(m_presentMutex);
            CountCapture(g_capture.present);
            if (m_pendingHandle) CountCapture(g_capture.overwritten);
            m_pendingHandle = handle;
            m_pendingEpoch = epoch;
            m_pendingPresentedUs = presentedUs;
        }
        m_presentCv.notify_one();
    }

private:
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
            {std::lock_guard<std::mutex> lk(m_frameMutex);m_frameBuffer.reset();m_frameEpoch=m_readyEpoch=0;++m_frameCounter;}
            g_phonePipeCaptureAgeUs.store(-1);g_phonePipeSceneFpsMilli.store(-1);g_phonePipeWriteEndedUs.store(0);
        }
        m_frameCv.notify_all();
        if(auto log=VRDriverLog())log->Log(active?"VRFusion native GPU stream ACTIVE":"VRFusion native GPU stream stopped; CPU fallback");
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
    bool NativeAllowed() const {
        return vrfusion::CameraMode(g_kinectCamSelection.load())==0 &&
            !m_pipeConnected.load() && !m_mirrorConnected.load();
    }
    void EnsureNativeMapping(uint64_t epoch) {
        if(m_native.HasMapping()||!NativeAllowed())return;
        const bool initialized=m_native.Init(m_pDevice,epoch);
        if(!initialized && m_native.HasMapping())m_native.Close();
        if(initialized){
            // A newer epoch may have been published while GPU resources were
            // created. Preserve the latest gate state before any reader claim.
            m_native.UpdateEpoch(m_phoneGate.Epoch());
            if(auto log=VRDriverLog())log->Log((epoch&1)?"VRFusion native GPU READY (standby black reconnect)":"VRFusion native GPU READY (scene)");
        }
    }
    bool PublishNative(ID3D11Texture2D* source,uint64_t epoch,bool sourceKeyChecked=false,IDXGIKeyedMutex* sourceKey=nullptr) {
        if(!m_native.Copy(m_pContext,source,epoch,g_viewportIpdShift.load(),sourceKeyChecked,sourceKey)){
            g_nativeDrops.fetch_add(1,std::memory_order_relaxed);return false;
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
            m_running.store(false);
            m_frameCv.notify_all();
            g_kinectCamCv.notify_all();
            return;
        }

        CreateStagingTextures();

        SharedTextureHandle_t activeHandle = 0;
        ID3D11Texture2D* pSharedTex = nullptr;
        IDXGIKeyedMutex* pSharedKeyed = nullptr;
        bool sharedKeyChecked = false;
        const auto releaseSharedSource = [&]() {
            if (pSharedKeyed) { pSharedKeyed->Release(); pSharedKeyed = nullptr; }
            if (pSharedTex) { pSharedTex->Release(); pSharedTex = nullptr; }
            activeHandle = 0;
            sharedKeyChecked = false;
        };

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
            if(m_nativeGate.CanRestoreBlack(liveEpoch))EnsureNativeMapping(liveEpoch);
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
                    continue;
                }
                if(m_nativeGate.InputStale(nowMs))RetireNative("awake frame input timeout >1000ms");
            }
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
                            CreateStagingTextures();
                        }
                    } else {
                        CountCapture(g_capture.openFailed);
                        m_nativeGate.RememberSource(false);
                        if(m_native.HasMapping())RetireNative("shared source open failed");
                    }
                }

                if (pSharedTex) {
                    // Only exact RGBA8 stereo (no implicit conversion), no
                    // camera composition and no raw mirror consumers. Optical
                    // shift is handled by clipped GPU copies in the producer.
                    const bool exact=vrfusion_gpu_stream::Producer::Exact(pSharedTex);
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
                            continue; // Stale epoch, busy ring or source = drop; no CPU staging.
                        }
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
                                    if (isRgba8 || isBgra8) {
                                        vrfusion::CopyStereoRgba(composed->data(), pSrc,
                                            m_width, m_height, mapped.RowPitch, g_viewportIpdShift);
                                        if (isBgra8) {
                                            uint8_t* outBytes = composed->data();
                                            for (std::size_t px = 0; px < STREAM_FRAME_BYTES; px += 4) {
                                                std::swap(outBytes[px], outBytes[px + 2]);
                                            }
                                        }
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
                                    // Full-screen passthrough does not show the SteamVR frame.
                                    m_framePresentedUs = (camMode >= 1 && camMode <= 3) ? 0 : m_stagingPresentedUs[readStg];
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
                        }
                    }

                    m_stagingIdx = readStg;
                }
            }
        }

        RetireNative("capture worker exit");
        releaseSharedSource();
        for (int i = 0; i < 2; i++) {
            if (m_pStagingTex[i]) { m_pStagingTex[i]->Release(); m_pStagingTex[i] = nullptr; }
        }
        if (m_pContext) { m_pContext->Release(); m_pContext = nullptr; }
        if (m_pDevice) { m_pDevice->Release(); m_pDevice = nullptr; }
    }

    void CreateStagingTextures() {
        m_stagingEpoch[0] = m_stagingEpoch[1] = 0;
        m_stagingPresentedUs[0] = m_stagingPresentedUs[1] = 0;
        if (!m_pDevice) return;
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
            m_pDevice->CreateTexture2D(&stgDesc, nullptr, &m_pStagingTex[i]);
        }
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
            m_pipeConnected.store(true);
            PhoneFrameCursor cursor;
            PhoneSceneRate sceneRate;

            while (m_running && m_pipeConnected.load()) {
                PhoneFrameCursor::Output output = PhoneFrameCursor::Output::Wait;
                uint64_t epoch = 0;
                int64_t presentedUs = 0;
                vrfusion::StereoFramePool::Snapshot sendBuf;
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
                    }
                }

                // Recheck before handing off; once a raw frame starts, finish it
                // intact before the next selection, without any state lock held.
                if (epoch != m_phoneGate.Epoch() || m_nativeActive.load()) continue;
                const int64_t writeStartedUs = PhonePipeNowUs();
                g_phonePipeWriteStartedUs.store(writeStartedUs);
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

            m_mirrorConnected.store(true);
            uint64_t lastMirrorCounter = 0;

            while (m_running) {
                vrfusion::StereoFramePool::Snapshot sendBuf;
                {
                    std::unique_lock<std::mutex> lk(m_frameMutex);
                    m_frameCv.wait_for(lk, std::chrono::milliseconds(25), [this, lastMirrorCounter]() {
                        return m_frameCounter != lastMirrorCounter || !m_running;
                    });
                    if (!m_running) break;
                    if (m_nativeActive.load() || m_frameCounter == lastMirrorCounter) {
                        ULONG readerPid = 0;
                        if (!GetNamedPipeClientProcessId(pipe, &readerPid)) {
                            const DWORD error = GetLastError();
                            if (error == ERROR_PIPE_NOT_CONNECTED || error == ERROR_BROKEN_PIPE || error == ERROR_NO_DATA) break;
                        }
                        continue;
                    }

                    lastMirrorCounter = m_frameCounter;
                    sendBuf = m_frameBuffer;
                }

                if (sendBuf && !sendBuf->empty() && !m_nativeActive.load()) {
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

            g_kinectCamPipeActive.store(true);
            uint64_t lastCounter = 0;
            while (m_running) {
                {
                    std::unique_lock<std::mutex> lk(g_kinectCamMutex);
                    g_kinectCamCv.wait_for(lk, std::chrono::milliseconds(40), [this, lastCounter]() {
                        return g_kinectCamStamp.sequence != lastCounter || !m_running;
                    });
                    if (!m_running) break;
                    if (g_kinectCamStamp.sequence == lastCounter) continue;
                    lastCounter = g_kinectCamStamp.sequence;
                    if (!g_kinectCamStamp.Current(g_kinectCamSelection.load(), std::chrono::steady_clock::now())) continue;
                    sendBuf = g_kinectCamFrame;
                }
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
    std::thread m_thread;
    std::thread m_pipeThread;
    std::thread m_mirrorPipeThread;
    std::thread m_camPipeThread;
    std::mutex m_presentMutex;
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
    vrfusion::StereoFramePool m_framePool{STREAM_FRAME_BYTES};
    vrfusion::StereoFramePool::Snapshot m_frameBuffer;
    std::shared_ptr<const std::vector<uint8_t>> m_camCopySnap;
    uint64_t m_camCopySequence = 0;
};

// ════════════════════════════════════════════════════════════════════
//  HMD Device & Shared Pose Interpolator (30Hz -> 120Hz)
// ════════════════════════════════════════════════════════════════════
static std::atomic<float> g_neckOffsetMeters{ 0.09f }; // Eye-to-neck pivot offset (meters)
static std::atomic<float> g_hmdYawCorrectionRad{ 0.0f };
static std::atomic<bool>  g_autoYawDriftFix{ true };
static std::atomic<bool>  g_isFacingBack{ false };

struct PoseInterpolator {
    float prevPos[3] = { 0.0f, 0.5f, 0.0f };
    float currPos[3] = { 0.0f, 0.5f, 0.0f };
    float vel[3]     = { 0.0f, 0.0f, 0.0f };
    vr::HmdQuaternion_t prevQuat{ 1.0, 0.0, 0.0, 0.0 };
    vr::HmdQuaternion_t currQuat{ 1.0, 0.0, 0.0, 0.0 };
    std::chrono::steady_clock::time_point tPrev = std::chrono::steady_clock::now();
    std::chrono::steady_clock::time_point tCurr = std::chrono::steady_clock::now();
    float avgDt = 0.0333f;
    int outlierFrames = 0;
    bool holdRotVel = true;
    bool initialized = false;

    void Reset(float x, float y, float z, const vr::HmdQuaternion_t& q) {
        auto now = std::chrono::steady_clock::now();
        prevPos[0] = currPos[0] = x;
        prevPos[1] = currPos[1] = y;
        prevPos[2] = currPos[2] = z;
        vel[0] = vel[1] = vel[2] = 0.0f;
        prevQuat = currQuat = q;
        tPrev = tCurr = now;
        avgDt = 0.0333f;
        outlierFrames = 0;
        holdRotVel = true;
        initialized = true;
    }

    void OnKinectSample(float x, float y, float z, const vr::HmdQuaternion_t& q, bool isInferred, bool tracked, float maxVel) {
        if (!tracked) {
            initialized = false;
            outlierFrames = 0;
            ZeroVelocity();
            return;
        }
        auto now = std::chrono::steady_clock::now();
        float dt = std::chrono::duration<float>(now - tCurr).count();
        if (!initialized || dt > 0.25f) {
            Reset(x, y, z, q);
            return;
        }
        if (dt >= 0.012f) {
            float rx = (x - currPos[0]) / dt;
            float ry = (y - currPos[1]) / dt;
            float rz = (z - currPos[2]) / dt;
            float vMag = std::sqrt(rx * rx + ry * ry + rz * rz);
            const bool hadOutliers = outlierFrames > 0;
            if (isInferred) {
                // Inferred joints must not extrapolate using a past tracked sample.
                outlierFrames = 0;
                ZeroVelocity();
            } else {
                if (vMag > maxVel) {
                    if (outlierFrames < 2) {
                        // Hold previous position across transient single/double-frame spikes.
                        ++outlierFrames;
                        ZeroVelocity();
                        return;
                    }
                    // Persistent jump (real teleport / re-acquisition): accept cleanly.
                    Reset(x, y, z, q);
                    return;
                }
                outlierFrames = 0;
                holdRotVel = false;
                vel[0] = vel[0] * 0.45f + rx * 0.55f;
                vel[1] = vel[1] * 0.45f + ry * 0.55f;
                vel[2] = vel[2] * 0.45f + rz * 0.55f;
            }

            prevPos[0] = currPos[0]; prevPos[1] = currPos[1]; prevPos[2] = currPos[2];
            currPos[0] = x; currPos[1] = y; currPos[2] = z;
            prevQuat = currQuat;
            currQuat = SlerpQuat(currQuat, q, isInferred ? 0.25f : 0.60f);
            tPrev = tCurr;
            tCurr = now;
            if (!hadOutliers && dt <= 0.10f) avgDt = avgDt * 0.8f + dt * 0.2f;
        }
    }

    void ZeroVelocity() {
        vel[0] = vel[1] = vel[2] = 0.0f;
        holdRotVel = true;
    }

    void FillPose(vr::DriverPose_t& pose) const {
        if (!initialized) {
            pose.vecPosition[0] = currPos[0];
            pose.vecPosition[1] = currPos[1];
            pose.vecPosition[2] = currPos[2];
            pose.vecVelocity[0] = pose.vecVelocity[1] = pose.vecVelocity[2] = 0.0;
            pose.qRotation = currQuat;
            return;
        }
        float elapsed = std::chrono::duration<float>(std::chrono::steady_clock::now() - tCurr).count();
        float predDt = (elapsed > 0.0f) ? ((elapsed < 0.045f) ? elapsed : 0.045f) : 0.0f;
        pose.vecPosition[0] = currPos[0] + vel[0] * predDt;
        pose.vecPosition[1] = currPos[1] + vel[1] * predDt;
        pose.vecPosition[2] = currPos[2] + vel[2] * predDt;
        if (elapsed < 0.050f) {
            pose.vecVelocity[0] = vel[0];
            pose.vecVelocity[1] = vel[1];
            pose.vecVelocity[2] = vel[2];
        } else {
            pose.vecVelocity[0] = pose.vecVelocity[1] = pose.vecVelocity[2] = 0.0;
        }
        // Align orientation phase with position (currQuat at elapsed == 0, bounded
        // shortest-arc geodesic extrapolation matching predDt when velocity is live).
        if (holdRotVel || predDt <= 0.0f) {
            pose.qRotation = currQuat;
            return;
        }
        vr::HmdQuaternion_t a = prevQuat;
        vr::HmdQuaternion_t b = currQuat;
        double dot = a.w*b.w + a.x*b.x + a.y*b.y + a.z*b.z;
        if (dot < 0.0) {
            a.w = -a.w; a.x = -a.x; a.y = -a.y; a.z = -a.z;
            dot = -dot;
        }
        if (dot > 1.0) dot = 1.0;
        const float effDt = avgDt > 0.005f ? avgDt : 0.0333f;
        const float alpha = (predDt / effDt < 0.5f) ? (predDt / effDt) : 0.5f;
        const double t = 1.0 + alpha;
        const double halfAngle = std::acos(dot);
        if (halfAngle > 0.3) { // > ~34 deg per sample: avoid angular overshoot.
            pose.qRotation = b;
            return;
        }
        if (dot > 0.9995) {
            vr::HmdQuaternion_t res = {
                a.w + t * (b.w - a.w),
                a.x + t * (b.x - a.x),
                a.y + t * (b.y - a.y),
                a.z + t * (b.z - a.z)
            };
            double n = std::sqrt(res.w*res.w + res.x*res.x + res.y*res.y + res.z*res.z);
            if (n > 1e-6) { res.w /= n; res.x /= n; res.y /= n; res.z /= n; pose.qRotation = res; }
            else pose.qRotation = b;
            return;
        }
        const double sin0 = std::sin(halfAngle);
        const double s0 = std::sin((1.0 - t) * halfAngle) / sin0;
        const double s1 = std::sin(t * halfAngle) / sin0;
        vr::HmdQuaternion_t res = {
            s0 * a.w + s1 * b.w,
            s0 * a.x + s1 * b.x,
            s0 * a.y + s1 * b.y,
            s0 * a.z + s1 * b.z
        };
        double n = std::sqrt(res.w*res.w + res.x*res.x + res.y*res.y + res.z*res.z);
        if (n > 1e-6) { res.w /= n; res.x /= n; res.y /= n; res.z /= n; pose.qRotation = res; }
        else pose.qRotation = b;
    }
};

enum class KinectLegPhase { Missing, Measured, Held, Expired };

// Kinect reports inferred positions even when a joint is occluded. Don't feed
// those into interpolation or extend the lifetime of the last real sample.
class MeasuredKinectLeg {
public:
    KinectLegPhase Phase(uint64_t nowMs) const {
        if (!m_hasSample || nowMs < m_lastMeasuredMs) return KinectLegPhase::Missing;
        const auto age = nowMs - m_lastMeasuredMs;
        if (age >= 250) return KinectLegPhase::Expired; // Same horizon as the existing pose reset.
        if (m_holding || age >= 50) return KinectLegPhase::Held; // Prediction already ends at 45 ms.
        return KinectLegPhase::Measured;
    }

    void Clear() { m_hasSample = m_holding = false; }

    void Update(PoseInterpolator &interp, uint64_t nowMs, bool enabled, bool measured,
                float x, float y, float z, const vr::HmdQuaternion_t &q) {
        if (!enabled) {
            Clear();
            return;
        }
        if (!measured || !std::isfinite(x) || !std::isfinite(y) || !std::isfinite(z) ||
            !std::isfinite(q.w) || !std::isfinite(q.x) || !std::isfinite(q.y) || !std::isfinite(q.z)) {
            Hold(interp);
            return;
        }
        if (Phase(nowMs) == KinectLegPhase::Measured)
            interp.OnKinectSample(x, y, z, q, false, true, 4.5f);
        else
            interp.Reset(x, y, z, q); // Reacquire from the real position with no pre-loss velocity.
        m_hasSample = true;
        m_holding = false;
        m_lastMeasuredMs = nowMs;
    }

    void FillPose(PoseInterpolator &interp, vr::DriverPose_t &pose, uint64_t nowMs, bool enabled) {
        if (!enabled) {
            Hold(interp);
            Clear();
        }
        const auto phase = Phase(nowMs);
        if (phase == KinectLegPhase::Held || phase == KinectLegPhase::Expired) Hold(interp);
        interp.FillPose(pose);
        pose.poseIsValid = phase == KinectLegPhase::Measured || phase == KinectLegPhase::Held;
        pose.result = pose.poseIsValid ? TrackingResult_Running_OK :
            (phase == KinectLegPhase::Expired ? TrackingResult_Running_OutOfRange : TrackingResult_Uninitialized);
        if (phase != KinectLegPhase::Measured)
            pose.vecVelocity[0] = pose.vecVelocity[1] = pose.vecVelocity[2] = 0.0;
    }

private:
    void Hold(PoseInterpolator &interp) {
        if (!m_hasSample || m_holding) return;
        vr::DriverPose_t displayed{};
        interp.FillPose(displayed);
        // Freeze the pose that was already being published, not the new
        // inferred coordinates; this avoids a snap back from prediction.
        interp.Reset(float(displayed.vecPosition[0]), float(displayed.vecPosition[1]),
                     float(displayed.vecPosition[2]), displayed.qRotation);
        m_holding = true; // Doesn't change the last-measured timestamp.
    }

    uint64_t m_lastMeasuredMs = 0;
    bool m_hasSample = false, m_holding = false;
};

static bool HasMeasuredHeadPosition(bool tracked, float x, float y, float z) {
    return tracked && std::isfinite(x) && std::isfinite(y) && std::isfinite(z);
}

static bool KinectObservationFresh(uint64_t sampleMs, uint64_t nowMs, uint64_t timeoutMs) {
    return sampleMs != 0 && nowMs >= sampleMs && nowMs - sampleMs < timeoutMs;
}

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
        if (auto vrinput = VRDriverInput()) {
            // Valve reserves this exact input path for HMD standby/wake.
            if (vrinput->CreateBooleanComponent(m_container, "/proximity", &proximity) == VRInputError_None &&
                proximity != k_ulInvalidInputComponentHandle) {
                vrinput->UpdateBooleanComponent(proximity, false, 0.0);
            } else {
                proximity = k_ulInvalidInputComponentHandle;
            }
        }
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            m_hProximity = proximity;
            m_userPresent = false;
            m_mirrorPresenter.SetPhoneStandby(PhoneFrameGate::Reason::Presence, true);
            m_phoneActivity.ClearPresence();
            SetDeviceStandbyLocked(false);
        }

        if (!m_vsyncTimer) {
            m_vsyncTimer = CreateWaitableTimerExW(nullptr, nullptr, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                                                   TIMER_MODIFY_STATE | SYNCHRONIZE);
        }
        m_activated = true;
        m_lastVsyncTimeNs.store(std::chrono::duration_cast<std::chrono::nanoseconds>(
            std::chrono::steady_clock::now().time_since_epoch()).count(), std::memory_order_relaxed);
        m_mirrorPresenter.Start(vrfusion::kStereoWidth, vrfusion::kStereoHeight);
        return VRInitError_None;
    }

    ~CVRFusionHMD() {
        if (m_vsyncTimer) { CloseHandle(m_vsyncTimer); m_vsyncTimer = nullptr; }
    }

    void Deactivate() override {
        m_mirrorPresenter.Stop();
        m_activated = false;
        m_deviceId = k_unTrackedDeviceIndexInvalid;
        m_container = k_ulInvalidPropertyContainer;
        if (m_vsyncTimer) { CloseHandle(m_vsyncTimer); m_vsyncTimer = nullptr; }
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
        const auto phase = m_imu.Phase(GetTickCount64());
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
        const auto eye = vrfusion::HmdEyePosition({ m_px, m_py, m_pz }, rotation, g_neckOffsetMeters.load());
        pose.vecPosition[0] = eye.x;
        pose.vecPosition[1] = eye.y;
        pose.vecPosition[2] = eye.z;
        if (phase == vrfusion::ImuPhase::Live) {
            const auto gyro = vrfusion::CorrectHmdAngularVelocity(sample, yaw);
            pose.vecAngularVelocity[0] = gyro.x;
            pose.vecAngularVelocity[1] = gyro.y;
            pose.vecAngularVelocity[2] = gyro.z;
        }
        return pose;
    }

    vr::HmdQuaternion_t GetRawRotation(double &gyroMag, bool &live) {
        std::lock_guard<std::mutex> lk(m_mutex);
        const auto &sample = m_imu.Last();
        live = m_imu.Phase(GetTickCount64()) == vrfusion::ImuPhase::Live;
        gyroMag = std::sqrt(double(sample.gx)*sample.gx + double(sample.gy)*sample.gy + double(sample.gz)*sample.gz);
        const auto q = vrfusion::CorrectHmdOrientation(sample, g_hmdYawCorrectionRad.load());
        return { q.w, q.x, q.y, q.z };
    }

    bool ReceiveImu(const void *data, int bytes, uint64_t peer, uint64_t nowMs, vrfusion::ImuSample &sample) {
        std::lock_guard<std::mutex> lk(m_mutex);
        const bool continuous = m_imu.Phase(nowMs) == vrfusion::ImuPhase::Live;
        if (!m_imu.Receive(data, bytes, peer, nowMs)) return false;
        if (!m_sessionHasSample) { m_phoneActivity.Reset(nowMs); m_sessionHasSample = true; }
        sample = m_imu.Last();
        const bool recenter = (sample.flags & 1) != 0;
        if (recenter) g_hmdYawCorrectionRad.store(0.0f);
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
        g_hmdYawCorrectionRad.store(0.0f);
        m_mirrorPresenter.SetPhoneStandby(PhoneFrameGate::Reason::Presence, true);
    }
    // Both session-control and UDP threads serialize proximity through the session mutex.
    void RefreshPhonePresence(uint64_t nowMs) {
        VRInputComponentHandle_t proximity;
        bool present;
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            proximity = m_hProximity;
            if (!m_activated) return;
            present = m_phoneActivity.PresentAt(nowMs);
            if (present == m_userPresent) return;
            m_userPresent = present;
            // Black the phone immediately when local proximity expires, even if
            // SteamVR delays/omits EnterStandby or proximity creation failed.
            // Wake only this reason; Device and Runtime remain independent.
            m_mirrorPresenter.SetPhoneStandby(PhoneFrameGate::Reason::Presence, !present);
        }
        if (m_activated && proximity != k_ulInvalidInputComponentHandle) {
            if (auto vrinput = VRDriverInput()) {
                vrinput->UpdateBooleanComponent(proximity, present, 0.0);
            }
        }
    }

    void UpdatePosition(float px, float py, float pz) {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_px = px;
        m_py = py;
        m_pz = pz;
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
        *pfLeft = -1.0f; *pfRight = 1.0f; *pfTop = -1.0f; *pfBottom = 1.0f;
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
    void Present(const PresentInfo_t *pPresentInfo, uint32_t) override {
        const uint64_t epoch = m_mirrorPresenter.PhoneEpoch();
        if (pPresentInfo && pPresentInfo->backbufferTextureHandle) {
            m_mirrorPresenter.PresentTexture(pPresentInfo->backbufferTextureHandle, epoch);
        }
    }

    void WaitForPresent() override {
        // Locked 120 Hz (8333us) vsync grid using high-resolution waitable timer with fallback.
        using namespace std::chrono;
        const auto now = steady_clock::now();
        const auto lastNs = m_lastVsyncTimeNs.load(std::memory_order_relaxed);
        const auto lastTp = steady_clock::time_point(nanoseconds(lastNs));
        auto target = lastTp + microseconds(8333);
        CountCapture(g_capture.vsyncCalls);
        if (now > target + microseconds(16666)) {
            target = now + microseconds(8333);
        }
        if (target <= now) CountCapture(g_capture.vsyncLate);
        if (target > now) {
            const auto diffNs = duration_cast<nanoseconds>(target - now).count();
            bool waitedWithTimer = false;
            if (m_vsyncTimer && diffNs > 100000) {
                LARGE_INTEGER due{};
                due.QuadPart = -(diffNs / 100);
                if (SetWaitableTimer(m_vsyncTimer, &due, 0, nullptr, nullptr, FALSE) &&
                    WaitForSingleObject(m_vsyncTimer, 50) == WAIT_OBJECT_0) {
                    waitedWithTimer = true;
                }
            }
            if (!waitedWithTimer) {
                const auto diffUs = diffNs / 1000;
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
        m_lastVsyncTimeNs.store(duration_cast<nanoseconds>(target.time_since_epoch()).count(), std::memory_order_relaxed);
        ++m_vsyncCounter;
    }

    bool GetTimeSinceLastVsync(float *pfSecondsSinceLastVsync, uint64_t *pulFrameCounter) override {
        const auto now = std::chrono::steady_clock::now();
        const auto lastTp = std::chrono::steady_clock::time_point(
            std::chrono::nanoseconds(m_lastVsyncTimeNs.load(std::memory_order_relaxed)));
        const float elapsed = std::chrono::duration<float>(now - lastTp).count();
        const float framePeriod = 1.0f / 120.0f;
        if (pfSecondsSinceLastVsync) *pfSecondsSinceLastVsync = elapsed >= 0.0f ? fmodf(elapsed, framePeriod) : 0.0f;
        if (pulFrameCounter) *pulFrameCounter = m_vsyncCounter.load();
        return true;
    }

private:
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
    std::atomic<uint64_t> m_vsyncCounter{0};
    std::atomic<int64_t> m_lastVsyncTimeNs{0};
    HANDLE m_vsyncTimer = nullptr;
    CVRFusionMirrorPresenter m_mirrorPresenter;
    bool m_userPresent = false;
    PhoneStandbyActivity m_phoneActivity;
    VRInputComponentHandle_t m_hProximity = k_ulInvalidInputComponentHandle;
};

// ════════════════════════════════════════════════════════════════════
//  Dynamic XInput -> OpenVR Controller Remapper
//  Physical idx: 0:A 1:B 2:X 3:Y 4:LB 5:RB 6:Back 7:Start 8:L3 9:R3 10:Up 11:Down 12:Left 13:Right 14:LT 15:RT
//  VR Action:    0:None 1:L_Trig 2:L_Grip 3:L_A 4:L_B 5:L_Sys 6:R_Trig 7:R_Grip 8:R_A 9:R_B 10:R_Sys
static std::atomic<int>  g_xinputSlot{ -1 }; // -1 = Auto (0..3)
static std::atomic<int>  g_activePadSlot{ -1 };
static std::atomic<uint32_t> g_lastPadMask{ 0 };
static std::atomic<int>   g_ctrlOrientMode{ 0 };     // 0=Shoulder-Forearm-Hand, 1=Hand-Wrist only
static std::atomic<float> g_stickDeadzone{ 0.08f };
static std::atomic<float> g_stickSens{ 1.0f };
static std::atomic<float> g_hapticStrength{ 0.85f };
static std::atomic<float> g_kinectSmooth{ 0.35f };
// Protect each amplitude/deadline pair and cancel pending pulses on slot change.
static std::mutex g_hapticMutex;
static std::atomic<uint64_t> g_hapticLeftEndMs{ 0 };
static std::atomic<uint64_t> g_hapticRightEndMs{ 0 };
static std::atomic<float> g_hapticLeftAmp{ 0.0f };
static std::atomic<float> g_hapticRightAmp{ 0.0f };
static std::atomic<bool> g_swapSticks{ false };
static std::atomic<int>  g_leftStickSrc{ 1 };  // legacy
static std::atomic<int>  g_rightStickSrc{ 2 }; // legacy
static std::atomic<int>  g_stickAxisMap[4] = { 0, 1, 2, 3 }; // [L_X, L_Y, R_X, R_Y] -> phys 0..5 (LX,LY,RX,RY,LT,RT), -1=Off
static std::atomic<int>  g_stickAxisInv[4] = { 1, 1, 1, 1 }; // +1 or -1
static std::atomic<uint64_t> g_padMapVersion{ 1 };
static std::mutex g_padMapMutex;
static int g_padMap[16] = {
    8,  // 0: A -> R_A
    9,  // 1: B -> R_B
    3,  // 2: X -> L_A
    4,  // 3: Y -> L_B
    2,  // 4: LB -> L_Grip
    7,  // 5: RB -> R_Grip
    10, // 6: Back -> R_Sys
    5,  // 7: Start -> L_Sys
    11, // 8: L3 -> L_StickClick
    12, // 9: R3 -> R_StickClick
    0, 0, 0, 0, // 10..13: D-Pad
    1,  // 14: LT -> L_Trig
    6   // 15: RT -> R_Trig
};
static void ResetPadMapDefaults() {
    std::lock_guard<std::mutex> lk(g_padMapMutex);
    int def[16] = { 8, 9, 3, 4, 2, 7, 10, 5, 11, 12, 0, 0, 0, 0, 1, 6 };
    memcpy(g_padMap, def, sizeof(def));
    g_leftStickSrc.store(1);
    g_rightStickSrc.store(2);
    g_stickAxisMap[0].store(0); g_stickAxisMap[1].store(1);
    g_stickAxisMap[2].store(2); g_stickAxisMap[3].store(3);
    for (int i = 0; i < 4; i++) g_stickAxisInv[i].store(1);
    g_swapSticks.store(false);
    g_padMapVersion.fetch_add(1);
}

//  Controller Device (Left or Right)
// ════════════════════════════════════════════════════════════════════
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
        return pose;
    }

    void UpdatePosition(float x, float y, float z) {
        std::lock_guard<std::mutex> lk(m_mutex);
        vr::HmdQuaternion_t q = m_interp.currQuat;
        m_interp.OnKinectSample(x, y, z, q, false, true, 11.0f);
    }

    void UpdatePose(float x, float y, float z, float qw, float qx, float qy, float qz, bool isInferred = false) {
        std::lock_guard<std::mutex> lk(m_mutex);
        vr::HmdQuaternion_t q = { (double)qw, (double)qx, (double)qy, (double)qz };
        m_interp.OnKinectSample(x, y, z, q, isInferred, true, 11.0f);
    }

    void HoldPoseZeroVel() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.ZeroVelocity();
    }

    void UpdateFromXInput(const XINPUT_STATE& physicalState, bool isLeft, int slot) {
        std::lock_guard<std::mutex> inputLock(m_inputMutex);
        if (!m_activated || m_deviceId.load() == k_unTrackedDeviceIndexInvalid) return;
        auto vrinput = VRDriverInput();
        if (!vrinput) return;

        // XInput's packet number is per device, not a global revision. A
        // disconnected source must also release held OpenVR inputs.
        const XINPUT_STATE neutral{};
        const XINPUT_STATE& state = slot < 0 ? neutral : physicalState;
        const uint64_t mapVer = g_padMapVersion.load(std::memory_order_acquire);
        const bool force = !m_hasPrevInput || slot != m_prevInputSlot;
        const auto& pad = state.Gamepad;
        const auto& previous = m_prevInput.Gamepad;
        if (!force && state.dwPacketNumber == m_prevInput.dwPacketNumber && mapVer == m_prevMapVersion &&
            pad.wButtons == previous.wButtons && pad.bLeftTrigger == previous.bLeftTrigger &&
            pad.bRightTrigger == previous.bRightTrigger && pad.sThumbLX == previous.sThumbLX &&
            pad.sThumbLY == previous.sThumbLY && pad.sThumbRX == previous.sThumbRX &&
            pad.sThumbRY == previous.sThumbRY) {
            return;
        }

        float lt = state.Gamepad.bLeftTrigger  / 255.0f;
        float rt = state.Gamepad.bRightTrigger / 255.0f;
        float lx = state.Gamepad.sThumbLX / 32767.0f;
        float ly = state.Gamepad.sThumbLY / 32767.0f;
        float rx = state.Gamepad.sThumbRX / 32767.0f;
        float ry = state.Gamepad.sThumbRY / 32767.0f;
        WORD btn = state.Gamepad.wButtons;

        float physVal[16] = {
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

        int mapCopy[16];
        {
            std::lock_guard<std::mutex> lk(g_padMapMutex);
            memcpy(mapCopy, g_padMap, sizeof(mapCopy));
        }

        float trig = 0.0f;
        bool grip = false, bA = false, bB = false, sys = false, joyClick = false;
        int baseAct = isLeft ? 1 : 6;
        int stickClickAct = isLeft ? 11 : 12;
        for (int i = 0; i < 16; i++) {
            int act = mapCopy[i];
            float v = physVal[i];
            if (act == baseAct + 0 && v > trig) trig = v;
            else if (act == baseAct + 1 && v > 0.5f) grip = true;
            else if (act == baseAct + 2 && v > 0.5f) bA = true;
            else if (act == baseAct + 3 && v > 0.5f) bB = true;
            else if (act == baseAct + 4 && v > 0.5f) sys = true;
            else if (act == stickClickAct && v > 0.5f) joyClick = true;
        }

        float physAxes[6] = { lx, ly, rx, ry, lt, rt };
        int axBase = isLeft ? 0 : 2;
        int axX = g_stickAxisMap[axBase].load();
        int axY = g_stickAxisMap[axBase + 1].load();
        float sx = (axX >= 0 && axX < 6) ? physAxes[axX] * (float)g_stickAxisInv[axBase].load() : 0.0f;
        float sy = (axY >= 0 && axY < 6) ? physAxes[axY] * (float)g_stickAxisInv[axBase + 1].load() : 0.0f;
        float dz = g_stickDeadzone.load();
        float sens = g_stickSens.load();
        auto shapeAxis = [&](float v) -> float {
            float av = fabsf(v);
            if (av <= dz) return 0.0f;
            float s = ((av - dz) / (1.0f - dz)) * sens;
            if (s > 1.0f) s = 1.0f;
            return (v >= 0.0f) ? s : -s;
        };
        sx = shapeAxis(sx);
        sy = shapeAxis(sy);
        bool joyTouch = joyClick || fabsf(sx) > 0.12f || fabsf(sy) > 0.12f;
        double now = 0.0;

        const bool trigClick = trig > 0.5f;
        const bool trigTouch = trig > 0.1f;
        if (force || trig != m_prevTrig) {
            if (m_triggerAxis) vrinput->UpdateScalarComponent(m_triggerAxis, trig, now);
            m_prevTrig = trig;
        }
        if (force || trigClick != m_prevTrigClick) {
            if (m_trigger) vrinput->UpdateBooleanComponent(m_trigger, trigClick, now);
            m_prevTrigClick = trigClick;
        }
        if (force || trigTouch != m_prevTrigTouch) {
            if (m_triggerTouch) vrinput->UpdateBooleanComponent(m_triggerTouch, trigTouch, now);
            m_prevTrigTouch = trigTouch;
        }
        if (force || grip != m_prevGrip) {
            if (m_grip)      vrinput->UpdateBooleanComponent(m_grip, grip, now);
            if (m_gripTouch) vrinput->UpdateBooleanComponent(m_gripTouch, grip, now);
            if (m_gripValue) vrinput->UpdateScalarComponent(m_gripValue, grip ? 1.0f : 0.0f, now);
            if (m_gripForce) vrinput->UpdateScalarComponent(m_gripForce, grip ? 1.0f : 0.0f, now);
            m_prevGrip = grip;
        }
        if (force || sx != m_prevSx) {
            if (m_joyX)       vrinput->UpdateScalarComponent(m_joyX, sx, now);
            if (m_joyLegacyX) vrinput->UpdateScalarComponent(m_joyLegacyX, sx, now);
            m_prevSx = sx;
        }
        if (force || sy != m_prevSy) {
            if (m_joyY)       vrinput->UpdateScalarComponent(m_joyY, sy, now);
            if (m_joyLegacyY) vrinput->UpdateScalarComponent(m_joyLegacyY, sy, now);
            m_prevSy = sy;
        }
        if (force || joyClick != m_prevJoyClick) {
            if (m_joyClick)       vrinput->UpdateBooleanComponent(m_joyClick, joyClick, now);
            if (m_joyLegacyClick) vrinput->UpdateBooleanComponent(m_joyLegacyClick, joyClick, now);
            m_prevJoyClick = joyClick;
        }
        if (force || joyTouch != m_prevJoyTouch) {
            if (m_joyTouch)       vrinput->UpdateBooleanComponent(m_joyTouch, joyTouch, now);
            if (m_joyLegacyTouch) vrinput->UpdateBooleanComponent(m_joyLegacyTouch, joyTouch, now);
            m_prevJoyTouch = joyTouch;
        }
        if (force || bA != m_prevBtnA) {
            if (m_btnA)      vrinput->UpdateBooleanComponent(m_btnA, bA, now);
            if (m_btnATouch) vrinput->UpdateBooleanComponent(m_btnATouch, bA, now);
            if (m_btnX)      vrinput->UpdateBooleanComponent(m_btnX, bA, now);
            if (m_btnXTouch) vrinput->UpdateBooleanComponent(m_btnXTouch, bA, now);
            m_prevBtnA = bA;
        }
        if (force || bB != m_prevBtnB) {
            if (m_btnB)      vrinput->UpdateBooleanComponent(m_btnB, bB, now);
            if (m_btnBTouch) vrinput->UpdateBooleanComponent(m_btnBTouch, bB, now);
            if (m_btnY)      vrinput->UpdateBooleanComponent(m_btnY, bB, now);
            if (m_btnYTouch) vrinput->UpdateBooleanComponent(m_btnYTouch, bB, now);
            m_prevBtnB = bB;
        }
        if (force || sys != m_prevSys) {
            if (m_system)      vrinput->UpdateBooleanComponent(m_system, sys, now);
            if (m_systemTouch) vrinput->UpdateBooleanComponent(m_systemTouch, sys, now);
            m_prevSys = sys;
        }
        m_prevInputSlot = slot;
        m_prevInput = state;
        m_prevMapVersion = mapVer;
        m_hasPrevInput = true;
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
    std::mutex m_inputMutex; // Input component handles and cache; also held during activation.
    VRInputComponentHandle_t m_trigger = 0, m_triggerTouch = 0, m_grip = 0, m_gripTouch = 0;
    VRInputComponentHandle_t m_btnA = 0, m_btnATouch = 0, m_btnB = 0, m_btnBTouch = 0, m_system = 0, m_systemTouch = 0;
    VRInputComponentHandle_t m_btnX = 0, m_btnXTouch = 0, m_btnY = 0, m_btnYTouch = 0;
    VRInputComponentHandle_t m_joyClick = 0, m_joyTouch = 0, m_joyLegacyClick = 0, m_joyLegacyTouch = 0;
    VRInputComponentHandle_t m_triggerAxis = 0, m_gripValue = 0, m_gripForce = 0, m_joyX = 0, m_joyY = 0, m_joyLegacyX = 0, m_joyLegacyY = 0;
    std::atomic<VRInputComponentHandle_t> m_haptic{k_ulInvalidInputComponentHandle};
    bool m_hasPrevInput = false;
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

    DriverPose_t GetPose() override {
        DriverPose_t pose{};
        pose.deviceIsConnected = true;
        pose.qWorldFromDriverRotation = { 1, 0, 0, 0 };
        pose.qDriverFromHeadRotation  = { 1, 0, 0, 0 };
        pose.poseTimeOffset = 0.0;
        pose.shouldApplyHeadModel = false;
        pose.willDriftInYaw = false;

        // Only FBT device classes publish a calibration hold, independent of live Kinect sampling.
        if(TryFrozenFbtPose(m_fbtIndex,pose)) return pose;
        std::lock_guard<std::mutex> lk(m_mutex);
        if (m_legSeated) {
            m_leg.FillPose(m_interp, pose, GetTickCount64(), !m_legSeated->load());
        } else {
            pose.poseIsValid = m_tracked;
            pose.result = m_tracked ? TrackingResult_Running_OK : TrackingResult_Uninitialized;
            m_interp.FillPose(pose);
        }
        if(m_xyzStrict && !KinectObservationFresh(m_xyzLastMeasured,GetTickCount64(),150)) {
            pose.poseIsValid=false; pose.result=TrackingResult_Running_OutOfRange;
            pose.vecVelocity[0]=pose.vecVelocity[1]=pose.vecVelocity[2]=0;
        }
        return pose;
    }

    void UpdateMeasuredLeg(uint64_t frameMs, bool measured, float x, float y, float z,
                           const vr::HmdQuaternion_t& q, bool placementChanged=false, bool xyzStrict=false) {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_xyzStrict=xyzStrict; if(xyzStrict) m_xyzLastMeasured=measured?frameMs:0;
        if (placementChanged) m_leg.Clear(); // Never extrapolate a user placement change as body motion.
        if (m_legSeated) m_leg.Update(m_interp, frameMs, !m_legSeated->load(), measured, x, y, z, q);
    }

    void InvalidateOffsetPose() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_tracked = false; m_xyzLastMeasured=0; m_leg.Clear(); m_interp.initialized=false; m_interp.ZeroVelocity();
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

    void UpdatePosition(float x, float y, float z, bool tracked) {
        std::lock_guard<std::mutex> lk(m_mutex);
        vr::HmdQuaternion_t q = m_interp.currQuat;
        m_interp.OnKinectSample(x, y, z, q, false, tracked, 4.5f);
        m_tracked = tracked;
    }

    void SetTracked(bool tracked) {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_tracked = tracked;
        if (!tracked) {
            m_interp.ZeroVelocity();
            m_leg.Clear(); m_xyzLastMeasured=0;
        }
    }

    void HoldPoseZeroVel() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.ZeroVelocity();
    }

    void UpdatePose(float x, float y, float z, const vr::HmdQuaternion_t& qTarget, bool tracked, bool isInferred = false, bool placementChanged=false, bool xyzStrict=false) {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_xyzStrict=xyzStrict; if(xyzStrict) m_xyzLastMeasured=tracked&&!isInferred?GetTickCount64():0;
        if (placementChanged && tracked) m_interp.Reset(x,y,z,qTarget);
        else m_interp.OnKinectSample(x, y, z, qTarget, isInferred, tracked, 4.5f);
        m_tracked = tracked;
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
        pose.poseIsValid = m_connected;
        pose.result = m_connected ? TrackingResult_Running_OK : TrackingResult_Uninitialized;
        pose.deviceIsConnected = m_connected;
        pose.qWorldFromDriverRotation = { 1, 0, 0, 0 };
        pose.qDriverFromHeadRotation  = { 1, 0, 0, 0 };
        pose.poseTimeOffset = 0.0;
        pose.shouldApplyHeadModel = false;
        pose.willDriftInYaw = false;

        std::lock_guard<std::mutex> lk(m_mutex);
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

    bool IsActivated() const { return m_activated; }
    uint32_t GetDeviceId() const { return m_deviceId.load(); }

private:
    std::atomic<uint32_t> m_deviceId{k_unTrackedDeviceIndexInvalid};
    PropertyContainerHandle_t m_container = k_ulInvalidPropertyContainer;
    std::atomic<bool> m_activated{false};
    std::atomic<bool> m_connected{true};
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
static std::atomic<bool>  g_kinectMirror{false};
static std::atomic<long>  g_kinectTiltAngle{0};
static std::atomic<long>  g_targetTiltAngle{-999};
static std::atomic<bool>  g_kinectSeated{false};
static std::atomic<bool>  g_pendingSeatedChange{false};
static std::atomic<float> g_kinectHeightOffset{0.0f};
// The profile and capture state are shared by Kinect and the local command thread.
static std::mutex g_fbtMutex;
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
static bool SaveFbtOffsetsLocked(const vrfusion::FbtOffsets& offsets) {
    EVRSettingsError error=VRSettingsError_None;
    VRSettings()->SetString("driver_vrfusion","fbt_offsets_cm_v1",vrfusion::FormatFbtOffsets(offsets).c_str(),&error);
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
static bool SaveFbtProfileLocked(const vrfusion::FbtProfile& profile) {
    EVRSettingsError error = VRSettingsError_None;
    VRSettings()->SetString("driver_vrfusion", "fbt_profile_v1", vrfusion::FormatFbtProfile(profile).c_str(), &error);
    if (error != VRSettingsError_None) { g_fbtAuto.status = vrfusion::FbtStatus::SaveError; return false; }
    g_fbtProfile = profile;
    return true;
}
static void LoadFbtProfile() {
    char value[128]{};
    EVRSettingsError error = VRSettingsError_None;
    VRSettings()->GetString("driver_vrfusion", "fbt_profile_v1", value, sizeof(value), &error);
    std::lock_guard<std::mutex> lock(g_fbtMutex);
    g_fbtProfile = {};
    if (error == VRSettingsError_None) vrfusion::ParseFbtProfile(value, g_fbtProfile);
    g_fbtAuto = {}; g_fbtFreeze.Release(); SyncFbtFreezeActiveLocked();
    char offsets[192]{};
    error=VRSettingsError_None;
    VRSettings()->GetString("driver_vrfusion","fbt_offsets_cm_v1",offsets,sizeof(offsets),&error);
    g_fbtOffsets={}; g_fbtDiagnostic={}; g_fbtOffsetStatus="idle"; ++g_fbtOffsetRevision;
    if(error==VRSettingsError_None && !vrfusion::ParseFbtOffsets(offsets,g_fbtOffsets)) g_fbtOffsetStatus="invalid_saved";
}
static std::atomic<bool>  g_kinectAutoTilt{true};
static std::atomic<bool>  g_kinectMotorLocked{false};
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

static bool SafeSmoothSkeleton(INuiSensor* s, NUI_SKELETON_FRAME* pFrame) {
    if (!s || !pFrame) return false;
    float sm = g_kinectSmooth.load();
    if (sm < 0.0f) sm = 0.0f;
    if (sm > 0.9f) sm = 0.9f;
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
// A completed move owns only the request it observed, not a newer target.
static void CompleteKinectTiltRequest(std::atomic<long>& pending, long requested) {
    pending.compare_exchange_strong(requested, -999L);
}

static bool QueueKinectAutoTilt(std::atomic<long>& pending, long target) {
    long idle = -999L;
    return pending.compare_exchange_strong(idle, target);
}

static void RecordKinectTiltCommandResult(std::atomic<long>& angle, long target, bool accepted) {
    if (accepted) angle.store(target);
}

static void KinectElevationThread(INuiSensor* sensor) {
    if (!sensor) return;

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

    while (g_running) {
        const long requested = g_targetTiltAngle.load();
        long target = requested;
        long current = g_kinectTiltAngle.load();

        if (target != -999 && !g_kinectMotorLocked.load()) {
            if (target < -27L) target = -27L;
            if (target > 27L) target = 27L;

            if (target != current) {
                // Direct smooth motion to target angle in one single sweep
                RecordKinectTiltCommandResult(g_kinectTiltAngle, target, SafeSetElevation(sensor, target));

                // Wait for hardware motor rotation to finish and electrical current to settle
                long diff = std::abs(target - current);
                int waitMs = 700 + (int)(diff * 80);
                int chunks = waitMs / 100;
                for (int i = 0; i < chunks && g_running; i++) {
                    std::this_thread::sleep_for(std::chrono::milliseconds(100));
                }

                LONG phys = 0;
                if (SafeGetElevation(sensor, &phys)) {
                    g_kinectTiltAngle.store(phys);
                }
            }
            CompleteKinectTiltRequest(g_targetTiltAngle, requested);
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
                if (g_targetTiltAngle.load() == -999 && SafeGetElevation(sensor, &phys)) {
                    g_kinectTiltAngle.store(phys);
                }
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
        }
    }
}

// ════════════════════════════════════════════════════════════════════
//  Kinect 360 Full Body Tracking & Camera Stream Thread
// ════════════════════════════════════════════════════════════════════
static void KinectThread() {
    INuiSensor* sensor = nullptr;
    int count = 0;
    if (FAILED(NuiGetSensorCount(&count)) || count == 0) return;
    if (FAILED(NuiCreateSensorByIndex(0, &sensor))) return;

    DWORD nuiFlags = NUI_INITIALIZE_FLAG_USES_SKELETON | NUI_INITIALIZE_FLAG_USES_COLOR | NUI_INITIALIZE_FLAG_USES_DEPTH_AND_PLAYER_INDEX;
    if (FAILED(sensor->NuiInitialize(nuiFlags))) {
        nuiFlags = NUI_INITIALIZE_FLAG_USES_SKELETON;
        if (FAILED(sensor->NuiInitialize(nuiFlags))) {
            sensor->Release();
            return;
        }
    }

    sensor->NuiSetForceInfraredEmitterOff(FALSE);

    // Spawn dedicated elevation thread (matching Microsoft SDK)
    std::thread elevThread(KinectElevationThread, sensor);

    g_hKinectSkelEvent = CreateEvent(nullptr, TRUE, FALSE, nullptr);
    DWORD skelFlags = g_kinectSeated ? NUI_SKELETON_TRACKING_FLAG_ENABLE_SEATED_SUPPORT : 0;
    SafeEnableSkeleton(sensor, g_hKinectSkelEvent, skelFlags);

    HANDLE hColorStream = INVALID_HANDLE_VALUE;
    HANDLE hColorEvent = CreateEvent(nullptr, TRUE, FALSE, nullptr);
    HANDLE hDepthStream = INVALID_HANDLE_VALUE;
    HANDLE hDepthEvent = CreateEvent(nullptr, TRUE, FALSE, nullptr);
    bool colorOpened=false,depthOpened=false;

    if ((nuiFlags & NUI_INITIALIZE_FLAG_USES_COLOR) && hColorEvent) {
        colorOpened=SUCCEEDED(sensor->NuiImageStreamOpen(NUI_IMAGE_TYPE_COLOR, NUI_IMAGE_RESOLUTION_640x480, 0, 2, hColorEvent, &hColorStream)) &&
            hColorStream!=INVALID_HANDLE_VALUE && hColorStream!=nullptr;
    }
    if ((nuiFlags & NUI_INITIALIZE_FLAG_USES_DEPTH_AND_PLAYER_INDEX) && hDepthEvent) {
        depthOpened=SUCCEEDED(sensor->NuiImageStreamOpen(NUI_IMAGE_TYPE_DEPTH_AND_PLAYER_INDEX, NUI_IMAGE_RESOLUTION_320x240, 0, 2, hDepthEvent, &hDepthStream)) &&
            hDepthStream!=INVALID_HANDLE_VALUE && hDepthStream!=nullptr;
    }
    if(!colorOpened)hColorStream=INVALID_HANDLE_VALUE;
    if(!depthOpened)hDepthStream=INVALID_HANDLE_VALUE;
    auto lastCameraStatus=std::chrono::steady_clock::now();
    bool cameraConnected=sensor->NuiStatus()==S_OK;
    SetKinectCameraAvailability(cameraConnected&&colorOpened,cameraConnected&&depthOpened);

    int tiltUpFrames = 0;
    int tiltDownFrames = 0;
    int lostFrames = 0;
    uint64_t lastTrackedBodyMs = 0;
    uint64_t lastMeasuredRadarHeadMs = 0;
    bool lastRadarMirror=false; float lastRadarCenterZ=0.f;
    vrfusion::RadarSkeleton radarSkeleton;
    vrfusion::FbtOffsets lastOffsets{};
    unsigned lastAppliedOffsets=0;
    bool lastRoleMirror=false,lastRoleSwapped=false;
    const auto invalidateBody = [&]() {
        // Keep controller input and phone orientation available, but don't
        // continue moving or reporting body trackers on stale Kinect poses.
        if (!g_kinectTracking.exchange(false)) return;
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
    auto s_lastTiltTime = std::chrono::steady_clock::now();
    bool s_isFacingBack = false;
    int s_flipConfirmFrames = 0;
    float s_validPelvF[3] = { 0.0f, 0.0f, -1.0f };
    vr::HmdQuaternion_t s_validWaistQ{ 1.0, 0.0, 0.0, 0.0 };
    vr::HmdQuaternion_t s_validChestQ{ 1.0, 0.0, 0.0, 0.0 };

    while (g_running) {
        const auto cameraStatusNow=std::chrono::steady_clock::now();
        if(cameraStatusNow-lastCameraStatus>=std::chrono::milliseconds(250)) {
            lastCameraStatus=cameraStatusNow;
            const bool connected=sensor->NuiStatus()==S_OK;
            if(connected!=cameraConnected) {
                cameraConnected=connected;
                SetKinectCameraAvailability(connected&&colorOpened,connected&&depthOpened);
            }
        }
        // Safe single-threaded hardware settings update between frames
        if (g_pendingSeatedChange.exchange(false)) {
            const bool seated = g_kinectSeated.load();
            if (lastLegSeated != seated) {
                for (auto *leg : {g_trackerLeftFoot, g_trackerRightFoot, g_trackerLeftKnee, g_trackerRightKnee})
                    if (leg) leg->SetTracked(false);
                lastLegSeated = seated;
            }
            DWORD flags = seated ? NUI_SKELETON_TRACKING_FLAG_ENABLE_SEATED_SUPPORT : 0;
            SafeEnableSkeleton(sensor, g_hKinectSkelEvent, flags);
        }

        if (WaitForSingleObject(g_hKinectSkelEvent, 200) == WAIT_OBJECT_0) {
            NUI_SKELETON_FRAME frame{};
            if (SafeGetSkeletonFrame(sensor, 100, &frame)) {
                radarSkeleton.ClearHands(); // A newer inferred/empty frame must not retain old hands.
                SafeSmoothSkeleton(sensor, &frame);

                const auto& floor = frame.vFloorClipPlane;
                if (vrfusion::NormalizeKinectFloor(floor.x, floor.y, floor.z, floor.w, s_lastFloorPlane)) {
                    s_hasLastFloor = true;
                    // Kinect estimates its floor even when no person is tracked.
                    std::lock_guard<std::mutex> rlk(g_radarStateMutex);
                    memcpy(g_radarFloorPlane, s_lastFloorPlane, sizeof(g_radarFloorPlane));
                    g_lastRadarFloorSampleMs = GetTickCount64();
                }
                const auto floorBasis=vrfusion::KinectFloorBasis::FromPlane(s_hasLastFloor?s_lastFloorPlane:nullptr);
                const bool mirror=g_kinectMirror.load();
                float heightOffset = g_kinectHeightOffset.load();

                if (g_baseStation) {
                    float camY = floorBasis.distance + heightOffset;
                    const float curCenterZ = g_kinectCenterZ.load();
                    float cz = (curCenterZ > 0.1f) ? curCenterZ : 2.0f;
                    float pitchRad = g_kinectPitch.load() * 0.01745329f;
                    vr::HmdQuaternion_t camQ = MakeQuatFromAxes(-1.0f,0.0f,0.0f,0.0f,std::cos(pitchRad),-std::sin(pitchRad));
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
                    return floorBasis.Point({p.x,p.y,p.z},mirror,g_kinectCenterZ.load(),heightOffset);
                };
                auto floorYOf = [&](const Vector4& pt) {return pointOf(pt).y;};

                bool found = false;
                for (int i = 0; i < NUI_SKELETON_COUNT; i++) {
                    auto& skel = frame.SkeletonData[i];
                    if (skel.eTrackingState == NUI_SKELETON_TRACKED) {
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

                        g_lastHeadZ.store(head.z);
                        if (g_kinectCenterZ.load() <= 0.1f && head.z > 0.5f) {
                            g_kinectCenterZ.store(head.z);
                        }

                        // ─── Auto-Tilt: Single-Target Body Midpoint Centering with Deadband & Cooldown ───
                        if (g_kinectAutoTilt.load() && !g_kinectMotorLocked.load() && head.z >= 0.8f && head.z <= 4.8f) {
                            float zDist = head.z;

                            bool feetTracked = (skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_FOOT_LEFT] == NUI_SKELETON_POSITION_TRACKED ||
                                                skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_FOOT_RIGHT] == NUI_SKELETON_POSITION_TRACKED);
                            bool kneesTracked = (skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_KNEE_LEFT] == NUI_SKELETON_POSITION_TRACKED ||
                                                 skel.eSkeletonPositionTrackingState[NUI_SKELETON_POSITION_KNEE_RIGHT] == NUI_SKELETON_POSITION_TRACKED);

                            float footY = 0.0f;
                            if (feetTracked) {
                                footY = (lfoot.y < rfoot.y) ? lfoot.y : rfoot.y;
                            } else if (kneesTracked) {
                                float lowestKneeY = (lknee.y < rknee.y) ? lknee.y : rknee.y;
                                footY = lowestKneeY - 0.45f;
                            } else {
                                footY = hip.y - 0.85f;
                            }

                            // Midpoint between head and lowest body point:
                            float midY = (head.y + footY) * 0.5f;
                            float midAngleDeg = atan2(midY, zDist) * 57.29578f;

                            // Cooldown: at least 4.0 seconds between motor moves to prevent any oscillation
                            auto nowTilt = std::chrono::steady_clock::now();
                            auto timeSinceLastTilt = std::chrono::duration_cast<std::chrono::milliseconds>(nowTilt - s_lastTiltTime).count();

                            // Deadband: If body center is within +-5.5 deg of frame center, KEEP MOTOR COMPLETELY STILL
                            if (std::abs(midAngleDeg) > 5.5f && timeSinceLastTilt >= 4000 && g_targetTiltAngle.load() == -999) {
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

                                    if (desiredAngle != cur && QueueKinectAutoTilt(g_targetTiltAngle, desiredAngle)) {
                                        s_lastTiltTime = nowTilt;
                                    }
                                    tiltUpFrames = 0;
                                    tiltDownFrames = 0;
                                }
                            } else {
                                tiltUpFrames = 0;
                                tiltDownFrames = 0;
                            }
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
                        if (g_hmd) {
                            vr::HmdQuaternion_t hq = g_hmd->GetRawRotation(hmdGyroMag, hmdLive);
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
                        const auto rawShoulderRight = floorBasis.Vector(
                            {rshoulder.x - lshoulder.x, rshoulder.y - lshoulder.y, rshoulder.z - lshoulder.z}, false);
                        const float rawShHorizLen = std::hypot(rawShoulderRight.x, rawShoulderRight.z);
                        float rawShRx = rawShoulderRight.x;
                        float rawShRz = rawShoulderRight.z;
                        float rawBodyFwdX = rawShRz;
                        float rawBodyFwdZ = -rawShRx;
                        if (rawShHorizLen < 0.20f) {
                            const auto rawHipRight = floorBasis.Vector(
                                {rhip.x - lhip.x, rhip.y - lhip.y, rhip.z - lhip.z}, false);
                            rawBodyFwdX += rawHipRight.z;
                            rawBodyFwdZ -= rawHipRight.x;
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
                                if (dot < -0.50f) {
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

                        // 2.4 Auto Yaw-Drift Fix (ultra-slow integrator only when looking calmly straight ahead)
                        if (g_autoYawDriftFix.load() && hmdLive && !s_isFacingBack &&
                            st_lsh == NUI_SKELETON_POSITION_TRACKED &&
                            st_rsh == NUI_SKELETON_POSITION_TRACKED &&
                            st_head == NUI_SKELETON_POSITION_TRACKED &&
                            rawShHorizLen > 0.24f &&
                            hmdGyroMag < 0.08f && std::abs(hmdFwdY) < 0.50f && hmdHorizValid)
                        {
                            float bYaw = std::atan2(-rawBodyFwdX, -rawBodyFwdZ);
                            float hYaw = std::atan2(-hmdUnitX, -hmdUnitZ);
                            float yawErr = std::remainder(bYaw - hYaw, 6.283185307179586f);
                            if (std::abs(yawErr) < 0.22f) {
                                float nextYaw = g_hmdYawCorrectionRad.load() + yawErr * 0.004f;
                                if (nextYaw > 0.35f) nextYaw = 0.35f;
                                if (nextYaw < -0.35f) nextYaw = -0.35f;
                                g_hmdYawCorrectionRad.store(nextYaw);
                            }
                        }

                        // Helper: build full 3D orientation with Forward (-Z) as primary axis and Up (+Y) as hint
                        auto quatFromFwdUp = [](float fx, float fy, float fz, float ux, float uy, float uz) -> vr::HmdQuaternion_t {
                            float flen = std::sqrt(fx*fx + fy*fy + fz*fz);
                            if (flen < 1e-4f) return { 1.0, 0.0, 0.0, 0.0 };
                            fx /= flen; fy /= flen; fz /= flen;
                            // Z = -Forward (OpenVR +Z is backward, -Z is forward)
                            float zx = -fx, zy = -fy, zz = -fz;
                            // Right (+X) = Forward x UpHint
                            float rx = fy * uz - fz * uy;
                            float ry = fz * ux - fx * uz;
                            float rz = fx * uy - fy * ux;
                            float rlen = std::sqrt(rx*rx + ry*ry + rz*rz);
                            if (rlen < 1e-4f) {
                                // Fallback UpHint if pointing straight up/down along UpHint
                                float ax = 0.0f, ay = 0.0f, az = 1.0f;
                                rx = fy * az - fz * ay;
                                ry = fz * ax - fx * az;
                                rz = fx * ay - fy * ax;
                                rlen = std::sqrt(rx*rx + ry*ry + rz*rz);
                                if (rlen < 1e-4f) { rx = 1.0f; ry = 0.0f; rz = 0.0f; rlen = 1.0f; }
                            }
                            rx /= rlen; ry /= rlen; rz /= rlen;
                            // Re-orthonormalize Up (+Y = Z x X) so Forward (-Z) stays exact!
                            float oux = zy * rz - zz * ry;
                            float ouy = zz * rx - zx * rz;
                            float ouz = zx * ry - zy * rx;
                            return MakeQuatFromAxes(rx, ry, rz, oux, ouy, ouz);
                        };

                        // ── 2.2 INFERRED Joint Protection (side-turn +-90 deg) ──

                        // 1. Waist (Pelvis) 3D orientation with hipConf check
                        const auto hipRight=vecOf(rhip,lhip), hipUp=vecOf(chest,hip);
                        float hipWidthXZ = std::hypot(hipRight.x,hipRight.z);
                        float hipConf = (st_lhip == NUI_SKELETON_POSITION_TRACKED &&
                                         st_rhip == NUI_SKELETON_POSITION_TRACKED &&
                                         hipWidthXZ > 0.14f) ? 1.0f : 0.0f;

                        float hipRx=hipRight.x,hipRy=hipRight.y,hipRz=hipRight.z;
                        float hipUx=hipUp.x,hipUy=hipUp.y,hipUz=hipUp.z;
                        float pelvFx, pelvFy, pelvFz;
                        vr::HmdQuaternion_t waistQuat;
                        if (hipConf > 0.5f) {
                            waistQuat = MakeQuatFromAxes(hipRx, hipRy, hipRz, hipUx, hipUy, hipUz);
                            s_validWaistQ = waistQuat;
                            float pfx = hipUy * hipRz - hipUz * hipRy;
                            float pfy = hipUz * hipRx - hipUx * hipRz;
                            float pfz = hipUx * hipRy - hipUy * hipRx;
                            float pLen = std::sqrt(pfx * pfx + pfy * pfy + pfz * pfz);
                            if (pLen > 1e-4f) {
                                pfx /= pLen; pfy /= pLen; pfz /= pLen;
                                s_validPelvF[0] = s_validPelvF[0] * 0.65f + pfx * 0.35f;
                                s_validPelvF[1] = s_validPelvF[1] * 0.65f + pfy * 0.35f;
                                s_validPelvF[2] = s_validPelvF[2] * 0.65f + pfz * 0.35f;
                                float sl = std::sqrt(s_validPelvF[0]*s_validPelvF[0] + s_validPelvF[1]*s_validPelvF[1] + s_validPelvF[2]*s_validPelvF[2]);
                                if (sl > 1e-4f) { s_validPelvF[0] /= sl; s_validPelvF[1] /= sl; s_validPelvF[2] /= sl; }
                            }
                            pelvFx = s_validPelvF[0];
                            pelvFy = s_validPelvF[1];
                            pelvFz = s_validPelvF[2];
                        } else {
                            // Synthesize pelvF by blending last valid pelvF (0.7) and HMD forward (0.3)
                            pelvFx = s_validPelvF[0] * 0.7f + hmdUnitX * 0.3f;
                            pelvFy = s_validPelvF[1] * 0.7f;
                            pelvFz = s_validPelvF[2] * 0.7f + hmdUnitZ * 0.3f;
                            float pLen = std::sqrt(pelvFx * pelvFx + pelvFy * pelvFy + pelvFz * pelvFz);
                            if (pLen > 1e-4f) { pelvFx /= pLen; pelvFy /= pLen; pelvFz /= pLen; }
                            else { pelvFx = 0.0f; pelvFy = 0.0f; pelvFz = -1.0f; }
                            waistQuat = s_validWaistQ;
                        }

                        // 2. Chest (Torso) 3D orientation with chestConf check
                        const auto shoulderRight=vecOf(rshoulder,lshoulder), shoulderUp=vecOf(shCenter,chest);
                        float shWidthXZ = std::hypot(shoulderRight.x,shoulderRight.z);
                        float chestConf = (st_lsh == NUI_SKELETON_POSITION_TRACKED &&
                                           st_rsh == NUI_SKELETON_POSITION_TRACKED &&
                                           shWidthXZ > 0.20f) ? 1.0f : 0.0f;
                        float shRx=shoulderRight.x,shRy=shoulderRight.y,shRz=shoulderRight.z;
                        float shUx=shoulderUp.x,shUy=shoulderUp.y,shUz=shoulderUp.z;
                        vr::HmdQuaternion_t chestQuat;
                        if (chestConf > 0.5f) {
                            chestQuat = MakeQuatFromAxes(shRx, shRy, shRz, shUx, shUy, shUz);
                            s_validChestQ = chestQuat;
                        } else {
                            chestQuat = s_validChestQ;
                        }

                        // 3. Left & Right Controllers (0 = Shoulder-Forearm-Hand, 1 = Hand-Wrist only)
                        int cmode = g_ctrlOrientMode.load();
                        auto calcCtrlRot = [&](const Vector4& sh, const Vector4& el, const Vector4& wr, const Vector4& ha, float& outFx, float& outFy, float& outFz, float& outUx, float& outUy, float& outUz) -> vr::HmdQuaternion_t {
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
                            const auto upperArm=vecOf(sh,el);outUx=upperArm.x; outUy=upperArm.y; outUz=upperArm.z;
                            return quatFromFwdUp(fx, fy, fz, outUx * 0.35f + pelvFx * 0.1f, outUy * 0.35f + 0.65f, outUz * 0.35f + pelvFz * 0.1f);
                        };
                        float lFwdX=0, lFwdY=0, lFwdZ=0, lArmUx=0, lArmUy=0, lArmUz=0;
                        float rFwdX=0, rFwdY=0, rFwdZ=0, rArmUx=0, rArmUy=0, rArmUz=0;
                        vr::HmdQuaternion_t lrot = calcCtrlRot(lshoulder, lelbow, lwrist, lhand, lFwdX, lFwdY, lFwdZ, lArmUx, lArmUy, lArmUz);
                        vr::HmdQuaternion_t rrot = calcCtrlRot(rshoulder, relbow, rwrist, rhand, rFwdX, rFwdY, rFwdZ, rArmUx, rArmUy, rArmUz);

                        // 4. Left & Right Elbows
                        vr::HmdQuaternion_t lelbQuat = quatFromFwdUp(lFwdX + pelvFx * 0.15f, lFwdY, lFwdZ + pelvFz * 0.15f, lArmUx, lArmUy + 0.35f, lArmUz + pelvFz * 0.15f);
                        vr::HmdQuaternion_t relbQuat = quatFromFwdUp(rFwdX + pelvFx * 0.15f, rFwdY, rFwdZ + pelvFz * 0.15f, rArmUx, rArmUy + 0.35f, rArmUz + pelvFz * 0.15f);

                        // 5. Left & Right Feet (ankle -> foot direction + sanity check against backwards noise)
                        const auto lFootDelta=vecOf(lfoot,lankle), lShinDelta=vecOf(lknee,lankle);
                        float lfFx=lFootDelta.x,lfFy=lFootDelta.y,lfFz=lFootDelta.z;
                        float lShinUx=lShinDelta.x,lShinUy=lShinDelta.y,lShinUz=lShinDelta.z;
                        float lfLen = std::sqrt(lfFx*lfFx + lfFy*lfFy + lfFz*lfFz);
                        bool lfValid = (lfLen > 0.04f) && ((lfFx * pelvFx + lfFy * pelvFy + lfFz * pelvFz) / lfLen > -0.2f);
                        vr::HmdQuaternion_t lfootQuat = lfValid
                            ? quatFromFwdUp(lfFx, lfFy, lfFz, lShinUx * 0.4f, lShinUy * 0.4f + 0.6f, lShinUz * 0.4f)
                            : quatFromFwdUp(pelvFx, pelvFy * 0.3f - 0.15f, pelvFz, lShinUx * 0.4f, lShinUy * 0.4f + 0.6f, lShinUz * 0.4f);

                        const auto rFootDelta=vecOf(rfoot,rankle), rShinDelta=vecOf(rknee,rankle);
                        float rfFx=rFootDelta.x,rfFy=rFootDelta.y,rfFz=rFootDelta.z;
                        float rShinUx=rShinDelta.x,rShinUy=rShinDelta.y,rShinUz=rShinDelta.z;
                        float rfLen = std::sqrt(rfFx*rfFx + rfFy*rfFy + rfFz*rfFz);
                        bool rfValid = (rfLen > 0.04f) && ((rfFx * pelvFx + rfFy * pelvFy + rfFz * pelvFz) / rfLen > -0.2f);
                        vr::HmdQuaternion_t rfootQuat = rfValid
                            ? quatFromFwdUp(rfFx, rfFy, rfFz, rShinUx * 0.4f, rShinUy * 0.4f + 0.6f, rShinUz * 0.4f)
                            : quatFromFwdUp(pelvFx, pelvFy * 0.3f - 0.15f, pelvFz, rShinUx * 0.4f, rShinUy * 0.4f + 0.6f, rShinUz * 0.4f);

                        // 6. Left & Right Knees (thigh up + normalized pelvis/shin forward)
                        const auto lThighDelta=vecOf(lhip,lknee);
                        float lkUx=lThighDelta.x,lkUy=lThighDelta.y,lkUz=lThighDelta.z;
                        float lkFx=lShinDelta.x*0.4f+pelvFx*0.7f;
                        float lkFy=pelvFy*0.7f;
                        float lkFz=lShinDelta.z*0.4f+pelvFz*0.7f;
                        vr::HmdQuaternion_t lkneeQuat = quatFromFwdUp(lkFx, lkFy, lkFz, lkUx, lkUy, lkUz);

                        const auto rThighDelta=vecOf(rhip,rknee);
                        float rkUx=rThighDelta.x,rkUy=rThighDelta.y,rkUz=rThighDelta.z;
                        float rkFx=rShinDelta.x*0.4f+pelvFx*0.7f;
                        float rkFy=pelvFy*0.7f;
                        float rkFz=rShinDelta.z*0.4f+pelvFz*0.7f;
                        vr::HmdQuaternion_t rkneeQuat = quatFromFwdUp(rkFx, rkFy, rkFz, rkUx, rkUy, rkUz);

                        const auto headP=pointOf(head), lhandP=pointOf(lhand), rhandP=pointOf(rhand);
                        float hx=headP.x,hy=headP.y,hz=headP.z;
                        float lhx=lhandP.x,lhy=lhandP.y,lhz=lhandP.z;
                        float rhx=rhandP.x,rhy=rhandP.y,rhz=rhandP.z;

                        const bool headMeasured = HasMeasuredHeadPosition(st_head == NUI_SKELETON_POSITION_TRACKED, hx, hy, hz);
                        if (headMeasured) {
                            lastMeasuredRadarHeadMs = GetTickCount64(); lastRadarMirror=mirror; lastRadarCenterZ=g_kinectCenterZ.load();
                            radarSkeleton.Observe({hx, hy, hz}, {lhx, lhy, lhz},
                                st_lhand == NUI_SKELETON_POSITION_TRACKED, {rhx, rhy, rhz},
                                st_rhand == NUI_SKELETON_POSITION_TRACKED);
                        }

                        if (g_hmd && headMeasured) g_hmd->UpdatePosition(hx, hy, hz);

                        if (g_ctrlLeft) {
                            if (st_lhand == NUI_SKELETON_POSITION_NOT_TRACKED) g_ctrlLeft->HoldPoseZeroVel();
                            else g_ctrlLeft->UpdatePose(lhx, lhy, lhz, (float)lrot.w, (float)lrot.x, (float)lrot.y, (float)lrot.z, st_lhand == NUI_SKELETON_POSITION_INFERRED);
                        }
                        if (g_ctrlRight) {
                            if (st_rhand == NUI_SKELETON_POSITION_NOT_TRACKED) g_ctrlRight->HoldPoseZeroVel();
                            else g_ctrlRight->UpdatePose(rhx, rhy, rhz, (float)rrot.w, (float)rrot.x, (float)rrot.y, (float)rrot.z, st_rhand == NUI_SKELETON_POSITION_INFERRED);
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
                        bool freezeCapturing=false;
                        auto upright = [&](const Vector4& p) { const auto v=pointOf(p); return vrfusion::FbtPoint3{v.x,v.y,v.z}; };
                        {
                            std::lock_guard<std::mutex> lock(g_fbtMutex);
                            if (g_fbtAuto.status == vrfusion::FbtStatus::Sampling) {
                                vrfusion::FbtLengths lengths{};
                                // The upper-arm fit does not depend on hand visibility (a controller or
                                // phone can occlude hands). Only the segments actually calibrated matter.
                                bool valid = !g_kinectSeated && headMeasured
                                    && std::abs(floorYOf(lelbow)-floorYOf(lshoulder)) < .19f
                                    && std::abs(floorYOf(relbow)-floorYOf(rshoulder)) < .19f
                                    && std::abs(lelbow.x-lshoulder.x) > .10f
                                    && std::abs(relbow.x-rshoulder.x) > .10f;
                                std::array<vrfusion::FbtPoint3,8> avatarJoints{}, avatarProximal{};
                                for (size_t jointIndex=0;jointIndex<8;jointIndex++) if (g_fbtAuto.avatarMode || jointIndex==1 || jointIndex>=4) {
                                    valid = valid && measured[jointIndex];
                                    lengths[jointIndex] = vrfusion::FbtLength(joints[jointIndex], proximal[jointIndex]);
                                    if (g_fbtAuto.avatarMode) {
                                        avatarJoints[jointIndex]=upright(joints[jointIndex]); avatarProximal[jointIndex]=upright(proximal[jointIndex]);
                                    }
                                }
                                vrfusion::FbtAvatarPose avatarPose{};
                                if (g_fbtAuto.avatarMode) valid=valid && vrfusion::FbtNormalisePose(upright(head),upright(hip),
                                    upright(lshoulder),upright(rshoulder),avatarJoints,avatarProximal,avatarPose);
                                vrfusion::FbtProfile candidate = g_fbtProfile;
                                if (g_fbtAuto.Observe(GetTickCount64(), valid, lengths, candidate, g_fbtAuto.avatarMode?&avatarPose:nullptr))
                                    SaveFbtProfileLocked(candidate);
                            }
                            profile = g_fbtProfile; offsets=g_fbtOffsets; offsetRevision=g_fbtOffsetRevision;
                            g_fbtFreeze.Tick(GetTickCount64()); SyncFbtFreezeActiveLocked(); freezeCapturing=g_fbtFreeze.status==vrfusion::FbtFreezeStatus::Capturing;
                        }
                        const bool jointMeasured[]={hipMeasured,chestMeasured,tracked(st_lfoot),tracked(st_rfoot),
                            tracked(st_lknee),tracked(st_rknee),tracked(st_lelbow),tracked(st_relbow)};
                        auto unmirrored=[&](const Vector4& p) {
                            const auto v=floorBasis.Point({p.x,p.y,p.z},false,g_kinectCenterZ.load(),heightOffset);
                            return vrfusion::FbtPoint3{v.x,v.y,v.z};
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
                            placementChanged[jointIndex]=lastOffsets[jointIndex]!=offsets[jointIndex] || ((lastAppliedOffsets&bit)!=(diagnostic.applied&bit))
                                || (vrfusion::HasFbtOffset(offsets[jointIndex])&&(lastRoleMirror!=mirror||lastRoleSwapped!=s_isFacingBack));
                        }
                        lastOffsets=offsets; lastAppliedOffsets=diagnostic.applied; lastRoleMirror=mirror; lastRoleSwapped=s_isFacingBack;
                        const auto waistP=points[0], chestP=points[1], lfP=points[2], rfP=points[3],
                            lkP=points[4], rkP=points[5], leP=points[6], reP=points[7];
                        const auto configured=[&](size_t i){return vrfusion::HasFbtOffset(offsets[i]);};
                        const auto fresh=[&](size_t i){return (diagnostic.joints&(1u<<i))!=0;};
                        // A tracker placed on a proximal segment follows that segment's rotation.
                        auto makeProximalQuat = [&](size_t i, vr::HmdQuaternion_t legacy) {
                            if (!measured[i]) return legacy;
                            const auto v=vecOf(proximal[i],joints[i]);
                            return quatFromFwdUp(pelvFx, pelvFy, pelvFz,v.x,v.y,v.z);
                        };
                        auto proximalQuat = [&](size_t i, vr::HmdQuaternion_t legacy) {
                            return profile[i]?makeProximalQuat(i,legacy):legacy;
                        };
                        if(freezeCapturing) {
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
                            std::lock_guard<std::mutex> lock(g_fbtMutex);
                            // Command thread may have canceled capture since the previous read.
                            g_fbtFreeze.Observe(diagnostic.time,valid,sample);
                            SyncFbtFreezeActiveLocked();
                        }
                        if (g_trackerWaist) {
                            if ((configured(0)||placementChanged[0])&&!fresh(0)) g_trackerWaist->InvalidateOffsetPose();
                            else if (!configured(0) && !placementChanged[0] && profile[0] && !measured[0]) g_trackerWaist->HoldPoseZeroVel();
                            else g_trackerWaist->UpdatePose(waistP.x,waistP.y,waistP.z,waistQuat,true,configured(0)?false:hipConf < 0.5f,placementChanged[0],configured(0));
                        }
                        if (g_trackerChest) {
                            if ((configured(1)||placementChanged[1])&&!fresh(1)) g_trackerChest->InvalidateOffsetPose();
                            else if (!configured(1) && !placementChanged[1] && profile[1] && !measured[1]) g_trackerChest->HoldPoseZeroVel();
                            else g_trackerChest->UpdatePose(chestP.x,chestP.y,chestP.z,chestQuat,true,configured(1)?false:chestConf < 0.5f,placementChanged[1],configured(1));
                        }
                        const uint64_t legFrameMs = diagnostic.time;
                        auto updateLeg=[&](CVRFusionTracker* tracker,size_t i,vrfusion::FbtPoint3 p,const vr::HmdQuaternion_t& q) {
                            if(!tracker) return;
                            if((configured(i)||placementChanged[i])&&!fresh(i)) tracker->InvalidateOffsetPose();
                            else tracker->UpdateMeasuredLeg(legFrameMs,jointMeasured[i]&&(!profile[i]||measured[i]||configured(i)||placementChanged[i]),p.x,p.y,p.z,q,placementChanged[i],configured(i));
                        };
                        updateLeg(g_trackerLeftFoot,2,lfP,lfootQuat);
                        updateLeg(g_trackerRightFoot,3,rfP,rfootQuat);
                        updateLeg(g_trackerLeftKnee,4,lkP,proximalQuat(4,lkneeQuat));
                        updateLeg(g_trackerRightKnee,5,rkP,proximalQuat(5,rkneeQuat));
                        if (g_trackerLeftElbow) {
                            if ((configured(6)||placementChanged[6])&&!fresh(6)) g_trackerLeftElbow->InvalidateOffsetPose();
                            else if (st_lelbow == NUI_SKELETON_POSITION_NOT_TRACKED || (!configured(6)&&!placementChanged[6]&&profile[6]&&!measured[6])) g_trackerLeftElbow->HoldPoseZeroVel();
                            else g_trackerLeftElbow->UpdatePose(leP.x,leP.y,leP.z,proximalQuat(6,lelbQuat),true,st_lelbow == NUI_SKELETON_POSITION_INFERRED,placementChanged[6],configured(6));
                        }
                        if (g_trackerRightElbow) {
                            if ((configured(7)||placementChanged[7])&&!fresh(7)) g_trackerRightElbow->InvalidateOffsetPose();
                            else if (st_relbow == NUI_SKELETON_POSITION_NOT_TRACKED || (!configured(7)&&!placementChanged[7]&&profile[7]&&!measured[7])) g_trackerRightElbow->HoldPoseZeroVel();
                            else g_trackerRightElbow->UpdatePose(reP.x,reP.y,reP.z,proximalQuat(7,relbQuat),true,st_relbow == NUI_SKELETON_POSITION_INFERRED,placementChanged[7],configured(7));
                        }
                        {
                            std::lock_guard<std::mutex> lock(g_fbtMutex);
                            if(g_fbtOffsetRevision==offsetRevision) g_fbtDiagnostic=diagnostic;
                        }

                        found = true;
                        break;
                    }
                }

                if (found) {
                    lastTrackedBodyMs = GetTickCount64();
                    g_kinectTracking = true;
                    lostFrames = 0;
                } else {
                    tiltUpFrames = 0;
                    tiltDownFrames = 0;
                    if (g_kinectAutoTilt.load() && !g_kinectMotorLocked.load()) {
                        lostFrames++;
                        // At ~30 FPS, 120 frames = ~4-5 seconds of sustained lost tracking
                        if (lostFrames >= 120) {
                            long cur = g_kinectTiltAngle.load();
                            // If tilted away from 0 deg, automatically level back to 0 deg horizon
                            if (cur != 0L) QueueKinectAutoTilt(g_targetTiltAngle, 0L);
                            lostFrames = 0;
                        }
                    }
                }
            }
        }
        // The SDK may stop delivering frames altogether. A frame counter would
        // never advance in that case; use elapsed time in the polling loop.
        if (!KinectObservationFresh(lastTrackedBodyMs, GetTickCount64(), 1150)) invalidateBody();

        // ── Continuous 3D Depth Room Radar & Obstacle Detection (for Rust VR Overlay) ──
        auto nowRadar = std::chrono::steady_clock::now();
        bool radarDue = (std::chrono::duration_cast<std::chrono::milliseconds>(nowRadar - lastRadarSend).count() >= 40);
        const auto camSelection = g_kinectCamSelection.load();
        const int camMode = vrfusion::CameraMode(camSelection);
        const int activeMode = camMode ? camMode : (g_kinectCamPipeActive.load() ? 1 : 0);
        const bool depthPreview = activeMode == 2 || activeMode == 3;
        // The radar and the preview share a single depth read, so neither consumes
        // a frame from under the other when depth preview is active.
        if ((radarDue || depthPreview) && hDepthStream != INVALID_HANDLE_VALUE &&
            WaitForSingleObject(hDepthEvent, 0) == WAIT_OBJECT_0) {
            NUI_IMAGE_FRAME imgFrame{};
            if (SafeGetImageFrame(sensor, hDepthStream, &imgFrame)) {
                INuiFrameTexture* pTex = imgFrame.pFrameTexture;
                if (pTex) {
                    NUI_LOCKED_RECT lockedRect{};
                    const bool depthLocked = SUCCEEDED(pTex->LockRect(0, &lockedRect, nullptr, 0));
                    if (depthLocked && lockedRect.pBits &&
                        vrfusion::HasKinectDepthCapacity(lockedRect.Pitch, lockedRect.size)) {

                        if (radarDue) {
                            // Build VFRadarPacket
                            VFRadarPacket rp{};
                            memcpy(rp.magic, "VFRD", 4);
                            rp.seq = ++radarSeq;
                            rp.gridW = 64;
                            rp.gridH = 64;
                            rp.minObstacleDist = 99.0f;
                            rp.tiltDeg = (float)g_kinectTiltAngle.load();
                            rp.kinectTracking = (g_kinectTracking &&
                                KinectObservationFresh(lastMeasuredRadarHeadMs, GetTickCount64(), 250)) ? 1 : 0;
                            bool radarImuAlive = false;
                            (void)ImuPacketAgeMs(radarImuAlive);
                            rp.imuAlive = radarImuAlive ? 1 : 0;

                            float fp[4];
                            bool floorFresh;
                            {
                                std::lock_guard<std::mutex> rlk(g_radarStateMutex);
                                floorFresh = vrfusion::FloorSampleAgeMs(g_lastRadarFloorSampleMs, GetTickCount64())
                                    <= vrfusion::kMaxFloorAgeMs;
                                memcpy(fp, g_radarFloorPlane, sizeof(fp));
                            }
                            // Keep depth/camera I/O alive without publishing a usable pose without a current plane.
                            if (!floorFresh) rp.kinectTracking = 0;
                            if (!rp.kinectTracking) radarSkeleton.ClearHands();
                            const auto& hp = radarSkeleton.head;
                            const auto& lp = radarSkeleton.left;
                            const auto& rhp = radarSkeleton.right;
                            rp.headX = hp[0]; rp.headY = hp[1]; rp.headZ = hp[2];
                            rp.lhandX = lp[0]; rp.lhandY = lp[1]; rp.lhandZ = lp[2];
                            rp.rhandX = rhp[0]; rp.rhandY = rhp[1]; rp.rhandZ = rhp[2];
                            rp.floorY = hp[1];

                            const auto radarBasis=vrfusion::KinectFloorBasis::FromPlane(floorFresh?fp:nullptr);
                            if(!radarBasis.measured) {floorFresh=false;rp.kinectTracking=0;}
                            const bool radarMirror=g_kinectMirror.load();
                            const float curCenterZ = g_kinectCenterZ.load();
                            float centerZ = (curCenterZ > 0.1f) ? curCenterZ : 2.0f;
                            if(radarMirror!=lastRadarMirror || std::abs(centerZ-lastRadarCenterZ)>.001f) rp.kinectTracking=0;

                            float minDistSq = 99.0f * 99.0f;
                            bool hasGridData = false;
                            vrfusion::DepthCoverage coverage;

                            // Depth coverage is diagnostic even without a floor or skeleton;
                            // classify floor and obstacles only with a recent measured plane.
                            for (int dy = 0; dy < 240; dy += 2) {
                                for (int dx = 0; dx < 320; dx += 2) {
                                    USHORT raw = vrfusion::KinectDepthPixel(lockedRect.pBits, lockedRect.Pitch, dx, dy);
                                    int player = raw & 7;
                                    int depthMm = raw >> 3;
                                    coverage.Add(dx, depthMm);
                                    if (!floorFresh || player > 0 || !vrfusion::DepthInRadarRange(depthMm)) continue;

                                    float z = depthMm * 0.001f;
                                    float x = (dx - 160.0f) * z / 285.63f;
                                    float y = (120.0f - dy) * z / 285.63f;

                                    // Classify depth above the physical floor, not the avatar height offset.
                                    const auto world=radarBasis.Point({x,y,z},radarMirror,centerZ,0.f);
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

                            {
                                std::lock_guard<std::mutex> lk(g_obstacleSampleMutex);
                                g_nearestObstacleDist = rp.minObstacleDist;
                                g_lastDepthCoverageMs = GetTickCount64();
                                for (int i = 0; i < 3; ++i) g_depthCoverage[i] = coverage.Percent(i);
                                g_lastObstacleSampleMs = (rp.kinectTracking && hasGridData
                                    && std::isfinite(rp.headY) && rp.headY > 0.1f) ? GetTickCount64() : 0;
                            }
                            if (radarSock != INVALID_SOCKET) {
                                sendto(radarSock, (const char*)&rp, sizeof(rp), 0, (sockaddr*)&radarDest, sizeof(radarDest));
                            }
                            lastRadarSend = nowRadar;
                        }
                        if (depthPreview) {
                            auto slot = acquireCamSlot();
                            if (vrfusion::ConvertKinectDepth(lockedRect.pBits,
                                lockedRect.Pitch, lockedRect.size, activeMode == 3,
                                slot->data(), slot->size())) publishCamera(camSelection, nowRadar, std::move(slot));
                        }
                    }
                    if (depthLocked) pTex->UnlockRect(0);
                }
                SafeReleaseImageFrame(sensor, hDepthStream, &imgFrame);
            }
        }

        if ((activeMode == 1 || activeMode == 4) && hColorStream != INVALID_HANDLE_VALUE &&
            WaitForSingleObject(hColorEvent, 0) == WAIT_OBJECT_0) {
            const auto acquired = std::chrono::steady_clock::now();
            NUI_IMAGE_FRAME imgFrame{};
            if (SafeGetImageFrame(sensor, hColorStream, &imgFrame)) {
                if (auto* tex = imgFrame.pFrameTexture) {
                    NUI_LOCKED_RECT rect{};
                    if (SUCCEEDED(tex->LockRect(0, &rect, nullptr, 0))) {
                        auto slot = acquireCamSlot();
                        const bool converted = vrfusion::ConvertKinectColor(rect.pBits,
                            rect.Pitch, rect.size, slot->data(), slot->size());
                        tex->UnlockRect(0);
                        if (converted) publishCamera(camSelection, acquired, std::move(slot));
                    }
                }
                SafeReleaseImageFrame(sensor, hColorStream, &imgFrame);
            }
        }
    }

    invalidateBody();
    SetKinectCameraAvailability(false,false);
    if (elevThread.joinable()) elevThread.join();
    if (radarSock != INVALID_SOCKET) closesocket(radarSock);
    sensor->NuiSetForceInfraredEmitterOff(TRUE);
    sensor->NuiShutdown();
    sensor->Release();
    if (g_hKinectSkelEvent) {
        CloseHandle(g_hKinectSkelEvent);
        g_hKinectSkelEvent = nullptr;
    }
    if (hColorEvent) {
        CloseHandle(hColorEvent);
    }
    if (hDepthEvent) {
        CloseHandle(hDepthEvent);
    }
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
    setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, (char*)&timeout, sizeof(timeout));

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
            bool isSessionCmd = (cmd=="GET_IMU_SESSION" || cmd.rfind("BIND_IMU_SESSION",0)==0 ||
                cmd.rfind("RENEW_IMU_SESSION",0)==0 || cmd.rfind("UNBIND_IMU_SESSION",0)==0);
            if (isSessionCmd) {
                std::string reply = "ERROR:local-only";
                {
                    std::lock_guard<std::mutex> sessionLock(g_imuSessionMutex);
                    const uint64_t sessionNow = GetTickCount64();
                    ExpirePhoneImuSessionLocked(sessionNow);
                    if (local) {
                        reply = "ERROR:invalid-imu-session";
                        if (cmd == "GET_IMU_SESSION") {
                            reply = std::string("IMU_SESSION:BOUND=") + (g_imuSession.Bound()?"1":"0")
                                + ";IP=" + g_imuSession.IpText() + ";LEFT_MS=" + std::to_string(g_imuSession.LeftMs(sessionNow))
                                + ";ACCEPTED=" + std::to_string(g_imuSession.accepted) + ";REJECTED=" + std::to_string(g_imuSession.rejected)
                                + ";CMD_REJECTED=" + std::to_string(g_imuSession.cmdRejected);
                        } else if (cmd.rfind("BIND_IMU_SESSION ",0)==0) {
                            const auto args = cmd.substr(17); const auto pos = args.find(' ');
                            uint32_t ip = 0;
                            if (pos!=std::string::npos && vrfusion::ParseImuSessionIp(args.substr(0,pos),ip)
                                && vrfusion::ValidImuSessionNonce(args.substr(pos+1))) {
                                bool changed = false;
                                if (g_imuSession.Bind(args.substr(0,pos),args.substr(pos+1),sessionNow,changed)) {
                                    if (changed) ResetPhoneImuSessionLocked(sessionNow);
                                    reply = "OK:IMU_SESSION_BOUND";
                                } else reply = "ERROR:imu-session-mismatch";
                            }
                        } else if (cmd.rfind("RENEW_IMU_SESSION ",0)==0 || cmd.rfind("UNBIND_IMU_SESSION ",0)==0) {
                            const bool renew = cmd[0] == 'R';
                            const auto nonce = cmd.substr(renew ? 18 : 19);
                            if (vrfusion::ValidImuSessionNonce(nonce)) {
                                if (renew) reply = g_imuSession.Renew(nonce,sessionNow)?"OK:IMU_SESSION_RENEWED":"ERROR:imu-session-mismatch";
                                else if (g_imuSession.Unbind(nonce,sessionNow)) {
                                    ResetPhoneImuSessionLocked(sessionNow);
                                    reply = "OK:IMU_SESSION_UNBOUND";
                                } else reply = "ERROR:imu-session-mismatch";
                            }
                        }
                    } else ++g_imuSession.cmdRejected;
                }
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            const auto display=vrfusion::ParseDisplayCommand(cmd);
            if(display.kind!=vrfusion::DisplayCommandKind::None) {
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
            if(cmd=="FBT_FREEZE_CAPTURE"||cmd=="FBT_FREEZE_CAPTURE_ALL"||cmd=="FBT_FREEZE_RELEASE"||cmd=="FBT_FREEZE_RENEW"||cmd=="FBT_FREEZE_DESKTOP CONFIRM_HEADSET_REMOVED"||cmd=="GET_FBT_FREEZE") {
                std::string reply="ERROR:local-only";
                if(ntohl(clientAddr.sin_addr.s_addr)==INADDR_LOOPBACK) {
                    std::lock_guard<std::mutex> lock(g_fbtMutex); const uint64_t now=GetTickCount64();
                    g_fbtFreeze.Tick(now);SyncFbtFreezeActiveLocked();g_fbtAuto.Tick(now);
                    if(cmd=="FBT_FREEZE_CAPTURE"||cmd=="FBT_FREEZE_CAPTURE_ALL") {
                        if(g_fbtAuto.status==vrfusion::FbtStatus::Sampling||g_fbtFreeze.Busy()) reply="ERROR:calibration-busy";
                        else {g_fbtFreeze.Begin(now,cmd=="FBT_FREEZE_CAPTURE_ALL");SyncFbtFreezeActiveLocked();reply="OK";}
                    } else if(cmd=="FBT_FREEZE_RELEASE") {g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();reply="OK";}
                    else if(cmd=="FBT_FREEZE_RENEW") {reply=g_fbtFreeze.Renew(now)?"OK":"ERROR:not-frozen";SyncFbtFreezeActiveLocked();}
                    else if(cmd=="FBT_FREEZE_DESKTOP CONFIRM_HEADSET_REMOVED") {reply=g_fbtFreeze.LockDesktop(now)?"OK":"ERROR:no-stable-desktop-snapshot";SyncFbtFreezeActiveLocked();}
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
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            if (cmd=="GET_FBT_OFFSETS" || cmd=="RESET_FBT_OFFSETS" || cmd=="GET_FBT_POSES" || cmd.rfind("SET_FBT_OFFSETS ",0)==0) {
                std::string reply="ERROR:local-only";
                if(ntohl(clientAddr.sin_addr.s_addr)==INADDR_LOOPBACK) {
                    std::lock_guard<std::mutex> lock(g_fbtMutex);
                    if(cmd=="GET_FBT_OFFSETS") reply="FBT_OFFSETS_V1:"+vrfusion::FormatFbtOffsets(g_fbtOffsets);
                    else if(cmd=="GET_FBT_POSES") {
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
                        if(cmd!="RESET_FBT_OFFSETS"&&!vrfusion::ParseFbtOffsets(cmd.substr(16),next)) reply="ERROR:invalid-offsets";
                        else reply=SaveFbtOffsetsLocked(next)?"OK":"ERROR:offset-save";
                    }
                }
                sendto(sock,reply.c_str(),static_cast<int>(reply.size()),0,(sockaddr*)&clientAddr,clientLen);
                continue;
            }
            if (cmd == "FBT_AUTO" || cmd == "FBT_RESET" || cmd == "FBT_CANCEL" || cmd.rfind("SET_FBT_PROFILE ", 0) == 0 || cmd.rfind("FBT_AUTO_AVATAR ",0)==0) {
                std::string reply = "OK";
                if (ntohl(clientAddr.sin_addr.s_addr) != INADDR_LOOPBACK) {
                    reply = "ERROR:local-only";
                } else {
                    std::lock_guard<std::mutex> lock(g_fbtMutex);
                    g_fbtFreeze.Tick(GetTickCount64()); SyncFbtFreezeActiveLocked();
                    if((cmd=="FBT_AUTO"||cmd.rfind("FBT_AUTO_AVATAR ",0)==0)&&g_fbtFreeze.Busy()) reply="ERROR:freeze-busy";
                    else if (cmd == "FBT_AUTO") g_fbtAuto.Begin(GetTickCount64());
                    else if (cmd.rfind("FBT_AUTO_AVATAR ",0)==0) {
                        vrfusion::FbtAvatarTargets target{};
                        if (!vrfusion::ParseFbtAvatarTargets(cmd.substr(16),target)) reply="ERROR:invalid-avatar-profile";
                        else g_fbtAuto.BeginAvatar(GetTickCount64(),target);
                    }
                    else if (cmd == "FBT_CANCEL") g_fbtAuto = {};
                    else {
                        vrfusion::FbtProfile candidate{};
                        if (cmd != "FBT_RESET" && !vrfusion::ParseFbtProfile(cmd.substr(16), candidate))
                            reply = "ERROR:invalid-profile";
                        else {
                            g_fbtAuto = {};
                            if (!SaveFbtProfileLocked(candidate)) reply = "ERROR:profile-save";
                        }
                    }
                }
                sendto(sock, reply.c_str(), static_cast<int>(reply.size()), 0, (sockaddr*)&clientAddr, clientLen);
                continue;
            }
            if (cmd.find("RECENTER_KINECT") != std::string::npos) {
                g_kinectCenterZ.store(g_lastHeadZ.load());
                g_hmdYawCorrectionRad.store(0.0f);
            } else if (cmd.find("RESET_YAW_FIX") != std::string::npos) {
                g_hmdYawCorrectionRad.store(0.0f);
            } else if (cmd.find("KINECT_TILT_UP") != std::string::npos) {
                if (!g_kinectMotorLocked.load()) {
                    const long pending = g_targetTiltAngle.load();
                    const long cur = pending != -999L ? pending : g_kinectTiltAngle.load();
                    long newAngle = cur + 3L;
                    if (newAngle > 27L) newAngle = 27L;
                    g_targetTiltAngle.store(newAngle);
                }
            } else if (cmd.find("KINECT_TILT_DOWN") != std::string::npos) {
                if (!g_kinectMotorLocked.load()) {
                    const long pending = g_targetTiltAngle.load();
                    const long cur = pending != -999L ? pending : g_kinectTiltAngle.load();
                    long newAngle = cur - 3L;
                    if (newAngle < -27L) newAngle = -27L;
                    g_targetTiltAngle.store(newAngle);
                }
            } else if (cmd.find("KINECT_TILT_ZERO") != std::string::npos) {
                if (!g_kinectMotorLocked.load()) {
                    g_targetTiltAngle.store(0);
                }
            } else if (cmd.rfind("SET_KINECT_TILT ", 0) == 0) {
                if (!g_kinectMotorLocked.load()) {
                    try {
                        long deg = std::stol(cmd.substr(16));
                        if (deg > 27L) deg = 27L;
                        if (deg < -27L) deg = -27L;
                        g_targetTiltAngle.store(deg);
                    } catch (...) {}
                }
            } else if (cmd.find("TOGGLE_KINECT_MOTOR_LOCK") != std::string::npos) {
                g_kinectMotorLocked = !g_kinectMotorLocked;
            } else if (cmd.rfind("SET_KINECT_MOTOR_LOCK ", 0) == 0) {
                try {
                    g_kinectMotorLocked = (std::stoi(cmd.substr(22)) != 0);
                } catch (...) {}
            } else if (cmd.rfind("SET_KINECT_SEATED ", 0) == 0) {
                try {
                    bool seated = (std::stoi(cmd.substr(18)) != 0);
                    g_kinectSeated = seated;
                    g_pendingSeatedChange.store(true);
                } catch (...) {}
            } else if (cmd.find("TOGGLE_KINECT_SEATED") != std::string::npos) {
                g_kinectSeated = !g_kinectSeated;
                g_pendingSeatedChange.store(true);
            } else if (cmd.rfind("SET_KINECT_HEIGHT ", 0) == 0) {
                try {
                    float h = std::stof(cmd.substr(18));
                    if (std::isfinite(h)) {
                        if (h < -2.0f) h = -2.0f;
                        if (h > 2.0f) h = 2.0f;
                        g_kinectHeightOffset.store(h);
                    }
                } catch (...) {}
            } else if (cmd.find("KINECT_HEIGHT_UP") != std::string::npos) {
                float h = g_kinectHeightOffset.load() + 0.05f;
                if (h > 2.0f) h = 2.0f;
                g_kinectHeightOffset.store(h);
            } else if (cmd.find("KINECT_HEIGHT_DOWN") != std::string::npos) {
                float h = g_kinectHeightOffset.load() - 0.05f;
                if (h < -2.0f) h = -2.0f;
                g_kinectHeightOffset.store(h);
            } else if (cmd.find("KINECT_HEIGHT_ZERO") != std::string::npos) {
                g_kinectHeightOffset = 0.0f;
            } else if (cmd.rfind("SET_IPD ", 0) == 0) {
                try {
                    float ipd = std::stof(cmd.substr(8));
                    if (g_hmd && ipd >= 0.050f && ipd <= 0.080f) {
                        g_userIpdMeters = ipd;
                        g_hmd->SetIPD(ipd);
                    }
                } catch (...) {}
            } else if (cmd.find("TOGGLE_KINECT_AUTO_TILT") != std::string::npos) {
                g_kinectAutoTilt = !g_kinectAutoTilt;
            } else if (cmd.rfind("SET_KINECT_AUTO_TILT ", 0) == 0) {
                try {
                    g_kinectAutoTilt = (std::stoi(cmd.substr(21)) != 0);
                } catch (...) {}
            } else if (cmd.find("TOGGLE_KINECT_MIRROR") != std::string::npos) {
                g_kinectMirror = !g_kinectMirror;
            } else if (cmd.rfind("SET_KINECT_MIRROR ", 0) == 0) {
                try {
                    g_kinectMirror = (std::stoi(cmd.substr(18)) != 0);
                } catch (...) {}
            } else if (cmd.rfind("SET_NECK_OFFSET ", 0) == 0) {
                try {
                    float v = std::stof(cmd.substr(16));
                    if (v >= 0.0f && v <= 0.25f) g_neckOffsetMeters.store(v);
                } catch (...) {}
            } else if (cmd.rfind("SET_CTRL_MODE ", 0) == 0) {
                try {
                    int m = std::stoi(cmd.substr(14));
                    g_ctrlOrientMode.store(m == 1 ? 1 : 0);
                } catch (...) {}
            } else if (cmd.rfind("SET_DEADZONE ", 0) == 0) {
                try {
                    float v = std::stof(cmd.substr(13));
                    if (std::isfinite(v) && v >= 0.0f && v <= 0.4f) { g_stickDeadzone.store(v); g_padMapVersion.fetch_add(1); }
                } catch (...) {}
            } else if (cmd.rfind("SET_STICK_SENS ", 0) == 0) {
                try {
                    float v = std::stof(cmd.substr(15));
                    if (std::isfinite(v) && v >= 0.3f && v <= 2.0f) { g_stickSens.store(v); g_padMapVersion.fetch_add(1); }
                } catch (...) {}
            } else if (cmd.rfind("SET_AUTO_YAW_FIX ", 0) == 0) {
                try {
                    g_autoYawDriftFix.store(std::stoi(cmd.substr(17)) != 0);
                } catch (...) {}
            } else if (cmd.rfind("SET_CENTER_Z ", 0) == 0) {
                try {
                    float v = std::stof(cmd.substr(13));
                    if (std::isfinite(v) && v >= 0.8f && v <= 4.0f) g_kinectCenterZ.store(v);
                } catch (...) {}
            } else if (cmd.rfind("SET_HAPTIC ", 0) == 0) {
                try {
                    float v = std::stof(cmd.substr(11));
                    if (v >= 0.0f && v <= 1.0f) g_hapticStrength.store(v);
                } catch (...) {}
            } else if (cmd.find("TEST_HAPTIC_L") != std::string::npos) {
                std::lock_guard<std::mutex> lk(g_hapticMutex);
                g_hapticLeftAmp.store(1.0f);
                g_hapticLeftEndMs.store(GetTickCount64() + 300);
            } else if (cmd.find("TEST_HAPTIC_R") != std::string::npos) {
                std::lock_guard<std::mutex> lk(g_hapticMutex);
                g_hapticRightAmp.store(1.0f);
                g_hapticRightEndMs.store(GetTickCount64() + 300);
            } else if (cmd.find("TEST_HAPTIC") != std::string::npos) {
                uint64_t endMs = GetTickCount64() + 300;
                std::lock_guard<std::mutex> lk(g_hapticMutex);
                g_hapticLeftAmp.store(1.0f);
                g_hapticRightAmp.store(1.0f);
                g_hapticLeftEndMs.store(endMs);
                g_hapticRightEndMs.store(endMs);
            } else if (cmd.rfind("SET_SMOOTH ", 0) == 0) {
                try {
                    float v = std::stof(cmd.substr(11));
                    if (v >= 0.0f && v <= 0.9f) g_kinectSmooth.store(v);
                } catch (...) {}
            } else if (cmd.rfind("SET_XINPUT_IDX ", 0) == 0) {
                try { g_xinputSlot.store(std::stoi(cmd.substr(15))); } catch (...) {}
            } else if (cmd.rfind("SWAP_STICKS ", 0) == 0) {
                try {
                    const bool sw = (std::stoi(cmd.substr(12)) != 0);
                    if (g_swapSticks.exchange(sw) != sw) {
                        g_leftStickSrc.store(sw ? 2 : 1);
                        g_rightStickSrc.store(sw ? 1 : 2);
                        const int lx = g_stickAxisMap[0].load(), ly = g_stickAxisMap[1].load();
                        const int rx = g_stickAxisMap[2].load(), ry = g_stickAxisMap[3].load();
                        g_stickAxisMap[0].store(rx); g_stickAxisMap[1].store(ry);
                        g_stickAxisMap[2].store(lx); g_stickAxisMap[3].store(ly);
                        const int lix = g_stickAxisInv[0].load(), liy = g_stickAxisInv[1].load();
                        const int rix = g_stickAxisInv[2].load(), riy = g_stickAxisInv[3].load();
                        g_stickAxisInv[0].store(rix); g_stickAxisInv[1].store(riy);
                        g_stickAxisInv[2].store(lix); g_stickAxisInv[3].store(liy);
                        g_padMapVersion.fetch_add(1);
                    }
                } catch (...) {}
            } else if (cmd.rfind("SET_STICK_SRC ", 0) == 0) {
                int side = -1, src = 0;
                if (sscanf_s(cmd.c_str() + 14, "%d %d", &side, &src) == 2 && src >= 0 && src <= 3) {
                    const int ax = (src == 1) ? 0 : ((src == 2) ? 2 : ((src == 3) ? 4 : -1));
                    const int ay = (src == 1) ? 1 : ((src == 2) ? 3 : ((src == 3) ? 5 : -1));
                    if (side == 0) { g_leftStickSrc.store(src); g_stickAxisMap[0].store(ax); g_stickAxisMap[1].store(ay); g_padMapVersion.fetch_add(1); }
                    else if (side == 1) { g_rightStickSrc.store(src); g_stickAxisMap[2].store(ax); g_stickAxisMap[3].store(ay); g_padMapVersion.fetch_add(1); }
                }
            } else if (cmd.rfind("MAP_AXIS ", 0) == 0) {
                int vrAx = -1, physAx = -1, inv = 1;
                int n = sscanf_s(cmd.c_str() + 9, "%d %d %d", &vrAx, &physAx, &inv);
                if (n >= 2 && vrAx >= 0 && vrAx < 4 && physAx >= -1 && physAx < 6) {
                    g_stickAxisMap[vrAx].store(physAx);
                    if (n == 3) g_stickAxisInv[vrAx].store(inv < 0 ? -1 : 1);
                    g_padMapVersion.fetch_add(1);
                }
            } else if (cmd.rfind("MAP_BTN ", 0) == 0) {
                int phys = -1, act = 0;
                if (sscanf_s(cmd.c_str() + 8, "%d %d", &phys, &act) == 2) {
                    if (phys >= 0 && phys < 16 && act >= 0 && act <= 12) {
                        std::lock_guard<std::mutex> lk(g_padMapMutex);
                        g_padMap[phys] = act;
                        g_padMapVersion.fetch_add(1);
                    }
                }
            } else if (cmd.find("RESET_MAP") != std::string::npos) {
                ResetPadMapDefaults();
            } else if (cmd.find("SHUTDOWN_KINECT") != std::string::npos) {
                g_running = false;
            } else if (cmd.rfind("PHONE_BATT ", 0) == 0) {
                try {
                    int pct = 100, chg = 0;
                    if (sscanf_s(cmd.c_str() + 11, "%d %d", &pct, &chg) >= 1 && g_hmd) {
                        g_hmd->SetBattery((float)pct / 100.0f, chg != 0);
                    }
                } catch (...) {}
            }
            std::string reply = "OK";
            if (cmd.find("GET_PAD") != std::string::npos) {
                int mapCopy[16];
                {
                    std::lock_guard<std::mutex> lk(g_padMapMutex);
                    memcpy(mapCopy, g_padMap, sizeof(mapCopy));
                }
                char padBuf[256];
                snprintf(padBuf, sizeof(padBuf),
                         "PAD:SLOT=%d;REQ=%d;MASK=%u;SWAP=%d;LSTK=%d;RSTK=%d;AXES=%d,%d,%d,%d;AINV=%d,%d,%d,%d;MAP=%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d",
                         g_activePadSlot.load(), g_xinputSlot.load(), g_lastPadMask.load(), g_swapSticks.load() ? 1 : 0,
                         g_leftStickSrc.load(), g_rightStickSrc.load(),
                         g_stickAxisMap[0].load(), g_stickAxisMap[1].load(), g_stickAxisMap[2].load(), g_stickAxisMap[3].load(),
                         g_stickAxisInv[0].load(), g_stickAxisInv[1].load(), g_stickAxisInv[2].load(), g_stickAxisInv[3].load(),
                         mapCopy[0], mapCopy[1], mapCopy[2], mapCopy[3], mapCopy[4], mapCopy[5], mapCopy[6], mapCopy[7],
                         mapCopy[8], mapCopy[9], mapCopy[10], mapCopy[11], mapCopy[12], mapCopy[13], mapCopy[14], mapCopy[15]);
                reply = padBuf;
            } else if (cmd.find("GET_CAPTURE_STAT") != std::string::npos) {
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
            } else if (cmd.find("GET_STAT") != std::string::npos || cmd.find("GET_TELEMETRY") != std::string::npos || cmd.find("PING") != std::string::npos) {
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

                int floorAgeMs;
                float floorDistM, floorSideDeg;
                {
                    std::lock_guard<std::mutex> rlk(g_radarStateMutex);
                    floorAgeMs = vrfusion::FloorSampleAgeMs(g_lastRadarFloorSampleMs, GetTickCount64());
                    floorDistM = g_lastRadarFloorSampleMs ? vrfusion::CameraToFloorMeters(g_radarFloorPlane) : 0.0f;
                    floorSideDeg = vrfusion::FloorSideTiltDegrees(g_radarFloorPlane);
                }
                float obstacleDist;
                int obstacleAgeMs;
                int depthCoverageAgeMs, depthCoverage[3];
                {
                    std::lock_guard<std::mutex> lk(g_obstacleSampleMutex);
                    obstacleDist = g_nearestObstacleDist;
                    obstacleAgeMs = (floorAgeMs <= vrfusion::kMaxFloorAgeMs)
                        ? vrfusion::FloorSampleAgeMs(g_lastObstacleSampleMs, GetTickCount64())
                        : vrfusion::kUnknownFloorAgeMs;
                    depthCoverageAgeMs = vrfusion::FloorSampleAgeMs(g_lastDepthCoverageMs, GetTickCount64());
                    memcpy(depthCoverage, g_depthCoverage, sizeof(depthCoverage));
                }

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
                         g_kinectMotorLocked.load() ? 1 : 0,
                         currentPhoneIp.c_str(), imuAlive, imuAgeMs, obstacleDist, obstacleAgeMs, g_neckOffsetMeters.load(), g_ctrlOrientMode.load(),
                         g_isFacingBack.load() ? 1 : 0, g_hmdYawCorrectionRad.load() * 57.29578f, floorAgeMs, floorDistM, legStatus,
                         static_cast<long long>(pipeEnded ? g_phonePipeWriteDurationUs.load() : -1),
                         static_cast<long long>(pipeStarted ? pipeNow - pipeStarted : -1),
                         static_cast<long long>(pipeEnded ? (pipeNow - pipeEnded) / 1000 : -1),
                         static_cast<long long>(pipeEnded ? g_phonePipeCaptureAgeUs.load() : -1),
                         static_cast<long long>(pipeEnded ? g_phonePipeSceneFpsMilli.load() : -1),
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
                        +";CAM_READY="+(camera.frameAgeMs>=0?"1":"0")
                        +";CAM_FRAME_AGE_MS="+std::to_string(camera.frameAgeMs)
                        + ";FBT_PROFILE=" + vrfusion::FormatFbtProfile(g_fbtProfile)
                         + ";FBT_CAL=" + vrfusion::FbtStatusName(g_fbtAuto.status)
                        + ";FBT_SAMPLES=" + std::to_string(g_fbtAuto.count)
                        + ";FBT_REASON=" + g_fbtAuto.reason
                        + ";FBT_MODE=" + (g_fbtAuto.avatarMode?"avatar":"body")
                        + ";FBT_ERROR_PM=" + std::to_string(g_fbtAuto.fit.errorPermille)
                        + ";FBT_LIMITS=" + std::to_string(g_fbtAuto.fit.limited)
                        + ";FBT_ERRORS_PM=" + vrfusion::FormatFbtProfile(g_fbtAuto.fit.errors);
                    if(ntohl(clientAddr.sin_addr.s_addr)==INADDR_LOOPBACK) {
                        const bool fresh=FbtDiagnosticFresh(nowMs);
                        const uint64_t freezeNow=GetTickCount64();g_fbtFreeze.Tick(freezeNow);SyncFbtFreezeActiveLocked();
                        reply+=std::string(";FBT_FREEZE=")+vrfusion::FbtFreezeStatusName(g_fbtFreeze.status)+";FBT_FREEZE_SAMPLES="+std::to_string(g_fbtFreeze.count)
                             +";FBT_FREEZE_LEFT_MS="+std::to_string(g_fbtFreeze.LeftMs(freezeNow))+";FBT_FREEZE_REASON="+g_fbtFreeze.reason+";FBT_DESKTOP_READY="+(g_fbtFreeze.DesktopAvailable()?"1":"0")+";FBT_DESKTOP_LOCKED="+(g_fbtFreeze.desktopLocked?"1":"0");
                        reply += ";FBT_OFFSETS_CM="+vrfusion::FormatFbtOffsets(g_fbtOffsets)+";FBT_XYZ_STATUS="+g_fbtOffsetStatus
                                +";FBT_JOINTS="+std::to_string(fresh?g_fbtDiagnostic.joints:0)
                                +";FBT_SEGMENTS="+std::to_string(fresh?g_fbtDiagnostic.segments:0)
                                +";FBT_FRAMES="+std::to_string(fresh?g_fbtDiagnostic.frames:0)
                                +";FBT_XYZ_APPLIED="+std::to_string(fresh?g_fbtDiagnostic.applied:0)
                                +";FBT_POSE_AGE_MS="+std::to_string(fresh?nowMs-g_fbtDiagnostic.time:99999);
                    }
                }
            }
            sendto(sock, reply.c_str(), (int)reply.size(), 0, (sockaddr*)&clientAddr, clientLen);
        }
    }
    closesocket(sock);
}

// ════════════════════════════════════════════════════════════════════
//  Gamepad Polling + Keep-Alive Thread
// ════════════════════════════════════════════════════════════════════
static void PublishGamepadInputs(const XINPUT_STATE& state, int slot) {
    if (g_ctrlLeft  && g_ctrlLeft->IsActivated())  g_ctrlLeft->UpdateFromXInput(state, true, slot);
    if (g_ctrlRight && g_ctrlRight->IsActivated()) g_ctrlRight->UpdateFromXInput(state, false, slot);
}

static void GamepadThread() {
    vrfusion::MotorOutput motorOutput;
    int lastSlot = -1;
    int lastReqSlot = g_xinputSlot.load();
    auto nextRescan = std::chrono::steady_clock::time_point{};
    auto sendMotors = [](int slot, std::uint16_t left, std::uint16_t right) {
        XINPUT_VIBRATION vib{};
        vib.wLeftMotorSpeed = left;
        vib.wRightMotorSpeed = right;
        return XInputSetState(static_cast<DWORD>(slot), &vib) == ERROR_SUCCESS;
    };
    while (g_running) {
        const int reqSlot = g_xinputSlot.load();
        const auto pollNow = std::chrono::steady_clock::now();
        if (reqSlot != lastReqSlot) {
            lastReqSlot = reqSlot;
            nextRescan = pollNow;
        }
        int foundSlot = -1;
        XINPUT_STATE state{};
        if (lastSlot >= 0 && (reqSlot < 0 || reqSlot == lastSlot)) {
            if (XInputGetState(static_cast<DWORD>(lastSlot), &state) == ERROR_SUCCESS) {
                foundSlot = lastSlot;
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
        if (foundSlot != lastSlot) {
            std::lock_guard<std::mutex> lk(g_hapticMutex);
            g_hapticLeftEndMs.store(0);
            g_hapticRightEndMs.store(0);
            lastSlot = foundSlot;
        }
        g_activePadSlot.store(foundSlot);

        std::uint16_t curL = 0, curR = 0;
        if (foundSlot >= 0) {
            uint32_t mask = 0;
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
            g_lastPadMask.store(mask);
        } else {
            g_lastPadMask.store(0);
        }

        // Even a failed poll has a meaningful neutral input state.
        PublishGamepadInputs(state, foundSlot);

        if (foundSlot >= 0) {
            std::lock_guard<std::mutex> lk(g_hapticMutex);
            uint64_t nowH = GetTickCount64();
            float str = g_hapticStrength.load();
            float lAmp = (nowH < g_hapticLeftEndMs.load()) ? g_hapticLeftAmp.load() * str : 0.0f;
            float rAmp = (nowH < g_hapticRightEndMs.load()) ? g_hapticRightAmp.load() * str : 0.0f;
            if (lAmp > 1.0f) lAmp = 1.0f;
            if (rAmp > 1.0f) rAmp = 1.0f;
            curL = static_cast<std::uint16_t>(lAmp * 65535.0f);
            curR = static_cast<std::uint16_t>(rAmp * 65535.0f);
        }
        motorOutput.Update(foundSlot, curL, curR, sendMotors);
        Sleep(foundSlot >= 0 ? 10 : 50);
    }
    motorOutput.Update(-1, 0, 0, sendMotors);
    g_activePadSlot.store(-1);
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

        // Start threads
        g_running = true;
        m_udpThread     = std::thread(UdpReceiverThread);
        m_kinectThread  = std::thread(KinectThread);
        m_gamepadThread = std::thread(GamepadThread);
        m_cmdThread     = std::thread(DriverCommandThread);

        return VRInitError_None;
    }

    void Cleanup() override {
        g_running = false;
        {std::lock_guard<std::mutex> lock(g_fbtMutex);g_fbtFreeze.Release();SyncFbtFreezeActiveLocked();}
        if (m_udpThread.joinable())     m_udpThread.join();
        if (m_kinectThread.joinable())  m_kinectThread.join();
        if (m_gamepadThread.joinable()) m_gamepadThread.join();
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

        if (g_trackerWaist && g_trackerWaist->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_trackerWaist->GetDeviceId(), g_trackerWaist->GetPose(), sizeof(DriverPose_t));

        if (g_trackerChest && g_trackerChest->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_trackerChest->GetDeviceId(), g_trackerChest->GetPose(), sizeof(DriverPose_t));

        if (g_trackerLeftFoot && g_trackerLeftFoot->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_trackerLeftFoot->GetDeviceId(), g_trackerLeftFoot->GetPose(), sizeof(DriverPose_t));

        if (g_trackerRightFoot && g_trackerRightFoot->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_trackerRightFoot->GetDeviceId(), g_trackerRightFoot->GetPose(), sizeof(DriverPose_t));

        if (g_trackerLeftKnee && g_trackerLeftKnee->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_trackerLeftKnee->GetDeviceId(), g_trackerLeftKnee->GetPose(), sizeof(DriverPose_t));

        if (g_trackerRightKnee && g_trackerRightKnee->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_trackerRightKnee->GetDeviceId(), g_trackerRightKnee->GetPose(), sizeof(DriverPose_t));

        if (g_trackerLeftElbow && g_trackerLeftElbow->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_trackerLeftElbow->GetDeviceId(), g_trackerLeftElbow->GetPose(), sizeof(DriverPose_t));

        if (g_trackerRightElbow && g_trackerRightElbow->IsActivated())
            VRServerDriverHost()->TrackedDevicePoseUpdated(g_trackerRightElbow->GetDeviceId(), g_trackerRightElbow->GetPose(), sizeof(DriverPose_t));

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
    std::thread m_cmdThread;
};

// ════════════════════════════════════════════════════════════════════
//  DLL exports
// ════════════════════════════════════════════════════════════════════
static CVRFusionServerDriver g_driverProvider;

extern "C" __declspec(dllexport)
void CALLBACK ShutdownKinectIR(HWND, HINSTANCE, LPSTR, int) {
    INuiSensor* s = nullptr;
    if (SUCCEEDED(NuiCreateSensorByIndex(0, &s)) && s) {
        s->NuiSetForceInfraredEmitterOff(TRUE);
        s->NuiShutdown();
        s->Release();
    }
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
