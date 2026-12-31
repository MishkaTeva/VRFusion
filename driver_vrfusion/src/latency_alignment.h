#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>

namespace vrfusion {

// E5: Kinect-to-IMU latency alignment for HmdEyePosition.
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect deps.
// Anti-double-prediction contract:
//   - Advances ONLY the stale Kinect position by min(ageMs, maxLeadMs) with
//     exponential decay and bounded total displacement.
//   - Returns residualVelocityForOpenVr even when no shift is applied.
//     A suppressed frame must not forward raw velocity for prediction.
//   - Immediately zeroes extrapolation on tilt motor motion, mirror/camera switch,
//     non-finite inputs, or abrupt step-stop reversal.
// Thresholds (35 ms maxLead, 12 cm maxOffset, 45 ms decay tau) are hypotheses.

struct AlignVec3 {
    double x = 0.0;
    double y = 0.0;
    double z = 0.0;
};

struct LatencyAlignInput {
    bool enabled = false;
    bool freshKinect = false;
    bool tiltMoving = false;
    bool mappingChanged = false;
    uint64_t sampleTimeMs = 0;
    uint64_t nowMs = 0;
    AlignVec3 position{};
    AlignVec3 velocityWorld{}; // Kinect head linear velocity (m/s), NOT lever-arm velocity.
    double maxLeadMs = 35.0;
    double maxShiftM = 0.12;
    double decayTauMs = 45.0;
};

struct LatencyAlignOutput {
    AlignVec3 alignedPosition{};
    AlignVec3 residualVelocityForOpenVr{}; // Always attenuated if lead applied to avoid double-prediction.
    double appliedLeadMs = 0.0;
    bool compensated = false;
};

inline bool AlignFinite(const AlignVec3& v) noexcept {
    return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
}

// Raw SDK source time and PC receipt are independent monotonic domains.
// A duplicate SDK frame cannot be made new by a later PC receipt. An owned
// sensor acquisition thread has its own instance; mapping/body/tilt changes
// retire motion but do not reset this source high-water fence.
class KinectSourceFrameFence {
public:
    bool Observe(uint64_t source,uint64_t receipt) noexcept {
        const bool current=source!=0 && receipt!=0 && source>highestSource_ && receipt>highestReceipt_;
        if(source>highestSource_) highestSource_=source;
        if(receipt>highestReceipt_) highestReceipt_=receipt;
        return current;
    }
private:
    uint64_t highestSource_=0,highestReceipt_=0;
};
using KinectAlignmentFrameFence = KinectSourceFrameFence;

class KinectLatencyAligner {
public:
    static constexpr double kMaxValidSpeedMS = 4.5;
    static constexpr double kStopSpeedMS = 0.08;
    static constexpr uint64_t kMaxFreshAgeMs = 100;

    // Explicit owner/coordinate-generation reset, never a response to a
    // regressing poll or an invalid observation within that generation.
    void Reset() noexcept {
        hasPrevVel_ = false;
        hasSample_ = false;
        hasPoll_ = false;
        suppressSample_ = false;
        lastSampleMs_ = lastPollMs_ = 0;
        prevVel_ = lastPosition_ = lastVelocity_ = {};
    }

