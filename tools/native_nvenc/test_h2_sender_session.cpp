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
    bool Current()noexcept override{return live;}
    bool Window(unsigned ms)noexcept override{assert(ms>0&&ms<=1000);++windows;return live;}
    ptrdiff_t Write(const uint8_t* data,size_t n)noexcept override{if(failWrite||!live)return -1;const auto k=(std::min)(n,size_t{3});output.insert(output.end(),data,data+k);return static_cast<ptrdiff_t>(k);}
    bool Flush()noexcept override{return live;}
    ptrdiff_t Poll(uint8_t* data,size_t n)noexcept override{if(!live)return -1;const auto k=(std::min)({n,input.size(),size_t{17}});for(size_t i=0;i<k;++i){data[i]=input.front();input.pop_front();}return static_cast<ptrdiff_t>(k);}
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
int main(){startup();no_ninth();delayed_does_not_renew();fail_closed();std::cout<<"H2 native authenticated sender: startup, delayed ACK, partial and fail-closed cases PASS\n";}
