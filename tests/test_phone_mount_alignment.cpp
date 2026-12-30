#undef NDEBUG

#include "../driver_vrfusion/src/phone_mount_alignment.h"
#include "../driver_vrfusion/src/hmd_imu.h"

#include <cassert>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <limits>

using namespace vrfusion;
using namespace vrfusion::coordinates;
using namespace vrfusion::phone_mount;

namespace {

constexpr double kTol = 1e-11;

bool Near(double a, double b, double tol = kTol) {
    return std::fabs(a - b) <= tol;
}

double QuatAngularErrorRad(
    const TaggedQuat<OpenVrWorld, HmdLocal>& a,
    const TaggedQuat<OpenVrWorld, HmdLocal>& b) {
    const double dot = std::fabs(a.w() * b.w() + a.x() * b.x() +
                                 a.y() * b.y() + a.z() * b.z());
    return 2.0 * std::acos(dot > 1.0 ? 1.0 : dot);
}

Config ValidConfig() {
    Config c{};
    c.enabled = true;
    c.mountPitchDeg = 0.0;
    c.lrVerticalDisparityPx = 0.0;
    c.sourceWidth = 2160u;
    c.sourceHeight = 1080u;
    c.baseEyeOffsetY = 0.0;
    c.expectedGeneration = 0x100000005ULL;
    c.expectedPair = {11u, 22u};
    return c;
}

SampleHeader ValidHeader(uint64_t gen = 0x100000005ULL) {
    SampleHeader h{};
    h.expectedGeneration = gen;
    h.sampleGeneration = gen;
    h.sequence = 1u;
    h.provenance = Provenance::Synthetic;
    h.pair = {11u, 22u};
    return h;
}

void TestYawFourQuadrantsAnalyticOracle() {
    for (double yawDeg : {0.0, 90.0, 180.0, 270.0}) {
        for (double mountPitchDeg : {5.0, -7.5, 10.0, -10.0}) {
            Config cfg = ValidConfig();
            cfg.mountPitchDeg = mountPitchDeg;
            const auto hdr = ValidHeader();

            // Physically: user holds head strictly level at yawDeg, while phone sits
            // tilted nose-up by mountPitchDeg around its local +X axis.
            const auto qYaw = TaggedQuat<OpenVrWorld, OpenVrWorld>::FromAxisAngle(
                {0.0, 1.0, 0.0}, Radians{yawDeg * kDegToRad}).value();
            const auto qMountTilt = TaggedQuat<OpenVrWorld, PhoneMountLocal>::FromAxisAngle(
                {1.0, 0.0, 0.0}, Radians{mountPitchDeg * kDegToRad}).value();
            const auto worldFromMount = qYaw.Compose(qMountTilt).value();

            const auto res = EvaluatePreview(cfg, hdr, worldFromMount);
            assert(res.valid && res.applied && res.reason == RejectReason::None);
            assert(res.previewOnly && !res.provenanceVerified && !res.mutatesRuntime &&
                   !res.derivesWorldHorizon && !res.physiologicalClaim);
            assert(res.worldFromHead.has_value());

            const auto expected = TaggedQuat<OpenVrWorld, HmdLocal>::FromAxisAngle(
                {0.0, 1.0, 0.0}, Radians{yawDeg * kDegToRad}).value();
            assert(QuatAngularErrorRad(*res.worldFromHead, expected) < 1e-12);
        }
    }
}

void TestNontrivialLocalWorldRotationAndRecenterCommutativity() {
    const double yawDeg = 37.0;
    const double imuPitchDeg = -18.0;
    const double imuRollDeg = 23.0;
    const double mountPitchDeg = 6.25;

    const auto qPitch = TaggedQuat<OpenVrWorld, OpenVrWorld>::FromAxisAngle(
        {1.0, 0.0, 0.0}, Radians{imuPitchDeg * kDegToRad}).value();
    const auto qRoll = TaggedQuat<OpenVrWorld, PhoneMountLocal>::FromAxisAngle(
        {0.0, 0.0, 1.0}, Radians{imuRollDeg * kDegToRad}).value();
    const auto qImuRaw = qPitch.Compose(qRoll).value();

    // Match existing hmd_imu.h::CorrectHmdOrientation yaw pre-multiplication convention.
    ImuSample sample{};
    sample.qw = static_cast<float>(qImuRaw.w());
    sample.qx = static_cast<float>(qImuRaw.x());
    sample.qy = static_cast<float>(qImuRaw.y());
    sample.qz = static_cast<float>(qImuRaw.z());
    const HmdOrientation yawed = CorrectHmdOrientation(sample, yawDeg * kDegToRad);
    const auto worldFromMount = TaggedQuat<OpenVrWorld, PhoneMountLocal>::FromComponents(
        yawed.w, yawed.x, yawed.y, yawed.z).value();

    Config cfg = ValidConfig();
    cfg.mountPitchDeg = mountPitchDeg;
    const auto res = EvaluatePreview(cfg, ValidHeader(), worldFromMount);
    assert(res.valid && res.applied && res.worldFromHead.has_value());

    // Analytic oracle: apply mount pitch BEFORE yaw recenter; by associativity it must match.
    const auto qHeadFromMount = TaggedQuat<HmdLocal, PhoneMountLocal>::FromAxisAngle(
        {1.0, 0.0, 0.0}, Radians{mountPitchDeg * kDegToRad}).value();
    const auto qRawHead = TaggedQuat<OpenVrWorld, PhoneMountLocal>::FromComponents(
        sample.qw, sample.qx, sample.qy, sample.qz).value().Compose(qHeadFromMount.Inverse()).value();
    const auto qYaw = TaggedQuat<OpenVrWorld, OpenVrWorld>::FromAxisAngle(
        {0.0, 1.0, 0.0}, Radians{yawDeg * kDegToRad}).value();
    const auto expected = qYaw.Compose(qRawHead).value();
    assert(QuatAngularErrorRad(*res.worldFromHead, expected) < 1e-12);

    // Check forward vector transforms cleanly and unit norm is preserved.
    const TaggedVec3<HmdLocal, UnitDirection> fwd{0.0, 0.0, -1.0};
    const auto wFwd = res.worldFromHead->Rotate(fwd);
    assert(Near(std::hypot(std::hypot(wFwd.x, wFwd.y), wFwd.z), 1.0));
}

void TestMirrorConventionPreservesPitchSign() {
    // Pitch forward direction (0, sin(p), -cos(p)) and angular velocity around +X
    // keep exact signs under FloorRoom <-> MirroredRoom X reflection.
    const double pRad = 7.0 * kDegToRad;
    const TaggedVec3<FloorRoom, UnitDirection> pitchDir{0.0, std::sin(pRad), -std::cos(pRad)};
    const auto reflDir = ReflectPolarX<MirroredRoom>(pitchDir);
    assert(Near(reflDir.x, 0.0) && Near(reflDir.y, pitchDir.y) && Near(reflDir.z, pitchDir.z));

    const TaggedVec3<FloorRoom, RadiansPerSecond> pitchOmega{1.5, 0.0, 0.0};
    const auto reflOmega = ReflectAxialX<MirroredRoom>(pitchOmega);
    assert(Near(reflOmega.x, 1.5) && Near(reflOmega.y, 0.0) && Near(reflOmega.z, 0.0));
}

void TestSymmetricPerEyeDisparityAndZeroParity() {
    const auto qIdentity = TaggedQuat<OpenVrWorld, PhoneMountLocal>::
        FromComponents(1.0, 0.0, 0.0, 0.0).value();

    // OFF default -> valid=false, applied=false, exact identity, zero deltas.
    {
        Config off{};
        off.sourceWidth = 2160u;
        off.sourceHeight = 1080u;
        off.baseEyeOffsetY = 24.0;
        const auto r = EvaluatePreview(off, ValidHeader(), qIdentity);
        assert(!r.valid && !r.applied && r.reason == RejectReason::Disabled);
        assert(Near(r.leftEye.deltaPx, 0.0) && Near(r.rightEye.deltaPx, 0.0));
        assert(Near(r.leftEye.previewY, 24.0) && Near(r.rightEye.previewY, 24.0));
        assert(Near(r.baseEyeOffsetY, 24.0));
    }

    // Enabled with (0, 0) -> valid=true, applied=false, exact identity.
    {
        Config z = ValidConfig();
        z.baseEyeOffsetY = -15.0;
        const auto r = EvaluatePreview(z, ValidHeader(), qIdentity);
        assert(r.valid && !r.applied && r.reason == RejectReason::None);
        assert(Near(r.leftEye.deltaPx, 0.0) && Near(r.rightEye.deltaPx, 0.0));
        assert(Near(r.leftEye.previewY, -15.0) && Near(r.rightEye.previewY, -15.0));
    }

    // Symmetric split (-d/2, +d/2) preserving baseEyeOffsetY (no double correction).
    {
        Config cfg = ValidConfig();
        cfg.lrVerticalDisparityPx = 11.0;
        cfg.baseEyeOffsetY = 30.0;
        const auto r = EvaluatePreview(cfg, ValidHeader(), qIdentity);
        assert(r.valid && r.applied && r.reason == RejectReason::None);
        assert(Near(r.leftEye.deltaPx, -5.5));
        assert(Near(r.rightEye.deltaPx, +5.5));
        assert(Near(r.leftEye.deltaPx + r.rightEye.deltaPx, 0.0));
        assert(Near(r.rightEye.deltaPx - r.leftEye.deltaPx, 11.0));
        assert(Near(r.baseEyeOffsetY, 30.0));
        assert(Near(r.leftEye.previewY, 24.5) && Near(r.rightEye.previewY, 35.5));
    }
}

void TestFailClosedRejections() {
    const auto q = TaggedQuat<OpenVrWorld, PhoneMountLocal>::
        FromComponents(1.0, 0.0, 0.0, 0.0).value();

    // Unknown and arbitrary invalid Provenance enum values.
    {
        auto h = ValidHeader(); h.provenance = Provenance::Unknown;
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::UnknownProvenance);
        h = ValidHeader(); h.provenance = static_cast<Provenance>(7);
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::UnknownProvenance);
        // OperatorDeclared is accepted for preview only, NEVER marked verified.
        h = ValidHeader(); h.provenance = Provenance::OperatorDeclared;
        const auto opRes = EvaluatePreview(ValidConfig(), h, q);
        assert(opRes.valid && !opRes.provenanceVerified && !opRes.mutatesRuntime);
    }
    // Missing or mismatched phone/mount identity at the SAME generation (both roles).
    {
        auto h = ValidHeader(); h.pair.phoneId = 0;
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::InvalidIdentity);
        h = ValidHeader(); h.pair.mountId = 0;
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::InvalidIdentity);
        h = ValidHeader(); h.pair.phoneId = 99u; // same gen, wrong phone
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::InvalidIdentity);
        h = ValidHeader(); h.pair.mountId = 88u; // same gen, wrong mount
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::InvalidIdentity);
        auto c = ValidConfig(); c.expectedPair.phoneId = 0;
        assert(EvaluatePreview(c, ValidHeader(), q).reason == RejectReason::InvalidIdentity);
        c = ValidConfig(); c.expectedPair.mountId = 0;
        assert(EvaluatePreview(c, ValidHeader(), q).reason == RejectReason::InvalidIdentity);
    }
    // Full 64-bit generation mismatch (high 32 bits differ!).
    {
        auto c = ValidConfig();
        auto h = ValidHeader(0x100000005ULL);
        h.sampleGeneration = 0x200000005ULL;
        assert(EvaluatePreview(c, h, q).reason == RejectReason::InvalidGeneration);
        c.expectedGeneration = 0;
        assert(EvaluatePreview(c, h, q).reason == RejectReason::InvalidGeneration);
    }
    // Revoked, stale, sequence 0, already corrected.
    {
        auto h = ValidHeader(); h.revoked = true;
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::Revoked);
        h = ValidHeader(); h.stale = true;
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::Stale);
        h = ValidHeader(); h.sequence = 0;
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::Stale);
        h = ValidHeader(); h.alreadyCorrected = true;
        assert(EvaluatePreview(ValidConfig(), h, q).reason == RejectReason::AlreadyCorrected);
    }
    // Dimensions, NaN/Inf, out-of-range pitch/disparity, base+delta out of bounds.
    {
        auto c = ValidConfig(); c.sourceWidth = 2159u;
        assert(EvaluatePreview(c, ValidHeader(), q).reason == RejectReason::InvalidDimensions);
        c = ValidConfig(); c.mountPitchDeg = std::numeric_limits<double>::quiet_NaN();
        assert(EvaluatePreview(c, ValidHeader(), q).reason == RejectReason::NonFinite);
        c = ValidConfig(); c.mountPitchDeg = 10.01;
        assert(EvaluatePreview(c, ValidHeader(), q).reason == RejectReason::PitchOutOfRange);
        c = ValidConfig(); c.lrVerticalDisparityPx = -15.01;
        assert(EvaluatePreview(c, ValidHeader(), q).reason == RejectReason::DisparityOutOfRange);
        c = ValidConfig(); c.baseEyeOffsetY = 268.0; c.lrVerticalDisparityPx = 10.0; // 268+5=273 > 1080/4=270
        assert(EvaluatePreview(c, ValidHeader(), q).reason == RejectReason::DisparityOutOfBounds);
    }
}

} // namespace

int main() {
    TestYawFourQuadrantsAnalyticOracle();
    TestNontrivialLocalWorldRotationAndRecenterCommutativity();
    TestMirrorConventionPreservesPitchSign();
    TestSymmetricPerEyeDisparityAndZeroParity();
    TestFailClosedRejections();
    std::printf("PHONE_MOUNT_ALIGNMENT_PASS\n");
    return 0;
}