    LatencyAlignOutput Align(const LatencyAlignInput& in) noexcept {
        LatencyAlignOutput out{};
        if (AlignFinite(in.position)) out.alignedPosition = in.position;
        if (!in.enabled) {
            Reset();
            return out;
        }
        // A regressing poll must not make an already stale observation appear
        // younger. Retire the sample without lowering either high-water mark.
        if (hasPoll_ && in.nowMs < lastPollMs_) {
            SuppressThrough(in.sampleTimeMs);
            return out;
        }
        hasPoll_ = true;
        lastPollMs_ = in.nowMs;
        if (!AlignFinite(in.position) || !in.freshKinect || in.tiltMoving || in.mappingChanged ||
            !AlignFinite(in.velocityWorld) ||
            !std::isfinite(in.maxLeadMs) || in.maxLeadMs <= 0.0 ||
            !std::isfinite(in.maxShiftM) || in.maxShiftM <= 0.0 ||
            !std::isfinite(in.decayTauMs) || in.decayTauMs <= 0.0 ||
            in.sampleTimeMs == 0 || in.nowMs < in.sampleTimeMs) {
            SuppressThrough(in.sampleTimeMs);
            return out;
        }
        const uint64_t ageMs = in.nowMs - in.sampleTimeMs;
        if (ageMs > kMaxFreshAgeMs) {
            SuppressThrough(in.sampleTimeMs);
            return out;
        }

        const double speed = std::sqrt(in.velocityWorld.x * in.velocityWorld.x +
                                       in.velocityWorld.y * in.velocityWorld.y +
                                       in.velocityWorld.z * in.velocityWorld.z);
        if (!std::isfinite(speed) || speed > kMaxValidSpeedMS) {
            SuppressThrough(in.sampleTimeMs);
            return out;
        }

        // Repeated GetPose calls may change age, but an identical camera time
        // must never silently acquire different measured position/velocity.
        if (hasSample_ && in.sampleTimeMs < lastSampleMs_) {
            SuppressThrough(in.sampleTimeMs);
            return out;
        }
        if (hasSample_ && in.sampleTimeMs == lastSampleMs_) {
            if (suppressSample_) return out;
            if (!SameVector(in.position,lastPosition_) || !SameVector(in.velocityWorld,lastVelocity_)) {
                SuppressThrough(in.sampleTimeMs);
                return out;
            }
        } else {
            hasSample_ = true;
            lastSampleMs_ = in.sampleTimeMs;
            lastPosition_ = in.position;
            lastVelocity_ = in.velocityWorld;
            suppressSample_ = false;

            // Step-stop / sharp reversal guard: do not extrapolate past the
            // stop point. Keep the veto for every poll of this same sample.
            if (hasPrevVel_) {
                const double prevSpeed = std::sqrt(prevVel_.x * prevVel_.x +
                                                   prevVel_.y * prevVel_.y +
                                                   prevVel_.z * prevVel_.z);
                const double dot = prevVel_.x * in.velocityWorld.x +
                                   prevVel_.y * in.velocityWorld.y +
                                   prevVel_.z * in.velocityWorld.z;
                if (prevSpeed > 0.25 && (speed < kStopSpeedMS || dot < 0.0)) {
                    prevVel_ = in.velocityWorld;
                    suppressSample_ = true;
                    return out;
                }
            }
            prevVel_ = in.velocityWorld;
            hasPrevVel_ = true;
        }

        if (ageMs == 0 || speed < kStopSpeedMS) {
            out.residualVelocityForOpenVr = in.velocityWorld;
            return out;
        }

        const double leadMs = (std::min)(static_cast<double>(ageMs), (std::min)(in.maxLeadMs, 50.0));
        const double decay = std::exp(-static_cast<double>(ageMs) / in.decayTauMs);
        const double dtSec = (leadMs / 1000.0) * decay;

        AlignVec3 shift{
            in.velocityWorld.x * dtSec,
            in.velocityWorld.y * dtSec,
            in.velocityWorld.z * dtSec
        };
        const double shiftLen = std::sqrt(shift.x * shift.x + shift.y * shift.y + shift.z * shift.z);
        if (!std::isfinite(shiftLen) || shiftLen <= 0.0) {
            return out;
        }
        if (shiftLen > in.maxShiftM) {
            const double scale = in.maxShiftM / shiftLen;
            shift.x *= scale;
            shift.y *= scale;
            shift.z *= scale;
        }

        out.alignedPosition = {
            in.position.x + shift.x,
            in.position.y + shift.y,
            in.position.z + shift.z
        };
        // Attenuate velocity forwarded to OpenVR by the same decay factor so OpenVR
        // does not stack full unattenuated prediction on top of the already-shifted position.
        const double residualScale = (ageMs <= leadMs) ? decay : 0.0;
        out.residualVelocityForOpenVr = {
            in.velocityWorld.x * residualScale,
            in.velocityWorld.y * residualScale,
            in.velocityWorld.z * residualScale
        };
        out.appliedLeadMs = leadMs;
        out.compensated = true;
        return out;
    }

private:
    static bool SameVector(const AlignVec3& a,const AlignVec3& b) noexcept {
        return a.x==b.x && a.y==b.y && a.z==b.z;
    }
    void SuppressThrough(uint64_t sampleMs) noexcept {
        if (sampleMs != 0 && (!hasSample_ || sampleMs > lastSampleMs_)) {
            hasSample_ = true;
            lastSampleMs_ = sampleMs;
        }
        suppressSample_ = hasSample_;
        hasPrevVel_ = false;
        prevVel_ = {};
    }
    bool hasPrevVel_ = false;
    bool hasSample_ = false;
    bool hasPoll_ = false;
    bool suppressSample_ = false;
    uint64_t lastSampleMs_ = 0;
    uint64_t lastPollMs_ = 0;
    AlignVec3 prevVel_{};
    AlignVec3 lastPosition_{};
    AlignVec3 lastVelocity_{};
};

} // namespace vrfusion
