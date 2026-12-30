#pragma once

// L4 offline color-composition preview: SDR PiP inside SDR-derived HDR/Main10.
//
// Runtime status: strictly OFF / preview-only. Does NOT replace gpu_hdr.h,
// does NOT mutate gpu_hdr10plus.h or consumer.cpp, and never synthesizes PQ
// output under Dolby Vision P8.1 or allows unverified HDR10+ encoded composites.
//
// Mathematical contract (mirrors tools/native_nvenc/gpu_hdr.h verbatim):
//   - Requires explicit declared SDR scene & PiP transfer (sRGB or BT.709),
//     range (Full or Limited), primaries (BT.709 or BT.2020), and provenance
//     (Synthetic or OperatorDeclared). Unknown or invalid enums fail closed.
//   - Uses ONE explicit shared paperWhiteNits hypothesis (default 203.0) applied
//     uniformly to BOTH scene and PiP (NOT independent PiP brightness, and NOT
//     a measured luminance). matchesCurrentGpuHdrBypass is true ONLY when
//     bypassed at 203.0 nits with full-range sRGB BT.709 scene.
//   - Applies straight-alpha linear-light blending strictly BEFORE PQ/HLG/OETF
//     and 4:2:0 co-sited P010 quantization using shared RoundHalfAway semantics.
//   - Requires width % 4 == 0 and height % 2 == 0 (bounded <= 4096x2160) so
//     halfW is even and NO 2x2 chroma block ever straddles the stereo seam.
//   - Explicitly rejects invalid PipPlacement enums and distinguishes
//     ExternalOverlay (exact bypass) from EncodedComposite (one eye, even 4:2:0).
//   - Dolby Vision P8.1 is rejected unconditionally (with OR without PiP) so no
//     generic PQ frame is ever emitted under a DV label.
//   - HDR10+ EncodedComposite is rejected because gpu_hdr10plus.h metadata must
//     describe the final composite.
//   - SDR10 never sets outputIsHdr or hdrLabelAllowed.

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

