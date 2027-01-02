#pragma once
#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>

namespace vrfusion_fbt {

// A4/D4: Opt-in bone-length preservation, soft stance foot-lock, and analytic
// 2-bone knee-hinge IK for standing Kinect FBT.
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// Coordinate contract:
//   - All inputs MUST be unmirrored right-handed room coordinates in metres
//     (OpenVR convention: +X right = rHip - lHip, +Y up, -Z forward, det=+1).
//   - Floor Y in unmirrored room space equals the caller's heightOffset (not 0).
//   - Default disabled (opt-in). Thresholds are conservative hypotheses pending
//     B5 replay and live VRChat verification.

struct LegVec3d {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

enum class LegCalibState : uint8_t {
    Collecting = 0,
    Refining = 1,
    Frozen = 2,
};

enum class FootLockState : uint8_t {
    Unlocked = 0,
    Locked = 1,
    Releasing = 2,
};

struct LegLengths {
    double thigh = 0.0;
    double shin = 0.0;
    double foot = 0.0;
};

struct LegJointInput {
    bool tracked = false;     // Strictly NUI_SKELETON_POSITION_TRACKED for all 4 joints.
    bool configured = false;  // True when user XYZ offset or placementChange owns this leg.
    LegVec3d hip{};
    LegVec3d knee{};
    LegVec3d ankle{};
    LegVec3d foot{};
};

struct LegKinematicsInput {
    bool enabled = false;
    bool frameFresh = false;
    bool roomStable = false;
    bool floorValid = false;
    bool tiltStable = false;
    bool seated = false;
    bool freezeActive = false;
    bool pelvisValid = false;
    uint64_t timestampMs = 0;
    double floorY = 0.0;
    LegVec3d hipRight{1.0, 0.0, 0.0};
    LegVec3d pelvisForward{0.0, 0.0, -1.0};
    LegJointInput legs[2]{};  // 0 = anatomical left, 1 = anatomical right.
};

struct LegJointOutput {
    LegVec3d knee{};
    LegVec3d ankle{};
    LegVec3d foot{};
    LegCalibState calibState = LegCalibState::Collecting;
    FootLockState lockState = FootLockState::Unlocked;
    double lockWeight = 0.0;
    LegLengths lengths{};
    bool ikApplied = false;
};

struct LegKinematicsOutput {
    LegJointOutput legs[2]{};
    double stanceWeight[2]{0.0, 0.0};
    bool valid = false;
};

namespace leg_detail {

constexpr double kMaxCoordAbsM = 10.0;
constexpr double kMinThighShinM = 0.22;
constexpr double kMaxThighShinM = 0.65;
constexpr double kMinFootM = 0.05;
constexpr double kMaxFootM = 0.35;
constexpr double kMinShinThighRatio = 0.60;
constexpr double kMaxShinThighRatio = 1.45;
constexpr double kMaxBilateralFrameDiffM = 0.10;
constexpr double kMaxBilateralSeedDiffM = 0.08;
constexpr double kCalibFootFloorMinM = -0.08;
constexpr double kCalibFootFloorMaxM = 0.20;
constexpr double kCalibHipFloorMinM = 0.45;
constexpr double kCalibHipFloorMaxM = 1.40;
constexpr double kCalibVerticalDropMinM = 0.15;
constexpr double kCalibMaxJointSpeedMs = 1.5;
constexpr double kMinDtSec = 0.012;
constexpr double kMaxDtSec = 0.250;
constexpr uint64_t kMaxGapMs = 250;
constexpr std::size_t kSeedSamples = 15;
constexpr uint64_t kMinSeedSpanMs = 300;
constexpr double kSeedMaxMadM = 0.025;
constexpr std::size_t kRefineSamples = 30;
constexpr double kRefineOutlierGateM = 0.04;
constexpr double kRefineEmaAlpha = 0.08;
constexpr double kRefineSeedClampM = 0.03;

constexpr double kLockEnterFloorMinM = -0.06;
constexpr double kLockEnterFloorMaxM = 0.14;
constexpr double kLockEnterAnchorRadiusM = 0.035;
constexpr double kLockEnterSpeedMs = 0.25;
constexpr uint64_t kLockEnterDwellMs = 150;
constexpr uint8_t kLockEnterDwellFrames = 4;
constexpr double kLockRampInSec = 0.045;
constexpr double kLockRampOutSec = 0.100;
constexpr double kMaxRampDtSec = 0.100;

constexpr double kUnlockFloorMinM = -0.10;
constexpr double kUnlockFloorMaxM = 0.19;
constexpr double kUnlockLiftVyMs = 0.25;
constexpr double kUnlockSpeedSoftMs = 0.45;
constexpr double kUnlockSpeedHardMs = 0.80;
constexpr double kUnlockSlipXzM = 0.065;
constexpr double kUnlockSlip3dM = 0.080;
constexpr double kUnlockPivotCos = 0.9063077870366499; // cos(25 deg)
constexpr double kUnlockOverStretchRatio = 1.005;
constexpr double kMinFootDirXzM = 0.03;

constexpr double kContactSpeedEmaAlpha = 0.35;
constexpr double kPoleTempBlendAlpha = 0.50;

inline bool IsFinite(double v) noexcept { return std::isfinite(v); }
inline bool IsFiniteVec(LegVec3d v) noexcept {
    return IsFinite(v.x) && IsFinite(v.y) && IsFinite(v.z);
}
inline bool IsPlausiblePoint(LegVec3d v) noexcept {
    return IsFiniteVec(v) &&
           std::fabs(v.x) <= kMaxCoordAbsM &&
           std::fabs(v.y) <= kMaxCoordAbsM &&
           std::fabs(v.z) <= kMaxCoordAbsM;
}
inline LegVec3d Sub(LegVec3d a, LegVec3d b) noexcept {
    return {a.x - b.x, a.y - b.y, a.z - b.z};
}
inline LegVec3d Add(LegVec3d a, LegVec3d b) noexcept {
    return {a.x + b.x, a.y + b.y, a.z + b.z};
}
inline LegVec3d Mul(LegVec3d v, double s) noexcept {
    return {v.x * s, v.y * s, v.z * s};
}
inline LegVec3d Lerp(LegVec3d a, LegVec3d b, double t) noexcept {
    const double u = 1.0 - t;
    return {a.x * u + b.x * t, a.y * u + b.y * t, a.z * u + b.z * t};
}
inline double Dot(LegVec3d a, LegVec3d b) noexcept {
    return a.x * b.x + a.y * b.y + a.z * b.z;
}
inline LegVec3d Cross(LegVec3d a, LegVec3d b) noexcept {
    return {
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    };
}
inline double Norm(LegVec3d v) noexcept {
    return std::hypot(std::hypot(v.x, v.y), v.z);
}
inline double NormXz(LegVec3d v) noexcept {
    return std::hypot(v.x, v.z);
}
inline bool Normalize(LegVec3d v, LegVec3d& out, double minLen = 1e-5) noexcept {
    const double n = Norm(v);
    if (!IsFinite(n) || n < minLen) return false;
    out = {v.x / n, v.y / n, v.z / n};
    return IsFiniteVec(out);
}
inline double Clamp(double v, double lo, double hi) noexcept {
    return (std::max)(lo, (std::min)(hi, v));
}
inline double Smoothstep(double edge0, double edge1, double x) noexcept {
    const double t = Clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}
inline bool ValidHumanLengths(const LegLengths& len) noexcept {
    if (!IsFinite(len.thigh) || !IsFinite(len.shin) || !IsFinite(len.foot)) return false;
    if (len.thigh < kMinThighShinM || len.thigh > kMaxThighShinM) return false;
    if (len.shin < kMinThighShinM || len.shin > kMaxThighShinM) return false;
    if (len.foot < kMinFootM || len.foot > kMaxFootM) return false;
    const double ratio = len.shin / len.thigh;
    return ratio >= kMinShinThighRatio && ratio <= kMaxShinThighRatio;
}
inline double MedianFixed(std::array<double, kSeedSamples> vals, std::size_t n) noexcept {
    for (std::size_t i = 1; i < n; ++i) {
        const double key = vals[i];
        std::size_t j = i;
        while (j > 0 && vals[j - 1] > key) {
            vals[j] = vals[j - 1];
            --j;
        }
        vals[j] = key;
    }
    return vals[n / 2];
}
inline double MadFixed(const std::array<double, kSeedSamples>& vals, std::size_t n, double med) noexcept {
    std::array<double, kSeedSamples> dev{};
    for (std::size_t i = 0; i < n; ++i) dev[i] = std::fabs(vals[i] - med);
    return MedianFixed(dev, n);
}
inline LegVec3d ProjectPerp(LegVec3d v, LegVec3d axisUnit) noexcept {
    const double d = Dot(v, axisUnit);
    return Sub(v, Mul(axisUnit, d));
}
inline LegVec3d LeastAlignedFallback(LegVec3d axisUnit) noexcept {
    const double ax = std::fabs(axisUnit.x);
    const double ay = std::fabs(axisUnit.y);
    const double az = std::fabs(axisUnit.z);
    if (az <= ax && az <= ay) return {0.0, 0.0, -1.0};
    if (ax <= ay) return {1.0, 0.0, 0.0};
    return {0.0, 1.0, 0.0};
}

} // namespace leg_detail

// Pure analytic 2-bone IK preserving exact thigh (L1) and shin (L2) lengths.
// Uses law-of-cosines directly without acos/sin/cos to avoid domain NaNs.
inline bool SolveTwoBoneLegIk(
    LegVec3d hip,
    LegVec3d rawKnee,
    LegVec3d targetAnkle,
    double L1,
    double L2,
    LegVec3d hipRight,
    LegVec3d pelvisForward,
    bool pelvisValid,
    bool hasPrevPole,
    LegVec3d prevPole,
    LegVec3d& outKnee,
    LegVec3d& outAnkle,
    LegVec3d& outPole) noexcept {
    using namespace leg_detail;
    if (!IsPlausiblePoint(hip) || !IsPlausiblePoint(rawKnee) || !IsPlausiblePoint(targetAnkle)) return false;
    if (!IsFinite(L1) || !IsFinite(L2) || L1 <= 1e-4 || L2 <= 1e-4) return false;

    const LegVec3d dVec = Sub(targetAnkle, hip);
    const double dRaw = Norm(dVec);
    if (!IsFinite(dRaw)) return false;
    LegVec3d dUnit{0.0, -1.0, 0.0};
    if (dRaw >= 1e-5) {
        dUnit = Mul(dVec, 1.0 / dRaw);
    }

    const double sumL = L1 + L2;
    const double maxReach = (std::max)(0.0, sumL - (std::max)(1e-3, 0.001 * sumL));
    const double minReach = (std::min)(maxReach, (std::max)(std::fabs(L1 - L2) + 1e-3, 0.05 * sumL));
    const double d = Clamp(dRaw, minReach, maxReach);
    if (!IsFinite(d) || d <= 1e-5) return false;

    const LegVec3d ankle = Add(hip, Mul(dUnit, d));
    const double a = (L1 * L1 - L2 * L2 + d * d) / (2.0 * d);
    const double hSq = (std::max)(0.0, L1 * L1 - a * a);
    const double h = std::sqrt(hSq);
    if (!IsFinite(a) || !IsFinite(h)) return false;

    // Anatomical forward knee hinge: right-handed hipRight x dUnit.
    // Standing: (+1,0,0) x (0,-1,0) = (0,0,-1) forward.
    // Seated:   (+1,0,0) x (0,0,-1) = (0,+1,0) up.
    LegVec3d pAnatUnit{};
    bool hasAnat = false;
    LegVec3d rightUnit{};
    if (Normalize(hipRight, rightUnit, 1e-4)) {
        const LegVec3d pAnat = Cross(rightUnit, dUnit);
        hasAnat = Normalize(pAnat, pAnatUnit, 0.20);
    }
    if (!hasAnat && pelvisValid) {
        LegVec3d fwdUnit{};
        if (Normalize(pelvisForward, fwdUnit, 1e-4)) {
            hasAnat = Normalize(ProjectPerp(fwdUnit, dUnit), pAnatUnit, 0.20);
        }
    }
    if (!hasAnat && hasPrevPole) {
        hasAnat = Normalize(ProjectPerp(prevPole, dUnit), pAnatUnit, 0.20);
    }
    if (!hasAnat) {
        if (!Normalize(ProjectPerp(LeastAlignedFallback(dUnit), dUnit), pAnatUnit, 1e-5)) {
            return false;
        }
    }

    // Blend measured knee bend plane when knee is cleanly off the hip->ankle axis,
    // suppressing implausible backward hyperextension flips.
    const LegVec3d pMeas = ProjectPerp(Sub(rawKnee, hip), dUnit);
    const double mLen = Norm(pMeas);
    LegVec3d candUnit = pAnatUnit;
    if (IsFinite(mLen) && mLen >= 0.02) {
        const LegVec3d pMeasUnit = Mul(pMeas, 1.0 / mLen);
        double wMeas = Smoothstep(0.02, 0.08, mLen);
        const double align = Dot(pMeasUnit, pAnatUnit);
        if ((mLen < 0.08 && align < -0.25) || (mLen >= 0.08 && align < -0.70)) {
            wMeas = 0.0;
        }
        if (wMeas > 0.0) {
            const LegVec3d blended = Add(Mul(pMeasUnit, wMeas), Mul(pAnatUnit, 1.0 - wMeas));
            if (!Normalize(blended, candUnit, 1e-4)) {
                candUnit = pAnatUnit;
            }
        }
    }

    LegVec3d poleUnit = candUnit;
    if (hasPrevPole) {
        LegVec3d prevPerp{};
        if (Normalize(ProjectPerp(prevPole, dUnit), prevPerp, 1e-4) && Dot(prevPerp, candUnit) > 0.0) {
            const LegVec3d smoothed = Add(Mul(prevPerp, 1.0 - kPoleTempBlendAlpha), Mul(candUnit, kPoleTempBlendAlpha));
            if (!Normalize(smoothed, poleUnit, 1e-4)) {
                poleUnit = candUnit;
            }
        }
    }

    const LegVec3d knee = Add(Add(hip, Mul(dUnit, a)), Mul(poleUnit, h));
    if (!IsFiniteVec(knee) || !IsFiniteVec(ankle) || !IsFiniteVec(poleUnit)) return false;
    if (std::fabs(Norm(Sub(knee, hip)) - L1) > 1e-3) return false;
    if (std::fabs(Norm(Sub(ankle, knee)) - L2) > 1e-3) return false;

    outKnee = knee;
    outAnkle = ankle;
    outPole = poleUnit;
    return true;
}

class LegKinematicsGuard {
public:
    void Reset() noexcept {
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        for (auto& leg : legs_) leg = LegState{};
    }

