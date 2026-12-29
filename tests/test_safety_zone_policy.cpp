#include "safety_zone_policy.h"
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

    std::printf("SAFETY_ZONE_POLICY_PASS\n");
    return 0;
}
