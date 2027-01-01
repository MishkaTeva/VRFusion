#pragma once
#include <cstddef>
#include <cstdint>
#include <optional>

namespace vrfusion::audio_format_metadata {
// This is a declared shared-mode endpoint format, never hardware channel
// count, audio samples, an accepted IAudioClient format, or capture proof.
enum class Encoding { Pcm,Float };
struct Format {
    uint32_t rate=0;uint16_t channels=0,bits=0,validBits=0;Encoding encoding=Encoding::Pcm;
    bool operator==(const Format& b)const{return rate==b.rate&&channels==b.channels&&bits==b.bits&&validBits==b.validBits&&encoding==b.encoding;}
};
inline bool Valid(const Format& f){
    if(f.channels<1||f.channels>32||f.rate<8000||f.rate>384000||!f.validBits||f.validBits>f.bits)return false;
    if(f.encoding==Encoding::Pcm)return f.bits==8||f.bits==16||f.bits==24||f.bits==32;
    return f.encoding==Encoding::Float&&(f.bits==32||f.bits==64)&&f.validBits==f.bits;
}
inline uint16_t Le16(const uint8_t* b){return static_cast<uint16_t>(uint16_t(b[0])|(uint16_t(b[1])<<8));}
inline uint32_t Le32(const uint8_t* b){return uint32_t(b[0])|(uint32_t(b[1])<<8)|(uint32_t(b[2])<<16)|(uint32_t(b[3])<<24);}
inline std::optional<Format> Parse(const uint8_t* b,size_t n){
    if(!b||(n!=18&&n!=40))return {};
    const auto tag=Le16(b),channels=Le16(b+2),align=Le16(b+12),bits=Le16(b+14),extra=Le16(b+16);
    const auto rate=Le32(b+4),byteRate=Le32(b+8);
    if(channels<1||channels>32||rate<8000||rate>384000||
       (bits!=8&&bits!=16&&bits!=24&&bits!=32&&bits!=64)||align!=channels*(bits/8)||byteRate!=rate*align)return {};
    Format f{rate,channels,bits,bits,Encoding::Pcm};
    uint32_t format=tag;
    if(tag==0xfffe){
        if(n!=40||extra!=22)return {};
        f.validBits=Le16(b+18);if(!f.validBits||f.validBits>bits)return {};
        const uint32_t mask=Le32(b+20);unsigned count=0;for(auto m=mask;m;m>>=1)count+=m&1u;
        if(mask&&count!=channels)return {};
        // KSDATAFORMAT_SUBTYPE_PCM / IEEE_FLOAT share this exact GUID suffix.
        static constexpr uint8_t suffix[]={0x00,0x00,0x10,0x00,0x80,0x00,0x00,0xaa,0x00,0x38,0x9b,0x71};
        for(size_t i=0;i<sizeof(suffix);++i)if(b[28+i]!=suffix[i])return {};
        format=Le32(b+24);
    }else if(n!=18||extra||channels>2)return {};
    if(format==1&&bits<=32)f.encoding=Encoding::Pcm;
    else if(format==3&&(bits==32||bits==64)&&f.validBits==bits)f.encoding=Encoding::Float;
    else return {};
    return Valid(f)?std::optional<Format>(f):std::nullopt;
}
} // namespace vrfusion::audio_format_metadata
