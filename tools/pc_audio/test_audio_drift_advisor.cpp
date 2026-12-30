#undef NDEBUG
#include "audio_drift_advisor.h"
#include <cassert>
#include <cstdio>
#include <initializer_list>
using namespace vraudio::drift_advisor;
namespace {
const Scope s{1,2,3,4,5,Source::Synthetic};const Config c{48000,2400,4800};
Sample sample(uint64_t seq,uint64_t ms,uint32_t fill=2400){return {s,seq,ms,fill,true,true,true,true};}
Advisor seed(){Advisor a;assert(a.Begin(true,s,c));assert(!a.Observe(true,true,100,sample(1,100)));return a;}
void simulate(){
 for(double sourcePpm:{-500.,-100.,0.,100.,500.}){
  auto a=seed();double fill=2400,ppm=0,maxError=0;unsigned steps=0;
  for(uint64_t i=2;i<=6001;++i){const auto ms=i*100;
   fill+=4800.*((sourcePpm-ppm)/1000000.);
   const auto r=a.Observe(true,true,ms,sample(i,ms,static_cast<uint32_t>(std::lround(fill))));
   assert(r&&!r->runtimeApplied&&!r->physicalDriftVerified&&std::abs(r->correctionPpm)<=1000&&std::abs(r->correctionPpm-ppm)<=100.0000001);
   assert(std::abs(r->consumeRatio-(1.+r->correctionPpm/1000000.))<1e-12);
   ppm=r->correctionPpm;maxError=std::max(maxError,std::abs(fill-2400.));++steps;
  }
  assert(maxError<200&&std::abs(fill-2400.)<2&&std::abs(ppm-sourcePpm)<10&&steps==6000);
  std::printf("source hypothesis %+g ppm: max error %.2f frames, final error %.2f, proposal %.2f ppm\n",sourcePpm,maxError,fill-2400.,ppm);
 }
}
void gates(){
 Advisor a;assert(!a.Begin(false,s,c));assert(!a.Begin(true,s,{44100,2400,4800}));assert(!a.Begin(true,s,{48000,2400,4799}));
 a=seed();auto r=a.Observe(true,true,200,sample(2,200,2500));assert(r&&r->correctionPpm>0);
 assert(a.Poll(true,true,249,s));assert(!a.Poll(true,true,450,s));assert(!a.Observe(true,true,460,sample(3,460)));
 a=seed();auto x=sample(2,200);x.scope.route=7;assert(!a.Observe(true,true,200,x));assert(!a.Observe(true,true,201,sample(2,200)));
 a=seed();x=sample(2,200);x.playbackOnly=false;assert(!a.Observe(true,true,200,x));
 a=seed();x=sample(2,200);x.exactLedger=false;assert(!a.Observe(true,true,200,x));
 a=seed();x=sample(2,200);x.continuity=false;assert(!a.Observe(true,true,200,x));
 a=seed();x=sample(2,200);x.currentOwner=false;assert(!a.Observe(true,true,200,x));
 a=seed();assert(!a.Observe(true,true,200,sample(3,200)));assert(!a.Observe(true,true,201,sample(2,200)));
 a=seed();assert(!a.Observe(true,true,149,sample(2,149)));
 a=seed();assert(!a.Observe(true,true,351,sample(2,351)));
 a=seed();assert(!a.Observe(true,true,300,sample(2,200)));
 a=seed();assert(!a.Observe(true,true,200,sample(2,200,3601)));
 a=seed();assert(!a.Observe(true,true,200,sample(2,200,0)));
 a=seed();assert(!a.Observe(true,true,200,sample(2,200,4800)));
 a=seed();assert(!a.Poll(true,true,99,s));assert(!a.Poll(true,true,101,s));
 a=seed();assert(!a.Poll(true,false,101,s));assert(!a.Observe(true,true,200,sample(2,200)));
 a=seed();for(uint64_t i=2;i<=25;++i){auto q=a.Observe(true,true,i*100,sample(i,i*100,3500));assert(q&&q->correctionPpm<=1000);}r=a.Observe(true,true,2600,sample(26,2600,2400));assert(r&&r->correctionPpm<1000);
}
}
int main(){simulate();gates();std::puts("AUDIO_DRIFT_ADVISOR_PASS");}
