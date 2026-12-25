#pragma once
#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <stdexcept>
#include <string>
#include <vector>

namespace vraudio {
constexpr unsigned sample_rate=48000, max_frames=480, header_bytes=12, max_payload=max_frames*2*2;
enum class Kind:uint8_t { Playback=1, Mic=2, Desired=3, Status=4 };
struct Header { Kind kind; uint8_t channels; uint16_t frames; uint32_t seq; };
inline bool valid(const Header& h){
    if(h.kind==Kind::Playback) return h.channels==2 && h.frames>0 && h.frames<=max_frames;
    if(h.kind==Kind::Mic) return (h.channels==1||h.channels==2) && h.frames>0 && h.frames<=max_frames;
    if(h.kind==Kind::Desired) return h.channels==0 && h.frames==0 && h.seq<=3;
    if(h.kind==Kind::Status) return h.channels<=2 && h.frames==0 && h.seq<=3 &&
        (((h.seq&2u)!=0)==(h.channels!=0));
    return false;
}
inline size_t payload_size(const Header& h){return size_t(h.frames)*h.channels*2;}
inline std::array<uint8_t,header_bytes> encode(const Header& h){
    if(!valid(h)) throw std::runtime_error("invalid outbound VRA1 header");
    return {'V','R','A','1',static_cast<uint8_t>(h.kind),h.channels,
        static_cast<uint8_t>(h.frames),static_cast<uint8_t>(h.frames>>8),
        static_cast<uint8_t>(h.seq),static_cast<uint8_t>(h.seq>>8),
        static_cast<uint8_t>(h.seq>>16),static_cast<uint8_t>(h.seq>>24)};
}
inline Header decode(const uint8_t* b){
    if(std::memcmp(b,"VRA1",4)!=0) throw std::runtime_error("invalid inbound VRA1 magic");
    Header h{static_cast<Kind>(b[4]),b[5],static_cast<uint16_t>(uint16_t(b[6])|(uint16_t(b[7])<<8)),
        uint32_t(b[8])|(uint32_t(b[9])<<8)|(uint32_t(b[10])<<16)|(uint32_t(b[11])<<24)};
    if(!valid(h)) throw std::runtime_error("invalid inbound VRA1 header");
    return h;
}
inline std::vector<uint8_t> packet(const Header& h,const uint8_t* samples=nullptr){
    auto wire=encode(h);
    std::vector<uint8_t> out(wire.begin(),wire.end());
    const size_t n=payload_size(h);
    if(n){if(!samples)throw std::runtime_error("missing PCM");out.insert(out.end(),samples,samples+n);}
    return out;
}
inline bool valid_token(const std::string& token){
    if(token.size()!=32)return false;
    for(char c:token)if(!((c>='0'&&c<='9')||(c>='a'&&c<='f')))return false;
    return true;
}
class Decoder{
    std::array<uint8_t,header_bytes+max_payload> b_{};
    size_t used_=0, need_=header_bytes;
    Header h_{};
public:
    template<class Callback> void feed(const uint8_t* p,size_t n,Callback&& cb){
        while(n){
            const auto take=(n<need_-used_)?n:need_-used_;
            std::memcpy(b_.data()+used_,p,take); used_+=take;p+=take;n-=take;
            if(used_!=need_)continue;
            if(need_==header_bytes){
                h_=decode(b_.data());
                need_+=payload_size(h_);
                if(used_!=need_)continue;
            }
            cb(h_,b_.data()+header_bytes,payload_size(h_));
            used_=0;need_=header_bytes;
        }
    }
    bool incomplete()const{return used_!=0;}
};
class Sequence{
    uint32_t next_=0;
public:
    void accept(uint32_t value){if(value!=next_)throw std::runtime_error("non-contiguous PCM sequence");++next_;}
    uint32_t take(){return next_++;}
};
}
