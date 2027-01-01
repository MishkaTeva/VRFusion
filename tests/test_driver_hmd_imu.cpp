#include "../driver_vrfusion/src/hmd_imu.h"
#include "../driver_vrfusion/src/imu_session.h"
#include <algorithm>
#include <array>
#include <vector>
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

void GyroOutlierDoesNotPredict() {
    auto with=[&](uint64_t stamp,float x,float y,float z){
        Wire w=Packet(stamp,true);
        const float v[]={x,y,z};for(int i=0;i<3;++i){uint32_t bits;std::memcpy(&bits,&v[i],sizeof(bits));U32(w,32+4*i,bits);}
        Checksum(w);return w;
    };
    HmdImuStream s;
    assert(!s.LastGyroUsable());
    assert(vrfusion::GyroRateUsable(60.f,80.f,0.f)&&!vrfusion::GyroRateUsable(100.01f,0.f,0.f));
    assert(Receive(s,with(1000,60.f,80.f,0.f),A,1));
    assert(s.Last().gx==60.f&&s.Last().gy==80.f&&s.LastGyroUsable());
    assert(Receive(s,with(2000,80.f,80.f,0.f),A,2));
    assert(s.Last().stampUs==2000&&s.Last().flags==1&&s.Last().qw==1.f&&s.Last().gx==0.f&&s.Last().gy==0.f&&s.Last().gz==0.f);
    assert(!s.LastGyroUsable()&&s.Phase(2)==ImuPhase::Live);
    // A duplicate healthy or differently sourced sample cannot bless this
    // accepted outlier. Neither may a rejected candidate or malformed wire.
    assert(!Receive(s,with(2000,0.f,0.f,0.f),A,2));
    assert(!Receive(s,with(2500,0.f,0.f,0.f),B,2));
    assert(!s.LastGyroUsable());
    assert(Receive(s,with(3000,(std::numeric_limits<float>::max)(),0.f,0.f),A,3));
    assert(s.Last().gx==0.f&&s.Last().flags==1&&s.Phase(3)==ImuPhase::Live&&!s.LastGyroUsable());
    assert(!Receive(s,with(4000,std::numeric_limits<float>::quiet_NaN(),0.f,0.f),A,4));
    assert(s.Last().stampUs==3000&&!s.LastGyroUsable()); // existing malformed nonfinite wire rejection
    assert(Receive(s,with(5000,1.f,2.f,3.f),A,5));
    assert(s.Last().gx==1.f&&s.Last().gy==2.f&&s.Last().gz==3.f&&s.LastGyroUsable());
    assert(!Receive(s,with(5000,1000.f,0.f,0.f),A,6));
    assert(s.LastGyroUsable()); // rejected duplicate cannot retire quality either
    // A real zero rate is valid stillness; a rejected candidate during a
    // restart cannot change the prior accepted quality.
    assert(Receive(s,Packet(6000),A,6)&&s.LastGyroUsable());
    assert(!Receive(s,with(10,1000.f,0.f,0.f),B,1006)&&s.LastGyroUsable());
    assert(Receive(s,with(20,1000.f,0.f,0.f),B,1007)&&!s.LastGyroUsable());
    assert(s.Phase(1057)==ImuPhase::Held&&!s.LastGyroUsable());
    s={};assert(!s.LastGyroUsable()&&s.Phase(1057)==ImuPhase::Missing);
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
// F8 candidate: receiving a redundant copy during a continuous, bounded
// same-peer stream must not refresh age, replay recenter or overwrite a newer
// sample. This exercises the existing receiver only; no sender repeat is enabled.
void BoundedRedundantCopies() {
    struct Delivery { std::uint64_t at, stamp; bool recenter; };
    for (std::uint64_t period : {5u, 8u, 11u, 16u}) {
        std::vector<Delivery> deliveries;
        constexpr std::uint64_t base = 10000000;
        for (std::uint64_t i=0; i<1200; ++i) {
            const auto t=1000+i*period;
            const auto stamp=base+i*period*1000;
            const bool recenter=i%29==0;
            if (i%7!=2) deliveries.push_back({t,stamp,recenter}); // original loss
            if (i%11!=3) deliveries.push_back({t+2,stamp,recenter}); // repeat loss
            if (i%13==4) deliveries.push_back({t+period+1,stamp,recenter}); // reordered old copy
        }
        std::stable_sort(deliveries.begin(),deliveries.end(),
            [](const Delivery& a,const Delivery& b){return a.at<b.at;});
        HmdImuStream s;
        std::uint64_t latest=0,acceptedAt=0;
        bool latestRecenter=false;
        unsigned accepted=0,rejected=0;
        for (const auto& event:deliveries) {
            // The test domain is deliberately bounded below restart quiet.
            assert(!accepted || event.at-acceptedAt<HmdImuStream::kRestartQuietMs);
            const bool expected=event.stamp>latest;
            const auto packet=Packet(event.stamp,event.recenter);
            assert(Receive(s,packet,A,event.at)==expected);
            if(expected) {
                ++accepted;latest=event.stamp;acceptedAt=event.at;latestRecenter=event.recenter;
            } else {
                ++rejected;
                // Last() and liveness continue to describe the actual newest
                // accepted sample, not the arrival of any redundant copy.
                assert(s.Phase(acceptedAt+49)==ImuPhase::Live);
                assert(s.Phase(acceptedAt+50)==ImuPhase::Held);
            }
            assert(s.Last().stampUs==latest && (s.Last().flags!=0)==latestRecenter);
        }
        assert(accepted>1100 && rejected>800);
        assert(s.Phase(acceptedAt+1999)==ImuPhase::Held);
        assert(s.Phase(acceptedAt+2000)==ImuPhase::Stale);
    }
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
    // Continuous vertical rise near zero + exact rigid-body tangential velocity (omega x r).
    const vrfusion::HmdOrientation id{1.0, 0.0, 0.0, 0.0};
    const auto near0 = vrfusion::HmdEyePosition({0, 0, 0}, id, 0.001f);
    assert(std::fabs(near0.y - 0.0015) < 1e-6 && std::fabs(near0.z + 0.001) < 1e-6);
    const auto v = vrfusion::HmdLeverArmVelocity(id, {0.0, 2.0, 0.0}, 0.09f);
    assert(std::fabs(v.x + 0.18) < 1e-6 && std::fabs(v.y) < 1e-6 && std::fabs(v.z) < 1e-6);
    // Inverse rotation handles nonunit quaternion representation without
    // changing the physical omega magnitude or sign.
    const double c=std::sqrt(.5);
    const auto body=vrfusion::HmdAngularVelocityBody({2*c,2*c,0,0},{2,3,4});
    assert(std::fabs(body.x-2)<1e-9&&std::fabs(body.y-4)<1e-9&&std::fabs(body.z+3)<1e-9);
    const auto invalid=vrfusion::HmdAngularVelocityBody({0,0,0,0},{2,3,4});
    assert(invalid.x==0&&invalid.y==0&&invalid.z==0);
}

void SelectedSessionLease() {
    vrfusion::ImuSession lease;
    constexpr uint32_t a=0xc0000206, b=0xc0000207;
    const std::string n1(32,'a'),n2(32,'b'),n3(32,'c');
    uint32_t parsed=0; bool changed=false;
    assert(vrfusion::ParseImuSessionIp("192.0.2.6",parsed)&&parsed==a);
    for(const char* ip:{"192.0.002.6","127.0.0.1","224.0.0.1","0.1.1.1","192.0.2.256","192.0.2.6 "})
        assert(!vrfusion::ParseImuSessionIp(ip,parsed));
    assert(!lease.Allows(a,1)&&!lease.Allows(b,1));
    assert(lease.Bind("192.0.2.6",n1,100,changed)&&changed);
    assert(!lease.Allows(a,99)&&lease.Allows(a,101)&&!lease.Allows(b,101));
    assert(lease.Bind("192.0.2.6",n1,200,changed)&&!changed);
    assert(!lease.Bind("192.0.2.7",n1,201,changed));
    HmdImuStream pose;
    auto receive=[&](uint32_t src,const Wire& w,uint64_t now){
        return lease.Allows(src,now)&&Receive(pose,w,src,now);
    };
    assert(receive(a,Packet(100000),300));
    assert(!receive(b,Packet(101000,true),301));
    assert(pose.Last().flags==0);
    assert(lease.Bind("192.0.2.7",n2,400,changed)&&changed);
    if(changed) pose={};
    assert(pose.Phase(400)==ImuPhase::Missing);
    assert(!lease.Renew(n1,401)&&!lease.Unbind(n1,401));
    assert(!lease.Bind("192.0.2.6",n1,402,changed));
    assert(!receive(a,Packet(102000),403));
    assert(receive(b,Packet(1),404));
    assert(lease.Renew(n2,500)&&lease.LeftMs(500)==6000);
    assert(!lease.Allows(b,6500)&&lease.Expire(6500));
    pose={}; assert(pose.Phase(6500)==ImuPhase::Missing);
    assert(!lease.Renew(n2,6501)&&!lease.Bind("192.0.2.7",n2,6501,changed));
    assert(lease.Bind("192.0.2.6",n3,6600,changed)&&changed);
    assert(lease.Unbind(n3,6601)&&!lease.Allows(a,6601));
}
void ImuLeaseMutationClockBounds() {
    using namespace vrfusion;
    const std::string first(32,'a'),second(32,'b'),epoch(32,'1');
    ImuSession lease;bool changed=false;
    assert(lease.Bind("192.0.2.6",first,100,changed,epoch)&&changed);
    assert(!lease.Renew(first,99));
    assert(lease.LeftMs(100)==ImuSession::kTtlMs);
    assert(lease.Renew(first,200));
    assert(!lease.Renew(first,199));
    assert(!lease.Bind("192.0.2.6",second,199,changed)&&!changed);
    assert(!lease.Unbind(first,199));
    assert(lease.LeftMs(200)==ImuSession::kTtlMs&&lease.Epoch()==epoch);
    // Expire is called on a current host tick under the authority mutex, not
    // on a previously received packet timestamp. Regression retires authority.
    assert(lease.Expire(199)&&!lease.Bound());
    assert(!lease.Bind("192.0.2.6",first,200,changed));
    const auto maximum=(std::numeric_limits<uint64_t>::max)();
    assert(!lease.Bind("192.0.2.6",second,maximum-ImuSession::kTtlMs+1,changed));
    assert(lease.Bind("192.0.2.6",second,maximum-ImuSession::kTtlMs,changed));
    assert(!lease.Renew(second,maximum-ImuSession::kTtlMs+1));
    assert(lease.LeftMs(maximum-1)==1);
    assert(lease.Expire(maximum)&&!lease.Bound());
}
void ImuRouteEpochProof() {
    using namespace vrfusion;
    ImuSession lease;bool changed=false;
    const std::string n1(32,'a'),n2(32,'b'),n3(32,'c'),n4(32,'d'),n5(32,'e'),n6(32,'f');
    const std::string e1(32,'1'),e2(32,'2'),e3(32,'3'),request="0123456789abcdef";
    const auto suffix=[&](const std::string& epoch,uint64_t age=99999){return ";EPOCH="+epoch+";REQ="+request+";IMU_AGE="+std::to_string(age);};
    const std::string empty="IMU_SESSION:BOUND=0;IP=;LEFT_MS=0;ACCEPTED=0;REJECTED=0;CMD_REJECTED=0";
    assert(lease.FormatStatus(1)==empty&&lease.FormatStatus(1,request)==empty+suffix(""));
    assert(lease.Bind("192.0.2.6",n1,100,changed,e1)&&changed&&lease.Epoch()==e1);
    const std::string legacy="IMU_SESSION:BOUND=1;IP=192.0.2.6;LEFT_MS=6000;ACCEPTED=0;REJECTED=0;CMD_REJECTED=0";
    assert(lease.FormatStatus(100)==legacy&&lease.FormatStatus(100,request)==legacy+suffix(e1));
    assert(lease.FormatStatus(100,request).find(n1)==std::string::npos);
    assert(lease.FormatStatus(100,request,100)==legacy+suffix(e1,0));
    assert(lease.PacketAgeMs(2099,100)==1999&&lease.PacketAgeMs(2100,100)==2000);
    assert(lease.PacketAgeMs(100,101)==99999&&lease.PacketAgeMs(100,99)==99999);
    assert(lease.FormatStatus(100,request,99)==legacy+suffix(e1));
    assert(lease.Bind("192.0.2.6",n1,200,changed,e2)&&!changed&&lease.Epoch()==e1);
    assert(lease.Renew(n1,300)&&lease.Epoch()==e1&&lease.LeftMs(300)==6000);
    assert(lease.Bind("192.0.2.6",n2,400,changed,e2)&&changed&&lease.Epoch()==e2); // same IP, new route
    assert(!lease.Renew(n1,401)&&lease.Epoch()==e2);
    assert(lease.PacketAgeMs(401,300)==99999&&lease.PacketAgeMs(401,0)==99999);
    assert(lease.PacketAgeMs(401,400)==1);
    assert(lease.PacketAgeMs(6400,6399)==99999);
    assert(lease.FormatStatus(6400,request).find(suffix(""))!=std::string::npos);
    assert(lease.Expire(6400)&&lease.Epoch().empty()&&!lease.Bound());
    assert(!lease.Bind("192.0.2.6",n2,6401,changed,e3)&&lease.Epoch().empty());
    assert(lease.Bind("192.0.2.6",n3,6500,changed,e1)&&changed&&lease.Bound()&&lease.LeftMs(6500)==6000&&lease.Epoch().empty()); // retired epoch collision
    assert(lease.Renew(n3,6600)&&lease.Epoch().empty());
    assert(lease.Bind("192.0.2.6",n4,6700,changed,n4)&&changed&&lease.Epoch().empty()); // raw nonce cannot be emitted
    assert(lease.Bind("192.0.2.6",n5,6800,changed,{})&&changed&&lease.Epoch().empty()); // RNG unavailable
    assert(lease.Bind("192.0.2.6",n6,6900,changed,e3)&&changed&&lease.Epoch()==e3);
    assert(lease.Unbind(n6,6901)&&lease.Epoch().empty()&&lease.FormatStatus(6901,request)==empty+suffix(""));
    assert(lease.FormatStatus(6901,request,6900)==empty+suffix(""));
    ImuSession longLease;
    assert(longLease.Bind("192.0.2.6",n1,100,changed,e1));
    // Keep a valid lease across an old packet; this cannot masquerade as fresh.
    for(uint64_t now=5100;now<=100100;now+=5000)assert(longLease.Renew(n1,now));
    assert(longLease.PacketAgeMs(100098,100)==99998&&longLease.PacketAgeMs(100099,100)==99999&&longLease.PacketAgeMs(100100,100)==99999);
    assert(!lease.Bind("192.0.2.6",n6,6902,changed,e3));
    for(auto invalid:{std::string("0000000000000000"),std::string("ABCDEF0123456789"),request+"0",request+" ",request+std::string("\0",1)})
        assert(!ValidImuProofRequest(invalid)&&lease.FormatStatus(7000,invalid)=="ERROR:invalid-imu-session");
}
}

int main() {
    SelectedSessionLease();ImuLeaseMutationClockBounds();ImuRouteEpochProof();
    DisplayAxes();
    JavaGolden();
    FreshnessAndOrdering();
    RejectWithoutRefreshing();
    GyroOutlierDoesNotPredict();
    RestartAndPeerChanges();
    BoundedRedundantCopies();
}
