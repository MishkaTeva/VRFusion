#pragma once

// P3 offline phone-mount calibration preview (strictly OFF / preview-only).
//
// Models two independent explicit operator hypotheses using typed frames from
// coordinate_frames.h:
//   1. Local phone -> head mount pitch (around +X, +/-10 deg hypothesis).
//   2. Relative L/R vertical disparity (+/-15 physical declared source px hypothesis),
//      split symmetrically (-d/2 in EyeLeft, +d/2 in EyeRight) with zero net shift.
//
// Safety invariants:
//   - Preview only: never persists, transmits, mutates driver state, or applies
//     runtime transforms.
//   - Never derives a world horizon from mount pitch and never alters Kinect floor,
//     recenter yaw, IPD, roll, or baseEyeOffsetY (no double correction).
//   - Makes no comfort, medical, or physiological claims.
//   - Rejects unknown provenance, missing phone/mount IDs, stale/revoked samples,
//     64-bit generation mismatch, non-finite inputs, and out-of-range hypotheses.

#include "coordinate_frames.h"

#include <cmath>
#include <cstdint>
#include <optional>

namespace vrfusion::phone_mount {

constexpr double kDegToRad = 3.14159265358979323846 / 180.0;
constexpr double kMaxMountPitchDegHypothesis = 10.0;
constexpr double kMaxLrDisparityPxHypothesis = 15.0;

// Frame tag for the phone IMU rigidly seated in the headset mount before the
// explicit local phone -> head mount pitch offset. Same right-handedness as
// HmdLocal and OpenVrWorld (+X right, +Y up, -Z forward).
struct PhoneMountLocal {};

// Unit tag for physically declared stereo source-image pixels (distinct from
// display dp, metres, or radians).
struct SourcePixels {};

enum class Provenance {
    Unknown,
    Synthetic,
    OperatorDeclared,
};

enum class RejectReason {
    None,
    Disabled,
    UnknownProvenance,
    InvalidIdentity,
    InvalidGeneration,
    Revoked,
    Stale,
    AlreadyCorrected,
    InvalidDimensions,
    NonFinite,
    PitchOutOfRange,
    DisparityOutOfRange,
    DisparityOutOfBounds,
    InvalidOrientation,
};

inline const char* RejectReasonName(RejectReason reason) {
    switch (reason) {
        case RejectReason::None: return "none";
        case RejectReason::Disabled: return "disabled";
        case RejectReason::UnknownProvenance: return "unknown_provenance";
        case RejectReason::InvalidIdentity: return "invalid_identity";
        case RejectReason::InvalidGeneration: return "invalid_generation";
        case RejectReason::Revoked: return "revoked";
        case RejectReason::Stale: return "stale";
        case RejectReason::AlreadyCorrected: return "already_corrected";
        case RejectReason::InvalidDimensions: return "invalid_dimensions";
        case RejectReason::NonFinite: return "non_finite";
        case RejectReason::PitchOutOfRange: return "pitch_out_of_range";
        case RejectReason::DisparityOutOfRange: return "disparity_out_of_range";
        case RejectReason::DisparityOutOfBounds: return "disparity_out_of_bounds";
        case RejectReason::InvalidOrientation: return "invalid_orientation";
    }
    return "unknown";
}

// Opaque local pairing handles (never raw hardware serials or MAC addresses).
struct PhonePairIdentity {
    uint64_t phoneId = 0;
    uint64_t mountId = 0;
};

struct SampleHeader {
    uint64_t expectedGeneration = 0;
    uint64_t sampleGeneration = 0;
    uint64_t sequence = 0;
    bool revoked = false;
    bool stale = false;
    bool alreadyCorrected = false;
    Provenance provenance = Provenance::Unknown;
    PhonePairIdentity pair{};
};

struct Config {
    bool enabled = false; // Strictly OFF by default.
    double mountPitchDeg = 0.0; // Hypothesis: [-10.0, +10.0] deg (phone -> head around +X).
    double lrVerticalDisparityPx = 0.0; // Hypothesis: [-15.0, +15.0] physical source px.
    uint32_t sourceWidth = 0;
    uint32_t sourceHeight = 0;
    double baseEyeOffsetY = 0.0; // Read-only existing vertical offset; never mutated.
    uint64_t expectedGeneration = 0;
    PhonePairIdentity expectedPair{}; // Must match SampleHeader::pair exactly (both nonzero).
};

template<class EyeFrame>
struct VerticalOffset {
    double deltaPx = 0.0; // Symmetric offset contribution (-d/2 or +d/2).
    double previewY = 0.0; // baseEyeOffsetY + deltaPx (preview only, not applied).
};

struct PreviewResult {
    bool valid = false;
    bool applied = false; // True only when enabled and at least one parameter is non-zero.
    RejectReason reason = RejectReason::Disabled;