    // Drop locks and uncommitted calibration buffers while retaining Frozen lengths.
    void ReleaseLocks() noexcept {
        for (auto& leg : legs_) {
            leg.ClearLock();
            leg.ClearPrevPose();
            leg.hasPole = false;
            leg.prevPole = {};
            if (leg.calibState != LegCalibState::Frozen) {
                leg.ClearCalibBuffers();
                leg.calibState = LegCalibState::Collecting;
                leg.lengths = {};
                leg.seedMedian = {};
            }
        }
    }

    LegKinematicsOutput Update(const LegKinematicsInput& in) noexcept {
        using namespace leg_detail;
        LegKinematicsOutput out{};
        for (std::size_t i = 0; i < 2; ++i) {
            out.legs[i].knee = in.legs[i].knee;
            out.legs[i].ankle = in.legs[i].ankle;
            out.legs[i].foot = in.legs[i].foot;
            out.legs[i].calibState = legs_[i].calibState;
            out.legs[i].lengths = legs_[i].lengths;
        }

        if (!in.enabled || in.seated || in.freezeActive ||
            in.timestampMs == 0 || !IsFinite(in.floorY) ||
            (hasTimestamp_ && in.timestampMs < lastTimestampMs_)) {
            Reset();
            for (std::size_t i = 0; i < 2; ++i) {
                out.legs[i].calibState = LegCalibState::Collecting;
                out.legs[i].lengths = {};
            }
            return out;
        }
        if (hasTimestamp_ && in.timestampMs == lastTimestampMs_) {
            // Duplicate timestamp: do not mutate calibration, dwell, or ramps.
            for (std::size_t i = 0; i < 2; ++i) {
                out.legs[i].lockState = legs_[i].lockState;
                out.legs[i].lockWeight = legs_[i].lockWeight;
                out.stanceWeight[i] = legs_[i].lockWeight;
            }
            return out;
        }
        if (hasTimestamp_ && (in.timestampMs - lastTimestampMs_) > kMaxGapMs) {
            ReleaseLocks();
        }
        if (!in.frameFresh || !in.roomStable || !in.floorValid || !in.tiltStable) {
            ReleaseLocks();
            for (std::size_t i = 0; i < 2; ++i) {
                out.legs[i].calibState = legs_[i].calibState;
                out.legs[i].lengths = legs_[i].lengths;
            }
            hasTimestamp_ = true;
            lastTimestampMs_ = in.timestampMs;
            return out;
        }

        const bool hasPrevTs = hasTimestamp_;
        const uint64_t prevTs = lastTimestampMs_;
        hasTimestamp_ = true;
        lastTimestampMs_ = in.timestampMs;
        const double dtSec = hasPrevTs ? (static_cast<double>(in.timestampMs - prevTs) / 1000.0) : 0.0;

        // Pre-compute raw bone lengths for bilateral symmetry gating during calibration.
        bool rawOk[2]{false, false};
        LegLengths rawLen[2]{};
        for (std::size_t i = 0; i < 2; ++i) {
            const auto& j = in.legs[i];
            if (!j.configured && j.tracked &&
                IsPlausiblePoint(j.hip) && IsPlausiblePoint(j.knee) &&
                IsPlausiblePoint(j.ankle) && IsPlausiblePoint(j.foot)) {
                rawLen[i] = {
                    Norm(Sub(j.knee, j.hip)),
                    Norm(Sub(j.ankle, j.knee)),
                    Norm(Sub(j.foot, j.ankle)),
                };
                rawOk[i] = ValidHumanLengths(rawLen[i]);
            }
        }
        const bool bilateralFrameOk = !(rawOk[0] && rawOk[1]) ||
            (std::fabs(rawLen[0].thigh - rawLen[1].thigh) <= kMaxBilateralFrameDiffM &&
             std::fabs(rawLen[0].shin - rawLen[1].shin) <= kMaxBilateralFrameDiffM);

        for (std::size_t i = 0; i < 2; ++i) {
            LegState& st = legs_[i];
            const LegState& other = legs_[1 - i];
            const LegJointInput& j = in.legs[i];
            LegJointOutput& o = out.legs[i];

            if (j.configured || !j.tracked ||
                !IsPlausiblePoint(j.hip) || !IsPlausiblePoint(j.knee) ||
                !IsPlausiblePoint(j.ankle) || !IsPlausiblePoint(j.foot)) {
                st.ClearLock();
                st.ClearPrevPose();
                st.hasPole = false;
                st.prevPole = {};
                if (j.configured && st.calibState != LegCalibState::Frozen) {
                    st.ClearCalibBuffers();
                    st.calibState = LegCalibState::Collecting;
                }
                o.calibState = st.calibState;
                o.lengths = st.lengths;
                continue;
            }

            // A planted toe is not a stationary foot: heel raise or ankle
            // motion must not inherit a ground lock from that toe alone.
            double rawSpeed = 0.0;
            double contactLiftVy = 0.0;
            double maxJointSpeed = 0.0;
            bool dtGoodForSpeed = false;
            if (st.hasPrevPose && dtSec >= kMinDtSec && dtSec <= kMaxDtSec) {
                dtGoodForSpeed = true;
                const LegVec3d df = Sub(j.foot, st.prevFoot);
                const LegVec3d da = Sub(j.ankle, st.prevAnkle);
                rawSpeed = (std::max)(Norm(df), Norm(da)) / dtSec;
                contactLiftVy = (std::max)(df.y, da.y) / dtSec;
                const double sHip = Norm(Sub(j.hip, st.prevHip)) / dtSec;
                const double sKnee = Norm(Sub(j.knee, st.prevKnee)) / dtSec;
                maxJointSpeed = (std::max)((std::max)(sHip, sKnee), rawSpeed);
                if (!st.hasFiltSpeed) {
                    st.filtContactSpeed = rawSpeed;
                    st.hasFiltSpeed = true;
                } else {
                    st.filtContactSpeed = st.filtContactSpeed * (1.0 - kContactSpeedEmaAlpha) + rawSpeed * kContactSpeedEmaAlpha;
                }
            }
            const double footAboveFloor = j.foot.y - in.floorY;
            const double hipAboveFloor = j.hip.y - in.floorY;

            // A. Calibration feed (strictly raw unmirrored joints, never IK outputs).
            if (rawOk[i] && bilateralFrameOk && dtGoodForSpeed &&
                st.calibState != LegCalibState::Frozen &&
                footAboveFloor >= kCalibFootFloorMinM && footAboveFloor <= kCalibFootFloorMaxM &&
                hipAboveFloor >= kCalibHipFloorMinM && hipAboveFloor <= kCalibHipFloorMaxM &&
                (j.hip.y - j.knee.y) > kCalibVerticalDropMinM &&
                (j.knee.y - j.ankle.y) > kCalibVerticalDropMinM &&
                maxJointSpeed <= kCalibMaxJointSpeedMs) {
                UpdateCalibration(st, other, rawLen[i], in.timestampMs);
            }

            // Record raw pose for next frame's speed check.
            st.hasPrevPose = true;
            st.prevHip = j.hip;
            st.prevKnee = j.knee;
            st.prevAnkle = j.ankle;
            st.prevFoot = j.foot;

            const bool calibrated = (st.calibState == LegCalibState::Refining || st.calibState == LegCalibState::Frozen) &&
                                    ValidHumanLengths(st.lengths);
            if (!calibrated) {
                st.ClearLock();
                o.calibState = st.calibState;
                o.lengths = st.lengths;
                continue;
            }

            // B. Stance foot-lock hysteresis FSM.
            const double rampDt = Clamp(dtSec, 0.0, kMaxRampDtSec);
            UpdateFootLock(st, j, footAboveFloor, contactLiftVy, rawSpeed, rampDt, in.timestampMs, dtGoodForSpeed);

            // C. Desired ankle & foot direction from soft lock weight.
            LegVec3d desiredAnkle = j.ankle;
            LegVec3d footVec = Sub(j.foot, j.ankle);
            if (st.lockWeight > 0.0 && st.hasAnchor) {
                desiredAnkle = Lerp(j.ankle, st.anchorAnkle, st.lockWeight);
                const LegVec3d anchorFootVec = Sub(st.anchorFoot, st.anchorAnkle);
                if (Norm(anchorFootVec) > 0.02 && Norm(footVec) > 0.02) {
                    footVec = Lerp(footVec, anchorFootVec, st.lockWeight);
                }
            }

            // D. Analytic 2-bone IK preserving exact thigh & shin lengths.
            LegVec3d ikKnee{};
            LegVec3d ikAnkle{};
            LegVec3d nextPole{};
            const bool solved = SolveTwoBoneLegIk(
                j.hip, j.knee, desiredAnkle,
                st.lengths.thigh, st.lengths.shin,
                in.hipRight, in.pelvisForward, in.pelvisValid,
                st.hasPole, st.prevPole,
                ikKnee, ikAnkle, nextPole);
            if (!solved) {
                st.ClearLock();
                st.hasPole = false;
                st.prevPole = {};
                o.calibState = st.calibState;
                o.lengths = st.lengths;
                continue;
            }
            st.hasPole = true;
            st.prevPole = nextPole;

            LegVec3d ikFoot = j.foot;
            LegVec3d footDir{};
            if (Normalize(footVec, footDir, 0.02)) {
                ikFoot = Add(ikAnkle, Mul(footDir, st.lengths.foot));
            } else {
                ikFoot = Add(ikAnkle, Sub(j.foot, j.ankle));
            }
            if (!IsFiniteVec(ikFoot)) {
                st.ClearLock();
                o.calibState = st.calibState;
                o.lengths = st.lengths;
                continue;
            }

            o.knee = ikKnee;
            o.ankle = ikAnkle;
            o.foot = ikFoot;
            o.calibState = st.calibState;
            o.lockState = st.lockState;
            o.lockWeight = st.lockWeight;
            o.lengths = st.lengths;
            o.ikApplied = true;
            out.stanceWeight[i] = st.lockWeight;
        }
        out.valid = true;
        return out;
    }

private:
    struct LegState {
        LegCalibState calibState = LegCalibState::Collecting;
        LegLengths lengths{};
        LegLengths seedMedian{};
        std::array<double, leg_detail::kSeedSamples> thighBuf{};
        std::array<double, leg_detail::kSeedSamples> shinBuf{};
        std::array<double, leg_detail::kSeedSamples> footBuf{};
        std::size_t seedCount = 0;
        uint64_t seedStartMs = 0;
        std::size_t refineCount = 0;

