#include "../driver_vrfusion/src/reading_lock_preview.h"
#include <cstdlib>
#include <iostream>
#include <type_traits>
#include <limits>
#include <algorithm>

using namespace vrfusion::reading_lock_preview;
namespace c=vrfusion::coordinates;
#define CHECK(x) do {if(!(x)){std::cerr<<"failed: "<<#x<<" at "<<__LINE__<<'\n';std::exit(1);}}while(false)
static_assert(!std::is_convertible_v<c::TaggedQuat<c::OpenVrWorld,c::HmdLocal>,Orientation>);
static_assert(!std::is_convertible_v<Correction,c::TaggedQuat<c::HmdLocal,c::HmdLocal>>);
static_assert(!std::is_copy_constructible_v<Preview>);
static constexpr Scope scope{0x100000001ULL,0x100000002ULL,0x100000003ULL,
    0x100000004ULL,0x100000005ULL,Provenance::Synthetic};
static constexpr double pi=3.14159265358979323846;
static double Rad(double degrees){return degrees*pi/180.0;}
static double Deg(double radians){return radians*180.0/pi;}
static Orientation Base(){
    return *Orientation::FromAxisAngle({0.7,0.2,0.4},{Rad(37)});
}
static Correction Yaw(double degrees){
    return *Correction::FromAxisAngle({0,1,0},{Rad(degrees)});
}
static Orientation Raw(double degrees,bool negate=false){
    const auto q=*Base().Compose(Yaw(degrees));
    if(!negate)return q;
    return *Orientation::FromComponents(-q.w(),-q.x(),-q.y(),-q.z());
}
static Input Sample(uint64_t seq,uint64_t us,double degrees,double speed=0,bool negate=false){
    return {scope,seq,us,true,true,true,true,Raw(degrees,negate),speed};
}
static Presentation Present(uint64_t seq,uint64_t us){return {scope,seq,us,true,true,true,true};}
static Orientation Apply(Orientation raw,const Decision& d){
    return d.localCorrection?*raw.Compose(*d.localCorrection):raw;
}
static void Off(const Decision& d){
    CHECK(!d.localCorrection&&d.rawBlend==1.0);
}
static double LocalYaw(Orientation q){
    const auto relative=*Base().Inverse().Compose(q);
    const double sign=relative.w()<0?-1.0:1.0;
    CHECK(std::abs(relative.x())<1e-9&&std::abs(relative.z())<1e-9);
    return Deg(2.0*std::atan2(sign*relative.y(),sign*relative.w()));
}
static double Magnitude(const Correction& q){
    return 2.0*std::atan2(std::hypot(q.x(),q.y(),q.z()),std::abs(q.w()));
}
static void NoiseOracle(){
    // 0.2deg amplitude at4Hz: physical-free analytical angular velocity,
    // irregular same-clock samples, nonidentity base and q/-q sign changes.
    for(double phase:{0.0,pi/2,pi,3*pi/2}){
        for(bool irregular:{false,true}){
            Preview a(true,scope),b(true,scope);
            double rawEnergy=0,outEnergy=0,rawPeak=0,outPeak=0;
            uint64_t us=1000000,elapsed=0;
            for(uint64_t seq=1;seq<=750;++seq){
                const double time=static_cast<double>(elapsed)/1.0e6;
                const double x=0.2*std::sin(2*pi*4*time+phase);
                const double speed=std::abs(Rad(0.2)*2*pi*4*std::cos(2*pi*4*time+phase));
                const auto ia=Sample(seq,us,x,speed,false);
                const auto ib=Sample(seq,us,x,speed,(seq&1)!=0);
                const auto da=a.Update(ia,us),db=b.Update(ib,us);
                const double y=LocalYaw(Apply(*ia.orientation,da));
                const double z=LocalYaw(Apply(*ib.orientation,db));
                CHECK(std::abs(y-z)<1e-9);
                CHECK(std::abs(da.rawBlend-db.rawBlend)<1e-9);
                CHECK(da.rawBlend>=0&&da.rawBlend<=1);
                if(da.localCorrection)CHECK(Magnitude(*da.localCorrection)<=Preview::kMaxCorrectionRad);
                if(elapsed>1000000){
                    rawEnergy+=x*x;outEnergy+=y*y;
                    rawPeak=std::max(rawPeak,std::abs(x));
                    outPeak=std::max(outPeak,std::abs(y));
                }
                const uint64_t dt=irregular?(seq%3==0?13000:seq%3==1?7000:19000):10000;
                us+=dt;elapsed+=dt;
            }
            const double rmsRatio=std::sqrt(outEnergy/rawEnergy);
            CHECK(rmsRatio<0.7&&outPeak<rawPeak);
            std::cout<<"noise RMS ratio "<<rmsRatio<<'\n';
        }
    }
}
static void TurnAndRebound(){
    Preview p(true,scope);uint64_t t=500000,seq=0;
    double raw=0;
    for(int i=0;i<100;++i){
        raw=0.2*std::sin(2*pi*4*static_cast<double>(i)*0.01);
        p.Update(Sample(++seq,t,raw),t);t+=10000;
    }
    // Declared speed is deliberately zero: derived local quaternion speed
    // must still pass through every 15deg/s step, including first transition.
    for(int i=0;i<100;++i){
        raw+=0.15;
        const auto in=Sample(++seq,t,raw,0,(i%2)!=0);
        const auto d=p.Update(in,t);Off(d);
        CHECK(std::abs(LocalYaw(Apply(*in.orientation,d))-raw)<1e-8);
        t+=10000;
    }
    // Standstill never rebounds toward the old pre-turn filter.
    for(int i=0;i<100;++i){
        const auto in=Sample(++seq,t,raw);
        const auto d=p.Update(in,t);Off(d);
        t+=10000;
    }
    // Deliberate motion around +Y is local even with tilted reference base.
    const auto in=Sample(++seq,t,raw+0.15);
    Off(p.Update(in,t));
}
static void SmoothGate(){
    // Prime a quiet filter, then contrast otherwise identical small jitter
    // input while caller reports different plausible speed hypotheses.
    for(double speed:{0.06,0.075,0.10,0.125,0.149,0.15}){
        Preview p(true,scope);uint64_t t=1000000,seq=0;
        for(int i=0;i<40;++i){Off(p.Update(Sample(++seq,t,0),t));t+=10000;}
        const auto d=p.Update(Sample(++seq,t,0.01,speed),t);
        if(speed>=0.15){Off(d);continue;}
        const double x=(speed-0.06)/(0.15-0.06);
        const double weight=x*x*(3-2*x);
        CHECK(d.localCorrection&&std::abs(d.rawBlend-weight)<1e-10);
    }
}
static void AngleGate(){
    const auto smooth=[](double x){const double c=std::clamp(x,0.0,1.0);return c*c*(3-2*c);};
    for(double angle:{0.24,0.25,0.27,0.30,0.34,0.349,0.3501}){
        Preview p(true,scope);uint64_t t=1000000,seq=0;
        for(int i=0;i<30;++i){Off(p.Update(Sample(++seq,t,0),t));t+=10000;}
        t+=40000; // exact 50ms maximum sample gap
        const auto d=p.Update(Sample(++seq,t,angle),t);
        if(angle>=0.35){Off(d);continue;}
        const double speed=Rad(angle)/0.05;
        const double expected=1-(1-smooth((speed-0.06)/0.09))*(1-smooth((angle-0.25)/0.1));
        CHECK(d.localCorrection&&std::abs(d.rawBlend-expected)<1e-10);
        CHECK(Magnitude(*d.localCorrection)<=Rad(0.35));
    }
}
static void Faults(){
    for(int f=0;f<17;++f){
        Preview p(true,scope);
        uint64_t seq=0,t=1000000;
        for(int i=0;i<40;++i){p.Update(Sample(++seq,t,0),t);t+=10000;}
        CHECK(p.Update(Sample(++seq,t,0.01),t).localCorrection);
        t+=10000;
        auto s=Sample(++seq,t,0.02);
        uint64_t now=t;
        switch(f){
        case 0:s.localOptIn=false;break;
        case 1:s.visibleFlatWindow=false;break;
        case 2:s.connected=false;break;
        case 3:s.trackingValid=false;break;
        case 4:s.scope.generation=4;break;
        case 5:s.scope.owner=2;break;
        case 6:s.scope.route=3;break;
        case 7:s.scope.session=1;break;
        case 8:s.scope.window=5;break;
        case 9:s.scope.provenance=Provenance::OperatorDeclaredFlat;break;
        case 10:s.orientation.reset();break;
        case 11:s.declaredSpeedRadS=std::numeric_limits<double>::quiet_NaN();break;
        case 12:s.sequence--;break;
        case 13:s.sequence++;break;
        case 14:s.observedUs-=20000;break;
        case 15:now-=20000;break;
        case 16:now+=100000;break;
        }
        Off(p.Update(s,now));
        Off(p.Update(Sample(seq+1,t+10000,0.03),t+10000)); // no bare reactivation
        Off(p.Poll(Present(seq+1,t+10000),t+20000));
    }
    Preview off(false,scope);
    Off(off.Update(Sample(1,100,0.1),100));
    const auto original=Raw(0.1,true);
    const auto result=Apply(original,off.Poll(Present(1,100),100));
    CHECK(original.w()==result.w()&&original.x()==result.x()&&
          original.y()==result.y()&&original.z()==result.z());
    Preview unknown(true,Scope{});
    Off(unknown.Update(Sample(1,100,0.1),100));
    CHECK(!Orientation::FromComponents(std::numeric_limits<double>::quiet_NaN(),0,0,0));
    CHECK(!Orientation::FromComponents(0,0,0,0));
    Preview gap(true,scope);
    Off(gap.Update(Sample(1,100000,0),100000));
    Off(gap.Update(Sample(2,150001,0.01),150001));
    Off(gap.Update(Sample(3,160001,0.02),160001));
    Preview expiry(true,scope);
    Off(expiry.Update(Sample(1,100000,0),100000));
    Off(expiry.Poll(Present(1,100000),200000)); // exact TTL
    Off(expiry.Update(Sample(2,200001,0.01),200001));
    Preview wrap(true,scope);
    Off(wrap.Update(Sample(UINT64_MAX,UINT64_MAX-10000,0),UINT64_MAX-10000));
    Off(wrap.Update(Sample(0,UINT64_MAX,0.01),UINT64_MAX));
}
static void PresentationRetirement(){
    for(int cause=0;cause<16;++cause){
        Preview p(true,scope);uint64_t t=1000000,seq=0;
        for(int i=0;i<40;++i){p.Update(Sample(++seq,t,0),t);t+=10000;}
        CHECK(p.Update(Sample(++seq,t,0.01),t).localCorrection);
        auto current=Present(seq,t);
        const auto first=p.Poll(current,t+1);
        CHECK(first.localCorrection&&first.rawBlend<1.0);
        const auto repeat=p.Poll(current,t+2);
        CHECK(repeat.localCorrection&&repeat.rawBlend==first.rawBlend);
        uint64_t now=t+3;
        switch(cause){
        case 0: current.scope.session++;break;
        case 1: current.scope.owner++;break;
        case 2: current.scope.route++;break;
        case 3: current.scope.generation++;break;
        case 4: current.scope.window++;break;
        case 5: current.scope.provenance=Provenance::OperatorDeclaredFlat;break;
        case 6: current.localOptIn=false;break;
        case 7: current.visibleFlatWindow=false;break;
        case 8: current.connected=false;break;
        case 9: current.trackingValid=false;break;
        case 10: current.sequence--;break;
        case 11: current.sequence++;break;
        case 12: current.observedUs--;break;
        case 13: current.observedUs++;break;
        case 14: now=t+1;break;
        case 15: now=t+Preview::kMaxAgeUs;break;
        }
        Off(p.Poll(current,now));
        Off(p.Poll(Present(seq,t),(std::max)(now,t+4))); // retired, not cache resurrection
        Off(p.Update(Sample(seq+1,t+10000,0.02),(std::max)(now,t+10000)));
    }
}
int main(){
    NoiseOracle();TurnAndRebound();SmoothGate();AngleGate();Faults();PresentationRetirement();
    std::cout<<"T5 reading lock local preview PASS\n";
}
