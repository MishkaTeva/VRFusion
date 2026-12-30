#undef NDEBUG
#include "kinect_capture_route_preview.h"
#include <cassert>
#include <cmath>
#include <cstdio>
#include <limits>
#include <initializer_list>
using namespace vrfusion::kinect_capture_route_preview;
namespace {
Request base(){
    Scope s{1,2,3,0x100000005ULL,6,Provenance::Synthetic};
    Request r{};r.explicitKinectMicOptIn=true;r.connected=true;r.selected=s;r.nowMs=1000;
    r.endpoint={{s,1,950},EndpointKind::KinectArray,State::Yes,State::Yes,State::Yes};
    r.phone={{s,2,980},State::Yes};r.head=Head{{s,3,990},true,0,2};return r;
}
void neutral(const Preview& p,Status s){assert(p.status==s&&!p.azimuthRad&&!p.captureStarted&&!p.runtimeBeamApplied&&!p.aecVerified);}
void gates(){
    auto r=base();r.explicitKinectMicOptIn=false;neutral(Evaluate(r),Status::Off);
    r=base();r.connected=false;neutral(Evaluate(r),Status::Off);
    r=base();r.phone.micStopped=State::Unknown;neutral(Evaluate(r),Status::Unknown);
    r=base();r.phone.micStopped=State::No;neutral(Evaluate(r),Status::Unknown);
    r=base();r.endpoint.kind=EndpointKind::Other;neutral(Evaluate(r),Status::Unknown);
    r=base();r.endpoint.present=State::No;neutral(Evaluate(r),Status::Unknown);
    r=base();r.endpoint.capture=State::Unknown;neutral(Evaluate(r),Status::Unknown);
    r=base();r.endpoint.receipt.scope.sensor=0x200000005ULL;neutral(Evaluate(r),Status::Unknown);
    r=base();r.phone.receipt.scope.routeEpoch=999;neutral(Evaluate(r),Status::Unknown);
    r=base();r.selected.provenance=Provenance::Unknown;neutral(Evaluate(r),Status::Unknown);
    r=base();r.phone.receipt.atMs=750;neutral(Evaluate(r),Status::Unknown);
    r=base();r.endpoint.receipt.atMs=0;neutral(Evaluate(r),Status::Unknown);
    r=base();r.endpoint.receipt.atMs=1001;neutral(Evaluate(r),Status::Unknown);
    r=base();r.endpoint.beamCapability=State::Unknown;neutral(Evaluate(r),Status::ReadyNoBeam);
    r=base();r.head.reset();neutral(Evaluate(r),Status::ReadyNoBeam);
}
void angle(){
    auto r=base();for(double angle:{-1.0,-.5,0.,.5,1.0}){
        r.head->x=2*std::tan(angle);r.head->z=2;
        auto p=Evaluate(r);assert(p.status==Status::BeamHint&&p.azimuthRad&&std::abs(*p.azimuthRad-angle)<1e-12);
        assert(!p.captureStarted&&!p.runtimeBeamApplied&&!p.aecVerified);
    }
    r=base();r.head->x=4;r.head->z=1;neutral(Evaluate(r),Status::ReadyNoBeam);
    r=base();r.head->z=-1;neutral(Evaluate(r),Status::ReadyNoBeam);
    r=base();r.head->x=std::numeric_limits<double>::quiet_NaN();neutral(Evaluate(r),Status::ReadyNoBeam);
    r=base();r.head->receipt.atMs=850;neutral(Evaluate(r),Status::ReadyNoBeam);
    r=base();r.head->selectedMeasuredBody=false;neutral(Evaluate(r),Status::ReadyNoBeam);
    r=base();r.head->receipt.scope.owner=99;neutral(Evaluate(r),Status::ReadyNoBeam);
    r=base();r.head->receipt.atMs=1001;neutral(Evaluate(r),Status::ReadyNoBeam);
}
}
int main(){gates();angle();std::puts("KINECT_CAPTURE_ROUTE_PREVIEW_PASS");}