        bool hasPrevPose = false;
        LegVec3d prevHip{};
        LegVec3d prevKnee{};
        LegVec3d prevAnkle{};
        LegVec3d prevFoot{};
        bool hasFiltSpeed = false;
        double filtContactSpeed = 0.0;

        FootLockState lockState = FootLockState::Unlocked;
        double lockWeight = 0.0;
        bool hasAnchor = false;
        LegVec3d anchorFoot{};
        LegVec3d anchorAnkle{};
        bool hasAnchorDir = false;
        LegVec3d anchorFootDirXz{};
        LegVec3d anchorFootDir3d{};
        uint8_t softExitFrames = 0;
        uint8_t liftExitFrames = 0;

        bool hasDwell = false;
        uint64_t dwellStartMs = 0;
        uint8_t dwellFrames = 0;
        LegVec3d dwellFootSum{};
        LegVec3d dwellAnkleSum{};
        LegVec3d dwellSeedFoot{};
        LegVec3d dwellSeedAnkle{};

        bool hasPole = false;
        LegVec3d prevPole{};

        void ClearCalibBuffers() noexcept {
            seedCount = 0;
            seedStartMs = 0;
            refineCount = 0;
        }
        void ClearDwell() noexcept {
            hasDwell = false;
            dwellStartMs = 0;
            dwellFrames = 0;
            dwellFootSum = {};
            dwellAnkleSum = {};
            dwellSeedFoot = {};
            dwellSeedAnkle = {};
        }
        void ClearPrevPose() noexcept {
            hasPrevPose = false;
            hasFiltSpeed = false;
            filtContactSpeed = 0.0;
        }
        void ClearLock() noexcept {
            lockState = FootLockState::Unlocked;
            lockWeight = 0.0;
            hasAnchor = false;
            hasAnchorDir = false;
            anchorFoot = {};
            anchorAnkle = {};
            anchorFootDirXz = {};
            anchorFootDir3d = {};
            softExitFrames = 0;
            liftExitFrames = 0;
            ClearDwell();
        }
    };

