#pragma once
#include <cstddef>
#include <cstdint>
#include <cstring>
#if defined(_M_X64) || defined(__SSE2__)
#include <emmintrin.h>
#endif
#include "kinect_camera.h"
#include "eye_shift_regions.h"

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
template<bool SwapRB>
inline void CopyStereoPixels(std::uint8_t* dst,const std::uint8_t* src,std::size_t bytes) {
    if constexpr (!SwapRB) {
        std::memcpy(dst,src,bytes);
    } else {
        std::size_t p=0;
#if defined(_M_X64) || defined(__SSE2__)
        // x64 SSE2 baseline, unaligned rows and exact bounded 4-pixel chunks.
        const __m128i rMask=_mm_set1_epi32(0x00ff0000);
        const __m128i bMask=_mm_set1_epi32(0x000000ff);
        const __m128i gaMask=_mm_set1_epi32(static_cast<int>(0xff00ff00u));
        for(;bytes-p>=16;p+=16){
            const auto v=_mm_loadu_si128(reinterpret_cast<const __m128i*>(src+p));
            const auto rb=_mm_or_si128(_mm_srli_epi32(_mm_and_si128(v,rMask),16),
                                        _mm_slli_epi32(_mm_and_si128(v,bMask),16));
            _mm_storeu_si128(reinterpret_cast<__m128i*>(dst+p),_mm_or_si128(rb,_mm_and_si128(v,gaMask)));
        }
#endif
        // Every caller supplies an exact multiple of four bytes. Portable tail.
        for(;p<bytes;p+=4){dst[p]=src[p+2];dst[p+1]=src[p+1];dst[p+2]=src[p];dst[p+3]=src[p+3];}
    }
}

template<bool SwapRB>
inline void CopyStereoImpl(std::uint8_t* dst, const std::uint8_t* src,
                           int srcWidth, int srcHeight, std::size_t srcPitch, int shift) {
    if (!src || srcWidth <= 0 || srcHeight <= 0 || (srcWidth & 1) ||
        srcPitch < std::size_t(srcWidth) * 4) {
        std::memset(dst, 0, kStereoFrameBytes);
        return;
    }
    shift = ClampViewportShift(shift);
    if (srcWidth == kStereoWidth && srcHeight == kStereoHeight && shift == 0) {
        if (srcPitch == kStereoPitch) CopyStereoPixels<SwapRB>(dst, src, kStereoFrameBytes);
        else for (int y = 0; y < kStereoHeight; ++y)
            CopyStereoPixels<SwapRB>(dst + std::size_t(y)*kStereoPitch, src + std::size_t(y)*srcPitch, kStereoPitch);
        return;
    }

    const int srcEyeWidth = srcWidth / 2;
    const int copyH = srcHeight < kEyeHeight ? srcHeight : kEyeHeight;
    const int srcY = (srcHeight - copyH) / 2;
    const int dstY = (kEyeHeight - copyH) / 2;
    if (dstY > 0) std::memset(dst, 0, std::size_t(dstY) * kStereoPitch);
    const int bottomY = dstY + copyH;
    if (bottomY < kEyeHeight) {
        std::memset(dst + std::size_t(bottomY) * kStereoPitch, 0,
                    std::size_t(kEyeHeight - bottomY) * kStereoPitch);
    }
    for (int eye = 0; eye < 2; ++eye) {
        int dstX = (kEyeWidth - srcEyeWidth) / 2 + (eye == 0 ? -shift : shift);
        int srcX = 0;
        int copyW = srcEyeWidth;
        if (dstX < 0) { srcX = -dstX; copyW += dstX; dstX = 0; }
        if (dstX + copyW > kEyeWidth) copyW = kEyeWidth - dstX;
        if (copyW <= 0) {
            for (int y = 0; y < copyH; ++y) {
                auto* dstEye = dst + std::size_t(dstY + y) * kStereoPitch + std::size_t(eye * kEyeWidth) * 4;
                std::memset(dstEye, 0, std::size_t(kEyeWidth) * 4);
            }
            continue;
        }
        const int leftPadBytes = dstX * 4;
        const int rightStart = dstX + copyW;
        const int rightPadBytes = (kEyeWidth - rightStart) * 4;
        const std::size_t copyBytes = std::size_t(copyW) * 4;
        for (int y = 0; y < copyH; ++y) {
            const auto* srcRow = src + std::size_t(srcY + y) * srcPitch + std::size_t(eye * srcEyeWidth + srcX) * 4;
            auto* dstEye = dst + std::size_t(dstY + y) * kStereoPitch + std::size_t(eye * kEyeWidth) * 4;
            if (leftPadBytes > 0) std::memset(dstEye, 0, std::size_t(leftPadBytes));
            CopyStereoPixels<SwapRB>(dstEye + leftPadBytes, srcRow, copyBytes);
            if (rightPadBytes > 0) std::memset(dstEye + std::size_t(rightStart) * 4, 0, std::size_t(rightPadBytes));
        }
    }
}

