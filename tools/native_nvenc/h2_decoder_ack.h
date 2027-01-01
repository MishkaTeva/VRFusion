#pragma once
#include <cstdint>
#include <functional>
#include <memory>
#include <utility>

// H2 decoder admission. Serialized calls for ONE attempt, no wire
// parser, authentication, transport, codec or renderer. A new connection,
// surface, route or epoch needs a new attempt and trusted binding.
namespace vrfusion_native::h2 {
struct Scope {
    int64_t attempt=0, revision=0, generation=0, epoch=0;
    int codec=0, width=0, height=0, fpsMilli=0;
    bool Valid() const noexcept {
        // generation carries all 64 producer bits, including the sign bit.
        return attempt>0 && revision>0 && generation!=0 && epoch>0 &&
            (codec==1 || codec==2) && // AVC SDR8, HEVC SDR8
            height>=540 && height<1080 && height%2==0 && width==2*height &&
            fpsMilli>=1000 && fpsMilli<=120000;
    }
    bool Matches(const Scope& s) const noexcept {
        return attempt==s.attempt && revision==s.revision && generation==s.generation &&
            epoch==s.epoch && codec==s.codec && width==s.width && height==s.height && fpsMilli==s.fpsMilli;
    }
};

// Supplied only by an already verified local owner, never from message
// fields. Current must permanently reject a retired lifetime (including
// reconnect to the same address). Decoder zero means not configured yet.
struct VerifiedBinding {
    virtual ~VerifiedBinding()=default;
    virtual bool Current(const Scope&,int64_t decoder) const noexcept=0;
};
struct Output {
    int width=0, height=0, cropMask=0, left=0, top=0, right=0, bottom=0;
    bool Matches(const Scope& s) const noexcept {
        if(cropMask==0)
            return left==0 && top==0 && right==0 && bottom==0 && width==s.width && height==s.height;
        // All four inclusive edges are mandatory when any crop key exists.
        return cropMask==15 && left>=0 && top>=0 && right>=left && bottom>=top &&
            right<width && bottom<height && right-left+1==s.width && bottom-top+1==s.height;
    }
};
enum class Phase { Off, Armed, Offered, Configured, Visible, Retired };
enum class Event { Offer, Configured, AccessUnit, Visible, Revoke, Check };

class DecoderAck {
    static constexpr int64_t leaseMs=1000, startupLimit=8; // model budgets, not measured latency
    Phase phase_=Phase::Off;
    Scope intent_{};
    std::shared_ptr<const VerifiedBinding> owner_;
    const std::function<int64_t()> clock_;
    int64_t since_=0, last_=0, decoder_=0, sent_=0, observed_=0, renewalFloor_=0;
    int64_t pending_=0; // One presentation, zero when consumed or superseded.

    bool Retire() noexcept { phase_=Phase::Retired; return false; }
    // Validate against the old phase before Enter can replace its start.
    // Fixture replays supply explicit event times. A live sender also samples
    // its clock after every owner probe, without extending the phase by the
    // time that probe took.
    bool Confirm(const VerifiedBinding& binding,const Scope& s,int64_t decoder,
                 int64_t now,int64_t since) noexcept {
        if(now<last_||now-since>=leaseMs||!binding.Current(s,decoder))return false;
        int64_t after=now;
        if(clock_){
            try{after=clock_();}catch(...){return false;}
        }
        if(after<now||after-since>=leaseMs)return false;
        last_=after;
        return true;
    }
    bool Enter(Phase phase,int64_t now) noexcept {
        phase_=phase;
        since_=now;
        return true;
    }
public:
    DecoderAck()=default; // OFF, no implicit opt-in from an incoming OFFER
    explicit DecoderAck(std::function<int64_t()> clock):clock_(std::move(clock)){}
    DecoderAck(const DecoderAck&)=delete;
    DecoderAck& operator=(const DecoderAck&)=delete;
    Phase State() const noexcept { return phase_; } // diagnostic only, never permission
    bool Arm(const Scope& intent,std::shared_ptr<const VerifiedBinding> binding,int64_t now) noexcept {
        if(phase_!=Phase::Off || !binding || now<0 || !intent.Valid() || !Confirm(*binding,intent,0,now,now))return false;
        intent_=intent;
        owner_=std::move(binding);
        return Enter(Phase::Armed,now);
    }

    // Polling the authenticated owner is not a lease renewal. Encoding can
    // wait for the eighth startup AU's VISIBLE without discarding the owner.
    bool LeaseCurrent(const VerifiedBinding* binding,const Scope& s,int64_t now) noexcept {
        if(phase_==Phase::Off||phase_==Phase::Retired)return false;
        if(binding!=owner_.get()||!intent_.Matches(s)||!Confirm(*owner_,intent_,decoder_,now,since_))return Retire();
        return true;
    }
    bool ReadyToAdmit()const noexcept{return phase_==Phase::Visible||(phase_==Phase::Configured&&sent_<startupLimit);}

    // now is a local monotonic millisecond reading. AccessUnit is a local
    // admission before send, not a peer command. Ordinals count admitted AUs
    // from one, independently of dropped producer frames. Visible describes
    // a real decoded buffer correlated with an admitted ordinal. Call Check
    // once at presentation with that buffer's ordinal. Revoke never grants access.
    bool Accept(Event event,const VerifiedBinding* binding,const Scope& s,int64_t now,
                int64_t decoder=0,int64_t ordinal=0,bool idrWithHeaders=false,Output output={}) noexcept {
        if(phase_==Phase::Off || phase_==Phase::Retired)return false;
        if(!Confirm(*owner_,intent_,decoder_,now,since_))return Retire();
        if(binding!=owner_.get() || s.attempt!=intent_.attempt)return false;
        if(!intent_.Matches(s) || event==Event::Revoke)return Retire();
        if(event==Event::Offer){
            if(phase_!=Phase::Armed || decoder!=0)return false;
            return Enter(Phase::Offered,now);
        }
        if(event==Event::Configured && phase_==Phase::Offered){
            if(decoder<=0 || !Confirm(*owner_,intent_,decoder,last_,since_))return Retire();
            decoder_=decoder;
            return Enter(Phase::Configured,now);
        }
        if(phase_!=Phase::Configured && phase_!=Phase::Visible)return false;
        if(decoder!=decoder_)return Retire();
        if(event==Event::AccessUnit){
            if(ordinal<=sent_ || ordinal-1!=sent_ || (!sent_ && !idrWithHeaders) ||
               (phase_==Phase::Configured && sent_>=startupLimit))return false;
            sent_=ordinal;
            return true;
        }
        if(event==Event::Visible){
            if(ordinal<=observed_ || ordinal>sent_)return false;
            if(!output.Matches(intent_))return Retire();
            observed_=ordinal;
            // A newer output supersedes the old one. Delayed output already
            // in flight at the last ACK earns neither a lease nor a grant.
            pending_=0;
            if(ordinal<=renewalFloor_)return false;
            renewalFloor_=sent_;
            pending_=ordinal;
            return Enter(Phase::Visible,now);
        }
        if(event!=Event::Check || phase_!=Phase::Visible || ordinal<=0 || ordinal!=pending_)
            return false;
        pending_=0;
        return true;
    }
};
} // namespace vrfusion_native::h2
