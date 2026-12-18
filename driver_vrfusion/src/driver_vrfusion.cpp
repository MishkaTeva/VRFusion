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

// Read and publish distance plus sample time as one snapshot.
static std::mutex g_obstacleSampleMutex;
static float g_nearestObstacleDist = 99.0f;
static uint64_t g_lastObstacleSampleMs = 0;
static std::mutex g_radarStateMutex;
static float g_radarFloorPlane[4] = { 0.0f, 1.0f, 0.0f, 1.0f };
static uint64_t g_lastRadarFloorSampleMs = 0;
static float g_radarHeadPos[3] = { 0.0f, 1.65f, 0.0f };
static float g_radarLHandPos[3] = { -0.3f, 1.1f, 0.0f };
static float g_radarRHandPos[3] = { 0.3f, 1.1f, 0.0f };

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

static std::string g_phoneSenderIp = "192.168.31.6";
static std::atomic<uint64_t> g_lastImuPacketTime{ 0 };
static std::mutex g_phoneIpMutex;

static float g_userIpdMeters = 0.063f;
static int g_viewportIpdShift = 0;
static float g_kinectCenterZ = 0.0f;
static float g_lastHeadZ = 2.0f;

// ── Kinect Camera Stream & Passthrough ──
static std::atomic<int> g_kinectCamMode{ 0 }; // 0: OFF, 1: RGB, 2: DEPTH, 3: IR, 4: PIP
static std::atomic<bool> g_kinectCamPipeActive{ false };
static std::atomic<float> g_kinectAccX{ 0.0f };
static std::atomic<float> g_kinectAccY{ -1.0f };
static std::atomic<float> g_kinectAccZ{ 0.0f };
static std::atomic<float> g_kinectPitch{ 0.0f };
static std::atomic<float> g_kinectRoll{ 0.0f };
static std::vector<uint8_t> g_kinectCamFrame(640 * 480 * 4, 0);
static std::mutex g_kinectCamMutex;
static uint64_t g_kinectCamCounter = 0;
static std::condition_variable g_kinectCamCv;

#pragma pack(push, 1)
struct BinaryIMUPacket {
    char magic[4];           // "KVRI"
    uint16_t version;
    uint16_t reserved;
    uint64_t timestamp_us;
    float qw, qx, qy, qz;
    float gx, gy, gz;
    float ax, ay, az;
    float temperature;
    uint32_t checksum_val;
};
#pragma pack(pop)

// ════════════════════════════════════════════════════════════════════
//  DirectX 11 Headless Stereo Named Pipe Streamer (Zero Windows)
// ════════════════════════════════════════════════════════════════════
class CVRFusionMirrorPresenter {
public:
    static const uint32_t STREAM_WIDTH = 1920;
    static const uint32_t STREAM_HEIGHT = 1080;
    static const uint32_t STREAM_FRAME_BYTES = STREAM_WIDTH * STREAM_HEIGHT * 4;

    CVRFusionMirrorPresenter() = default;
    ~CVRFusionMirrorPresenter() { Stop(); }

    void Start(uint32_t width, uint32_t height) {
        if (m_running.exchange(true)) return;
        m_width = width;
        m_height = height;
        m_frameBuffer.assign(STREAM_FRAME_BYTES, 0);
        m_thread = std::thread(&CVRFusionMirrorPresenter::ThreadProc, this);
        m_pipeThread = std::thread(&CVRFusionMirrorPresenter::PipeThreadProc, this);
        m_mirrorPipeThread = std::thread(&CVRFusionMirrorPresenter::MirrorPipeThreadProc, this);
        m_camPipeThread = std::thread(&CVRFusionMirrorPresenter::KinectCamPipeThreadProc, this);
    }

    void Stop() {
        if (!m_running.exchange(false)) return;
        g_kinectCamPipeActive = false;
        m_presentCv.notify_all();
        m_frameCv.notify_all();
        g_kinectCamCv.notify_all();
        if (m_hPipe != INVALID_HANDLE_VALUE) {
            CancelIoEx(m_hPipe, nullptr);
            DisconnectNamedPipe(m_hPipe);
            CloseHandle(m_hPipe);
            m_hPipe = INVALID_HANDLE_VALUE;
        }
        if (m_hMirrorPipe != INVALID_HANDLE_VALUE) {
            CancelIoEx(m_hMirrorPipe, nullptr);
            DisconnectNamedPipe(m_hMirrorPipe);
            CloseHandle(m_hMirrorPipe);
            m_hMirrorPipe = INVALID_HANDLE_VALUE;
        }
        if (m_hCamPipe != INVALID_HANDLE_VALUE) {
            CancelIoEx(m_hCamPipe, nullptr);
            DisconnectNamedPipe(m_hCamPipe);
            CloseHandle(m_hCamPipe);
            m_hCamPipe = INVALID_HANDLE_VALUE;
        }
        if (m_thread.joinable()) {
            m_thread.join();
        }
        if (m_pipeThread.joinable()) {
            m_pipeThread.join();
        }
        if (m_mirrorPipeThread.joinable()) {
            m_mirrorPipeThread.join();
        }
        if (m_camPipeThread.joinable()) {
            m_camPipeThread.join();
        }
    }

