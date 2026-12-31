#undef NDEBUG
#include "sdr_contrast_session.h"
#include <cassert>
#include <cmath>
#include <iostream>
using namespace vrfusion_native::sdr_luma_contrast;
int main(){
    assert(ParsePreviewPercent(L"1")==1&&ParsePreviewPercent(L"40")==40);
    for(const auto* s:{L"",L"0",L"01",L"41",L"+1",L"-1",L"1.0",L"1 ",L"999",L" 1"})assert(ParsePreviewPercent(s)==0);
    for(unsigned n=0;n<100;n++)assert(PreviewAllowed(n,Mode::SdrH264,60,false)==(n>=1&&n<=40));
    assert(PreviewAllowed(20,Mode::SdrHevc,59.94,false));
    assert(!PreviewAllowed(20,Mode::Hdr10,60,false)&&!PreviewAllowed(20,Mode::SdrH264,60.01,false)&&!PreviewAllowed(20,Mode::SdrH264,NAN,false)&&!PreviewAllowed(20,Mode::SdrH264,60,true));
    const uint64_t generation=0x100000007ull;
    FrameEvidence e{generation,2,2,5,4,true,true,false,false,true};
    assert(CurrentFrame(generation,e,Stage::Dispatch));
    assert(!CurrentFrame(generation,e,Stage::Submit));
    auto m=MakeMeta(Mode::SdrH264,e);assert(!m.isStandbyBlack&&m.sequence==5&&m.width==2160&&m.height==1080);
    auto bad=e;bad.generation^=uint64_t(1)<<32;assert(!CurrentFrame(generation,bad,Stage::Dispatch));
    bad=e;bad.currentEpoch=3;assert(!CurrentFrame(generation,bad,Stage::Dispatch));
    bad=e;bad.sequence=4;assert(!CurrentFrame(generation,bad,Stage::Dispatch));
    bad=e;bad.owns=false;assert(!CurrentFrame(generation,bad,Stage::Dispatch));
    bad=e;bad.held=false;assert(!CurrentFrame(generation,bad,Stage::Dispatch));
    bad=e;bad.fresh=false;assert(!CurrentFrame(generation,bad,Stage::Dispatch));
    bad=e;bad.inFlight=true;assert(!CurrentFrame(generation,bad,Stage::Dispatch));
    bad=e;bad.mapped=true;assert(!CurrentFrame(generation,bad,Stage::Dispatch)&&CurrentFrame(generation,bad,Stage::Submit));
    bad.epoch=3;bad.currentEpoch=3;assert(MakeMeta(Mode::SdrHevc,bad).isStandbyBlack&&CurrentFrame(generation,bad,Stage::Submit));
    std::cout<<"P5 session ownership, HDR/FPS/strength, stale and standby gates PASS\n";
}
