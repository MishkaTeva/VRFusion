#pragma once
#include <algorithm>
#include <cmath>
#include <cstring>
#include <iterator>

namespace vrfusion {
struct KinectSdkSmoothingDecision {
    float amount;
    bool enabled;
    bool modeChanged;
};

// Exact per-component comparison: an unchanged NaN floor estimate is still
// the same metadata, and the SDK structs' padding is not evidence.
template<class Vector>
bool SameKinectMetadataVector(const Vector& rawVector, const Vector& candidateVector) noexcept {
    return std::memcmp(&rawVector.x, &candidateVector.x, sizeof(rawVector.x)) == 0 &&
           std::memcmp(&rawVector.y, &candidateVector.y, sizeof(rawVector.y)) == 0 &&
           std::memcmp(&rawVector.z, &candidateVector.z, sizeof(rawVector.z)) == 0 &&
           std::memcmp(&rawVector.w, &candidateVector.w, sizeof(rawVector.w)) == 0;
}

// Smoothing is a position transform, never authority over acquisition,
// body identity, joint measurement state, or floor/gravity evidence.
template<class Frame>
bool SameKinectSmoothingMetadata(const Frame& raw, const Frame& candidate) noexcept {
    if (raw.liTimeStamp.QuadPart != candidate.liTimeStamp.QuadPart ||
        raw.dwFrameNumber != candidate.dwFrameNumber || raw.dwFlags != candidate.dwFlags ||
        !SameKinectMetadataVector(raw.vFloorClipPlane, candidate.vFloorClipPlane) ||
        !SameKinectMetadataVector(raw.vNormalToGravity, candidate.vNormalToGravity))
        return false;
    for (std::size_t i = 0; i < std::size(raw.SkeletonData); ++i) {
        const auto& rawBody = raw.SkeletonData[i];
        const auto& candidateBody = candidate.SkeletonData[i];
        if (rawBody.eTrackingState != candidateBody.eTrackingState || rawBody.dwTrackingID != candidateBody.dwTrackingID ||
            rawBody.dwEnrollmentIndex != candidateBody.dwEnrollmentIndex || rawBody.dwUserIndex != candidateBody.dwUserIndex ||
            rawBody.dwQualityFlags != candidateBody.dwQualityFlags)
            return false;
        for (std::size_t j = 0; j < std::size(rawBody.eSkeletonPositionTrackingState); ++j)
            if (rawBody.eSkeletonPositionTrackingState[j] != candidateBody.eSkeletonPositionTrackingState[j])
                return false;
    }
    return true;
}

// The SDK can fail after modifying its in/out argument. Never publish that
// partial result, nor a nominally successful result with changed metadata.
// The caller already owns an immutable pre-transform raw snapshot.
template<class Frame, class Transform>
bool ApplyKinectSdkSmoothing(const Frame& raw, Frame& frame, float amount, Transform&& transform) {
    if (transform(frame, amount) && SameKinectSmoothingMetadata(raw, frame))
        return true;
    frame = raw;
    return false;
}

// One instance per Kinect worker. Observe the actual position source, not
// merely the requested setting, so failure/recovery also rebases motion.
// Initial startup has no previous motion baseline.
class KinectSdkSmoothing {
public:
    template<class Apply>
    KinectSdkSmoothingDecision Observe(float requested, Apply&& apply) {
        const float amount = std::isfinite(requested) ? std::clamp(requested, 0.0f, 0.9f) : 0.35f;
        const bool enabled = amount > 0.0f && apply(amount);
        const bool changed = observed_ && enabled != enabled_;
        observed_ = true;
        enabled_ = enabled;
        return {amount, enabled, changed};
    }
private:
    bool observed_ = false;
    bool enabled_ = false;
};
}