    static void UpdateCalibration(LegState& st, const LegState& other, const LegLengths& sample, uint64_t nowMs) noexcept {
        using namespace leg_detail;
        if (st.calibState == LegCalibState::Collecting) {
            if (st.seedCount == 0) st.seedStartMs = nowMs;
            if (st.seedCount < kSeedSamples) {
                st.thighBuf[st.seedCount] = sample.thigh;
                st.shinBuf[st.seedCount] = sample.shin;
                st.footBuf[st.seedCount] = sample.foot;
                ++st.seedCount;
            }
            if (st.seedCount == kSeedSamples) {
                const uint64_t span = (nowMs >= st.seedStartMs) ? (nowMs - st.seedStartMs) : 0;
                const double mThigh = MedianFixed(st.thighBuf, kSeedSamples);
                const double mShin = MedianFixed(st.shinBuf, kSeedSamples);
                const double mFoot = MedianFixed(st.footBuf, kSeedSamples);
                const double madT = MadFixed(st.thighBuf, kSeedSamples, mThigh);
                const double madS = MadFixed(st.shinBuf, kSeedSamples, mShin);
                const double madF = MadFixed(st.footBuf, kSeedSamples, mFoot);
                const LegLengths candidate{mThigh, mShin, mFoot};
                const bool otherSeeded = (other.calibState == LegCalibState::Refining || other.calibState == LegCalibState::Frozen);
                const bool symOk = !otherSeeded ||
                    (std::fabs(mThigh - other.lengths.thigh) <= kMaxBilateralSeedDiffM &&
                     std::fabs(mShin - other.lengths.shin) <= kMaxBilateralSeedDiffM);
                if (span >= kMinSeedSpanMs && ValidHumanLengths(candidate) &&
                    madT <= kSeedMaxMadM && madS <= kSeedMaxMadM && madF <= kSeedMaxMadM && symOk) {
                    st.seedMedian = candidate;
                    st.lengths = candidate;
                    st.refineCount = 0;
                    st.calibState = LegCalibState::Refining;
                } else {
                    st.ClearCalibBuffers();
                }
            }
        } else if (st.calibState == LegCalibState::Refining) {
            if (std::fabs(sample.thigh - st.lengths.thigh) <= kRefineOutlierGateM &&
                std::fabs(sample.shin - st.lengths.shin) <= kRefineOutlierGateM &&
                std::fabs(sample.foot - st.lengths.foot) <= kRefineOutlierGateM) {
                auto step = [](double cur, double raw, double seed, double lo, double hi) noexcept {
                    const double next = cur * (1.0 - kRefineEmaAlpha) + raw * kRefineEmaAlpha;
                    return Clamp(Clamp(next, seed - kRefineSeedClampM, seed + kRefineSeedClampM), lo, hi);
                };
                const LegLengths next{
                    step(st.lengths.thigh, sample.thigh, st.seedMedian.thigh, kMinThighShinM, kMaxThighShinM),
                    step(st.lengths.shin, sample.shin, st.seedMedian.shin, kMinThighShinM, kMaxThighShinM),
                    step(st.lengths.foot, sample.foot, st.seedMedian.foot, kMinFootM, kMaxFootM),
                };
                if (ValidHumanLengths(next)) {
                    st.lengths = next;
                    if (++st.refineCount >= kRefineSamples) {
                        st.calibState = LegCalibState::Frozen;
                    }
                }
            }
        }
    }

