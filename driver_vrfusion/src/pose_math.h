#pragma once
#include <openvr_driver.h>
#include <chrono>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include "fbt_calibration.h"
#include "one_euro_filter.h"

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

// Caller only supplies confidently tracked, laterally separated hip joints.
// Invalid/degenerate data never replaces the last trusted anatomical right.
inline bool UpdateTrustedPelvisRight(vrfusion::FbtPoint3 measured,vrfusion::FbtPoint3& trusted) {
    const float len=std::hypot(measured.x,measured.y,measured.z);
    if(!std::isfinite(len)||len<1e-4f||std::hypot(measured.x,measured.z)<=.14f)return false;
    trusted=vrfusion::FbtMul(measured,1.f/len);return true;
}

// Only the roll around the primary forward axis is underdetermined at a
// pole. Retain the emitted roll and the previous hint phase per joint, both
// bounded on the circle. An unwrapped turn count times blend would amplify
// radial changes after repeated revolutions; wrapping it before multiplication
// instead would snap at ±pi. Incremental transport avoids both failures.
struct BoundedRollPhase {
    bool blending=false;
    double alpha=0,theta=0,blend=0;
};
struct FwdUpRollMemory : BoundedRollPhase {
    vrfusion::FbtPoint3 right{},fallbackAnchor{};
    bool hasRight=false,hasFallbackAnchor=false;
    BoundedRollPhase fallbackPhase{};
};

inline double BlendBoundedRoll(BoundedRollPhase& memory,double alpha,double blend) {
    constexpr double twoPi=6.2831853071795864769;
    const auto wrap=[](double angle){return std::remainder(angle,6.2831853071795864769);};
    double theta=alpha*blend;
    if(memory.blending) {
        // Move the previously emitted roll by the shortest hint-phase
        // increment. No cumulative winding counter is ever retained.
        theta=wrap(memory.theta+(memory.blend+blend)*.5*wrap(alpha-memory.alpha));
        // As the radial blend goes inward/outward, reduce the residual
        // to that boundary proportionally to remaining radial distance.
        if(blend<memory.blend && memory.blend>0.)
            theta+=wrap(-theta)*(memory.blend-blend)/memory.blend;
        else if(blend>memory.blend && memory.blend<1.)
            theta+=wrap(alpha-theta)*(blend-memory.blend)/(1.-memory.blend);
        // A shrinking angular cone at each endpoint bounds the residual
        // even after arbitrarily many loops near the pole/regular edge.
        // Use the previous residual branch when staying in one half;
        // otherwise principal wrapping could jump across the clamp seam.
        if(blend<=.5) {
            const double limit=twoPi*blend;
            double residual=wrap(theta);
            if(memory.blend<=.5) residual=memory.theta+wrap(residual-memory.theta);
            theta=std::clamp(residual,-limit,limit);
        } else {
            const double limit=twoPi*(1.-blend);
            double residual=wrap(theta-alpha);
            if(memory.blend>.5) {
                const double before=wrap(memory.theta-memory.alpha);
                residual=before+wrap(residual-before);
            }
            theta=alpha+std::clamp(residual,-limit,limit);
        }
    }
    theta=wrap(theta);
    memory.alpha=alpha;memory.theta=theta;memory.blend=blend;memory.blending=true;
    return theta;
}

