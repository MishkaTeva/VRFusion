#undef NDEBUG
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX

#include "sdr_pip_color_preview.h"
#include "sdr_pip_color_preview_gpu.h"

#include <cassert>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <limits>
#include <string>
#include <vector>

using namespace vrfusion_native::sdr_pip_color;

namespace {

ColorDesc SyntheticSrgbFull() {
    return {Transfer::Srgb, Range::Full, Primaries::Bt709, Provenance::Synthetic};
}

Config BaseConfig(OutputMode mode, uint32_t w = 16u, uint32_t h = 8u) {
    Config c{};
    c.outputMode = mode;
    c.width = w;
    c.height = h;
    c.paperWhiteNits = 203.0;
    c.sceneColor = SyntheticSrgbFull();
    c.pipEnabled = false;
    c.pipPlacement = PipPlacement::ExternalOverlay;
    c.pipColor = SyntheticSrgbFull();
    c.pipRect = {2u, 2u, 4u, 4u};
    c.pipAlpha = 1.0f;
    return c;
}

std::vector<uint8_t> SolidRgba(uint32_t w, uint32_t h, uint8_t r, uint8_t g, uint8_t b, uint8_t a = 255) {
    std::vector<uint8_t> buf(static_cast<size_t>(w) * h * 4u);
    for (size_t i = 0; i < buf.size(); i += 4u) {
        buf[i] = r; buf[i + 1u] = g; buf[i + 2u] = b; buf[i + 3u] = a;
    }
    return buf;
}

// Independent literal mirror of tools/native_nvenc/gpu_hdr.h:21-56 (no shared helpers).
struct GpuHdrOracleYcc { double y, cb, cr; };
double OracleLin(double v) {
    return v <= 0.04045 ? v / 12.92 : std::pow((v + 0.055) / 1.055, 2.4);
}
double OraclePq(double v) {
    double c = std::max(v, 0.0);
    if (c == 0.0) return 0.0;
    double x = std::pow(c * 0.0203, 0.1593017578125);
    return std::pow((0.8359375 + 18.8515625 * x) / (1.0 + 18.6875 * x), 78.84375);
}
double OracleHlg(double v) {
    return v <= 1.0 / 12.0 ? std::sqrt(3.0 * std::max(v, 0.0))
                           : 0.17883277 * std::log(12.0 * v - 0.28466892) + 0.55991073;
}
GpuHdrOracleYcc OracleConvertGpuHdr(uint8_t r8, uint8_t g8, uint8_t b8, int modeFlag) {
    double r = r8 / 255.0, g = g8 / 255.0, b = b8 / 255.0;
    if (modeFlag == 2) {
        double y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        return {y, (b - y) / 1.8556, (r - y) / 1.5748};
    }
    double lr = OracleLin(r), lg = OracleLin(g), lb = OracleLin(b);
    double br = 0.627404 * lr + 0.329283 * lg + 0.0433136 * lb;
    double bg = 0.069097 * lr + 0.919540 * lg + 0.0113612 * lb;
    double bb = 0.0163916 * lr + 0.0880132 * lg + 0.895595 * lb;
    if (modeFlag != 0) {
        br *= 0.203; bg *= 0.203; bb *= 0.203;
        double lum = 0.2627 * br + 0.6780 * bg + 0.0593 * bb;
        double k = lum > 0.0 ? std::pow(lum, -1.0 / 6.0) : 0.0;
        br = OracleHlg(br * k); bg = OracleHlg(bg * k); bb = OracleHlg(bb * k);
    } else {
        br = OraclePq(br); bg = OraclePq(bg); bb = OraclePq(bb);
    }
    double y = 0.2627 * br + 0.6780 * bg + 0.0593 * bb;
    return {y, (bb - y) / 1.8814, (br - y) / 1.4746};
}

void TestBypassGpuHdrParityAndModeGates() {
    const auto scene = SolidRgba(16u, 8u, 120, 80, 200);
    const auto pip = SolidRgba(4u, 4u, 255, 255, 255);

    for (OutputMode m : {OutputMode::Sdr10, OutputMode::Hdr10Pq, OutputMode::Hlg}) {
        Config noPip = BaseConfig(m);
        const auto rNoPip = CompositePreview(noPip, scene.data(), scene.size(), nullptr, 0);
        assert(rNoPip.valid && rNoPip.bypassed && !rNoPip.composed && rNoPip.pipPixelsBlended == 0);
        assert(rNoPip.matchesCurrentGpuHdrBypass);
        assert(rNoPip.previewOnly && !rNoPip.liveEnabled && rNoPip.paperWhiteIsHypothesis);
        assert(!rNoPip.dynamicMetadataVerified && !rNoPip.physicalColorProof);

        const int flag = (m == OutputMode::Sdr10) ? 2 : (m == OutputMode::Hlg ? 1 : 0);
        const auto oracle = OracleConvertGpuHdr(120, 80, 200, flag);
        assert(rNoPip.frame.yPlane[0] ==
               (RoundHalfAwayNonNeg(std::clamp(64.0 + 876.0 * oracle.y, 64.0, 940.0)) << 6u));
        assert(rNoPip.frame.uvPlane[0] ==
               (RoundHalfAwayNonNeg(std::clamp(512.0 + 896.0 * oracle.cb, 64.0, 960.0)) << 6u));
        assert(rNoPip.frame.uvPlane[1] ==
               (RoundHalfAwayNonNeg(std::clamp(512.0 + 896.0 * oracle.cr, 64.0, 960.0)) << 6u));

        if (m == OutputMode::Sdr10) {
            assert(!rNoPip.outputIsHdr && !rNoPip.hdrLabelAllowed);
        } else {
            assert(rNoPip.outputIsHdr && rNoPip.hdrLabelAllowed);
        }

        // Changing shared paperWhiteNits hypothesis must clear matchesCurrentGpuHdrBypass.
        Config altNits = noPip;
        altNits.paperWhiteNits = 250.0;
        const auto rAlt = CompositePreview(altNits, scene.data(), scene.size(), nullptr, 0);
        assert(rAlt.valid && rAlt.bypassed && !rAlt.matchesCurrentGpuHdrBypass);

        // ExternalOverlay with pipEnabled=true still bypasses encoded composite exactly.
        Config ext = noPip;
        ext.pipEnabled = true;
        ext.pipPlacement = PipPlacement::ExternalOverlay;
        const auto rExt = CompositePreview(ext, scene.data(), scene.size(), pip.data(), pip.size());
        assert(rExt.valid && rExt.bypassed && !rExt.composed && rExt.pipPixelsBlended == 0);
        assert(rExt.matchesCurrentGpuHdrBypass);
        assert(rExt.frame.yPlane == rNoPip.frame.yPlane);
        assert(rExt.frame.uvPlane == rNoPip.frame.uvPlane);
    }

    // Dolby Vision MUST be rejected unconditionally (even with pipEnabled == false!).
    for (bool pipOn : {false, true}) {
        for (PipPlacement pl : {PipPlacement::ExternalOverlay, PipPlacement::EncodedComposite}) {
            Config dv = BaseConfig(OutputMode::DoviP81);
            dv.pipEnabled = pipOn;
            dv.pipPlacement = pl;
            const auto r = CompositePreview(dv, scene.data(), scene.size(), pip.data(), pip.size());
            assert(!r.valid && !r.composed && !r.outputIsHdr && !r.hdrLabelAllowed);
            assert(r.reason == RejectReason::DolbyVisionUnsupported);
            assert(r.frame.yPlane.empty() && r.frame.uvPlane.empty());
        }
    }

    // HDR10+ EncodedComposite rejected until composite dynamic metadata is verified.
    {
        Config hp = BaseConfig(OutputMode::Hdr10Plus);
        hp.pipEnabled = true;
        hp.pipPlacement = PipPlacement::EncodedComposite;
        const auto r = CompositePreview(hp, scene.data(), scene.size(), pip.data(), pip.size());
        assert(!r.valid && !r.composed && r.reason == RejectReason::Hdr10PlusCompositeUnverified);

        hp.pipPlacement = PipPlacement::ExternalOverlay;
        const auto rExt = CompositePreview(hp, scene.data(), scene.size(), nullptr, 0);
        assert(rExt.valid && rExt.bypassed && !rExt.composed && !rExt.dynamicMetadataVerified);
    }

    // Invalid PipPlacement, odd half-eye width, huge dimensions, overflowed rect (GPT #524).
    {
        Config c = BaseConfig(OutputMode::Hdr10Pq);
        c.pipEnabled = true;
        c.pipPlacement = static_cast<PipPlacement>(9);
        assert(Validate(c) == RejectReason::InvalidPipPlacement);

        c = BaseConfig(OutputMode::Hdr10Pq, 6u, 4u); // even width, ODD halfW=3!
        assert(Validate(c) == RejectReason::InvalidDimensions);
        c = BaseConfig(OutputMode::Hdr10Pq, 10u, 4u); // even width, ODD halfW=5!
        assert(Validate(c) == RejectReason::InvalidDimensions);

        c = BaseConfig(OutputMode::Hdr10Pq, 8192u, 4320u); // above bounded cap, NO allocation
        const auto rHuge = CompositePreview(c, nullptr, 0, nullptr, 0);
        assert(!rHuge.valid && rHuge.reason == RejectReason::InvalidDimensions);
        assert(rHuge.frame.yPlane.empty() && rHuge.frame.uvPlane.empty());

        c = BaseConfig(OutputMode::Hdr10Pq, UINT32_MAX, 2u);
        assert(Validate(c) == RejectReason::InvalidDimensions);

        c = BaseConfig(OutputMode::Hdr10Pq);
        c.pipEnabled = true; c.pipPlacement = PipPlacement::EncodedComposite;
        c.pipRect = {UINT32_MAX, 0u, 2u, 2u};
        assert(Validate(c) == RejectReason::InvalidPipRect);
    }

    // Unknown / invalid enums and paper-white hypothesis bounds.
    {
        Config c = BaseConfig(OutputMode::Hdr10Pq);
        c.outputMode = OutputMode::Unknown;
        assert(Validate(c) == RejectReason::UnsupportedOutputMode);

        c = BaseConfig(OutputMode::Hdr10Pq);
        c.sceneColor.transfer = Transfer::Unknown;
        assert(Validate(c) == RejectReason::UnknownTransfer);
        c.sceneColor.transfer = static_cast<Transfer>(9);
        assert(Validate(c) == RejectReason::UnknownTransfer);

        c = BaseConfig(OutputMode::Hdr10Pq);
        c.pipEnabled = true; c.pipColor.range = Range::Unknown;
        assert(Validate(c) == RejectReason::UnknownRange);

        c = BaseConfig(OutputMode::Hdr10Pq);
        c.pipEnabled = true; c.pipColor.primaries = static_cast<Primaries>(5);
        assert(Validate(c) == RejectReason::UnknownPrimaries);

        c = BaseConfig(OutputMode::Hdr10Pq);
        c.pipEnabled = true; c.pipColor.provenance = Provenance::Unknown;
        assert(Validate(c) == RejectReason::UnknownProvenance);

        c = BaseConfig(OutputMode::Hdr10Pq);
        c.paperWhiteNits = 79.0;
        assert(Validate(c) == RejectReason::InvalidPaperWhite);
        c.paperWhiteNits = 401.0;
        assert(Validate(c) == RejectReason::InvalidPaperWhite);
        c.paperWhiteNits = std::numeric_limits<double>::quiet_NaN();
        assert(Validate(c) == RejectReason::InvalidPaperWhite);
    }
}

void TestQuantizationHalfTies() {
    assert(RoundHalfAwayNonNeg(-1.0) == 0u);
    assert(RoundHalfAwayNonNeg(0.0) == 0u);
    assert(RoundHalfAwayNonNeg(64.5) == 65u);
    assert(RoundHalfAwayNonNeg(65.5) == 66u);
    assert(RoundHalfAwayNonNeg(512.5) == 513u);
    assert(RoundHalfAwayNonNeg(std::nextafter(64.5, 0.0)) == 64u);
    const double limit = static_cast<double>(UINT32_MAX);
    assert(RoundHalfAwayNonNeg(limit) == UINT32_MAX);
    assert(RoundHalfAwayNonNeg(std::nextafter(limit, 0.0)) == UINT32_MAX);
    assert(RoundHalfAwayNonNeg(std::nextafter(limit, std::numeric_limits<double>::infinity())) == 0u);
    assert(RoundHalfAwayNonNeg(std::numeric_limits<double>::max()) == 0u);
    assert(RoundHalfAwayNonNeg(-std::numeric_limits<double>::max()) == 0u);
    assert(RoundHalfAwayNonNeg(std::numeric_limits<double>::infinity()) == 0u);
    assert(RoundHalfAwayNonNeg(-std::numeric_limits<double>::infinity()) == 0u);
    assert(RoundHalfAwayNonNeg(std::numeric_limits<double>::quiet_NaN()) == 0u);
}

void TestLinearLightBlendAndEndpoints() {
    const uint32_t w = 8u, h = 4u;
    const auto black = SolidRgba(w, h, 0, 0, 0);
    const auto white = SolidRgba(w, h, 255, 255, 255);
    const auto pipWhite = SolidRgba(2u, 2u, 255, 255, 255);

    for (OutputMode m : {OutputMode::Sdr10, OutputMode::Hdr10Pq, OutputMode::Hlg}) {
        Config c = BaseConfig(m, w, h);
        const auto rb = CompositePreview(c, black.data(), black.size(), nullptr, 0);
        const auto rw = CompositePreview(c, white.data(), white.size(), nullptr, 0);
        assert(rb.frame.yPlane[0] == (64u << 6u));
        assert(rb.frame.uvPlane[0] == (512u << 6u) && rb.frame.uvPlane[1] == (512u << 6u));

        const uint16_t expectedWhiteY = (m == OutputMode::Sdr10) ? QuantizeY10(1.0)
            : (m == OutputMode::Hdr10Pq) ? QuantizeY10(PqOetf(0.0203))
            : QuantizeY10(HlgOetf(std::pow(0.203, 1.0 - 1.0 / 6.0)));
        assert(rw.frame.yPlane[0] == expectedWhiteY);
        assert(rw.frame.uvPlane[0] == (512u << 6u) && rw.frame.uvPlane[1] == (512u << 6u));

        c.pipEnabled = true; c.pipPlacement = PipPlacement::EncodedComposite;
        c.pipRect = {0u, 0u, 2u, 2u}; c.pipAlpha = 0.0f;
        const auto ra0 = CompositePreview(c, black.data(), black.size(), pipWhite.data(), pipWhite.size());
        assert(ra0.valid && ra0.bypassed && !ra0.composed);
        assert(ra0.frame.yPlane == rb.frame.yPlane);

        c.pipAlpha = 1.0f;
        const auto ra1 = CompositePreview(c, black.data(), black.size(), pipWhite.data(), pipWhite.size());
        assert(ra1.valid && ra1.composed && ra1.pipPixelsBlended == 4u);
        assert(ra1.frame.yPlane[0] == expectedWhiteY);
        assert(ra1.frame.yPlane[2] == (64u << 6u));
    }

    // Prove linear-light blending (0.5 * 203 nits = 101.5 nits, NOT gamma 0.5).
    {
        Config c = BaseConfig(OutputMode::Hdr10Pq, w, h);
        c.pipEnabled = true; c.pipPlacement = PipPlacement::EncodedComposite;
        c.pipRect = {0u, 0u, 2u, 2u}; c.pipAlpha = 0.5f;
        const auto res = CompositePreview(c, black.data(), black.size(), pipWhite.data(), pipWhite.size());
        const uint16_t expectedLinearHalf = QuantizeY10(PqOetf(0.5 * 0.0203));
        const uint16_t wrongGammaHalf = QuantizeY10(PqOetf(SrgbToLinear(0.5) * 0.0203));
        assert(res.frame.yPlane[0] == expectedLinearHalf);
        assert(res.frame.yPlane[0] > wrongGammaHalf);
    }

    // Limited-range SDR PiP: code 16 -> black, code 235 -> white.
    {
        Config c = BaseConfig(OutputMode::Hdr10Pq, w, h);
        c.pipEnabled = true; c.pipPlacement = PipPlacement::EncodedComposite;
        c.pipColor.range = Range::Limited;
        c.pipRect = {0u, 0u, 2u, 2u}; c.pipAlpha = 1.0f;
        const auto limBlack = SolidRgba(2u, 2u, 16, 16, 16);
        const auto limWhite = SolidRgba(2u, 2u, 235, 235, 235);
        const auto r0 = CompositePreview(c, white.data(), white.size(), limBlack.data(), limBlack.size());
        const auto r1 = CompositePreview(c, black.data(), black.size(), limWhite.data(), limWhite.size());
        assert(r0.frame.yPlane[0] == (64u << 6u));
        assert(r1.frame.yPlane[0] == QuantizeY10(PqOetf(0.0203)));
    }
}

void TestSeamBoundsAnd420ChromaAlignment() {
    const uint32_t w = 16u, h = 8u;
    const auto scene = SolidRgba(w, h, 32, 32, 32);
    const auto redPip = SolidRgba(4u, 4u, 255, 0, 0);

    {
        Config c = BaseConfig(OutputMode::Hdr10Pq, w, h);
        c.pipEnabled = true; c.pipPlacement = PipPlacement::EncodedComposite;
        c.pipRect = {6u, 2u, 4u, 4u};
        assert(Validate(c) == RejectReason::PipStraddlesEyeSeam);
    }
    {
        Config c = BaseConfig(OutputMode::Hdr10Pq, w, h);
        c.pipEnabled = true; c.pipPlacement = PipPlacement::EncodedComposite;
        c.pipRect = {1u, 2u, 4u, 4u};
        assert(Validate(c) == RejectReason::PipUnaligned420);
    }

    {
        Config c = BaseConfig(OutputMode::Hdr10Pq, w, h);
        const auto base = CompositePreview(c, scene.data(), scene.size(), nullptr, 0);
        c.pipEnabled = true; c.pipPlacement = PipPlacement::EncodedComposite;
        c.pipRect = {2u, 2u, 4u, 4u}; c.pipAlpha = 1.0f;
        const auto comp = CompositePreview(c, scene.data(), scene.size(), redPip.data(), redPip.size());
        assert(comp.valid && comp.composed);

        const uint32_t halfW = w / 2u;
        for (uint32_t y = 0; y < h; ++y) {
            for (uint32_t x = halfW; x < w; ++x) {
                assert(comp.frame.yPlane[y * w + x] == base.frame.yPlane[y * w + x]);
            }
        }
        const uint32_t uvW = w / 2u;
        for (uint32_t uy = 0; uy < h / 2u; ++uy) {
            for (uint32_t ux = uvW / 2u; ux < uvW; ++ux) {
                const size_t uo = (static_cast<size_t>(uy) * uvW + ux) * 2u;
                assert(comp.frame.uvPlane[uo] == base.frame.uvPlane[uo]);
                assert(comp.frame.uvPlane[uo + 1u] == base.frame.uvPlane[uo + 1u]);
            }
        }

        auto redRightCol = SolidRgba(w, h, 32, 32, 32);
        for (uint32_t y = 2u; y < 4u; ++y) {
            const size_t o = (static_cast<size_t>(y) * w + 3u) * 4u;
            redRightCol[o] = 255; redRightCol[o + 1u] = 0; redRightCol[o + 2u] = 0;
        }
        Config noPip = BaseConfig(OutputMode::Hdr10Pq, w, h);
        const auto rRight = CompositePreview(noPip, redRightCol.data(), redRightCol.size(), nullptr, 0);
        const size_t uo22 = (static_cast<size_t>(1u) * uvW + 1u) * 2u;
        assert(rRight.frame.uvPlane[uo22] == (512u << 6u));
        assert(rRight.frame.uvPlane[uo22 + 1u] == (512u << 6u));
    }
}

void TestHlslCompileOnly() {
    Microsoft::WRL::ComPtr<ID3DBlob> code;
    std::string error;
    const bool ok = CompilePipHlslBytecode(code, error);
    if (!ok) std::fprintf(stderr, "HLSL compile failed: %s\n", error.c_str());
    assert(ok && code && code->GetBufferSize() > 0);
    std::printf("L4_HLSL_CS_5_0_COMPILE_OK bytes=%zu\n", code->GetBufferSize());
}

} // namespace

int main() {
    TestBypassGpuHdrParityAndModeGates();
    TestQuantizationHalfTies();
    TestLinearLightBlendAndEndpoints();
    TestSeamBoundsAnd420ChromaAlignment();
    TestHlslCompileOnly();
    std::printf("SDR_PIP_COLOR_PREVIEW_PASS\n");
    return 0;
}
