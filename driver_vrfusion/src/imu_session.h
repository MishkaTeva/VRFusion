#pragma once
#include <cstdint>
#include <limits>
#include <string>
#include <string_view>
#include <unordered_set>
#include <utility>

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
// Public, non-secret request correlation and route epochs are never the
// internal BIND/RENEW authentication nonce. Canonical lowercase nonzero hex.
inline bool ValidImuProofHex(std::string_view value,size_t size) {
    if(value.size()!=size)return false;
    bool nonzero=false;
    for(char c:value){if(!((c>='0'&&c<='9')||(c>='a'&&c<='f')))return false;nonzero|=c!='0';}
    return nonzero;
}
inline bool ValidImuProofRequest(std::string_view value){return ValidImuProofHex(value,16);}
// Confined to a single driver mutex. Retired nonces cannot resurrect; bound
// memory with fail-closed exhaustion, never evict a nonce during this process.
class ImuSession {
public:
    static constexpr uint64_t kTtlMs=6000;
    bool Bound() const { return ip_!=0; }
    bool Exclusive() const { return Bound() && exclusive_; }
    uint32_t Ip() const { return ip_; }
    const std::string& IpText() const { return ipText_; }
    const std::string& Epoch() const { return epoch_; }
    // In-process fence; saturation disables staged handoff, not legacy leases.
    uint64_t AuthorityRevision() const { return authorityRevision_; }
    uint64_t LeftMs(uint64_t now) const { return Bound() && now<deadline_?deadline_-now:0; }
    bool Expire(uint64_t now) {
        // The driver samples this current time under its authority mutex.
        // Unlike historical packet receipt times, regression here retires the
        // old lease instead of letting it survive on an untrusted timeline.
        if(Bound() && (now<lastGranted_ || !LeftMs(now))) { Clear(); return true; }
        return false;
    }
    // A public route epoch is never a secret authentication nonce, even
    // after unbind/expiry. Likewise retired secret nonces never become
    // public epochs. These checks do not reserve or publish either value.
    bool CanUseNewNonce(const std::string& nonce) const {
        return ValidImuSessionNonce(nonce)&&used_.size()<kMaxIdentities&&
            !used_.count(nonce)&&!usedEpochs_.count(nonce)&&!handoffIds_.count(nonce);
    }
    bool CanUseNewEpoch(const std::string& epoch) const {
        return ValidImuProofHex(epoch,32)&&usedEpochs_.size()<kMaxIdentities&&
            !used_.count(epoch)&&!usedEpochs_.count(epoch)&&!handoffIds_.count(epoch);
    }
    bool Bind(const std::string& ip,const std::string& nonce,uint64_t now,bool& changed,std::string_view epochCandidate={}) {
        changed=false;
        uint32_t value=0;
        if(!ParseImuSessionIp(ip,value)||!ValidImuSessionNonce(nonce)||!CanGrantAt(now)||
           (Bound()&&now<lastGranted_)) return false;
        if(Bound() && LeftMs(now) && nonce_==nonce && ip_==value) return Renew(nonce,now);
        if(Exclusive() && LeftMs(now)) return false;
        if(!CanUseNewNonce(nonce)) return false;
        // Finish potentially throwing string copies before publishing a new
        // live owner. The staged handoff may safely fail neutral on allocation.
        std::string stagedIp(ip), stagedNonce(nonce);
        used_.insert(nonce);
        Publish(value,std::move(stagedIp),std::move(stagedNonce),now);
        changed=true;
        // Epoch availability never grants or denies the existing tracking
        // lease. Failed generation/collision/allocation leaves authority unknown.
        epoch_.clear();
        if(ValidImuProofHex(epochCandidate,32)) {
            try {
                const std::string candidate(epochCandidate);
                if(CanUseNewEpoch(candidate)&&usedEpochs_.insert(candidate).second)epoch_=candidate;
            } catch (...) {epoch_.clear();}
        }
        return true;
    }
    // Exclusive admission is opt-in. It cannot replace or upgrade a live
    // ordinary lease. Exact retransmission renews only the same exclusive
    // authority; the original public epoch remains unchanged.
    bool BindExclusive(const std::string& ip,const std::string& nonce,uint64_t now,bool& changed,std::string_view epochCandidate) {
        changed=false;
        uint32_t value=0;
        if(!ParseImuSessionIp(ip,value)||!ValidImuProofHex(nonce,32)||!CanGrantAt(now))return false;
        if(Bound()) {
            return Exclusive()&&nonce_==nonce&&ip_==value&&Renew(nonce,now);
        }
        try {
            std::string candidate(epochCandidate);
            if(candidate==nonce||!CanUseNewNonce(nonce)||!CanUseNewEpoch(candidate))return false;
            std::string stagedIp(ip),stagedNonce(nonce);
            if(!used_.insert(nonce).second||!usedEpochs_.insert(candidate).second)return false;
            Publish(value,std::move(stagedIp),std::move(stagedNonce),now);
            epoch_=std::move(candidate);exclusive_=true;changed=true;return true;
        }catch(...){return false;}
    }
    bool Renew(const std::string& nonce,uint64_t now) {
        if(!Bound()||!LeftMs(now)||nonce_!=nonce||now<lastGranted_||!CanGrantAt(now)) return false;
        lastGranted_=now; deadline_=now+kTtlMs; return true;
    }
    bool Unbind(const std::string& nonce,uint64_t now) {
        if(!Bound()||!LeftMs(now)||nonce_!=nonce||now<lastGranted_) return false;
        Clear(); return true;
    }
    bool Allows(uint32_t source,uint64_t now) const { return now>=start_ && LeftMs(now)>0 && source==ip_; }
    // Bare GET remains byte-compatible. Only the exact modern correlated
    // query emits the public epoch; an expired/unbound/unknown one is empty.
    // acceptedStamp is the current lease's accepted KVRI packet tick, supplied
    // under the same mutex that serializes bind, expiry, reset and acceptance.
    // 99999 is absence/invalid/saturated age, not a measured live pose.
    uint64_t PacketAgeMs(uint64_t now,uint64_t acceptedStamp) const {
        if(!LeftMs(now)||!acceptedStamp||acceptedStamp<start_||now<acceptedStamp)return 99999;
        const auto age=now-acceptedStamp;return age<99999?age:99999;
    }
    std::string FormatStatus(uint64_t now,std::string_view request={},uint64_t acceptedStamp=0) const {
        if(!request.empty()&&!ValidImuProofRequest(request))return "ERROR:invalid-imu-session";
        const auto left=LeftMs(now);
        std::string reply=std::string("IMU_SESSION:BOUND=")+(Bound()?"1":"0")+";IP="+IpText()+";LEFT_MS="+
            std::to_string(left)+";ACCEPTED="+std::to_string(accepted)+";REJECTED="+std::to_string(rejected)+";CMD_REJECTED="+std::to_string(cmdRejected);
        if(!request.empty())reply+=";EPOCH="+(left?epoch_:std::string{})+";REQ="+std::string(request)+";IMU_AGE="+std::to_string(PacketAgeMs(now,acceptedStamp));
        return reply;
    }
    uint64_t accepted=0,rejected=0,cmdRejected=0;
private:
    friend class PrimaryHandoff;
    static constexpr size_t kMaxIdentities=4096;
    static constexpr bool CanGrantAt(uint64_t now) noexcept {
        return now<=(std::numeric_limits<uint64_t>::max)()-kTtlMs;
    }
    // Both names are spent as soon as a handoff is prepared. Cancellation,
    // expiry and coordinator replacement never make a public proposal usable
    // as a secret. Keep this budget separate from ordinary Bind capacity.
    bool ReserveHandoff(const std::string& nonce,const std::string& epoch) {
        if(handoffIds_.size()>2*kMaxIdentities-2 || nonce==epoch ||
           !CanUseNewNonce(nonce)||!CanUseNewEpoch(epoch)) return false;
        // Insert the public value first. Allocation failure cannot publish
        // a lease or leave a partially reserved public epoch usable as a nonce.
        return handoffIds_.insert(epoch).second && handoffIds_.insert(nonce).second;
    }
    // Only the owning PrimaryHandoff can commit its immutable candidate,
    // under the same mutex after checking generation, revision and proof.
    bool CommitHandoff(const std::string& ip,const std::string& nonce,const std::string& epoch,uint64_t now) {
        uint32_t value=0;
        if(Bound()||!CanGrantAt(now)||!ParseImuSessionIp(ip,value)||!handoffIds_.count(nonce)||
           !handoffIds_.count(epoch)||nonce==epoch) return false;
        std::string stagedIp(ip), stagedNonce(nonce), stagedEpoch(epoch);
        Publish(value,std::move(stagedIp),std::move(stagedNonce),now);
        epoch_=std::move(stagedEpoch);
        return true;
    }
    void Publish(uint32_t value,std::string ip,std::string nonce,uint64_t now) noexcept {
        ip_=value; ipText_=std::move(ip); nonce_=std::move(nonce); exclusive_=false;
        start_=lastGranted_=now; deadline_=now+kTtlMs; BumpAuthority();
    }
    void BumpAuthority(){if(authorityRevision_!=(std::numeric_limits<uint64_t>::max)())++authorityRevision_;}
    void Clear(){BumpAuthority();exclusive_=false;ip_=0;ipText_.clear();nonce_.clear();epoch_.clear();start_=lastGranted_=deadline_=0;}
    uint32_t ip_=0;
    bool exclusive_=false;
    uint64_t start_=0,lastGranted_=0,deadline_=0,authorityRevision_=0;
    std::string ipText_,nonce_,epoch_;
    std::unordered_set<std::string> used_,usedEpochs_,handoffIds_;
};
}
