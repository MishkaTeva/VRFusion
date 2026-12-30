#pragma once

#include "sdr_pip_color_preview.h"

#include <d3dcompiler.h>
#include <wrl/client.h>
#include <cstdint>
#include <string>

#pragma comment(lib, "d3dcompiler.lib")

namespace vrfusion_native::sdr_pip_color {

// Source-compatible HLSL cs_5_0 compute shader for offline compile verification.
// Runtime status: OFF / compile-only candidate. Does NOT create any D3D11
// device, dispatch GPU work, or replace tools/native_nvenc/gpu_hdr.h.
// Uses bounded dimensions (<= 4096x2160, width % 4 == 0), overflow-safe rect
// checks, and identical non-negative RoundHalfAway quantization semantics.
inline constexpr char kPipHlslShaderSource[] = R"(
Texture2D<float4> sceneTex : register(t0);
Texture2D<float4> pipTex : register(t1);
RWTexture2D<uint> yPlane : register(u0);
RWTexture2D<uint2> uvPlane : register(u1);

cbuffer Params : register(b0) {
    uint Width;
    uint Height;
    uint OutputMode;      // 0=SDR10, 1=HDR10_PQ, 2=HLG (3=HDR10+ composite, 4=DV rejected)
    uint PipEnabled;      // 1 only for verified EncodedComposite
    uint PipX;
    uint PipY;
    uint PipW;
    uint PipH;
    float PaperWhiteNits;
    float PipAlpha;
    uint SceneIsSrgb;     // 1=sRGB, 0=BT.709
    uint PipIsSrgb;
    uint SceneLimited;    // 1=Limited, 0=Full
    uint PipLimited;
    uint SceneBt2020;     // 1=BT.2020, 0=BT.709
    uint PipBt2020;
};

uint RoundHalfAwayNonNeg(float v) {
    if (!(v > 0.0)) return 0u;
    float f = floor(v);
    return (uint)f + (((v - f) >= 0.5) ? 1u : 0u);
}

float DecodeRange(float v, uint limited) {
    return limited != 0u ? saturate((v * 255.0 - 16.0) / 219.0) : saturate(v);
}

float SrgbToLin(float v) {
    return v <= 0.04045 ? v / 12.92 : pow(max((v + 0.055) / 1.055, 0.0), 2.4);
}
float LinToSrgb(float v) {
    return v <= 0.0031308 ? v * 12.92 : 1.055 * pow(max(v, 0.0), 1.0 / 2.4) - 0.055;
}
float Bt709ToLin(float v) {
    return v < 0.081 ? v / 4.5 : pow(max((v + 0.099) / 1.099, 0.0), 1.0 / 0.45);
}
float LinToBt709(float v) {
    return v < 0.018 ? v * 4.5 : 1.099 * pow(max(v, 0.0), 0.45) - 0.099;
}

float3 ToBt2020(float3 v) {
    return float3(
        dot(v, float3(0.627404, 0.329283, 0.0433136)),
        dot(v, float3(0.069097, 0.919540, 0.0113612)),
        dot(v, float3(0.0163916, 0.0880132, 0.895595)));
}
float3 ToBt709(float3 v) {
    return saturate(float3(
        dot(v, float3(1.660491, -0.587641, -0.072850)),
        dot(v, float3(-0.124550, 1.132900, -0.008349)),
        dot(v, float3(-0.018151, -0.100579, 1.118730))));
}

float PqOetf(float c) {
    c = max(c, 0.0);
    if (c == 0.0) return 0.0;
    float x = pow(c, 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * x) / (1.0 + 18.6875 * x), 78.84375);
}

float HlgOetf(float v) {
    return v <= 1.0 / 12.0 ? sqrt(3.0 * max(v, 0.0)) : 0.17883277 * log(12.0 * v - 0.28466892) + 0.55991073;
}

float3 DecodePixel(float3 raw, uint isSrgb, uint limited, uint isBt2020, bool targetBt2020) {
    float3 r = float3(DecodeRange(raw.r, limited), DecodeRange(raw.g, limited), DecodeRange(raw.b, limited));
    float3 lin = isSrgb != 0u
        ? float3(SrgbToLin(r.r), SrgbToLin(r.g), SrgbToLin(r.b))
        : float3(Bt709ToLin(r.r), Bt709ToLin(r.g), Bt709ToLin(r.b));
    if (targetBt2020 && isBt2020 == 0u) return ToBt2020(lin);
    if (!targetBt2020 && isBt2020 != 0u) return ToBt709(lin);
    return lin;
}

