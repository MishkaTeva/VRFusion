#include "../driver_vrfusion/src/present_cadence.h"
#include <cassert>
#include <iostream>
#include <limits>
using vrfusion::PresentCadence;
int main(){
    PresentCadence c;assert(!c.Read(1,1000));
    const uint64_t ids[]={10,11,11,15,14,15,16,17,18};
    for(size_t i=0;i<9;++i)c.Observe(1,100000+8000*i,ids[i],true);
    auto r=c.Read(1,164000);assert(r&&r->count==8&&r->totalUs==64000&&r->p50Us==8000&&r->p95Us==8000&&r->maxUs==8000&&r->repeated==1&&r->jumped==1&&r->reversed==1);
    assert(PresentCadence::Format(r)=="PRESENT_CADENCE_V1:8,64000,8000,8000,8000,1,1,1,0");
    assert(!c.Read(2,164000));assert(!c.Read(1,163999));assert(c.Read(1,414000));assert(!c.Read(1,414001));
    c.Observe(2,170000,19,true);assert(!c.Read(2,170000));
    for(size_t i=1;i<=128;++i)c.Observe(2,170000+10000*i,19+i,true);
    r=c.Read(2,1450000);assert(r&&r->count==128&&r->totalUs==1280000&&r->maxUs==10000&&r->repeated==0);
    c.Observe(2,1460000,147,true);r=c.Read(2,1460000);assert(r&&r->repeated==1&&r->count==128);
    c.Observe(2,1461000,0,false);assert(!c.Read(2,1461000));assert(PresentCadence::Format(std::nullopt)=="PRESENT_CADENCE_V1:UNKNOWN");
    uint64_t now=2000000;for(size_t i=0;i<129;++i)c.Observe(3,now+40000*i,100+i,true);
    now+=40000*128;r=c.Read(3,now);assert(r&&r->count==50&&r->totalUs==2000000);
    c.Observe(3,now+500001,229,true);assert(!c.Read(3,now+500001));
    for(size_t i=1;i<=8;++i)c.Observe(3,now+500001+1000*i,229+i,true);
    assert(c.Read(3,now+508001));c.Observe(3,now+508000,238,true);assert(!c.Read(3,now+508000));
    c.Clear();assert(!c.Read(3,now+508001));
    for(size_t i=0;i<9;++i)c.Observe(4,10000+i*1000,std::numeric_limits<uint64_t>::max()-8+i,true);
    r=c.Read(4,18000);assert(r&&r->jumped==0&&r->reversed==0);
    c.Observe(4,19000,1,true);r=c.Read(4,19000);assert(r&&r->reversed==1);
    std::cout<<"PRESENT_CADENCE_PASS\n";
}
