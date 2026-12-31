#undef NDEBUG
#include "../driver_vrfusion/src/l4_session_contract.h"
#include <cassert>
#include <iostream>
using namespace vrfusion::l4;
using namespace vrfusion::l4::session;
int main(){
    Owner o{{1,0,100},{2,0,200},11,22,3,12,Interpretation::SyntheticSrgbFull709,0};
    assert(Valid(o)&&Same(o,o));
    for(unsigned n=0;n<11;++n){
        auto bad=o;switch(n){
        case 0:bad.producer.pid=0;break;case 1:bad.consumer.pid=1;break;
        case 2:bad.consumer.created=0;break;case 3:bad.nonceHigh=0;break;
        case 4:bad.nonceLow=0;break;case 5:bad.generation=0;break;
        case 6:bad.generation=MaxCounter+1;break;case 7:bad.cameraSelection=4;break;
        case 8:bad.cameraSelection=13;break;case 9:bad.interpretation=Interpretation::Unknown;break;
        case 10:bad.reserved=1;break;
        }assert(!Valid(bad)&&!Same(o,bad));
    }
    auto other=o;other.consumer.created++;assert(Valid(other)&&!Same(o,other));
    other=o;other.nonceLow++;assert(Valid(other)&&!Same(o,other));
    other=o;other.cameraSelection+=8;assert(Valid(other)&&!Same(o,other));
    assert(!Fresh(0,0)&&!Fresh(100,99)&&Fresh(100,1599)&&!Fresh(100,1600));
    assert(EpochAdvance(2,3)&&!EpochAdvance(2,2)&&!EpochAdvance(2,1)&&!EpochAdvance(0,1)&&!EpochAdvance(2,MaxCounter+1));
    Receipt r{3,5,2,7,12,9,950,1000,Interpretation::SyntheticSrgbFull709,true};
    auto frame=Encode(r);assert(Match(frame,o,2,5,7,1001));
    frame.cameraPresent=2;assert(!Match(frame,o,2,5,7,1001));
    frame=Encode(r);assert(!Match(frame,o,3,5,7,1001)&&!Match(frame,o,2,6,7,1001)&&!Match(frame,o,2,5,8,1001));
    assert(!Match(frame,o,2,5,7,1250)&&!Match(frame,o,2,5,7,999));
    r.epoch=3;r.cameraPresent=false;r.cameraSequence=r.cameraAtMs=0;
    assert(Match(Encode(r),o,3,5,7,1001));r.cameraSequence=1;assert(!Match(Encode(r),o,3,5,7,1001));
    std::cout<<"L4_SESSION_CONTRACT_PASS\n";
}
