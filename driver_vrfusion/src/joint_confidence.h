#pragma once
#include <cmath>
#include <cstdint>

namespace vrfusion_fbt {

// B2: Per-joint confidence state machine (VRFUSION_IDEAS.md).
//
// Standalone pure C++17 header: zero heap, zero Win32/OpenVR/Kinect SDK deps.
// NOTE: Not wired into driver_vrfusion.cpp; physical limb-ratio calibration and
// velocity-based prediction are NOT claimed here. Without an explicit velocity
// predictor, non-fresh positions are truthfully labeled Held (never Predicted).
//
// States:
//   - Lost        : expired (> kHoldMs) or invalid / discontinuous / uninitialized
//   - Measured    : Tracked, finite, plausible (or explicitly unverified) bone ratio
//   - Held        : held last valid output inside bounded grace (<= kHoldMs), synthetic
//   - Reacquiring : smooth double-precision blend toward a FIXED target for kReacquireFrames
//
// Guarantees:
//   - Real measurement state (lastMeasured_, lastMeasuredTimestampMs_) is strictly
//     separate from synthetic/blended output state (lastOutput_).
//   - Duplicate timestamps return immutable prior values with isFresh = false.
//   - Backward timestamps Reset() and reject the discontinuous observation as Lost.
//   - Long Tracked gaps (> kHoldMs) and Lost recoveries preserve the relocation gate
//     (3 mutually consistent samples, exact pairwise <= kCandidateConsistencyMeters).
//   - Reacquiring enforces bounded inter-observation gaps (<= kMaxReacquireGapMs)
//     and compares against the FIXED reacquireTarget_ (never restarting against
//     the moving synthetic anchor).
//   - Missing limb ratio is explicit (hasLimbLengthRatio = false, boneRatioVerified = false).
//   - Distance and Lerp compute in double with finite-output guards against float overflow.

enum class JointState : uint8_t {
    Lost = 0,
    Measured = 1,
    Held = 2,
    Reacquiring = 3,
};

enum class JointTrackKind : uint8_t {
    NotTracked = 0,
    Inferred = 1,
    Tracked = 2,
};

struct Vec3f {
    float x = 0.0f;
    float y = 0.0f;
    float z = 0.0f;
};

struct JointObservation {
    uint64_t timestampMs = 0;
    Vec3f position{};
    JointTrackKind kind = JointTrackKind::NotTracked;
    bool hasLimbLengthRatio = false; // explicit; never fabricated as 1.0 when unknown
    float limbLengthRatio = 0.0f;    // observed / calibrated bone length when present
};

struct JointDecision {
    JointState state = JointState::Lost;
    Vec3f position{};
    float confidence = 0.0f;      // [0.0, 1.0]
    bool isMeasured = false;      // true ONLY for Tracked + finite + non-rejected samples
    bool isFresh = false;         // true ONLY on a new (non-duplicate) Measured sample
    bool isSynthetic = false;     // true for Held / blended Reacquiring
    bool boneRatioVerified = false;// true ONLY when hasLimbLengthRatio && plausible
    bool spikeRejected = false;   // true when transient spike or bad bone ratio rejected
};

class JointConfidenceTracker {
public:
    static constexpr uint64_t kHoldMs = 350;                     // bounded static hold grace
    static constexpr uint64_t kMaxReacquireGapMs = 100;          // max gap between blend steps
    static constexpr uint32_t kReacquireFrames = 4;              // smooth blend frames to Measured
    static constexpr uint32_t kSpikeConfirmFrames = 3;           // coherent samples to relocate
    static constexpr double kMaxJumpMeters = 0.45;               // single-frame jump limit
    static constexpr double kCandidateConsistencyMeters = 0.20;  // exact pairwise max distance
    static constexpr float kMinBoneRatio = 0.65f;                // reject collapsed limb glitches
    static constexpr float kMaxBoneRatio = 1.45f;                // reject stretched / swapped glitches

    void Reset() noexcept {
        state_ = JointState::Lost;
        hasValid_ = false;
        hasTimestamp_ = false;
        lastTimestampMs_ = 0;
        lastMeasuredTimestampMs_ = 0;
        lastReacquireStepMs_ = 0;
        lastCandidateMs_ = 0;
        lastMeasured_ = Vec3f{};
        lastOutput_ = Vec3f{};
        lastDecision_ = JointDecision{};
        spikeStreak_ = 0;
        candidateBuf_[0] = Vec3f{};
        candidateBuf_[1] = Vec3f{};
        reacquireCount_ = 0;
        blendOrigin_ = Vec3f{};
        reacquireTarget_ = Vec3f{};
    }