    static bool UnitXz(LegVec3d v, LegVec3d& out) noexcept {
        using namespace leg_detail;
        const double len = NormXz(v);
        if (!IsFinite(len) || len < kMinFootDirXzM) return false;
        out = {v.x / len, 0.0, v.z / len};
        return true;
    }

    static void UpdateFootLock(
        LegState& st,
        const LegJointInput& j,
        double footAboveFloor,
        double contactLiftVy,
        double rawSpeed,
        double rampDt,
        uint64_t nowMs,
        bool dtGoodForSpeed) noexcept {
        using namespace leg_detail;
        LegVec3d curDir3d{};
        const bool directionKnown = Normalize(Sub(j.foot, j.ankle), curDir3d, kMinFootDirXzM);
        if (st.lockState == FootLockState::Unlocked) {
            st.lockWeight = 0.0;
            const bool inHeight = footAboveFloor >= kLockEnterFloorMinM && footAboveFloor <= kLockEnterFloorMaxM;
            const bool slow = dtGoodForSpeed && st.hasFiltSpeed && st.filtContactSpeed <= kLockEnterSpeedMs;
            if (inHeight && slow && directionKnown) {
                if (!st.hasDwell ||
                    Norm(Sub(j.foot, st.dwellSeedFoot)) > kLockEnterAnchorRadiusM ||
                    Norm(Sub(j.ankle, st.dwellSeedAnkle)) > kLockEnterAnchorRadiusM) {
                    st.hasDwell = true;
                    st.dwellStartMs = nowMs;
                    st.dwellFrames = 1;
                    st.dwellSeedFoot = j.foot;
                    st.dwellSeedAnkle = j.ankle;
                    st.dwellFootSum = j.foot;
                    st.dwellAnkleSum = j.ankle;
                } else {
                    st.dwellFootSum = Add(st.dwellFootSum, j.foot);
                    st.dwellAnkleSum = Add(st.dwellAnkleSum, j.ankle);
                    if (st.dwellFrames < 255) ++st.dwellFrames;
                    const uint64_t dwellMs = (nowMs >= st.dwellStartMs) ? (nowMs - st.dwellStartMs) : 0;
                    if (st.dwellFrames >= kLockEnterDwellFrames && dwellMs >= kLockEnterDwellMs) {
                        const double inv = 1.0 / static_cast<double>(st.dwellFrames);
                        st.anchorFoot = Mul(st.dwellFootSum, inv);
                        st.anchorAnkle = Mul(st.dwellAnkleSum, inv);
                        const LegVec3d anchorDirection = Sub(st.anchorFoot, st.anchorAnkle);
                        if (!Normalize(anchorDirection, st.anchorFootDir3d, kMinFootDirXzM)) {
                            st.ClearLock();
                            return;
                        }
                        st.hasAnchor = true;
                        st.hasAnchorDir = UnitXz(anchorDirection, st.anchorFootDirXz);
                        st.softExitFrames = 0;
                        st.liftExitFrames = 0;
                        st.lockState = FootLockState::Locked;
                        st.ClearDwell();
                    }
                }
            } else {
                st.ClearDwell();
            }
            return;
        }

        if (st.lockState == FootLockState::Locked) {
            bool release = false;
            if (footAboveFloor < kUnlockFloorMinM || footAboveFloor > kUnlockFloorMaxM) release = true;
            const LegVec3d toeSlip = Sub(j.foot, st.anchorFoot);
            const LegVec3d ankleSlip = Sub(j.ankle, st.anchorAnkle);
            const double slipXz = (std::max)(NormXz(toeSlip), NormXz(ankleSlip));
            const double slip3d = (std::max)(Norm(toeSlip), Norm(ankleSlip));
            if (slipXz > kUnlockSlipXzM || slip3d > kUnlockSlip3dM) release = true;
            if (dtGoodForSpeed && rawSpeed > kUnlockSpeedHardMs && slip3d > kLockEnterAnchorRadiusM) release = true;
            if (dtGoodForSpeed && contactLiftVy > kUnlockLiftVyMs) {
                if (++st.liftExitFrames >= 2) release = true;
            } else {
                st.liftExitFrames = 0;
            }
            if (dtGoodForSpeed && st.hasFiltSpeed && st.filtContactSpeed > kUnlockSpeedSoftMs && slip3d > 0.030) {
                if (++st.softExitFrames >= 2) release = true;
            } else {
                st.softExitFrames = 0;
            }
            // Full pitch/roll movement matters even if the horizontal
            // projection has the same yaw (toe planted, heel lifted).
            if (!directionKnown || Dot(curDir3d, st.anchorFootDir3d) < kUnlockPivotCos) {
                release = true;
            }
            if (st.hasAnchorDir) {
                LegVec3d curDirXz{};
                if (UnitXz(Sub(j.foot, j.ankle), curDirXz) && Dot(curDirXz, st.anchorFootDirXz) < kUnlockPivotCos) {
                    release = true;
                }
            }
            if (Norm(Sub(st.anchorAnkle, j.hip)) > (st.lengths.thigh + st.lengths.shin) * kUnlockOverStretchRatio) {
                release = true;
            }

            if (release) {
                st.lockState = FootLockState::Releasing;
                st.lockWeight = (std::max)(0.0, st.lockWeight - rampDt / kLockRampOutSec);
                if (st.lockWeight <= 0.0) st.ClearLock();
            } else {
                st.lockWeight = (std::min)(1.0, st.lockWeight + rampDt / kLockRampInSec);
            }
            return;
        }

        // FootLockState::Releasing — never re-lock until fully Unlocked.
        st.lockWeight = (std::max)(0.0, st.lockWeight - rampDt / kLockRampOutSec);
        if (st.lockWeight <= 0.0) {
            st.ClearLock();
        }
    }

    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    std::array<LegState, 2> legs_{};
};

} // namespace vrfusion_fbt
