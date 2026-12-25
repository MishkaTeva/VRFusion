#pragma once
#include <cstddef>
#include <cstdint>

namespace vraudio_virtual {

// Proposed local Windows control ABI for the future *signed* audio adapter.
// This does not create an endpoint and is not installed or called by the
// current bridge. Kept independent of Windows/WDK headers for pure fixtures.
inline constexpr wchar_t kControlInterfaceGuid[]=L"{0F178303-5E50-4CA9-BADD-5C7184E2F59D}";
constexpr std::uint16_t kVersion=1;
constexpr std::uint32_t kSampleRate=48000;
constexpr std::uint16_t kMaxFrames=480; // 10 ms, mono PCM16
constexpr std::size_t kPacketHeaderBytes=20;
constexpr std::size_t kMaxPacketBytes=kPacketHeaderBytes+std::size_t(kMaxFrames)*2;
constexpr std::size_t kRingFrames=4*std::size_t(kMaxFrames); // <=40 ms

// CTL_CODE(FILE_DEVICE_UNKNOWN, function, METHOD_BUFFERED, access).
// Restrict the future device interface to its service identity; access bits
// alone do NOT grant sufficient security to a general audio endpoint handle.
constexpr std::uint32_t BufferedControlCode(std::uint32_t function,std::uint32_t access){
    return (0x22u<<16)|(access<<14)|(function<<2);
}
constexpr std::uint32_t kIoctlQuery=BufferedControlCode(0x800,1); // FILE_READ_ACCESS
constexpr std::uint32_t kIoctlWriteMic=BufferedControlCode(0x801,2); // FILE_WRITE_ACCESS
constexpr std::uint32_t kIoctlFlushMic=BufferedControlCode(0x802,2);

constexpr std::uint16_t Read16(const std::uint8_t* p) {
    return std::uint16_t(std::uint16_t(p[0])|(std::uint16_t(p[1])<<8));
}
constexpr std::uint32_t Read32(const std::uint8_t* p) {
    return std::uint32_t(p[0])|(std::uint32_t(p[1])<<8)|(std::uint32_t(p[2])<<16)|(std::uint32_t(p[3])<<24);
}
inline void Write16(std::uint8_t* p,std::uint16_t v){p[0]=static_cast<std::uint8_t>(v);p[1]=static_cast<std::uint8_t>(v>>8);}
inline void Write32(std::uint8_t* p,std::uint32_t v){for(unsigned n=0;n<4;++n)p[n]=static_cast<std::uint8_t>(v>>(n*8));}

struct MicBlock {std::uint32_t sequence=0;std::uint16_t frames=0;const std::uint8_t* pcm=nullptr;};

// Exact input size, fixed header fields, no pointers supplied by clients,
// no user-controlled allocation sizes, and checked maximum block length.
inline bool ParseMicBlock(const std::uint8_t* bytes,std::size_t size,MicBlock& out) {
    out={};
    if(!bytes||size<kPacketHeaderBytes||size>kMaxPacketBytes||
        bytes[0]!='V'||bytes[1]!='R'||bytes[2]!='M'||bytes[3]!='1'||
        Read16(bytes+4)!=kVersion||Read16(bytes+6)!=kPacketHeaderBytes||
        bytes[14]!=1||bytes[15]!=0||Read32(bytes+16)!=kSampleRate)return false;
    const auto frames=Read16(bytes+12);
    if(frames==0||frames>kMaxFrames||size!=kPacketHeaderBytes+std::size_t(frames)*2)return false;
    out={Read32(bytes+8),frames,bytes+kPacketHeaderBytes};return true;
}

inline std::size_t EncodeMicBlock(std::uint8_t* output,std::size_t capacity,
                                 std::uint32_t sequence,const std::int16_t* pcm,std::uint16_t frames) {
    const auto size=kPacketHeaderBytes+std::size_t(frames)*2;
    if(!output||!pcm||frames==0||frames>kMaxFrames||capacity<size)return 0;
    output[0]='V';output[1]='R';output[2]='M';output[3]='1';
    Write16(output+4,kVersion);Write16(output+6,static_cast<std::uint16_t>(kPacketHeaderBytes));
    Write32(output+8,sequence);Write16(output+12,frames);output[14]=1;output[15]=0;Write32(output+16,kSampleRate);
    for(std::size_t i=0;i<frames;++i)Write16(output+kPacketHeaderBytes+i*2,static_cast<std::uint16_t>(pcm[i]));
    return size;
}

// 48 kHz mono capture injection model. No allocation, blocking, pointers
// retained from an IOCTL, or exceptions. The future driver must hold the same
// bounded nonpageable synchronization primitive for every call and own one
// writer/lease; this class deliberately does NOT implement a kernel lock.
class MicRing {
public:
    void Reset(){head_=used_=0;expectedSequence_=0;dropped_=underrun_=0;for(auto& sample:storage_)sample=0;}
    bool Push(const MicBlock& block) {
        if(!block.pcm||block.frames==0||block.frames>kMaxFrames||block.sequence!=expectedSequence_)return false;
        if(used_+block.frames>kRingFrames) {
            const auto overflow=used_+block.frames-kRingFrames;
            head_=(head_+overflow)%kRingFrames;used_-=overflow;dropped_+=overflow;
        }
        for(std::size_t i=0;i<block.frames;++i) {
            const std::uint16_t raw=Read16(block.pcm+i*2);
            // Avoid implementation-defined unsigned-to-signed overflow.
            storage_[(head_+used_)%kRingFrames]=static_cast<std::int16_t>(raw<32768u?std::int32_t(raw):std::int32_t(raw)-65536);
            ++used_;
        }
        ++expectedSequence_;return true;
    }
    // At most one 10 ms block per call. Underflow is zero-filled, never old
    // audio; return count is actual consumed frames (not including silence).
    std::size_t Read(std::int16_t* output,std::size_t frames) {
        if(!output||frames>kMaxFrames)return 0;
        const auto actual=frames<used_?frames:used_;
        for(std::size_t i=0;i<actual;++i){output[i]=storage_[head_];storage_[head_]=0;head_=(head_+1)%kRingFrames;}
        for(std::size_t i=actual;i<frames;++i)output[i]=0;
        used_-=actual;underrun_+=frames-actual;return actual;
    }
    std::size_t Used() const{return used_;}
    std::uint64_t DroppedFrames() const{return dropped_;}
    std::uint64_t UnderrunFrames() const{return underrun_;}
private:
    std::int16_t storage_[kRingFrames]{};
    std::size_t head_=0,used_=0;
    std::uint32_t expectedSequence_=0;
    std::uint64_t dropped_=0,underrun_=0;
};

} // namespace vraudio_virtual
