#pragma once
#include "l4_session_contract.h"

namespace vrfusion::l4::session::local {
inline constexpr uint32_t RequestMagic=0x31514c56,ReplyMagic=0x31524c56;
inline constexpr uint32_t BaseHdr10Pip=1;
struct alignas(8) Request {
    uint32_t magic=RequestMagic,version=Version,bytes=32,mode=BaseHdr10Pip;
    uint64_t challengeHigh=0,challengeLow=0;
};
struct alignas(8) Reply {
    uint32_t magic=ReplyMagic,version=Version,bytes=112,mode=BaseHdr10Pip;
    uint64_t challengeHigh=0,challengeLow=0;
    Owner owner{};
    uint32_t adapterLow=0;
    int32_t adapterHigh=0;
};
static_assert(sizeof(Request)==32&&sizeof(Reply)==112);
inline bool Valid(const Request& r){
    return r.magic==RequestMagic&&r.version==Version&&r.bytes==sizeof(Request)&&
        r.mode==BaseHdr10Pip&&r.challengeHigh&&r.challengeLow;
}
inline bool Match(const Reply& r,const Request& q,Process producer,Process consumer){
    return Valid(q)&&r.magic==ReplyMagic&&r.version==Version&&r.bytes==sizeof(Reply)&&r.mode==BaseHdr10Pip&&
        r.challengeHigh==q.challengeHigh&&r.challengeLow==q.challengeLow&&session::Valid(r.owner)&&
        Same(r.owner.producer,producer)&&Same(r.owner.consumer,consumer)&&
        r.owner.interpretation==Interpretation::ExplicitLegacySrgbFull709Assumption;
}
} // namespace vrfusion::l4::session::local
