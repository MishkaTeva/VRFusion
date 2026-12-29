#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion {

// C2 + F5: Overlay-only dynamic chaperone proximity & honest NO_DEPTH policy.
//
// Standalone pure C++17 header: zero heap, zero OpenVR/Kinect/GLES deps.
// Hard invariants:
//   - Overlay-only advisory: NEVER requests or mutates IVRChaperoneSetup.
//   - "Unknown != Safe": low valid depth coverage (<10%), stale frames (>=1000ms),
//     or stale floor calibration emit Unknown / NoDepthAlert instead of Clear.
//   - Edge-only passthrough alert triggers when opt-in and |deltaZ| > 0.08 m
//     (hypothesis until tuned on physical Kinect depth frames).

enum class SafetyZoneLevel : uint8_t {
    UnknownNoDepth = 0, // Honest unknown — never report Clear when depth is absent/stale.
    Clear = 1,
    Caution = 2,
    Warning = 3,
    EdgeAlert = 4
};

struct SafetyZoneInput {
    bool enabled = true;
    bool edgeAlertOptIn = false;
    uint64_t nowMs = 0;
    uint64_t depthFrameMs = 0;
    bool hasDepthFrame = false;
    float validDepthFraction = 0.0f; // [0..1]
    bool floorValid = false;
    float nearestObstacleDistM = 0.0f;
    float maxDepthEdgeJumpM = 0.0f; // max |deltaZ| across adjacent valid depth samples.
};

struct SafetyZoneDecision {
    SafetyZoneLevel level = SafetyZoneLevel::UnknownNoDepth;
    bool showNoDepthBadge = false;
    bool showEdgeAlert = false;
    bool mutatesSteamVrChaperone = false; // Always false.
    float overlayOpacity = 0.0f;
};

class SafetyZonePolicy {
public:
    static constexpr uint64_t kMaxDepthAgeMs = 1000;
    static constexpr float kMinValidCoverage = 0.10f;
    static constexpr float kCautionDistM = 0.75f;
    static constexpr float kWarningDistM = 0.40f;
    static constexpr float kEdgeJumpThresholdM = 0.08f;

    static SafetyZoneDecision Evaluate(const SafetyZoneInput& in) noexcept {
        SafetyZoneDecision out{};
        out.mutatesSteamVrChaperone = false;
        if (!in.enabled) {
            out.level = SafetyZoneLevel::UnknownNoDepth;
            return out;
        }
        // Match RadarSampleFresh: zero is missing and the age limit is exclusive.
        if (!in.hasDepthFrame || in.depthFrameMs == 0 || in.nowMs < in.depthFrameMs ||
            (in.nowMs - in.depthFrameMs) >= kMaxDepthAgeMs ||
            !std::isfinite(in.validDepthFraction) ||
            in.validDepthFraction < kMinValidCoverage || in.validDepthFraction > 1.0f ||
            !in.floorValid ||
            !std::isfinite(in.nearestObstacleDistM) ||
            in.nearestObstacleDistM < 0.0f) {
            out.level = SafetyZoneLevel::UnknownNoDepth;
            out.showNoDepthBadge = true;
            out.overlayOpacity = 0.35f;
            return out;
        }

        // An optional edge cue must never dim a close obstacle warning.
        out.showEdgeAlert = in.edgeAlertOptIn && std::isfinite(in.maxDepthEdgeJumpM) &&
            in.maxDepthEdgeJumpM > kEdgeJumpThresholdM;
        if (in.nearestObstacleDistM <= kWarningDistM) {
            out.level = SafetyZoneLevel::Warning;
            out.overlayOpacity = 0.80f;
        } else if (out.showEdgeAlert) {
            out.level = SafetyZoneLevel::EdgeAlert;
            out.overlayOpacity = 0.75f;
        } else if (in.nearestObstacleDistM <= kCautionDistM) {
            out.level = SafetyZoneLevel::Caution;
            const float t = (kCautionDistM - in.nearestObstacleDistM) / (kCautionDistM - kWarningDistM);
            out.overlayOpacity = std::clamp(0.20f + 0.50f * t, 0.20f, 0.70f);
        } else {
            out.level = SafetyZoneLevel::Clear;
            out.overlayOpacity = 0.0f;
        }
        return out;
    }
};

} // namespace vrfusion
