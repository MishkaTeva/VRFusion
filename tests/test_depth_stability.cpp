#include "../driver_vrfusion/src/depth_stability.h"
#include "../driver_vrfusion/src/kinect_pair_cadence.h"
#include "../driver_vrfusion/src/raw_pip_handoff.h"
#include <cassert>
#include <iostream>
using namespace vrfusion;
int main(){
    DepthStabilityWindow w;int cells[9]={};
    for(uint64_t i=0;i<8;++i){for(int j=0;j<9;++j)cells[j]=static_cast<int>(i)+j;
        assert(w.Observe(1000+i*110,1000+i*110,0,cells));}
    auto r=w.Report(1800,0);assert(r&&r->count==8&&r->spanMs==770&&r->ageMs==30);
    for(unsigned j=0;j<9;++j)assert(r->low[j]==j&&r->high[j]==j+7);
    assert(!w.Observe(1770,1800,0,cells));assert(w.Report(1800,0)->count==8);
    assert(!w.Report(1769,0)&&!w.Report(2070,0)&&!w.Report(1800,1)&&!w.Report(1800,{}));
    assert(FormatDepthStability(*r)=="1,8,770,30,0,7,1,8,2,9,3,10,4,11,5,12,6,13,7,14,8,15");
    assert(w.Observe(2070,2070,0,cells));assert(!w.Report(2070,0)); // exact gap reset
    for(uint64_t i=1;i<80;++i){cells[0]=static_cast<int>(i%101);assert(w.Observe(2070+i*40,2070+i*40,0,cells));}
    r=w.Report(5230,0);assert(r&&r->count==50&&r->spanMs==1960&&r->low[0]==30&&r->high[0]==79);
    assert(w.Observe(5240,5240,1,cells));assert(!w.Report(5240,1));
    assert(w.Observe(5000,5000,1,cells));assert(!w.Report(5000,1));
    cells[3]=101;assert(!w.Observe(5010,5010,1,cells));cells[3]=100;
    assert(!w.Observe(6000,5999,1,cells));assert(!w.Observe(6000,6300,1,cells));assert(!w.Observe(6000,6000,{},cells));
    w.Reset();assert(!w.Report(6000,1));
    for(uint64_t i=0;i<100;++i){cells[0]=static_cast<int>(i);assert(w.Observe(7000+i*13,7000+i*13,2,cells));}
    r=w.Report(8287,2);assert(r&&r->count==64&&r->spanMs==819&&r->low[0]==36&&r->high[0]==99);
    DepthPairWindow pair;KinectActiveRoute route;route.slot=1;route.epoch.fill('a');
    auto other=route;other.slot=2;
    assert(!pair.Skeleton({},1,0,false,1000,100));
    assert(!pair.Depth(route,0,false,1000,101));
    for(uint64_t i=0;i<8;++i){
        auto sdk=1000+i*10;auto host=1000+i*80;
        assert(pair.Skeleton(route,7,0,false,sdk,host));
        assert(pair.Depth(route,0,false,sdk+i%3-1,host+2));
        // The extra depth acquisition is not a second pair.
        assert(!pair.Depth(route,0,false,sdk+3,host+4));
    }
    const auto cadence=pair.Read(route,0,false,1565);
    assert(cadence&&cadence->count==8&&cadence->equal==3&&cadence->depthEarlier==3&&cadence->depthLater==2);
    assert(cadence->spanMs==560&&cadence->ageMs==3);
    assert(FormatDepthPair(*cadence)=="1,8,560,3,3,3,2");
    assert(!pair.Read(other,0,false,1565)&&!pair.Read(route,1,false,1565)&&!pair.Read(route,0,true,1565));
    assert(!pair.Read(route,0,false,1563)&&!pair.Read(route,0,false,1812));
    assert(pair.Skeleton(route,8,0,false,2000,1600));assert(!pair.Read(route,0,false,1600));
    assert(!pair.Depth(route,0,false,2001,1700)); // exact pair age boundary
    assert(pair.Skeleton(route,8,0,false,2010,1701));
    assert(pair.Depth(route,0,false,2010,1702));
    assert(!pair.Depth(route,0,false,2010,1703)); // duplicate SDK depth resets
    assert(pair.Skeleton(route,8,0,false,2020,1710));
    assert(!pair.Skeleton(route,8,0,false,2019,1711)); // raw clock regression
    assert(pair.Skeleton(route,8,0,false,2030,1720));
    assert(!pair.Depth(other,0,false,2030,1721));
    assert(pair.Skeleton(route,9,0,true,2040,1730));
    assert(!pair.Depth(route,0,false,2040,1731));
    // Bounded ring retains only distinct recent observed pairs.
    pair.Reset();
    for(uint64_t i=0;i<100;++i){
        assert(pair.Skeleton(route,7,0,false,3000+i,3000+i*20));
        assert(pair.Depth(route,0,false,3000+i,3001+i*20));
    }
    const auto ring=pair.Read(route,0,false,4981);assert(ring&&ring->count==64&&ring->equal==64&&ring->spanMs==1260);
    pair.Reset();assert(!pair.Read(route,0,false,4981));
    RawPipHandoff pip;const RawPipTag copied{12,true},absent{12,false};
    pip.Finish(copied,2,2,12,true,1000,1200);assert(pip.Read(2,12,1200)->copied);
    assert(FormatRawPip(*pip.Read(2,12,2200))=="1,1,1");
    assert(!pip.Read(2,20,1200)&&!pip.Read(4,12,1200)&&!pip.Read(2,12,1199)&&!pip.Read(2,12,501200));
    pip.Finish(absent,2,2,12,true,1300,1400);assert(!pip.Read(2,12,1400)->copied);
    pip.Finish(copied,2,2,12,true,1200,1300);assert(!pip.Read(2,12,1400)); // regression retires
    pip.Finish(copied,2,2,12,true,1500,1600);pip.Finish(copied,2,2,12,false,1700,1800);assert(!pip.Read(2,12,1800));
    pip.Finish(copied,2,4,12,true,1900,2000);assert(!pip.Read(4,12,2000));
    pip.Finish(copied,3,3,12,true,1900,2000);assert(!pip.Read(3,12,2000));
    pip.Finish(copied,2,2,20,true,1900,2000);assert(!pip.Read(2,20,2000));
    pip.Finish(copied,2,2,12,true,2100,2200);pip.Finish({},2,2,12,true,2300,2400);assert(!pip.Read(2,12,2400));
    std::cout<<"DEPTH_STABILITY_PAIR_PIP_PASS\n";
}
