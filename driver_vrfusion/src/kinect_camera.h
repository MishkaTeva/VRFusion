#pragma once
#include "floor_geometry.h"
#include <chrono>

namespace vrfusion {
constexpr int kCameraWidth = 640, kCameraHeight = 480;
constexpr std::size_t kCameraRgbaBytes = kCameraWidth * kCameraHeight * 4;

// Color passthrough/PIP need the opened RGB stream; the two depth
// visualisations share the opened depth stream. OFF is always available.
constexpr bool CameraModeAvailable(int mode,bool color,bool depth) {
    return mode==0 || ((mode==1 || mode==4) && color) || ((mode==2 || mode==3) && depth);
}

// Store mode and revision in one word: RGB -> depth -> RGB must still
// invalidate a conversion that began under the first RGB selection.
constexpr int CameraMode(std::uint64_t selection) { return int(selection & 7); }
constexpr std::uint64_t SelectCameraMode(std::uint64_t selection, int mode) {
    const auto masked = std::uint64_t(mode & 7);
    return CameraMode(selection) == int(masked) ? selection : ((selection & ~std::uint64_t{7}) + 8) | masked;
}

struct CameraFrameStamp {
    std::uint64_t selection = 0, sequence = 0;
    std::chrono::steady_clock::time_point captured{};

    bool Current(std::uint64_t selected, std::chrono::steady_clock::time_point now) const {
        return sequence != 0 && selection == selected && now >= captured &&
               now - captured < std::chrono::milliseconds(500);
    }
};

inline bool ConvertKinectColor(const std::uint8_t* src, int pitch, int size,
                               std::uint8_t* rgba, std::size_t capacity) {
    if (!src || !rgba || capacity < kCameraRgbaBytes ||
        !HasImageCapacity(pitch, size, kCameraWidth * 4, kCameraHeight)) return false;
    for (int y = 0; y < kCameraHeight; ++y) {
        const auto* row = src + std::size_t(y)*pitch;
        auto* dst = rgba + std::size_t(y)*kCameraWidth*4;
#if defined(_MSC_VER) || (defined(__BYTE_ORDER__) && __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__)
        for (int x = 0; x < kCameraWidth; ++x, row += 4, dst += 4) {
            std::uint32_t px;
            std::memcpy(&px, row, 4);
            px = 0xFF000000u | (px & 0x0000FF00u) | ((px & 0x00FF0000u) >> 16) | ((px & 0x000000FFu) << 16);
            std::memcpy(dst, &px, 4);
        }
#else
        for (int x = 0; x < kCameraWidth; ++x, row += 4, dst += 4) {
            dst[0] = row[2]; dst[1] = row[1]; dst[2] = row[0]; dst[3] = 255;
        }
#endif
    }
    return true;
}

inline bool ConvertKinectDepth(const std::uint8_t* src, int pitch, int size, bool monochrome,
                               std::uint8_t* rgba, std::size_t capacity) {
    if (!src || !rgba || capacity < kCameraRgbaBytes || !HasKinectDepthCapacity(pitch, size)) return false;
    for (int y = 0; y < kCameraHeight / 2; ++y) {
        for (int x = 0; x < kCameraWidth / 2; ++x) {
            const auto raw = KinectDepthPixel(src, pitch, x, y);
            const int mm = raw >> 3;
            std::uint8_t r = 0, g = 0, b = 0;
            if (!monochrome && (raw & 7)) { g = 255; b = 120; }
            else if (mm > 500 && mm < 4500) {
                const float n = (mm - 500) / 4000.0f;
                if (monochrome) r = g = b = std::uint8_t((1.0f - n) * 255.0f);
                else if (n < 0.25f) { g = std::uint8_t(n*4.0f*255.0f); b = 255; }
                else if (n < 0.5f) { g = 255; b = std::uint8_t((1.0f - (n - 0.25f)*4.0f)*255.0f); }
                else if (n < 0.75f) { r = std::uint8_t((n - 0.5f)*4.0f*255.0f); g = 255; }
                else { r = 255; g = std::uint8_t((1.0f - (n - 0.75f)*4.0f)*255.0f); }
            }
            const std::uint8_t pixel[4] = {r, g, b, 255};
            auto* dst = rgba + (std::size_t(y)*2*kCameraWidth + x*2)*4;
            std::memcpy(dst, pixel, 4);
            std::memcpy(dst + 4, pixel, 4);
        }
        // The second row is identical in a 2x nearest-neighbor expansion.
        const auto rowBytes = kCameraWidth * 4;
        auto* row = rgba + std::size_t(y)*2*rowBytes;
        std::memcpy(row + rowBytes, row, rowBytes);
    }
    return true;
}
} // namespace vrfusion
