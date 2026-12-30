#pragma once
#include "../../driver_vrfusion/src/stereo_layout.h"
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <optional>
#include <limits>

// H2 candidate only: geometry/area-filter reference, NOT a GPU implementation,
// sender option, capability advertisement, or live authorization. Current
// 2160x1080 encoder and producer remain untouched. Future trusted coordinator
// must provide exact negotiated peer evidence and retain existing ownership.
namespace vrfusion_native::downscale {
constexpr unsigned kSourceEye=vrfusion::kEyeWidth;
constexpr unsigned kSourceWidth=vrfusion::kStereoWidth;
constexpr unsigned kSourceHeight=vrfusion::kStereoHeight;
constexpr unsigned kSourceFormat=28; // DXGI_FORMAT_R8G8B8A8_UNORM, V2 protocol
static_assert(kSourceWidth==2*kSourceEye&&kSourceHeight==kSourceEye);
enum class Codec { H264Sdr, HevcSdr, Main10, Hdr10, Hlg, Hdr10Plus, DolbyP81 };
enum class Disposition { Bypass, Rejected, PrivateSdrScale };
struct Source {
    uint64_t generation=0;
    unsigned width=0,height=0,format=0,mips=0,arraySize=0,samples=0;
};
struct PeerGeometry {
    // A trusted session-bound exact ACK would be required. No such wire
    // contract currently exists; current runtime must not instantiate it.
    uint64_t generation=0,sessionRevision=0;
    Codec codec=Codec::Main10;
    unsigned width=0,height=0;
    double fps=0;
    bool exactCurrentAck=false;
};
struct Request {
    bool explicitOptIn=false;
    uint64_t sessionRevision=0; // local nonsecret coordinator revision
    Codec codec=Codec::Main10;
    unsigned outputEye=0;
    double fps=0;
};
struct Plan {
    Disposition disposition=Disposition::Rejected;
    uint64_t generation=0,sessionRevision=0;
    unsigned eye=0;
    unsigned Width()const noexcept{return eye*2;}
    unsigned Height()const noexcept{return eye;}
    bool ValidEye()const noexcept{return eye>=kSourceEye/2&&eye<kSourceEye&&(eye&1)==0;}
    bool MatchesSource(const Source& s)const noexcept {
        return disposition==Disposition::PrivateSdrScale&&ValidEye()&&generation!=0&&sessionRevision!=0&&generation==s.generation&&
              s.width==kSourceWidth&&s.height==kSourceHeight&&s.format==kSourceFormat&&
              s.mips==1&&s.arraySize==1&&s.samples==1;
    }
};
inline Plan MakePlan(const Request& r,const Source& s,const PeerGeometry& peer) noexcept {
    // OFF has no new validation or conversion path; existing consumer owns
    // its original descriptor checks and byte-exact direct SDR behavior.
    if(!r.explicitOptIn)return {Disposition::Bypass,0,0,kSourceEye};
    const Plan p{Disposition::PrivateSdrScale,s.generation,r.sessionRevision,r.outputEye};
    // Initial bounded area-filter design supports every even half-to-full
    // size, not a resolution whitelist. >2:1 reduction needs a larger/fused
    // filter verified separately. Full size should use the existing path.
    if((r.codec!=Codec::H264Sdr&&r.codec!=Codec::HevcSdr)||
       !p.MatchesSource(s)||!std::isfinite(r.fps)||r.fps<1||r.fps>120||
       !peer.exactCurrentAck||peer.generation!=s.generation||peer.sessionRevision!=r.sessionRevision||
       peer.codec!=r.codec||peer.width!=p.Width()||peer.height!=p.Height()||
       !std::isfinite(peer.fps)||peer.fps!=r.fps)return {};
    return p;
}
// This check is only an additional future adapter invariant, not a way to
// obtain/verify ownership: existing consumer guard(), keyed AcquireSync(1),
// slot metadata read and timestamp/age validation still must succeed. It
// does not mutate any epoch, reference lifetime, key or encoder state.
struct FrameEvidence {
    uint64_t sessionRevision=0,epoch=0,currentEpoch=0,seq=0,lastSeq=0;
    bool exactCurrentOwner=false,keyHeld=false;
};
inline bool MatchesFrame(const Plan& p,const Source& s,const FrameEvidence& f) noexcept {
    return p.MatchesSource(s)&&p.sessionRevision==f.sessionRevision&&f.exactCurrentOwner&&
        f.keyHeld&&f.epoch!=0&&f.epoch==f.currentEpoch&&
        f.epoch<=static_cast<uint64_t>((std::numeric_limits<int64_t>::max)())&&
        f.seq>f.lastSeq&&f.seq<=static_cast<uint64_t>((std::numeric_limits<int64_t>::max)());
}

// One axis of an output pixel footprint, in eye-local coordinates. Weights
// are exact integer overlap numerators with denominator kSourceEye. A <=2:1
// downscale touches at most 3 source pixels per axis. The bounding interval
// excludes the neighboring eye even for fractional scale or edge pixels.
struct Tap {unsigned index=0,weight=0;};
struct Footprint {std::array<Tap,3> taps{};unsigned count=0;};
inline std::optional<Footprint> Area(unsigned outputEye,unsigned outputPixel) noexcept {
    if(outputEye<kSourceEye/2||outputEye>kSourceEye||(outputEye&1)||outputPixel>=outputEye)
        return std::nullopt;
    const unsigned begin=outputPixel*kSourceEye;
    const unsigned end=(outputPixel+1)*kSourceEye;
    const unsigned first=begin/outputEye,last=(end-1)/outputEye;
    Footprint f;
    for(unsigned i=first;i<=last;++i) {
        if(i>=kSourceEye||f.count==f.taps.size())return std::nullopt;
        const unsigned overlap=(std::min)(end,(i+1)*outputEye)-(std::max)(begin,i*outputEye);
        if(!overlap)return std::nullopt;
        f.taps[f.count++]={i,overlap};
    }
    return f;
}
using Pixel=std::array<uint8_t,4>;
inline double Linear(double v) noexcept {return v<=.04045?v/12.92:std::pow((v+.055)/1.055,2.4);}
inline double Srgb(double v) noexcept {return v<=.0031308?v*12.92:1.055*std::pow(v,1./2.4)-.055;}
inline uint8_t Quantize(double v) noexcept {
    return static_cast<uint8_t>(std::lround((std::max)(0.,(std::min)(1.,v))*255.));
}
// CPU reference of the intended GPU kernel, for SYNTHETIC testing only.
// Read is an eye-safe pixel callback; no image files or GPU/stream access.
// SRGB RGB averaged in linear light; alpha averaged independently (NVENC
// ABGR ignores alpha, no alpha compositing). Never use for HDR/DV/P010.
template<class Read>
std::optional<Pixel> ReferencePixel(const Plan& p,unsigned x,unsigned y,Read&& read) {
    if(p.disposition!=Disposition::PrivateSdrScale||!p.generation||!p.sessionRevision||
       !p.ValidEye()||x>=p.Width()||y>=p.Height()) return std::nullopt;
    const unsigned whichEye=x/p.eye;
    const auto fx=Area(p.eye,x%p.eye),fy=Area(p.eye,y);
    if(!fx||!fy)return std::nullopt;
    std::array<double,4> sum{};
    for(unsigned j=0;j<fy->count;++j)for(unsigned i=0;i<fx->count;++i) {
        const auto tx=fx->taps[i],ty=fy->taps[j];
        const Pixel px=read(whichEye*kSourceEye+tx.index,ty.index);
        const double weight=static_cast<double>(tx.weight)*ty.weight/
            (static_cast<double>(kSourceEye)*kSourceEye);
        for(unsigned c=0;c<3;++c)sum[c]+=Linear(px[c]/255.)*weight;
        sum[3]+=px[3]/255.*weight;
    }
    return Pixel{Quantize(Srgb(sum[0])),Quantize(Srgb(sum[1])),Quantize(Srgb(sum[2])),Quantize(sum[3])};
}
}