float3 EvalPixel(uint2 p) {
    bool targetBt2020 = (OutputMode != 0u);
    float3 lin = DecodePixel(sceneTex.Load(int3(p, 0)).rgb, SceneIsSrgb, SceneLimited, SceneBt2020, targetBt2020);
    uint halfW = Width >> 1;
    bool pipSafe = (PipEnabled != 0u) && (OutputMode <= 2u) && (PipAlpha > 0.0) &&
                   (PipW > 0u) && (PipH > 0u) &&
                   (PipX < Width) && (PipW <= (Width - PipX)) &&
                   (PipY < Height) && (PipH <= (Height - PipY)) &&
                   ((PipX >= halfW) || (PipW <= (halfW - PipX))) &&
                   (((PipX | PipY | PipW | PipH) & 1u) == 0u);
    if (pipSafe && p.x >= PipX && p.x < PipX + PipW && p.y >= PipY && p.y < PipY + PipH) {
        float4 pip = pipTex.Load(int3(p.x - PipX, p.y - PipY, 0));
        float3 pipLin = DecodePixel(pip.rgb, PipIsSrgb, PipLimited, PipBt2020, targetBt2020);
        float a = saturate(PipAlpha * pip.a);
        lin = pipLin * a + lin * (1.0 - a);
    }
    lin = saturate(lin);
    float3 outYcc = float3(0.0, 0.0, 0.0);
    if (OutputMode == 0u) {
        float3 enc = SceneIsSrgb != 0u
            ? float3(LinToSrgb(lin.r), LinToSrgb(lin.g), LinToSrgb(lin.b))
            : float3(LinToBt709(lin.r), LinToBt709(lin.g), LinToBt709(lin.b));
        float y = dot(enc, float3(0.2126, 0.7152, 0.0722));
        outYcc = float3(y, (enc.b - y) / 1.8556, (enc.r - y) / 1.5748);
    } else if (OutputMode == 2u) {
        float3 v = lin * (PaperWhiteNits / 1000.0);
        float lum = dot(v, float3(0.2627, 0.6780, 0.0593));
        v *= lum > 0.0 ? pow(max(lum, 1e-12), -1.0 / 6.0) : 0.0;
        v = float3(HlgOetf(v.r), HlgOetf(v.g), HlgOetf(v.b));
        float y = dot(v, float3(0.2627, 0.6780, 0.0593));
        outYcc = float3(y, (v.b - y) / 1.8814, (v.r - y) / 1.4746);
    } else {
        float3 pq = lin * (PaperWhiteNits / 10000.0);
        pq = float3(PqOetf(pq.r), PqOetf(pq.g), PqOetf(pq.b));
        float y = dot(pq, float3(0.2627, 0.6780, 0.0593));
        outYcc = float3(y, (pq.b - y) / 1.8814, (pq.r - y) / 1.4746);
    }
    return outYcc;
}

[numthreads(16, 16, 1)]
void Main(uint3 id : SV_DispatchThreadID) {
    if (OutputMode > 2u || Width < 4u || Width > 4096u || (Width & 3u) != 0u ||
        Height < 2u || Height > 2160u || (Height & 1u) != 0u) {
        return;
    }
    uint2 p = id.xy * 2;
    if (p.x >= Width || p.y >= Height) return;
    float3 c00 = EvalPixel(p);
    float3 c10 = EvalPixel(p + uint2(1, 0));
    float3 c01 = EvalPixel(p + uint2(0, 1));
    float3 c11 = EvalPixel(p + uint2(1, 1));
    yPlane[p] = RoundHalfAwayNonNeg(clamp(64.0 + 876.0 * c00.x, 64.0, 940.0)) << 6;
    yPlane[p + uint2(1, 0)] = RoundHalfAwayNonNeg(clamp(64.0 + 876.0 * c10.x, 64.0, 940.0)) << 6;
    yPlane[p + uint2(0, 1)] = RoundHalfAwayNonNeg(clamp(64.0 + 876.0 * c01.x, 64.0, 940.0)) << 6;
    yPlane[p + uint2(1, 1)] = RoundHalfAwayNonNeg(clamp(64.0 + 876.0 * c11.x, 64.0, 940.0)) << 6;
    float2 c = (c00.yz + c01.yz) * 0.5;
    uvPlane[id.xy] = uint2(
        RoundHalfAwayNonNeg(clamp(512.0 + 896.0 * c.x, 64.0, 960.0)) << 6,
        RoundHalfAwayNonNeg(clamp(512.0 + 896.0 * c.y, 64.0, 960.0)) << 6);
}
)";

// Pure CPU HLSL bytecode compilation check (zero D3D11 device / GPU dispatch).
inline bool CompilePipHlslBytecode(Microsoft::WRL::ComPtr<ID3DBlob>& outCode,
                                   std::string& outError) {
    Microsoft::WRL::ComPtr<ID3DBlob> err;
    const HRESULT hr = D3DCompile(
        kPipHlslShaderSource,
        sizeof(kPipHlslShaderSource) - 1,
        "sdr_pip_color_preview.hlsl",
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

} // namespace vrfusion_native::sdr_pip_color
