#include "../driver_vrfusion/src/sole_reference.h"
#include <cassert>
#include <iostream>
using namespace vrfusion;
int main(){
    KinectActiveRoute route;route.slot=2;route.epoch.fill('a');auto other=route;other.slot=1;
    SoleReferenceWindow window;const float plane[4]={0,1,0,1};std::array<FloorVec3,4> joints{{{-.1f,-.9f,2},{.1f,-.89f,2.1f},{-.1f,-.98f,2.},{.1f,-.97f,2.1f}}};
    for(uint64_t i=0;i<20;++i)assert(window.Observe(route,1,0,100+i,1000+i*45,1000+i*45,plane,joints));
    auto r=window.Read(route,0,1860);assert(r&&r->count==20&&r->spanMs==855&&r->ageMs==5);
    assert((r->mean==std::array<int,4>{100,110,20,30}));assert((r->depthMm==std::array<int,2>{2000,2100}));assert(r->low==r->mean&&r->high==r->mean);
    assert(FormatSoleReference(*r)=="1,20,855,5,2000,2100,100,100,100,110,110,110,20,20,20,30,30,30");
    assert(!window.Observe(route,1,0,119,1855,1861,plane,joints));assert(window.Read(route,0,1861)->count==20);
    assert(!window.Read(other,0,1861)&&!window.Read(route,1,1861)&&!window.Read(route,0,1854)&&!window.Read(route,0,2105));
    joints[0].x+=.09f;assert(window.Observe(route,1,0,120,1900,1900,plane,joints));assert(!window.Read(route,0,1900));
    for(uint64_t i=1;i<20;++i)assert(window.Observe(route,1,0,120+i,1900+i*45,1900+i*45,plane,joints));
    assert(window.Read(route,0,2755));
    assert(window.Observe(route,2,0,140,2800,2800,plane,joints));assert(!window.Read(route,0,2800));
    const float bad[4]={0,0,0,0};assert(!window.Observe(route,2,0,141,2850,2850,bad,joints));
    joints[3].z=9.f;assert(!window.Observe(route,2,0,142,2900,2900,plane,joints));
    joints[3].z=2.1f;assert(!window.Observe(route,2,{},143,2950,2950,plane,joints));
    // Equivalent negative plane is normalized, while signed clearance and raw leveled depth remain unchanged.
    const float opposed[4]={0,-1,0,-1};for(uint64_t i=0;i<70;++i)assert(window.Observe(route,2,1,200+i,3000+i*33,3000+i*33,opposed,joints));
    r=window.Read(route,1,5277);assert(r&&r->count==61&&r->spanMs==1980);assert(r->mean[3]==30);
    window.Reset();assert(!window.Read(route,1,5277));
    for(uint64_t i=0;i<20;++i){joints[0].y=(i%2)?-.905f:-.895f;assert(window.Observe(route,2,1,500+i,6000+i*45,6000+i*45,plane,joints));}
    r=window.Read(route,1,6855);assert(r&&r->mean[0]==100&&r->low[0]==95&&r->high[0]==105);
    std::cout<<"SOLE_REFERENCE_PASS\n";
}
