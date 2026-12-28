// Deterministic, in-memory VRA1 wire properties. No sockets or audio endpoints.
#include "../tools/pc_audio/audio_protocol.h"
#include <array>
#include <cstdlib>
#include <iostream>

namespace {
using vraudio::Bytes;
using RawHeader = std::array<std::uint8_t, 12>;
constexpr std::uint32_t kSeed = 0x4d355a31u;
std::uint32_t rng = kSeed;
std::uint64_t cases = 0;
#define CHECK(x) do { if(!(x)) { std::cerr << "seed=" << kSeed << " case=" << cases << " line=" << __LINE__ << ": " #x "\n"; std::abort(); } } while(false)

std::uint32_t Random() {
    rng ^= rng << 13; rng ^= rng >> 17; rng ^= rng << 5;
    return rng;
}

RawHeader Header(unsigned kind, unsigned channels, unsigned frames, std::uint32_t seq) {
    return {'V','R','A','1',std::uint8_t(kind),std::uint8_t(channels),
        std::uint8_t(frames),std::uint8_t(frames>>8),std::uint8_t(seq),std::uint8_t(seq>>8),
        std::uint8_t(seq>>16),std::uint8_t(seq>>24)};
}

// Independent specification on raw wire fields, not production valid()/encode().
bool Allowed(unsigned kind, unsigned channels, unsigned frames, std::uint32_t seq) {
    switch(kind) {
    case 1: return channels == 2 && frames >= 1 && frames <= 480;
    case 2: return (channels == 1 || channels == 2) && frames >= 1 && frames <= 480;
    case 3: return channels == 0 && frames == 0 && seq <= 3;
    case 4: return frames == 0 && ((seq <= 1 && channels == 0) ||
                                  ((seq == 2 || seq == 3) && (channels == 1 || channels == 2)));
    default: return false;
    }
}

Bytes Wire(unsigned kind, unsigned channels, unsigned frames, std::uint32_t seq) {
    const auto h = Header(kind,channels,frames,seq);
    Bytes bytes(h.begin(),h.end());
    CHECK(Allowed(kind,channels,frames,seq));
    for(unsigned i=0;i<frames*channels*2;++i) bytes.push_back(std::uint8_t(Random()));
    return bytes;
}

struct Observation {
    unsigned count=0;
    unsigned status=0;
    std::vector<Bytes> packets;
    void operator()(vraudio::Header h, const std::uint8_t* payload, std::size_t n) {
        ++count;
        CHECK(n <= 1920);
        const auto raw=Header(static_cast<unsigned>(h.kind),h.channels,h.frames,h.seq);
        Bytes packet(raw.begin(),raw.end());
        packet.insert(packet.end(),payload,payload+n);
        packets.push_back(std::move(packet));
        // Synthetic status mirror only; never opens or enables an audio device.
        if(h.kind == vraudio::Kind::Status) status=h.seq;
    }
};

void HeaderMatrix() {
    const unsigned channels[]={0,1,2,3,255};
    const unsigned lengths[]={0,1,255,256,479,480,481,65535};
    const std::uint32_t seqs[]={0,1,2,3,4,0x01000000u,0xffffffffu};
    for(unsigned kind=0;kind<=255;++kind) for(unsigned ch:channels)
        for(unsigned frames:lengths) for(auto seq:seqs) {
            ++cases;
            const auto header=Header(kind,ch,frames,seq);
            vraudio::Decoder decoder;
            Observation observed;
            bool rejected=false;
            try {
                const auto split=static_cast<std::size_t>(Random()%12);
                decoder.feed(header.data(),split,observed);
                CHECK(observed.count==0);
                decoder.feed(header.data()+split,header.size()-split,observed);
            } catch(const std::runtime_error&) { rejected=true; }
            const bool valid=Allowed(kind,ch,frames,seq);
            CHECK(rejected==!valid);
            if(!valid) {
                CHECK(observed.count==0 && observed.status==0);
                // Decoder is abandoned after exception, as in production bridge.
                continue;
            }
            if(frames!=0) {
                CHECK(observed.count==0 && decoder.incomplete());
                Bytes payload(frames*ch*2,0xa5);
                decoder.feed(payload.data(),payload.size(),observed);
            }
            CHECK(observed.count==1 && !decoder.incomplete());
            CHECK(observed.packets[0].size()==12+frames*ch*2);
            CHECK(std::equal(header.begin(),header.end(),observed.packets[0].begin()));
            CHECK(std::all_of(observed.packets[0].begin()+12,observed.packets[0].end(),
                              [](std::uint8_t b){return b==0xa5;}));
        }
}

void AllTruncations() {
    const auto wire=Wire(2,2,480,0x01020304u);
    for(std::size_t n=0;n<wire.size();++n) {
        ++cases;
        vraudio::Decoder decoder;
        Observation observed;
        decoder.feed(wire.data(),n,observed);
        CHECK(observed.count==0 && observed.status==0);
        CHECK(decoder.incomplete()==(n!=0));
        decoder.feed(wire.data()+n,wire.size()-n,observed);
        CHECK(observed.count==1 && observed.packets[0]==wire && !decoder.incomplete());
    }
}

void Partitions() {
    const std::vector<Bytes> expected={
        Wire(4,0,0,0),Wire(1,2,1,0xffffffffu),Wire(2,1,480,0x01020304u),
        Wire(3,0,0,3),Wire(4,2,0,3),Wire(2,2,480,0),Wire(4,0,0,1)};
    Bytes stream;
    for(const auto& p:expected) stream.insert(stream.end(),p.begin(),p.end());
    for(unsigned iteration=0;iteration<256;++iteration) {
        ++cases;
        vraudio::Decoder decoder;
        Observation observed;
        std::size_t at=0;
        while(at<stream.size()) {
            const auto n=(std::min)(stream.size()-at,
                iteration==0 ? stream.size() : iteration==1 ? std::size_t(1) : std::size_t(1+Random()%2048));
            // An empty fragment may not dispatch a callback or change partial state.
            const auto count=observed.count;
            const auto partial=decoder.incomplete();
            decoder.feed(stream.data()+at,0,observed);
            CHECK(observed.count==count && decoder.incomplete()==partial);
            decoder.feed(stream.data()+at,n,observed);
            at+=n;
        }
        CHECK(observed.packets==expected && observed.count==expected.size());
        CHECK(observed.status==1 && !decoder.incomplete());
    }
}

void MalformedSuffix() {
    const auto prefix=Wire(4,0,0,1); // committed status, mic remains off
    const auto suffix=Wire(4,2,0,3); // would turn synthetic mic status on
    std::vector<RawHeader> malformed{
        Header(255,0,0,0),Header(2,2,65535,0),Header(4,0,0,3),
        Header(4,2,0,0),Header(4,2,0,0x03000000u),Header(3,0,256,0)};
    // Exercise every wrong magic byte, independent of production encoder.
    for(std::size_t i=0;i<4;++i) {
        auto wrong=Header(4,2,0,3); wrong[i]^=0xff; malformed.push_back(wrong);
    }
    for(const auto& bad:malformed) {
        Bytes stream=prefix;
        stream.insert(stream.end(),bad.begin(),bad.end());
        stream.insert(stream.end(),suffix.begin(),suffix.end());
        for(std::size_t split=0;split<=stream.size();++split) {
            ++cases;
            vraudio::Decoder decoder;
            Observation observed;
            bool rejected=false;
            try {
                decoder.feed(stream.data(),split,observed);
                decoder.feed(stream.data()+split,stream.size()-split,observed);
            } catch(const std::runtime_error&) { rejected=true; }
            CHECK(rejected && observed.count==1 && observed.status==1);
            CHECK(observed.packets[0]==prefix);
        }
    }
}
}
int main() {
    HeaderMatrix();
    AllTruncations();
    Partitions();
    MalformedSuffix();
    std::cout << "VRA1_PARSER_PROPERTIES_PASS seed=" << kSeed << " cases=" << cases << "\n";
}
