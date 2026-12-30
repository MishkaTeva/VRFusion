#pragma once
#include <cstdint>
#include <stdexcept>
#include "../../driver_vrfusion/src/error_catalog.h"
#include "../../driver_vrfusion/src/gpu_device_loss.h"

namespace vrfusion_native {
// A timeout or NVENC error alone does not establish removal. A known direct
// D3D result, or the owned D3D device's actual removal reason, does.
constexpr vrfusion::DiagnosticCode NativeDeviceLossCode(uint32_t direct, uint32_t ownedDeviceReason) noexcept {
    return vrfusion::IsCaptureDeviceLoss(direct)||vrfusion::IsCaptureDeviceLoss(ownedDeviceReason)
        ?vrfusion::DiagnosticCode::DEVICE_REMOVED:vrfusion::DiagnosticCode::UNKNOWN;
}
constexpr bool MayReturnNativeSlot(bool generationAbandoned,bool held,bool mapped,bool inFlight) noexcept {
    return !generationAbandoned&&held&&!mapped&&!inFlight;
}
inline constexpr const char* kNativeDeviceLossText="GPU device removed or reset [202:DEVICE_REMOVED]";
inline constexpr const char* kNativeDeviceLossMarker="GPU_NATIVE_DEVICE_LOSS_V1 202 END_DEVICE";
class NativeDeviceLossError final:public std::runtime_error {
public:
    NativeDeviceLossError():std::runtime_error(kNativeDeviceLossText){}
};
}
