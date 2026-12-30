#pragma once

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>

namespace vrfusion_native::sdr_luma_contrast {

// Matches driver_vrfusion/src/gpu_stream_protocol.h::kFormat.
constexpr uint32_t kExpectedRgba8Format = 28u; // DXGI_FORMAT_R8G8B8A8_UNORM
constexpr float kMaxStrengthHypothesis = 0.40f;
constexpr float kDefaultEdgeThreshold = 0.03f;
constexpr float kEdgeRampWidth = 0.06f;
constexpr float kMaxDeltaCap = 0.25f;
constexpr float kDefaultMaxDelta = 0.12f;

// BT.709 limited/full luma weights matching consumer.cpp SDR VUI (BT.709 matrix).
constexpr float kLumaR = 0.2126f;
constexpr float kLumaG = 0.7152f;
constexpr float kLumaB = 0.0722f;

enum class Mode {
    SdrH264,
    SdrHevc,
    Sdr10,
    Hdr10,
    Hlg,
    Hdr10Plus,
    DoviP81,
    Unknown,
};

enum class RejectReason {
    None,
    Disabled,
    UnsupportedMode,
    InvalidFormat,
    InvalidDimensions,
    InvalidStride,
    InvalidGeneration,
    InvalidStrength,
    InvalidThreshold,
    InvalidEyeMask,
    StaleFrame,
    BlackStandby,
    InvalidBuffer,
    NonFinite,
};

struct Config {
    bool enabled = false; // Strictly opt-in OFF by default.
    float strength = 0.0f; // Hypothesis range: [0.0, 0.40].
    float edgeThreshold = kDefaultEdgeThreshold; // [0.0, 1.0].
    float maxDelta = kDefaultMaxDelta; // [0.0, 0.25].
    float maskInnerRadius = 0.0f; // Per-eye normalized radius; full weight inside.
    float maskOuterRadius = 1.5f; // Per-eye normalized radius; 1.5 covers eye corners uniformly.
    uint64_t generation = 0; // Full 64-bit generation matching gpu_stream_protocol.h::State::generation.
    uint32_t expectedFormat = kExpectedRgba8Format;
};

struct FrameMeta {
    Mode mode = Mode::Unknown;
    uint32_t width = 0;
    uint32_t height = 0;
    uint32_t rowStrideBytes = 0;
    uint32_t format = 0;
    uint64_t generation = 0;
    uint64_t sequence = 0;
    bool stale = false;
    bool isStandbyBlack = false;
};

struct ProcessResult {
    bool applied = false; // True only when enhancement actively ran (bypass => false).
    bool bypassed = false; // True when output is a verified byte-exact copy of input.
    RejectReason reason = RejectReason::Disabled;
    float maxAppliedDelta = 0.0f;
    uint64_t pixelsModified = 0;
};

inline bool IsSdr8BitMode(Mode mode) {
    return mode == Mode::SdrH264 || mode == Mode::SdrHevc;
}

inline RejectReason Validate(const Config& cfg, const FrameMeta& meta) {
    if (!cfg.enabled) return RejectReason::Disabled;
    if (!IsSdr8BitMode(meta.mode)) return RejectReason::UnsupportedMode;
    if (cfg.expectedFormat != kExpectedRgba8Format || meta.format != kExpectedRgba8Format) {
        return RejectReason::InvalidFormat;
    }
    if (meta.width < 4u || meta.height < 2u || (meta.width % 2u) != 0u) {
        return RejectReason::InvalidDimensions;
    }
    const uint64_t minStride = static_cast<uint64_t>(meta.width) * 4u;
    if (static_cast<uint64_t>(meta.rowStrideBytes) < minStride) {
        return RejectReason::InvalidStride;
    }
    if (cfg.generation == 0u || meta.generation != cfg.generation) {
        return RejectReason::InvalidGeneration;
    }
    if (meta.stale || meta.sequence == 0u) return RejectReason::StaleFrame;
    if (meta.isStandbyBlack) return RejectReason::BlackStandby;
    if (!std::isfinite(cfg.strength) || !std::isfinite(cfg.edgeThreshold) ||
        !std::isfinite(cfg.maxDelta) || !std::isfinite(cfg.maskInnerRadius) ||
        !std::isfinite(cfg.maskOuterRadius)) {
        return RejectReason::NonFinite;
    }
    if (cfg.strength < 0.0f || cfg.strength > kMaxStrengthHypothesis) {
        return RejectReason::InvalidStrength;
    }
    if (cfg.edgeThreshold < 0.0f || cfg.edgeThreshold > 1.0f ||
        cfg.maxDelta < 0.0f || cfg.maxDelta > kMaxDeltaCap) {
        return RejectReason::InvalidThreshold;
    }
    if (cfg.maskInnerRadius < 0.0f || cfg.maskOuterRadius < cfg.maskInnerRadius ||
        cfg.maskOuterRadius > 1.5f) {
        return RejectReason::InvalidEyeMask;
    }
    return RejectReason::None;
}

inline float Smoothstep(float edge0, float edge1, float x) {
    if (edge1 <= edge0) return x >= edge1 ? 1.0f : 0.0f;
    const float t = std::clamp((x - edge0) / (edge1 - edge0), 0.0f, 1.0f);
    return t * t * (3.0f - 2.0f * t);
}

inline float ComputeLuma(float r, float g, float b) {
    return kLumaR * r + kLumaG * g + kLumaB * b;
}

// Per-eye radial weight strictly symmetric inside each eye's own half-frame.
inline float EyeMaskWeight(uint32_t x, uint32_t y, uint32_t width, uint32_t height,
                           float innerR, float outerR) {
    if (outerR >= 1.499f && innerR >= outerR) return 1.0f;
    const uint32_t halfW = width / 2u;
    const uint32_t eyeStart = (x < halfW) ? 0u : halfW;
    const float localX = static_cast<float>(x - eyeStart);
    const float halfWf = static_cast<float>(halfW);
    const float hf = static_cast<float>(height);
    const float nx = ((localX + 0.5f) / halfWf) * 2.0f - 1.0f;
    const float ny = ((static_cast<float>(y) + 0.5f) / hf) * 2.0f - 1.0f;
    const float dist = std::sqrt(nx * nx + ny * ny);
    if (outerR >= 1.499f && innerR <= 0.0f) return 1.0f;
    if (dist <= innerR) return 1.0f;
    if (dist >= outerR) return 0.0f;
    return 1.0f - Smoothstep(innerR, outerR, dist);
}

// Sign-aware round-half-away-from-zero identical between C++ and HLSL.
// Precondition: finite v in [-255, 255] from the validated luma filter.
// Uses explicit fractional comparison (a - floor(a) >= 0.5) so nextafter(0.5, 0)
// rounds toward zero instead of carrying into 1.0 via (a + 0.5).
inline int32_t RoundHalfAway(float v) {
    const float a = std::fabs(v);
    const float f = std::floor(a);
    const int32_t r = static_cast<int32_t>(f) + ((a - f) >= 0.5f ? 1 : 0);
    return (v < 0.0f) ? -r : r;
}

// Strictly conservative integer shift limit without positive epsilon:
// never permits an integer step k whose exact value k/255 exceeds maxDelta.
inline int32_t MaxDeltaIntLimit(float maxDelta) {
    if (!std::isfinite(maxDelta) || maxDelta <= 0.0f || maxDelta > kMaxDeltaCap) return 0;
    const double scaled = static_cast<double>(maxDelta) * 255.0;
    int32_t k = static_cast<int32_t>(std::floor(scaled));
    if (k > 0 && static_cast<double>(k) > scaled) --k;
    return std::clamp(k, 0, 255);
}

inline bool BuffersOverlap(const uint8_t* src, const uint8_t* dst, uint64_t spanBytes) {
    const uintptr_t s0 = reinterpret_cast<uintptr_t>(src);
    const uintptr_t d0 = reinterpret_cast<uintptr_t>(dst);
    const uintptr_t s1 = s0 + static_cast<uintptr_t>(spanBytes);
    const uintptr_t d1 = d0 + static_cast<uintptr_t>(spanBytes);
    if (s1 < s0 || d1 < d0) return true; // Address-space wrap: fail closed.
    return s0 < d1 && d0 < s1;
}

namespace detail {
inline bool CopyExactGuarded(const uint8_t* src, uint8_t* dst, const FrameMeta& meta, size_t bufferBytes) {
    if (!src || !dst || meta.height == 0u || meta.rowStrideBytes == 0u) return false;
    const uint64_t rowBytes = static_cast<uint64_t>(meta.width) * 4u;
    if (static_cast<uint64_t>(meta.rowStrideBytes) < rowBytes) return false;
    const uint64_t required =
        static_cast<uint64_t>(meta.height - 1u) * meta.rowStrideBytes + rowBytes;
    if (required > bufferBytes || BuffersOverlap(src, dst, required)) return false;
    for (uint32_t y = 0u; y < meta.height; ++y) {
        std::memcpy(dst + static_cast<size_t>(y) * meta.rowStrideBytes,
                    src + static_cast<size_t>(y) * meta.rowStrideBytes,
                    static_cast<size_t>(rowBytes));
    }
    return true;
}
} // namespace detail

inline bool IsAllBlackRgb(const uint8_t* src, const FrameMeta& meta) {
    for (uint32_t y = 0u; y < meta.height; ++y) {
        const uint8_t* row = src + static_cast<size_t>(y) * meta.rowStrideBytes;
        for (uint32_t x = 0u; x < meta.width; ++x) {
            const size_t o = static_cast<size_t>(x) * 4u;
            if (row[o] != 0u || row[o + 1u] != 0u || row[o + 2u] != 0u) return false;
        }
    }
    return true;
}

inline int32_t Luma10k(uint8_t r, uint8_t g, uint8_t b) {
    // Exact integer BT.709 luma scaled by 10000 (2126 + 7152 + 722 = 10000).
    return 2126 * static_cast<int32_t>(r) + 7152 * static_cast<int32_t>(g) +
           722 * static_cast<int32_t>(b);
}

// Standalone portable CPU reference oracle.
// - Rejects null and overlapping src/dst buffers before writing any byte.
// - Never reads across the stereo seam (x is clamped within each eye).
// - Uses one exact integer shift dInt in RGB so post-quantization BT.709 luma
//   stays strictly inside [yMin, yMax] (zero overshoot/ringing after 8-bit rounding)
//   and (R - Y, B - Y) chroma differences remain exact with zero channel clipping.
// - Always copies alpha bit-identically and bypasses bit-exactly when OFF or invalid.
inline ProcessResult ApplyCpuOracle(const Config& cfg, const FrameMeta& meta,
                                    const uint8_t* src, uint8_t* dst, size_t bufferBytes) {
    ProcessResult out{};
    if (!src || !dst || src == dst) {
        out.reason = RejectReason::InvalidBuffer;
        return out;
    }
    if (meta.width == 0u || meta.height == 0u ||
        static_cast<uint64_t>(meta.rowStrideBytes) < static_cast<uint64_t>(meta.width) * 4u) {
        out.reason = Validate(cfg, meta);
        return out;
    }
    const uint64_t rowBytes = static_cast<uint64_t>(meta.width) * 4u;
    const uint64_t required =
        static_cast<uint64_t>(meta.height - 1u) * meta.rowStrideBytes + rowBytes;
    if (required > bufferBytes || BuffersOverlap(src, dst, required)) {
        out.reason = RejectReason::InvalidBuffer;
        return out;
    }
    const RejectReason reason = Validate(cfg, meta);
    if (reason != RejectReason::None) {
        out.reason = reason;
        out.bypassed = detail::CopyExactGuarded(src, dst, meta, bufferBytes);
        return out;
    }
    if (cfg.strength == 0.0f) {
        out.reason = RejectReason::None;
        out.bypassed = detail::CopyExactGuarded(src, dst, meta, bufferBytes);
        return out;
    }
    if (IsAllBlackRgb(src, meta)) {
        out.reason = RejectReason::BlackStandby;
        out.bypassed = detail::CopyExactGuarded(src, dst, meta, bufferBytes);
        return out;
    }

    auto readPx = [&](uint32_t x, uint32_t y, uint8_t& r, uint8_t& g, uint8_t& b) {
        const size_t o = static_cast<size_t>(y) * meta.rowStrideBytes + static_cast<size_t>(x) * 4u;
        r = src[o];
        g = src[o + 1u];
        b = src[o + 2u];
    };

    const int32_t dMaxLimit = MaxDeltaIntLimit(cfg.maxDelta);
    const uint32_t halfW = meta.width / 2u;
    for (uint32_t y = 0u; y < meta.height; ++y) {
        const uint32_t yUp = (y > 0u) ? (y - 1u) : 0u;
        const uint32_t yDn = (y + 1u < meta.height) ? (y + 1u) : (meta.height - 1u);
        uint8_t* dstRow = dst + static_cast<size_t>(y) * meta.rowStrideBytes;
        const uint8_t* srcRow = src + static_cast<size_t>(y) * meta.rowStrideBytes;

        for (uint32_t x = 0u; x < meta.width; ++x) {
            const bool rightEye = x >= halfW;
            const uint32_t eyeMinX = rightEye ? halfW : 0u;
            const uint32_t eyeMaxX = rightEye ? (meta.width - 1u) : (halfW - 1u);
            const uint32_t xL = (x > eyeMinX) ? (x - 1u) : eyeMinX;
            const uint32_t xR = (x < eyeMaxX) ? (x + 1u) : eyeMaxX;

            uint8_t r = 0, g = 0, b = 0;
            uint8_t lr = 0, lg = 0, lb = 0;
            uint8_t rr = 0, rg = 0, rb = 0;
            uint8_t ur = 0, ug = 0, ub = 0;
            uint8_t dr = 0, dg = 0, db = 0;
            readPx(x, y, r, g, b);
            readPx(xL, y, lr, lg, lb);
            readPx(xR, y, rr, rg, rb);
            readPx(x, yUp, ur, ug, ub);
            readPx(x, yDn, dr, dg, db);

            const int32_t lc = Luma10k(r, g, b);
            const int32_t ll = Luma10k(lr, lg, lb);
            const int32_t lrL = Luma10k(rr, rg, rb);
            const int32_t lu = Luma10k(ur, ug, ub);
            const int32_t ld = Luma10k(dr, dg, db);

            const int32_t lMin = std::min({lc, ll, lrL, lu, ld});
            const int32_t lMax = std::max({lc, ll, lrL, lu, ld});
            const float invScale = 1.0f / (255.0f * 10000.0f);
            const float contrast = static_cast<float>(lMax - lMin) * invScale;
            const float avg10k = 0.25f * static_cast<float>(ll + lrL + lu + ld);
            const float detail255 = (static_cast<float>(lc) - avg10k) * (1.0f / 10000.0f);

            const float edgeW = Smoothstep(cfg.edgeThreshold,
                                           std::min(1.0f, cfg.edgeThreshold + kEdgeRampWidth),
                                           contrast);
            const float maskW = EyeMaskWeight(x, y, meta.width, meta.height,
                                              cfg.maskInnerRadius, cfg.maskOuterRadius);
            const int32_t rawDeltaInt =
                RoundHalfAway(cfg.strength * edgeW * maskW * detail255);

            // Strict post-quantization bounds:
            //   1. Exact integer BT.709 luma [lMin, lMax] (no overshoot/ringing).
            //   2. Per-channel headroom [0, 255] (zero clipping, exact Cb/Cr invariance).
            //   3. Configured symmetric maxDelta limit.
            const int32_t dMinLuma = -((lc - lMin) / 10000);
            const int32_t dMaxLuma = (lMax - lc) / 10000;
            const int32_t minCh = std::min({static_cast<int32_t>(r), static_cast<int32_t>(g),
                                            static_cast<int32_t>(b)});
            const int32_t maxCh = std::max({static_cast<int32_t>(r), static_cast<int32_t>(g),
                                            static_cast<int32_t>(b)});
            const int32_t dMin = std::max({-dMaxLimit, dMinLuma, -minCh});
            const int32_t dMax = std::min({dMaxLimit, dMaxLuma, 255 - maxCh});
            const int32_t dInt = std::clamp(rawDeltaInt, dMin, dMax);

            const size_t o = static_cast<size_t>(x) * 4u;
            const uint8_t rOut = static_cast<uint8_t>(static_cast<int32_t>(r) + dInt);
            const uint8_t gOut = static_cast<uint8_t>(static_cast<int32_t>(g) + dInt);
            const uint8_t bOut = static_cast<uint8_t>(static_cast<int32_t>(b) + dInt);
            dstRow[o] = rOut;
            dstRow[o + 1u] = gOut;
            dstRow[o + 2u] = bOut;
            dstRow[o + 3u] = srcRow[o + 3u]; // Alpha always exact.

            if (dInt != 0) out.pixelsModified++;
            const float absD = std::fabs(static_cast<float>(dInt) * (1.0f / 255.0f));
            if (absD > out.maxAppliedDelta) out.maxAppliedDelta = absD;
        }
    }
    out.applied = true;
    out.reason = RejectReason::None;
    return out;
}

} // namespace vrfusion_native::sdr_luma_contrast
