#undef NDEBUG
#include "../driver_vrfusion/src/scanout_skew_preview.h"
#include <cassert>
#include <cmath>
#include <cstdio>
#include <limits>
#include <initializer_list>
using namespace vrfusion::scanout_skew_preview;
namespace {
Request base(){
    Scope s{1,2,3,4};Request r{};r.explicitOptIn=true;r.allowSyntheticPreview=true;
    r.renderedRayReceiptValid=true;r.sdrRaySpace=true;r.selected=s;r.nativeToLogical=Rotation::Clockwise90;
    r.logicalWidth=2160;r.logicalHeight=1080;r.selectedRefreshHz=120;r.nowMs=100;
    r.calibration={s,Provenance::Synthetic,Direction::TopToBottom,1080,2160,10,1000,1000000./120,8000.,100.,25.,false};return r;
}
bool near(double a,double b){return std::abs(a-b)<1e-8;}
void axis_oracle(){
    auto r=base();for(auto rot:{Rotation::Native,Rotation::Clockwise90,Rotation::Clockwise180,Rotation::Clockwise270}){
        r.nativeToLogical=rot;const bool swap=rot==Rotation::Clockwise90||rot==Rotation::Clockwise270;
        r.logicalWidth=swap?2160:1080;r.logicalHeight=swap?1080:2160;
        for(auto dir:{Direction::TopToBottom,Direction::BottomToTop,Direction::LeftToRight,Direction::RightToLeft}){
            r.calibration.nativeDirection=dir;
            for(int y=0;y<=8;++y)for(int x=0;x<=8;++x){
                // Independent native->logical forward coordinate oracle.
                const double a=x/8.,b=y/8.;Uv logical{};
                switch(rot){case Rotation::Native:logical={a,b};break;case Rotation::Clockwise90:logical={1-b,a};break;
                  case Rotation::Clockwise180:logical={1-a,1-b};break;case Rotation::Clockwise270:logical={b,1-a};break;default:assert(false);}
                const double f=dir==Direction::TopToBottom?b:dir==Direction::BottomToTop?1-b:dir==Direction::LeftToRight?a:1-a;
                const auto p=Evaluate(r,logical);assert(p.status==Status::Preview&&p.fraction&&p.relativeTimeUs&&p.suppliedUncertaintyUs);
                assert(near(*p.fraction,f)&&near(*p.relativeTimeUs,100+8000*f)&&*p.suppliedUncertaintyUs==25);
                assert(!p.runtimeApplied&&!p.physicalScanoutVerified);
            }
        }
    }
    // Same physical portrait top-to-bottom, clockwise90 becomes logical right-to-left.
    r=base();auto left=Evaluate(r,{.25,.5}),right=Evaluate(r,{.75,.5});assert(left.relativeTimeUs&&right.relativeTimeUs&&near(*left.relativeTimeUs-*right.relativeTimeUs,4000));
    r.selectedRefreshHz=60;r.calibration.periodUs=1000000./60;r.calibration.activeUs=16000;
    left=Evaluate(r,{.25,.5});right=Evaluate(r,{.75,.5});assert(left.relativeTimeUs&&right.relativeTimeUs&&near(*left.relativeTimeUs-*right.relativeTimeUs,8000));
}
void fails_closed(){
    auto r=base();r.explicitOptIn=false;assert(Evaluate(r,{0,0}).status==Status::Off);
    r=base();r.allowSyntheticPreview=false;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r.calibration.provenance=Provenance::DeclaredExternalMeasurement;auto p=Evaluate(r,{.5,.5});assert(p.status==Status::Preview&&!p.physicalScanoutVerified);
    r=base();r.calibration.nativeDirection=Direction::Unknown;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.nativeToLogical=Rotation::Unknown;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.logicalWidth=1080;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.selected.modeGeneration=5;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.calibration.revoked=true;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.nowMs=1000;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.nowMs=9;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.calibration.validUntilMs=r.calibration.capturedMs+kMaxReceiptLifetimeMs+1;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.calibration.activeUs=9000;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.calibration.startOffsetUs=1000;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.calibration.uncertaintyUs=std::numeric_limits<double>::quiet_NaN();assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.selectedRefreshHz=90;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.renderedRayReceiptValid=false;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.sdrRaySpace=false;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();r.alreadyFullFrameWarped=true;assert(Evaluate(r,{.5,.5}).status==Status::Unknown);
    r=base();assert(Evaluate(r,{-0.01,.5}).status==Status::Unknown);
}
}
int main(){axis_oracle();fails_closed();std::puts("SCANOUT_SKEW_PREVIEW_PASS (1296 coordinate cases)");}
