#pragma once
#include "h2_decoder_ack.h"
#include "stream_policy.h"
#include <array>
#include <limits>

// Dedicated, externally authenticated H2 connection only. Never write these
// records to legacy Annex-B. No flag supplied by a peer signifies IDR.
namespace vrfusion_native::h2::au {
constexpr size_t MaxPayload=2u*1024u*1024u;
constexpr size_t HeaderBytes=16;
using Header=std::array<uint8_t,HeaderBytes>;

inline bool ValidPayload(int codec,const uint8_t* data,size_t n,bool startup){
    if(n>MaxPayload||(codec!=1&&codec!=2))return false;
    if(!(codec==1?ValidH264Au(data,n,startup):ValidAu(data,n,startup)))return false;
    // Prefix headers/SEI/AUD cannot start a second picture after VCL;
    // H2 supports only the ordinary single-layer SDR transport subset.
    bool picture=false,aud=false;
    for(size_t i=0;i<n;){
        const auto h=i+AnnexBStartCodeSize(data,n,i);
        const auto next=AnnexBNextStart(data,n,h);
        const unsigned type=codec==1?data[h]&31u:(data[h]>>1)&63u;
        const bool vcl=codec==1?(type==1||type==5):type<=21;
        const bool delimiter=codec==1?type==9:type==35;
        const bool prefix=codec==1?(type>=6&&type<=9):(type>=32&&type<=35)||type==39;
        if((picture&&prefix)||(delimiter&&aud)||(codec==2&&type>40))return false;
        picture|=vcl;aud|=delimiter;i=next;
    }
    return true;
}

inline Header EncodeHeader(size_t bytes,int64_t ordinal){
    Header h{};
    if(bytes==0||bytes>MaxPayload||ordinal<=0)return h;
    h[0]='H';h[1]='2';h[2]='A';h[3]='1';
    for(size_t i=0;i<4;++i)h[4+i]=static_cast<uint8_t>(bytes>>(8*(3-i)));
    const auto value=static_cast<uint64_t>(ordinal);
    for(size_t i=0;i<8;++i)h[8+i]=static_cast<uint8_t>(value>>(8*(7-i)));
    return h;
}

// One sender per verified attempt. A short write is resumed; any failed or
// partial record permanently retires the sender. Admit exactly once before
// transmitting; a later socket failure must also revoke the external owner.
enum class Admission { Accept, DropBeforeAdmission, Reject };
enum class SendOutcome { Sent, Dropped, Retired };
class Sender {
    const int codec_;
    int64_t ordinal_=0;
    bool retired_=false;
    template<class Write> static bool All(Write& write,const uint8_t* p,size_t n){
        while(n){const auto done=write(p,n);if(done<=0||static_cast<size_t>(done)>n)return false;
            p+=static_cast<size_t>(done);n-=static_cast<size_t>(done);}
        return true;
    }
public:
    explicit Sender(int codec):codec_(codec){}
    Sender(const Sender&)=delete;
    Sender& operator=(const Sender&)=delete;
    bool Retired()const noexcept{return retired_;}
    template<class Admit,class Write> SendOutcome TrySend(const uint8_t* data,size_t bytes,Admit&& admit,Write&& write){
        if(retired_)return SendOutcome::Retired;
        retired_=true; // exception paths also fail closed
        if(ordinal_==(std::numeric_limits<int64_t>::max)()||!ValidPayload(codec_,data,bytes,ordinal_==0))return SendOutcome::Retired;
        const int64_t next=ordinal_+1;
        const auto decision=admit(next,ordinal_==0);
        // Only a positively identified age expiry BEFORE admission may
        // discard without using an ordinal or retiring this byte stream.
        if(decision==Admission::DropBeforeAdmission){retired_=false;return SendOutcome::Dropped;}
        if(decision!=Admission::Accept)return SendOutcome::Retired;
        const auto h=EncodeHeader(bytes,next);
        if(!All(write,h.data(),h.size())||!All(write,data,bytes))return SendOutcome::Retired;
        ordinal_=next;retired_=false;return SendOutcome::Sent;
    }
    template<class Admit,class Write> bool Send(const uint8_t* data,size_t bytes,Admit&& admit,Write&& write){
        // Legacy boolean admission cannot manufacture a benign drop.
        auto decision=[&](int64_t ordinal,bool startup){return admit(ordinal,startup)?Admission::Accept:Admission::Reject;};
        return TrySend(data,bytes,decision,write)==SendOutcome::Sent;
    }
};
} // namespace vrfusion_native::h2::au
