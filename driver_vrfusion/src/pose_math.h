#pragma once
#include <openvr_driver.h>
#include <chrono>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include "fbt_calibration.h"

// Build a normalized OpenVR quaternion from Right (+X), Up (+Y) basis vectors
inline vr::HmdQuaternion_t MakeQuatFromAxes(
    float rx, float ry, float rz,
    float ux, float uy, float uz)
{
    float rlen = std::sqrt(rx*rx + ry*ry + rz*rz);
    float ulen = std::sqrt(ux*ux + uy*uy + uz*uz);
    if (rlen < 1e-4f || ulen < 1e-4f) return { 1.0, 0.0, 0.0, 0.0 };
    rx /= rlen; ry /= rlen; rz /= rlen;
    ux /= ulen; uy /= ulen; uz /= ulen;

    // Z = X x Y (OpenVR +Z is back, -Z is forward)
    float zx = ry * uz - rz * uy;
    float zy = rz * ux - rx * uz;
    float zz = rx * uy - ry * ux;
    float zlen = std::sqrt(zx*zx + zy*zy + zz*zz);
    if (zlen < 1e-4f) return { 1.0, 0.0, 0.0, 0.0 };
    zx /= zlen; zy /= zlen; zz /= zlen;

    // Re-orthonormalize Y = Z x X
    ux = zy * rz - zz * ry;
    uy = zz * rx - zx * rz;
    uz = zx * ry - zy * rx;

    float trace = rx + uy + zz;
    vr::HmdQuaternion_t q{};
    if (trace > 0.0f) {
        float sc = 0.5f / std::sqrt(trace + 1.0f);
        q.w = 0.25f / sc;
        q.x = (uz - zy) * sc;
        q.y = (zx - rz) * sc;
        q.z = (ry - ux) * sc;
    } else if (rx > uy && rx > zz) {
        float sc = 2.0f * std::sqrt(1.0f + rx - uy - zz);
        q.w = (uz - zy) / sc;
        q.x = 0.25f * sc;
        q.y = (ux + ry) / sc;
        q.z = (zx + rz) / sc;
    } else if (uy > zz) {
        float sc = 2.0f * std::sqrt(1.0f + uy - rx - zz);
        q.w = (zx - rz) / sc;
        q.x = (ux + ry) / sc;
        q.y = 0.25f * sc;
        q.z = (zy + uz) / sc;
    } else {
        float sc = 2.0f * std::sqrt(1.0f + zz - rx - uy);
        q.w = (ry - ux) / sc;
        q.x = (zx + rz) / sc;
        q.y = (zy + uz) / sc;
        q.z = 0.25f * sc;
    }
    double norm = std::sqrt(q.w*q.w + q.x*q.x + q.y*q.y + q.z*q.z);
    if (norm > 1e-6) { q.w /= norm; q.x /= norm; q.y /= norm; q.z /= norm; }
    else { q = { 1.0, 0.0, 0.0, 0.0 }; }
    return q;
}

inline bool NormalizePoseQuat(vr::HmdQuaternion_t& q) {
    const double n2=q.w*q.w+q.x*q.x+q.y*q.y+q.z*q.z;
    if(!std::isfinite(n2)||n2<1e-12)return false;
    // Avoid perturbing ordinary already-unit inputs.
    if(std::abs(n2-1.0)>1e-12){const double n=std::sqrt(n2);q.w/=n;q.x/=n;q.y/=n;q.z/=n;}
    return true;
}
inline bool ValidPoseSample(float x,float y,float z,const vr::HmdQuaternion_t& input) {
    auto q=input;
    return std::isfinite(x)&&std::isfinite(y)&&std::isfinite(z)&&NormalizePoseQuat(q);
}

