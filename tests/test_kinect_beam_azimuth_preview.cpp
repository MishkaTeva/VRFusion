#undef NDEBUG
#include "../driver_vrfusion/src/kinect_beam_azimuth_preview.h"
#include <cassert>
#include <cstdio>
using namespace vrfusion::beam_azimuth_preview;
namespace {
Scope valid(){return {1,0x100000005ULL,2,3,4,Provenance::Synthetic};}
Sample at(Scope s,uint64_t n,uint64_t t,double a=.2,double c=.9){return {s,n,t,a,c,true};}
void establish(Gate& gate, Scope s,uint64_t n=1,uint64_t t=10){
    assert(!gate.Observe(true,true,t,at(s,n,t)));
    assert(!gate.Observe(true,true,t+20,at(s,n+1,t+20)));
    auto v=gate.Observe(true,true,t+40,at(s,n+2,t+40));
    assert(v&&v->azimuthRad==.2&&v->sourceConfidence==.9&&!v->physicalVerified&&!v->identifiesSpeaker);
}
void off_scope_and_freshness(){
    auto s=valid();Gate g;
    assert(!g.Begin(false,s));assert(!g.Observe(true,true,10,at(s,1,10)));
    auto invalid=s;invalid.provenance=Provenance::Unknown;assert(!g.Begin(true,invalid));
    assert(g.Begin(true,s));establish(g,s);assert(g.Poll(true,true,299,s));
    assert(!g.Poll(true,true,300,s)); // exact age=250
    assert(!g.Observe(true,true,310,at(s,4,310))); // gap resets evidence
    assert(!g.Observe(true,true,330,at(s,5,330)));assert(!g.Observe(true,true,350,at(s,6,350)));
    assert(g.Observe(true,true,370,at(s,7,370)));
    auto wrong=s;wrong.sensor=0x200000005ULL;assert(!g.Poll(true,true,371,wrong));
    assert(!g.Observe(true,true,390,at(s,8,390))); // mismatch retires exact scope
    assert(g.Begin(true,s));establish(g,s);assert(!g.Poll(false,true,51,s));
    assert(!g.Observe(true,true,60,at(s,4,60))); // opt-out requires explicit Begin
    assert(g.Begin(true,s));establish(g,s);assert(!g.Poll(true,false,51,s));
}
void confidence_and_jumps(){
    auto s=valid();Gate g;assert(g.Begin(true,s));establish(g,s);
    auto v=g.Observe(true,true,70,at(s,4,70,.21,kHoldConfidence));assert(v&&v->sourceConfidence==kHoldConfidence);
    assert(!g.Observe(true,true,90,at(s,5,90,.21,kHoldConfidence-.001)));
    assert(!g.Observe(true,true,110,at(s,6,110,.21,kEnterConfidence-.001)));
    assert(!g.Observe(true,true,130,at(s,7,130,.21,kEnterConfidence)));
    assert(!g.Observe(true,true,150,at(s,8,150,.21,kEnterConfidence)));
    assert(g.Observe(true,true,170,at(s,9,170,.21,kEnterConfidence)));
    assert(!g.Observe(true,true,190,at(s,10,190,-.2,.9))); // abrupt disagreement
    assert(!g.Observe(true,true,210,at(s,11,210,-.2,.9)));
    auto next=g.Observe(true,true,230,at(s,12,230,-.2,.9));assert(next&&next->azimuthRad==-.2);
    assert(!g.Observe(true,true,250,at(s,13,250,.2,kHoldConfidence))); // jump needs enter confidence
    assert(!g.Observe(true,true,270,at(s,14,270,.2,kEnterConfidence)));
    assert(!g.Observe(true,true,290,at(s,15,290,.2,kEnterConfidence)));
    assert(g.Observe(true,true,310,at(s,16,310,.2,kEnterConfidence)));
    auto absent=at(s,17,330);absent.positiveObservation=false;
    assert(!g.Observe(true,true,330,absent));
}
void invalid_time_and_values(){
    const auto s=valid();Gate g;assert(g.Begin(true,s));establish(g,s);
    for(double a:{std::numeric_limits<double>::quiet_NaN(),std::numeric_limits<double>::infinity(),kMaxAzimuth+.001,-kMaxAzimuth-.001}){
        assert(g.Begin(true,s));establish(g,s);assert(!g.Observe(true,true,70,at(s,4,70,a,.9)));assert(!g.Poll(true,true,71,s));
    }
    for(double c:{std::numeric_limits<double>::quiet_NaN(),std::numeric_limits<double>::infinity(),-0.01,1.01}){
        assert(g.Begin(true,s));establish(g,s);assert(!g.Observe(true,true,70,at(s,4,70,.2,c)));
    }
    assert(g.Begin(true,s));establish(g,s);assert(!g.Observe(true,true,70,at(s,3,70))); // replay
    assert(!g.Poll(true,true,71,s));
    assert(g.Begin(true,s));establish(g,s);assert(!g.Observe(true,true,70,at(s,5,70))); // skip
    assert(!g.Observe(true,true,90,at(s,6,90)));assert(!g.Observe(true,true,110,at(s,7,110)));assert(g.Observe(true,true,130,at(s,8,130)));
    assert(!g.Observe(true,true,129,at(s,9,129)));assert(!g.Observe(true,true,150,at(s,10,150))); // host rollback sticky
    assert(g.Begin(true,s));establish(g,s);assert(!g.Observe(true,true,70,at(s,4,49))); // sample rollback
    assert(!g.Poll(true,true,71,s));
    assert(g.Begin(true,s));establish(g,s);assert(!g.Observe(true,true,70,at(s,4,71))); // future
    assert(g.Begin(true,s));establish(g,s);assert(!g.Observe(true,true,300,at(s,4,50))); // stale
    auto end=std::numeric_limits<uint64_t>::max();assert(g.Begin(true,s));establish(g,s,end-2,10);
    assert(!g.Observe(true,true,70,at(s,0,70)));assert(!g.Poll(true,true,71,s));
}
}
int main(){off_scope_and_freshness();confidence_and_jumps();invalid_time_and_values();std::puts("KINECT_BEAM_AZIMUTH_PREVIEW_PASS");}