    void PresentTexture(SharedTextureHandle_t handle) {
        if (!m_running || !handle) return;
        {
            std::lock_guard<std::mutex> lk(m_presentMutex);
            m_pendingHandle = handle;
        }
        m_presentCv.notify_one();
    }

private:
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
            m_running = false;
            return;
        }

        CreateStagingTextures();

        SharedTextureHandle_t activeHandle = 0;
        ID3D11Texture2D* pSharedTex = nullptr;

        while (m_running) {
            SharedTextureHandle_t curHandle = 0;
            {
                std::unique_lock<std::mutex> lk(m_presentMutex);
                m_presentCv.wait_for(lk, std::chrono::milliseconds(50), [this]() {
                    return m_pendingHandle != 0 || !m_running;
                });
                if (!m_running) break;
                curHandle = m_pendingHandle;
                m_pendingHandle = 0;
            }

            if (curHandle != 0 && m_pDevice && m_pContext) {
                if (curHandle != activeHandle) {
                    if (pSharedTex) {
                        pSharedTex->Release();
                        pSharedTex = nullptr;
                    }
                    HRESULT openHr = m_pDevice->OpenSharedResource(
                        (HANDLE)curHandle,
                        __uuidof(ID3D11Texture2D),
                        (void**)&pSharedTex
                    );
                    if (SUCCEEDED(openHr) && pSharedTex) {
                        activeHandle = curHandle;
                        D3D11_TEXTURE2D_DESC desc;
                        pSharedTex->GetDesc(&desc);
                        if (desc.Width != m_width || desc.Height != m_height || desc.Format != m_format) {
                            m_width = desc.Width;
                            m_height = desc.Height;
                            m_format = desc.Format;
                            CreateStagingTextures();
                        }
                    }
                }

                if (pSharedTex) {
                    int writeStg = m_stagingIdx;
                    int readStg = 1 - m_stagingIdx;

                    IDXGIKeyedMutex* pKeyed = nullptr;
                    if (SUCCEEDED(pSharedTex->QueryInterface(__uuidof(IDXGIKeyedMutex), (void**)&pKeyed)) && pKeyed) {
                        if (pKeyed->AcquireSync(0, 10) == S_OK) {
                            if (m_pStagingTex[writeStg]) m_pContext->CopyResource(m_pStagingTex[writeStg], pSharedTex);
                            pKeyed->ReleaseSync(0);
                        }
                        pKeyed->Release();
                    } else {
                        if (m_pStagingTex[writeStg]) m_pContext->CopyResource(m_pStagingTex[writeStg], pSharedTex);
                    }

                    // Map previous frame's staging texture (already completed on GPU = 0ms wait)
                    if (m_pStagingTex[readStg]) {
                        D3D11_MAPPED_SUBRESOURCE mapped = {};
                        if (SUCCEEDED(m_pContext->Map(m_pStagingTex[readStg], 0, D3D11_MAP_READ, 0, &mapped))) {
                            const uint8_t* pSrc = (const uint8_t*)mapped.pData;
                            uint32_t copyW = (m_width < STREAM_WIDTH) ? m_width : STREAM_WIDTH;
                            uint32_t copyH = (m_height < STREAM_HEIGHT) ? m_height : STREAM_HEIGHT;
                            uint32_t dstPitch = STREAM_WIDTH * 4;
                            uint32_t copyPitch = copyW * 4;

                            {
                                std::lock_guard<std::mutex> lk(m_frameMutex);
                                if (m_frameBuffer.size() != STREAM_FRAME_BYTES) {
                                    m_frameBuffer.assign(STREAM_FRAME_BYTES, 0);
                                }

                                int camMode = g_kinectCamMode.load();

                                if (camMode >= 1 && camMode <= 3) {
                                    // Full-Screen Stereo Passthrough: 640x480 camera feed scaled to both eyes (960x720 centered in 960x1080)
                                    memset(m_frameBuffer.data(), 0, STREAM_FRAME_BYTES);
                                    {
                                        std::lock_guard<std::mutex> camLk(g_kinectCamMutex);
                                        m_camCopyBuf.assign(g_kinectCamFrame.begin(), g_kinectCamFrame.end());
                                    }
                                    if (m_camCopyBuf.size() == 640 * 480 * 4) {
                                        const uint8_t* pCam = m_camCopyBuf.data();
                                        for (int y = 0; y < 720; y++) {
                                            int srcY = (y * 480) / 720;
                                            const uint8_t* pSrcLine = pCam + srcY * (640 * 4);
                                            uint8_t* pDstL = m_frameBuffer.data() + (y + 180) * dstPitch;
                                            uint8_t* pDstR = pDstL + (960 * 4);
                                            for (int x = 0; x < 960; x++) {
                                                int srcX = (x * 640) / 960;
                                                const uint8_t* px = pSrcLine + srcX * 4;
                                                // Left Eye
                                                pDstL[x * 4 + 0] = px[0];
                                                pDstL[x * 4 + 1] = px[1];
                                                pDstL[x * 4 + 2] = px[2];
                                                pDstL[x * 4 + 3] = 255;
                                                // Right Eye
                                                pDstR[x * 4 + 0] = px[0];
                                                pDstR[x * 4 + 1] = px[1];
                                                pDstR[x * 4 + 2] = px[2];
                                                pDstR[x * 4 + 3] = 255;
                                            }
                                        }
                                    }
                                } else {
                                    // SteamVR Rendering with physical IPD eye separation and pure OLED black margins
                                    int shift = g_viewportIpdShift;
                                    if (shift < -120) shift = -120;
                                    if (shift > 120) shift = 120;

                                    if (shift == 0) {
                                        if (mapped.RowPitch == dstPitch && copyH == STREAM_HEIGHT && copyW == STREAM_WIDTH) {
                                            memcpy(m_frameBuffer.data(), pSrc, STREAM_FRAME_BYTES);
                                        } else {
                                            for (uint32_t y = 0; y < copyH; y++) {
                                                memcpy(m_frameBuffer.data() + y * dstPitch, pSrc + y * mapped.RowPitch, copyPitch);
                                            }
                                        }
                                    } else {
                                        memset(m_frameBuffer.data(), 0, STREAM_FRAME_BYTES);
                                        uint32_t halfW = STREAM_WIDTH / 2; // 960
                                        for (uint32_t y = 0; y < copyH; y++) {
                                            const uint8_t* srcRow = pSrc + y * mapped.RowPitch;
                                            uint8_t* dstRow = m_frameBuffer.data() + y * dstPitch;

                                            // Left Eye: shift outward by -shift
                                            int dstLeftX = -shift;
                                            int srcLeftX = 0;
                                            int copyLeftW = (int)halfW;
                                            if (dstLeftX < 0) {
                                                srcLeftX = -dstLeftX;
                                                copyLeftW += dstLeftX;
                                                dstLeftX = 0;
                                            }
                                            if (dstLeftX + copyLeftW > (int)halfW) {
                                                copyLeftW = (int)halfW - dstLeftX;
                                            }
                                            if (copyLeftW > 0) {
                                                memcpy(dstRow + dstLeftX * 4, srcRow + srcLeftX * 4, copyLeftW * 4);
                                            }

                                            // Right Eye: shift outward by +shift
                                            int dstRightX = (int)halfW + shift;
                                            int srcRightX = (int)halfW;
                                            int copyRightW = (int)halfW;
                                            if (dstRightX < (int)halfW) {
                                                srcRightX += ((int)halfW - dstRightX);
                                                copyRightW -= ((int)halfW - dstRightX);
                                                dstRightX = (int)halfW;
                                            }
                                            if (dstRightX + copyRightW > (int)STREAM_WIDTH) {
                                                copyRightW = (int)STREAM_WIDTH - dstRightX;
                                            }
                                            if (copyRightW > 0) {
                                                memcpy(dstRow + dstRightX * 4, srcRow + srcRightX * 4, copyRightW * 4);
                                            }
                                        }
                                    }

                                    // Mode 4: Picture-in-Picture (PIP) camera preview in bottom corner of each eye
                                    if (camMode == 4) {
                                        {
                                            std::lock_guard<std::mutex> camLk(g_kinectCamMutex);
                                            m_camCopyBuf.assign(g_kinectCamFrame.begin(), g_kinectCamFrame.end());
                                        }
                                        if (m_camCopyBuf.size() == 640 * 480 * 4) {
                                            const uint8_t* pCam = m_camCopyBuf.data();
                                            int pipW = 320;
                                            int pipH = 240;
                                            int pipY0 = 780;
                                            for (int py = 0; py < pipH; py++) {
                                                int srcY = (py * 480) / pipH;
                                                const uint8_t* pSrcLine = pCam + srcY * (640 * 4);
                                                uint8_t* pDstL = m_frameBuffer.data() + (pipY0 + py) * dstPitch + (320 * 4);
                                                uint8_t* pDstR = m_frameBuffer.data() + (pipY0 + py) * dstPitch + ((960 + 320) * 4);
                                                for (int px = 0; px < pipW; px++) {
                                                    bool border = (py < 2 || py >= pipH - 2 || px < 2 || px >= pipW - 2);
                                                    if (border) {
                                                        pDstL[px * 4 + 0] = 0;   pDstL[px * 4 + 1] = 242; pDstL[px * 4 + 2] = 254; pDstL[px * 4 + 3] = 255;
                                                        pDstR[px * 4 + 0] = 0;   pDstR[px * 4 + 1] = 242; pDstR[px * 4 + 2] = 254; pDstR[px * 4 + 3] = 255;
                                                    } else {
                                                        int srcX = (px * 640) / pipW;
                                                        const uint8_t* pixel = pSrcLine + srcX * 4;
                                                        memcpy(pDstL + px * 4, pixel, 4);
                                                        memcpy(pDstR + px * 4, pixel, 4);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                m_hasNewFrame = true;
                                m_frameCounter++;
                            }
                            m_pContext->Unmap(m_pStagingTex[readStg], 0);
                            m_frameCv.notify_all();
                        }
                    }

                    m_stagingIdx = readStg;
                }
            }
        }

        if (pSharedTex) { pSharedTex->Release(); pSharedTex = nullptr; }
        for (int i = 0; i < 2; i++) {
            if (m_pStagingTex[i]) { m_pStagingTex[i]->Release(); m_pStagingTex[i] = nullptr; }
        }
        if (m_pContext) { m_pContext->Release(); m_pContext = nullptr; }
        if (m_pDevice) { m_pDevice->Release(); m_pDevice = nullptr; }
    }

    void CreateStagingTextures() {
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

    void PipeThreadProc() {
        while (m_running) {
            if (m_hPipe == INVALID_HANDLE_VALUE) {
                m_hPipe = CreateNamedPipeA(
                    "\\\\.\\pipe\\vrfusion_stream",
                    PIPE_ACCESS_OUTBOUND,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    1,
                    16 * 1024 * 1024,
                    4096,
                    0,
                    nullptr
                );
            }

            if (m_hPipe == INVALID_HANDLE_VALUE) {
                Sleep(200);
                continue;
            }

            BOOL connected = ConnectNamedPipe(m_hPipe, nullptr) ? TRUE : (GetLastError() == ERROR_PIPE_CONNECTED);
            if (!connected) {
                Sleep(100);
                continue;
            }

            m_pipeConnected = true;
            std::vector<uint8_t> sendBuf(STREAM_FRAME_BYTES);
            uint64_t lastSentCounter = 0;

            while (m_running && m_pipeConnected) {
                {
                    std::unique_lock<std::mutex> lk(m_frameMutex);
                    m_frameCv.wait_for(lk, std::chrono::milliseconds(25), [this, lastSentCounter]() {
                        return m_frameCounter != lastSentCounter || !m_running;
                    });
                    if (!m_running) break;
                    if (m_frameCounter == lastSentCounter) continue;

                    lastSentCounter = m_frameCounter;
                    if (m_frameBuffer.size() == STREAM_FRAME_BYTES) {
                        memcpy(sendBuf.data(), m_frameBuffer.data(), STREAM_FRAME_BYTES);
                    }
                }

                if (!sendBuf.empty()) {
                    DWORD written = 0;
                    BOOL ok = WriteFile(m_hPipe, sendBuf.data(), (DWORD)sendBuf.size(), &written, nullptr);
                    if (!ok) {
                        m_pipeConnected = false;
                        DisconnectNamedPipe(m_hPipe);
                        break;
                    }
                }
            }
        }

        if (m_hPipe != INVALID_HANDLE_VALUE) {
            DisconnectNamedPipe(m_hPipe);
            CloseHandle(m_hPipe);
            m_hPipe = INVALID_HANDLE_VALUE;
        }
    }

    void MirrorPipeThreadProc() {
        while (m_running) {
            if (m_hMirrorPipe == INVALID_HANDLE_VALUE) {
                m_hMirrorPipe = CreateNamedPipeA(
                    "\\\\.\\pipe\\vrfusion_mirror",
                    PIPE_ACCESS_OUTBOUND,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    1,
                    16 * 1024 * 1024,
                    4096,
                    0,
                    nullptr
                );
            }

            if (m_hMirrorPipe == INVALID_HANDLE_VALUE) {
                Sleep(500);
                continue;
            }

            BOOL connected = ConnectNamedPipe(m_hMirrorPipe, nullptr) ? TRUE : (GetLastError() == ERROR_PIPE_CONNECTED);
            if (!connected) {
                Sleep(200);
                continue;
            }

            std::vector<uint8_t> sendBuf;
            uint64_t lastMirrorCounter = 0;

            while (m_running) {
                {
                    std::unique_lock<std::mutex> lk(m_frameMutex);
                    m_frameCv.wait_for(lk, std::chrono::milliseconds(25), [this, lastMirrorCounter]() {
                        return m_frameCounter != lastMirrorCounter || !m_running;
                    });
                    if (!m_running) break;
                    if (m_frameCounter == lastMirrorCounter) continue;

                    lastMirrorCounter = m_frameCounter;
                    sendBuf = m_frameBuffer;
                }

                if (!sendBuf.empty()) {
                    DWORD written = 0;
                    BOOL ok = WriteFile(m_hMirrorPipe, sendBuf.data(), (DWORD)sendBuf.size(), &written, nullptr);
                    if (!ok) {
                        DisconnectNamedPipe(m_hMirrorPipe);
                        break;
                    }
                }
            }
        }

        if (m_hMirrorPipe != INVALID_HANDLE_VALUE) {
            DisconnectNamedPipe(m_hMirrorPipe);
            CloseHandle(m_hMirrorPipe);
            m_hMirrorPipe = INVALID_HANDLE_VALUE;
        }
    }

    void KinectCamPipeThreadProc() {
        while (m_running) {
            if (m_hCamPipe == INVALID_HANDLE_VALUE) {
                m_hCamPipe = CreateNamedPipeA(
                    "\\\\.\\pipe\\vrfusion_kinect_cam",
                    PIPE_ACCESS_OUTBOUND,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    1,
                    4 * 1024 * 1024,
                    4096,
                    0,
                    nullptr
                );
            }
            if (m_hCamPipe == INVALID_HANDLE_VALUE) {
                Sleep(500);
                continue;
            }
            BOOL connected = ConnectNamedPipe(m_hCamPipe, nullptr) ? TRUE : (GetLastError() == ERROR_PIPE_CONNECTED);
            if (!connected) {
                Sleep(200);
                continue;
            }

            g_kinectCamPipeActive.store(true);
            std::vector<uint8_t> sendBuf;
            uint64_t lastCounter = 0;
            while (m_running) {
                {
                    std::unique_lock<std::mutex> lk(g_kinectCamMutex);
                    g_kinectCamCv.wait_for(lk, std::chrono::milliseconds(40), [this, lastCounter]() {
                        return g_kinectCamCounter != lastCounter || !m_running;
                    });
                    if (!m_running) break;
                    if (g_kinectCamCounter == lastCounter) continue;
                    lastCounter = g_kinectCamCounter;
                    sendBuf = g_kinectCamFrame;
                }
                if (!sendBuf.empty()) {
                    DWORD written = 0;
                    BOOL ok = WriteFile(m_hCamPipe, sendBuf.data(), (DWORD)sendBuf.size(), &written, nullptr);
                    if (!ok) {
                        g_kinectCamPipeActive.store(false);
                        DisconnectNamedPipe(m_hCamPipe);
                        break;
                    }
                }
            }
            g_kinectCamPipeActive.store(false);
        }
        if (m_hCamPipe != INVALID_HANDLE_VALUE) {
            DisconnectNamedPipe(m_hCamPipe);
            CloseHandle(m_hCamPipe);
            m_hCamPipe = INVALID_HANDLE_VALUE;
        }
    }

    std::atomic<bool> m_running{false};
    std::thread m_thread;
    std::thread m_pipeThread;
    std::thread m_mirrorPipeThread;
    std::thread m_camPipeThread;
    std::mutex m_presentMutex;
    std::condition_variable m_presentCv;
    SharedTextureHandle_t m_pendingHandle = 0;

    uint32_t m_width = 1920;
    uint32_t m_height = 1080;
    DXGI_FORMAT m_format = DXGI_FORMAT_R8G8B8A8_UNORM;

    ID3D11Device* m_pDevice = nullptr;
    ID3D11DeviceContext* m_pContext = nullptr;
    ID3D11Texture2D* m_pStagingTex[2] = { nullptr, nullptr };
    int m_stagingIdx = 0;

    HANDLE m_hPipe = INVALID_HANDLE_VALUE;
    HANDLE m_hMirrorPipe = INVALID_HANDLE_VALUE;
    HANDLE m_hCamPipe = INVALID_HANDLE_VALUE;
    std::atomic<bool> m_pipeConnected{false};
    std::mutex m_frameMutex;
    std::condition_variable m_frameCv;
    bool m_hasNewFrame = false;
    uint64_t m_frameCounter = 0;
    std::vector<uint8_t> m_frameBuffer;
    std::vector<uint8_t> m_camCopyBuf;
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
        initialized = true;
    }

    void OnKinectSample(float x, float y, float z, const vr::HmdQuaternion_t& q, bool isInferred, bool tracked, float maxVel) {
        if (!tracked) {
            initialized = false;
            vel[0] = vel[1] = vel[2] = 0.0f;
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
            if (isInferred) {
                // Inferred joints must not extrapolate using a past tracked sample.
                ZeroVelocity();
            } else {
                if (vMag > maxVel) rx = ry = rz = 0.0f;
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
            avgDt = avgDt * 0.8f + dt * 0.2f;
        }
    }

    void ZeroVelocity() {
        vel[0] = vel[1] = vel[2] = 0.0f;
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
        float denom = 2.0f * (avgDt > 0.005f ? avgDt : 0.0333f);
        float qt = 0.5f + elapsed / denom;
        if (qt < 0.0f) qt = 0.0f;
        if (qt > 1.0f) qt = 1.0f;
        pose.qRotation = SlerpQuat(prevQuat, currQuat, qt);
    }
};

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
        props->SetBoolProperty  (m_container, Prop_IsOnDesktop_Bool,           false);
        props->SetBoolProperty  (m_container, Prop_HasVirtualDisplayComponent_Bool, true);
        props->SetBoolProperty  (m_container, Prop_DisplayDebugMode_Bool,      false);
        props->SetBoolProperty  (m_container, Prop_ContainsProximitySensor_Bool, true);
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

        m_userPresent = true;
        m_inStandby = false;
        m_lastHeadMovement = std::chrono::steady_clock::now();
        if (auto vrinput = VRDriverInput()) {
            vrinput->CreateBooleanComponent(m_container, "/input/proximity/click", &m_hProximity);
            vrinput->UpdateBooleanComponent(m_hProximity, true, 0.0);
        }

        m_activated = true;
        m_lastVsyncTime = std::chrono::steady_clock::now();
        m_mirrorPresenter.Start(1920, 1080);
        return VRInitError_None;
    }

    void Deactivate() override {
        m_mirrorPresenter.Stop();
        m_activated = false;
        m_deviceId = k_unTrackedDeviceIndexInvalid;
    }

    void EnterStandby() override {
        m_inStandby = true;
    }
    void LeaveStandby() {
        m_inStandby = false;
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
        DriverPose_t pose{};
        pose.poseIsValid = true;
        pose.result = TrackingResult_Running_OK;
        pose.deviceIsConnected = true;

        float halfYaw = g_hmdYawCorrectionRad.load() * 0.5f;
        float wc = std::cos(halfYaw), ws = std::sin(halfYaw);
        pose.qWorldFromDriverRotation = { wc, 0.0, ws, 0.0 };
        pose.qDriverFromHeadRotation  = { 1, 0, 0, 0 };
        pose.poseTimeOffset = 0.0;
        pose.shouldApplyHeadModel = false;
        pose.willDriftInYaw = false;

        std::lock_guard<std::mutex> lk(m_mutex);
        pose.qRotation = { m_qw, m_qx, m_qy, m_qz };
        float neckOff = g_neckOffsetMeters.load();
        if (neckOff > 0.001f) {
            // Rotate local eye offset (0, +0.03, -neckOff) by effective world quaternion (qWorld * qRaw)
            float eqw = wc * m_qw - ws * m_qy;
            float eqx = wc * m_qx + ws * m_qz;
            float eqy = wc * m_qy + ws * m_qw;
            float eqz = wc * m_qz - ws * m_qx;
            float vx = 0.0f, vy = 0.03f, vz = -neckOff;
            float tx = 2.0f * (eqy * vz - eqz * vy);
            float ty = 2.0f * (eqz * vx - eqx * vz);
            float tz = 2.0f * (eqx * vy - eqy * vx);
            pose.vecPosition[0] = m_px + vx + eqw * tx + (eqy * tz - eqz * ty);
            pose.vecPosition[1] = m_py + vy + eqw * ty + (eqz * tx - eqx * tz);
            pose.vecPosition[2] = m_pz + vz + eqw * tz + (eqx * ty - eqy * tx);
        } else {
            pose.vecPosition[0] = m_px;
            pose.vecPosition[1] = m_py;
            pose.vecPosition[2] = m_pz;
        }
        pose.vecAngularVelocity[0] = m_gx;
        pose.vecAngularVelocity[1] = m_gy;
        pose.vecAngularVelocity[2] = m_gz;
        return pose;
    }

    vr::HmdQuaternion_t GetRawRotation(float* outGyroMag = nullptr) {
        float halfYaw = g_hmdYawCorrectionRad.load() * 0.5f;
        float wc = std::cos(halfYaw), ws = std::sin(halfYaw);
        std::lock_guard<std::mutex> lk(m_mutex);
        if (outGyroMag) {
            *outGyroMag = std::sqrt(m_gx * m_gx + m_gy * m_gy + m_gz * m_gz);
        }
        return {
            (double)(wc * m_qw - ws * m_qy),
            (double)(wc * m_qx + ws * m_qz),
            (double)(wc * m_qy + ws * m_qw),
            (double)(wc * m_qz - ws * m_qx)
        };
    }

    void UpdateOrientation(float qw, float qx, float qy, float qz, float gx = 0.0f, float gy = 0.0f, float gz = 0.0f) {
        auto now = std::chrono::steady_clock::now();
        bool presenceChanged = false;
        bool newPresence = true;
        {
            std::lock_guard<std::mutex> lk(m_mutex);
            float gyroMag = std::abs(gx) + std::abs(gy) + std::abs(gz);
            float d = std::abs(m_qw - qw) + std::abs(m_qx - qx) + std::abs(m_qy - qy) + std::abs(m_qz - qz);
            if (d > 0.001f || gyroMag > 0.02f) {
                m_lastHeadMovement = now;
                if (!m_userPresent) {
                    m_userPresent = true;
                    presenceChanged = true;
                    newPresence = true;
                }
            } else {
                auto idleSec = std::chrono::duration_cast<std::chrono::seconds>(now - m_lastHeadMovement).count();
                if (m_userPresent && idleSec >= 20) {
                    m_userPresent = false;
                    presenceChanged = true;
                    newPresence = false;
                }
            }
            m_qw = qw;
            m_qx = qx;
            m_qy = qy;
            m_qz = qz;
            m_gx = gx;
            m_gy = gy;
            m_gz = gz;
        }
        if (presenceChanged && m_hProximity != k_ulInvalidInputComponentHandle) {
            if (auto vrinput = VRDriverInput()) {
                vrinput->UpdateBooleanComponent(m_hProximity, newPresence, 0.0);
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
        if (m_container != k_ulInvalidPropertyContainer) {
            VRProperties()->SetFloatProperty(m_container, Prop_UserIpdMeters_Float, ipd);
        }
    }

    void SetBattery(float pct01, bool charging) {
        if (m_container != k_ulInvalidPropertyContainer) {
            if (pct01 < 0.0f) pct01 = 0.0f;
            if (pct01 > 1.0f) pct01 = 1.0f;
            VRProperties()->SetFloatProperty(m_container, Prop_DeviceBatteryPercentage_Float, pct01);
            VRProperties()->SetBoolProperty(m_container, Prop_DeviceIsCharging_Bool, charging);
        }
    }

    // ── IVRDisplayComponent ──────────────────────────────────────────
    void GetWindowBounds(int32_t* px, int32_t* py, uint32_t* pw, uint32_t* ph) override {
        *px = 0; *py = 0; *pw = 1920; *ph = 1080;
    }

    bool IsDisplayOnDesktop() override { return false; }
    bool IsDisplayRealDisplay() override { return false; }

    void GetRecommendedRenderTargetSize(uint32_t* pw, uint32_t* ph) override {
        *pw = 1080; *ph = 1080;
    }

    void GetEyeOutputViewport(EVREye eye, uint32_t* px, uint32_t* py, uint32_t* pw, uint32_t* ph) override {
        *py = 0; *ph = 1080;
        *pw = 960;
        *px = (eye == Eye_Left) ? 0 : 960;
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
    void Present(const PresentInfo_t *pPresentInfo, uint32_t unPresentInfoSize) override {
        if (pPresentInfo && pPresentInfo->backbufferTextureHandle) {
            m_lastFrameId = pPresentInfo->nFrameId;
            m_backbuffer = pPresentInfo->backbufferTextureHandle;
            m_mirrorPresenter.PresentTexture(m_backbuffer);
        }
    }

    void WaitForPresent() override {
        // Locked 120 Hz (8333us) vsync grid with coarse Sleep + sub-ms YieldProcessor
        using namespace std::chrono;
        auto now = steady_clock::now();
        auto target = m_lastVsyncTime + microseconds(8333);
        if (now > target + microseconds(16666)) {
            target = now + microseconds(8333);
        }
        if (target > now) {
            auto diffUs = duration_cast<microseconds>(target - now).count();
            if (diffUs > 2000) {
                Sleep((DWORD)((diffUs - 1500) / 1000));
            }
            while (steady_clock::now() < target) {
                YieldProcessor();
            }
        }
        m_lastVsyncTime = target;
        ++m_vsyncCounter;
    }

    bool GetTimeSinceLastVsync(float *pfSecondsSinceLastVsync, uint64_t *pulFrameCounter) override {
        auto now = std::chrono::steady_clock::now();
        float elapsed = std::chrono::duration<float>(now - m_lastVsyncTime).count();
        float framePeriod = 1.0f / 120.0f;
        if (pfSecondsSinceLastVsync) *pfSecondsSinceLastVsync = fmodf(elapsed, framePeriod);
        if (pulFrameCounter) *pulFrameCounter = m_vsyncCounter.load();
        return true;
    }

private:
    uint32_t m_deviceId = k_unTrackedDeviceIndexInvalid;
    PropertyContainerHandle_t m_container = k_ulInvalidPropertyContainer;
    std::atomic<bool> m_activated{false};
    std::mutex m_mutex;
    float m_qw = 1.0f, m_qx = 0.0f, m_qy = 0.0f, m_qz = 0.0f;
    float m_gx = 0.0f, m_gy = 0.0f, m_gz = 0.0f;
    float m_px = 0.0f, m_py = 1.65f, m_pz = 0.0f;
    uint64_t m_lastFrameId = 0;
    SharedTextureHandle_t m_backbuffer = 0;
    std::atomic<uint64_t> m_vsyncCounter{0};
    std::chrono::steady_clock::time_point m_lastVsyncTime;
    CVRFusionMirrorPresenter m_mirrorPresenter;
    bool m_userPresent = true;
    bool m_inStandby = false;
    std::chrono::steady_clock::time_point m_lastHeadMovement = std::chrono::steady_clock::now();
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
}

//  Controller Device (Left or Right)
// ════════════════════════════════════════════════════════════════════
class CVRFusionController : public ITrackedDeviceServerDriver {
public:
    CVRFusionController(ETrackedControllerRole role) : m_role(role) {}

    EVRInitError Activate(uint32_t id) override {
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
            vrinput->CreateHapticComponent (m_container, "/output/haptic",       &m_haptic);
        }

        m_activated = true;
        return VRInitError_None;
    }

    void Deactivate() override {
        m_activated = false;
        m_deviceId = k_unTrackedDeviceIndexInvalid;
    }

    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*, char*, uint32_t) override {}

    DriverPose_t GetPose() override {
        DriverPose_t pose{};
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
        m_interp.OnKinectSample(x, y, z, q, false, true, 6.0f);
    }

    void UpdatePose(float x, float y, float z, float qw, float qx, float qy, float qz, bool isInferred = false) {
        std::lock_guard<std::mutex> lk(m_mutex);
        vr::HmdQuaternion_t q = { (double)qw, (double)qx, (double)qy, (double)qz };
        m_interp.OnKinectSample(x, y, z, q, isInferred, true, 6.0f);
    }

    void HoldPoseZeroVel() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.ZeroVelocity();
    }

    void UpdateFromXInput(const XINPUT_STATE& state, bool isLeft) {
        if (!m_activated || m_deviceId == k_unTrackedDeviceIndexInvalid) return;
        auto vrinput = VRDriverInput();
        if (!vrinput) return;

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

        if (m_triggerAxis)    vrinput->UpdateScalarComponent(m_triggerAxis, trig, now);
        if (m_trigger)        vrinput->UpdateBooleanComponent(m_trigger, trig > 0.5f, now);
        if (m_triggerTouch)   vrinput->UpdateBooleanComponent(m_triggerTouch, trig > 0.1f, now);
        if (m_grip)           vrinput->UpdateBooleanComponent(m_grip, grip, now);
        if (m_gripTouch)      vrinput->UpdateBooleanComponent(m_gripTouch, grip, now);
        if (m_gripValue)      vrinput->UpdateScalarComponent(m_gripValue, grip ? 1.0f : 0.0f, now);
        if (m_gripForce)      vrinput->UpdateScalarComponent(m_gripForce, grip ? 1.0f : 0.0f, now);
        if (m_joyX)           vrinput->UpdateScalarComponent(m_joyX, sx, now);
        if (m_joyY)           vrinput->UpdateScalarComponent(m_joyY, sy, now);
        if (m_joyClick)       vrinput->UpdateBooleanComponent(m_joyClick, joyClick, now);
        if (m_joyTouch)       vrinput->UpdateBooleanComponent(m_joyTouch, joyTouch, now);
        if (m_joyLegacyX)     vrinput->UpdateScalarComponent(m_joyLegacyX, sx, now);
        if (m_joyLegacyY)     vrinput->UpdateScalarComponent(m_joyLegacyY, sy, now);
        if (m_joyLegacyClick) vrinput->UpdateBooleanComponent(m_joyLegacyClick, joyClick, now);
        if (m_joyLegacyTouch) vrinput->UpdateBooleanComponent(m_joyLegacyTouch, joyTouch, now);
        if (m_btnA)           vrinput->UpdateBooleanComponent(m_btnA, bA, now);
        if (m_btnATouch)      vrinput->UpdateBooleanComponent(m_btnATouch, bA, now);
        if (m_btnB)           vrinput->UpdateBooleanComponent(m_btnB, bB, now);
        if (m_btnBTouch)      vrinput->UpdateBooleanComponent(m_btnBTouch, bB, now);
        if (m_btnX)           vrinput->UpdateBooleanComponent(m_btnX, bA, now);
        if (m_btnXTouch)      vrinput->UpdateBooleanComponent(m_btnXTouch, bA, now);
        if (m_btnY)           vrinput->UpdateBooleanComponent(m_btnY, bB, now);
        if (m_btnYTouch)      vrinput->UpdateBooleanComponent(m_btnYTouch, bB, now);
        if (m_system)         vrinput->UpdateBooleanComponent(m_system, sys, now);
        if (m_systemTouch)    vrinput->UpdateBooleanComponent(m_systemTouch, sys, now);
    }

    bool IsActivated() const { return m_activated; }
    uint32_t GetDeviceId() const { return m_deviceId; }
    PropertyContainerHandle_t GetContainer() const { return m_container; }
    VRInputComponentHandle_t GetHapticHandle() const { return m_haptic; }

private:
    ETrackedControllerRole m_role;
    uint32_t m_deviceId = k_unTrackedDeviceIndexInvalid;
    PropertyContainerHandle_t m_container = k_ulInvalidPropertyContainer;
    std::atomic<bool> m_activated{false};
    std::mutex m_mutex;
    PoseInterpolator m_interp;
    VRInputComponentHandle_t m_trigger = 0, m_triggerTouch = 0, m_grip = 0, m_gripTouch = 0;
    VRInputComponentHandle_t m_btnA = 0, m_btnATouch = 0, m_btnB = 0, m_btnBTouch = 0, m_system = 0, m_systemTouch = 0;
    VRInputComponentHandle_t m_btnX = 0, m_btnXTouch = 0, m_btnY = 0, m_btnYTouch = 0;
    VRInputComponentHandle_t m_joyClick = 0, m_joyTouch = 0, m_joyLegacyClick = 0, m_joyLegacyTouch = 0;
    VRInputComponentHandle_t m_triggerAxis = 0, m_gripValue = 0, m_gripForce = 0, m_joyX = 0, m_joyY = 0, m_joyLegacyX = 0, m_joyLegacyY = 0;
    VRInputComponentHandle_t m_haptic = 0;
};

// ════════════════════════════════════════════════════════════════════
//  Full Body Tracker Device (Waist, Feet, Knees)
// ════════════════════════════════════════════════════════════════════
class CVRFusionTracker : public ITrackedDeviceServerDriver {
public:
    CVRFusionTracker(const std::string& serial, const std::string& roleStr)
        : m_serial(serial), m_roleStr(roleStr) {}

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
    }

    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*, char*, uint32_t) override {}

    DriverPose_t GetPose() override {
        DriverPose_t pose{};
        pose.poseIsValid = m_tracked;
        pose.result = m_tracked ? TrackingResult_Running_OK : TrackingResult_Uninitialized;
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

    void UpdatePosition(float x, float y, float z, bool tracked) {
        std::lock_guard<std::mutex> lk(m_mutex);
        vr::HmdQuaternion_t q = m_interp.currQuat;
        m_interp.OnKinectSample(x, y, z, q, false, tracked, 4.5f);
        m_tracked = tracked;
    }

    void SetTracked(bool tracked) {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_tracked = tracked;
        if (!tracked) m_interp.ZeroVelocity();
    }

    void HoldPoseZeroVel() {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.ZeroVelocity();
    }

    void UpdatePose(float x, float y, float z, const vr::HmdQuaternion_t& qTarget, bool tracked, bool isInferred = false) {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_interp.OnKinectSample(x, y, z, qTarget, isInferred, tracked, 4.5f);
        m_tracked = tracked;
    }

    bool IsActivated() const { return m_activated; }
    uint32_t GetDeviceId() const { return m_deviceId; }

private:
    std::string m_serial;
    std::string m_roleStr;
    uint32_t m_deviceId = k_unTrackedDeviceIndexInvalid;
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
    uint32_t GetDeviceId() const { return m_deviceId; }

private:
    uint32_t m_deviceId = k_unTrackedDeviceIndexInvalid;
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
static INuiSensor*        g_kinectSensor = nullptr;
static std::atomic<long>  g_kinectTiltAngle{0};
static std::atomic<long>  g_targetTiltAngle{-999};
static std::atomic<bool>  g_kinectSeated{false};
static std::atomic<bool>  g_pendingSeatedChange{false};
static std::atomic<float> g_kinectHeightOffset{0.0f};
static std::atomic<bool>  g_kinectAutoTilt{true};
static std::atomic<bool>  g_kinectMotorLocked{false};
static std::mutex         g_kinectSensorMutex;
static HANDLE             g_hKinectSkelEvent = nullptr;

// ════════════════════════════════════════════════════════════════════
//  UDP receiver thread — phone → PC (Port 9550)
// ════════════════════════════════════════════════════════════════════
static void UdpReceiverThread() {
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);

    SOCKET sock = socket(AF_INET, SOCK_DGRAM, 0);
    int optval = 1;
    setsockopt(sock, SOL_SOCKET, SO_REUSEADDR, (char*)&optval, sizeof(optval));

    sockaddr_in addr{};
    addr.sin_family      = AF_INET;
    addr.sin_addr.s_addr = INADDR_ANY;
    addr.sin_port        = htons(IMU_PORT);
    bind(sock, (sockaddr*)&addr, sizeof(addr));

    DWORD timeout = 200;
    setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, (char*)&timeout, sizeof(timeout));

    char buf[256];
    sockaddr_in fromAddr{};
    int fromLen = sizeof(fromAddr);
    while (g_running) {
        fromLen = sizeof(fromAddr);
        int r = recvfrom(sock, buf, sizeof(buf), 0, (sockaddr*)&fromAddr, &fromLen);
        if (r >= sizeof(BinaryIMUPacket)) {
            auto* pkt = reinterpret_cast<BinaryIMUPacket*>(buf);
            if (memcmp(pkt->magic, "KVRI", 4) == 0 && g_hmd) {
                char ipStr[64] = {0};
                inet_ntop(AF_INET, &fromAddr.sin_addr, ipStr, sizeof(ipStr));
                if (ipStr[0] != '\0') {
                    std::lock_guard<std::mutex> lock(g_phoneIpMutex);
                    g_phoneSenderIp = ipStr;
                }
                g_lastImuPacketTime = GetTickCount64();
                if ((pkt->reserved & 1) != 0) {
                    g_hmdYawCorrectionRad.store(0.0f);
                }

                // Phone sends OpenVR-standard quaternion (X=right, Y=up, -Z=fwd) and angular velocity:
                g_hmd->UpdateOrientation(pkt->qw, pkt->qx, pkt->qy, pkt->qz, pkt->gx, pkt->gy, pkt->gz);
                if (g_hmd->IsActivated()) {
                    VRServerDriverHost()->TrackedDevicePoseUpdated(g_hmd->GetDeviceId(), g_hmd->GetPose(), sizeof(DriverPose_t));
                }

                // Calculate Euler angles for telemetry
                float qw = pkt->qw, qx = pkt->qx, qy = pkt->qy, qz = pkt->qz;
                float sqw = qw * qw, sqx = qx * qx, sqy = qy * qy, sqz = qz * qz;
                float unit = sqx + sqy + sqz + sqw;
                float test = qx * qy + qz * qw;
                float y, p, r;
                if (test > 0.499f * unit) {
                    y = 2.0f * atan2(qx, qw);
                    p = 3.14159265f / 2.0f;
                    r = 0.0f;
                } else if (test < -0.499f * unit) {
                    y = -2.0f * atan2(qx, qw);
                    p = -3.14159265f / 2.0f;
                    r = 0.0f;
                } else {
                    y = atan2(2.0f * qy * qw - 2.0f * qx * qz, sqx - sqy - sqz + sqw);
                    p = asin(2.0f * test / unit);
                    r = atan2(2.0f * qx * qw - 2.0f * qy * qz, -sqx + sqy - sqz + sqw);
                }
                g_telemYaw = y * (180.0f / 3.14159265f);
                g_telemPitch = p * (180.0f / 3.14159265f);
                g_telemRoll = r * (180.0f / 3.14159265f);
            }
        }
    }

    closesocket(sock);
    WSACleanup();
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
        long target = g_targetTiltAngle.load();
        long current = g_kinectTiltAngle.load();

        if (target != -999 && !g_kinectMotorLocked.load()) {
            if (target < -27L) target = -27L;
            if (target > 27L) target = 27L;

            if (target != current) {
                // Direct smooth motion to target angle in one single sweep
                SafeSetElevation(sensor, target);
                g_kinectTiltAngle.store(target);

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
            g_targetTiltAngle.store(-999);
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

    {
        std::lock_guard<std::mutex> lk(g_kinectSensorMutex);
        g_kinectSensor = sensor;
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

    if (nuiFlags & NUI_INITIALIZE_FLAG_USES_COLOR) {
        sensor->NuiImageStreamOpen(NUI_IMAGE_TYPE_COLOR, NUI_IMAGE_RESOLUTION_640x480, 0, 2, hColorEvent, &hColorStream);
    }
    if (nuiFlags & NUI_INITIALIZE_FLAG_USES_DEPTH_AND_PLAYER_INDEX) {
        sensor->NuiImageStreamOpen(NUI_IMAGE_TYPE_DEPTH_AND_PLAYER_INDEX, NUI_IMAGE_RESOLUTION_320x240, 0, 2, hDepthEvent, &hDepthStream);
    }

    int tiltUpFrames = 0;
    int tiltDownFrames = 0;
    int lostFrames = 0;

    SOCKET radarSock = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    sockaddr_in radarDest{};
    radarDest.sin_family = AF_INET;
    radarDest.sin_port = htons(RADAR_UDP_PORT);
    inet_pton(AF_INET, "127.0.0.1", &radarDest.sin_addr);
    uint32_t radarSeq = 0;
    auto lastRadarSend = std::chrono::steady_clock::now();

    while (g_running) {
        // Safe single-threaded hardware settings update between frames
        if (g_pendingSeatedChange.exchange(false)) {
            DWORD flags = g_kinectSeated ? NUI_SKELETON_TRACKING_FLAG_ENABLE_SEATED_SUPPORT : 0;
            SafeEnableSkeleton(sensor, g_hKinectSkelEvent, flags);
        }

        static float s_lastFloorPlane[4] = { 0.0f, 1.0f, 0.0f, 1.0f };
        static bool  s_hasLastFloor = false;

        if (WaitForSingleObject(g_hKinectSkelEvent, 200) == WAIT_OBJECT_0) {
            NUI_SKELETON_FRAME frame{};
            if (SafeGetSkeletonFrame(sensor, 100, &frame)) {
                SafeSmoothSkeleton(sensor, &frame);

                const auto& floor = frame.vFloorClipPlane;
                if (vrfusion::NormalizeKinectFloor(floor.x, floor.y, floor.z, floor.w, s_lastFloorPlane)) {
                    s_hasLastFloor = true;
                    // Kinect estimates its floor even when no person is tracked.
                    std::lock_guard<std::mutex> rlk(g_radarStateMutex);
                    memcpy(g_radarFloorPlane, s_lastFloorPlane, sizeof(g_radarFloorPlane));
                    g_lastRadarFloorSampleMs = GetTickCount64();
                }
                const float* fpActive = s_hasLastFloor ? s_lastFloorPlane : nullptr;
                bool hasFloorPlane = (fpActive != nullptr);
                float fpBcNorm = hasFloorPlane ? std::sqrt(fpActive[1]*fpActive[1] + fpActive[2]*fpActive[2]) : 1.0f;
                if (fpBcNorm < 1e-4f) fpBcNorm = 1.0f;
                float heightOffset = g_kinectHeightOffset.load();

                if (g_baseStation) {
                    float camY = (hasFloorPlane ? fpActive[3] : 1.0f) + heightOffset;
                    float cz = (g_kinectCenterZ > 0.1f) ? g_kinectCenterZ : 2.0f;
                    float pitchRad = g_kinectPitch.load() * 0.01745329f;
                    vr::HmdQuaternion_t camQ = MakeQuatFromAxes(-1.0f, 0.0f, 0.0f, 0.0f, std::cos(pitchRad), -std::sin(pitchRad));
                    g_baseStation->UpdatePose(0.0f, camY, -cz, camQ, true);
                }
                auto floorYOf = [&](const Vector4& pt) -> float {
                    if (hasFloorPlane) {
                        return fpActive[0] * pt.x +
                               fpActive[1] * pt.y +
                               fpActive[2] * pt.z +
                               fpActive[3] + heightOffset;
                    }
                    return pt.y + 1.0f + heightOffset;
                };
                auto zHorizOf = [&](const Vector4& pt) -> float {
                    float zh = hasFloorPlane ? ((-fpActive[2] * pt.y + fpActive[1] * pt.z) / fpBcNorm) : pt.z;
                    return zh - g_kinectCenterZ;
                };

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

                        g_lastHeadZ = head.z;
                        if (g_kinectCenterZ <= 0.1f && head.z > 0.5f) {
                            g_kinectCenterZ = head.z;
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
                            static auto s_lastTiltTime = std::chrono::steady_clock::now();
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

                                    if (desiredAngle != cur) {
                                        g_targetTiltAngle.store(desiredAngle);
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

                        float mx = g_kinectMirror ? -1.0f : 1.0f;

                        // ── 2.1 Back-Facing Auto-Flip (180 deg) & 2.4 Auto Yaw-Drift Fix ──
                        static bool s_isFacingBack = false;
                        static int  s_flipConfirmFrames = 0;

                        float hmdFwdX = 0.0f, hmdFwdY = 0.0f, hmdFwdZ = -1.0f;
                        float hmdGyroMag = 0.0f;
                        if (g_hmd) {
                            vr::HmdQuaternion_t hq = g_hmd->GetRawRotation(&hmdGyroMag);
                            hmdFwdX = (float)(-2.0 * (hq.x * hq.z + hq.w * hq.y));
                            hmdFwdY = (float)(-2.0 * (hq.y * hq.z - hq.w * hq.x));
                            hmdFwdZ = (float)(-(1.0 - 2.0 * (hq.x * hq.x + hq.y * hq.y)));
                        }
                        float hmdXZLen = std::sqrt(hmdFwdX * hmdFwdX + hmdFwdZ * hmdFwdZ);
                        bool hmdHorizValid = (hmdXZLen >= 0.25f);
                        float hmdUnitX = hmdHorizValid ? (hmdFwdX / hmdXZLen) : 0.0f;
                        float hmdUnitZ = hmdHorizValid ? (hmdFwdZ / hmdXZLen) : -1.0f;

                        // Raw Kinect upper-body forward before swap (Up=+Y x Right => (+Rz, -Rx) in OpenVR -Z forward)
                        float rawShRx = (rshoulder.x - lshoulder.x) * mx;
                        float rawShRz = (rshoulder.z - lshoulder.z);
                        float rawBodyFwdX = rawShRz;
                        float rawBodyFwdZ = -rawShRx;
                        if (std::abs(rshoulder.x - lshoulder.x) < 0.20f) {
                            rawBodyFwdX += (rhip.z - lhip.z);
                            rawBodyFwdZ -= (rhip.x - lhip.x) * mx;
                        }
                        float rawBodyLen = std::sqrt(rawBodyFwdX * rawBodyFwdX + rawBodyFwdZ * rawBodyFwdZ);
                        if (rawBodyLen > 1e-4f) {
                            rawBodyFwdX /= rawBodyLen;
                            rawBodyFwdZ /= rawBodyLen;
                        } else {
                            rawBodyFwdX = 0.0f;
                            rawBodyFwdZ = -1.0f;
                        }

                        if (hmdHorizValid &&
                            st_lsh == NUI_SKELETON_POSITION_TRACKED &&
                            st_rsh == NUI_SKELETON_POSITION_TRACKED &&
                            std::abs(rshoulder.x - lshoulder.x) > 0.18f)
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
                        if (g_autoYawDriftFix.load() && !s_isFacingBack &&
                            st_lsh == NUI_SKELETON_POSITION_TRACKED &&
                            st_rsh == NUI_SKELETON_POSITION_TRACKED &&
                            st_head == NUI_SKELETON_POSITION_TRACKED &&
                            std::abs(rshoulder.x - lshoulder.x) > 0.24f &&
                            hmdGyroMag < 0.08f && std::abs(hmdFwdY) < 0.50f && hmdHorizValid)
                        {
                            float bYaw = std::atan2(-rawBodyFwdX, -rawBodyFwdZ);
                            float hYaw = std::atan2(-hmdUnitX, -hmdUnitZ);
                            float yawErr = bYaw - hYaw;
                            while (yawErr >  3.14159265f) yawErr -= 6.28318530f;
                            while (yawErr < -3.14159265f) yawErr += 6.28318530f;
                            if (std::abs(yawErr) < 0.22f) {
                                g_hmdYawCorrectionRad.store(g_hmdYawCorrectionRad.load() + yawErr * 0.004f);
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
                        static float s_validPelvF[3] = { 0.0f, 0.0f, -1.0f };
                        static vr::HmdQuaternion_t s_validWaistQ{ 1.0, 0.0, 0.0, 0.0 };
                        static vr::HmdQuaternion_t s_validChestQ{ 1.0, 0.0, 0.0, 0.0 };

                        // 1. Waist (Pelvis) 3D orientation with hipConf check
                        float hipWidthXZ = std::hypot(rhip.x - lhip.x, rhip.z - lhip.z);
                        float hipConf = (st_lhip == NUI_SKELETON_POSITION_TRACKED &&
                                         st_rhip == NUI_SKELETON_POSITION_TRACKED &&
                                         hipWidthXZ > 0.14f) ? 1.0f : 0.0f;

                        float hipRx = (rhip.x - lhip.x) * mx, hipRy = rhip.y - lhip.y, hipRz = rhip.z - lhip.z;
                        float hipUx = (chest.x - hip.x) * mx, hipUy = chest.y - hip.y, hipUz = chest.z - hip.z;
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
                        float shWidthXZ = std::hypot(rshoulder.x - lshoulder.x, rshoulder.z - lshoulder.z);
                        float chestConf = (st_lsh == NUI_SKELETON_POSITION_TRACKED &&
                                           st_rsh == NUI_SKELETON_POSITION_TRACKED &&
                                           shWidthXZ > 0.20f) ? 1.0f : 0.0f;
                        float shRx = (rshoulder.x - lshoulder.x) * mx, shRy = rshoulder.y - lshoulder.y, shRz = rshoulder.z - lshoulder.z;
                        float shUx = (shCenter.x - chest.x) * mx, shUy = shCenter.y - chest.y, shUz = shCenter.z - chest.z;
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
                            float fx = (ha.x - el.x) * mx, fy = ha.y - el.y, fz = ha.z - el.z;
                            float fl = std::sqrt(fx*fx + fy*fy + fz*fz);
                            if (fl > 1e-4f) { fx /= fl; fy /= fl; fz /= fl; }
                            float wx = (ha.x - wr.x) * mx, wy = ha.y - wr.y, wz = ha.z - wr.z;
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
                            outUx = (sh.x - el.x) * mx; outUy = sh.y - el.y; outUz = sh.z - el.z;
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
                        float lfFx = (lfoot.x - lankle.x) * mx, lfFy = lfoot.y - lankle.y, lfFz = lfoot.z - lankle.z;
                        float lShinUx = (lknee.x - lankle.x) * mx, lShinUy = lknee.y - lankle.y, lShinUz = lknee.z - lankle.z;
                        float lfLen = std::sqrt(lfFx*lfFx + lfFy*lfFy + lfFz*lfFz);
                        bool lfValid = (lfLen > 0.04f) && ((lfFx * pelvFx + lfFy * pelvFy + lfFz * pelvFz) / lfLen > -0.2f);
                        vr::HmdQuaternion_t lfootQuat = lfValid
                            ? quatFromFwdUp(lfFx, lfFy, lfFz, lShinUx * 0.4f, lShinUy * 0.4f + 0.6f, lShinUz * 0.4f)
                            : quatFromFwdUp(pelvFx, pelvFy * 0.3f - 0.15f, pelvFz, lShinUx * 0.4f, lShinUy * 0.4f + 0.6f, lShinUz * 0.4f);

                        float rfFx = (rfoot.x - rankle.x) * mx, rfFy = rfoot.y - rankle.y, rfFz = rfoot.z - rankle.z;
                        float rShinUx = (rknee.x - rankle.x) * mx, rShinUy = rknee.y - rankle.y, rShinUz = rknee.z - rankle.z;
                        float rfLen = std::sqrt(rfFx*rfFx + rfFy*rfFy + rfFz*rfFz);
                        bool rfValid = (rfLen > 0.04f) && ((rfFx * pelvFx + rfFy * pelvFy + rfFz * pelvFz) / rfLen > -0.2f);
                        vr::HmdQuaternion_t rfootQuat = rfValid
                            ? quatFromFwdUp(rfFx, rfFy, rfFz, rShinUx * 0.4f, rShinUy * 0.4f + 0.6f, rShinUz * 0.4f)
                            : quatFromFwdUp(pelvFx, pelvFy * 0.3f - 0.15f, pelvFz, rShinUx * 0.4f, rShinUy * 0.4f + 0.6f, rShinUz * 0.4f);

                        // 6. Left & Right Knees (thigh up + normalized pelvis/shin forward)
                        float lkUx = (lhip.x - lknee.x) * mx, lkUy = lhip.y - lknee.y, lkUz = lhip.z - lknee.z;
                        float lkFx = (lknee.x - lankle.x) * mx * 0.4f + pelvFx * 0.7f;
                        float lkFy = pelvFy * 0.7f;
                        float lkFz = (lknee.z - lankle.z) * 0.4f + pelvFz * 0.7f;
                        vr::HmdQuaternion_t lkneeQuat = quatFromFwdUp(lkFx, lkFy, lkFz, lkUx, lkUy, lkUz);

                        float rkUx = (rhip.x - rknee.x) * mx, rkUy = rhip.y - rknee.y, rkUz = rhip.z - rknee.z;
                        float rkFx = (rknee.x - rankle.x) * mx * 0.4f + pelvFx * 0.7f;
                        float rkFy = pelvFy * 0.7f;
                        float rkFz = (rknee.z - rankle.z) * 0.4f + pelvFz * 0.7f;
                        vr::HmdQuaternion_t rkneeQuat = quatFromFwdUp(rkFx, rkFy, rkFz, rkUx, rkUy, rkUz);

                        float hx = head.x * mx, hy = floorYOf(head), hz = zHorizOf(head);
                        float lhx = lhand.x * mx, lhy = floorYOf(lhand), lhz = zHorizOf(lhand);
                        float rhx = rhand.x * mx, rhy = floorYOf(rhand), rhz = zHorizOf(rhand);

                        {
                            std::lock_guard<std::mutex> rlk(g_radarStateMutex);
                            g_radarHeadPos[0] = hx; g_radarHeadPos[1] = hy; g_radarHeadPos[2] = hz;
                            g_radarLHandPos[0] = lhx; g_radarLHandPos[1] = lhy; g_radarLHandPos[2] = lhz;
                            g_radarRHandPos[0] = rhx; g_radarRHandPos[1] = rhy; g_radarRHandPos[2] = rhz;
                        }

                        if (g_hmd) g_hmd->UpdatePosition(hx, hy, hz);

                        if (g_ctrlLeft) {
                            if (st_lhand == NUI_SKELETON_POSITION_NOT_TRACKED) g_ctrlLeft->HoldPoseZeroVel();
                            else g_ctrlLeft->UpdatePose(lhx, lhy, lhz, (float)lrot.w, (float)lrot.x, (float)lrot.y, (float)lrot.z, st_lhand == NUI_SKELETON_POSITION_INFERRED);
                        }
                        if (g_ctrlRight) {
                            if (st_rhand == NUI_SKELETON_POSITION_NOT_TRACKED) g_ctrlRight->HoldPoseZeroVel();
                            else g_ctrlRight->UpdatePose(rhx, rhy, rhz, (float)rrot.w, (float)rrot.x, (float)rrot.y, (float)rrot.z, st_rhand == NUI_SKELETON_POSITION_INFERRED);
                        }

                        if (g_trackerWaist)     g_trackerWaist->UpdatePose(hip.x * mx, floorYOf(hip), zHorizOf(hip), waistQuat, true, hipConf < 0.5f);
                        if (g_trackerChest)     g_trackerChest->UpdatePose(chest.x * mx, floorYOf(chest), zHorizOf(chest), chestQuat, true, chestConf < 0.5f);
                        if (g_trackerLeftFoot) {
                            if (st_lfoot == NUI_SKELETON_POSITION_NOT_TRACKED) g_trackerLeftFoot->HoldPoseZeroVel();
                            else g_trackerLeftFoot->UpdatePose(lfoot.x * mx, floorYOf(lfoot), zHorizOf(lfoot), lfootQuat, !g_kinectSeated, st_lfoot == NUI_SKELETON_POSITION_INFERRED);
                        }
                        if (g_trackerRightFoot) {
                            if (st_rfoot == NUI_SKELETON_POSITION_NOT_TRACKED) g_trackerRightFoot->HoldPoseZeroVel();
                            else g_trackerRightFoot->UpdatePose(rfoot.x * mx, floorYOf(rfoot), zHorizOf(rfoot), rfootQuat, !g_kinectSeated, st_rfoot == NUI_SKELETON_POSITION_INFERRED);
                        }
                        if (g_trackerLeftKnee) {
                            if (st_lknee == NUI_SKELETON_POSITION_NOT_TRACKED) g_trackerLeftKnee->HoldPoseZeroVel();
                            else g_trackerLeftKnee->UpdatePose(lknee.x * mx, floorYOf(lknee), zHorizOf(lknee), lkneeQuat, !g_kinectSeated, st_lknee == NUI_SKELETON_POSITION_INFERRED);
                        }
                        if (g_trackerRightKnee) {
                            if (st_rknee == NUI_SKELETON_POSITION_NOT_TRACKED) g_trackerRightKnee->HoldPoseZeroVel();
                            else g_trackerRightKnee->UpdatePose(rknee.x * mx, floorYOf(rknee), zHorizOf(rknee), rkneeQuat, !g_kinectSeated, st_rknee == NUI_SKELETON_POSITION_INFERRED);
                        }
                        if (g_trackerLeftElbow) {
                            if (st_lelbow == NUI_SKELETON_POSITION_NOT_TRACKED) g_trackerLeftElbow->HoldPoseZeroVel();
                            else g_trackerLeftElbow->UpdatePose(lelbow.x * mx, floorYOf(lelbow), zHorizOf(lelbow), lelbQuat, true, st_lelbow == NUI_SKELETON_POSITION_INFERRED);
                        }
                        if (g_trackerRightElbow) {
                            if (st_relbow == NUI_SKELETON_POSITION_NOT_TRACKED) g_trackerRightElbow->HoldPoseZeroVel();
                            else g_trackerRightElbow->UpdatePose(relbow.x * mx, floorYOf(relbow), zHorizOf(relbow), relbQuat, true, st_relbow == NUI_SKELETON_POSITION_INFERRED);
                        }

                        found = true;
                        break;
                    }
                }

                static int skelHoldFrames = 0;
                if (found) {
                    skelHoldFrames = 0;
                    g_kinectTracking = true;
                    lostFrames = 0;
                } else {
                    skelHoldFrames++;
                    tiltUpFrames = 0;
                    tiltDownFrames = 0;
                    if (g_kinectAutoTilt.load() && !g_kinectMotorLocked.load()) {
                        lostFrames++;
                        // At ~30 FPS, 120 frames = ~4-5 seconds of sustained lost tracking
                        if (lostFrames >= 120) {
                            long cur = g_kinectTiltAngle.load();
                            // If tilted away from 0 deg, automatically level back to 0 deg horizon
                            if (cur != 0L && g_targetTiltAngle.load() == -999) {
                                g_targetTiltAngle.store(0L);
                            }
                            lostFrames = 0;
                        }
                    }
                    // Hold last valid pose for ~1.1 sec (35 frames) so brief Kinect dropouts don't flicker trackers or overlay
                    if (skelHoldFrames >= 35) {
                        g_kinectTracking = false;
                        if (g_trackerWaist)      g_trackerWaist->SetTracked(false);
                        if (g_trackerChest)      g_trackerChest->SetTracked(false);
                        if (g_trackerLeftFoot)   g_trackerLeftFoot->SetTracked(false);
                        if (g_trackerRightFoot)  g_trackerRightFoot->SetTracked(false);
                        if (g_trackerLeftKnee)   g_trackerLeftKnee->SetTracked(false);
                        if (g_trackerRightKnee)  g_trackerRightKnee->SetTracked(false);
                        if (g_trackerLeftElbow)  g_trackerLeftElbow->SetTracked(false);
                        if (g_trackerRightElbow) g_trackerRightElbow->SetTracked(false);
                    }
                }
            }
        }

        // ── Continuous 3D Depth Room Radar & Obstacle Detection (for Rust VR Overlay) ──
        auto nowRadar = std::chrono::steady_clock::now();
        bool radarDue = (std::chrono::duration_cast<std::chrono::milliseconds>(nowRadar - lastRadarSend).count() >= 40);
        if (radarDue && hDepthStream != INVALID_HANDLE_VALUE && WaitForSingleObject(hDepthEvent, 0) == WAIT_OBJECT_0) {
            NUI_IMAGE_FRAME imgFrame{};
            if (SafeGetImageFrame(sensor, hDepthStream, &imgFrame)) {
                INuiFrameTexture* pTex = imgFrame.pFrameTexture;
                if (pTex) {
                    NUI_LOCKED_RECT lockedRect{};
                    const bool depthLocked = SUCCEEDED(pTex->LockRect(0, &lockedRect, nullptr, 0));
                    if (depthLocked && lockedRect.pBits &&
                        vrfusion::HasKinectDepthCapacity(lockedRect.Pitch, lockedRect.size)) {

                        // Build VFRadarPacket
                        VFRadarPacket rp{};
                        memcpy(rp.magic, "VFRD", 4);
                        rp.seq = ++radarSeq;
                        rp.gridW = 64;
                        rp.gridH = 64;
                        rp.minObstacleDist = 99.0f;
                        rp.tiltDeg = (float)g_kinectTiltAngle.load();
                        rp.kinectTracking = g_kinectTracking ? 1 : 0;
                        ULONGLONG age = GetTickCount64() - g_lastImuPacketTime.load();
                        rp.imuAlive = (g_lastImuPacketTime.load() > 0 && age < 2000) ? 1 : 0;

                        float fp[4], hp[3], lp[3], rhp[3];
                        bool floorFresh;
                        {
                            std::lock_guard<std::mutex> rlk(g_radarStateMutex);
                            floorFresh = vrfusion::FloorSampleAgeMs(g_lastRadarFloorSampleMs, GetTickCount64())
                                <= vrfusion::kMaxFloorAgeMs;
                            memcpy(fp, g_radarFloorPlane, sizeof(fp));
                            memcpy(hp, g_radarHeadPos, sizeof(hp));
                            memcpy(lp, g_radarLHandPos, sizeof(lp));
                            memcpy(rhp, g_radarRHandPos, sizeof(rhp));
                        }
                        rp.headX = hp[0]; rp.headY = hp[1]; rp.headZ = hp[2];
                        rp.lhandX = lp[0]; rp.lhandY = lp[1]; rp.lhandZ = lp[2];
                        rp.rhandX = rhp[0]; rp.rhandY = rhp[1]; rp.rhandZ = rhp[2];
                        rp.floorY = hp[1];

                        // Keep depth/camera I/O alive, but do not publish radar data without a current plane.
                        if (!floorFresh) rp.kinectTracking = 0;
                        float bcNorm = floorFresh ? std::sqrt(fp[1]*fp[1] + fp[2]*fp[2]) : 1.0f;
                        if (bcNorm < 1e-4f) bcNorm = 1.0f;
                        float mx = g_kinectMirror ? -1.0f : 1.0f;
                        float centerZ = (g_kinectCenterZ > 0.1f) ? g_kinectCenterZ : 2.0f;

                        float minDistSq = 99.0f * 99.0f;
                        bool hasGridData = false;

                        // Scan 320x240 at stride 2 only with a measured recent floor plane.
                        for (int dy = 0; floorFresh && dy < 240; dy += 2) {
                            for (int dx = 0; dx < 320; dx += 2) {
                                USHORT raw = vrfusion::KinectDepthPixel(lockedRect.pBits, lockedRect.Pitch, dx, dy);
                                int player = raw & 7;
                                int depthMm = raw >> 3;
                                if (player > 0 || depthMm < 450 || depthMm > 3800) continue;

                                float z = depthMm * 0.001f;
                                float x = (dx - 160.0f) * z / 285.63f;
                                float y = (120.0f - dy) * z / 285.63f;

                                // Classify depth above the physical floor, not the avatar height offset.
                                float h = vrfusion::PhysicalFloorHeight(fp, x, y, z);
                                float zHoriz = (-fp[2] * y + fp[1] * z) / bcNorm;
                                float vrX = x * mx;
                                float vrZ = zHoriz - centerZ;

                                // Map to 64x64 square grid: vrX in [-2.0, 2.0], vrZ in [-2.0, 2.0] (4m x 4m)
                                int gx = (int)((vrX + 2.0f) / 4.0f * 64.0f);
                                int gz = (int)((vrZ + 2.0f) / 4.0f * 64.0f);
                                if (gx >= 0 && gx < 64 && gz >= 0 && gz < 64) {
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
                                        auto dist2dSq = [&](float px, float pz) {
                                            float ddx = vrX - px, ddz = vrZ - pz;
                                            return ddx*ddx + ddz*ddz;
                                        };
                                        float d0 = dist2dSq(hp[0], hp[2]);
                                        float d1 = dist2dSq(lp[0], lp[2]);
                                        float d2 = dist2dSq(rhp[0], rhp[2]);
                                        float dMinSq = d0 < d1 ? d0 : d1;
                                        if (d2 < dMinSq) dMinSq = d2;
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
                            g_lastObstacleSampleMs = (rp.kinectTracking && hasGridData
                                && std::isfinite(rp.headY) && rp.headY > 0.1f) ? GetTickCount64() : 0;
                        }
                        if (radarSock != INVALID_SOCKET) {
                            sendto(radarSock, (const char*)&rp, sizeof(rp), 0, (sockaddr*)&radarDest, sizeof(radarDest));
                        }
                        lastRadarSend = nowRadar;

                        // Also feed camera preview if Depth/IR mode is active
                        int cMode = g_kinectCamMode.load();
                        bool cPipe = g_kinectCamPipeActive.load();
                        if ((cMode == 2 || cMode == 3) && (cMode != 0 || cPipe)) {
                            std::lock_guard<std::mutex> camLk(g_kinectCamMutex);
                            uint8_t* pDst = g_kinectCamFrame.data();
                            for (int dy = 0; dy < 240; dy++) {
                                for (int dx = 0; dx < 320; dx++) {
                                    USHORT raw = vrfusion::KinectDepthPixel(lockedRect.pBits, lockedRect.Pitch, dx, dy);
                                    int player = raw & 7;
                                    int depthMm = raw >> 3;
                                    uint8_t r = 0, g = 0, b = 0;
                                    if (cMode == 3) {
                                        if (depthMm > 500 && depthMm < 4500) {
                                            float norm = 1.0f - ((float)(depthMm - 500) / 4000.0f);
                                            r = g = b = (uint8_t)(norm * 255.0f);
                                        }
                                    } else {
                                        if (player > 0) { r = 0; g = 255; b = 120; }
                                        else if (depthMm > 500 && depthMm < 4500) {
                                            float norm = (float)(depthMm - 500) / 4000.0f;
                                            if (norm < 0.25f) { r = 0; g = (uint8_t)(norm * 4.0f * 255.0f); b = 255; }
                                            else if (norm < 0.5f) { r = 0; g = 255; b = (uint8_t)((1.0f - (norm - 0.25f) * 4.0f) * 255.0f); }
                                            else if (norm < 0.75f) { r = (uint8_t)((norm - 0.5f) * 4.0f * 255.0f); g = 255; b = 0; }
                                            else { r = 255; g = (uint8_t)((1.0f - (norm - 0.75f) * 4.0f) * 255.0f); b = 0; }
                                        }
                                    }
                                    int outY0 = dy * 2, outX0 = dx * 2;
                                    for (int oy = 0; oy < 2; oy++) {
                                        uint8_t* row = pDst + ((outY0 + oy) * 640 + outX0) * 4;
                                        row[0] = r; row[1] = g; row[2] = b; row[3] = 255;
                                        row[4] = r; row[5] = g; row[6] = b; row[7] = 255;
                                    }
                                }
                            }
                            g_kinectCamCounter++;
                            g_kinectCamCv.notify_all();
                        }
                    }
                    if (depthLocked) pTex->UnlockRect(0);
                }
                SafeReleaseImageFrame(sensor, hDepthStream, &imgFrame);
            }
        }

        // ── Kinect Camera Stream Capture ──
        int camMode = g_kinectCamMode.load();
        bool camPipeActive = g_kinectCamPipeActive.load();
        if (camMode != 0 || camPipeActive) {
            int activeMode = (camMode != 0) ? camMode : 1; // Default to RGB Color for PC preview if phone is OFF
            if (activeMode == 1 || activeMode == 4) { // RGB Color or PIP
                if (hColorStream != INVALID_HANDLE_VALUE && WaitForSingleObject(hColorEvent, 0) == WAIT_OBJECT_0) {
                    NUI_IMAGE_FRAME imgFrame{};
                    if (SafeGetImageFrame(sensor, hColorStream, &imgFrame)) {
                        INuiFrameTexture* pTex = imgFrame.pFrameTexture;
                        if (pTex) {
                            NUI_LOCKED_RECT lockedRect{};
                            if (SUCCEEDED(pTex->LockRect(0, &lockedRect, nullptr, 0)) && lockedRect.pBits) {
                                std::lock_guard<std::mutex> camLk(g_kinectCamMutex);
                                const uint8_t* pSrc = (const uint8_t*)lockedRect.pBits;
                                uint8_t* pDst = g_kinectCamFrame.data();
                                for (int i = 0; i < 640 * 480; i++) {
                                    pDst[i * 4 + 0] = pSrc[i * 4 + 2]; // R
                                    pDst[i * 4 + 1] = pSrc[i * 4 + 1]; // G
                                    pDst[i * 4 + 2] = pSrc[i * 4 + 0]; // B
                                    pDst[i * 4 + 3] = 255;             // A
                                }
                                g_kinectCamCounter++;
                                pTex->UnlockRect(0);
                            }
                        }
                        SafeReleaseImageFrame(sensor, hColorStream, &imgFrame);
                        g_kinectCamCv.notify_all();
                    }
                }
            } else if (activeMode == 2) { // 3D Depth Map (Colorized)
                if (hDepthStream != INVALID_HANDLE_VALUE && WaitForSingleObject(hDepthEvent, 0) == WAIT_OBJECT_0) {
                    NUI_IMAGE_FRAME imgFrame{};
                    if (SafeGetImageFrame(sensor, hDepthStream, &imgFrame)) {
                        INuiFrameTexture* pTex = imgFrame.pFrameTexture;
                        if (pTex) {
                            NUI_LOCKED_RECT lockedRect{};
                            if (SUCCEEDED(pTex->LockRect(0, &lockedRect, nullptr, 0)) && lockedRect.pBits) {
                                std::lock_guard<std::mutex> camLk(g_kinectCamMutex);
                                const USHORT* pDepth = (const USHORT*)lockedRect.pBits;
                                uint8_t* pDst = g_kinectCamFrame.data();
                                for (int dy = 0; dy < 240; dy++) {
                                    for (int dx = 0; dx < 320; dx++) {
                                        USHORT raw = pDepth[dy * 320 + dx];
                                        int player = raw & 7;
                                        int depthMm = raw >> 3;
                                        uint8_t r = 0, g = 0, b = 0;
                                        if (player > 0) {
                                            r = 0; g = 255; b = 120; // Neon green/cyan for human player
                                        } else if (depthMm > 500 && depthMm < 4500) {
                                            float norm = (float)(depthMm - 500) / 4000.0f;
                                            if (norm < 0.25f) {
                                                r = 0; g = (uint8_t)(norm * 4.0f * 255.0f); b = 255;
                                            } else if (norm < 0.5f) {
                                                r = 0; g = 255; b = (uint8_t)((1.0f - (norm - 0.25f) * 4.0f) * 255.0f);
                                            } else if (norm < 0.75f) {
                                                r = (uint8_t)((norm - 0.5f) * 4.0f * 255.0f); g = 255; b = 0;
                                            } else {
                                                r = 255; g = (uint8_t)((1.0f - (norm - 0.75f) * 4.0f) * 255.0f); b = 0;
                                            }
                                        }
                                        int outY0 = dy * 2;
                                        int outX0 = dx * 2;
                                        for (int oy = 0; oy < 2; oy++) {
                                            uint8_t* row = pDst + ((outY0 + oy) * 640 + outX0) * 4;
                                            row[0] = r; row[1] = g; row[2] = b; row[3] = 255;
                                            row[4] = r; row[5] = g; row[6] = b; row[7] = 255;
                                        }
                                    }
                                }
                                g_kinectCamCounter++;
                                pTex->UnlockRect(0);
                            }
                        }
                        SafeReleaseImageFrame(sensor, hDepthStream, &imgFrame);
                        g_kinectCamCv.notify_all();
                    }
                }
            } else if (activeMode == 3) { // IR Night-vision
                if (hDepthStream != INVALID_HANDLE_VALUE && WaitForSingleObject(hDepthEvent, 0) == WAIT_OBJECT_0) {
                    NUI_IMAGE_FRAME imgFrame{};
                    if (SafeGetImageFrame(sensor, hDepthStream, &imgFrame)) {
                        INuiFrameTexture* pTex = imgFrame.pFrameTexture;
                        if (pTex) {
                            NUI_LOCKED_RECT lockedRect{};
                            if (SUCCEEDED(pTex->LockRect(0, &lockedRect, nullptr, 0)) && lockedRect.pBits) {
                                std::lock_guard<std::mutex> camLk(g_kinectCamMutex);
                                const USHORT* pDepth = (const USHORT*)lockedRect.pBits;
                                uint8_t* pDst = g_kinectCamFrame.data();
                                for (int dy = 0; dy < 240; dy++) {
                                    for (int dx = 0; dx < 320; dx++) {
                                        USHORT raw = pDepth[dy * 320 + dx];
                                        int depthMm = raw >> 3;
                                        uint8_t gray = 0;
                                        if (depthMm > 500 && depthMm < 4500) {
                                            float norm = 1.0f - ((float)(depthMm - 500) / 4000.0f);
                                            gray = (uint8_t)(norm * 255.0f);
                                        }
                                        int outY0 = dy * 2;
                                        int outX0 = dx * 2;
                                        for (int oy = 0; oy < 2; oy++) {
                                            uint8_t* row = pDst + ((outY0 + oy) * 640 + outX0) * 4;
                                            row[0] = gray; row[1] = gray; row[2] = gray; row[3] = 255;
                                            row[4] = gray; row[5] = gray; row[6] = gray; row[7] = 255;
                                        }
                                    }
                                }
                                g_kinectCamCounter++;
                                pTex->UnlockRect(0);
                            }
                        }
                        SafeReleaseImageFrame(sensor, hDepthStream, &imgFrame);
                        g_kinectCamCv.notify_all();
                    }
                }
            }
        }
    }

    {
        std::lock_guard<std::mutex> lk(g_kinectSensorMutex);
        g_kinectSensor = nullptr;
    }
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
            std::string cmd(buf);
            if (cmd.find("RECENTER_KINECT") != std::string::npos) {
                g_kinectCenterZ = g_lastHeadZ;
                g_hmdYawCorrectionRad.store(0.0f);
            } else if (cmd.find("RESET_YAW_FIX") != std::string::npos) {
                g_hmdYawCorrectionRad.store(0.0f);
            } else if (cmd.find("KINECT_TILT_UP") != std::string::npos) {
                if (!g_kinectMotorLocked.load()) {
                    long cur = (g_targetTiltAngle.load() != -999) ? g_targetTiltAngle.load() : g_kinectTiltAngle.load();
                    long newAngle = cur + 3L;
                    if (newAngle > 27L) newAngle = 27L;
                    g_targetTiltAngle.store(newAngle);
                }
            } else if (cmd.find("KINECT_TILT_DOWN") != std::string::npos) {
                if (!g_kinectMotorLocked.load()) {
                    long cur = (g_targetTiltAngle.load() != -999) ? g_targetTiltAngle.load() : g_kinectTiltAngle.load();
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
                    g_kinectHeightOffset = h;
                } catch (...) {}
            } else if (cmd.find("KINECT_HEIGHT_UP") != std::string::npos) {
                g_kinectHeightOffset = g_kinectHeightOffset.load() + 0.05f;
            } else if (cmd.find("KINECT_HEIGHT_DOWN") != std::string::npos) {
                g_kinectHeightOffset = g_kinectHeightOffset.load() - 0.05f;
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
            } else if (cmd.rfind("SET_IPD_SHIFT ", 0) == 0) {
                try {
                    int shift = std::stoi(cmd.substr(14));
                    g_viewportIpdShift = shift;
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
            } else if (cmd.rfind("SET_CAM_MODE ", 0) == 0) {
                try {
                    int mode = std::stoi(cmd.substr(13));
                    if (mode < 0) mode = 0;
                    if (mode > 4) mode = 4;
                    g_kinectCamMode = mode;
                } catch (...) {}
            } else if (cmd.find("TOGGLE_CAM_MODE") != std::string::npos) {
                int next = (g_kinectCamMode.load() + 1) % 5;
                g_kinectCamMode = next;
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
                    if (v >= 0.0f && v <= 0.4f) g_stickDeadzone.store(v);
                } catch (...) {}
            } else if (cmd.rfind("SET_STICK_SENS ", 0) == 0) {
                try {
                    float v = std::stof(cmd.substr(15));
                    if (v >= 0.3f && v <= 2.0f) g_stickSens.store(v);
                } catch (...) {}
            } else if (cmd.rfind("SET_AUTO_YAW_FIX ", 0) == 0) {
                try {
                    g_autoYawDriftFix.store(std::stoi(cmd.substr(17)) != 0);
                } catch (...) {}
            } else if (cmd.rfind("SET_CENTER_Z ", 0) == 0) {
                try {
                    float v = std::stof(cmd.substr(13));
                    if (v >= 0.8f && v <= 4.0f) g_kinectCenterZ = v;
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
                    bool sw = (std::stoi(cmd.substr(12)) != 0);
                    g_swapSticks.store(sw);
                    g_leftStickSrc.store(sw ? 2 : 1);
                    g_rightStickSrc.store(sw ? 1 : 2);
                } catch (...) {}
            } else if (cmd.rfind("SET_STICK_SRC ", 0) == 0) {
                int side = -1, src = 0;
                if (sscanf_s(cmd.c_str() + 14, "%d %d", &side, &src) == 2 && src >= 0 && src <= 3) {
                    if (side == 0) { g_leftStickSrc.store(src); g_stickAxisMap[0].store(src==1?0:2); g_stickAxisMap[1].store(src==1?1:3); }
                    else if (side == 1) { g_rightStickSrc.store(src); g_stickAxisMap[2].store(src==1?0:2); g_stickAxisMap[3].store(src==1?1:3); }
                }
            } else if (cmd.rfind("MAP_AXIS ", 0) == 0) {
                int vrAx = -1, physAx = -1, inv = 1;
                int n = sscanf_s(cmd.c_str() + 9, "%d %d %d", &vrAx, &physAx, &inv);
                if (n >= 2 && vrAx >= 0 && vrAx < 4 && physAx >= -1 && physAx < 6) {
                    g_stickAxisMap[vrAx].store(physAx);
                    if (n == 3) g_stickAxisInv[vrAx].store(inv < 0 ? -1 : 1);
                }
            } else if (cmd.rfind("MAP_BTN ", 0) == 0) {
                int phys = -1, act = 0;
                if (sscanf_s(cmd.c_str() + 8, "%d %d", &phys, &act) == 2) {
                    if (phys >= 0 && phys < 16 && act >= 0 && act <= 12) {
                        std::lock_guard<std::mutex> lk(g_padMapMutex);
                        g_padMap[phys] = act;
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
            } else if (cmd.find("GET_STAT") != std::string::npos || cmd.find("GET_TELEMETRY") != std::string::npos || cmd.find("PING") != std::string::npos) {
                std::string currentPhoneIp;
                {
                    std::lock_guard<std::mutex> lock(g_phoneIpMutex);
                    currentPhoneIp = g_phoneSenderIp;
                }
                uint64_t nowMs = GetTickCount64();
                uint64_t lastImuMs = g_lastImuPacketTime.load();
                int imuAlive = (lastImuMs > 0 && (nowMs - lastImuMs) < 2000) ? 1 : 0;
                int imuAgeMs = (lastImuMs > 0) ? (int)(nowMs - lastImuMs) : 99999;

                int floorAgeMs;
                float floorDistM;
                {
                    std::lock_guard<std::mutex> rlk(g_radarStateMutex);
                    floorAgeMs = vrfusion::FloorSampleAgeMs(g_lastRadarFloorSampleMs, GetTickCount64());
                    floorDistM = g_lastRadarFloorSampleMs ? vrfusion::CameraToFloorMeters(g_radarFloorPlane) : 0.0f;
                }
                float obstacleDist;
                int obstacleAgeMs;
                {
                    std::lock_guard<std::mutex> lk(g_obstacleSampleMutex);
                    obstacleDist = g_nearestObstacleDist;
                    obstacleAgeMs = (floorAgeMs <= vrfusion::kMaxFloorAgeMs)
                        ? vrfusion::FloorSampleAgeMs(g_lastObstacleSampleMs, GetTickCount64())
                        : vrfusion::kUnknownFloorAgeMs;
                }

                char statBuf[1024];
                snprintf(statBuf, sizeof(statBuf),
                         "STAT:YAW=%.1f;PITCH=%.1f;ROLL=%.1f;IPD=%.1f;SHIFT=%d;KINECT=%d;KMIRROR=%d;TILT=%ld;SEATED=%d;HEIGHT=%.2f;AUTOTILT=%d;CAM=%d;KX=%.2f;KY=%.2f;KZ=%.2f;KPITCH=%.1f;KROLL=%.1f;MLOCK=%d;PHONE_IP=%s;IMU_ALIVE=%d;IMU_AGE=%d;OBS=%.2f;OBS_AGE=%d;NECK=%.2f;CMODE=%d;BACK=%d;YAWFIX=%.1f;FLOOR_AGE=%d;FLOOR_DIST=%.3f",
                         g_telemYaw.load(), g_telemPitch.load(), g_telemRoll.load(),
                         g_userIpdMeters * 1000.0f, g_viewportIpdShift,
                         g_kinectTracking ? 1 : 0, g_kinectMirror ? 1 : 0,
                         g_kinectTiltAngle.load(), g_kinectSeated ? 1 : 0, g_kinectHeightOffset.load(),
                         g_kinectAutoTilt.load() ? 1 : 0,
                         g_kinectCamMode.load(),
                         g_kinectAccX.load(), g_kinectAccY.load(), g_kinectAccZ.load(),
                         g_kinectPitch.load(), g_kinectRoll.load(),
                         g_kinectMotorLocked.load() ? 1 : 0,
                         currentPhoneIp.c_str(), imuAlive, imuAgeMs, obstacleDist, obstacleAgeMs, g_neckOffsetMeters.load(), g_ctrlOrientMode.load(),
                         g_isFacingBack.load() ? 1 : 0, g_hmdYawCorrectionRad.load() * 57.29578f, floorAgeMs, floorDistM);
                reply = statBuf;
            }
            sendto(sock, reply.c_str(), (int)reply.size(), 0, (sockaddr*)&clientAddr, clientLen);
        }
    }
    closesocket(sock);
}

// ════════════════════════════════════════════════════════════════════
//  Gamepad Polling + Keep-Alive Thread
// ════════════════════════════════════════════════════════════════════
static void GamepadThread() {
    vrfusion::MotorOutput motorOutput;
    int lastSlot = -1;
    auto sendMotors = [](int slot, std::uint16_t left, std::uint16_t right) {
        XINPUT_VIBRATION vib{};
        vib.wLeftMotorSpeed = left;
        vib.wRightMotorSpeed = right;
        return XInputSetState(static_cast<DWORD>(slot), &vib) == ERROR_SUCCESS;
    };
    while (g_running) {
        int reqSlot = g_xinputSlot.load();
        int foundSlot = -1;
        XINPUT_STATE state{};
        if (reqSlot >= 0 && reqSlot <= 3) {
            if (XInputGetState((DWORD)reqSlot, &state) == ERROR_SUCCESS) {
                foundSlot = reqSlot;
            }
        } else {
            for (DWORD sIdx = 0; sIdx < 4; sIdx++) {
                if (XInputGetState(sIdx, &state) == ERROR_SUCCESS) {
                    foundSlot = (int)sIdx;
                    break;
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

            if (g_ctrlLeft  && g_ctrlLeft->IsActivated())  g_ctrlLeft->UpdateFromXInput(state, true);
            if (g_ctrlRight && g_ctrlRight->IsActivated()) g_ctrlRight->UpdateFromXInput(state, false);

            std::lock_guard<std::mutex> lk(g_hapticMutex);
            uint64_t nowH = GetTickCount64();
            float str = g_hapticStrength.load();
            float lAmp = (nowH < g_hapticLeftEndMs.load()) ? g_hapticLeftAmp.load() * str : 0.0f;
            float rAmp = (nowH < g_hapticRightEndMs.load()) ? g_hapticRightAmp.load() * str : 0.0f;
            if (lAmp > 1.0f) lAmp = 1.0f;
            if (rAmp > 1.0f) rAmp = 1.0f;
            curL = static_cast<std::uint16_t>(lAmp * 65535.0f);
            curR = static_cast<std::uint16_t>(rAmp * 65535.0f);
        } else {
            g_lastPadMask.store(0);
        }
        motorOutput.Update(foundSlot, curL, curR, sendMotors);
        Sleep(10);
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
        timeBeginPeriod(1);

        // 1. Register HMD
        g_hmd = new CVRFusionHMD();
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_hmd", TrackedDeviceClass_HMD, g_hmd);

        // 2. Register Controllers
        g_ctrlLeft  = new CVRFusionController(TrackedControllerRole_LeftHand);
        g_ctrlRight = new CVRFusionController(TrackedControllerRole_RightHand);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_ctrl_left",  TrackedDeviceClass_Controller, g_ctrlLeft);
        VRServerDriverHost()->TrackedDeviceAdded("vrfusion_ctrl_right", TrackedDeviceClass_Controller, g_ctrlRight);

        // 3. Register Full Body Trackers (Waist, Chest, Feet, Knees, Elbows)
        g_trackerWaist      = new CVRFusionTracker("vrfusion_tracker_waist", "TrackerRole_Waist");
        g_trackerChest      = new CVRFusionTracker("vrfusion_tracker_chest", "TrackerRole_Chest");
        g_trackerLeftFoot   = new CVRFusionTracker("vrfusion_tracker_left_foot", "TrackerRole_LeftFoot");
        g_trackerRightFoot  = new CVRFusionTracker("vrfusion_tracker_right_foot", "TrackerRole_RightFoot");
        g_trackerLeftKnee   = new CVRFusionTracker("vrfusion_tracker_left_knee", "TrackerRole_LeftKnee");
        g_trackerRightKnee  = new CVRFusionTracker("vrfusion_tracker_right_knee", "TrackerRole_RightKnee");
        g_trackerLeftElbow  = new CVRFusionTracker("vrfusion_tracker_left_elbow", "TrackerRole_LeftElbow");
        g_trackerRightElbow = new CVRFusionTracker("vrfusion_tracker_right_elbow", "TrackerRole_RightElbow");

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
        if (m_udpThread.joinable())     m_udpThread.join();
        if (m_kinectThread.joinable())  m_kinectThread.join();
        if (m_gamepadThread.joinable()) m_gamepadThread.join();
        if (m_cmdThread.joinable())     m_cmdThread.join();
        timeEndPeriod(1);
    }

    const char* const* GetInterfaceVersions() override { return k_InterfaceVersions; }

    void RunFrame() override {
        // Drain events & dispatch VR haptic vibration to XInput gamepad
        VREvent_t vrEvent;
        while (VRServerDriverHost()->PollNextEvent(&vrEvent, sizeof(vrEvent))) {
            if (vrEvent.eventType == VREvent_Input_HapticVibration) {
                auto& hv = vrEvent.data.hapticVibration;
                uint64_t durMs = vrfusion::HapticDurationMs(hv.fDurationSeconds);
                uint64_t endMs = GetTickCount64() + durMs;
                float amp = hv.fAmplitude;
                if (!(amp >= 0.0f)) amp = 0.0f;
                if (amp > 1.0f) amp = 1.0f;
                std::lock_guard<std::mutex> lk(g_hapticMutex);
                if (g_ctrlLeft && (hv.componentHandle == g_ctrlLeft->GetHapticHandle() || hv.containerHandle == g_ctrlLeft->GetContainer())) {
                    g_hapticLeftAmp.store(amp);
                    g_hapticLeftEndMs.store(endMs);
                } else if (g_ctrlRight && (hv.componentHandle == g_ctrlRight->GetHapticHandle() || hv.containerHandle == g_ctrlRight->GetContainer())) {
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
        if (g_hmd) g_hmd->EnterStandby();
    }
    void LeaveStandby() override {
        if (g_hmd) g_hmd->LeaveStandby();
    }

private:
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
