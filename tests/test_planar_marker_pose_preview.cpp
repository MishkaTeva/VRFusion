#undef NDEBUG
#include "../driver_vrfusion/src/planar_marker_pose_preview.h"
#include <cassert>
#include <cstdio>
#include <initializer_list>
#include <limits>
using namespace vrfusion::planar_marker_pose_preview;
namespace {
Request base(){Request r{};Scope s{1,2,3,4,5};r.explicitOptIn=true;r.selected=s;r.nowMs=100;
 r.intrinsics={s,640,480,500,510,319.5,239.5,.04,true,true};
 r.observation={s,1,90,Provenance::Synthetic,true,{}};return r;}
void generate(Request& r,double yaw,double roll,CameraPoint t){
 // Independent direct X/Y/Z formula for Rz(roll)*Ry(yaw), marker in metres.
 const double cy=std::cos(yaw),sy=std::sin(yaw),cr=std::cos(roll),sr=std::sin(roll);
 const double h=r.intrinsics.markerSideMetres*.5;
 const double xs[4]={-h,h,h,-h},ys[4]={-h,-h,h,h};
 for(size_t i=0;i<4;++i){double x=cy*xs[i],y=ys[i],z=-sy*xs[i];
   const double X=t.x+cr*x-sr*y,Y=t.y+sr*x+cr*y,Z=t.z+z;
   r.observation.corners[i]={r.intrinsics.fx*X/Z+r.intrinsics.cx,r.intrinsics.fy*Y/Z+r.intrinsics.cy};}
}
bool near(double x,double y,double tol=1e-7){return std::abs(x-y)<=tol;}
void analytic(){unsigned count=0;
 for(double yaw:{-.8,-.4,0.,.4,.8})for(double roll:{-.4,0.,.4})for(double z:{.6,1.,1.4,2.0})for(double side:{.04,.06}){
  auto r=base();r.intrinsics.markerSideMetres=side;CameraPoint t{.05,-.03,z};generate(r,yaw,roll,t);
  const auto p=Evaluate(r);assert(p.status==Status::Preview&&p.pose&&!p.runtimeApplied&&!p.physicalVerified);
  const auto& v=*p.pose;assert(near(v.position.x,t.x)&&near(v.position.y,t.y)&&near(v.position.z,t.z));
  assert(near(v.axisX.x,std::cos(roll)*std::cos(yaw))&&near(v.axisX.y,std::sin(roll)*std::cos(yaw))&&near(v.axisX.z,-std::sin(yaw)));
  assert(near(v.axisY.x,-std::sin(roll))&&near(v.axisY.y,std::cos(roll))&&near(v.axisY.z,0));
  assert(v.maxReprojectionPx<1e-7);++count;
 }assert(count==120);std::printf("marker pose analytic cases %u\n",count);
}
void gates(){auto r=base();generate(r,0,0,{0,0,1});const auto valid=r;
 r.explicitOptIn=false;assert(Evaluate(r).status==Status::Off);
 r=valid;r.observation.scope.marker=99;assert(!Evaluate(r).pose);
 r=valid;r.intrinsics.scope.calibrationGeneration=99;assert(!Evaluate(r).pose);
 r=valid;r.observation.provenance=Provenance::Unknown;assert(!Evaluate(r).pose);
 r=valid;r.observation.orderedCornersValid=false;assert(!Evaluate(r).pose);
 r=valid;r.nowMs=190;assert(!Evaluate(r).pose);r=valid;r.nowMs=89;assert(!Evaluate(r).pose);
 r=valid;r.intrinsics.rectified=false;assert(!Evaluate(r).pose);
 r=valid;r.intrinsics.fx=0;assert(!Evaluate(r).pose);
 r=valid;r.intrinsics.markerSideMetres=.2;assert(!Evaluate(r).pose);
 r=valid;r.observation.corners[0].u=std::numeric_limits<double>::quiet_NaN();assert(!Evaluate(r).pose);
 r=valid;r.observation.corners[0].u=-1;assert(!Evaluate(r).pose);
 r=valid;std::swap(r.observation.corners[1],r.observation.corners[3]);assert(!Evaluate(r).pose);
 r=valid;r.observation.corners[1]=r.observation.corners[0];assert(!Evaluate(r).pose);
 r=valid;r.observation.corners[0].u+=7;assert(!Evaluate(r).pose);
 r=base();generate(r,1.1,0,{0,0,1});assert(!Evaluate(r).pose);
 r=base();generate(r,0,0,{0,0,.2});assert(!Evaluate(r).pose);
}
}
int main(){analytic();gates();std::puts("PLANAR_MARKER_POSE_PREVIEW_PASS");}
