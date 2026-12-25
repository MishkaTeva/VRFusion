#pragma once
#include <cstdint>
#include <string>
#include <unordered_set>

namespace vrfusion {
// Host-order IPv4. Canonical decimal only; no loopback/multicast/broadcast.
inline bool ParseImuSessionIp(const std::string& ip, uint32_t& result) {
    uint32_t v=0; size_t p=0;
    for(int i=0;i<4;++i) {
        const size_t start=p; unsigned octet=0;
        while(p<ip.size() && ip[p]>='0' && ip[p]<='9') {
            if(p-start==3) return false;
            octet=octet*10+unsigned(ip[p++]-'0');
        }
        if(p==start || (p-start>1 && ip[start]=='0') || octet>255) return false;
        v=(v<<8)|octet;
        if(i<3 && (p==ip.size() || ip[p++]!='.')) return false;
    }
    const auto first=v>>24;
    if(p!=ip.size() || first==0 || first==127 || first>=224) return false;
    result=v; return true;
}
inline bool ValidImuSessionNonce(const std::string& nonce) {
    if(nonce.size()!=32) return false;
    for(char c:nonce) if(!((c>='0'&&c<='9')||(c>='a'&&c<='f'))) return false;
    return true;
}
// Confined to a single driver mutex. Retired nonces cannot resurrect; bound
// memory with fail-closed exhaustion, never evict a nonce during this process.
class ImuSession {
public:
    static constexpr uint64_t kTtlMs=6000;
    bool Bound() const { return ip_!=0; }
    uint32_t Ip() const { return ip_; }
    const std::string& IpText() const { return ipText_; }
    uint64_t LeftMs(uint64_t now) const { return Bound() && now<deadline_?deadline_-now:0; }
    bool Expire(uint64_t now) {
        if(Bound() && !LeftMs(now)) { Clear(); return true; }
        return false;
    }
    bool Bind(const std::string& ip,const std::string& nonce,uint64_t now,bool& changed) {
        changed=false;
        uint32_t value=0;
        if(!ParseImuSessionIp(ip,value)||!ValidImuSessionNonce(nonce)) return false;
        if(Bound() && LeftMs(now) && nonce_==nonce && ip_==value) return Renew(nonce,now);
        if(used_.count(nonce) || used_.size()>=4096) return false;
        used_.insert(nonce); ip_=value; ipText_=ip; nonce_=nonce;
        start_=now; deadline_=now+kTtlMs; changed=true; return true;
    }
    bool Renew(const std::string& nonce,uint64_t now) {
        if(!Bound()||!LeftMs(now)||nonce_!=nonce) return false;
        deadline_=now+kTtlMs; return true;
    }
    bool Unbind(const std::string& nonce,uint64_t now) {
        if(!Bound()||!LeftMs(now)||nonce_!=nonce) return false;
        Clear(); return true;
    }
    bool Allows(uint32_t source,uint64_t now) const { return now>=start_ && LeftMs(now)>0 && source==ip_; }
    uint64_t accepted=0,rejected=0,cmdRejected=0;
private:
    void Clear(){ip_=0;ipText_.clear();nonce_.clear();start_=deadline_=0;}
    uint32_t ip_=0;
    uint64_t start_=0,deadline_=0;
    std::string ipText_,nonce_;
    std::unordered_set<std::string> used_;
};
}
