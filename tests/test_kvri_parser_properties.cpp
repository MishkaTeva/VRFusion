// Deterministic KVRI v1 corruption, normalization and state properties.
// Pure memory only; no UDP sockets, IMU devices or real peer identities.
#include "../driver_vrfusion/src/hmd_imu.h"
#include <algorithm>
#include <array>
#include <cstdlib>
#include <iostream>
#include <limits>

namespace {
using Wire=std::array<std::uint8_t,64>;
using vrfusion::ImuSample;
using vrfusion::HmdImuStream;
constexpr std::uint32_t kSeed=0x4d354b31u;
std::uint32_t rng=kSeed;
std::uint64_t cases=0;
#define CHECK(x) do { if(!(x)) { std::cerr << "seed=" << kSeed << " case=" << cases << " line=" << __LINE__ << ": " #x "\n"; std::abort(); } } while(false)

std::uint32_t Random() {
    rng^=rng<<13; rng^=rng>>17; rng^=rng<<5;
    return rng;
}
void Put32(Wire& w,std::size_t offset,std::uint32_t value) {
    for(unsigned b=0;b<4;++b) w[offset+b]=std::uint8_t(value>>(8*b));
}
void PutFloat(Wire& w,std::size_t offset,float value) {
    std::uint32_t bits=0; std::memcpy(&bits,&value,sizeof(bits)); Put32(w,offset,bits);
}
// Independent linear expression for the wire's rotate-XOR check, with
// explicit zero-rotation handling. This is corruption detection, not auth.
void Seal(Wire& w) {
    std::uint32_t check=0;
    for(unsigned i=0;i<60;++i) {
        const unsigned r=(60-i)%32;
        const std::uint32_t v=w[i];
        check^=r==0 ? v : ((v<<r)|(v>>(32-r)));
    }
    Put32(w,60,check);
}
Wire Packet(std::uint64_t stamp,std::uint16_t flags,
            const std::array<float,11>& values) {
    Wire w{};
    w[0]='K';w[1]='V';w[2]='R';w[3]='I';w[4]=1;
    w[6]=std::uint8_t(flags);w[7]=std::uint8_t(flags>>8);
    Put32(w,8,std::uint32_t(stamp));Put32(w,12,std::uint32_t(stamp>>32));
    for(std::size_t i=0;i<values.size();++i)PutFloat(w,16+4*i,values[i]);
    Seal(w);return w;
}
constexpr std::array<float,11> kDefault{1,0,0,0,1,-2,3,4,5,6,30};
constexpr ImuSample kSentinel{0x123456789abcdef0ull,0x55aa, .25f,.5f,-.5f,.75f,17,-23,91};
bool Same(const ImuSample& a,const ImuSample& b) {
    return a.stampUs==b.stampUs && a.flags==b.flags && a.qw==b.qw &&
        a.qx==b.qx && a.qy==b.qy && a.qz==b.qz && a.gx==b.gx && a.gy==b.gy && a.gz==b.gz;
}
bool Receive(vrfusion::HmdImuStream& stream,const Wire& w,std::uint64_t peer,std::uint64_t now) {
    return stream.Receive(w.data(),static_cast<int>(w.size()),peer,now);
}
void CheckAccepted(const Wire& w,std::uint64_t stamp,std::uint16_t flags,
                   const std::array<float,11>& values) {
    ImuSample out=kSentinel;
    CHECK(vrfusion::DecodeKvri(w.data(),static_cast<int>(w.size()),out));
    CHECK(out.stampUs==stamp && out.flags==flags);
    const double n=std::hypot(std::hypot(double(values[0]),double(values[1])),
                              std::hypot(double(values[2]),double(values[3])));
    const std::array<float,4> q{out.qw,out.qx,out.qy,out.qz};
    for(std::size_t i=0;i<4;++i)CHECK(std::abs(double(q[i])-double(values[i])/n)<1e-7);
    CHECK(std::abs(std::hypot(std::hypot(double(q[0]),double(q[1])),
                              std::hypot(double(q[2]),double(q[3])))-1.0)<1e-7);
    // Independent magnitude oracle: a finite outlier preserves pose/flags/time
    // but all three angular velocity components must be discarded together.
    const double rate=std::hypot(std::hypot(double(values[4]),double(values[5])),double(values[6]));
    if(rate<=100.0)
        CHECK(out.gx==values[4] && out.gy==values[5] && out.gz==values[6]);
    else
        CHECK(out.gx==0 && out.gy==0 && out.gz==0);
}
void Reject(const void* bytes,int n) {
    ImuSample out=kSentinel;
    CHECK(!vrfusion::DecodeKvri(bytes,n,out));
    CHECK(Same(out,kSentinel));
    // A corrupted packet cannot update the accepted pose or seed a restart.
    vrfusion::HmdImuStream stream;
    const auto base=Packet(20000,0,kDefault);
    CHECK(Receive(stream,base,1,100));
    const auto previous=stream.Last();
    CHECK(!stream.Receive(bytes,n,2,2100));
    CHECK(Same(stream.Last(),previous) && stream.Phase(2100)==vrfusion::ImuPhase::Stale);
    CHECK(!Receive(stream,Packet(1000,1,kDefault),2,2101));
    CHECK(Same(stream.Last(),previous) && stream.Phase(2101)==vrfusion::ImuPhase::Stale);
    CHECK(Receive(stream,Packet(2000,0,kDefault),2,2102));
    CHECK(stream.Last().stampUs==2000 && stream.Phase(2102)==vrfusion::ImuPhase::Live);
}
void SingleBitCorruption() {
    constexpr std::array<std::uint64_t,5> stamps{0,1,0xffffffffull,0x0102030405060708ull,0xffffffffffffffffull};
    constexpr std::array<std::uint16_t,5> flags{0,1,0x100,0x8000,0xffff};
    for(unsigned iteration=0;iteration<20;++iteration) {
        auto values=kDefault;
        // Exact representable components ensure norm in accepted range:
        // q.w fixed at 1, each other component within +/-0.5.
        for(std::size_t i=1;i<4;++i)values[i]=float(int(Random()%33)-16)/32;
        for(std::size_t i=4;i<values.size();++i)values[i]=float(int(Random()%2001)-1000)/8;
        const auto stamp=stamps[iteration%stamps.size()];
        const auto flag=flags[(iteration/flags.size()+iteration)%flags.size()];
        const auto clean=Packet(stamp,flag,values);
        ++cases;CheckAccepted(clean,stamp,flag,values);
        for(std::size_t i=0;i<clean.size();++i)for(unsigned bit=0;bit<8;++bit) {
            ++cases;
            auto bad=clean;bad[i]^=std::uint8_t(1u<<bit);
            Reject(bad.data(),static_cast<int>(bad.size()));
        }
    }
}
void SizeAndVersion() {
    const auto packet=Packet(0x0102030405060708ull,0x8001,kDefault);
    std::array<std::uint8_t,80> expanded{};
    std::copy(packet.begin(),packet.end(),expanded.begin());
    for(int n=-1;n<=static_cast<int>(expanded.size());++n) {
        if(n==static_cast<int>(packet.size()))continue;
        ++cases;Reject(expanded.data(),n);
    }
    ++cases;Reject(nullptr,64);
    for(unsigned offset=4;offset<=5;++offset)for(unsigned value=0;value<=255;++value) {
        if(value==(offset==4?1u:0u))continue;
        ++cases;
        auto bad=packet;bad[offset]=std::uint8_t(value);Seal(bad);
        Reject(bad.data(),static_cast<int>(bad.size()));
    }
}
// Real UDP receivers may dequeue several sensor packets at the same local
// millisecond. Use synthetic clocks/endpoints only. A packet's stamp is not
// a sequence ID, so these checks must not infer lost-packet counts or latency.
void BurstFreshnessAndRestartBoundaries() {
    constexpr std::uint64_t A=11,B=22,C=33;
    for (const std::uint64_t stepUs : {2500ull,5000ull}) {
        HmdImuStream stream;
        constexpr std::uint64_t base=10000000,arrival=100;
        ++cases;CHECK(Receive(stream,Packet(base,0,kDefault),A,arrival));
        for (std::uint64_t i=1;i<=16;++i) {
            // Every four packets in this fixture share one receipt timestamp.
            const auto now=arrival+((i-1)/4+1)*20;
            const auto stamp=base+i*stepUs;
            ++cases;CHECK(Receive(stream,Packet(stamp,0,kDefault),A,now));
            CHECK(stream.Last().stampUs==stamp&&stream.Phase(now)==vrfusion::ImuPhase::Live);
            auto old=Packet(stamp-stepUs,1,kDefault); // valid checksum, stale recenter
            auto duplicate=Packet(stamp,1,kDefault); // same timestamp, different payload
            ++cases;CHECK(!Receive(stream,old,A,now));
            ++cases;CHECK(!Receive(stream,duplicate,A,now));
            CHECK(stream.Last().stampUs==stamp&&stream.Last().flags==0);
        }
        constexpr std::uint64_t finalArrival=arrival+4*20;
        const auto finalStamp=base+16*stepUs;
        // Valid stale traffic must not extend gyro hold or the accepted age.
        for (const auto delta : {49ull,50ull,999ull,1999ull,2000ull}) {
            ++cases;CHECK(!Receive(stream,Packet(finalStamp,1,kDefault),A,finalArrival+delta));
            CHECK(stream.Last().stampUs==finalStamp&&stream.Last().flags==0);
            CHECK(stream.Phase(finalArrival+delta)==(delta<50?vrfusion::ImuPhase::Live:
                delta<2000?vrfusion::ImuPhase::Held:vrfusion::ImuPhase::Stale));
        }
    }
    {
        HmdImuStream stream;
        constexpr std::uint64_t old=120000000;
        ++cases;CHECK(Receive(stream,Packet(old,0,kDefault),A,100));
        // The pre-quiet probe must not seed a restart candidate.
        ++cases;CHECK(!Receive(stream,Packet(1000,1,kDefault),B,1099));
        ++cases;CHECK(!Receive(stream,Packet(2000,1,kDefault),B,1100));
        CHECK(stream.Last().stampUs==old&&stream.Last().flags==0);
        // A later old-owner advance establishes a new quiet fence. B must
        // earn that interval and a second advancing sample.
        ++cases;CHECK(Receive(stream,Packet(old+5000,0,kDefault),A,1101));
        ++cases;CHECK(!Receive(stream,Packet(3000,1,kDefault),B,2100));
        ++cases;CHECK(!Receive(stream,Packet(4000,1,kDefault),B,2101));
        // A different endpoint cannot confirm B, even with compatible stamps.
        ++cases;CHECK(!Receive(stream,Packet(5000,1,kDefault),C,2102));
        ++cases;CHECK(!Receive(stream,Packet(6000,1,kDefault),B,2103));
        // Repeating the candidate just before expiry does not refresh its
        // receipt; exactly 1s after the original receipt is too late.
        ++cases;CHECK(!Receive(stream,Packet(6000,1,kDefault),B,3102));
        ++cases;CHECK(!Receive(stream,Packet(7000,1,kDefault),B,3103));
        CHECK(stream.Last().stampUs==old+5000&&stream.Last().flags==0&&
            stream.Phase(3103)==vrfusion::ImuPhase::Stale);
        ++cases;CHECK(Receive(stream,Packet(8000,0,kDefault),B,4102)); // 999ms confirmation
        CHECK(stream.Last().stampUs==8000&&stream.Phase(4102)==vrfusion::ImuPhase::Live);
    }
    {
        HmdImuStream stream;
        constexpr auto max=std::numeric_limits<std::uint64_t>::max();
        // Exercising both clocks near UINT64_MAX catches overflow on delta
        // checks; a regressed clock is not silently treated as a wrap.
        ++cases;CHECK(Receive(stream,Packet(max-5000,0,kDefault),A,max-2001));
        ++cases;CHECK(Receive(stream,Packet(max,0,kDefault),A,max-2000));
        ++cases;CHECK(!Receive(stream,Packet(0,1,kDefault),A,max-1001));
        ++cases;CHECK(!Receive(stream,Packet(0,1,kDefault),A,max-1000));
        CHECK(stream.Last().stampUs==max&&stream.Last().flags==0);
        ++cases;CHECK(Receive(stream,Packet(2500,0,kDefault),A,max-999));
        CHECK(stream.Last().stampUs==2500);
        ++cases;CHECK(!Receive(stream,Packet(3000,1,kDefault),A,max-1000));
        CHECK(stream.Phase(max-1000)==vrfusion::ImuPhase::Stale&&stream.Last().flags==0);
        ++cases;CHECK(Receive(stream,Packet(5000,0,kDefault),A,max));
        CHECK(stream.Phase(max)==vrfusion::ImuPhase::Live);
    }
}
void GyroMagnitudeBoundaries() {
    const std::array<std::array<float,3>,8> rates{{
        {{100,0,0}},{{-100,0,0}},
        {{std::nextafter(100.0f,0.0f),0,0}},
        {{std::nextafter(100.0f,101.0f),0,0}},
        {{60,80,0}},{{60,80,1}},{{80,80,80}},
        {{std::numeric_limits<float>::max(),1,-2}}
    }};
    for(const auto& rate:rates){
        auto values=kDefault;
        std::copy(rate.begin(),rate.end(),values.begin()+4);
        ++cases;CheckAccepted(Packet(0x102030405ull,0x8001,values),0x102030405ull,0x8001,values);
    }
}
void QuaternionBoundariesAndNonfinite() {
    for(float scalar:{0.5f,2.0f,-0.5f,-2.0f,std::nextafter(0.5f,1.0f),
                      std::nextafter(2.0f,1.0f),std::nextafter(0.5f,0.0f),
                      std::nextafter(2.0f,3.0f),-std::nextafter(0.5f,0.0f),
                      -std::nextafter(2.0f,3.0f)}) {
        ++cases;
        auto values=kDefault;values[0]=scalar;
        const auto w=Packet(1,1,values);
        // Inclusive magnitude thresholds, isolated to one nonzero component.
        if(std::abs(scalar)>=0.5f&&std::abs(scalar)<=2.0f)CheckAccepted(w,1,1,values);
        else Reject(w.data(),static_cast<int>(w.size()));
    }
    // Raw binary32 negative Inf / quiet NaN / signaling NaN payloads, with
    // valid checksums. Every float on wire matters, even discarded telemetry.
    for(std::size_t offset=16;offset<60;offset+=4)
        for(std::uint32_t bits:{0xff800000u,0xffc00001u,0x7f800001u,0xff800001u}) {
            ++cases;
            auto w=Packet(1,1,kDefault);Put32(w,offset,bits);Seal(w);
            Reject(w.data(),static_cast<int>(w.size()));
        }
}
}
int main() {
    SingleBitCorruption();
    SizeAndVersion();
    QuaternionBoundariesAndNonfinite();
    GyroMagnitudeBoundaries();
    BurstFreshnessAndRestartBoundaries();
    std::cout << "KVRI_PARSER_PROPERTIES_PASS seed=" << kSeed << " cases=" << cases << "\n";
}
