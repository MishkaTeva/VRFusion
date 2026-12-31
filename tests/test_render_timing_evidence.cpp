#include "../driver_vrfusion/src/render_timing_evidence.h"
#include <cassert>
#include <limits>
#include <iostream>
using namespace vrfusion::render_evidence;
int main(){
    float identity[3][4]={{1,0,0,2},{0,1,0,-1},{0,0,1,0}};
    assert(properPose(identity,true,true,true));
    assert(!properPose(identity,false,true,true)&&!properPose(identity,true,false,true)&&!properPose(identity,true,true,false));
    identity[2][2]=-1;assert(!properPose(identity,true,true,true));identity[2][2]=1;
    identity[0][3]=std::numeric_limits<float>::quiet_NaN();assert(!properPose(identity,true,true,true));
    Scope s{3,5},other{3,6};
    PresentRing ring;for(uint64_t i=0;i<8;++i)ring.Observe(s,100000+i*8000,50+i,12.0+double(i)*0.008,true);
    auto p=ring.Read(s,160000);assert(p.count==8);assert(!ring.Read(other,160000).count);
    TimingBatch t;t.count=8;for(size_t i=0;i<t.count;++i)t.entries[i]={uint32_t(50+i),12.0+double(i)*0.008,true,i%2==0,i==0};
    auto r=Compare(p,t);assert(r&&r->poses==8&&r->idMatches==8&&r->nearTimeMatches==8&&r->both==8&&r->flagged==4&&r->multiple==1);
    t.entries[0].validPose=false;r=Compare(p,t);assert(r&&r->both==7);
    t.entries[0].validPose=true;t.entries[0].id=t.entries[1].id;r=Compare(p,t);assert(r&&r->idMatches==6&&r->nearTimeMatches==8&&r->both==6);
    t.entries[0].id=50;t.entries[2].system=t.entries[1].system;assert(!Compare(p,t));
    t.entries[2].system=12.016;t.entries[2].id=70;r=Compare(p,t);assert(r&&r->both==7&&r->nearTimeMatches==8);
    ring.Observe(s,165000,57,12.056,true);p=ring.Read(s,166000);assert(p.count==9);
    r=Compare(p,t);assert(r&&r->both==6); // duplicate callback is not a unique pair
    assert(!ring.Read(s,415000).count);
    ring.Observe(other,170000,1,20.0,true);assert(!ring.Read(s,170001).count&&ring.Read(other,170001).count==1);
    ring.Observe(other,170002,2,20.01,false);assert(!ring.Read(other,170002).count);
    QueryGate g;
    assert(g.Request(s,100000)=="RENDER_TIMING_V1:PENDING");
    auto ticket=g.Take(s,100010);assert(ticket);assert(!g.Take(s,100020));
    g.Complete(*ticket,s,100030,Report{8,8,7,6,5,4,3,2});
    assert(g.Request(s,100031)=="RENDER_TIMING_V1:8,8,7,6,5,4,3,2,1");
    assert(g.Request(other,100032)=="RENDER_TIMING_V1:PENDING");
    auto next=g.Take(other,100033);assert(next&&next->sequence!=ticket->sequence);
    g.Complete(*ticket,other,100034,Report{1,1,1,1,1,1,0,0});
    assert(g.Request(other,100035)=="RENDER_TIMING_V1:PENDING");
    g.Complete(*next,other,200032,Report{1,1,1,1,1,1,0,0}); // too late
    assert(g.Request(other,200033)=="RENDER_TIMING_V1:UNKNOWN");
    assert(g.Request(other,1000)=="RENDER_TIMING_V1:UNKNOWN");
    assert(!g.Take(other,1000));
    std::cout<<"bounded compositor timing coincidence evidence PASS\n";
}
