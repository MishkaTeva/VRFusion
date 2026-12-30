#include "../../driver_vrfusion/src/lens_calibration_preview.h"

#include <cstring>
#include <iomanip>
#include <iostream>
#include <string>
#include <vector>

using namespace vrfusion::lens_preview;

namespace {

std::vector<Correspondence> MakeSyntheticPoints(const RadialCoeffs& truth, size_t count) {
    std::vector<Correspondence> pts;
    pts.reserve(count);
    for (size_t i = 0; i < count; ++i) {
        const double r = 0.15 + (truth.maxR - 0.15) * (static_cast<double>(i) / static_cast<double>(count - 1));
        pts.push_back({r, ForwardRadius(truth, r)});
    }
    return pts;
}

// Never prints raw phoneId, mountId, generation, epoch, or arbitrary user args.
void PrintFit(const char* label, const FitResult& r) {
    std::cout << std::fixed << std::setprecision(8)
              << "label=" << label
              << " valid=" << (r.valid ? 1 : 0)
              << " non_identity_preview=" << (r.nonIdentityPreview ? 1 : 0)
              << " reject=" << RejectReasonName(r.reason)
              << " preview_only=" << (r.previewOnly ? 1 : 0)
              << " provenance_verified=" << (r.provenanceVerified ? 1 : 0)
              << " runtime_applied=" << (r.runtimeApplied ? 1 : 0)
              << " physical_lens_claim=" << (r.physicalLensClaim ? 1 : 0)
              << " k1=" << r.coeffs.k1
              << " k2=" << r.coeffs.k2
              << " min_deriv=" << r.minDerivativeOnDomain
              << " max_res=" << r.maxResidual
              << " cond=" << r.conditionNumber
              << "\n";
}

int RunSynthetic() {
    Scope sc{};
    sc.expectedGeneration = 0x100000009ULL;
    sc.sampleGeneration = 0x100000009ULL;
    sc.expectedEpoch = 0x200000003ULL;
    sc.sampleEpoch = 0x200000003ULL;
    sc.expectedPhoneId = 1001u;
    sc.phoneId = 1001u;
    sc.expectedMountId = 2002u;
    sc.mountId = 2002u;
    sc.sequence = 1u;
    sc.provenance = Provenance::Synthetic;

    const EyeDomain leftDom{528.0, 534.0, 540.0, 1.0};
    const EyeDomain rightDom{1628.0, 546.0, 540.0, 1.0};
    const struct { Eye eye; const EyeDomain* dom; Channel ch; const char* name; RadialCoeffs truth; } cases[] = {
        {Eye::Left, &leftDom, Channel::Red, "left_r", {-0.14, 0.08, 1.0}},
        {Eye::Left, &leftDom, Channel::Green, "left_g", {-0.12, 0.06, 1.0}},
        {Eye::Left, &leftDom, Channel::Blue, "left_b", {-0.10, 0.05, 1.0}},
        {Eye::Right, &rightDom, Channel::Red, "right_r", {-0.14, 0.08, 1.0}},
        {Eye::Right, &rightDom, Channel::Green, "right_g", {-0.12, 0.06, 1.0}},
        {Eye::Right, &rightDom, Channel::Blue, "right_b", {-0.10, 0.05, 1.0}},
    };

    for (const auto& cs : cases) {
        const auto pts = MakeSyntheticPoints(cs.truth, 9u);
        const auto fit = FitRadialChannel(true, cs.eye, cs.ch, sc, *cs.dom, pts);
        if (!fit.valid || !fit.nonIdentityPreview || fit.provenanceVerified || fit.runtimeApplied) return 3;
        PrintFit(cs.name, fit);
    }
    return 0;
}

} // namespace

int main(int argc, char** argv) {
    if (argc == 1) {
        FitResult off{};
        PrintFit("default_off", off);
        return 0;
    }
    if (argc == 2 && std::strcmp(argv[1], "--synthetic") == 0) {
        return RunSynthetic();
    }
    std::cerr << "unsupported_args\n";
    return 2;
}
