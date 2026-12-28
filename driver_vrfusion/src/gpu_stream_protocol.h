#pragma once
#include <windows.h>
#include <cstddef>
#include <cstdint>
#include <cwchar>
namespace vrfusion_gpu_stream {
constexpr wchar_t kMapName[] = L"Local\\VRFusionGpuState";
constexpr uint32_t kMagic = 0x32534756; // VGS2
constexpr uint32_t kVersion = 2;
constexpr uint32_t kSlots = 4;
constexpr uint32_t kWidth = 2160, kHeight = 1080, kFormat = 28; // DXGI_FORMAT_R8G8B8A8_UNORM
constexpr LONG kInitializing = 0, kReady = 1, kActive = 2, kStopped = 3;
constexpr ULONGLONG kHeartbeatTimeoutMs = 1500;
struct alignas(8) Slot {
    volatile LONG64 seq;       // nonzero, increasing within generation, protected by keyed mutex
    volatile LONG64 epoch;
    volatile LONG64 frameQpc;  // QueryPerformanceCounter at capture publication
};
struct alignas(8) State {
    uint32_t magic, version, bytes, slotCount;
    uint32_t width, height, format, producerPid;
    LUID adapterLuid;
    uint64_t generation;
    volatile LONG status;      // written by producer with InterlockedExchange; status Ready published last
    volatile LONG consumerPid; // claim CAS(0,current PID); sticky for generation, retirement clears heartbeat
    volatile LONG64 epoch;
    volatile LONG64 producerHeartbeatMs;
    volatile LONG64 consumerHeartbeatMs;
    volatile LONG64 published;
    volatile LONG64 ringDrops;
    Slot slots[kSlots];
};
static_assert(sizeof(Slot)==24 && offsetof(State, epoch)==56 && offsetof(State, slots)==96 && sizeof(State)==192);
inline LONG Load32(volatile LONG* p){return InterlockedCompareExchange(p,0,0);}
inline LONG64 Load64(volatile LONG64* p){return InterlockedCompareExchange64(p,0,0);}
inline void Store32(volatile LONG* p,LONG v){InterlockedExchange(p,v);}
inline void Store64(volatile LONG64* p,LONG64 v){InterlockedExchange64(p,v);}
inline void TextureName(wchar_t (&name)[128], uint32_t pid,uint64_t generation,uint32_t i) {
    swprintf_s(name, L"Local\\VRFusionGpu_%u_%016llx_%u",pid,static_cast<unsigned long long>(generation),i);
}
}
