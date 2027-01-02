#pragma once
#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstring>
#include <stdexcept>
#include <cstdint>
namespace vrfusion_native {
// Source publication and consumer QPC share one host monotonic clock.
// Compare integer ticks rather than mixing steady-clock and QPC deltas.
enum class FrameAge {Invalid,Fresh,Expired};
inline FrameAge ClassifySourceAge(int64_t published,int64_t now,int64_t frequency) noexcept {
    if(published<=0||now<published||frequency<=0)return FrameAge::Invalid;
    return now-published>frequency/10?FrameAge::Expired:FrameAge::Fresh;
}
struct SceneAgeDrops {
    uint64_t epoch=0,beforeEncode=0,beforeSend=0;
    void SetEpoch(uint64_t e) noexcept {if(e!=epoch){epoch=e;beforeEncode=beforeSend=0;}}
    void Note(uint64_t e,bool encoded) noexcept {
        if(!e||(e&1)||e!=epoch)return;
        auto& n=encoded?beforeSend:beforeEncode;if(n!=UINT64_MAX)++n;
    }
};
// Two output pictures (rather than a fixed 500 kbit minimum), with the
// existing half-second upper cap for unusually low requested frame rates.
inline uint32_t VbvBits(uint32_t bitsPerSecond,double fps) {
    if(bitsPerSecond<5000000||bitsPerSecond>150000000||!std::isfinite(fps)||fps<1||fps>120)
        throw std::invalid_argument("invalid CBR bitrate/fps");
    return static_cast<uint32_t>((std::min)(std::llround(2.0*bitsPerSecond/fps),
        static_cast<long long>(bitsPerSecond/2)));
}
// No encoder state may reference a discarded encoded picture at the next send.
struct EpochPolicy {
    uint64_t committedEpoch=0;
    bool forceNext=true;
    bool NeedsIdr(uint64_t epoch) const {return forceNext||committedEpoch!=epoch;}
    void DiscardEncoded(){forceNext=true;}
    void Commit(uint64_t epoch){committedEpoch=epoch;forceNext=false;}
};
// Annex B NAL boundaries must be checked before interpreting headers or RBSP.
inline size_t AnnexBStartCodeSize(const uint8_t* p,size_t n,size_t at) {
    if(at>n||n-at<3||p[at]||p[at+1])return 0;
    if(p[at+2]==1)return 3;
    if(n-at>=4&&p[at+2]==0&&p[at+3]==1)return 4;
    return 0;
}
inline size_t AnnexBNextStart(const uint8_t* p,size_t n,size_t from) {
    if(!p||from>=n)return n;
    size_t at=from;
    while(n-at>=3){
        // Most encoded payload bytes are nonzero. Let the CRT scan those
        // runs in bulk rather than checking each byte for a start code.
        // Check the next two bytes directly first to avoid repeated tiny
        // memchr calls on dense malformed input or short zero runs.
        if(p[at]!=0){
            if(p[at+1]==0)++at;
            else if(p[at+2]==0)at+=2;
            else {
                if(n-at==3)return n;
                const auto* zero=static_cast<const uint8_t*>(std::memchr(p+at+3,0,n-at-3));
                if(!zero)return n;
                at=static_cast<size_t>(zero-p);
            }
            if(n-at<3)return n;
        }
        if(p[at+1]!=0){at+=2;continue;}
        if(p[at+2]==1)return at; // exactly two zeros + one
        if(p[at+2]!=0){at+=3;continue;} // e.g. emulation-prevention byte
        // Three or more zeros: the earliest four-byte start code is at
        // the final three zeros before a 1. Earlier zeros remain padding.
        // A long zero run is visited only once, including at the end of AU.
        size_t end=at+3;
        while(end<n&&p[end]==0)++end;
        if(end==n)return n;
        if(p[end]==1)return end-3;
        at=end+1;
    }
    return n;
}
inline size_t AnnexBPayloadEnd(const uint8_t* p,size_t header,size_t end) {
    // Annex B permits trailing zero bytes; these cannot make an empty RBSP valid.
    while(end>header&&p[end-1]==0)--end;
    return end;
}
// Annex B HEVC access unit. Force-IDR boundary must include VPS/SPS/PPS + IDR.
inline bool ValidAu(const uint8_t* p,size_t n,bool requireIdr) {
    if(!p||n<5)return false;
    bool vps=false,sps=false,pps=false,idr=false,first=false,anyVcl=false,aud=false;
    unsigned terminal=0, pictureNalType=64;
    size_t i=0;
    if(!AnnexBStartCodeSize(p,n,0))return false;
    while(i<n){
        const size_t sc=AnnexBStartCodeSize(p,n,i);if(!sc)return false;
        const size_t h=i+sc,next=AnnexBNextStart(p,n,h);
        const size_t nalBytes=AnnexBPayloadEnd(p,h,next)-h;
        if(nalBytes<2)return false;
        if((p[h]&0x80)||(((p[h]&1)<<5)|(p[h+1]>>3))||!(p[h+1]&7))return false;
        const unsigned type=(p[h]>>1)&63;
        // HEVC EOS/EOB have empty RBSP (H.265 7.3.2.6/.7), after a picture only.
        if(terminal==37||(terminal==36&&type!=37))return false;
        if(type==36||type==37){
            if(!anyVcl||nalBytes!=2||(p[h+1]&7)!=1)return false;
            terminal=type;i=next;continue;
        }
        if(nalBytes<3)return false;
        // Match the receiver's AU boundaries. Prefix SEI (39) starts a new
        // picture after VCL, while suffix SEI (40) stays with this one.
        if(anyVcl&&((type>=32&&type<=35)||type==39))return false;
        if(type==35){if(aud)return false;aud=true;}
        if(type==32)vps=true;else if(type==33)sps=true;else if(type==34)pps=true;
        if((type>=10&&type<=15)||(type>=22&&type<=31))return false; // reserved VCL, not a decodable picture
        if(type<=31){const bool isFirst=(p[h+2]&0x80)!=0;
            // H.265 v7 (11/2019), p. 67: a single-layer access
            // unit has one coded slice NAL type. Different VCL types
            // cannot be treated as extra slices of the same picture.
            if(anyVcl&&pictureNalType!=type)return false;
            pictureNalType=type;
            if(!anyVcl&&(!isFirst||(requireIdr&&!(vps&&sps&&pps))))return false;
            if(isFirst&&first)return false;
            if(isFirst)first=true;
            anyVcl=true;
            if(type==19||type==20)idr=true;else if(requireIdr)return false;
        }
        i=next;
    }
    return first&&(!requireIdr||(vps&&sps&&pps&&idr));
}
// H264/AVC Annex B single-picture access unit. NVENC uses ordinary type 1/5
// slices (no data partitioning). first_mb_in_slice==0 is Exp-Golomb code '1',
// so its first RBSP bit identifies the first slice without a full decoder.
inline bool ValidH264Au(const uint8_t* p,size_t n,bool requireIdr) {
    if(!p||n<5)return false;
    bool sps=false,pps=false,idr=false,first=false,anyVcl=false,aud=false;
    bool pictureReference=false;
    unsigned terminal=0;
    size_t i=0;
    if(!AnnexBStartCodeSize(p,n,0))return false;
    while(i<n){
        const size_t sc=AnnexBStartCodeSize(p,n,i);if(!sc)return false;
        const size_t h=i+sc,next=AnnexBNextStart(p,n,h);
        const size_t nalBytes=AnnexBPayloadEnd(p,h,next)-h;
        if(nalBytes<1)return false;
        if(p[h]&0x80)return false;
        const unsigned type=p[h]&31;
        // H.264 end-of-sequence/end-of-stream also have empty RBSP, with
        // nal_ref_idc=0. Filler may follow end-of-sequence, never end-of-stream.
        if(terminal==11||(terminal==10&&type!=11&&type!=12))return false;
        if(type==10||type==11){
            if(!anyVcl||nalBytes!=1||(p[h]&0x60))return false;
            terminal=type;i=next;continue;
        }
        if(nalBytes<2)return false;
        if(type==0||type>12||type==2||type==3||type==4)return false; // no reserved/partitioned/multilayer NALs
        // A second AUD or a post-slice SEI/SPS/PPS/AUD crosses an AU boundary.
        if(anyVcl&&type>=6&&type<=9)return false;
        if(type==9){if(aud)return false;aud=true;}
        if(type==7)sps=true;else if(type==8)pps=true;
        if(type==1||type==5){const bool isFirst=(p[h+1]&0x80)!=0;
            const bool isIdr=type==5;
            // In one AVC picture, IDR and non-IDR VCL cannot be mixed;
            // an IDR slice must also have a nonzero nal_ref_idc (H.264 7.4.1).
            const bool isReference=(p[h]&0x60)!=0;
            // A zero/nonzero nal_ref_idc transition also denotes a different
            // picture; priority changes between nonzero values are allowed.
            if((isIdr&&!isReference)||(anyVcl&&(idr!=isIdr||pictureReference!=isReference)))return false;
            pictureReference=isReference;
            if(!anyVcl&&(!isFirst||(requireIdr&&!(sps&&pps))))return false;
            if(isFirst&&first)return false;
            if(isFirst)first=true;
            anyVcl=true;
            if(type==5)idr=true;else if(requireIdr)return false;
        }
        i=next;
    }
    return first&&(!requireIdr||(sps&&pps&&idr));
}

}