inline vr::HmdQuaternion_t SlerpQuat(vr::HmdQuaternion_t a, vr::HmdQuaternion_t b, float t) {
    if(!NormalizePoseQuat(a))a={1,0,0,0};
    if(!NormalizePoseQuat(b)||!std::isfinite(t))return a;
    double dot = std::clamp(a.w*b.w + a.x*b.x + a.y*b.y + a.z*b.z,-1.0,1.0);
    if (dot < 0.0) {
        b.w = -b.w; b.x = -b.x; b.y = -b.y; b.z = -b.z;
        dot = -dot;
    }
    if (dot > 0.9995) {
        vr::HmdQuaternion_t res = {
            a.w + t * (b.w - a.w),
            a.x + t * (b.x - a.x),
            a.y + t * (b.y - a.y),
            a.z + t * (b.z - a.z)
        };
        double n = std::sqrt(res.w*res.w + res.x*res.x + res.y*res.y + res.z*res.z);
        if (n > 1e-6) { res.w /= n; res.x /= n; res.y /= n; res.z /= n; }
        return res;
    }
    double theta0 = std::acos(dot);
    double theta = theta0 * t;
    double sinTheta = std::sin(theta);
    double sinTheta0 = std::sin(theta0);
    double s0 = std::cos(theta) - dot * sinTheta / sinTheta0;
    double s1 = sinTheta / sinTheta0;
    return {
        s0 * a.w + s1 * b.w,
        s0 * a.x + s1 * b.x,
        s0 * a.y + s1 * b.y,
        s0 * a.z + s1 * b.z
    };
}

inline vrfusion::FbtPoint3 ElbowUpHint(float armX,float armY,float armZ,float pelvisX,float pelvisZ) {
    return {armX+pelvisX*0.15f,armY+0.35f,armZ+pelvisZ*0.15f};
}

template<typename Clock = std::chrono::steady_clock>
struct BasicPoseInterpolator {
    float prevPos[3] = { 0.0f, 0.5f, 0.0f };
    float currPos[3] = { 0.0f, 0.5f, 0.0f };
    float vel[3]     = { 0.0f, 0.0f, 0.0f };
    vr::HmdQuaternion_t prevQuat{ 1.0, 0.0, 0.0, 0.0 };
    vr::HmdQuaternion_t currQuat{ 1.0, 0.0, 0.0, 0.0 };
    typename Clock::time_point tPrev = Clock::now();
    typename Clock::time_point tCurr = Clock::now();
    float avgDt = 0.0333f;
    int outlierFrames = 0;
    bool holdRotVel = true;
    bool initialized = false;

    bool Reset(float x, float y, float z, const vr::HmdQuaternion_t& q) {
        auto unit=q;
        if(!ValidPoseSample(x,y,z,q)||!NormalizePoseQuat(unit)){ZeroVelocity();return false;}
        auto now = Clock::now();
        prevPos[0] = currPos[0] = x;
        prevPos[1] = currPos[1] = y;
        prevPos[2] = currPos[2] = z;
        vel[0] = vel[1] = vel[2] = 0.0f;
        prevQuat = currQuat = unit;
        tPrev = tCurr = now;
        avgDt = 0.0333f;
        outlierFrames = 0;
        holdRotVel = true;
        initialized = true;
        return true;
    }

    bool OnKinectSample(float x, float y, float z, const vr::HmdQuaternion_t& q, bool isInferred, bool tracked, float maxVel) {
        if (!tracked) {
            initialized = false;
            outlierFrames = 0;
            ZeroVelocity();
            return false;
        }
        if(!ValidPoseSample(x,y,z,q) || !std::isfinite(maxVel) || maxVel<=0){ZeroVelocity();return false;}
        // Inferred observations cannot confirm or replace a held tracked spike.
        if(isInferred && outlierFrames>0){ZeroVelocity();return false;}
        auto now = Clock::now();
        float dt = std::chrono::duration<float>(now - tCurr).count();
        if (!initialized || dt > 0.25f) {
            return Reset(x, y, z, q);
        }
        if (dt >= 0.012f) {
            float rx = (x - currPos[0]) / dt;
            float ry = (y - currPos[1]) / dt;
            float rz = (z - currPos[2]) / dt;
            float vMag = std::sqrt(rx * rx + ry * ry + rz * rz);
            const bool hadOutliers = outlierFrames > 0;
            if (isInferred) {
                // Inferred joints must not extrapolate using a past tracked sample.
                outlierFrames = 0;
                ZeroVelocity();
            } else {
                if (vMag > maxVel) {
                    if (outlierFrames < 2) {
                        // Hold previous position across transient single/double-frame spikes.
                        ++outlierFrames;
                        ZeroVelocity();
                        return false;
                    }
                    // Persistent jump (real teleport / re-acquisition): accept cleanly.
                    return Reset(x, y, z, q);
                }
                outlierFrames = 0;
                holdRotVel = false;
                vel[0] = vel[0] * 0.45f + rx * 0.55f;
                vel[1] = vel[1] * 0.45f + ry * 0.55f;
                vel[2] = vel[2] * 0.45f + rz * 0.55f;
            }

            prevPos[0] = currPos[0]; prevPos[1] = currPos[1]; prevPos[2] = currPos[2];
            currPos[0] = x; currPos[1] = y; currPos[2] = z;
            prevQuat = currQuat;
            currQuat = SlerpQuat(currQuat, q, isInferred ? 0.25f : 0.60f);
            tPrev = tCurr;
            tCurr = now;
            if (!hadOutliers && dt <= 0.10f) avgDt = avgDt * 0.8f + dt * 0.2f;
            return true;
        }
        return false;
    }

