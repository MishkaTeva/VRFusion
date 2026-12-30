#pragma once
#include <cstdint>

namespace vrfusion {

// Exact HRESULT evidence from an existing capture API call, not inference
// from a timeout, missing texture, unsupported format, or generic failure.
constexpr bool IsCaptureDeviceLoss(uint32_t result) noexcept {
    return result == 0x887A0005u   // DXGI_ERROR_DEVICE_REMOVED
        || result == 0x887A0006u   // DXGI_ERROR_DEVICE_HUNG
        || result == 0x887A0007u;  // DXGI_ERROR_DEVICE_RESET
}

// IDXGIKeyedMutex::AcquireSync has positive WAIT values in its HRESULT
// return type. Only S_OK owns the key; only WAIT_TIMEOUT is recoverable.
enum class ProducerKeyAcquire { Acquired, Retry, Retire };
constexpr ProducerKeyAcquire ClassifyProducerKeyAcquire(uint32_t result) noexcept {
    return result==0 ? ProducerKeyAcquire::Acquired
        : result==0x102u ? ProducerKeyAcquire::Retry : ProducerKeyAcquire::Retire;
}
constexpr bool ProducerKeyReleased(uint32_t result) noexcept { return result==0; }

// One local API-attempt observation. Keep the original result type (HRESULT
// in the Windows caller); a generic failure or timeout never becomes loss.
template<class Result> class CaptureDeviceLossObservation {
    static_assert(sizeof(Result)==sizeof(uint32_t));
    Result first{};
public:
    void Reset() noexcept { first=Result{}; }
    void Observe(Result result) noexcept {
        if(first==Result{}&&IsCaptureDeviceLoss(static_cast<uint32_t>(result)))first=result;
    }
    Result First() const noexcept { return first; }
};

}
