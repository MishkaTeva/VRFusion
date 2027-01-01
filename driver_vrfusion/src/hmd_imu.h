#pragma once

#include <cmath>
#include <cstdint>
#include <cstring>
#include <limits>
#include "coordinate_frames.h"

namespace vrfusion {

// KVRI v1 is little-endian. The sender clock is in microseconds, not a local
// arrival time or a 32-bit sequence number. The checksum detects corruption.
constexpr int kKvriBytes = 64;
// Keep the same generous fault ceiling as the Android serializer. This is
// not a calibration limit; it prevents extreme finite rate corruption from
// entering OpenVR prediction while preserving valid orientation.
constexpr double kMaxGyroRadS=100.0;
inline bool GyroRateUsable(float x,float y,float z) noexcept {
    const double squared=double(x)*x+double(y)*y+double(z)*z;
    return std::isfinite(squared)&&squared<=kMaxGyroRadS*kMaxGyroRadS;
}
struct ImuSample {
    std::uint64_t stampUs = 0;
    std::uint16_t flags = 0;
    float qw = 1, qx = 0, qy = 0, qz = 0;
    float gx = 0, gy = 0, gz = 0;
};

struct HmdOrientation { double w, x, y, z; };
struct HmdVector { double x, y, z; };

// The drift correction maps the phone's reference frame into the Kinect/VR
// frame. It is not a transform of the Kinect skeleton or its origin.
inline HmdOrientation CorrectHmdOrientation(const ImuSample &sample, double yawRadians) {
    const double c = std::cos(yawRadians * 0.5), s = std::sin(yawRadians * 0.5);
    return {c*sample.qw - s*sample.qy, c*sample.qx + s*sample.qz,
            c*sample.qy + s*sample.qw, c*sample.qz - s*sample.qx};
}

inline HmdVector CorrectHmdAngularVelocity(const ImuSample &sample, double yawRadians) {
    // Android already sends angular velocity in the same frame as its quaternion.
    const double c = std::cos(yawRadians), s = std::sin(yawRadians);
    return {c*sample.gx + s*sample.gz, sample.gy, c*sample.gz - s*sample.gx};
}

// Actual SteamVR runtime probe (OpenVR #1768) shows vecAngularVelocity
// is body-local: it post-multiplies the driver-provided orientation. Android
// supplies world/reference-frame gyro, so inverse-rotate only that pose field.
// The lever-arm velocity still requires world angular velocity.
inline HmdVector HmdAngularVelocityBody(HmdOrientation q,HmdVector world) {
    const double n2=q.w*q.w+q.x*q.x+q.y*q.y+q.z*q.z;
    if(!std::isfinite(n2)||n2<1e-12||!std::isfinite(world.x)||!std::isfinite(world.y)||!std::isfinite(world.z))return {};
    const HmdVector c{q.y*world.z-q.z*world.y,q.z*world.x-q.x*world.z,q.x*world.y-q.y*world.x};
    const HmdVector cc{q.y*c.z-q.z*c.y,q.z*c.x-q.x*c.z,q.x*c.y-q.y*c.x};
    const double scale=2.0/n2;
    return {world.x+scale*(cc.x-q.w*c.x),world.y+scale*(cc.y-q.w*c.y),world.z+scale*(cc.z-q.w*c.z)};
}

inline HmdVector HmdEyeOffsetWorld(HmdOrientation q, float neckOffset) {
    if (!std::isfinite(neckOffset) || neckOffset <= 0.0f) return {0.0, 0.0, 0.0};
    // Smoothly ramp the 3 cm vertical eye rise near zero to avoid a step discontinuity.
    const double d = static_cast<double>(neckOffset);
    const double y = 0.03 * (d < 0.02 ? (d / 0.02) : 1.0);
    const double z = -d;
    const double tx = 2.0 * (q.y*z - q.z*y), ty = -2.0*q.x*z, tz = 2.0*q.x*y;
    return {q.w*tx + q.y*tz - q.z*ty,
            y + q.w*ty + q.z*tx - q.x*tz,
            z + q.w*tz + q.x*ty - q.y*tx};
}

inline HmdVector HmdEyePosition(HmdVector kinectAnchor, HmdOrientation q, float neckOffset) {
    const auto r = HmdEyeOffsetWorld(q, neckOffset);
    return {kinectAnchor.x + r.x, kinectAnchor.y + r.y, kinectAnchor.z + r.z};
}

inline HmdVector HmdLeverArmVelocity(HmdOrientation q, HmdVector omegaWorld, float neckOffset) {
    const auto r = HmdEyeOffsetWorld(q, neckOffset);
    return {omegaWorld.y*r.z - omegaWorld.z*r.y,
            omegaWorld.z*r.x - omegaWorld.x*r.z,
            omegaWorld.x*r.y - omegaWorld.y*r.x};
}

// Typed boundary for the live HMD pose. Delegate to the established numeric
// routines exactly: #1768's submitted angular velocity is body-local, while
// lever-arm linear velocity requires world angular velocity. The raw HMD
// quaternion and already-validated sample retain their existing contract.
inline coordinates::TaggedVec3<coordinates::OpenVrWorld,coordinates::RadiansPerSecond>
HmdWorldAngularVelocity(const ImuSample &sample, coordinates::Radians yaw) {
    const auto v=CorrectHmdAngularVelocity(sample,yaw.value);
    return {v.x,v.y,v.z};
}

inline coordinates::TaggedVec3<coordinates::HmdLocal,coordinates::RadiansPerSecond>
HmdBodyAngularVelocity(HmdOrientation q,
        coordinates::TaggedVec3<coordinates::OpenVrWorld,coordinates::RadiansPerSecond> world) {
    const auto v=HmdAngularVelocityBody(q,{world.x,world.y,world.z});
    return {v.x,v.y,v.z};
}

inline coordinates::TaggedVec3<coordinates::OpenVrWorld,coordinates::MetresPerSecond>
HmdWorldLeverArmVelocity(HmdOrientation q,
        coordinates::TaggedVec3<coordinates::OpenVrWorld,coordinates::RadiansPerSecond> world,
        float neckOffset) {
    const auto v=HmdLeverArmVelocity(q,{world.x,world.y,world.z},neckOffset);
    return {v.x,v.y,v.z};
}

inline std::uint32_t KvriU32(const std::uint8_t *p) {
    return std::uint32_t(p[0]) | (std::uint32_t(p[1]) << 8) |
           (std::uint32_t(p[2]) << 16) | (std::uint32_t(p[3]) << 24);
}

// Keep the wire and ImuSample layout unchanged. The accepted rate's
// quality is driver-local evidence: a finite outlier is not stationary just
// because its unsafe prediction vector is clamped to zero.
inline bool DecodeKvriWithQuality(const void *data, int bytes, ImuSample &out, bool &gyroRateUsable) {
    static_assert(sizeof(float) == 4 && std::numeric_limits<float>::is_iec559, "KVRI uses IEEE binary32");
    const auto *p = static_cast<const std::uint8_t *>(data);
    if (bytes != kKvriBytes || !p || std::memcmp(p, "KVRI", 4) != 0 || p[4] != 1 || p[5] != 0)
        return false;
    std::uint32_t sum = 0;
    for (int i = 0; i < 60; ++i) {
        sum ^= p[i];
        sum = (sum << 1) | (sum >> 31);
    }
    if (sum != KvriU32(p + 60)) return false;

    float v[11]; // quaternion, angular velocity, acceleration, temperature
    for (int i = 0; i < 11; ++i) {
        const auto bits = KvriU32(p + 16 + 4*i);
        std::memcpy(&v[i], &bits, sizeof(float));
        if (!std::isfinite(v[i])) return false;
    }
    const double n2 = double(v[0])*v[0] + double(v[1])*v[1] + double(v[2])*v[2] + double(v[3])*v[3];
    // Both senders produce unit quaternions; allow numerical drift, not an
    // unusable near-zero direction or arbitrary out-of-scale coordinates.
    if (n2 < 0.25 || n2 > 4.0) return false;
    const double n = std::sqrt(n2);
    const bool gyroUsable=GyroRateUsable(v[4],v[5],v[6]);
    out = {std::uint64_t(KvriU32(p + 8)) | (std::uint64_t(KvriU32(p + 12)) << 32),
           static_cast<std::uint16_t>(p[6] | (std::uint16_t(p[7]) << 8)),
           float(v[0]/n), float(v[1]/n), float(v[2]/n), float(v[3]/n),
           gyroUsable?v[4]:0.0f, gyroUsable?v[5]:0.0f, gyroUsable?v[6]:0.0f};
    gyroRateUsable = gyroUsable;
    return true;
}

inline bool DecodeKvri(const void *data, int bytes, ImuSample &out) {
    bool ignoredQuality=false;
    return DecodeKvriWithQuality(data, bytes, out, ignoredQuality);
}

// Display-only Euler decomposition, matching Android's R = Ry(yaw)Rx(pitch)Rz(roll).
// This is not used to reconstruct or modify the submitted OpenVR quaternion.
struct ImuDisplayAngles { float yaw, pitch, roll; };
inline ImuDisplayAngles GetImuDisplayAngles(const ImuSample &sample) {
    const double w = sample.qw, x = sample.qx, y = sample.qy, z = sample.qz;
    const double n2 = w*w + x*x + y*y + z*z;
    const double r02 = 2.0 * (x*z + w*y), r22 = n2 - 2.0 * (x*x + y*y);
    const double cosPitch = std::hypot(r02, r22);
    const double pitch = std::atan2(2.0 * (w*x - y*z), cosPitch);
    constexpr double radToDeg = 57.29577951308232;
    if (cosPitch <= 1e-6 * n2) {
        // Yaw and roll are not separately identifiable at +/-90 degrees pitch.
        // Set roll to zero and keep the equivalent combined yaw.
        const double r20 = 2.0 * (x*z - w*y), r00 = n2 - 2.0 * (y*y + z*z);
        return {float(std::atan2(-r20, r00)*radToDeg), float(pitch*radToDeg), 0.0f};
    }
    const double r10 = 2.0 * (x*y + w*z), r11 = n2 - 2.0 * (x*x + z*z);
    return {float(std::atan2(r02, r22)*radToDeg), float(pitch*radToDeg),
            float(std::atan2(r10, r11)*radToDeg)};
}

enum class ImuPhase { Missing, Live, Held, Stale };

// Confined to the HMD pose mutex by the driver. Peers are UDP endpoints,
// not device identities. KVRI has no session ID, so a clock restart or peer
// change requires quiet plus two consistent samples, not a recenter flag.
class HmdImuStream {
public:
    static constexpr std::uint64_t kGyroHoldMs = 50;
    static constexpr std::uint64_t kRestartQuietMs = 1000;
    static constexpr std::uint64_t kStaleMs = 2000;

