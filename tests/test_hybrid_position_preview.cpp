#undef NDEBUG
#include "../driver_vrfusion/src/hybrid_position_preview.h"
#include <cassert>
#include <cstdio>
#include <limits>
using namespace vrfusion::hybrid_position_preview;
namespace {
const Scope s{1,2,3,4,5,6,Provenance::Synthetic};
Vio v(uint64_t seq,uint64_t ms,Vec delta={}){return {s,seq,ms,delta,true,true,true,true};}
Anchor a(uint64_t seq,uint64_t ms,Vec pos,double conf=1){return {s,seq,ms,pos,conf,true};}
bool near(double x,double y){return std::abs(x-y)<1e-10;}
Filter seed(){Filter f;assert(f.Begin(true,s));auto p=f.Update(true,true,100,v(1,100),a(1,100,{0,1.5,0}));assert(p&&p->anchorUsed&&near(p->position.y,1.5)&&!p->runtimeApplied&&!p->physicalVerified);return f;}
void motion(){
 auto f=seed();double truth=0.;unsigned n=0;
 for(uint64_t i=2;i<=1001;++i){const auto ms=100+(i-1)*20;truth+=.001;
  const auto p=f.Update(true,true,ms,v(i,ms,{.001,0,0}),i%5==1?std::optional<Anchor>(a(i,ms,{truth,1.5,0})):std::nullopt);
  assert(p&&near(p->position.x,truth)&&near(p->position.y,1.5));++n;
 }assert(n==1000);std::printf("aligned translation cases %u\n",n);
 f=seed();auto p=f.Update(true,true,120,v(2,120,{.01,0,0}),a(2,120,{.12,1.5,0}));assert(p&&near(p->position.x,.03));
 p=f.Update(true,true,140,v(3,140,{}),a(3,140,{.12,1.5,0}));assert(p&&near(p->position.x,.048));
}
void rejects(){
 Filter f;assert(!f.Begin(false,s));assert(!f.Update(true,true,100,v(1,100),a(1,100,{})));
 f=seed();auto x=v(2,120,{.01,0,0});x.scope.phone=9;assert(!f.Update(true,true,120,x,std::nullopt));assert(!f.Update(true,true,120,v(2,120),a(2,120,{})));
 f=seed();x=v(2,120);x.cameraVisible=false;assert(!f.Update(true,true,120,x,std::nullopt));
 f=seed();x=v(2,120);x.thermalOk=false;assert(!f.Update(true,true,120,x,std::nullopt));
 f=seed();x=v(2,120);x.illuminationOk=false;assert(!f.Update(true,true,120,x,std::nullopt));
 f=seed();x=v(2,120);x.tracking=false;assert(!f.Update(true,true,120,x,std::nullopt));
 f=seed();assert(!f.Update(true,true,120,v(3,120),std::nullopt));
 f=seed();assert(!f.Update(true,true,120,v(2,100),std::nullopt));
 f=seed();assert(!f.Update(true,true,120,v(2,120,{.051,0,0}),std::nullopt));
 f=seed();assert(!f.Update(true,true,120,v(2,120,{std::numeric_limits<double>::quiet_NaN(),0,0}),std::nullopt));
 f=seed();assert(!f.Update(true,true,120,v(2,120),a(2,120,{.26,1.5,0})));
 f=seed();assert(!f.Update(true,true,120,v(2,120),a(1,100,{0,1.5,0})));
 f=seed();assert(!f.Update(true,true,120,v(2,120),a(2,119,{0,1.5,0})));
 f=seed();assert(f.Update(true,true,120,v(2,120),a(2,120,{0,1.5,0},.2)));assert(!f.Update(true,true,140,v(3,140),a(2,140,{0,1.5,0})));
 f=seed();assert(!f.Update(true,true,220,v(2,120),std::nullopt));
 f=seed();assert(!f.Poll(true,true,99,s));assert(!f.Poll(true,true,100,s));
 f=seed();assert(!f.Poll(true,true,200,s));
 f=seed();assert(!f.Poll(true,false,101,s));assert(!f.Poll(true,true,102,s));
 f=seed();for(uint64_t i=2;i<=5;++i)assert(f.Update(true,true,100+(i-1)*99,v(i,100+(i-1)*99),a(i,100+(i-1)*99,{0,1.5,0},.2)));
 assert(!f.Update(true,true,600,v(6,600),std::nullopt)); // low-confidence cannot extend anchor age
 f=seed();for(uint64_t i=2;i<=8;++i)assert(f.Update(true,true,100+(i-1)*20,v(i,100+(i-1)*20,{.049,0,0}),std::nullopt));
 assert(!f.Update(true,true,260,v(9,260,{.049,0,0}),std::nullopt));
 f=seed();assert(f.Begin(true,s));assert(!f.Update(true,true,100,v(1,100,{.01,0,0}),a(1,100,{})));
}
}
int main(){motion();rejects();std::puts("HYBRID_POSITION_PREVIEW_PASS");}
