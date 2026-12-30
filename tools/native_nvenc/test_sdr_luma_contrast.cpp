#undef NDEBUG
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX

#include "sdr_luma_contrast.h"
#include "sdr_luma_contrast_gpu.h"

#include <cassert>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <fstream>
#include <limits>
#include <string>
#include <vector>

using namespace vrfusion_native::sdr_luma_contrast;

namespace {

void SetPx(std::vector<uint8_t>& buf, uint32_t stride, uint32_t x, uint32_t y,
           uint8_t r, uint8_t g, uint8_t b, uint8_t a = 255) {
    const size_t o = static_cast<size_t>(y) * stride + static_cast<size_t>(x) * 4u;
    buf[o] = r;
    buf[o + 1u] = g;
    buf[o + 2u] = b;
    buf[o + 3u] = a;
}

float ByteLuma(const std::vector<uint8_t>& buf, uint32_t stride, uint32_t x, uint32_t y) {
    const size_t o = static_cast<size_t>(y) * stride + static_cast<size_t>(x) * 4u;
    return ComputeLuma(buf[o] / 255.0f, buf[o + 1u] / 255.0f, buf[o + 2u] / 255.0f);
}

void DrawGlyphPattern(std::vector<uint8_t>& buf, uint32_t w, uint32_t h, uint32_t stride) {
    const uint32_t halfW = w / 2u;
    // Dark slate background with varying alpha to confirm alpha preservation.
    for (uint32_t y = 0; y < h; ++y) {
        for (uint32_t x = 0; x < w; ++x) {
            const uint8_t alpha = static_cast<uint8_t>((x + y) % 256u);
            SetPx(buf, stride, x, y, 28, 30, 36, alpha);
        }
    }
    // Identical colored 1-2 px strokes in both eyes (red, green, blue, cyan, yellow, white).
    const uint8_t colors[6][3] = {
        {210, 72, 72}, {72, 200, 96}, {88, 128, 224},
        {64, 198, 212}, {222, 204, 70}, {216, 216, 216},
    };
    for (uint32_t eye = 0; eye < 2; ++eye) {
        const uint32_t ox = eye * halfW;
        for (uint32_t c = 0; c < 6; ++c) {
            const uint32_t bx = ox + 8u + c * 18u;
            const uint32_t by = 8u;
            const uint32_t thickness = (c % 2u == 0u) ? 1u : 2u;
            if (bx + 12u >= ox + halfW || by + 20u >= h) continue;
            // Vertical stroke.
            for (uint32_t dy = 0; dy < 16u; ++dy) {
                for (uint32_t dx = 0; dx < thickness; ++dx) {
                    SetPx(buf, stride, bx + dx, by + dy, colors[c][0], colors[c][1], colors[c][2], 240);
                }
            }
            // Horizontal bars ('E'-like tiny glyph) with realistic anti-aliased fringe pixels.
            for (uint32_t bar = 0; bar < 3u; ++bar) {
                const uint32_t ry = by + bar * 7u;
                for (uint32_t dx = 0; dx < 8u; ++dx) {
                    for (uint32_t dy = 0; dy < thickness; ++dy) {
                        SetPx(buf, stride, bx + dx, ry + dy, colors[c][0], colors[c][1], colors[c][2], 240);
                    }
                    // Soft 1px vertical anti-aliasing shoulder (mimics rasterized/downscaled UI text).
                    if (ry > 0u) {
                        SetPx(buf, stride, bx + dx, ry - 1u,
                              static_cast<uint8_t>((28 * 3 + colors[c][0]) / 4),
                              static_cast<uint8_t>((30 * 3 + colors[c][1]) / 4),
                              static_cast<uint8_t>((36 * 3 + colors[c][2]) / 4), 240);
                    }
                    if (ry + thickness < h) {
                        SetPx(buf, stride, bx + dx, ry + thickness,
                              static_cast<uint8_t>((28 + colors[c][0] * 3) / 4),
                              static_cast<uint8_t>((30 + colors[c][1] * 3) / 4),
                              static_cast<uint8_t>((36 + colors[c][2] * 3) / 4), 240);
                    }
                }
            }
            // Soft 1px left/right anti-aliasing shoulders along the vertical stem.
            for (uint32_t dy = 0; dy < 16u; ++dy) {
                if (bx > ox) {
                    SetPx(buf, stride, bx - 1u, by + dy,
                          static_cast<uint8_t>((28 * 2 + colors[c][0]) / 3),
                          static_cast<uint8_t>((30 * 2 + colors[c][1]) / 3),
                          static_cast<uint8_t>((36 * 2 + colors[c][2]) / 3), 240);
                }
                if (bx + thickness + 1u < ox + halfW) {
                    SetPx(buf, stride, bx + thickness, by + dy,
                          static_cast<uint8_t>((28 + colors[c][0] * 2) / 3),
                          static_cast<uint8_t>((30 + colors[c][1] * 2) / 3),
                          static_cast<uint8_t>((36 + colors[c][2] * 2) / 3), 240);
                }
            }
        }
        // Subtle horizontal gradient band inside lower half.
        for (uint32_t y = h / 2u; y < h - 4u; ++y) {
            for (uint32_t x = ox + 4u; x < ox + halfW - 4u; ++x) {
                const uint8_t v = static_cast<uint8_t>(20u + (x - ox) * 140u / halfW);
                SetPx(buf, stride, x, y, v, v, static_cast<uint8_t>(v + 12u), 255);
            }
        }
    }
}

float RmsEdgeGradient(const std::vector<uint8_t>& buf, uint32_t w, uint32_t h, uint32_t stride) {
    double sumSq = 0.0;
    uint64_t count = 0;
    const uint32_t halfW = w / 2u;
    for (uint32_t y = 0; y < h / 2u; ++y) {
        for (uint32_t x = 1; x < w; ++x) {
            if (x == halfW) continue; // never measure across seam
            const double dx = ByteLuma(buf, stride, x, y) - ByteLuma(buf, stride, x - 1u, y);
            sumSq += dx * dx;
            count++;
        }
        if (y > 0u) {
            for (uint32_t x = 0; x < w; ++x) {
                const double dy = ByteLuma(buf, stride, x, y) - ByteLuma(buf, stride, x, y - 1u);
                sumSq += dy * dy;
                count++;
            }
        }
    }
    return count ? static_cast<float>(std::sqrt(sumSq / static_cast<double>(count))) : 0.0f;
}

void TestBypassAndValidation() {
    const uint32_t w = 128, h = 64, stride = w * 4u;
    std::vector<uint8_t> src(static_cast<size_t>(stride) * h);
    std::vector<uint8_t> dst(src.size(), 0xAA);
    DrawGlyphPattern(src, w, h, stride);

    FrameMeta meta{};
    meta.mode = Mode::SdrHevc;
    meta.width = w;
    meta.height = h;
    meta.rowStrideBytes = stride;
    meta.format = kExpectedRgba8Format;
    meta.generation = 7;
    meta.sequence = 1;

    Config off{};
    auto r = ApplyCpuOracle(off, meta, src.data(), dst.data(), dst.size());
    assert(!r.applied && r.bypassed && r.reason == RejectReason::Disabled);
    assert(dst == src);

    Config zero{};
    zero.enabled = true;
    zero.strength = 0.0f;
    zero.generation = 7;
    r = ApplyCpuOracle(zero, meta, src.data(), dst.data(), dst.size());
    assert(!r.applied && r.bypassed && r.reason == RejectReason::None);
    assert(dst == src);

    // Every non-SDR-8bit mode must be strictly rejected and bypassed.
    Config on{};
    on.enabled = true;
    on.strength = 0.30f;
    on.generation = 7;
    for (Mode m : {Mode::Sdr10, Mode::Hdr10, Mode::Hlg, Mode::Hdr10Plus, Mode::DoviP81, Mode::Unknown}) {
        FrameMeta bad = meta;
        bad.mode = m;
        dst.assign(dst.size(), 0x55);
        r = ApplyCpuOracle(on, bad, src.data(), dst.data(), dst.size());
        assert(!r.applied && r.bypassed && r.reason == RejectReason::UnsupportedMode);
        assert(dst == src);
    }

    // Wrong format, generation, stale, standby black, bad dims/stride, NaN/Inf/range.
    {
        FrameMeta bad = meta; bad.format = 87;
        assert(ApplyCpuOracle(on, bad, src.data(), dst.data(), dst.size()).reason == RejectReason::InvalidFormat);
        bad = meta; bad.generation = 8;
        assert(ApplyCpuOracle(on, bad, src.data(), dst.data(), dst.size()).reason == RejectReason::InvalidGeneration);
        bad = meta; bad.stale = true;
        assert(ApplyCpuOracle(on, bad, src.data(), dst.data(), dst.size()).reason == RejectReason::StaleFrame);
        bad = meta; bad.sequence = 0;
        assert(ApplyCpuOracle(on, bad, src.data(), dst.data(), dst.size()).reason == RejectReason::StaleFrame);
        bad = meta; bad.isStandbyBlack = true;
        assert(ApplyCpuOracle(on, bad, src.data(), dst.data(), dst.size()).reason == RejectReason::BlackStandby);
        bad = meta; bad.width = 127;
        assert(Validate(on, bad) == RejectReason::InvalidDimensions);
        bad = meta; bad.rowStrideBytes = stride - 4u;
        assert(Validate(on, bad) == RejectReason::InvalidStride);

        Config badCfg = on; badCfg.strength = 0.41f;
        assert(Validate(badCfg, meta) == RejectReason::InvalidStrength);
        badCfg.strength = -0.01f;
        assert(Validate(badCfg, meta) == RejectReason::InvalidStrength);
        badCfg.strength = std::numeric_limits<float>::quiet_NaN();
        assert(Validate(badCfg, meta) == RejectReason::NonFinite);
        badCfg = on; badCfg.maskOuterRadius = 0.1f; badCfg.maskInnerRadius = 0.5f;
        assert(Validate(badCfg, meta) == RejectReason::InvalidEyeMask);
    }

    // Automatic all-black standby detection.
    std::vector<uint8_t> black(src.size(), 0);
    std::vector<uint8_t> blackOut(src.size(), 0xCC);
    r = ApplyCpuOracle(on, meta, black.data(), blackOut.data(), blackOut.size());
    assert(!r.applied && r.bypassed && r.reason == RejectReason::BlackStandby);
    assert(blackOut == black);

    // Full 64-bit generation match/mismatch including high 32 bits (Codex #505.1).
    {
        Config gCfg = on;
        FrameMeta gMeta = meta;
        gCfg.generation = 0x100000007ULL;
        gMeta.generation = 0x100000007ULL;
        GpuParams params{};
        assert(PackGpuParams(gCfg, gMeta, params) == RejectReason::None);
        assert(params.enabled == 1u);
        assert(params.generationLo == 0x00000007u && params.generationHi == 0x00000001u);
        assert(params.expectedGenLo == 0x00000007u && params.expectedGenHi == 0x00000001u);
        assert(ApplyCpuOracle(gCfg, gMeta, src.data(), dst.data(), dst.size()).applied);

        // Low 32 bits equal, high 32 bits differ -> MUST reject and disable GPU shader.
        gMeta.generation = 0x200000007ULL;
        assert(PackGpuParams(gCfg, gMeta, params) == RejectReason::InvalidGeneration);
        assert(params.enabled == 0u);
        assert(params.generationHi == 0x00000002u && params.expectedGenHi == 0x00000001u);
        dst.assign(dst.size(), 0x99);
        r = ApplyCpuOracle(gCfg, gMeta, src.data(), dst.data(), dst.size());
        assert(!r.applied && r.bypassed && r.reason == RejectReason::InvalidGeneration);
        assert(dst == src);

        // High-only nonzero generation (low 32 bits == 0) must still be accepted when matched.
        gCfg.generation = 0x100000000ULL;
        gMeta.generation = 0x100000000ULL;
        assert(PackGpuParams(gCfg, gMeta, params) == RejectReason::None);
        assert(params.enabled == 1u && params.generationLo == 0u && params.generationHi == 1u);
    }

    // Partial overlap rejection in BOTH directions + exact aliasing before any write (Codex #505.3).
    {
        const size_t shift = 16u;
        std::vector<uint8_t> shared(src.size() + shift);
        std::copy(src.begin(), src.end(), shared.begin());
        std::fill(shared.begin() + static_cast<std::ptrdiff_t>(src.size()), shared.end(),
                  static_cast<uint8_t>(0xA5));
        const std::vector<uint8_t> snapshot = shared;

        // Forward overlap: dst starts inside src.
        r = ApplyCpuOracle(on, meta, shared.data(), shared.data() + shift, src.size());
        assert(!r.applied && !r.bypassed && r.reason == RejectReason::InvalidBuffer);
        assert(shared == snapshot);

        // Reverse overlap: src starts inside dst.
        r = ApplyCpuOracle(on, meta, shared.data() + shift, shared.data(), src.size());
        assert(!r.applied && !r.bypassed && r.reason == RejectReason::InvalidBuffer);
        assert(shared == snapshot);

        // Overlap must also reject when disabled (before CopyExact memcpy!).
        r = ApplyCpuOracle(off, meta, shared.data(), shared.data() + shift, src.size());
        assert(!r.applied && !r.bypassed && r.reason == RejectReason::InvalidBuffer);
        assert(shared == snapshot);

        // Exact same pointer.
        r = ApplyCpuOracle(on, meta, shared.data(), shared.data(), src.size());
        assert(!r.applied && !r.bypassed && r.reason == RejectReason::InvalidBuffer);
        assert(shared == snapshot);

        // Internal CopyExactGuarded itself must also refuse overlap in both directions.
        assert(!detail::CopyExactGuarded(shared.data(), shared.data() + shift, meta, src.size()));
        assert(!detail::CopyExactGuarded(shared.data() + shift, shared.data(), meta, src.size()));
        assert(!detail::CopyExactGuarded(shared.data(), shared.data(), meta, src.size()));
        assert(shared == snapshot);
    }

    // Sign-aware RoundHalfAway tie parity + nextafter below 0.5 (GPT #508).
    {
        assert(RoundHalfAway(0.0f) == 0);
        assert(RoundHalfAway(-0.0f) == 0);
        assert(RoundHalfAway(0.5f) == 1);
        assert(RoundHalfAway(-0.5f) == -1);
        assert(RoundHalfAway(1.5f) == 2);
        assert(RoundHalfAway(-1.5f) == -2);
        assert(RoundHalfAway(2.5f) == 3);
        assert(RoundHalfAway(-2.5f) == -3);
        assert(RoundHalfAway(std::nextafter(0.5f, 0.0f)) == 0);
        assert(RoundHalfAway(-std::nextafter(0.5f, 0.0f)) == 0);
    }

    // Conservative MaxDeltaIntLimit without positive epsilon (GPT #508).
    {
        for (int k = 1; k <= 63; ++k) {
            const float exact = static_cast<float>(k) / 255.0f;
            const float justBelow = std::nextafter(exact, 0.0f);
            const int limExact = MaxDeltaIntLimit(exact);
            const int limBelow = MaxDeltaIntLimit(justBelow);
            assert(static_cast<double>(limExact) <= static_cast<double>(exact) * 255.0);
            assert(static_cast<double>(limBelow) <= static_cast<double>(justBelow) * 255.0);
            assert(limExact == k);
            assert(limBelow == k - 1);
        }
        assert(MaxDeltaIntLimit(0.0f) == 0);
        assert(MaxDeltaIntLimit(-0.1f) == 0);
        assert(MaxDeltaIntLimit(std::numeric_limits<float>::quiet_NaN()) == 0);
        assert(MaxDeltaIntLimit(kMaxDeltaCap) == 63);
        assert(MaxDeltaIntLimit(std::nextafter(kMaxDeltaCap, 1.0f)) == 0);
        assert(MaxDeltaIntLimit(std::numeric_limits<float>::max()) == 0);
        assert(MaxDeltaIntLimit(-std::numeric_limits<float>::max()) == 0);
        assert(MaxDeltaIntLimit(std::numeric_limits<float>::infinity()) == 0);
        assert(MaxDeltaIntLimit(-std::numeric_limits<float>::infinity()) == 0);

        Config mCfg = on;
        mCfg.maxDelta = std::nextafter(10.0f / 255.0f, 0.0f);
        GpuParams mp{};
        assert(PackGpuParams(mCfg, meta, mp) == RejectReason::None);
        assert(mp.enabled == 1u && mp.maxDeltaInt == 9);
    }

    // Non-square stride with trailing padding bytes must preserve row padding untouched.
    const uint32_t paddedStride = stride + 16u;
    std::vector<uint8_t> pSrc(static_cast<size_t>(paddedStride) * h, 0x3C);
    std::vector<uint8_t> pDst(pSrc.size(), 0x7E);
    DrawGlyphPattern(pSrc, w, h, paddedStride);
    FrameMeta pMeta = meta;
    pMeta.rowStrideBytes = paddedStride;
    r = ApplyCpuOracle(on, pMeta, pSrc.data(), pDst.data(), pDst.size());
    assert(r.applied && r.reason == RejectReason::None);
    for (uint32_t y = 0; y < h; ++y) {
        for (uint32_t b = stride; b < paddedStride; ++b) {
            assert(pDst[static_cast<size_t>(y) * paddedStride + b] == 0x7E);
        }
    }
}

void TestPerEyeSeamIsolation() {
    const uint32_t w = 64, h = 16, stride = w * 4u, halfW = w / 2u;
    std::vector<uint8_t> srcA(static_cast<size_t>(stride) * h, 0);
    std::vector<uint8_t> srcB(srcA.size(), 0);
    for (uint32_t y = 0; y < h; ++y) {
        for (uint32_t x = 0; x < w; ++x) {
            SetPx(srcA, stride, x, y, 40, 40, 40, 255);
            SetPx(srcB, stride, x, y, 40, 40, 40, 255);
        }
        SetPx(srcA, stride, halfW - 1u, y, 180, 180, 180, 255);
        SetPx(srcB, stride, halfW - 1u, y, 180, 180, 180, 255);
        // Flip entire left border of right eye from black to bright white.
        SetPx(srcA, stride, halfW, y, 0, 0, 0, 255);
        SetPx(srcB, stride, halfW, y, 255, 255, 255, 255);
    }

    Config cfg{};
    cfg.enabled = true;
    cfg.strength = 0.40f;
    cfg.generation = 1;
    FrameMeta meta{Mode::SdrH264, w, h, stride, kExpectedRgba8Format, 1, 1, false, false};

    std::vector<uint8_t> outA(srcA.size()), outB(srcB.size());
    assert(ApplyCpuOracle(cfg, meta, srcA.data(), outA.data(), outA.size()).applied);
    assert(ApplyCpuOracle(cfg, meta, srcB.data(), outB.data(), outB.size()).applied);

    for (uint32_t y = 0; y < h; ++y) {
        for (uint32_t x = 0; x < halfW; ++x) {
            const size_t o = static_cast<size_t>(y) * stride + static_cast<size_t>(x) * 4u;
            assert(outA[o] == outB[o] && outA[o + 1u] == outB[o + 1u] &&
                   outA[o + 2u] == outB[o + 2u] && outA[o + 3u] == outB[o + 3u]);
        }
    }
}

void TestNoRingingChromaAndFlatInvariance() {
    const uint32_t w = 128, h = 64, stride = w * 4u;
    std::vector<uint8_t> src(static_cast<size_t>(stride) * h);
    std::vector<uint8_t> dst(src.size());
    DrawGlyphPattern(src, w, h, stride);

    // Put isolated impulse and saturated edge in lower-right area.
    SetPx(src, stride, 20, 50, 250, 250, 250, 255);
    SetPx(src, stride, 40, 50, 255, 0, 0, 255);
    SetPx(src, stride, 41, 50, 0, 255, 255, 255);

    Config cfg{};
    cfg.enabled = true;
    cfg.strength = 0.40f;
    cfg.generation = 2;
    FrameMeta meta{Mode::SdrHevc, w, h, stride, kExpectedRgba8Format, 2, 10, false, false};

    const auto res = ApplyCpuOracle(cfg, meta, src.data(), dst.data(), dst.size());
    assert(res.applied && res.pixelsModified > 0);
    assert(std::isfinite(res.maxAppliedDelta) && res.maxAppliedDelta <= cfg.maxDelta + 1e-6f);

    const uint32_t halfW = w / 2u;
    float maxChromaDrift = 0.0f;
    for (uint32_t y = 0; y < h; ++y) {
        const uint32_t yU = y > 0 ? y - 1 : 0;
        const uint32_t yD = y + 1 < h ? y + 1 : h - 1;
        for (uint32_t x = 0; x < w; ++x) {
            const size_t o = static_cast<size_t>(y) * stride + static_cast<size_t>(x) * 4u;
            // Exact alpha preservation.
            assert(dst[o + 3u] == src[o + 3u]);

            const bool rightEye = x >= halfW;
            const uint32_t eMin = rightEye ? halfW : 0u;
            const uint32_t eMax = rightEye ? w - 1u : halfW - 1u;
            const uint32_t xL = x > eMin ? x - 1u : eMin;
            const uint32_t xR = x < eMax ? x + 1u : eMax;

            const int32_t lMin = std::min({
                Luma10k(src[o], src[o + 1u], src[o + 2u]),
                Luma10k(src[static_cast<size_t>(y) * stride + xL * 4u],
                        src[static_cast<size_t>(y) * stride + xL * 4u + 1u],
                        src[static_cast<size_t>(y) * stride + xL * 4u + 2u]),
                Luma10k(src[static_cast<size_t>(y) * stride + xR * 4u],
                        src[static_cast<size_t>(y) * stride + xR * 4u + 1u],
                        src[static_cast<size_t>(y) * stride + xR * 4u + 2u]),
                Luma10k(src[static_cast<size_t>(yU) * stride + x * 4u],
                        src[static_cast<size_t>(yU) * stride + x * 4u + 1u],
                        src[static_cast<size_t>(yU) * stride + x * 4u + 2u]),
                Luma10k(src[static_cast<size_t>(yD) * stride + x * 4u],
                        src[static_cast<size_t>(yD) * stride + x * 4u + 1u],
                        src[static_cast<size_t>(yD) * stride + x * 4u + 2u]),
            });
            const int32_t lMax = std::max({
                Luma10k(src[o], src[o + 1u], src[o + 2u]),
                Luma10k(src[static_cast<size_t>(y) * stride + xL * 4u],
                        src[static_cast<size_t>(y) * stride + xL * 4u + 1u],
                        src[static_cast<size_t>(y) * stride + xL * 4u + 2u]),
                Luma10k(src[static_cast<size_t>(y) * stride + xR * 4u],
                        src[static_cast<size_t>(y) * stride + xR * 4u + 1u],
                        src[static_cast<size_t>(y) * stride + xR * 4u + 2u]),
                Luma10k(src[static_cast<size_t>(yU) * stride + x * 4u],
                        src[static_cast<size_t>(yU) * stride + x * 4u + 1u],
                        src[static_cast<size_t>(yU) * stride + x * 4u + 2u]),
                Luma10k(src[static_cast<size_t>(yD) * stride + x * 4u],
                        src[static_cast<size_t>(yD) * stride + x * 4u + 1u],
                        src[static_cast<size_t>(yD) * stride + x * 4u + 2u]),
            });
            const int32_t lOut = Luma10k(dst[o], dst[o + 1u], dst[o + 2u]);
            // STRICT exact integer post-quantization no-overshoot / no-ringing.
            assert(lOut >= lMin && lOut <= lMax);

            const float yc = ByteLuma(src, stride, x, y);
            const float yOut = ByteLuma(dst, stride, x, y);
            // BT.709 chroma difference (R - Y, B - Y) preserved identically (single integer shift).
            const float rIn = src[o] / 255.0f, bIn = src[o + 2u] / 255.0f;
            const float rOut = dst[o] / 255.0f, bOut = dst[o + 2u] / 255.0f;
            const float dCr = std::fabs((rOut - yOut) - (rIn - yc));
            const float dCb = std::fabs((bOut - yOut) - (bIn - yc));
            maxChromaDrift = std::max({maxChromaDrift, dCr, dCb});
        }
    }
    assert(maxChromaDrift <= (1.5f / 255.0f));

    // RMS luma edge gradient (Tenengrad) must strictly improve on anti-aliased colored 1-2px glyphs.
    const float edgeOff = RmsEdgeGradient(src, w, h, stride);
    const float edgeOn = RmsEdgeGradient(dst, w, h, stride);
    assert(edgeOn > edgeOff);

    // Saturated pixels must remain untouched (no channel clipping).
    const size_t redOff = static_cast<size_t>(50) * stride + 40u * 4u;
    assert(dst[redOff] == 255 && dst[redOff + 1u] == 0 && dst[redOff + 2u] == 0);

    // Flat field invariance across monochrome range 0..255 (sample several levels).
    for (int level : {1, 16, 64, 128, 200, 235, 255}) {
        const uint8_t v = static_cast<uint8_t>(level);
        std::vector<uint8_t> flat(static_cast<size_t>(stride) * 16u);
        for (uint32_t i = 0; i < flat.size(); i += 4u) {
            flat[i] = v; flat[i + 1u] = v; flat[i + 2u] = v; flat[i + 3u] = 255;
        }
        std::vector<uint8_t> flatOut(flat.size(), 0);
        FrameMeta fm{Mode::SdrHevc, w, 16u, stride, kExpectedRgba8Format, 2, 11, false, false};
        const auto fr = ApplyCpuOracle(cfg, fm, flat.data(), flatOut.data(), flatOut.size());
        assert(fr.applied && fr.pixelsModified == 0 && flatOut == flat);
    }

    std::printf("METRIC edge_off=%.6f edge_on=%.6f max_chroma_drift_255=%.3f max_dy=%.5f modified=%llu\n",
                edgeOff, edgeOn, maxChromaDrift * 255.0f, res.maxAppliedDelta,
                static_cast<unsigned long long>(res.pixelsModified));
}

void TestPostQuantizationNoOvershootReproducers() {
    const uint32_t w = 16, h = 8, stride = w * 4u;
    Config cfg{};
    cfg.enabled = true;
    cfg.strength = 0.30f;
    cfg.generation = 0x100000007ULL;
    FrameMeta meta{Mode::SdrHevc, w, h, stride, kExpectedRgba8Format, 0x100000007ULL, 5, false, false};

    // Bright reproducer (Codex #505.2):
    // center (128,128,128), one neighbor (131,128,128) -> yMax = 128.6378, 3 black neighbors.
    // Old float lround produced (129,129,129) (> yMax); exact integer shift must stay (128,128,128).
    {
        std::vector<uint8_t> src(static_cast<size_t>(stride) * h, 0);
        std::vector<uint8_t> dst(src.size(), 0);
        const uint32_t cx = 3, cy = 3;
        SetPx(src, stride, cx, cy, 128, 128, 128, 255);
        SetPx(src, stride, cx + 1, cy, 131, 128, 128, 255);
        SetPx(src, stride, cx - 1, cy, 0, 0, 0, 255);
        SetPx(src, stride, cx, cy - 1, 0, 0, 0, 255);
        SetPx(src, stride, cx, cy + 1, 0, 0, 0, 255);
        assert(ApplyCpuOracle(cfg, meta, src.data(), dst.data(), dst.size()).applied);
        const size_t o = static_cast<size_t>(cy) * stride + cx * 4u;
        assert(dst[o] == 128 && dst[o + 1u] == 128 && dst[o + 2u] == 128 && dst[o + 3u] == 255);
    }

    // Dark mirror reproducer (Codex #505.2):
    // center (128,128,128), one neighbor (125,128,128) -> yMin = 127.3622, 3 white neighbors.
    // Must NOT undershoot to (127,127,127); must stay (128,128,128).
    {
        std::vector<uint8_t> src(static_cast<size_t>(stride) * h, 255);
        std::vector<uint8_t> dst(src.size(), 0);
        const uint32_t cx = 3, cy = 3;
        SetPx(src, stride, cx, cy, 128, 128, 128, 255);
        SetPx(src, stride, cx + 1, cy, 125, 128, 128, 255);
        SetPx(src, stride, cx - 1, cy, 255, 255, 255, 255);
        SetPx(src, stride, cx, cy - 1, 255, 255, 255, 255);
        SetPx(src, stride, cx, cy + 1, 255, 255, 255, 255);
        assert(ApplyCpuOracle(cfg, meta, src.data(), dst.data(), dst.size()).applied);
        const size_t o = static_cast<size_t>(cy) * stride + cx * 4u;
        assert(dst[o] == 128 && dst[o + 1u] == 128 && dst[o + 2u] == 128 && dst[o + 3u] == 255);
    }
}

void TestHlslCompileOnly() {
    Microsoft::WRL::ComPtr<ID3DBlob> code;
    std::string error;
    const bool ok = CompileHlslBytecode(code, error);
    if (!ok) {
        std::fprintf(stderr, "HLSL compile failed: %s\n", error.c_str());
    }
    assert(ok && code && code->GetBufferSize() > 0);
    std::printf("HLSL_CS_5_0_COMPILE_OK bytes=%zu\n", code->GetBufferSize());
}

void DumpAbFrames(const char* offPath, const char* onPath) {
    const uint32_t w = 256, h = 128, stride = w * 4u;
    std::vector<uint8_t> src(static_cast<size_t>(stride) * h);
    std::vector<uint8_t> dst(src.size());
    DrawGlyphPattern(src, w, h, stride);
    Config cfg{};
    cfg.enabled = true;
    cfg.strength = 0.30f;
    cfg.generation = 1;
    FrameMeta meta{Mode::SdrH264, w, h, stride, kExpectedRgba8Format, 1, 1, false, false};
    assert(ApplyCpuOracle(cfg, meta, src.data(), dst.data(), dst.size()).applied);

    std::ofstream fOff(offPath, std::ios::binary);
    std::ofstream fOn(onPath, std::ios::binary);
    assert(fOff && fOn);
    fOff.write(reinterpret_cast<const char*>(src.data()), static_cast<std::streamsize>(src.size()));
    fOn.write(reinterpret_cast<const char*>(dst.data()), static_cast<std::streamsize>(dst.size()));
    assert(fOff && fOn);
}

} // namespace

int main(int argc, char** argv) {
    if (argc == 4 && std::string(argv[1]) == "--dump-ab") {
        DumpAbFrames(argv[2], argv[3]);
        return 0;
    }
    TestBypassAndValidation();
    TestPerEyeSeamIsolation();
    TestNoRingingChromaAndFlatInvariance();
    TestPostQuantizationNoOvershootReproducers();
    TestHlslCompileOnly();
    std::printf("SDR_LUMA_CONTRAST_PASS\n");
    return 0;
}
