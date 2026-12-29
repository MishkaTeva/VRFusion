#include "safety_zone_policy.h"
// Keep test assertions active in optimized builds too.
#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cmath>
#include <cstdio>

using namespace vrfusion;

int main() {
    // 1. Stale or missing depth / low coverage / invalid floor -> UnknownNoDepth, NEVER Clear.
    {
        SafetyZoneInput in{};
        in.enabled = true;
        in.nowMs = 2000;
        in.hasDepthFrame = false;
        auto d = SafetyZonePolicy::Evaluate(in);
        assert(d.level == SafetyZoneLevel::UnknownNoDepth);
        assert(d.showNoDepthBadge && !d.mutatesSteamVrChaperone);

        in.hasDepthFrame = true;
        in.depthFrameMs = 1900;
        in.validDepthFraction = 0.05f;
        in.floorValid = true;
        in.nearestObstacleDistM = 2.0f;
        assert(SafetyZonePolicy::Evaluate(in).level == SafetyZoneLevel::UnknownNoDepth);

        in.validDepthFraction = 0.50f;
        in.depthFrameMs = 900; // 1100 ms stale
        assert(SafetyZonePolicy::Evaluate(in).level == SafetyZoneLevel::UnknownNoDepth);

        in.depthFrameMs = 1800;
        in.floorValid = false;
        assert(SafetyZonePolicy::Evaluate(in).level == SafetyZoneLevel::UnknownNoDepth);
    }

    // 2. Valid clear, caution, warning bands.
    {
        SafetyZoneInput in{};
        in.enabled = true;
        in.nowMs = 2000;
        in.hasDepthFrame = true;
        in.depthFrameMs = 1950;
        in.validDepthFraction = 0.65f;
        in.floorValid = true;
        in.nearestObstacleDistM = 1.50f;
        auto d = SafetyZonePolicy::Evaluate(in);
        assert(d.level == SafetyZoneLevel::Clear && d.overlayOpacity == 0.0f && !d.showNoDepthBadge);

        in.nearestObstacleDistM = 0.55f;
        d = SafetyZonePolicy::Evaluate(in);
        assert(d.level == SafetyZoneLevel::Caution && d.overlayOpacity > 0.2f);

        in.nearestObstacleDistM = 0.30f;
        d = SafetyZonePolicy::Evaluate(in);
        assert(d.level == SafetyZoneLevel::Warning && d.overlayOpacity >= 0.8f);
    }

    // 3. Opt-in edge alert (>8 cm |deltaZ|) fires only when opted in.
    {
        SafetyZoneInput in{};
        in.enabled = true;
        in.edgeAlertOptIn = false;
        in.nowMs = 2000;
        in.hasDepthFrame = true;
        in.depthFrameMs = 1980;
        in.validDepthFraction = 0.50f;
        in.floorValid = true;
        in.nearestObstacleDistM = 1.50f;
        in.maxDepthEdgeJumpM = 0.14f;
        assert(SafetyZonePolicy::Evaluate(in).level == SafetyZoneLevel::Clear);

        in.edgeAlertOptIn = true;
        const auto d = SafetyZonePolicy::Evaluate(in);
        assert(d.level == SafetyZoneLevel::EdgeAlert && d.showEdgeAlert && !d.mutatesSteamVrChaperone);

        in.nearestObstacleDistM = SafetyZonePolicy::kWarningDistM;
        const auto close = SafetyZonePolicy::Evaluate(in);
        assert(close.level == SafetyZoneLevel::Warning && close.showEdgeAlert);
        assert(close.overlayOpacity >= 0.80f && !close.mutatesSteamVrChaperone);
        in.maxDepthEdgeJumpM = SafetyZonePolicy::kEdgeJumpThresholdM;
        const auto threshold = SafetyZonePolicy::Evaluate(in);
        assert(threshold.level == SafetyZoneLevel::Warning && !threshold.showEdgeAlert);
        in.enabled = false;
        const auto off = SafetyZonePolicy::Evaluate(in);
        assert(!off.showEdgeAlert && !off.showNoDepthBadge && off.overlayOpacity == 0.0f);
    }

    // 4. NaN distance fails closed to UnknownNoDepth.
    {
        SafetyZoneInput in{};
        in.enabled = true;
        in.nowMs = 2000;
        in.hasDepthFrame = true;
        in.depthFrameMs = 1980;
        in.validDepthFraction = 0.50f;
        in.floorValid = true;
        in.nearestObstacleDistM = NAN;
        assert(SafetyZonePolicy::Evaluate(in).showNoDepthBadge);
    }

    // Missing, future and expired frames cannot trigger even an opt-in edge alert.
    {
        SafetyZoneInput in{};
        in.hasDepthFrame = in.floorValid = true;
        in.validDepthFraction = 0.10f;
        in.nearestObstacleDistM = 2.0f;
        in.nowMs = 1000;
        in.depthFrameMs = 1;
        assert(SafetyZonePolicy::Evaluate(in).level == SafetyZoneLevel::Clear);
        in.validDepthFraction = 1.0f;
        assert(SafetyZonePolicy::Evaluate(in).level == SafetyZoneLevel::Clear);
        const auto unknown = [&] {
            const auto d = SafetyZonePolicy::Evaluate(in);
            assert(d.level == SafetyZoneLevel::UnknownNoDepth && d.showNoDepthBadge);
            assert(!d.showEdgeAlert && !d.mutatesSteamVrChaperone);
        };
        in.validDepthFraction = std::nextafter(1.0f, 2.0f);
        unknown();
        in.validDepthFraction = 0.5f;
        in.edgeAlertOptIn = true;
        in.maxDepthEdgeJumpM = 0.14f;
        in.nowMs = 1001;
        unknown();
        in.nowMs = 1;
        in.depthFrameMs = 0;
        unknown();
        in.depthFrameMs = 2;
        unknown();
    }

    std::printf("SAFETY_ZONE_POLICY_PASS\n");
    return 0;
}
