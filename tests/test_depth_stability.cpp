#include "../driver_vrfusion/src/depth_stability.h"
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
    std::cout<<"DEPTH_STABILITY_PASS\n";
}
