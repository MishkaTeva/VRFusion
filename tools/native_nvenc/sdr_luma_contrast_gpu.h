#pragma once

#include "sdr_luma_contrast.h"

#include <d3dcompiler.h>
#include <wrl/client.h>
#include <cmath>
#include <cstdint>
#include <string>

#pragma comment(lib, "d3dcompiler.lib")

namespace vrfusion_native::sdr_luma_contrast {

// Typed 16-byte-aligned constant buffer layout matching HLSL cbuffer Params.
// Carries the FULL 64-bit generation (low/high 32-bit halves) so high-word
// mismatches like 0x100000007 vs 0x200000007 are never truncated away.
struct alignas(16) GpuParams {
    uint32_t width = 0;
    uint32_t height = 0;
    uint32_t enabled = 0;
    uint32_t generationLo = 0;
    uint32_t generationHi = 0;
    uint32_t expectedGenLo = 0;
    uint32_t expectedGenHi = 0;
    int32_t maxDeltaInt = 0;
    float strength = 0.0f;
    float edgeThreshold = 0.0f;
    float maskInnerRadius = 0.0f;
    float maskOuterRadius = 1.5f;
};
static_assert(sizeof(GpuParams) == 48u, "HLSL cbuffer Params must be 48 bytes (3x16)");

// Validate full 64-bit generation and all SDR/format/range gates BEFORE packing
// GPU constants. On any rejection or strength == 0, out.enabled stays 0 (bypass).
inline RejectReason PackGpuParams(const Config& cfg, const FrameMeta& meta, GpuParams& out) {
    out = GpuParams{};
    out.width = meta.width;
    out.height = meta.height;
    out.generationLo = static_cast<uint32_t>(meta.generation & 0xFFFFFFFFu);
    out.generationHi = static_cast<uint32_t>(meta.generation >> 32u);
    out.expectedGenLo = static_cast<uint32_t>(cfg.generation & 0xFFFFFFFFu);
    out.expectedGenHi = static_cast<uint32_t>(cfg.generation >> 32u);

    const RejectReason reason = Validate(cfg, meta);
    if (reason != RejectReason::None) {
        return reason;
    }
    if (cfg.strength == 0.0f) {
        return RejectReason::None; // Valid bypass (enabled remains 0).
    }
    out.enabled = 1u;
    out.maxDeltaInt = MaxDeltaIntLimit(cfg.maxDelta);
    out.strength = cfg.strength;
    out.edgeThreshold = cfg.edgeThreshold;
    out.maskInnerRadius = cfg.maskInnerRadius;
    out.maskOuterRadius = cfg.maskOuterRadius;
    return RejectReason::None;
}

// Source-compatible HLSL cs_5_0 compute shader for DXGI_FORMAT_R8G8B8A8_UNORM
// SDR stereo frames (matches gpu_stream_protocol.h::kFormat = 28 and consumer.cpp).
//
// Runtime status: OFF by default. Isolated D3D11 parity was verified; the
// separate explicit experimental consumer path still needs live NVENC p99,
// VBV impact and optical A/B validation before any default use.
// Never reads across the stereo seam, checks full 64-bit generation match, uses
// exact integer BT.709 luma10k (2126, 7152, 722) post-quantization bounds so a
// single integer shift dInt guarantees ZERO overshoot/ringing after 8-bit rounding
// and exact BT.709 Cb/Cr chroma preservation, and copies alpha unchanged.
inline constexpr char kHlslShaderSource[] = R"(
Texture2D<float4> src : register(t0);
RWTexture2D<unorm float4> dst : register(u0);

cbuffer Params : register(b0) {
    uint Width;
    uint Height;
    uint Enabled;
    uint GenerationLo;
    uint GenerationHi;
    uint ExpectedGenLo;
    uint ExpectedGenHi;
    int MaxDeltaInt;
    float Strength;
    float EdgeThreshold;
    float MaskInnerRadius;
    float MaskOuterRadius;
};

int3 ToRgb8(float3 rgb) {
    return (int3)round(saturate(rgb) * 255.0);
}

int Luma10k(int3 rgb8) {
    return 2126 * rgb8.r + 7152 * rgb8.g + 722 * rgb8.b;
}

// Sign-aware round-half-away-from-zero matching C++ RoundHalfAway exactly
// (avoids HLSL round() banker's rounding divergence on +/-0.5 ties).
int RoundHalfAway(float v) {
    float a = abs(v);
    float f = floor(a);
    int r = (int)f + ((a - f) >= 0.5 ? 1 : 0);
    return (v < 0.0) ? -r : r;
}

float SoftEdgeWeight(float edge0, float edge1, float x) {
    if (edge1 <= edge0) return x >= edge1 ? 1.0 : 0.0;
    float t = saturate((x - edge0) / (edge1 - edge0));
    return t * t * (3.0 - 2.0 * t);
}

float EyeMaskWeight(uint x, uint y) {
    if (MaskOuterRadius >= 1.499 && MaskInnerRadius <= 0.0) return 1.0;
    if (MaskOuterRadius >= 1.499 && MaskInnerRadius >= MaskOuterRadius) return 1.0;
    uint halfW = Width >> 1;
    uint eyeStart = (x < halfW) ? 0u : halfW;
    float localX = (float)(x - eyeStart);
    float nx = ((localX + 0.5) / (float)halfW) * 2.0 - 1.0;
    float ny = (((float)y + 0.5) / (float)Height) * 2.0 - 1.0;
    float dist = sqrt(nx * nx + ny * ny);
    if (dist <= MaskInnerRadius) return 1.0;
    if (dist >= MaskOuterRadius) return 0.0;
    return 1.0 - SoftEdgeWeight(MaskInnerRadius, MaskOuterRadius, dist);
}

[numthreads(16, 16, 1)]
void Main(uint3 id : SV_DispatchThreadID) {
    uint x = id.x;
    uint y = id.y;
    if (x >= Width || y >= Height) return;

    float4 center = src.Load(int3(x, y, 0));
    bool genValid = ((ExpectedGenLo | ExpectedGenHi) != 0u) &&
                    (GenerationLo == ExpectedGenLo) &&
                    (GenerationHi == ExpectedGenHi);
    if (Enabled == 0u || !genValid || Strength <= 0.0 ||
        Width < 4u || Height < 2u || (Width & 1u) != 0u) {
        dst[uint2(x, y)] = center;
        return;
    }

    uint halfW = Width >> 1;
    bool rightEye = (x >= halfW);
    uint eyeMinX = rightEye ? halfW : 0u;
    uint eyeMaxX = rightEye ? (Width - 1u) : (halfW - 1u);
    uint xL = (x > eyeMinX) ? (x - 1u) : eyeMinX;
    uint xR = (x < eyeMaxX) ? (x + 1u) : eyeMaxX;
    uint yU = (y > 0u) ? (y - 1u) : 0u;
    uint yD = (y + 1u < Height) ? (y + 1u) : (Height - 1u);

    int3 c8 = ToRgb8(center.rgb);
    int lc = Luma10k(c8);
    int ll = Luma10k(ToRgb8(src.Load(int3(xL, y, 0)).rgb));
    int lr = Luma10k(ToRgb8(src.Load(int3(xR, y, 0)).rgb));
    int lu = Luma10k(ToRgb8(src.Load(int3(x, yU, 0)).rgb));
    int ld = Luma10k(ToRgb8(src.Load(int3(x, yD, 0)).rgb));

    int lMin = min(lc, min(min(ll, lr), min(lu, ld)));
    int lMax = max(lc, max(max(ll, lr), max(lu, ld)));
    float contrast = (float)(lMax - lMin) * (1.0 / (255.0 * 10000.0));
    float avg10k = 0.25 * (float)(ll + lr + lu + ld);
    float detail255 = ((float)lc - avg10k) * (1.0 / 10000.0);

    float edgeW = SoftEdgeWeight(EdgeThreshold, min(1.0, EdgeThreshold + 0.06), contrast);
    float maskW = EyeMaskWeight(x, y);
    int rawDeltaInt = RoundHalfAway(Strength * edgeW * maskW * detail255);

    int dMinLuma = -(int)(((uint)(lc - lMin)) / 10000u);
    int dMaxLuma = (int)(((uint)(lMax - lc)) / 10000u);
    int minCh = min(c8.r, min(c8.g, c8.b));
    int maxCh = max(c8.r, max(c8.g, c8.b));
    int dMin = max(-MaxDeltaInt, max(dMinLuma, -minCh));
    int dMax = min(MaxDeltaInt, min(dMaxLuma, 255 - maxCh));
    int dInt = clamp(rawDeltaInt, dMin, dMax);

    int3 out8 = c8 + dInt;
    dst[uint2(x, y)] = float4((float3)out8 * (1.0 / 255.0), center.a);
}
)";

// Pure CPU HLSL bytecode compilation check (does NOT create any D3D11 device or touch any GPU).
inline bool CompileHlslBytecode(Microsoft::WRL::ComPtr<ID3DBlob>& outCode, std::string& outError) {
    Microsoft::WRL::ComPtr<ID3DBlob> err;
    const HRESULT hr = D3DCompile(
        kHlslShaderSource,
        sizeof(kHlslShaderSource) - 1,
        "sdr_luma_contrast.hlsl",
        nullptr,
        nullptr,
        "Main",
        "cs_5_0",
        D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_WARNINGS_ARE_ERRORS,
        0,
        &outCode,
        &err);
    if (FAILED(hr)) {
        if (err && err->GetBufferSize() > 0) {
            outError.assign(static_cast<const char*>(err->GetBufferPointer()), err->GetBufferSize());
        } else {
            outError = "D3DCompile failed HRESULT=" + std::to_string(static_cast<unsigned>(hr));
        }
        return false;
    }
    outError.clear();
    return outCode && outCode->GetBufferSize() > 0;
}

} // namespace vrfusion_native::sdr_luma_contrast
