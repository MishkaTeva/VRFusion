#include "../driver_vrfusion/src/depth_hand_gesture_preview.h"
#include <cstdlib>
#include <iostream>
#include <array>
#include <limits>
#include <cmath>

using namespace vrfusion::depth_hand_preview;
#define CHECK(x) do {if(!(x)){std::cerr<<"failed: "<<#x<<" at "<<__LINE__<<'\n';std::exit(1);}}while(false)
static constexpr Scope scope{0x100000001ULL,0x100000002ULL,0x100000003ULL,19,Hand::Left,Provenance::Synthetic};
static constexpr Controls safe{true,true,true,false};
struct Scene {
    static constexpr unsigned side=64,center=32;
    std::array<Pixel,side*side> pixels{};
    unsigned radius=8,depth=1200;
    Scene(unsigned r,unsigned d):radius(r),depth(d){
        for(auto& p:pixels)p={static_cast<uint16_t>(d+300),Label::Background};
    }
    void Put(int x,int y,Label label=Label::SelectedHand,int delta=0){
        CHECK(x>=-32&&x<32&&y>=-32&&y<32);
        const auto z=static_cast<uint16_t>(static_cast<int>(depth)+delta);
        pixels[static_cast<std::size_t>((y+32)*64+x+32)]={z,label};
    }
    void Core(){
        const int r=static_cast<int>(radius);
        for(int y=-r;y<=r;++y)for(int x=-r;x<=r;++x)
            if(x*x+y*y<=r*r)Put(x,y);
    }
    // Synthetic digit silhouettes on a circle, not actual Kinect samples.
    // Four parallel fingers plus an optional lateral thumb, with one-pixel
    // gaps. Rotate/reflection by exact integer grid transforms.
    void Palm(int turn=0,bool thumb=true){
        const int r=static_cast<int>(radius);
        const auto rotated=[&](int x,int y){
            switch(turn){case 0:Put(x,y);break;case 1:Put(-y,x);break;
            case 2:Put(-x,-y);break;case 3:Put(y,-x);break;
            case 4:Put(-x,y);break;default:Put(x,-y);}
        };
        Core();
        const int offset=r>=8?4:2;
        const int half=r>=8?1:0;
        for(int x0:{-3*offset/2,-offset/2,offset/2,3*offset/2}){
            for(int y=-(r*2+2);y<=-r/2;++y)
                for(int x=x0-half;x<=x0+half;++x)rotated(x,y);
        }
        if(thumb){
            for(int x=-(r*2);x<=-r/2;++x)
                for(int y=1;y<=3;++y)rotated(x,y);
        }
    }
    Frame FrameAt(uint64_t seq,uint64_t time,Scope sc=scope) const {
        return {sc,seq,time,true,true,true,{pixels.data(),pixels.size(),100,80,
            side,side,center,center,radius,depth}};
    }
};
static void ShapeOracle(){
    unsigned count=0;
    for(unsigned radius:{6u,8u,10u}){
        for(unsigned depth:{600u,1200u,3200u}){
            Scene fist(radius,depth);fist.Core();
            auto e=Analyze(fist.FrameAt(1,100),scope,100);
            CHECK(e.shape==Shape::Fist&&e.fistScore==4&&e.openScore<4&&e.handPixels>0);
            ++count;
            for(int turn=0;turn<6;++turn){
                for(bool thumb:{false,true}){
                    Scene palm(radius,depth);palm.Palm(turn,thumb);
                    e=Analyze(palm.FrameAt(1,100),scope,100);
                    if(e.shape!=Shape::OpenPalm){
                        std::cerr<<"r "<<radius<<" turn "<<turn<<" thumb "<<thumb
                                 <<" open "<<e.openScore<<" fist "<<e.fistScore
                                 <<" pixels "<<e.handPixels<<" lobes "<<e.validLobes<<'\n';
                    }
                    CHECK(e.shape==Shape::OpenPalm&&e.openScore==4&&e.validLobes>=3&&e.validLobes<=5);
                    ++count;
                }
            }
        }
    }
    std::cout<<"synthetic shape cases "<<count<<'\n';
}
static void Unknown(){
    Scene palm(8,1200);palm.Palm();
    const auto valid=palm.FrameAt(1,100);
    for(int f=0;f<18;++f){
        Scene s=palm;auto x=s.FrameAt(1,100);
        switch(f){
        case 0:s.Put(0,0,Label::Background,300);break; // missing core
        case 1:s.Put(20,20);break; // detached noisy/corner pixel
        case 2:s.Put(0,0,Label::Occluder,-40);break;
        case 3:s.Put(15,15,Label::Background,-80);break; // nearer unknown object
        case 4:s.Put(0,0,Label::SelectedHand,45);break; // adjacent depth gap
        case 5:s.Put(0,0,Label::OtherHand,0);break;
        case 6:s.Put(-20,20,Label::Foreign,0);break;
        case 7:s.Put(-20,20,Label::Unknown,300);break;
        case 8:s.Put(-20,20,Label::Background,-1200);break;
        case 9:x.uniqueMeasuredHand=false;break;
        case 10:x.separatedHands=false;break;
        case 11:x.segmentationKnown=false;break;
        case 12:x.roi.count--;break;
        case 13:x.roi.data=nullptr;break;
        case 14:x.roi.originX=300;break;
        case 15:x.roi.centerX=15;break;
        case 16:x.roi.palmRadiusPx=5;break;
        case 17:x.roi.width=(std::numeric_limits<unsigned>::max)();break;
        }
        CHECK(Analyze(x,scope,100).shape==Shape::Unknown);
    }
    // Equal-score partial hypothesis: one thin extended digit is neither
    // an open palm nor a compact fist; no synthetic pinch intent.
    Scene partial(8,1200);partial.Core();
    for(int y=-15;y<=-6;++y)partial.Put(0,y);
    const auto e=Analyze(partial.FrameAt(1,100),scope,100);
    CHECK(e.shape==Shape::Unknown&&e.openScore==e.fistScore);
    Scene sparse(8,1200);sparse.Put(0,0);
    CHECK(Analyze(sparse.FrameAt(1,100),scope,100).shape==Shape::Unknown);
    CHECK(Analyze(valid,scope,199).shape==Shape::OpenPalm);
    CHECK(Analyze(valid,scope,200).shape==Shape::Unknown);
    CHECK(Analyze(valid,scope,99).shape==Shape::Unknown);
    Scope foreign=scope;foreign.generation=3;
    CHECK(Analyze(valid,foreign,100).shape==Shape::Unknown);
}
static void Neutral(Intent i){CHECK(!i.grip()&&!i.trigger()&&i.action==DraftAction::Neutral);}
static void Grip(Intent i){CHECK(i.grip()&&!i.trigger()&&i.action==DraftAction::Grip);}
struct Fixture {
    Scene palm{8,1200},fist{8,1200};
    Preview preview{true,scope};
    uint64_t seq=0,t=100;
    Fixture(){palm.Palm();fist.Core();}
    Intent Send(const Scene& scene,Controls c=safe,uint64_t dt=40){
        const auto i=preview.Update(scene.FrameAt(++seq,t),c,t);
        t+=dt;return i;
    }
    void Arm(){for(int i=0;i<4;++i)Neutral(Send(palm));}
    void Engage(){
        for(int i=0;i<3;++i)Neutral(Send(fist));
        Grip(Send(fist)); // 120ms of consecutive fist evidence
    }
};
static void Lifecycle(){
    Fixture f;
    for(int i=0;i<7;++i)Neutral(f.Send(f.fist)); // startup fist cannot arm
    f.Arm();f.Engage();
    Neutral(f.Send(f.palm)); // immediate grip release
    // One-frame open is insufficient to rearm.
    for(int i=0;i<4;++i)Neutral(f.Send(f.fist));
    f.Arm();f.Engage();
    auto menu=safe;menu.menuOpen=true;
    Neutral(f.preview.Poll(scope,menu,f.t));
    Neutral(f.Send(f.fist,menu));
    for(int i=0;i<4;++i)Neutral(f.Send(f.fist));
    f.Arm();f.Engage();
    const uint64_t last=f.t-40;
    Grip(f.preview.Poll(scope,safe,last+99));
    Neutral(f.preview.Poll(scope,safe,last+100));
    // Fresh sequence after an expired gap must prove neutral again.
    f.t=last+101;
    Neutral(f.Send(f.fist));
    f.Arm();f.Engage();
    auto disabled=safe;disabled.localOptIn=false;
    Neutral(f.Send(f.palm,disabled)); // disabled synthetic release not proof
    Neutral(f.Send(f.fist));
    f.Arm();f.Engage();
}
static void Faults(){
    for(int mode=0;mode<10;++mode){
        Fixture f;f.Arm();f.Engage();
        auto x=f.fist.FrameAt(++f.seq,f.t);
        auto c=safe;uint64_t now=f.t;
        switch(mode){
        case 0:c.connected=false;break;
        case 1:c.trackingValid=false;break;
        case 2:x.uniqueMeasuredHand=false;break;
        case 3:x.separatedHands=false;break;
        case 4:x.scope.hand=Hand::Right;break;
        case 5:x.scope.body=20;break;
        case 6:x.scope.epoch=2;break;
        case 7:x.scope.generation=3;break;
        case 8:x.capturedMs-=80;break; // clock rollback
        case 9:now-=80;break; // caller clock rollback
        }
        Neutral(f.preview.Update(x,c,now));
        f.t+=40;
        Neutral(f.Send(f.fist));
        if(mode<4){f.Arm();f.Engage();}
        else {
            // Different role/epoch/clock requires new externally authorized
            // Preview even if old scope appears again (ABA).
            f.Arm();
            for(int i=0;i<5;++i)Neutral(f.Send(f.fist));
        }
    }
    Fixture f;f.Arm();f.Engage();
    auto x=f.fist.FrameAt(f.seq,f.t); // replay
    Neutral(f.preview.Update(x,safe,f.t));
    Neutral(f.Send(f.fist));
    x=f.fist.FrameAt(f.seq+2,f.t); // sequence skipped
    Neutral(f.preview.Update(x,safe,f.t));
    f.seq+=2;f.t+=40;
    Neutral(f.Send(f.fist));f.Arm();f.Engage();
    Preview off(false,scope);
    Neutral(off.Update(f.fist.FrameAt(1,100),safe,100));Neutral(off.Poll(scope,safe,100));
    Preview wrap(true,scope);
    Neutral(wrap.Update(f.palm.FrameAt(UINT64_MAX,UINT64_MAX-1),safe,UINT64_MAX-1));
    Neutral(wrap.Update(f.fist.FrameAt(0,UINT64_MAX),safe,UINT64_MAX));
}
static void NoisyAndScopeOracle(){
    // Bounded depth variation preserves the synthetic silhouette; a single
    // invalid depth or abrupt internal step must neutralize a live draft.
    Scene palm(8,1200);palm.Palm();
    for(std::size_t i=0;i<palm.pixels.size();++i){
        auto& p=palm.pixels[i];
        if(p.label==Label::SelectedHand)p.depthMm=static_cast<uint16_t>(1190+i%21);
    }
    Scope right=scope;right.hand=Hand::Right;right.provenance=Provenance::OperatorDeclared;
    CHECK(Analyze(palm.FrameAt(1,100,right),right,100).shape==Shape::OpenPalm);
    CHECK(Analyze(palm.FrameAt(1,100,right),scope,100).shape==Shape::Unknown);
    Fixture f;f.Arm();f.Engage();
    Scene gap=f.fist;gap.Put(0,0,Label::SelectedHand,-1200);
    Neutral(f.Send(gap));
    for(int i=0;i<5;++i)Neutral(f.Send(f.fist));
    f.Arm();f.Engage();
    auto foreign=scope;foreign.session=1;
    Neutral(f.preview.Poll(foreign,safe,f.t));
    f.Arm();for(int i=0;i<5;++i)Neutral(f.Send(f.fist));
}
int main(){
    ShapeOracle();Unknown();Lifecycle();Faults();NoisyAndScopeOracle();
    std::cout<<"A7/D7 depth gesture draft PASS\n";
}