    JointDecision Observe(const JointObservation& obs) noexcept {
        // Duplicate timestamp: return immutable prior values, explicitly marked NOT fresh.
        if (hasTimestamp_ && obs.timestampMs == lastTimestampMs_) {
            JointDecision dup = lastDecision_;
            dup.isFresh = false;
            return dup;
        }

        // Backward clock jump: reset and reject this discontinuous observation as Lost.
        if (hasTimestamp_ && obs.timestampMs < lastTimestampMs_) {
            Reset();
            hasTimestamp_ = true;
            lastTimestampMs_ = obs.timestampMs;
            JointDecision out{};
            out.state = JointState::Lost;
            out.confidence = 0.0f;
            lastDecision_ = out;
            return out;
        }
        hasTimestamp_ = true;
        lastTimestampMs_ = obs.timestampMs;

        const bool finitePos = IsFiniteVec(obs.position);
        const bool ratioValid = !obs.hasLimbLengthRatio
            || (std::isfinite(obs.limbLengthRatio)
                && obs.limbLengthRatio >= kMinBoneRatio
                && obs.limbLengthRatio <= kMaxBoneRatio);
        const bool ratioVerified = obs.hasLimbLengthRatio && ratioValid;
        const bool trackedGood = (obs.kind == JointTrackKind::Tracked) && finitePos && ratioValid;
        const bool inferredGood = (obs.kind == JointTrackKind::Inferred) && finitePos && ratioValid;

        JointDecision out{};
        out.boneRatioVerified = ratioVerified;

        if (trackedGood) {
            if (!hasValid_) {
                return CommitMeasured(obs, ratioVerified, out);
            }

            const uint64_t ageSinceMeasured = obs.timestampMs - lastMeasuredTimestampMs_;
            const bool longGap = (ageSinceMeasured > kHoldMs);

            if (state_ == JointState::Reacquiring) {
                // Sparse gap during Reacquiring invalidates blend progress; restart cleanly.
                if (obs.timestampMs - lastReacquireStepMs_ > kMaxReacquireGapMs) {
                    ClearCandidate();
                    if (Distance(obs.position, reacquireTarget_) > kMaxJumpMeters) {
                        return HandleSpike(obs, out);
                    }
                    return StartReacquire(obs.timestampMs, reacquireTarget_, out);
                }
                // Compare against the FIXED reacquireTarget_ (never updated mid-blend).
                if (Distance(obs.position, reacquireTarget_) > kMaxJumpMeters) {
                    return HandleSpike(obs, out);
                }
                ClearCandidate();
                ++reacquireCount_;
                lastReacquireStepMs_ = obs.timestampMs;
                if (reacquireCount_ >= kReacquireFrames) {
                    return CommitMeasured(obs, ratioVerified, out);
                }
                return EmitReacquireBlend(out);
            }

            // Relocation gate applies ALWAYS (including after Lost or longGap!).
            if (Distance(obs.position, lastMeasured_) > kMaxJumpMeters) {
                return HandleSpike(obs, out);
            }

            if (state_ == JointState::Lost || state_ == JointState::Held || longGap) {
                ClearCandidate();
                return StartReacquire(obs.timestampMs, obs.position, out);
            }

            ClearCandidate();
            return CommitMeasured(obs, ratioVerified, out);
        }

        // Non-tracked, inferred, non-finite, or bad limb ratio:
        // Never update lastMeasured_ or lastMeasuredTimestampMs_!
        ClearCandidate();
        if (!hasValid_) {
            state_ = JointState::Lost;
            out.state = JointState::Lost;
            out.confidence = 0.0f;
            lastDecision_ = out;
            return out;
        }

        if (finitePos && !ratioValid) {
            out.spikeRejected = true;
        }

        const uint64_t ageMs = obs.timestampMs - lastMeasuredTimestampMs_;
        if (inferredGood && ageMs <= kHoldMs) {
            state_ = JointState::Held;
            out.state = JointState::Held;
            out.position = lastOutput_;
            out.confidence = 0.35f;
            out.isMeasured = false;
            out.isFresh = false;
            out.isSynthetic = true;
            lastDecision_ = out;
            return out;
        }

        return CommitAgeState(obs.timestampMs, out);
    }

    JointState State() const noexcept { return state_; }

private:
    void ClearCandidate() noexcept {
        spikeStreak_ = 0;
        lastCandidateMs_ = 0;
        candidateBuf_[0] = Vec3f{};
        candidateBuf_[1] = Vec3f{};
    }

    JointDecision HandleSpike(const JointObservation& obs, JointDecision& out) noexcept {
        // Require bounded adjacent candidate continuity (<= kMaxReacquireGapMs)
        // AND EXACT pairwise mutual consistency <= kCandidateConsistencyMeters.
        const bool timeContinuous = (spikeStreak_ > 0)
            && (obs.timestampMs >= lastCandidateMs_)
            && (obs.timestampMs - lastCandidateMs_) <= kMaxReacquireGapMs;
        bool consistent = timeContinuous;
        for (uint32_t i = 0; consistent && i < spikeStreak_ && i < 2; ++i) {
            if (Distance(obs.position, candidateBuf_[i]) > kCandidateConsistencyMeters) {
                consistent = false;
            }
        }
        lastCandidateMs_ = obs.timestampMs;
        if (consistent) {
            if (spikeStreak_ < 2) {
                candidateBuf_[spikeStreak_] = obs.position;
            }
            ++spikeStreak_;
        } else {
            candidateBuf_[0] = obs.position;
            spikeStreak_ = 1;
        }
        if (spikeStreak_ < kSpikeConfirmFrames) {
            out.spikeRejected = true;
            return CommitAgeState(obs.timestampMs, out);
        }
        ClearCandidate();
        return StartReacquire(obs.timestampMs, obs.position, out);
    }

