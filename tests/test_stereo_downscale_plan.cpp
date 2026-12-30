#ifdef _WIN32
#define NOMINMAX
#include "../tools/native_nvenc/stereo_downscale_gpu.h"
#else
#include "../tools/native_nvenc/stereo_downscale_plan.h"
#endif
#include <cstdlib>
#include <iostream>
#include <limits>
#include <random>
using namespace vrfusion_native::downscale;
#define CHECK(v) do {if(!(v)){std::cerr<<"failed: "<<#v<<" line "<<__LINE__<<'\n';std::exit(1);}} while(false)

int main(){
#ifdef _WIN32
    // Compile the actual candidate shader in Windows CI, never create a device.
    Microsoft::WRL::ComPtr<ID3DBlob> code,errors;
    CHECK(SUCCEEDED(D3DCompile(kAreaShader,sizeof(kAreaShader)-1,nullptr,nullptr,nullptr,"main","cs_5_0",
                              D3DCOMPILE_ENABLE_STRICTNESS|D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&errors)));
    CHECK(code && code->GetBufferSize()>0);
#endif
    const Source src{11,2160,1080,28,1,1,1};
    const Request req{true,25,Codec::HevcSdr,720,59.94};
    const PeerGeometry peer{11,25,Codec::HevcSdr,1440,720,59.94,true};
    const Plan p=MakePlan(req,src,peer);
    auto avc=req;avc.codec=Codec::H264Sdr;
    auto avcAck=peer;avcAck.codec=Codec::H264Sdr;
    CHECK(MakePlan(avc,src,avcAck).disposition==Disposition::PrivateSdrScale);
    CHECK(p.disposition==Disposition::PrivateSdrScale&&p.Width()==1440&&p.Height()==720);
    auto off=req;off.explicitOptIn=false;
    CHECK(MakePlan(off,{},{}).disposition==Disposition::Bypass);
    CHECK(MakePlan(off,{},{}).Width()==2160&&MakePlan(off,{},{}).Height()==1080);
    CHECK(!ReferencePixel(MakePlan(off,{},{}),0,0,[](unsigned,unsigned)->Pixel{std::abort();}));
    for(auto codec:{Codec::Main10,Codec::Hdr10,Codec::Hlg,Codec::Hdr10Plus,Codec::DolbyP81}) {
        auto r=req;r.codec=codec;
        auto ack=peer;ack.codec=codec;
        CHECK(MakePlan(r,src,ack).disposition==Disposition::Rejected);
    }
    for(unsigned eye:{0u,2u,538u,541u,1079u,1080u,1082u,~0u}) {
        auto r=req;r.outputEye=eye;
        auto ack=peer;ack.width=eye*2;ack.height=eye;
        CHECK(MakePlan(r,src,ack).disposition==Disposition::Rejected);
    }
    for(int i=0;i<7;++i) {
        auto s=src;
        switch(i){case 0:s.generation=0;break;case 1:--s.width;break;case 2:--s.height;break;
            case 3:s.format=87;break;case 4:s.mips=2;break;case 5:s.arraySize=2;break;case 6:s.samples=4;break;}
        CHECK(MakePlan(req,s,peer).disposition==Disposition::Rejected);
    }
    for(int i=0;i<7;++i) {
        auto ack=peer;
        switch(i){case 0:ack.generation++;break;case 1:ack.sessionRevision++;break;case 2:ack.exactCurrentAck=false;break;
            case 3:ack.width++;break;case 4:ack.height++;break;case 5:ack.fps=60;break;case 6:ack.codec=Codec::H264Sdr;break;}
        CHECK(MakePlan(req,src,ack).disposition==Disposition::Rejected);
    }
    auto r=req;r.fps=std::numeric_limits<double>::quiet_NaN();CHECK(MakePlan(r,src,peer).disposition==Disposition::Rejected);
    r=req;r.sessionRevision=0;CHECK(MakePlan(r,src,peer).disposition==Disposition::Rejected);
    const FrameEvidence frame{25,2,2,100,99,true,true};
    CHECK(MatchesFrame(p,src,frame));
    for(int i=0;i<6;++i) {
        auto f=frame;
        switch(i){case 0:f.sessionRevision++;break;case 1:f.currentEpoch++;break;case 2:f.epoch=0;break;
            case 3:f.seq=f.lastSeq;break;case 4:f.exactCurrentOwner=false;break;case 5:f.keyHeld=false;break;}
        CHECK(!MatchesFrame(p,src,f));
    }
    auto newSource=src;newSource.generation++;CHECK(!MatchesFrame(p,newSource,frame));
    auto black=frame;black.epoch=black.currentEpoch=3;CHECK(MatchesFrame(p,src,black));
    auto invalidFrame=frame;invalidFrame.epoch=invalidFrame.currentEpoch=UINT64_MAX;
    CHECK(!MatchesFrame(p,src,invalidFrame));
    invalidFrame=frame;invalidFrame.seq=UINT64_MAX;CHECK(!MatchesFrame(p,src,invalidFrame));
    // Exhaustive independent area invariant: every allowed even eye size
    // and every output coordinate covers exactly one rational interval.
    uint64_t coordinates=0;
    for(unsigned n=540;n<1080;n+=2){
        auto request=req;request.outputEye=n;
        auto receipt=peer;receipt.width=2*n;receipt.height=n;
        CHECK(MakePlan(request,src,receipt).disposition==Disposition::PrivateSdrScale);
        for(unsigned x=0;x<n;++x){
            auto a=Area(n,x);CHECK(a&&a->count>=1&&a->count<=3);
            unsigned sum=0;
            for(unsigned k=0;k<a->count;++k) {
                const auto t=a->taps[k];
                CHECK(t.index<1080&&t.weight>0&&t.weight<=n);
                if(k) CHECK(t.index==a->taps[k-1].index+1);
                sum+=t.weight;
            }
            CHECK(sum==1080);
            const auto left=a->taps[0],right=a->taps[a->count-1];
            // Independent boundary reconstruction, not overlap calculation.
            CHECK(left.index*n+n-left.weight==x*1080);
            CHECK(right.index*n+right.weight==(x+1)*1080);
            ++coordinates;
        }
    }
    // Eye-pure color and edge checks at fractional 2/3 scale. Pixel callback
    // asserts no access out of source, with exact black-alpha preservation.
    const auto solid=[](unsigned x,unsigned y){
        CHECK(x<2160&&y<1080);
        return x<1080?Pixel{255,0,0,255}:Pixel{0,255,255,255};
    };
    for(unsigned x:{0u,719u,720u,1439u})for(unsigned y:{0u,719u}){
        const auto v=ReferencePixel(p,x,y,solid);
        CHECK(v&&*v==(x<720?Pixel{255,0,0,255}:Pixel{0,255,255,255}));
        CHECK(ReferencePixel(p,x,y,[](unsigned,unsigned){return Pixel{};})==Pixel{});
    }
    // Linear-light 50% white+black yields approximately 188 rather than 128.
    auto halfReq=req;halfReq.outputEye=540;
    auto halfAck=peer;halfAck.width=1080;halfAck.height=540;
    auto half=MakePlan(halfReq,src,halfAck);
    CHECK(ReferencePixel(half,0,0,[](unsigned x,unsigned){return x%2?Pixel{255,255,255,255}:Pixel{};})==
        (Pixel{188,188,188,128}));
    // Right eye leftmost footprint at 720: width 1.5 source pixels,
    // one white + half black = 2/3 linear -> sRGB 213.
    CHECK(ReferencePixel(p,720,0,[](unsigned x,unsigned){CHECK(x>=1080);return x==1080?Pixel{255,255,255,255}:Pixel{};})==
        (Pixel{213,213,213,170}));
    CHECK(!ReferencePixel(p,p.Width(),0,solid)&&!ReferencePixel(p,0,p.Height(),solid));
    // Independent 2D rectangle integral oracle at random rational scales.
    // The white rectangle is piecewise constant; analytically intersect its
    // continuous area with the destination footprint, without source taps.
    std::mt19937 rng(17023);
    for(unsigned i=0;i<4000;++i){
        const unsigned n=540+2*(rng()%270),eye=rng()%2,x=rng()%n,y=rng()%n;
        const unsigned ax=rng()%1080,ay=rng()%1080,bx=ax+1+rng()%(1080-ax),by=ay+1+rng()%(1080-ay);
        auto request=req;request.outputEye=n;
        auto receipt=peer;receipt.width=2*n;receipt.height=n;
        const auto plan=MakePlan(request,src,receipt);
        const auto pixel=ReferencePixel(plan,eye*n+x,y,[&](unsigned sx,unsigned sy){
            CHECK(sx/1080==eye&&sy<1080);
            const auto local=sx%1080;
            return local>=ax&&local<bx&&sy>=ay&&sy<by?Pixel{255,255,255,255}:Pixel{};
        });
        const double step=1080./n;
        const auto overlap=[](double a,double b,double c,double d){return (std::max)(0.,(std::min)(b,d)-(std::max)(a,c));};
        const double ratio=overlap(x*step,(x+1)*step,ax,bx)*overlap(y*step,(y+1)*step,ay,by)/(step*step);
        const double gamma=ratio<=.0031308?12.92*ratio:1.055*std::pow(ratio,1./2.4)-.055;
        const int gray=static_cast<int>(std::lround(255*gamma)),alpha=static_cast<int>(std::lround(255*ratio));
        CHECK(pixel&&std::abs(static_cast<int>((*pixel)[0])-gray)<=1&&
            (*pixel)[0]==(*pixel)[1]&&(*pixel)[1]==(*pixel)[2]&&std::abs(static_cast<int>((*pixel)[3])-alpha)<=1);
    }
    std::cout<<"STEREO_DOWNSCALE_PLAN_PASS ("<<coordinates<<" exact axis footprints)\n";
}
