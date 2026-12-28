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

}
