#include "audio_protocol.h"
#include <cassert>
#include <iostream>
using namespace vraudio;
int main(){
    std::array<uint8_t,max_payload> pcm{};pcm[0]=0x5a;pcm.back()=0x9c;
    auto a=packet({Kind::Playback,2,480,0},pcm.data());
    auto b=packet({Kind::Status,1,0,3});
    assert(a.size()==1932&&b.size()==12);
    assert(a[0]=='V'&&a[4]==1&&a[5]==2&&a[6]==0xe0&&a[7]==1);
    a.insert(a.end(),b.begin(),b.end());
    Decoder d;int frames=0;
    for(auto byte:a)d.feed(&byte,1,[&](Header h,const uint8_t* payload,size_t n){
        if(frames++==0){assert(h.kind==Kind::Playback&&n==1920&&payload[0]==0x5a&&payload[n-1]==0x9c);}
        else {assert(h.kind==Kind::Status&&h.seq==3&&h.channels==1&&n==0);}
    });
    assert(frames==2&&!d.incomplete());
    for(auto h:{Header{Kind::Playback,1,480,0},Header{Kind::Mic,3,480,0},Header{Kind::Mic,1,481,0},
        Header{Kind::Status,0,0,2},Header{Kind::Status,1,0,1},Header{Kind::Desired,0,1,3},Header{Kind::Desired,0,0,4}}){
        bool rejected=false;try{(void)encode(h);}catch(const std::runtime_error&){rejected=true;}assert(rejected);
    }
    Sequence seq;seq.accept(0);seq.accept(1);bool bad=false;try{seq.accept(3);}catch(const std::runtime_error&){bad=true;}assert(bad);
    assert(valid_token("0123456789abcdef0123456789abcdef")&&!valid_token("ABC"));
    std::cout<<"VRA1 protocol split/combined/invalid/sequence PASS\n";
}
