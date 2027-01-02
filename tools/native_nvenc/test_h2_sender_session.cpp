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
    std::function<void()> onCurrent,onWrite,onFlush;
    unsigned writes=0,flushes=0;
    size_t pollLimit=17;
    bool Current()noexcept override{if(onCurrent)onCurrent();return live;}
    bool Window(unsigned ms)noexcept override{assert(ms>0&&ms<=1000);++windows;return live;}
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
void startup(){
    Fake f;int64_t tick=0;bool inject=false;f.configured();SenderSession s(f,scope,challenge,[&]{return tick;},[&]{++tick;if(inject){f.visible(1);inject=false;}});
    assert(s.Start()&&s.Decoder()==7&&s.State()==Phase::Configured);
    const auto offer=wire::Encode({wire::Kind::Offer,scope,0,0,{}},challenge);assert(std::string(f.output.begin(),f.output.end())==offer);
    assert(s.SendAu(key,sizeof(key)));for(int i=1;i<8;++i)assert(s.SendAu(p,sizeof(p)));
    assert(s.Sent()==8&&s.State()==Phase::Configured);inject=true;assert(s.SendAu(p,sizeof(p)));assert(s.Sent()==9&&s.State()==Phase::Visible&&tick>0);
    s.Stop();assert(f.closes==1&&!s.AllowEncode());
}
void no_ninth(){Fake f;int64_t tick=0;f.configured();SenderSession s(f,scope,challenge,[&]{return tick;},[&]{++tick;});assert(s.Start());assert(s.SendAu(key,sizeof(key)));for(int i=1;i<8;++i)assert(s.SendAu(p,sizeof(p)));const auto before=f.output.size();assert(!s.SendAu(p,sizeof(p))&&s.Sent()==8&&f.output.size()==before&&f.closes==1);}
void delayed_does_not_renew(){Fake f;int64_t tick=0;f.configured();SenderSession s(f,scope,challenge,[&]{return tick;},[&]{++tick;});assert(s.Start());assert(s.SendAu(key,sizeof(key)));assert(s.SendAu(p,sizeof(p)));assert(s.SendAu(p,sizeof(p)));tick=10;f.visible(1);assert(s.AllowEncode());tick=900;f.visible(2);assert(s.AllowEncode());tick=1010;assert(!s.AllowEncode()&&f.closes==1);}
void check_retired(Fake& f,SenderSession& s){
    const auto before=f.output.size();
    assert(s.State()==Phase::Retired&&f.closes==1);
    f.live=true; // a later successful probe cannot resurrect this session
    assert(!s.CheckReady()&&!s.AllowEncode()&&!s.SendAu(key,sizeof(key)));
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
        assert(s.Start()&&s.SendAu(key,sizeof(key)));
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
        const bool sent=s.SendAu(p,sizeof(p));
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
        assert(s.Start()&&s.SendAu(key,sizeof(key)));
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
        const bool sent=mode==OfferWrite?s.Start():s.SendAu(key,sizeof(key));
        const bool shortWrite=mode==OfferWrite||mode==AuWrite||mode==OwnerLost;
        if(sent||(shortWrite&&f.writes!=writes+1)||f.flushes!=flushes+(mode==DuringFlush?1u:0u)){
            std::cerr<<"extra write, flush or admission in mode "<<mode<<"\n";ok=false;
        }else check_retired(f,s);
    }
    return ok;
}
void fail_closed(){
    for(int mode=0;mode<7;++mode){Fake f;int64_t tick=0;if(mode!=0)f.configured();SenderSession s(f,scope,challenge,[&]{return tick;},[&]{++tick;});
        if(mode==0){assert(!s.Start());}
        else{assert(s.Start());if(mode==1){assert(!s.SendAu(p,sizeof(p)));}
        else if(mode==2){f.failWrite=true;assert(!s.SendAu(key,sizeof(key)));}
        else if(mode==3){f.visible(1);assert(!s.AllowEncode());}
        else if(mode==4){assert(s.SendAu(key,sizeof(key)));f.visible(1);assert(s.AllowEncode());f.visible(1);assert(!s.AllowEncode());}
        else if(mode==5){f.text("H2V1 VISIBLE");assert(s.AllowEncode());tick=250;assert(!s.AllowEncode());}
        else{f.live=false;assert(!s.AllowEncode());}}
        assert(s.State()==Phase::Retired&&f.closes==1);
    }
}
}
int main(){
    startup();no_ninth();delayed_does_not_renew();fail_closed();
    if(!poll_boundaries()||!callback_boundaries()||!first_fragment_deadline())return 1;
    std::cout<<"H2 native authenticated sender: startup, delayed ACK, poll, callback and write boundaries PASS\n";
}