namespace vrfusion_native::sdr_pip_color {

constexpr double kDefaultPaperWhiteNitsHypothesis = 203.0;
constexpr double kMinPaperWhiteNitsHypothesis = 80.0;
constexpr double kMaxPaperWhiteNitsHypothesis = 400.0;
constexpr uint32_t kMaxPreviewWidth = 4096u;
constexpr uint32_t kMaxPreviewHeight = 2160u;
constexpr uint64_t kMaxPreviewPixels =
    static_cast<uint64_t>(kMaxPreviewWidth) * static_cast<uint64_t>(kMaxPreviewHeight);

enum class Transfer { Unknown, Srgb, Bt709 };
enum class Range { Unknown, Full, Limited };
enum class Primaries { Unknown, Bt709, Bt2020 };
enum class Provenance { Unknown, Synthetic, OperatorDeclared };
enum class PipPlacement { ExternalOverlay, EncodedComposite };
enum class OutputMode { Sdr10, Hdr10Pq, Hlg, Hdr10Plus, DoviP81, Unknown };

enum class RejectReason {
    None,
    UnsupportedOutputMode,
    DolbyVisionUnsupported,
    Hdr10PlusCompositeUnverified,
    InvalidPipPlacement,
    UnknownTransfer,
    UnknownRange,
    UnknownPrimaries,
    UnknownProvenance,
    InvalidPaperWhite,
    InvalidDimensions,
    InvalidPipRect,
    PipStraddlesEyeSeam,
    PipUnaligned420,
    InvalidAlpha,
    InvalidBuffer,
    NonFinite,
};

inline const char* RejectReasonName(RejectReason r) {
    switch (r) {
        case RejectReason::None: return "none";
        case RejectReason::UnsupportedOutputMode: return "unsupported_output_mode";
        case RejectReason::DolbyVisionUnsupported: return "dolby_vision_unsupported";
        case RejectReason::Hdr10PlusCompositeUnverified: return "hdr10plus_composite_unverified";
        case RejectReason::InvalidPipPlacement: return "invalid_pip_placement";
        case RejectReason::UnknownTransfer: return "unknown_transfer";
        case RejectReason::UnknownRange: return "unknown_range";
        case RejectReason::UnknownPrimaries: return "unknown_primaries";
        case RejectReason::UnknownProvenance: return "unknown_provenance";
        case RejectReason::InvalidPaperWhite: return "invalid_paper_white";
        case RejectReason::InvalidDimensions: return "invalid_dimensions";
        case RejectReason::InvalidPipRect: return "invalid_pip_rect";
        case RejectReason::PipStraddlesEyeSeam: return "pip_straddles_eye_seam";
        case RejectReason::PipUnaligned420: return "pip_unaligned_420";
        case RejectReason::InvalidAlpha: return "invalid_alpha";
        case RejectReason::InvalidBuffer: return "invalid_buffer";
        case RejectReason::NonFinite: return "non_finite";
    }
    return "unknown";
}

struct ColorDesc {
    Transfer transfer = Transfer::Unknown;
    Range range = Range::Unknown;
    Primaries primaries = Primaries::Unknown;
    Provenance provenance = Provenance::Unknown;
};

struct PipRect {
    uint32_t x = 0;
    uint32_t y = 0;
    uint32_t width = 0;
    uint32_t height = 0;
};

struct Config {
    OutputMode outputMode = OutputMode::Unknown;
    uint32_t width = 0;
    uint32_t height = 0;
    // Shared hypothesis applied uniformly to BOTH scene and PiP (NOT independent PiP nits).
    double paperWhiteNits = kDefaultPaperWhiteNitsHypothesis;
    ColorDesc sceneColor{};
    bool pipEnabled = false;
    PipPlacement pipPlacement = PipPlacement::ExternalOverlay;
    ColorDesc pipColor{};
    PipRect pipRect{};
    float pipAlpha = 0.0f; // Straight alpha in [0.0, 1.0].
};

struct P010Frame {
    uint32_t width = 0;
    uint32_t height = 0;
    std::vector<uint16_t> yPlane;
    std::vector<uint16_t> uvPlane;
};

struct PreviewResult {
    bool valid = false;
    bool bypassed = false;
    bool composed = false;
    RejectReason reason = RejectReason::UnsupportedOutputMode;

    // Explicit provenance and non-claim flags.
    bool previewOnly = true;
    bool liveEnabled = false;
    bool outputIsHdr = false;
    bool hdrLabelAllowed = false;
    bool paperWhiteIsHypothesis = true;
    bool matchesCurrentGpuHdrBypass = false;
    bool dynamicMetadataVerified = false;
    bool physicalColorProof = false;

