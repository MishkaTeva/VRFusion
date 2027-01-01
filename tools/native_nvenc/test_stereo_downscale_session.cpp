// CPU only. On Windows also exercise the consumer without attach(), a GPU,
// Winsock startup or a real shared mapping. Link as for consumer.cpp.
#ifdef _WIN32
#define wmain unused_consumer_wmain
#include "consumer.cpp"
#undef wmain
#else
#include "stereo_downscale_session.h"
#endif
#include <cstdlib>
#include <iostream>
#include <stdexcept>
using namespace vrfusion_native::downscale;
#define CHECK(v) do {if(!(v)){std::cerr<<"failed: "<<#v<<" line "<<__LINE__<<'\n';std::exit(1);}} while(false)

namespace {
constexpr Source input{7,2160,1080,28,1,1,1};
constexpr FrameEvidence scene{41,2,2,5,4,true,true};
struct FakePeer {
    DecoderAck ack{{7,41,Codec::H264Sdr,1440,720,90,true},2,L"fixture",6004};
    Request request{true,41,Codec::H264Sdr,720,90};
    int reads=0;
    Selection Select(){
        return {request,[this](){++reads;return ack;}};
    }
    ScaleSession Open(){
        return ScaleSession(Select(),input,request.codec,request.fps,L"fixture",6004,2);
    }
};

void CheckNegotiation(){
    FakePeer peer;
    peer.request.explicitOptIn=false;
    CHECK(!peer.Open().Valid()&&peer.reads==0);
    peer.request.explicitOptIn=true;
    CHECK(!ScaleSession({peer.request,{}},input,Codec::H264Sdr,90,L"fixture",6004,2).Valid());
    CHECK(!ScaleSession(peer.Select(),input,Codec::HevcSdr,90,L"fixture",6004,2).Valid());
    CHECK(!ScaleSession(peer.Select(),input,Codec::H264Sdr,60,L"fixture",6004,2).Valid());
    for(auto codec:{Codec::Main10,Codec::Hdr10,Codec::Hlg,Codec::Hdr10Plus,Codec::DolbyP81}){
        peer.ack.peer.codec=peer.request.codec=codec;
        CHECK(!peer.Open().Valid());
    }
    for(auto codec:{Codec::H264Sdr,Codec::HevcSdr}){
        peer.ack.peer.codec=peer.request.codec=codec;
        for(double rate:{59.94,60.,90.,120.}){
            peer.ack.peer.fps=peer.request.fps=rate;
            auto session=peer.Open();
            CHECK(session.Valid()&&session.Geometry().Width()==1440&&session.Geometry().Height()==720);
            CHECK(session.CheckFrame(7,scene,ScaleStage::Dispatch,false,false));
            CHECK(session.CheckFrame(7,scene,ScaleStage::Submit,true,false));
            CHECK(session.Current(7,2));
            peer.ack.epoch=3;
            CHECK(session.Current(7,3));
            peer.ack.epoch=4;
            CHECK(session.Current(7,4));
            peer.ack.epoch=2;
            CHECK(!session.Current(7,2));
        }
    }
    peer.ack.peer.fps=peer.request.fps=59.9404;
    CHECK(!peer.Open().Valid()); // different from the encoder's rounded rate
}

template<class Mutate> void CheckRevocation(Mutate mutate){
    FakePeer peer;
    auto session=peer.Open();
    CHECK(session.CheckFrame(7,scene,ScaleStage::Dispatch,false,false));
    const auto original=peer.ack;
    mutate(peer.ack);
    CHECK(!session.CheckFrame(7,scene,ScaleStage::Submit,true,false));
    CHECK(!peer.Open().Valid());
    peer.ack=original;
    CHECK(!session.Current(7,2)); // a later good observation cannot resurrect it
}
void CheckOwnership(){
    CheckRevocation([](DecoderAck& a){a.peer.exactCurrentAck=false;});
    CheckRevocation([](DecoderAck& a){++a.peer.generation;});
    CheckRevocation([](DecoderAck& a){++a.peer.sessionRevision;});
    CheckRevocation([](DecoderAck& a){a.peer.codec=Codec::HevcSdr;});
    CheckRevocation([](DecoderAck& a){a.peer.width=2160;});
    CheckRevocation([](DecoderAck& a){a.peer.height=1080;});
    CheckRevocation([](DecoderAck& a){a.peer.fps=60;});
    CheckRevocation([](DecoderAck& a){++a.epoch;});
    CheckRevocation([](DecoderAck& a){a.host=L"other";});
    CheckRevocation([](DecoderAck& a){++a.port;});
    FakePeer peer;
    CHECK(!peer.Open().Current(8,2));
    CHECK(!peer.Open().Current(7,3));
    CHECK(!peer.Open().CheckFrame(7,scene,ScaleStage::Dispatch,true,false));
    CHECK(!peer.Open().CheckFrame(7,scene,ScaleStage::Submit,false,false));
    CHECK(!peer.Open().CheckFrame(7,scene,ScaleStage::Submit,true,true));
    for(int i=0;i<5;++i){
        auto f=scene;
        if(i==0)f.keyHeld=false;
        if(i==1)f.exactCurrentOwner=false;
        if(i==2)f.seq=f.lastSeq;
        if(i==3)++f.currentEpoch;
        if(i==4)++f.sessionRevision;
        CHECK(!peer.Open().CheckFrame(7,f,ScaleStage::Dispatch,false,false));
    }
}

#ifdef _WIN32
void CheckConsumer(){
    FakePeer peer;
    wchar_t exe[]=L"consumer",host[]=L"--host",name[]=L"fixture",stop[]=L"--stop-file",path[]=L"unused";
    wchar_t option[]=L"--test-downscale-eye",eye[]=L"720";
    wchar_t* argv[]={exe,host,name,stop,path,option,eye};
    CHECK(!parse(5,argv).downscale.request.explicitOptIn);
#ifndef VRFUSION_TEST_DOWNSCALE
    try{(void)parse(7,argv);CHECK(false);}
    catch(const std::invalid_argument& e){CHECK(std::string(e.what())=="unknown argument");}
#endif
    Args args;
    args.host=L"fixture";args.fps=90;args.codec=L"h264";
    args.downscale=peer.Select();
    args.downscale.request.explicitOptIn=false;
    Consumer direct(args);
    direct.configureScale();
    CHECK(!direct.scale&&direct.EncodeWidth()==2160&&direct.EncodeHeight()==1080&&peer.reads==0);
    args.downscale=peer.Select();
    args.hdr=L"sdr10";args.codec=L"hevc";
    Consumer hdr(args);
    try{hdr.configureScale();CHECK(false);}catch(const std::runtime_error&){CHECK(!hdr.scale);}
    args.hdr=L"off";args.codec=L"h264";
    State state{};
    state.generation=7;state.producerPid=1;
    Store64(&state.epoch,2);Store32(&state.status,kActive);
    bool changeEpoch=false;
    args.downscale.current=[&](){
        if(changeEpoch)Store64(&state.epoch,3);
        return peer.ack;
    };
    Consumer c(args);
    struct Detach { Consumer& c; ~Detach(){c.claimed=false;c.st=nullptr;} } detach{c};
    c.st=&state;c.gen=7;c.producer=1;c.claimed=c.active=true;
    Store32(&state.consumerPid,static_cast<LONG>(c.pid));
    Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
    c.configureScale();
    CHECK(c.scale&&c.EncodeWidth()==1440&&c.EncodeHeight()==720);
    SlotIn slot;
    slot.held=true;slot.seq=5;slot.epoch=2;slot.qpc=ticks();
    CHECK(c.checkScaleFrame(slot,ScaleStage::Dispatch).keyHeld);
    slot.mapped=static_cast<void*>(&state);
    CHECK(c.checkScaleFrame(slot,ScaleStage::Submit).seq==5);
    peer.ack.peer.exactCurrentAck=false;
    try{c.send("x",1,2,ticks());CHECK(false);}
    catch(const std::runtime_error& e){
        CHECK(std::string(e.what())=="downscale peer changed"&&!c.scale->Valid());
    }
    peer.ack.peer.exactCurrentAck=true;
    Consumer race(args);
    Detach detachRace{race};
    race.st=&state;race.gen=7;race.producer=1;race.claimed=race.active=true;
    race.configureScale();
    changeEpoch=true;
    try{race.send("x",1,2,ticks());CHECK(false);}
    catch(const std::runtime_error& e){
        CHECK(std::string(e.what())=="downscale epoch changed during acknowledgement");
    }
}
#endif
}
int main(){
    CheckNegotiation();
    CheckOwnership();
#ifdef _WIN32
    CheckConsumer();
#endif
    std::cout<<"H2 downscale session CPU checks passed\n";
}
