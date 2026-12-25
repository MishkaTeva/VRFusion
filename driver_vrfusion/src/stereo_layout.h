#pragma once
#include <cstddef>
#include <cstdint>
#include <cstring>
#include "kinect_camera.h"

namespace vrfusion {
// SteamVR renders each eye at its native square target. Both raw pipe
// consumers see one side-by-side RGBA frame, without horizontal scaling.
constexpr int kEyeWidth = 1080;
constexpr int kEyeHeight = 1080;
constexpr int kStereoWidth = kEyeWidth * 2;
constexpr int kStereoHeight = kEyeHeight;
constexpr int kStereoPitch = kStereoWidth * 4;
constexpr std::size_t kStereoFrameBytes = std::size_t(kStereoPitch) * kStereoHeight;
constexpr int kCameraFullWidth = kEyeWidth;
constexpr int kCameraFullHeight = kCameraFullWidth * kCameraHeight / kCameraWidth;
constexpr int kCameraFullY = (kEyeHeight - kCameraFullHeight) / 2;
constexpr int kCameraPipWidth = 320;
constexpr int kCameraPipHeight = 240;
constexpr int kCameraPipX = (kEyeWidth - kCameraPipWidth) / 2;
constexpr int kCameraPipY = kEyeHeight - kCameraPipHeight - 60;
static_assert(kEyeWidth == kEyeHeight && kStereoFrameBytes == 9331200);
static_assert(kCameraFullHeight <= kEyeHeight);
static_assert(kCameraPipY >= 0);

// If a compositor backbuffer unexpectedly has a different size, each of
// its eyes is independently center-cropped/padded. Never copy across
// the SBS dividing line, including for nonzero physical IPD shifts.
inline void CopyStereoRgba(std::uint8_t* dst, const std::uint8_t* src,
                           int srcWidth, int srcHeight, std::size_t srcPitch, int shift) {
    if (!src || srcWidth <= 0 || srcHeight <= 0 || (srcWidth & 1) ||
        srcPitch < std::size_t(srcWidth) * 4) {
        std::memset(dst, 0, kStereoFrameBytes);
        return;
    }
    if (shift < -120) shift = -120;
    if (shift > 120) shift = 120;
    if (srcWidth == kStereoWidth && srcHeight == kStereoHeight && shift == 0) {
        if (srcPitch == kStereoPitch) std::memcpy(dst, src, kStereoFrameBytes);
        else for (int y = 0; y < kStereoHeight; ++y)
            std::memcpy(dst + std::size_t(y)*kStereoPitch, src + std::size_t(y)*srcPitch, kStereoPitch);
        return;
    }

    std::memset(dst, 0, kStereoFrameBytes);
    const int srcEyeWidth = srcWidth / 2;
    const int copyH = srcHeight < kEyeHeight ? srcHeight : kEyeHeight;
    const int srcY = (srcHeight - copyH) / 2;
    const int dstY = (kEyeHeight - copyH) / 2;
    for (int eye = 0; eye < 2; ++eye) {
        int dstX = (kEyeWidth - srcEyeWidth) / 2 + (eye == 0 ? -shift : shift);
        int srcX = 0;
        int copyW = srcEyeWidth;
        if (dstX < 0) { srcX = -dstX; copyW += dstX; dstX = 0; }
        if (dstX + copyW > kEyeWidth) copyW = kEyeWidth - dstX;
        if (copyW <= 0) continue;
        for (int y = 0; y < copyH; ++y) {
            const auto* srcRow = src + std::size_t(srcY + y)*srcPitch + std::size_t(eye*srcEyeWidth + srcX)*4;
            auto* dstRow = dst + std::size_t(dstY + y)*kStereoPitch + std::size_t(eye*kEyeWidth + dstX)*4;
            std::memcpy(dstRow, srcRow, std::size_t(copyW)*4);
        }
    }
}

inline void DrawStereoCamera(std::uint8_t* dst, const std::uint8_t* camera, bool pip) {
    if (!pip) std::memset(dst, 0, kStereoFrameBytes);
    if (!camera) return;
    const int width = pip ? kCameraPipWidth : kCameraFullWidth;
    const int height = pip ? kCameraPipHeight : kCameraFullHeight;
    const int offsetX = pip ? kCameraPipX : 0;
    const int offsetY = pip ? kCameraPipY : kCameraFullY;
    for (int y = 0; y < height; ++y) {
        const auto* srcRow = camera + std::size_t(y*kCameraHeight/height)*kCameraWidth*4;
        auto* left = dst + std::size_t(offsetY+y)*kStereoPitch + offsetX*4;
        auto* right = left + kEyeWidth*4;
        for (int x = 0; x < width; ++x) {
            const std::uint8_t border[4] = {0, 242, 254, 255};
            const bool edge = pip && (x < 2 || x >= width-2 || y < 2 || y >= height-2);
            const auto* pixel = edge ? border : srcRow + (x*kCameraWidth/width)*4;
            std::memcpy(left + x*4, pixel, 4);
            std::memcpy(right + x*4, pixel, 4);
            if (!pip) { left[x*4+3] = 255; right[x*4+3] = 255; }
        }
    }
}
} // namespace vrfusion
