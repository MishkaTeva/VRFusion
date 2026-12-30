#include "../driver_vrfusion/src/seated_accessibility_preview.h"
#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cmath>
#include <limits>
#include <type_traits>
#include <cstdio>

using namespace vrfusion;
namespace {
constexpr SeatedPreviewScope a{11,22,1},b{11,23,2},c{11,22,3};
using State=SeatedPreviewState;
void NoOffset(SeatedPreviewResult r,State expected) {assert(r.state==expected&&!r.offset);}
SeatedPreviewResult Input(SeatedAccessibilityPreview& g,SeatedPreviewScope scope,uint64_t seq,
        uint64_t stamp,uint64_t now,double h=0,double l=0,bool connected=true,bool opt=true,bool known=true) {
    return g.Sample({scope,seq,stamp,now,connected,opt,known,h,l});
}
void Offset(SeatedPreviewResult r,double h,double l) {
    assert(r.state==State::Preview&&r.offset);
    assert(std::fabs(r.offset->virtualHeightMeters-h)<1e-9);
    assert(std::fabs(r.offset->virtualLeanDeg-l)<1e-9);
    assert(r.offset->active==(h!=0||l!=0));
}
void NeutralAndScope() {
    static_assert(!std::is_copy_constructible_v<SeatedAccessibilityPreview>);
    static_assert(!std::is_move_constructible_v<SeatedAccessibilityPreview>);
    SeatedAccessibilityPreview g;
    NoOffset(g.Begin(a,true,100),State::AwaitNeutral);
    NoOffset(Input(g,a,1,100,100,1,-1),State::AwaitNeutral);
    NoOffset(Input(g,a,2,110,110,0.08,0),State::AwaitNeutral); // exact deadzone edge is not neutral
    Offset(Input(g,a,3,120,120,0.079,-0.079),0,0);
    Offset(Input(g,a,4,170,170,-1,1),-0.03,1.75);
    Offset(g.Poll(a,180,true,true),-0.03,1.75);
    NoOffset(g.ResetNeutral(a,190,true,true),State::AwaitNeutral);
    NoOffset(Input(g,a,5,200,200,-1,1),State::AwaitNeutral);
    Offset(Input(g,a,6,210,210),0,0);
    Offset(Input(g,a,7,220,220,1,-1),0.006,-0.35);
    NoOffset(g.Begin(b,true,225),State::AwaitNeutral);
    NoOffset(Input(g,a,8,226,226,1,1),State::Rejected);
    NoOffset(g.Revoke(a),State::Rejected);
    Offset(Input(g,b,1,230,230),0,0);
    Offset(Input(g,b,2,240,240,1,1),0.006,0.35);
    NoOffset(g.Begin(a,true,241),State::Rejected); // ticket cannot be reused
    Offset(g.Poll(b,241,true,true),0.006,0.35);
    NoOffset(g.Begin(c,true,245),State::AwaitNeutral); // owner/route ABA, new ticket only
    NoOffset(g.Poll(a,246,true,true),State::Rejected);
    Offset(Input(g,c,1,250,250),0,0);
    NoOffset(g.Revoke({11,23,3}),State::Rejected); // current-ticket contradictory route retires
    NoOffset(g.Poll(c,251,true,true),State::Rejected);
}
void FailureBoundaries() {
    for(unsigned failure=0;failure<14;++failure) {
        SeatedAccessibilityPreview g;
        NoOffset(g.Begin(a,true,100),State::AwaitNeutral);
        Offset(Input(g,a,1,100,100),0,0);
        Offset(Input(g,a,2,140,140,1,1),0.024,1.4);
        SeatedPreviewSample sample{a,3,150,150,true,true,true,1,1};
        switch(failure){
            case 0:sample.connected=false;break;
            case 1:sample.optIn=false;break;
            case 2:sample.axesKnown=false;break;
            case 3:sample.heightAxis=std::numeric_limits<double>::quiet_NaN();break;
            case 4:sample.leanAxis=std::numeric_limits<double>::infinity();break;
            case 5:sample.heightAxis=1.00001;break;
            case 6:sample.sequence=2;break;
            case 7:sample.sequence=0;break;
            case 8:sample.capturedAtMs=140;break;
            case 9:sample.capturedAtMs=151;break;
            case 10:sample.receivedAtMs=139;break;
            case 11:sample.receivedAtMs=240;sample.capturedAtMs=150;break; // receipt gap exact100
            case 12:sample.receivedAtMs=240;sample.capturedAtMs=240;break; // capture gap exact100
            case 13:sample.receivedAtMs=140;sample.capturedAtMs=140;break;
        }
        NoOffset(g.Sample(sample),State::Revoked);
        NoOffset(g.Poll(a,250,true,true),State::Rejected);
        NoOffset(g.Begin(a,true,260),State::Rejected);
        NoOffset(g.Begin(b,true,260),State::AwaitNeutral);
        Offset(Input(g,b,1,260,260),0,0);
    }
    SeatedAccessibilityPreview g;
    NoOffset(g.Begin(a,true,100),State::AwaitNeutral);
    // Strict capture age: exact 100 refused (also old receipt limit).
    NoOffset(Input(g,a,1,100,200),State::Revoked);
    NoOffset(g.Begin(b,true,199),State::Revoked); // rollback cannot revive or reset high-water
    NoOffset(g.Begin(c,true,201),State::AwaitNeutral);
    Offset(Input(g,c,1,201,300),0,0); // 99ms accepted
    NoOffset(g.Poll(c,301,true,true),State::Revoked);
    NoOffset(g.Begin({11,22,4},false,302),State::Revoked);
    NoOffset(g.Begin({11,22,4},true,303),State::Rejected);
    NoOffset(g.Begin({11,22,5},true,303),State::AwaitNeutral);
    NoOffset(g.Poll({11,22,5},304,false,true),State::Revoked);
    NoOffset(g.Begin({11,22,6},true,305),State::AwaitNeutral);
    NoOffset(g.Poll({11,22,6},306,true,false),State::Revoked);
    NoOffset(g.Begin({11,22,7},true,307),State::AwaitNeutral);
    Offset(Input(g,{11,22,7},1,307,307),0,0);
    NoOffset(g.ResetNeutral({11,22,7},320,true,true),State::AwaitNeutral);
    NoOffset(Input(g,{11,22,7},2,319,321),State::Revoked); // queued before reset
}
void OverflowAndBounds() {
    SeatedAccessibilityPreview g;
    constexpr auto max=(std::numeric_limits<uint64_t>::max)();
    const SeatedPreviewScope last{max,max,max};
    NoOffset(g.Begin(last,true,max-20),State::AwaitNeutral);
    Offset(Input(g,last,1,max-20,max-20),0,0);
    Offset(Input(g,last,2,max-1,max-1,-1,1),-0.0114,0.665);
    NoOffset(g.Revoke(last),State::Revoked);
    NoOffset(g.Begin({1,1,1},true,max),State::Rejected);
    SeatedAccessibilityPreview bounds;
    NoOffset(bounds.Begin(a,true,10),State::AwaitNeutral);
    Offset(Input(bounds,a,1,10,10),0,0);
    SeatedPreviewResult r;
    for(uint64_t i=2;i<=101;++i)r=Input(bounds,a,i,10+i*50,10+i*50,-1,1);
    // First step above used an exact 100ms gap; use fresh independent run
    // below with a safe contiguous cadence, and preserve the rejected gate.
    NoOffset(r,State::Rejected);
    NoOffset(bounds.Begin(b,true,5200),State::AwaitNeutral);
    Offset(Input(bounds,b,1,5200,5200),0,0);
    for(uint64_t i=2;i<=101;++i)r=Input(bounds,b,i,5200+(i-1)*50,5200+(i-1)*50,-1,1);
    Offset(r,SeatedAccessibility::kMinHeightM,SeatedAccessibility::kMaxLeanDeg);
}
}
int main(){NeutralAndScope();FailureBoundaries();OverflowAndBounds();std::puts("SEATED_ACCESSIBILITY_PREVIEW_PASS");}
