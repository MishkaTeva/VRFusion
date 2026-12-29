#include "floor_gravity_check.h"
#include <cassert>
#include <cmath>
#include <cstdio>

using namespace vrfusion_diag;

int main() {
    constexpr double kDegToRad = 3.14159265358979323846 / 180.0;

    // 1. Aligned floor normal and gravity up -> Consistent.
    {
        const auto r = CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0});
        assert(r.status == FloorGravityStatus::Consistent);
        assert(r.angleDeg < 1e-6);
        assert(!r.mutatesSavedFloor);
    }

    // 2. 5 deg tilt -> WarningSkew.
    {
        const double a = 5.0 * kDegToRad;
        const auto r = CheckFloorVsGravity({std::sin(a), std::cos(a), 0.0}, {0.0, 1.0, 0.0});
        assert(r.status == FloorGravityStatus::WarningSkew);
        assert(std::fabs(r.angleDeg - 5.0) < 1e-4);
        assert(!r.mutatesSavedFloor);
    }

    // 3. 12 deg tilt -> CriticalDiscrepancy.
    {
        const double a = 12.0 * kDegToRad;
        const auto r = CheckFloorVsGravity({0.0, std::cos(a), std::sin(a)}, {0.0, 1.0, 0.0});
        assert(r.status == FloorGravityStatus::CriticalDiscrepancy);
        assert(std::fabs(r.angleDeg - 12.0) < 1e-4);
    }

    // 4. Inverted normal (~180 deg) must be CriticalDiscrepancy, NOT Consistent.
    {
        const auto r = CheckFloorVsGravity({0.0, -1.0, 0.0}, {0.0, 1.0, 0.0});
        assert(r.status == FloorGravityStatus::CriticalDiscrepancy);
        assert(std::fabs(r.angleDeg - 180.0) < 1e-4);
    }

    // 5. Degenerate / NaN / bad thresholds fail closed to InvalidInput.
    {
        assert(CheckFloorVsGravity({0.0, 0.0, 0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::InvalidInput);
        assert(CheckFloorVsGravity({NAN, 1.0, 0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::InvalidInput);
        assert(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0}, 8.0, 3.0).status == FloorGravityStatus::InvalidInput);
    }

    std::printf("FLOOR_GRAVITY_CHECK_PASS\n");
    return 0;
}