    JointDecision StartReacquire(uint64_t nowMs, const Vec3f& target, JointDecision& out) noexcept {
        blendOrigin_ = lastOutput_;
        reacquireTarget_ = target;
        reacquireCount_ = 1;
        lastReacquireStepMs_ = nowMs;
        state_ = JointState::Reacquiring;
        return EmitReacquireBlend(out);
    }

    JointDecision EmitReacquireBlend(JointDecision& out) noexcept {
        const double alpha = static_cast<double>(reacquireCount_) / static_cast<double>(kReacquireFrames);
        const Vec3f blended = LerpSafe(blendOrigin_, reacquireTarget_, alpha);
        if (!IsFiniteVec(blended)) {
            state_ = JointState::Lost;
            ClearCandidate();
            out.state = JointState::Lost;
            out.position = lastOutput_;
            out.confidence = 0.0f;
            out.isMeasured = false;
            out.isFresh = false;
            out.isSynthetic = false;
            lastDecision_ = out;
            return out;
        }
        lastOutput_ = blended;
        out.state = JointState::Reacquiring;
        out.position = blended;
        out.confidence = static_cast<float>(0.5 + 0.5 * alpha);
        out.isMeasured = false;
        out.isFresh = false;
        out.isSynthetic = true; // Does NOT touch lastMeasured_ or lastMeasuredTimestampMs_!
        lastDecision_ = out;
        return out;
    }

    JointDecision CommitMeasured(const JointObservation& obs, bool ratioVerified, JointDecision& out) noexcept {
        state_ = JointState::Measured;
        hasValid_ = true;
        lastMeasured_ = obs.position;
        lastOutput_ = obs.position;
        lastMeasuredTimestampMs_ = obs.timestampMs;
        ClearCandidate();
        reacquireCount_ = 0;
        out.state = JointState::Measured;
        out.position = obs.position;
        out.confidence = 1.0f;
        out.isMeasured = true;
        out.isFresh = true;
        out.isSynthetic = false;
        out.boneRatioVerified = ratioVerified;
        lastDecision_ = out;
        return out;
    }

    JointDecision CommitAgeState(uint64_t nowMs, JointDecision& out) noexcept {
        const uint64_t ageMs = (nowMs >= lastMeasuredTimestampMs_)
            ? (nowMs - lastMeasuredTimestampMs_)
            : (kHoldMs + 1);

        if (ageMs <= kHoldMs) {
            state_ = JointState::Held;
            out.state = JointState::Held;
            out.position = lastOutput_;
            out.confidence = 0.35f;
            out.isMeasured = false;
            out.isFresh = false;
            out.isSynthetic = true;
        } else {
            state_ = JointState::Lost;
            out.state = JointState::Lost;
            out.position = lastOutput_;
            out.confidence = 0.0f;
            out.isMeasured = false;
            out.isFresh = false;
            out.isSynthetic = false;
        }
        lastDecision_ = out;
        return out;
    }

    static bool IsFiniteVec(const Vec3f& v) noexcept {
        return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
    }

    static double Distance(const Vec3f& a, const Vec3f& b) noexcept {
        const double dx = static_cast<double>(a.x) - static_cast<double>(b.x);
        const double dy = static_cast<double>(a.y) - static_cast<double>(b.y);
        const double dz = static_cast<double>(a.z) - static_cast<double>(b.z);
        return std::hypot(std::hypot(dx, dy), dz);
    }

    static Vec3f LerpSafe(const Vec3f& a, const Vec3f& b, double t) noexcept {
        const double omt = 1.0 - t;
        return {
            static_cast<float>(static_cast<double>(a.x) * omt + static_cast<double>(b.x) * t),
            static_cast<float>(static_cast<double>(a.y) * omt + static_cast<double>(b.y) * t),
            static_cast<float>(static_cast<double>(a.z) * omt + static_cast<double>(b.z) * t),
        };
    }

    JointState state_ = JointState::Lost;
    bool hasValid_ = false;
    bool hasTimestamp_ = false;
    uint64_t lastTimestampMs_ = 0;
    uint64_t lastMeasuredTimestampMs_ = 0;
    uint64_t lastReacquireStepMs_ = 0;
    uint64_t lastCandidateMs_ = 0;
    Vec3f lastMeasured_{};
    Vec3f lastOutput_{};
    JointDecision lastDecision_{};
    Vec3f candidateBuf_[2]{};
    uint32_t spikeStreak_ = 0;
    uint32_t reacquireCount_ = 0;
    Vec3f blendOrigin_{};
    Vec3f reacquireTarget_{};
};

} // namespace vrfusion_fbt
