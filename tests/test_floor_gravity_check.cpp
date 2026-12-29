#include "floor_gravity_check.h"
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <limits>

using namespace vrfusion_diag;

namespace {
void Require(bool cond, const char* msg) {
    if (!cond) {
        std::fprintf(stderr, "FAIL: %s\n", msg);
        std::exit(1);
    }
}
} // namespace

int main() {
    constexpr double kPi = 3.14159265358979323846;
    constexpr double kDegToRad = kPi / 180.0;
    constexpr double kRadToDeg = 180.0 / kPi;

    // 1. Aligned floor normal and gravity up -> Consistent.
    {
        const auto r = CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0});
        Require(r.status == FloorGravityStatus::Consistent, "aligned consistent");
        Require(r.angleDeg < 1e-12, "aligned angle zero");
        Require(!r.mutatesSavedFloor, "aligned read-only");
    }

    // 2. 5 deg tilt -> WarningSkew.
    {
        const double a = 5.0 * kDegToRad;
        const auto r = CheckFloorVsGravity({std::sin(a), std::cos(a), 0.0}, {0.0, 1.0, 0.0});
        Require(r.status == FloorGravityStatus::WarningSkew, "5 deg warning");
        Require(std::fabs(r.angleDeg - 5.0) < 1e-9, "5 deg precision");
        Require(!r.mutatesSavedFloor, "5 deg read-only");
    }

    // 3. 12 deg tilt -> CriticalDiscrepancy.
    {
        const double a = 12.0 * kDegToRad;
        const auto r = CheckFloorVsGravity({0.0, std::cos(a), std::sin(a)}, {0.0, 1.0, 0.0});
        Require(r.status == FloorGravityStatus::CriticalDiscrepancy, "12 deg critical");
        Require(std::fabs(r.angleDeg - 12.0) < 1e-9, "12 deg precision");
        Require(!r.mutatesSavedFloor, "12 deg read-only");
    }

    // 4. Inverted normal (~180 deg) must be CriticalDiscrepancy, NOT Consistent.
    {
        const auto r = CheckFloorVsGravity({0.0, -1.0, 0.0}, {0.0, 1.0, 0.0});
        Require(r.status == FloorGravityStatus::CriticalDiscrepancy, "inverted critical");
        Require(std::fabs(r.angleDeg - 180.0) < 1e-9, "inverted 180 deg");
        Require(!r.mutatesSavedFloor, "inverted read-only");
    }

    // 5. Degenerate / NaN / Inf / bad thresholds fail closed to InvalidInput.
    {
        const double inf = std::numeric_limits<double>::infinity();
        const double nan = std::numeric_limits<double>::quiet_NaN();
        Require(CheckFloorVsGravity({0.0, 0.0, 0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::InvalidInput, "zero normal");
        Require(CheckFloorVsGravity({-0.0, -0.0, -0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::InvalidInput, "neg zero normal");
        Require(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 0.0, 0.0}).status == FloorGravityStatus::InvalidInput, "zero gravity");
        Require(CheckFloorVsGravity({nan, 1.0, 0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::InvalidInput, "nan normal");
        Require(CheckFloorVsGravity({0.0, inf, 0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::InvalidInput, "inf normal");
        Require(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0}, 8.0, 3.0).status == FloorGravityStatus::InvalidInput, "inverted thresholds");
        Require(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0}, 3.0, 3.0).status == FloorGravityStatus::InvalidInput, "equal thresholds");
        Require(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0}, 0.0, 8.0).status == FloorGravityStatus::InvalidInput, "zero warning threshold");
        Require(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0}, -1.0, 8.0).status == FloorGravityStatus::InvalidInput, "neg warning threshold");
        Require(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0}, 180.0, 180.0).status == FloorGravityStatus::InvalidInput, "warning 180");
        Require(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0}, 3.0, 180.0001).status == FloorGravityStatus::InvalidInput, "critical > 180");
        Require(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0}, nan, 8.0).status == FloorGravityStatus::InvalidInput, "nan warning");
        Require(CheckFloorVsGravity({0.0, 1.0, 0.0}, {0.0, 1.0, 0.0}, 3.0, inf).status == FloorGravityStatus::InvalidInput, "inf critical");
        // criticalDeg == 180.0 is valid and matches antiparallel normal.
        const auto r180 = CheckFloorVsGravity({0.0, -1.0, 0.0}, {0.0, 1.0, 0.0}, 90.0, 180.0);
        Require(r180.status == FloorGravityStatus::CriticalDiscrepancy, "critical == 180 accepted");
        Require(!r180.mutatesSavedFloor, "critical == 180 read-only");
    }

    // 6. Huge finite vectors must not overflow norm or dot product.
    {
        const auto rDiag = CheckFloorVsGravity({1e200, 1e200, 0.0}, {0.0, 1e200, 0.0});
        Require(rDiag.status == FloorGravityStatus::CriticalDiscrepancy, "huge 45 deg critical");
        Require(std::fabs(rDiag.angleDeg - 45.0) < 1e-9, "huge 45 deg angle");
        Require(!rDiag.mutatesSavedFloor, "huge diag read-only");

        const auto rMax = CheckFloorVsGravity({0.0, 1e308, 0.0}, {0.0, 1e308, 0.0});
        Require(rMax.status == FloorGravityStatus::Consistent, "1e308 aligned consistent");
        Require(rMax.angleDeg < 1e-12, "1e308 aligned angle zero");
        Require(!rMax.mutatesSavedFloor, "1e308 read-only");
    }

    // 7. Minimum length floor (1e-4) handles diagonal vectors accurately.
    {
        // sqrt(3) * 6e-5 ~= 1.03923e-4 >= 1e-4 -> valid
        const auto rOk = CheckFloorVsGravity({6e-5, 6e-5, 6e-5}, {0.0, 1.0, 0.0});
        Require(rOk.status == FloorGravityStatus::CriticalDiscrepancy, "tiny valid diagonal");
        // sqrt(3) * 5e-5 ~= 8.66025e-5 < 1e-4 -> InvalidInput
        const auto rLow = CheckFloorVsGravity({5e-5, 5e-5, 5e-5}, {0.0, 1.0, 0.0});
        Require(rLow.status == FloorGravityStatus::InvalidInput, "tiny degenerate diagonal");
    }

    // 8. Small-angle and near-180 precision via atan2(|u x g|, u . g).
    {
        const double epsRad = 1e-8;
        const auto rSmall = CheckFloorVsGravity({std::sin(epsRad), std::cos(epsRad), 0.0}, {0.0, 1.0, 0.0});
        Require(rSmall.status == FloorGravityStatus::Consistent, "1e-8 rad consistent");
        const double expectedSmallDeg = epsRad * kRadToDeg;
        Require(std::fabs(rSmall.angleDeg - expectedSmallDeg) < 1e-12, "1e-8 rad preserved by atan2");

        const double nearPiEps = 1e-6;
        const auto rNearPi = CheckFloorVsGravity({std::sin(nearPiEps), -std::cos(nearPiEps), 0.0}, {0.0, 1.0, 0.0});
        Require(rNearPi.status == FloorGravityStatus::CriticalDiscrepancy, "near pi critical");
        const double expectedNearPiDeg = 180.0 - nearPiEps * kRadToDeg;
        Require(std::fabs(rNearPi.angleDeg - expectedNearPiDeg) < 1e-9, "near pi precision");
    }

    // 9. Strict >= threshold boundaries.
    {
        const double justBelowWarn = 2.999 * kDegToRad;
        Require(CheckFloorVsGravity({std::sin(justBelowWarn), std::cos(justBelowWarn), 0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::Consistent, "below warn");
        const double justAboveWarn = 3.001 * kDegToRad;
        Require(CheckFloorVsGravity({std::sin(justAboveWarn), std::cos(justAboveWarn), 0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::WarningSkew, "above warn");
        const double justBelowCrit = 7.999 * kDegToRad;
        Require(CheckFloorVsGravity({std::sin(justBelowCrit), std::cos(justBelowCrit), 0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::WarningSkew, "below crit");
        const double justAboveCrit = 8.001 * kDegToRad;
        Require(CheckFloorVsGravity({std::sin(justAboveCrit), std::cos(justAboveCrit), 0.0}, {0.0, 1.0, 0.0}).status == FloorGravityStatus::CriticalDiscrepancy, "above crit");
    }

    std::printf("FLOOR_GRAVITY_CHECK_PASS\n");
    return 0;
}