    const ImuSample &Last() const { return last_; }
    bool LastGyroUsable() const { return seen_ && lastGyroUsable_; }

    ImuPhase Phase(std::uint64_t nowMs) const {
        if (!seen_) return ImuPhase::Missing;
        if (nowMs < acceptedMs_ || nowMs - acceptedMs_ >= kStaleMs) return ImuPhase::Stale;
        return nowMs - acceptedMs_ < kGyroHoldMs ? ImuPhase::Live : ImuPhase::Held;
    }

    bool Receive(const void *data, int bytes, std::uint64_t peer, std::uint64_t nowMs) {
        ImuSample next;
        bool nextGyroUsable=false;
        if (!DecodeKvriWithQuality(data, bytes, next, nextGyroUsable)) return false;
        if (seen_) {
            if (nowMs < acceptedMs_ || (peer == peer_ && next.stampUs == last_.stampUs)) return false;
            const auto gap = nowMs - acceptedMs_;
            if (peer != peer_ || !Advances(last_.stampUs, next.stampUs, gap)) {
                if (gap < kRestartQuietMs) return false;
                const bool confirm = pending_ && peer == candidatePeer_ && nowMs >= candidateMs_ &&
                    nowMs - candidateMs_ < kRestartQuietMs &&
                    Advances(candidateUs_, next.stampUs, nowMs - candidateMs_);
                if (!confirm) {
                    if (!pending_ || peer != candidatePeer_ || next.stampUs != candidateUs_ ||
                        (nowMs >= candidateMs_ && nowMs - candidateMs_ >= kRestartQuietMs)) {
                        pending_ = true;
                        candidatePeer_ = peer; candidateUs_ = next.stampUs; candidateMs_ = nowMs;
                    }
                    return false;
                }
            }
        }
        last_ = next; lastGyroUsable_ = nextGyroUsable;
        peer_ = peer; acceptedMs_ = nowMs;
        seen_ = true; pending_ = false;
        return true;
    }

private:
    static bool Advances(std::uint64_t previous, std::uint64_t next, std::uint64_t elapsedMs) {
        if (next <= previous) return false;
        // A delayed sample from the old clock must not leap the new watermark
        // far ahead after a restart. Compare intervals, never absolute clocks.
        const auto stepMs = (next - previous) / 1000;
        return stepMs <= elapsedMs || stepMs - elapsedMs <= kRestartQuietMs;
    }
    ImuSample last_{};
    bool seen_ = false, pending_ = false, lastGyroUsable_ = false;
    std::uint64_t peer_ = 0, acceptedMs_ = 0;
    std::uint64_t candidatePeer_ = 0, candidateUs_ = 0, candidateMs_ = 0;
};
} // namespace vrfusion
