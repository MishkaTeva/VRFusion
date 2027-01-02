#pragma once
#include "h2_wire.h"
#include "h2_au_frame.h"
#include <functional>

namespace vrfusion_native::h2 {
// Dedicated authenticated byte stream, never the legacy socket. The owner
// provides bounded transaction windows; Poll returns 0 only for no data,
// negative for EOF/terminal failure, positive plaintext bytes otherwise.
struct SenderTransport {
    virtual ~SenderTransport()=default;
    virtual bool Current() noexcept=0;
    virtual bool Window(unsigned ms) noexcept=0;
    virtual ptrdiff_t Write(const uint8_t*,size_t) noexcept=0;
    virtual bool Flush() noexcept=0;
    virtual ptrdiff_t Poll(uint8_t*,size_t) noexcept=0;
    virtual void Close() noexcept=0;
};

// The transport owns its exact authenticated selection and source epoch.
// No decoder is configured from unauthenticated records. Single native
// owner thread: don't overlap encoder admission, writes and ACK polling.
class SenderSession {
    struct Binding final:VerifiedBinding {
        SenderTransport& transport;const Scope scope;int64_t decoder=0;
        Binding(SenderTransport& t,Scope s):transport(t),scope(s){}
        bool Current(const Scope& s,int64_t d)const noexcept override{return scope.Matches(s)&&transport.Current()&&(d==0||d==decoder);}
    };
    SenderTransport& transport_;const Scope scope_;const std::string challenge_;
    const std::function<int64_t()> now_;const std::function<void()> wait_;
    const std::shared_ptr<Binding> binding_;DecoderAck ack_;au::Sender sender_;
    std::string partial_;int64_t partialAt_=0,sent_=0,observed_=0;
    bool retired_=false;
    bool Retire()noexcept{if(!retired_){retired_=true;transport_.Close();}return false;}
    bool PartialFresh(int64_t now)const noexcept{
        return partial_.empty()||(partialAt_>=0&&now>=partialAt_&&now-partialAt_<250);
    }
    bool LeaseAt(int64_t now){
        return !retired_&&PartialFresh(now)&&ack_.LeaseCurrent(binding_.get(),scope_,now);
    }
    bool Lease(){return !retired_&&LeaseAt(now_());}
    // A short write may have consumed bytes before revocation. Never send
    // another fragment or flush the remainder on that expired permission.
    ptrdiff_t WritePart(const uint8_t* p,size_t n){
        if(!Lease())return -1;
        const auto written=transport_.Write(p,n);
        if(written<=0||static_cast<size_t>(written)>n||!Lease())return -1;
        return written;
    }
    bool Flush(){return Lease()&&transport_.Flush()&&Lease();}
    bool SendAll(std::string_view s){
        const auto* p=reinterpret_cast<const uint8_t*>(s.data());size_t n=s.size();
        while(n){const auto w=WritePart(p,n);if(w<=0)return false;p+=w;n-=static_cast<size_t>(w);}return true;
    }
    bool Control(const wire::Record& r){
        const auto now=now_();
        if(!PartialFresh(now)||r.kind==wire::Kind::Revoke)return Retire();
        if(ack_.State()==Phase::Offered){
            if(r.kind!=wire::Kind::Configured||r.decoder<=0)return Retire();
            binding_->decoder=r.decoder;
            if(ack_.Accept(Event::Configured,binding_.get(),scope_,now,r.decoder))return true;
            binding_->decoder=0;
            return Retire();
        }
        if(r.kind!=wire::Kind::Visible||r.decoder!=binding_->decoder||!r.output||r.ordinal<=observed_||r.ordinal>sent_)return Retire();
        observed_=r.ordinal;
        if(ack_.Accept(Event::Visible,binding_.get(),scope_,now,r.decoder,r.ordinal,false,*r.output))
            return ack_.Accept(Event::Check,binding_.get(),scope_,now_(),r.decoder,r.ordinal)||Retire();
        // A delayed already-in-flight VISIBLE deliberately does not renew
        // the lease, but is not a new presentation grant or protocol error.
        return ack_.State()!=Phase::Retired||Retire();
    }
    bool Pump(){
        for(unsigned j=0;j<8;++j){
            if(!Lease())return Retire();
            std::array<uint8_t,512> chunk{};const auto n=transport_.Poll(chunk.data(),chunk.size());
            // Even a no-data poll can cross the decoder or partial-line
            // deadline, or lose its owner while the transport is running.
            if(n<0||static_cast<size_t>(n)>chunk.size())return Retire();
            // Every line starting in this block arrived before the owner
            // probe, even if processing an earlier line also takes time.
            const auto receivedAt=now_();
            if(!LeaseAt(receivedAt))return Retire();
            if(!n)return true;
            for(ptrdiff_t i=0;i<n;++i){
                const auto c=chunk[static_cast<size_t>(i)];
                if(c!=10&&(c<32||c>126))return Retire();
                if(partial_.empty())partialAt_=receivedAt;
                partial_.push_back(static_cast<char>(c));if(partial_.size()>wire::MaxLineBytes)return Retire();
                if(c==10){
                    const auto record=wire::Parse(partial_,challenge_,scope_);
                    if(!record||!Control(*record))return Retire();
                    partial_.clear();
                }
            }
        }
        return Lease()||Retire(); // bounded per frame; continuation next poll
    }
public:
    SenderSession(SenderTransport& t,Scope scope,std::string challenge,std::function<int64_t()> now,std::function<void()> wait):
        transport_(t),scope_(scope),challenge_(std::move(challenge)),now_(std::move(now)),wait_(std::move(wait)),
        binding_(std::make_shared<Binding>(t,scope)),ack_([this]{
            const auto checked=now_();
            return PartialFresh(checked)?checked:int64_t{-1};
        }),sender_(scope.codec){}
    SenderSession(const SenderSession&)=delete;SenderSession& operator=(const SenderSession&)=delete;
    ~SenderSession(){Retire();}
    bool Start(){
        try{
            if(retired_||!now_||!wait_||!wire::Hex(challenge_,32)||!ack_.Arm(scope_,binding_,now_())||!ack_.Accept(Event::Offer,binding_.get(),scope_,now_()))return Retire();
            const auto offer=wire::Encode({wire::Kind::Offer,scope_,0,0,{}},challenge_);
            if(offer.empty()||!transport_.Window(1000)||!SendAll(offer)||!Flush())return Retire();
            for(unsigned i=0;i<1100;++i){if(!Pump())return false;if(ack_.State()==Phase::Configured)return true;wait_();}
        }catch(...){return Retire();}return Retire();
    }
    bool AllowEncode(){
        try{for(unsigned i=0;i<1100;++i){if(!Pump())return false;if(ack_.ReadyToAdmit())return true;wait_();}}
        catch(...){return Retire();}return Retire();
    }
    // Nonblocking check for an already admitted ownership/geometry stage.
    // Wait for startup output BEFORE taking a producer keyed texture.
    bool CheckReady(){try{return Pump()&&ack_.ReadyToAdmit();}catch(...){return Retire();}}
    bool SendAu(const uint8_t* data,size_t n){
        try{
            if(!AllowEncode()||!transport_.Window(500))return Retire();
            auto admit=[&](int64_t ordinal,bool startup){if(!ack_.Accept(Event::AccessUnit,binding_.get(),scope_,now_(),binding_->decoder,ordinal,startup))return false;sent_=ordinal;return true;};
            auto write=[&](const uint8_t* p,size_t bytes){return WritePart(p,bytes);};
            if(!sender_.Send(data,n,admit,write)||!Flush())return Retire();
            return Pump();
        }catch(...){return Retire();}
    }
    void Stop()noexcept{Retire();}
    Phase State()const noexcept{return retired_?Phase::Retired:ack_.State();}
    int64_t Decoder()const noexcept{return binding_->decoder;}
    int64_t Sent()const noexcept{return sent_;}
};
} // namespace vrfusion_native::h2
