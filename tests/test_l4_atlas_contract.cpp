#undef NDEBUG
#include "../driver_vrfusion/src/l4_atlas_contract.h"
#include <cassert>
#include <iostream>
using namespace vrfusion::l4;
int main(){
    static_assert(AtlasBytes==13478400&&CameraBytes==1228800);
    Receipt r{3,5,2,7,12,9,950,1000,Interpretation::SyntheticSrgbFull709,true};
    Expected e{3,5,2,7,12,Interpretation::SyntheticSrgbFull709,true};
    assert(ValidateHeld(r,e,1001));
    for(unsigned n=0;n<11;++n){
        auto bad=r;
        switch(n){
        case 0:bad.generation++;break;case 1:bad.sequence++;break;
        case 2:bad.epoch++;break;case 3:bad.qpc++;break;
        case 4:bad.cameraSelection+=8;break;case 5:bad.cameraSequence=0;break;
        case 6:bad.cameraAtMs=0;break;case 7:bad.cameraAtMs=1001;break;
        case 8:bad.publishedAtMs=0;break;case 9:bad.interpretation=Interpretation::Unknown;break;
        case 10:bad.cameraPresent=false;break;
        }
        assert(!ValidateHeld(bad,e,1001));
    }
    assert(!ValidateHeld(r,e,999)&&!ValidateHeld(r,e,1250)); // publication TTL
    auto old=r;old.cameraAtMs=600;assert(ValidateHeld(old,e,1099)&&!ValidateHeld(old,e,1100));
    auto other=e;other.explicitOwnedSession=false;assert(!ValidateHeld(r,other,1001));
    other=e;other.cameraSelection=20;assert(!ValidateHeld(r,other,1001));
    other=e;other.interpretation=Interpretation::ExplicitLegacySrgbFull709Assumption;assert(!ValidateHeld(r,other,1001));
    auto assumed=r;assumed.interpretation=other.interpretation;assert(ValidateHeld(assumed,other,1001));
    auto standby=r;standby.epoch=3;auto se=e;se.epoch=3;
    assert(!ValidateHeld(standby,se,1001));standby.cameraPresent=false;
    assert(!ValidateHeld(standby,se,1001));standby.cameraSequence=standby.cameraAtMs=0;
    assert(ValidateHeld(standby,se,1001));
    auto invalid=standby;invalid.cameraSelection=0;se.cameraSelection=0;assert(!ValidateHeld(invalid,se,1001));
    std::cout<<"L4_ATLAS_CONTRACT_PASS\n";
}