inline vr::HmdQuaternion_t MakeQuatFromForwardUp(vrfusion::FbtPoint3 forward,
        vrfusion::FbtPoint3 upHint, vrfusion::FbtPoint3 fallbackRight,
        FwdUpRollMemory& memory) {
    using namespace vrfusion;
    const auto unit=[](FbtPoint3 v,FbtPoint3& out) {
        const float len=std::hypot(v.x,v.y,v.z);
        if(!std::isfinite(len)||len<1e-4f) return false;
        out=FbtMul(v,1.f/len); return true;
    };
    FbtPoint3 f{},u{};
    if(!unit(forward,f)) {memory={};return {1,0,0,0};}
    const auto perpendicular=[&](FbtPoint3 v){return FbtSub(v,FbtMul(f,FbtDot(v,f)));};
    const auto hintRight=unit(upHint,u)?FbtCross(f,u):FbtPoint3{};
    const float strength=std::hypot(hintRight.x,hintRight.y,hintRight.z);
    // Normalizing UpHint makes these angles independent of segment length.
    // Use anatomical right within 12 degrees of either pole, and restore the
    // exact ordinary basis beyond 35 degrees. Smoothstep is C1 at both ends.
    constexpr float pole=0.20791169f, regular=0.57357644f;
    FbtPoint3 r{};
    if(strength>=regular) {
        if(!unit(hintRight,r)) {memory={};return {1,0,0,0};}
        memory.blending=false;memory.hasFallbackAnchor=false;memory.fallbackPhase={};
    } else {
        // The anatomical right itself has a second pole when it is parallel
        // to Forward. A projected vector flips by 180 degrees at this pole,
        // including some valid, strongly tilted hips. Carry a SEPARATE anchor
        // rather than the primary-rolled Right (which would feed roll back).
        FbtPoint3 anatomicalUnit{},projected{},target{};
        if(unit(fallbackRight,anatomicalUnit))projected=perpendicular(anatomicalUnit);
        const float lateral=std::hypot(projected.x,projected.y,projected.z);
        constexpr float anatomicalPole=.034899497f, anatomicalRegular=.342020143f; // sin(2°), sin(20°)
        const bool hasTarget=unit(projected,target);
        if(lateral>=anatomicalRegular&&hasTarget) {
            r=target;memory.fallbackAnchor=r;memory.hasFallbackAnchor=true;memory.fallbackPhase={};
        } else {
            FbtPoint3 anchor{};
            // Transport the last unrolled anchor into today's tangent plane.
            // Rebase only when no valid history exists (first frame or discontinuity).
            if(!memory.hasFallbackAnchor||!unit(perpendicular(memory.fallbackAnchor),anchor)) {
                memory.fallbackPhase={};
                if(!memory.hasRight||!unit(perpendicular(memory.right),anchor)) {
                    if(hasTarget) anchor=target;
                    else {
                        const float ax=std::abs(f.x),ay=std::abs(f.y),az=std::abs(f.z);
                        const FbtPoint3 seed=ax<=ay&&ax<=az?FbtPoint3{1,0,0}:
                            (ay<=az?FbtPoint3{0,1,0}:FbtPoint3{0,0,1});
                        if(!unit(perpendicular(seed),anchor)){memory={};return {1,0,0,0};}
                    }
                }
            }
            memory.fallbackAnchor=anchor;memory.hasFallbackAnchor=true;r=anchor;
            if(lateral>anatomicalPole&&hasTarget) {
                const double alpha=std::atan2(double(FbtDot(FbtCross(anchor,target),f)),double(FbtDot(anchor,target)));
                const double t=double(lateral-anatomicalPole)/double(anatomicalRegular-anatomicalPole);
                const double blend=t*t*(3.-2.*t);
                const double theta=BlendBoundedRoll(memory.fallbackPhase,alpha,blend);
                r=FbtAdd(FbtMul(anchor,float(std::cos(theta))),FbtMul(FbtCross(f,anchor),float(std::sin(theta))));
            } else memory.fallbackPhase={};
        }
        if(strength>pole) {
            const FbtPoint3 ordinary=FbtMul(hintRight,1.f/strength);
            const double alpha=std::atan2(double(FbtDot(FbtCross(r,ordinary),f)),double(FbtDot(r,ordinary)));
            const double t=double(strength-pole)/double(regular-pole);
            const double blend=t*t*(3.0-2.0*t);
            const double theta=BlendBoundedRoll(memory,alpha,blend);
            r=FbtAdd(FbtMul(r,float(std::cos(theta))),FbtMul(FbtCross(f,r),float(std::sin(theta))));
        } else {
            memory.blending=false;
        }
    }
    memory.right=r; memory.hasRight=true;
    const auto up=FbtCross(FbtMul(f,-1.f),r);
    return MakeQuatFromAxes(r.x,r.y,r.z,up.x,up.y,up.z);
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
    const float len = std::sqrt(armX*armX + armY*armY + armZ*armZ);
    float ux = 0.0f, uy = 0.0f, uz = 0.0f;
    if (len > 1e-4f) { ux = armX / len; uy = armY / len; uz = armZ / len; }
    // Weight 0.65 world-up > 0.35 arm keeps the hint upward even when reaching straight overhead.
    return {ux * 0.35f + pelvisX * 0.15f, uy * 0.35f + 0.65f, uz * 0.35f + pelvisZ * 0.15f};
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
    float lastDt = 0.0333f;
    int outlierFrames = 0;
    // Pending relocation evidence is separate from the published baseline.
    // outlierFrames also tells measured-leg presentation that this is a
    // rejected tracked spike rather than real occlusion/reacquisition.
    bool outlierChainCurrent = false;
    float outlierPos[3] = {0,0,0};
    typename Clock::time_point outlierAt{};
    bool holdRotVel = true;
    bool initialized = false;
    // Optional output-position variant for explicitly scoped measured elbows.
    // Tracked spike rejection continues to use the last accepted RAW position,
    // never filter lag. Rotation and the legacy default path are unchanged.
    bool adaptivePosition = false;
    bool awaitMeasuredAfterAdaptive = false;
    float adaptiveRaw[3] = {0,0,0};
    vrfusion_fbt::OneEuroFilter3D adaptiveFilter{5.0,0.10,1.0,0.15};

    void SetAdaptivePosition(bool enabled) {
        if(adaptivePosition==enabled)return;
        adaptivePosition=enabled;
        awaitMeasuredAfterAdaptive=true;
        adaptiveFilter.Reset();
        HoldPublishedAndInvalidateBaseline();
    }

    bool Reset(float x, float y, float z, const vr::HmdQuaternion_t& q) {
        auto unit=q;
        if(!ValidPoseSample(x,y,z,q)||!NormalizePoseQuat(unit)){ZeroVelocity();return false;}
        auto now = Clock::now();
        adaptiveRaw[0]=x;adaptiveRaw[1]=y;adaptiveRaw[2]=z;
        adaptiveFilter.Reset();
        if(adaptivePosition){vrfusion_fbt::Vec3d seeded{};if(!adaptiveFilter.Filter({x,y,z},std::chrono::duration<double>(now.time_since_epoch()).count(),seeded)){ZeroVelocity();return false;}}
        prevPos[0] = currPos[0] = x;
        prevPos[1] = currPos[1] = y;
        prevPos[2] = currPos[2] = z;
        vel[0] = vel[1] = vel[2] = 0.0f;
        prevQuat = currQuat = unit;
        tPrev = tCurr = now;
        avgDt = 0.0333f;
        lastDt = 0.0333f;
        ClearOutlierChain();
        holdRotVel = true;
        initialized = true;
        return true;
    }

    void ClearOutlierChain() {
        outlierFrames=0;outlierChainCurrent=false;
    }
    void BreakOutlierChain(typename Clock::time_point now) {
        if(outlierFrames>0) {
            // Retain the pending-hold marker so a rejected sample cannot
            // turn the next bad tracked position into an unconditional reset.
            outlierFrames=1;outlierChainCurrent=false;
            if(now>outlierAt)outlierAt=now;
        }
    }
    bool ConfirmOutlier(float x,float y,float z,float maxVel,typename Clock::time_point now) {
        bool consistent=false;
        if(outlierFrames>0) {
            const double elapsed=std::chrono::duration<double>(now-outlierAt).count();
            // A replay, regressing receipt or burst is not another physical
            // observation. Keep the prior anchor and count unchanged.
            if(elapsed<0.012)return false;
            // No evidence spans a missing Kinect interval. Compare candidate
            // displacement using consecutive candidate time, not the age of
            // the older accepted pose (which increases for every rejection).
            const double distance=std::hypot(double(x)-outlierPos[0],double(y)-outlierPos[1],double(z)-outlierPos[2]);
            consistent=outlierChainCurrent&&elapsed<=0.100&&std::isfinite(distance)&&distance<=double(maxVel)*elapsed;
        }
        if(consistent&&outlierFrames>=2)return true;
        outlierFrames=consistent?outlierFrames+1:1;
        outlierChainCurrent=true;
        outlierPos[0]=x;outlierPos[1]=y;outlierPos[2]=z;outlierAt=now;
        return false;
    }

    bool OnKinectSample(float x, float y, float z, const vr::HmdQuaternion_t& q, bool isInferred, bool tracked, float maxVel) {
        if (!tracked) {
            initialized = false;
            adaptiveFilter.Reset();
            ClearOutlierChain();
            ZeroVelocity();
            return false;
        }
        auto now = Clock::now();
        if(outlierFrames>0&&now<=outlierAt){ZeroVelocity();return false;}
        if(!ValidPoseSample(x,y,z,q) || !std::isfinite(maxVel) || maxVel<=0){BreakOutlierChain(now);ZeroVelocity();return false;}
        if((adaptivePosition||awaitMeasuredAfterAdaptive)&&isInferred){
            // No inferred evidence in the measured-only experimental path.
            // Hold the last published pose, invalidate only its motion baseline.
            HoldPublishedAndInvalidateBaseline();adaptiveFilter.Reset();return false;
        }
        // Inferred observations cannot confirm or replace a held tracked spike.
        if(isInferred && outlierFrames>0){BreakOutlierChain(now);ZeroVelocity();return false;}
        float dt = std::chrono::duration<float>(now - tCurr).count();
        if(adaptivePosition&&initialized&&dt<0){HoldPublishedAndInvalidateBaseline();return false;}
        if (!initialized || dt > 0.25f) {
            const bool accepted=Reset(x, y, z, q);
            if(accepted&&!isInferred)awaitMeasuredAfterAdaptive=false;
            return accepted;
        }
        if (dt >= 0.012f) {
            float rx = (x - (adaptivePosition?adaptiveRaw[0]:currPos[0])) / dt;
            float ry = (y - (adaptivePosition?adaptiveRaw[1]:currPos[1])) / dt;
            float rz = (z - (adaptivePosition?adaptiveRaw[2]:currPos[2])) / dt;
            float vMag = std::sqrt(rx * rx + ry * ry + rz * rz);
            const bool hadOutliers = outlierFrames > 0;
            bool inferredSpike = false;
            if (isInferred) {
                // Inferred joints must not extrapolate using a past tracked sample.
                ClearOutlierChain();
                ZeroVelocity();
                inferredSpike = (vMag > maxVel);
            } else {
                if (vMag > maxVel) {
                    if (!ConfirmOutlier(x,y,z,maxVel,now)) {
                        // Three over-speed frames alone are insufficient:
                        // alternating glitches must not teleport the tracker.
                        ZeroVelocity();
                        return false;
                    }
                    // Three coherent measured candidates: a genuine persistent
                    // relocation resets cleanly with no pre-jump velocity.
                    const bool accepted=Reset(x,y,z,q);
                    if(!accepted)BreakOutlierChain(now);
                    return accepted;
                }
                if(adaptivePosition){
                    // Commit the bounded filter only after the raw spike gate.
                    // Derive reported velocity from the filtered accepted endpoints.
                    auto candidate=adaptiveFilter;vrfusion_fbt::Vec3d filtered{};
                    if(!candidate.Filter({x,y,z},std::chrono::duration<double>(now.time_since_epoch()).count(),filtered)
                        ||!ValidPoseSample(static_cast<float>(filtered.x),static_cast<float>(filtered.y),static_cast<float>(filtered.z),q)){
                        HoldPublishedAndInvalidateBaseline();adaptiveFilter.Reset();return false;
                    }
                    adaptiveRaw[0]=x;adaptiveRaw[1]=y;adaptiveRaw[2]=z;
                    adaptiveFilter=candidate;
                    x=static_cast<float>(filtered.x);y=static_cast<float>(filtered.y);z=static_cast<float>(filtered.z);
                    rx=(x-currPos[0])/dt;ry=(y-currPos[1])/dt;rz=(z-currPos[2])/dt;
                    const float filteredSpeed=std::sqrt(rx*rx+ry*ry+rz*rz);
                    if(!std::isfinite(filteredSpeed)){HoldPublishedAndInvalidateBaseline();adaptiveFilter.Reset();return false;}
                    if(filteredSpeed>maxVel){const float scale=maxVel/filteredSpeed;rx*=scale;ry*=scale;rz*=scale;}
                }
                ClearOutlierChain();
                holdRotVel = false;
                vel[0] = vel[0] * 0.45f + rx * 0.55f;
                vel[1] = vel[1] * 0.45f + ry * 0.55f;
                vel[2] = vel[2] * 0.45f + rz * 0.55f;
            }

            prevPos[0] = currPos[0]; prevPos[1] = currPos[1]; prevPos[2] = currPos[2];
            if (inferredSpike) {
                currPos[0] = currPos[0] * 0.75f + x * 0.25f;
                currPos[1] = currPos[1] * 0.75f + y * 0.25f;
                currPos[2] = currPos[2] * 0.75f + z * 0.25f;
            } else {
                currPos[0] = x; currPos[1] = y; currPos[2] = z;
            }
            prevQuat = currQuat;
            currQuat = SlerpQuat(currQuat, q, isInferred ? 0.25f : 0.60f);
            lastDt = std::clamp(dt, 0.005f, 0.25f);
            tPrev = tCurr;
            tCurr = now;
            if (!hadOutliers && dt <= 0.10f) avgDt = avgDt * 0.8f + dt * 0.2f;
            if(!isInferred)awaitMeasuredAfterAdaptive=false;
            return true;
        }
        return false;
    }

    // Hold what is being presented without deriving motion across an input
    // filter transition. Preserve validity/freshness outside this interpolator.
    void HoldPublishedAndInvalidateBaseline() {
        if (initialized) {
            vr::DriverPose_t displayed{};
            FillPose(displayed);
            Reset(float(displayed.vecPosition[0]), float(displayed.vecPosition[1]),
                  float(displayed.vecPosition[2]), displayed.qRotation);
        }
        initialized = false;
        adaptiveFilter.Reset();
        ClearOutlierChain();
        ZeroVelocity();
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
        if (elapsed < 0.045f) {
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
        // Use the actual span between prevQuat and currQuat so post-hold gaps do not inflate angular rate.
        const float effDt = lastDt > 0.005f ? lastDt : (avgDt > 0.005f ? avgDt : 0.0333f);
        const float alpha = (predDt / effDt < 1.0f) ? (predDt / effDt) : 1.0f;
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
