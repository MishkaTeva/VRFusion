#pragma once
#include "menu_owner_lease.h"
namespace vrfusion::c5 {
inline constexpr uint32_t RequestMagic=0x31513543,ReplyMagic=0x31523543,Version=1;
// C5Q1/C5R1, fixed little-endian fields. No action, config, or pose verb.
struct alignas(8) Request {
    uint32_t magic=RequestMagic,version=Version,bytes=56,slot=0;
    uint32_t expectedPid=0,reserved=0;
    uint64_t expectedCreated=0,nonceHigh=0,nonceLow=0,heartbeat=0;
};
struct alignas(8) Reply {
    uint32_t magic=ReplyMagic,version=Version,bytes=64,state=0;
    uint64_t nonceHigh=0,nonceLow=0,heartbeat=0,session=0,observedMs=0;
    uint32_t visible=0,reserved=0;
};
static_assert(sizeof(Request)==56&&sizeof(Reply)==64);
inline bool Valid(const Request& q,Peer self) noexcept {
    return self.Valid()&&q.magic==RequestMagic&&q.version==Version&&q.bytes==sizeof(Request)&&q.slot<=3&&
        q.expectedPid==self.pid&&q.expectedCreated==self.created&&!q.reserved&&q.nonceHigh&&q.nonceLow&&q.heartbeat;
}
inline bool SameSession(const Request& a,const Request& b) noexcept {
    return a.slot==b.slot&&a.expectedPid==b.expectedPid&&a.expectedCreated==b.expectedCreated&&a.nonceHigh==b.nonceHigh&&a.nonceLow==b.nonceLow;
}
inline Reply MakeReply(const Request& q,const Receipt& r) noexcept {
    Reply out{};out.state=static_cast<uint32_t>(r.state);out.nonceHigh=q.nonceHigh;out.nonceLow=q.nonceLow;
    out.heartbeat=q.heartbeat;out.session=r.session;out.observedMs=r.observedMs;
    out.visible=r.visible&&r.state==State::Armed&&r.heartbeat==q.heartbeat?1u:0u;return out;
}
inline bool Valid(const Reply& r,const Request& q,uint64_t session,uint64_t now) noexcept {
    return r.magic==ReplyMagic&&r.version==Version&&r.bytes==sizeof(Reply)&&r.state>=1&&r.state<=3&&
        r.nonceHigh==q.nonceHigh&&r.nonceLow==q.nonceLow&&r.heartbeat==q.heartbeat&&r.session&&
        (!session||session==r.session)&&r.visible<=1&&!r.reserved&&
        (!r.visible||(r.state==static_cast<uint32_t>(State::Armed)&&r.observedMs&&now>=r.observedMs&&now-r.observedMs<Lease::FrameMs));
}
} // namespace vrfusion::c5