    void ZeroVelocity() {
        vel[0] = vel[1] = vel[2] = 0.0f;
        holdRotVel = true;
    }

    void FillPose(vr::DriverPose_t& pose) const {
        auto safeRotation=currQuat;
        if(!ValidPoseSample(currPos[0],currPos[1],currPos[2],safeRotation)||!NormalizePoseQuat(safeRotation)){
            pose.vecPosition[0]=pose.vecPosition[1]=pose.vecPosition[2]=0;
            pose.vecVelocity[0]=pose.vecVelocity[1]=pose.vecVelocity[2]=0;
            pose.qRotation={1,0,0,0};pose.poseIsValid=false;return;
        }
        if (!initialized) {
            pose.vecPosition[0] = currPos[0];
            pose.vecPosition[1] = currPos[1];
            pose.vecPosition[2] = currPos[2];
            pose.vecVelocity[0] = pose.vecVelocity[1] = pose.vecVelocity[2] = 0.0;
            pose.qRotation = safeRotation;
            return;
        }
        float elapsed = std::chrono::duration<float>(Clock::now() - tCurr).count();
        float predDt = (elapsed > 0.0f) ? ((elapsed < 0.045f) ? elapsed : 0.045f) : 0.0f;
        pose.vecPosition[0] = currPos[0] + vel[0] * predDt;
        pose.vecPosition[1] = currPos[1] + vel[1] * predDt;
        pose.vecPosition[2] = currPos[2] + vel[2] * predDt;
        if (elapsed < 0.050f) {
            pose.vecVelocity[0] = vel[0];
            pose.vecVelocity[1] = vel[1];
            pose.vecVelocity[2] = vel[2];
        } else {
            pose.vecVelocity[0] = pose.vecVelocity[1] = pose.vecVelocity[2] = 0.0;
        }
        // Align orientation phase with position (currQuat at elapsed == 0, bounded
        // shortest-arc geodesic extrapolation matching predDt when velocity is live).
        if (holdRotVel || predDt <= 0.0f) {
            pose.qRotation = safeRotation;
            return;
        }
        vr::HmdQuaternion_t a = prevQuat;
        vr::HmdQuaternion_t b = safeRotation;
        if(!NormalizePoseQuat(a)){pose.qRotation=b;return;}
        double dot = a.w*b.w + a.x*b.x + a.y*b.y + a.z*b.z;
        if (dot < 0.0) {
            a.w = -a.w; a.x = -a.x; a.y = -a.y; a.z = -a.z;
            dot = -dot;
        }
        if (dot > 1.0) dot = 1.0;
        const float effDt = avgDt > 0.005f ? avgDt : 0.0333f;
        const float alpha = (predDt / effDt < 0.5f) ? (predDt / effDt) : 0.5f;
        const double t = 1.0 + alpha;
        const double halfAngle = std::acos(dot);
        if (halfAngle > 0.3) { // > ~34 deg per sample: avoid angular overshoot.
            pose.qRotation = b;
            return;
        }
        if (dot > 0.9995) {
            vr::HmdQuaternion_t res = {
                a.w + t * (b.w - a.w),
                a.x + t * (b.x - a.x),
                a.y + t * (b.y - a.y),
                a.z + t * (b.z - a.z)
            };
            double n = std::sqrt(res.w*res.w + res.x*res.x + res.y*res.y + res.z*res.z);
            if (n > 1e-6) { res.w /= n; res.x /= n; res.y /= n; res.z /= n; pose.qRotation = res; }
            else pose.qRotation = b;
            return;
        }
        const double sin0 = std::sin(halfAngle);
        const double s0 = std::sin((1.0 - t) * halfAngle) / sin0;
        const double s1 = std::sin(t * halfAngle) / sin0;
        vr::HmdQuaternion_t res = {
            s0 * a.w + s1 * b.w,
            s0 * a.x + s1 * b.x,
            s0 * a.y + s1 * b.y,
            s0 * a.z + s1 * b.z
        };
        double n = std::sqrt(res.w*res.w + res.x*res.x + res.y*res.y + res.z*res.z);
        if (n > 1e-6) { res.w /= n; res.x /= n; res.y /= n; res.z /= n; pose.qRotation = res; }
        else pose.qRotation = b;
    }
};

