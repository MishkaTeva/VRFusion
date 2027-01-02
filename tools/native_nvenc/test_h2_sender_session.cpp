#include "h2_sender_session.h"
#include <algorithm>
#include <cassert>
#include <deque>
#include <iostream>
#include <vector>
using namespace vrfusion_native::h2;
namespace {
const Scope scope{1,2,-3,4,1,1600,800,60000};
const std::string challenge="0123456789abcdef0123456789abcdef";
const Output geometry{1600,800,0,0,0,0,0};
constexpr uint8_t key[]={0,0,0,1,0x67,0x42,0x55,0,0,1,0x68,0x42,0x55,0,0,1,0x65,0x80,0x55};
constexpr uint8_t p[]={0,0,1,0x21,0x80,0x55};
struct Fake final:SenderTransport{
    bool live=true,failWrite=false;unsigned closes=0,windows=0;std::deque<uint8_t> input;std::vector<uint8_t> output;
    std::function<void(size_t)> onPoll;
    std::function<void()> onCurrent,onWindow,onFirstProbe,onWrite,onFlush;
    unsigned writes=0,firstWrites=0,flushes=0;
    size_t pollLimit=17;
    bool Current()noexcept override{if(onCurrent)onCurrent();return live;}
    bool Window(unsigned ms)noexcept override{assert(ms>0&&ms<=1000);++windows;if(onWindow)onWindow();return live;}
    ptrdiff_t WriteFirst(const uint8_t* data,size_t n,SourceAgeFence source)noexcept override{
        ++firstWrites;
        if(onFirstProbe){onFirstProbe();if(!Current())return -1;}
        // Real SelectedSenderTransport checks its source age after its last
        // Current() probe, not just before entering this method.
        return SenderTransport::WriteFirst(data,n,source);
    }
    ptrdiff_t Write(const uint8_t* data,size_t n)noexcept override{
        ++writes;
        if(failWrite||!live)return -1;
        const auto k=(std::min)(n,size_t{3});
        output.insert(output.end(),data,data+k);
        if(onWrite)onWrite();
        return static_cast<ptrdiff_t>(k);
    }
    bool Flush()noexcept override{++flushes;if(onFlush)onFlush();return live;}
    ptrdiff_t Poll(uint8_t* data,size_t n)noexcept override{
        if(!live)return -1;
        const auto k=(std::min)({n,input.size(),pollLimit});
        for(size_t i=0;i<k;++i){data[i]=input.front();input.pop_front();}
        if(onPoll)onPoll(k);
        return static_cast<ptrdiff_t>(k);
    }
    void Close()noexcept override{++closes;live=false;}
    void text(std::string_view s){for(const char c:s)input.push_back(static_cast<uint8_t>(c));}
    void configured(){text(wire::Encode({wire::Kind::Configured,scope,7,0,{}},challenge));}
    void visible(int64_t ordinal){text(wire::Encode({wire::Kind::Visible,scope,7,ordinal,geometry},challenge));}
};
// Legacy sender fixtures explicitly opt into a synthetic always-fresh source.
// A production caller must now supply frame-age evidence for every AU.
bool fixtureSend(SenderSession& session,const uint8_t* data,size_t n){
    return session.SendAu(data,n,[](){return vrfusion_native::FrameAge::Fresh;});
}
void startup(){
    Fake f;int64_t tick=0;bool inject=false;f.configured();SenderSession s(f,scope,challenge,[&]{return tick;},[&]{++tick;if(inject){f.visible(1);inject=false;}});
    assert(s.Start()&&s.Decoder()==7&&s.State()==Phase::Configured);
    const auto offer=wire::Encode({wire::Kind::Offer,scope,0,0,{}},challenge);assert(std::string(f.output.begin(),f.output.end())==offer);
    assert(fixtureSend(s,key,sizeof(key)));for(int i=1;i<8;++i)assert(fixtureSend(s,p,sizeof(p)));
    assert(s.Sent()==8&&s.State()==Phase::Configured);inject=true;assert(fixtureSend(s,p,sizeof(p)));assert(s.Sent()==9&&s.State()==Phase::Visible&&tick>0);
    s.Stop();assert(f.closes==1&&!s.AllowEncode());
}
void no_ninth(){Fake f;int64_t tick=0;f.configured();SenderSession s(f,scope,challenge,[&]{return tick;},[&]{++tick;});assert(s.Start());assert(fixtureSend(s,key,sizeof(key)));for(int i=1;i<8;++i)assert(fixtureSend(s,p,sizeof(p)));const auto before=f.output.size();assert(!fixtureSend(s,p,sizeof(p))&&s.Sent()==8&&f.output.size()==before&&f.closes==1);}
void delayed_does_not_renew(){Fake f;int64_t tick=0;f.configured();SenderSession s(f,scope,challenge,[&]{return tick;},[&]{++tick;});assert(s.Start());assert(fixtureSend(s,key,sizeof(key)));assert(fixtureSend(s,p,sizeof(p)));assert(fixtureSend(s,p,sizeof(p)));tick=10;f.visible(1);assert(s.AllowEncode());tick=900;f.visible(2);assert(s.AllowEncode());tick=1010;assert(!s.AllowEncode()&&f.closes==1);}
void check_retired(Fake& f,SenderSession& s){
    const auto before=f.output.size();
    assert(s.State()==Phase::Retired&&f.closes==1);
    f.live=true; // a later successful probe cannot resurrect this session
    assert(!s.CheckReady()&&!s.AllowEncode()&&!fixtureSend(s,key,sizeof(key)));
    s.Stop();
    assert(f.closes==1&&f.output.size()==before);
}
bool poll_boundaries(){
    bool ok=true;
    for(const int delay:{249,250}){
        Fake f;int64_t tick=0;f.configured();
        f.onPoll=[&](size_t n){if(n&&f.input.empty())tick=delay;};
        SenderSession s(f,scope,challenge,[&]{return tick;},[]{});
        const bool started=s.Start();
        if(started!=(delay<250)){
            std::cerr<<"unexpected CONFIGURED admission at "<<delay<<" ms\n";ok=false;
        }else if(!started){assert(s.Decoder()==0);check_retired(f,s);}
    }
    for(const int delay:{999,1000}){
        Fake f;int64_t tick=0;f.configured();
        SenderSession s(f,scope,challenge,[&]{return tick;},[]{});
        assert(s.Start());
        f.onPoll=[&](size_t n){assert(!n);tick=delay;};
        if(s.CheckReady()!=(delay<1000)){
            std::cerr<<"unexpected empty poll admission at "<<delay<<" ms\n";ok=false;
        }else if(delay==1000)check_retired(f,s);
    }
    for(const int mode:{0,1,2}){
        Fake f;int64_t tick=50;f.configured();
        SenderSession s(f,scope,challenge,[&]{return tick;},[]{});
        assert(s.Start());
        if(mode==2){f.text("H2V1 VISIBLE");assert(s.CheckReady());}
        f.onPoll=[&](size_t n){
            assert(!n);
            if(mode==0)f.live=false;
            else if(mode==1)--tick;
            else tick+=250;
        };
        if(s.AllowEncode()){
            std::cerr<<"stale encode grant after empty poll, mode "<<mode<<"\n";ok=false;
        }else check_retired(f,s);
    }
    return ok;
}
bool first_fragment_deadline(){
    bool ok=true;
    for(const bool coalesced:{false,true})for(const int delay:{249,250,251}){
        Fake f;int64_t tick=0;f.configured();
        SenderSession s(f,scope,challenge,[&]{return tick;},[]{});
        assert(s.Start()&&fixtureSend(s,key,sizeof(key)));
        if(coalesced)f.visible(1);
        f.text("H2V1 VISIBLE");
        f.pollLimit=f.input.size();
        // Poll itself takes 50 ms. Only the subsequent owner probe counts
        // against the age of the bytes returned by this poll.
        bool received=false;
        f.onPoll=[&](size_t n){
            if(n){assert(n==f.pollLimit&&!received);received=true;tick=50;}
        };
        f.onCurrent=[&]{if(received)tick=50+delay;};
        const auto writes=f.writes,flushes=f.flushes;
        const bool sent=fixtureSend(s,p,sizeof(p));
        assert(received);
        if(delay<250){
            assert(sent&&s.Sent()==2&&f.writes>writes&&f.flushes==flushes+1);
            if(coalesced)assert(s.State()==Phase::Visible);
            f.onPoll=nullptr;f.onCurrent=nullptr;
            tick=300;
            if(s.CheckReady()){
                std::cerr<<"partial deadline restarted, coalesced="<<coalesced<<"\n";ok=false;
            }else check_retired(f,s);
        }else if(sent||f.writes!=writes||f.flushes!=flushes||s.Sent()!=1){
            std::cerr<<"late first fragment admitted at "<<delay<<" ms, coalesced="<<coalesced<<"\n";ok=false;
        }else check_retired(f,s);
    }
    // A continuation in a later poll cannot restart the first byte's clock.
    Fake f;int64_t tick=0;f.configured();
    SenderSession s(f,scope,challenge,[&]{return tick;},[]{});
    assert(s.Start());
    f.text("H2V1");assert(s.CheckReady());
    tick=249;f.text(" VISIBLE");assert(s.CheckReady());
    tick=250;assert(!s.CheckReady());check_retired(f,s);
    return ok;
}
bool callback_boundaries(){
    bool ok=true;
    // A successful owner probe may advance the clock. VISIBLE and its
    // subsequent CHECK must use separate, nondecreasing samples.
    {
        Fake f;int64_t tick=0;f.configured();
        f.onCurrent=[&]{++tick;};
        SenderSession s(f,scope,challenge,[&]{return tick;},[]{});
        assert(s.Start()&&fixtureSend(s,key,sizeof(key)));
        f.visible(1);
        assert(s.CheckReady()&&s.State()==Phase::Visible);
    }
    for(const int limit:{250,1000}){
        Fake f;int64_t tick=0;f.configured();
        SenderSession s(f,scope,challenge,[&]{return tick;},[]{});
        assert(s.Start());
        if(limit==250){f.text("H2V1 VISIBLE");assert(s.CheckReady());}
        bool polled=false;
        f.onPoll=[&](size_t){polled=true;};
        f.onCurrent=[&]{if(polled)tick=limit;};
        if(s.CheckReady()){
            std::cerr<<"late binding granted readiness at "<<limit<<" ms\n";ok=false;
        }else check_retired(f,s);
    }
    enum Failure { OfferWrite, AuWrite, OwnerLost, LastByte, DuringFlush };
    for(const auto mode:{OfferWrite,AuWrite,OwnerLost,LastByte,DuringFlush}){
        Fake f;int64_t tick=0;f.configured();
        SenderSession s(f,scope,challenge,[&]{return tick;},[]{});
        if(mode!=OfferWrite)assert(s.Start());
        const auto before=f.output.size();
        const auto writes=f.writes,flushes=f.flushes;
        f.onWrite=[&]{
            if(mode==OwnerLost)f.live=false;
            else if(mode==LastByte){
                if(f.output.size()==before+au::HeaderBytes+sizeof(key))tick=1000;
            }else if(mode!=DuringFlush)tick=1000;
        };
        f.onFlush=[&]{tick=1000;};
        const bool sent=mode==OfferWrite?s.Start():fixtureSend(s,key,sizeof(key));
        const bool shortWrite=mode==OfferWrite||mode==AuWrite||mode==OwnerLost;
        if(sent||(shortWrite&&f.writes!=writes+1)||f.flushes!=flushes+(mode==DuringFlush?1u:0u)){
            std::cerr<<"extra write, flush or admission in mode "<<mode<<"\n";ok=false;
        }else check_retired(f,s);
    }
    return ok;
}
bool source_age_boundaries(){
    using vrfusion_native::FrameAge;
    using vrfusion_native::ClassifySourceAge;
    enum Stage{PollDelay,WindowDelay,ValidationDelay,AckProbeDelay,FirstAbiProbeDelay,AfterFirstByte};
    bool ok=true;
    for(bool visible:{false,true})for(Stage stage:{PollDelay,WindowDelay,ValidationDelay,AckProbeDelay,FirstAbiProbeDelay,AfterFirstByte})for(int delay:{99,100,101}){
        Fake f;int64_t tick=0,born=0;f.configured();
        SenderSession s(f,scope,challenge,[&]{return tick;},[]{});
        assert(s.Start());
        if(visible){assert(fixtureSend(s,key,sizeof(key)));f.visible(1);assert(s.CheckReady()&&s.State()==Phase::Visible);}
        const auto priorOrdinal=s.Sent();const auto priorOutput=f.output.size();
        const auto priorWrites=f.writes,priorFlushes=f.flushes,priorWindows=f.windows,priorFirst=f.firstWrites;
        unsigned observations=0;bool triggered=false;
        const auto advance=[&](){if(!triggered){triggered=true;tick=born+delay;}};
        if(stage==PollDelay)f.onPoll=[&](size_t){advance();};
        if(stage==WindowDelay)f.onWindow=advance;
        if(stage==AckProbeDelay)f.onCurrent=[&](){if(observations>=3)advance();};
        if(stage==FirstAbiProbeDelay)f.onFirstProbe=advance;
        if(stage==AfterFirstByte)f.onWrite=advance;
        const auto sourceAge=[&](){
            ++observations;
            // Third source observation follows AU validation, before ordinal
            // admission. Script this clock advance at that observation.
            if(stage==ValidationDelay&&observations==3)advance();
            return ClassifySourceAge(1000,1000+tick-born,1000);
        };
        const uint8_t* data=visible?p:key;const auto size=visible?sizeof(p):sizeof(key);
        const bool sent=s.SendAu(data,size,sourceAge);
        const bool benign=delay>100&&(stage==PollDelay||stage==WindowDelay||stage==ValidationDelay);
        const bool terminal=delay>100&&(stage==AckProbeDelay||stage==FirstAbiProbeDelay);
        if(!triggered||sent==(benign||terminal)){
            std::cerr<<"source-age result mismatch visible="<<visible<<" stage="<<stage<<" delay="<<delay<<" observations="<<observations<<"\n";ok=false;continue;
        }
        if(benign){
            assert(f.output.size()==priorOutput&&f.writes==priorWrites&&f.flushes==priorFlushes&&f.firstWrites==priorFirst);
            assert(s.Sent()==priorOrdinal&&f.closes==0&&s.State()==(visible?Phase::Visible:Phase::Configured));
            assert(f.windows==priorWindows+(stage==PollDelay?0u:1u));
            // The producer's encoded discard requires an IDR. Use a newly
            // born synthetic IDR; it may still use the same ordinal, never
            // the expired frame's bytes or an extra decoder admission.
            f.onPoll=nullptr;f.onWindow=nullptr;f.onCurrent=nullptr;born=tick;
            assert(s.SendAu(key,sizeof(key),[&](){return ClassifySourceAge(1000,1000+tick-born,1000);}));
            assert(s.Sent()==priorOrdinal+1&&f.closes==0);
            const auto header=au::EncodeHeader(sizeof(key),priorOrdinal+1);
            assert(std::equal(header.begin(),header.end(),f.output.begin()+static_cast<std::ptrdiff_t>(priorOutput)));
            assert(f.output.size()==priorOutput+au::HeaderBytes+sizeof(key));
        }else if(terminal){
            // ACK state already consumed the ordinal. A failed final age
            // observation must retire it, even with zero actual bytes sent.
            assert(s.Sent()==priorOrdinal+1&&f.firstWrites==priorFirst+1&&f.output.size()==priorOutput&&f.writes==priorWrites&&f.flushes==priorFlushes);
            f.onCurrent=nullptr;f.onFirstProbe=nullptr;check_retired(f,s);
        }else{
            assert(s.Sent()==priorOrdinal+1&&f.closes==0&&f.flushes==priorFlushes+1&&f.firstWrites==priorFirst+1);
            const auto header=au::EncodeHeader(size,priorOrdinal+1);
            assert(std::equal(header.begin(),header.end(),f.output.begin()+static_cast<std::ptrdiff_t>(priorOutput)));
            assert(std::equal(data,data+size,f.output.begin()+static_cast<std::ptrdiff_t>(priorOutput+au::HeaderBytes)));
            assert(f.output.size()==priorOutput+au::HeaderBytes+size);
            if(stage==AfterFirstByte)assert(observations==4); // no source-age cuts of partial AU
        }
    }
    // At the eight-AU startup limit, an already encoded ninth picture can
    // become old while awaiting a decoder receipt. Drop it immediately at
    // the 101st millisecond and keep the healthy authenticated session.
    {
        Fake f;int64_t tick=0,born=0;unsigned waits=0;f.configured();
        SenderSession s(f,scope,challenge,[&]{return tick;},[&]{++waits;++tick;});
        assert(s.Start()&&fixtureSend(s,key,sizeof(key)));
        for(unsigned i=1;i<8;++i)assert(fixtureSend(s,p,sizeof(p)));
        const auto before=f.output.size();const auto first=f.firstWrites,windows=f.windows;
        const auto age=[&](){return ClassifySourceAge(1000,1000+tick-born,1000);};
        assert(!s.SendAu(p,sizeof(p),age)&&tick==101&&waits==101&&s.Sent()==8&&f.closes==0);
        assert(f.output.size()==before&&f.firstWrites==first&&f.windows==windows&&s.State()==Phase::Configured);
        f.visible(1);assert(s.CheckReady());born=tick;
        assert(s.SendAu(key,sizeof(key),age)&&s.Sent()==9&&s.State()==Phase::Visible);
    }
    // Unknown age (including observer exceptions) is never treated as a
    // reusable discard. Same for actual owner loss before qualification.
    for(unsigned mode=0;mode<4;++mode){
        Fake f;int64_t tick=0;f.configured();
        SenderSession s(f,scope,challenge,[&]{return tick;},[]{});assert(s.Start());
        const auto writes=f.writes;const auto before=f.output.size();
        if(mode==2)f.onWindow=[&](){f.live=false;};
        assert(!s.SendAu(key,sizeof(key),[&]()->FrameAge{
            if(mode==0)return FrameAge::Invalid;
            if(mode==1)throw std::runtime_error("synthetic age observer");
            if(mode==3){f.live=false;return FrameAge::Expired;}
            return FrameAge::Fresh;
        }));
        assert(!s.Sent()&&f.writes==writes&&f.output.size()==before);check_retired(f,s);
    }
    return ok;
}
void fail_closed(){
    for(int mode=0;mode<7;++mode){Fake f;int64_t tick=0;if(mode!=0)f.configured();SenderSession s(f,scope,challenge,[&]{return tick;},[&]{++tick;});
        if(mode==0){assert(!s.Start());}
        else{assert(s.Start());if(mode==1){assert(!fixtureSend(s,p,sizeof(p)));}
        else if(mode==2){f.failWrite=true;assert(!fixtureSend(s,key,sizeof(key)));}
        else if(mode==3){f.visible(1);assert(!s.AllowEncode());}
        else if(mode==4){assert(fixtureSend(s,key,sizeof(key)));f.visible(1);assert(s.AllowEncode());f.visible(1);assert(!s.AllowEncode());}
        else if(mode==5){f.text("H2V1 VISIBLE");assert(s.AllowEncode());tick=250;assert(!s.AllowEncode());}
        else{f.live=false;assert(!s.AllowEncode());}}
        assert(s.State()==Phase::Retired&&f.closes==1);
    }
}
}
int main(){
    startup();no_ninth();delayed_does_not_renew();fail_closed();
    if(!poll_boundaries()||!callback_boundaries()||!first_fragment_deadline()||!source_age_boundaries())return 1;
    std::cout<<"H2 native authenticated sender: startup, delayed ACK, poll, callback, source age and write boundaries PASS\n";
}