inline void CopyStereoRgba(std::uint8_t* dst,const std::uint8_t* src,
                           int srcWidth,int srcHeight,std::size_t srcPitch,int shift) {
    CopyStereoImpl<false>(dst,src,srcWidth,srcHeight,srcPitch,shift);
}

inline void CopyStereoBgraAsRgba(std::uint8_t* dst,const std::uint8_t* src,
                                 int srcWidth,int srcHeight,std::size_t srcPitch,int shift) {
    CopyStereoImpl<true>(dst,src,srcWidth,srcHeight,srcPitch,shift);
}

inline void DrawStereoCamera(std::uint8_t* dst, const std::uint8_t* camera, bool pip) {
    if (!camera) {
        if (!pip) std::memset(dst, 0, kStereoFrameBytes);
        return;
    }
    if (!pip) {
        if constexpr (kCameraFullY > 0) std::memset(dst, 0, std::size_t(kCameraFullY) * kStereoPitch);
        constexpr int bottomY = kCameraFullY + kCameraFullHeight;
        if constexpr (bottomY < kEyeHeight) {
            std::memset(dst + std::size_t(bottomY) * kStereoPitch, 0,
                        std::size_t(kEyeHeight - bottomY) * kStereoPitch);
        }
        int srcX[kCameraFullWidth];
        for (int x = 0; x < kCameraFullWidth; ++x) srcX[x] = (x * kCameraWidth / kCameraFullWidth) * 4;
        for (int y = 0; y < kCameraFullHeight; ++y) {
            const auto* srcRow = camera + std::size_t(y * kCameraHeight / kCameraFullHeight) * kCameraWidth * 4;
            auto* left = dst + std::size_t(kCameraFullY + y) * kStereoPitch;
            auto* right = left + kEyeWidth * 4;
            for (int x = 0; x < kCameraFullWidth; ++x) {
                const auto* p = srcRow + srcX[x];
                std::uint8_t px[4] = { p[0], p[1], p[2], 255 };
                std::memcpy(left + x * 4, px, 4);
                std::memcpy(right + x * 4, px, 4);
            }
        }
        return;
    }
    static constexpr std::uint8_t kBorder[4] = { 0, 242, 254, 255 };
    int srcX[kCameraPipWidth];
    for (int x = 0; x < kCameraPipWidth; ++x) srcX[x] = (x * kCameraWidth / kCameraPipWidth) * 4;
    for (int y = 0; y < kCameraPipHeight; ++y) {
        auto* left = dst + std::size_t(kCameraPipY + y) * kStereoPitch + kCameraPipX * 4;
        auto* right = left + kEyeWidth * 4;
        if (y < 2 || y >= kCameraPipHeight - 2) {
            for (int x = 0; x < kCameraPipWidth; ++x) {
                std::memcpy(left + x * 4, kBorder, 4);
                std::memcpy(right + x * 4, kBorder, 4);
            }
            continue;
        }
        const auto* srcRow = camera + std::size_t(y * kCameraHeight / kCameraPipHeight) * kCameraWidth * 4;
        for (int x = 0; x < 2; ++x) {
            std::memcpy(left + x * 4, kBorder, 4);
            std::memcpy(right + x * 4, kBorder, 4);
        }
        for (int x = 2; x < kCameraPipWidth - 2; ++x) {
            const auto* p = srcRow + srcX[x];
            std::memcpy(left + x * 4, p, 4);
            std::memcpy(right + x * 4, p, 4);
        }
        for (int x = kCameraPipWidth - 2; x < kCameraPipWidth; ++x) {
            std::memcpy(left + x * 4, kBorder, 4);
            std::memcpy(right + x * 4, kBorder, 4);
        }
    }
}
} // namespace vrfusion
