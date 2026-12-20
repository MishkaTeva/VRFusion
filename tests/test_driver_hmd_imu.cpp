#include "../driver_vrfusion/src/hmd_imu.h"
#include <array>
#include <cassert>

namespace {
using vrfusion::HmdImuStream;
using vrfusion::ImuPhase;
using Wire = std::array<std::uint8_t, vrfusion::kKvriBytes>;
constexpr std::uint64_t A = 123, B = 456; // synthetic endpoints, no sockets

void U32(Wire &wire, int off, std::uint32_t value) {
    for (int i = 0; i < 4; ++i) wire[off+i] = std::uint8_t(value >> (8*i));
}
void Checksum(Wire &wire) {
    std::uint32_t cs = 0;
    for (int i = 0; i < 60; ++i) { cs ^= wire[i]; cs = (cs << 1) | (cs >> 31); }
    U32(wire, 60, cs);
}
Wire Packet(std::uint64_t micros, bool recenter = false) {
    Wire w{};
    std::memcpy(w.data(), "KVRI", 4);
    w[4] = 1; w[6] = recenter ? 1 : 0;
    U32(w, 8, std::uint32_t(micros)); U32(w, 12, std::uint32_t(micros >> 32));
    U32(w, 16, 0x3f800000); // identity; zero gyro and accel are valid when stationary
    U32(w, 56, 0x41f00000); // 30 F32, as in KvriPacket / DaemonRunner
    Checksum(w);
    return w;
}
bool Receive(HmdImuStream &s, const Wire &w, std::uint64_t peer, std::uint64_t nowMs) {
    return s.Receive(w.data(), int(w.size()), peer, nowMs);
}

void JavaGolden() {
    // Recorded in tests/android/KvriPacketTest.java with the production serializer.
    const Wire golden{{
        0x4b,0x56,0x52,0x49,0x01,0x00,0x01,0x00,0x08,0x07,0x06,0x05,0x04,0x03,0x02,0x01,
        0x00,0x00,0x80,0x3f,0x00,0x00,0x80,0x3e,0x00,0x00,0x00,0xbf,0x00,0x00,0x40,0x3f,
        0x00,0x00,0xc0,0x3f,0x00,0x00,0x20,0xc0,0x00,0x00,0x50,0x40,0x00,0x00,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0xf0,0x41,0xef,0x7b,0x2d,0x54}};
    HmdImuStream s;
    assert(Receive(s, golden, A, 0));
    const auto &v = s.Last();
    assert(v.stampUs == 0x0102030405060708ull && v.flags == 1);
    const double n = std::sqrt(1.875);
    assert(std::abs(v.qw*n-1) < 1e-6 && std::abs(v.qx*n-.25) < 1e-6);
    assert(std::abs(v.qy*n+.5) < 1e-6 && std::abs(v.qz*n-.75) < 1e-6);
    assert(v.gx == 1.5f && v.gy == -2.5f && v.gz == 3.25f);
}

void FreshnessAndOrdering() {
    HmdImuStream s;
    assert(s.Phase(0) == ImuPhase::Missing);
    assert(s.Last().qw == 1 && s.Last().gx == 0);
    const std::uint64_t base = 0xfffffff0; // crossing the low 32 bits is not a new stream
    assert(Receive(s, Packet(base), A, 0));
    assert(s.Phase(49) == ImuPhase::Live);
    assert(s.Phase(50) == ImuPhase::Held && s.Phase(1999) == ImuPhase::Held);
    assert(s.Phase(2000) == ImuPhase::Stale);
    assert(!Receive(s, Packet(base, true), A, 2010)); // old recenter, even after silence
    assert(s.Phase(2010) == ImuPhase::Stale && s.Last().flags == 0);
    // Completely motionless headset. Valid timing, not movement, revives the pose.
    for (unsigned i = 1; i <= 10; ++i) {
        assert(Receive(s, Packet(base + i*5000, true), A, 2020 + i*5));
        assert(!Receive(s, Packet(base + i*5000 - 1, true), A, 2020 + i*5));
        assert(s.Last().flags == 1 && s.Last().stampUs == base + i*5000);
        assert(s.Phase(2020 + i*5) == ImuPhase::Live);
    }
    assert(Receive(s, Packet(base + 55000), A, 2075) && s.Last().flags == 0);
    assert(!Receive(s, Packet(base + 55100), A, 2074)); // local clock cannot go backwards
    assert(s.Phase(2074) == ImuPhase::Stale);
}

void RejectWithoutRefreshing() {
    HmdImuStream s;
    const Wire first = Packet(10000), next = Packet(15000, true);
    assert(Receive(s, first, A, 10));
    for (int n : {-1, 0, 63, 65})
        assert(!s.Receive(first.data(), n, A, 2010)); // old buffer after timeout is not a sample
    assert(!s.Receive(nullptr, vrfusion::kKvriBytes, A, 2010));
    Wire w = next; w[0] = 'Z'; Checksum(w); assert(!Receive(s, w, B, 2010));
    w = next; w[4] = 2; Checksum(w); assert(!Receive(s, w, B, 2010));
    w = next; w[60] ^= 1; assert(!Receive(s, w, B, 2010));
    for (int off = 16; off < 60; off += 4) {
        w = next; U32(w, off, 0x7fc00000); Checksum(w); assert(!Receive(s, w, A, 2010));
        w = next; U32(w, off, 0x7f800000); Checksum(w); assert(!Receive(s, w, A, 2010));
    }
    for (std::uint32_t scalar : {0u, 1u, 0x7f7fffffu}) {
        w = next; U32(w, 16, scalar); Checksum(w); assert(!Receive(s, w, A, 2010));
    }
    assert(s.Phase(2010) == ImuPhase::Stale && s.Last().stampUs == 10000 && !s.Last().flags);
    assert(!Receive(s, next, B, 2010)); // invalid B samples did not seed a new peer
    assert(Receive(s, next, A, 2011));
}

void RestartAndPeerChanges() {
    HmdImuStream s;
    assert(Receive(s, Packet(120000000), A, 100));
    assert(!Receive(s, Packet(1000, true), B, 1099));
    assert(!Receive(s, Packet(5000, true), A, 1100)); // first new clock sample, not a pose
    assert(!Receive(s, Packet(5000, true), A, 1101));
    assert(s.Last().stampUs == 120000000 && !s.Last().flags);
    assert(Receive(s, Packet(10000), A, 1105));
    assert(!Receive(s, Packet(120000001, true), A, 1106)); // old epoch cannot leap ahead
    assert(!Receive(s, Packet(16000), B, 1107)); // different endpoint while A is live
    assert(Receive(s, Packet(15000), A, 1110));
    assert(!Receive(s, Packet(20000), B, 2110));
    assert(!Receive(s, Packet(26000), B, 3110)); // previous restart probe expired
    assert(s.Phase(3110) == ImuPhase::Stale && s.Last().stampUs == 15000);
    assert(Receive(s, Packet(31000), B, 3115));
    assert(!Receive(s, Packet(32000), A, 3116));
    assert(Receive(s, Packet(36000), B, 3120));
    // An ordinary pause on one source and monotonic clock does not need rebasing.
    assert(Receive(s, Packet(5000000), B, 8110));
    assert(s.Phase(8110) == ImuPhase::Live);
}
void DisplayAxes() {
    // Compose independently from quaternion products Qy * Qx * Qz.
    const auto compose = [](double yaw, double pitch, double roll) {
        constexpr double halfRadians = 0.008726646259971648;
        const double cy = std::cos(yaw*halfRadians), sy = std::sin(yaw*halfRadians);
        const double cx = std::cos(pitch*halfRadians), sx = std::sin(pitch*halfRadians);
        const double cz = std::cos(roll*halfRadians), sz = std::sin(roll*halfRadians);
        vrfusion::ImuSample sample;
        sample.qw = float(cy*cx*cz + sy*sx*sz);
        sample.qx = float(cy*sx*cz + sy*cx*sz);
        sample.qy = float(sy*cx*cz - cy*sx*sz);
        sample.qz = float(cy*cx*sz - sy*sx*cz);
        return sample;
    };
    const auto test = [&](double y, double p, double r,
                          double expectedY, double expectedP, double expectedR) {
        const auto a = vrfusion::GetImuDisplayAngles(compose(y, p, r));
        assert(std::fabs(a.yaw - expectedY) < 0.002);
        assert(std::fabs(a.pitch - expectedP) < 0.002);
        assert(std::fabs(a.roll - expectedR) < 0.002);
    };
    test(0, 25, 0, 0, 25, 0);
    test(0, 0, -30, 0, 0, -30);
    test(52, -27, 38, 52, -27, 38);
    test(52, 90, 38, 14, 90, 0);
    test(52, -90, 38, 90, -90, 0);
}

}

int main() {
    DisplayAxes();
    JavaGolden();
    FreshnessAndOrdering();
    RejectWithoutRefreshing();
    RestartAndPeerChanges();
}