using PoseInterpolator = BasicPoseInterpolator<>;

enum class KinectLegPhase { Missing, Measured, Held, Expired };

// Kinect reports inferred positions even when a joint is occluded. Don't feed
// those into interpolation or extend the lifetime of the last real sample.
template<typename Interpolator = PoseInterpolator>
class BasicMeasuredKinectLeg {
public:
    KinectLegPhase Phase(uint64_t nowMs) const {
        if (!m_hasSample || nowMs < m_lastMeasuredMs) return KinectLegPhase::Missing;
        const auto age = nowMs - m_lastMeasuredMs;
        if (age >= 250) return KinectLegPhase::Expired; // Same horizon as the existing pose reset.
        if (m_holding || age >= 50) return KinectLegPhase::Held; // Prediction already ends at 45 ms.
        return KinectLegPhase::Measured;
    }

    void Clear() { m_hasSample = m_holding = false; }

    bool Update(Interpolator &interp, uint64_t nowMs, bool enabled, bool measured,
                float x, float y, float z, const vr::HmdQuaternion_t &q) {
        if (!enabled) {
            Clear();
            return false;
        }
        if (!measured || !ValidPoseSample(x,y,z,q)) {
            Hold(interp);
            return false;
        }
        const auto phase=Phase(nowMs);
        // Presentation becomes Held at 50ms, but a rejected tracked sample
        // is not an occlusion/reacquisition. Keep the two-frame filter alive.
        const bool pendingSpike=phase==KinectLegPhase::Held && !m_holding && interp.outlierFrames>0;
        if (phase==KinectLegPhase::Measured || pendingSpike) {
            if(!interp.OnKinectSample(x, y, z, q, false, true, 4.5f))return false;
        } else if(!interp.Reset(x,y,z,q))return false; // Real loss/reacquisition has no pre-loss velocity.
        m_hasSample = true;
        m_holding = false;
        m_lastMeasuredMs = nowMs;
        return true;
    }

    void FillPose(Interpolator &interp, vr::DriverPose_t &pose, uint64_t nowMs, bool enabled) {
        if (!enabled) {
            Hold(interp);
            Clear();
        }
        const auto phase = Phase(nowMs);
        // An age-only Held presentation during spike filtering must never reset
        // the interpolator; rejected spikes already zero both velocities.
        if (phase == KinectLegPhase::Expired ||
            (phase == KinectLegPhase::Held && interp.outlierFrames==0)) Hold(interp);
        interp.FillPose(pose);
        pose.poseIsValid = phase == KinectLegPhase::Measured || phase == KinectLegPhase::Held;
        pose.result = pose.poseIsValid ? vr::TrackingResult_Running_OK :
            (phase == KinectLegPhase::Expired ? vr::TrackingResult_Running_OutOfRange : vr::TrackingResult_Uninitialized);
        if (phase != KinectLegPhase::Measured)
            pose.vecVelocity[0] = pose.vecVelocity[1] = pose.vecVelocity[2] = 0.0;
    }

private:
    void Hold(Interpolator &interp) {
        if (!m_hasSample || m_holding) return;
        vr::DriverPose_t displayed{};
        interp.FillPose(displayed);
        // Freeze the pose that was already being published, not the new
        // inferred coordinates; this avoids a snap back from prediction.
        interp.Reset(float(displayed.vecPosition[0]), float(displayed.vecPosition[1]),
                     float(displayed.vecPosition[2]), displayed.qRotation);
        m_holding = true; // Doesn't change the last-measured timestamp.
    }

    uint64_t m_lastMeasuredMs = 0;
    bool m_hasSample = false, m_holding = false;
};

using MeasuredKinectLeg = BasicMeasuredKinectLeg<>;

inline bool HasMeasuredHeadPosition(bool tracked, float x, float y, float z) {
    return tracked && std::isfinite(x) && std::isfinite(y) && std::isfinite(z);
}

inline bool KinectObservationFresh(uint64_t sampleMs, uint64_t nowMs, uint64_t timeoutMs) {
    return sampleMs != 0 && nowMs >= sampleMs && nowMs - sampleMs < timeoutMs;
}