    // Provenance / safety guarantees (always constant false for runtime/claims/verification).
    bool previewOnly = true;
    bool mutatesRuntime = false;
    bool derivesWorldHorizon = false;
    bool physiologicalClaim = false;
    bool provenanceVerified = false;

    // Echoed typed poses & symmetric per-eye vertical offsets.
    std::optional<coordinates::TaggedQuat<coordinates::HmdLocal, PhoneMountLocal>>
        headFromMount;
    std::optional<coordinates::TaggedQuat<coordinates::OpenVrWorld, coordinates::HmdLocal>>
        worldFromHead;
    double baseEyeOffsetY = 0.0;
    VerticalOffset<coordinates::EyeLeft> leftEye{};
    VerticalOffset<coordinates::EyeRight> rightEye{};
    double mountPitchDeg = 0.0;
    double lrVerticalDisparityPx = 0.0;
};

inline RejectReason Validate(const Config& cfg, const SampleHeader& hdr) {
    if (!cfg.enabled) return RejectReason::Disabled;
    if (hdr.provenance != Provenance::Synthetic &&
        hdr.provenance != Provenance::OperatorDeclared) {
        return RejectReason::UnknownProvenance;
    }
    if (cfg.expectedPair.phoneId == 0u || cfg.expectedPair.mountId == 0u ||
        hdr.pair.phoneId == 0u || hdr.pair.mountId == 0u ||
        hdr.pair.phoneId != cfg.expectedPair.phoneId ||
        hdr.pair.mountId != cfg.expectedPair.mountId) {
        return RejectReason::InvalidIdentity;
    }
    if (cfg.expectedGeneration == 0u || hdr.expectedGeneration == 0u ||
        hdr.expectedGeneration != cfg.expectedGeneration ||
        hdr.sampleGeneration != cfg.expectedGeneration) {
        return RejectReason::InvalidGeneration;
    }
    if (hdr.revoked) return RejectReason::Revoked;
    if (hdr.stale || hdr.sequence == 0u) return RejectReason::Stale;
    if (hdr.alreadyCorrected) return RejectReason::AlreadyCorrected;
    if (cfg.sourceWidth < 4u || cfg.sourceHeight < 2u || (cfg.sourceWidth % 2u) != 0u) {
        return RejectReason::InvalidDimensions;
    }
    if (!std::isfinite(cfg.mountPitchDeg) || !std::isfinite(cfg.lrVerticalDisparityPx) ||
        !std::isfinite(cfg.baseEyeOffsetY)) {
        return RejectReason::NonFinite;
    }
    if (std::fabs(cfg.mountPitchDeg) > kMaxMountPitchDegHypothesis) {
        return RejectReason::PitchOutOfRange;
    }
    if (std::fabs(cfg.lrVerticalDisparityPx) > kMaxLrDisparityPxHypothesis) {
        return RejectReason::DisparityOutOfRange;
    }
    const double halfDisparity = 0.5 * cfg.lrVerticalDisparityPx;
    const double maxAbsY = 0.25 * static_cast<double>(cfg.sourceHeight);
    if (std::fabs(cfg.baseEyeOffsetY - halfDisparity) > maxAbsY ||
        std::fabs(cfg.baseEyeOffsetY + halfDisparity) > maxAbsY) {
        return RejectReason::DisparityOutOfBounds;
    }
    return RejectReason::None;
}

// Compute an offline, side-effect-free calibration preview.
//
// Convention:
//   worldFromMount maps PhoneMountLocal vectors into OpenVrWorld (e.g. after
//   existing yaw recenter Ry(yaw) * q_imu).
//   headFromMount = Rx(+mountPitchRad) maps a phone-mount vector into HmdLocal.
//   Therefore:
//     worldFromHead = worldFromMount * headFromMount.Inverse()
//                   = worldFromMount * Rx(-mountPitchRad)
//   Because mountPitch post-multiplies on the right, it acts purely in the local
//   head/mount frame independent of yaw (0/90/180/270) and commutes with world
//   yaw recenter pre-multiplication.
inline PreviewResult EvaluatePreview(
    const Config& cfg,
    const SampleHeader& hdr,
    const coordinates::TaggedQuat<coordinates::OpenVrWorld, PhoneMountLocal>& worldFromMount) {
    PreviewResult out{};
    out.baseEyeOffsetY = cfg.baseEyeOffsetY;
    out.leftEye = {0.0, cfg.baseEyeOffsetY};
    out.rightEye = {0.0, cfg.baseEyeOffsetY};

    const RejectReason reason = Validate(cfg, hdr);
    if (reason != RejectReason::None) {
        out.reason = reason;
        out.headFromMount = coordinates::TaggedQuat<coordinates::HmdLocal, PhoneMountLocal>::
            FromComponents(1.0, 0.0, 0.0, 0.0);
        out.worldFromHead = coordinates::TaggedQuat<coordinates::OpenVrWorld, coordinates::HmdLocal>::
            FromComponents(worldFromMount.w(), worldFromMount.x(),
                           worldFromMount.y(), worldFromMount.z());
        return out;
    }

    const double qNorm = std::hypot(std::hypot(worldFromMount.w(), worldFromMount.x()),
                                    std::hypot(worldFromMount.y(), worldFromMount.z()));
    if (!std::isfinite(qNorm) || qNorm < 1e-12) {
        out.reason = RejectReason::InvalidOrientation;
        return out;
    }

    const bool isZero = (cfg.mountPitchDeg == 0.0 && cfg.lrVerticalDisparityPx == 0.0);
    const double pitchRad = cfg.mountPitchDeg * kDegToRad;
    const auto headFromMount =
        coordinates::TaggedQuat<coordinates::HmdLocal, PhoneMountLocal>::FromAxisAngle(
            {1.0, 0.0, 0.0}, coordinates::Radians{pitchRad});
    if (!headFromMount) {
        out.reason = RejectReason::InvalidOrientation;
        return out;
    }
    const auto worldFromHead = worldFromMount.Compose(headFromMount->Inverse());
    if (!worldFromHead) {
        out.reason = RejectReason::InvalidOrientation;
        return out;
    }

    const double halfDisparity = 0.5 * cfg.lrVerticalDisparityPx;
    out.valid = true;
    out.applied = !isZero;
    out.reason = RejectReason::None;
    out.headFromMount = headFromMount;
    out.worldFromHead = worldFromHead;
    out.mountPitchDeg = cfg.mountPitchDeg;
    out.lrVerticalDisparityPx = cfg.lrVerticalDisparityPx;
    out.leftEye = {-halfDisparity, cfg.baseEyeOffsetY - halfDisparity};
    out.rightEye = {+halfDisparity, cfg.baseEyeOffsetY + halfDisparity};
    return out;
}

} // namespace vrfusion::phone_mount
