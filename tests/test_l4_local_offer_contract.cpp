#undef NDEBUG
#include "../driver_vrfusion/src/l4_local_offer_contract.h"
#include <cassert>
#include <iostream>
using namespace vrfusion::l4;
using namespace vrfusion::l4::session;
namespace loc=vrfusion::l4::session::local;
int main(){
    const Owner o{{1,0,10},{2,0,20},11,22,3,12,Interpretation::ExplicitLegacySrgbFull709Assumption,0};
    loc::Request request{};request.challengeHigh=42;request.challengeLow=43;
    loc::Reply reply{};reply.challengeHigh=42;reply.challengeLow=43;reply.owner=o;
    assert(loc::Valid(request)&&loc::Match(reply,request,o.producer,o.consumer));
    for(unsigned n=0;n<6;++n){
        auto bad=request;switch(n){case 0:bad.magic++;break;case 1:bad.version++;break;case 2:bad.bytes++;break;
            case 3:bad.mode++;break;case 4:bad.challengeHigh=0;break;case 5:bad.challengeLow=0;break;}
        assert(!loc::Valid(bad)&&!loc::Match(reply,bad,o.producer,o.consumer));
    }
    for(unsigned n=0;n<10;++n){
        auto bad=reply;switch(n){case 0:bad.magic++;break;case 1:bad.version++;break;case 2:bad.bytes++;break;
            case 3:bad.mode++;break;case 4:bad.challengeHigh++;break;case 5:bad.challengeLow++;break;
            case 6:bad.owner.consumer.created++;break;case 7:bad.owner.producer.pid++;break;
            case 8:bad.owner.cameraSelection=13;break;case 9:bad.owner.interpretation=Interpretation::SyntheticSrgbFull709;break;}
        assert(!loc::Match(bad,request,o.producer,o.consumer));
    }
    assert(!loc::Match(reply,request,{1,0,11},o.consumer));
    std::cout<<"L4_LOCAL_OFFER_CONTRACT_PASS\n";
}