    uint64_t pipPixelsBlended = 0;
    P010Frame frame{};
};

struct Rgb {
    double r = 0.0, g = 0.0, b = 0.0;
};

struct YCbCr {
    double y = 0.0, cb = 0.0, cr = 0.0;
};

inline bool IsValidTransfer(Transfer t) {
    return t == Transfer::Srgb || t == Transfer::Bt709;
}
inline bool IsValidRange(Range r) {
    return r == Range::Full || r == Range::Limited;
}
inline bool IsValidPrimaries(Primaries p) {
    return p == Primaries::Bt709 || p == Primaries::Bt2020;
}
inline bool IsValidProvenance(Provenance p) {
    return p == Provenance::Synthetic || p == Provenance::OperatorDeclared;
}
inline bool IsValidPipPlacement(PipPlacement p) {
    return p == PipPlacement::ExternalOverlay || p == PipPlacement::EncodedComposite;
}

inline RejectReason ValidateColorDesc(const ColorDesc& d) {
    if (!IsValidTransfer(d.transfer)) return RejectReason::UnknownTransfer;
    if (!IsValidRange(d.range)) return RejectReason::UnknownRange;
    if (!IsValidPrimaries(d.primaries)) return RejectReason::UnknownPrimaries;
    if (!IsValidProvenance(d.provenance)) return RejectReason::UnknownProvenance;
    return RejectReason::None;
}

// Explicit non-negative round-half-away-from-zero matching HLSL shader exactly
// (avoids std::lround vs HLSL round banker's-rounding tie divergence).
// P010 callers clamp to [64, 960]. Standalone invalid/out-of-uint32 inputs return 0.
inline uint32_t RoundHalfAwayNonNeg(double v) {
    if (!std::isfinite(v) || !(v > 0.0) || v > static_cast<double>(UINT32_MAX)) return 0u;
    const double f = std::floor(v);
    return static_cast<uint32_t>(f) + ((v - f) >= 0.5 ? 1u : 0u);
}

inline double DecodeRange(uint8_t code, Range range) {
    if (range == Range::Limited) {
        return std::clamp((static_cast<double>(code) - 16.0) / 219.0, 0.0, 1.0);
    }
    return std::clamp(static_cast<double>(code) / 255.0, 0.0, 1.0);
}

inline double SrgbToLinear(double v) {
    v = std::clamp(v, 0.0, 1.0);
    return (v <= 0.04045) ? (v / 12.92) : std::pow((v + 0.055) / 1.055, 2.4);
}

inline double LinearToSrgb(double v) {
    v = std::clamp(v, 0.0, 1.0);
    return (v <= 0.0031308) ? (v * 12.92) : (1.055 * std::pow(v, 1.0 / 2.4) - 0.055);
}

inline double Bt709ToLinear(double v) {
    v = std::clamp(v, 0.0, 1.0);
    return (v < 0.081) ? (v / 4.5) : std::pow((v + 0.099) / 1.099, 1.0 / 0.45);
}

inline double LinearToBt709(double v) {
    v = std::clamp(v, 0.0, 1.0);
    return (v < 0.018) ? (v * 4.5) : (1.099 * std::pow(v, 0.45) - 0.099);
}

inline double DecodeTransfer(double v, Transfer t) {
    return (t == Transfer::Srgb) ? SrgbToLinear(v) : Bt709ToLinear(v);
}

inline Rgb Bt709LinearToBt2020Linear(const Rgb& v) {
    // Exact matrix from tools/native_nvenc/gpu_hdr.h:33.
    return {
        0.627404 * v.r + 0.329283 * v.g + 0.0433136 * v.b,
        0.069097 * v.r + 0.919540 * v.g + 0.0113612 * v.b,
        0.0163916 * v.r + 0.0880132 * v.g + 0.895595 * v.b,
    };
}

inline Rgb Bt2020LinearToBt709Linear(const Rgb& v) {
    return {
        std::clamp(1.660491 * v.r - 0.587641 * v.g - 0.072850 * v.b, 0.0, 1.0),
        std::clamp(-0.124550 * v.r + 1.132900 * v.g - 0.008349 * v.b, 0.0, 1.0),
        std::clamp(-0.018151 * v.r - 0.100579 * v.g + 1.118730 * v.b, 0.0, 1.0),
    };
}

inline double PqOetf(double normalized10k) {
    const double c = std::max(normalized10k, 0.0);
    if (c == 0.0) return 0.0;
    const double x = std::pow(c, 0.1593017578125);
    return std::pow((0.8359375 + 18.8515625 * x) / (1.0 + 18.6875 * x), 78.84375);
}

inline double HlgOetf(double v) {
    return (v <= 1.0 / 12.0) ? std::sqrt(3.0 * std::max(v, 0.0))
                             : (0.17883277 * std::log(12.0 * v - 0.28466892) + 0.55991073);
}

inline Rgb DecodeToTargetLinear(uint8_t r, uint8_t g, uint8_t b,
                                const ColorDesc& desc, bool targetBt2020) {
    Rgb lin{
        DecodeTransfer(DecodeRange(r, desc.range), desc.transfer),
        DecodeTransfer(DecodeRange(g, desc.range), desc.transfer),
        DecodeTransfer(DecodeRange(b, desc.range), desc.transfer),
    };
    if (targetBt2020 && desc.primaries == Primaries::Bt709) {
        return Bt709LinearToBt2020Linear(lin);
    }
    if (!targetBt2020 && desc.primaries == Primaries::Bt2020) {
        return Bt2020LinearToBt709Linear(lin);
    }
    return lin;
}

inline YCbCr EncodeTargetLinear(Rgb lin, OutputMode mode, Transfer sceneTransfer,
                                double paperWhiteNits) {
    lin.r = std::clamp(lin.r, 0.0, 1.0);
    lin.g = std::clamp(lin.g, 0.0, 1.0);
    lin.b = std::clamp(lin.b, 0.0, 1.0);

    if (mode == OutputMode::Sdr10) {
        const auto enc = (sceneTransfer == Transfer::Srgb) ? LinearToSrgb : LinearToBt709;
        const double er = enc(lin.r), eg = enc(lin.g), eb = enc(lin.b);
        const double y = 0.2126 * er + 0.7152 * eg + 0.0722 * eb;
        return {y, (eb - y) / 1.8556, (er - y) / 1.5748};
    }

    if (mode == OutputMode::Hlg) {
        const double scale = paperWhiteNits / 1000.0;
        Rgb v{lin.r * scale, lin.g * scale, lin.b * scale};
        const double lum = 0.2627 * v.r + 0.6780 * v.g + 0.0593 * v.b;
        const double k = (lum > 0.0) ? std::pow(lum, -1.0 / 6.0) : 0.0;
        v = {HlgOetf(v.r * k), HlgOetf(v.g * k), HlgOetf(v.b * k)};
        const double y = 0.2627 * v.r + 0.6780 * v.g + 0.0593 * v.b;
        return {y, (v.b - y) / 1.8814, (v.r - y) / 1.4746};
    }

    const double scale = paperWhiteNits / 10000.0;
    const Rgb v{PqOetf(lin.r * scale), PqOetf(lin.g * scale), PqOetf(lin.b * scale)};
    const double y = 0.2627 * v.r + 0.6780 * v.g + 0.0593 * v.b;
    return {y, (v.b - y) / 1.8814, (v.r - y) / 1.4746};
}

inline uint16_t QuantizeY10(double y) {
    return static_cast<uint16_t>(
        RoundHalfAwayNonNeg(std::clamp(64.0 + 876.0 * y, 64.0, 940.0)) << 6u);
}

inline uint16_t QuantizeC10(double c) {
    return static_cast<uint16_t>(
        RoundHalfAwayNonNeg(std::clamp(512.0 + 896.0 * c, 64.0, 960.0)) << 6u);
}

inline RejectReason Validate(const Config& cfg) {
    // Reject Dolby Vision P8.1 unconditionally so this preview never emits a
    // generic PQ frame labeled as Dolby Vision (even when pipEnabled == false).
    if (cfg.outputMode == OutputMode::DoviP81) {
        return RejectReason::DolbyVisionUnsupported;
    }
    if (cfg.outputMode != OutputMode::Sdr10 && cfg.outputMode != OutputMode::Hdr10Pq &&
        cfg.outputMode != OutputMode::Hlg && cfg.outputMode != OutputMode::Hdr10Plus) {
        return RejectReason::UnsupportedOutputMode;
    }
    if (!IsValidPipPlacement(cfg.pipPlacement)) {
        return RejectReason::InvalidPipPlacement;
    }
    // Width MUST be divisible by 4 so halfW is even and no 2x2 4:2:0 chroma
    // block can ever straddle the stereo seam.
    if (cfg.width < 4u || cfg.height < 2u ||
        cfg.width > kMaxPreviewWidth || cfg.height > kMaxPreviewHeight ||
        (cfg.width % 4u) != 0u || (cfg.height % 2u) != 0u) {
        return RejectReason::InvalidDimensions;
    }
    const uint64_t pixels = static_cast<uint64_t>(cfg.width) * static_cast<uint64_t>(cfg.height);
    if (pixels > kMaxPreviewPixels) {
        return RejectReason::InvalidDimensions;
    }
    if (!std::isfinite(cfg.paperWhiteNits) ||
        cfg.paperWhiteNits < kMinPaperWhiteNitsHypothesis ||
        cfg.paperWhiteNits > kMaxPaperWhiteNitsHypothesis) {
        return RejectReason::InvalidPaperWhite;
    }
    const RejectReason sceneErr = ValidateColorDesc(cfg.sceneColor);
    if (sceneErr != RejectReason::None) return sceneErr;

    if (cfg.pipEnabled) {
        if (cfg.pipPlacement == PipPlacement::EncodedComposite &&
            cfg.outputMode == OutputMode::Hdr10Plus) {
            return RejectReason::Hdr10PlusCompositeUnverified;
        }
        const RejectReason pipErr = ValidateColorDesc(cfg.pipColor);
        if (pipErr != RejectReason::None) return pipErr;
        if (!std::isfinite(cfg.pipAlpha) || cfg.pipAlpha < 0.0f || cfg.pipAlpha > 1.0f) {
            return RejectReason::InvalidAlpha;
        }
        if (cfg.pipPlacement == PipPlacement::EncodedComposite) {
            const uint32_t halfW = cfg.width / 2u;
            const auto& r = cfg.pipRect;
            if (r.width == 0u || r.height == 0u ||
                r.x >= cfg.width || r.width > cfg.width - r.x ||
                r.y >= cfg.height || r.height > cfg.height - r.y) {
                return RejectReason::InvalidPipRect;
            }
            const bool inLeft = (r.x < halfW && r.width <= halfW - r.x);
            const bool inRight = (r.x >= halfW);
            if (!inLeft && !inRight) {
                return RejectReason::PipStraddlesEyeSeam;
            }
            if ((r.x % 2u) != 0u || (r.y % 2u) != 0u ||
                (r.width % 2u) != 0u || (r.height % 2u) != 0u) {
                return RejectReason::PipUnaligned420;
            }
        }
    }
    return RejectReason::None;
}

inline PreviewResult CompositePreview(const Config& cfg,
                                      const uint8_t* sceneRgba, size_t sceneBytes,
                                      const uint8_t* pipRgba, size_t pipBytes) {
    PreviewResult out{};
    const RejectReason err = Validate(cfg);
    if (err != RejectReason::None) {
        out.reason = err;
        return out;
    }

    const uint64_t pixels64 = static_cast<uint64_t>(cfg.width) * static_cast<uint64_t>(cfg.height);
    if (pixels64 > kMaxPreviewPixels || pixels64 > (SIZE_MAX / 4u)) {
        out.reason = RejectReason::InvalidDimensions;
        return out;
    }
    const size_t expectedScene = static_cast<size_t>(pixels64) * 4u;
    if (!sceneRgba || sceneBytes < expectedScene) {
        out.reason = RejectReason::InvalidBuffer;
        return out;
    }

    const bool doComposite = cfg.pipEnabled && cfg.pipPlacement == PipPlacement::EncodedComposite &&
                             cfg.pipAlpha > 0.0f;
    if (doComposite) {
        const uint64_t pipPixels64 =
            static_cast<uint64_t>(cfg.pipRect.width) * static_cast<uint64_t>(cfg.pipRect.height);
        if (pipPixels64 > pixels64 || pipPixels64 > (SIZE_MAX / 4u)) {
            out.reason = RejectReason::InvalidPipRect;
            return out;
        }
        const size_t expectedPip = static_cast<size_t>(pipPixels64) * 4u;
        if (!pipRgba || pipBytes < expectedPip) {
            out.reason = RejectReason::InvalidBuffer;
            return out;
        }
    }

    const bool isHdr = (cfg.outputMode == OutputMode::Hdr10Pq ||
                        cfg.outputMode == OutputMode::Hlg ||
                        cfg.outputMode == OutputMode::Hdr10Plus);
    const bool targetBt2020 = (cfg.outputMode != OutputMode::Sdr10);
    const bool matchesGpuHdr = !doComposite &&
                               cfg.paperWhiteNits == kDefaultPaperWhiteNitsHypothesis &&
                               cfg.sceneColor.transfer == Transfer::Srgb &&
                               cfg.sceneColor.range == Range::Full &&
                               cfg.sceneColor.primaries == Primaries::Bt709;

    out.valid = true;
    out.reason = RejectReason::None;
    out.composed = doComposite;
    out.bypassed = !doComposite;
    out.outputIsHdr = isHdr;
    out.hdrLabelAllowed = isHdr;
    out.matchesCurrentGpuHdrBypass = matchesGpuHdr;
    out.frame.width = cfg.width;
    out.frame.height = cfg.height;
    out.frame.yPlane.resize(static_cast<size_t>(pixels64));
    out.frame.uvPlane.resize(static_cast<size_t>(cfg.width / 2u) * (cfg.height / 2u) * 2u);

    std::vector<YCbCr> encoded(static_cast<size_t>(pixels64));
    for (uint32_t y = 0u; y < cfg.height; ++y) {
        for (uint32_t x = 0u; x < cfg.width; ++x) {
            const size_t so = (static_cast<size_t>(y) * cfg.width + x) * 4u;
            Rgb lin = DecodeToTargetLinear(sceneRgba[so], sceneRgba[so + 1u], sceneRgba[so + 2u],
                                           cfg.sceneColor, targetBt2020);
            if (doComposite &&
                x >= cfg.pipRect.x && x < cfg.pipRect.x + cfg.pipRect.width &&
                y >= cfg.pipRect.y && y < cfg.pipRect.y + cfg.pipRect.height) {
                const uint32_t px = x - cfg.pipRect.x;
                const uint32_t py = y - cfg.pipRect.y;
                const size_t po = (static_cast<size_t>(py) * cfg.pipRect.width + px) * 4u;
                const Rgb pipLin = DecodeToTargetLinear(pipRgba[po], pipRgba[po + 1u],
                                                        pipRgba[po + 2u],
                                                        cfg.pipColor, targetBt2020);
                const double a = static_cast<double>(cfg.pipAlpha) *
                                 (static_cast<double>(pipRgba[po + 3u]) / 255.0);
                lin.r = pipLin.r * a + lin.r * (1.0 - a);
                lin.g = pipLin.g * a + lin.g * (1.0 - a);
                lin.b = pipLin.b * a + lin.b * (1.0 - a);
                out.pipPixelsBlended++;
            }
            const YCbCr ycc = EncodeTargetLinear(lin, cfg.outputMode,
                                                 cfg.sceneColor.transfer,
                                                 cfg.paperWhiteNits);
            encoded[static_cast<size_t>(y) * cfg.width + x] = ycc;
            out.frame.yPlane[static_cast<size_t>(y) * cfg.width + x] = QuantizeY10(ycc.y);
        }
    }

    const uint32_t uvW = cfg.width / 2u;
    const uint32_t uvH = cfg.height / 2u;
    for (uint32_t uy = 0u; uy < uvH; ++uy) {
        const uint32_t y0 = uy * 2u;
        const uint32_t y1 = y0 + 1u;
        for (uint32_t ux = 0u; ux < uvW; ++ux) {
            const uint32_t x0 = ux * 2u;
            const auto& c00 = encoded[static_cast<size_t>(y0) * cfg.width + x0];
            const auto& c01 = encoded[static_cast<size_t>(y1) * cfg.width + x0];
            const size_t uo = (static_cast<size_t>(uy) * uvW + ux) * 2u;
            out.frame.uvPlane[uo] = QuantizeC10(0.5 * (c00.cb + c01.cb));
            out.frame.uvPlane[uo + 1u] = QuantizeC10(0.5 * (c00.cr + c01.cr));
        }
    }
    return out;
}

} // namespace vrfusion_native::sdr_pip_color
