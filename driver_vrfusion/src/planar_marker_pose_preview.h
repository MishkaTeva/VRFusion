#pragma once

// H1 offline planar square-marker pose from caller-supplied ordered, rectified
// corners and declared RGB camera intrinsics. No detector, image capture,
// RGB-depth/floor transform, marker identity verification, HMD pose or runtime
// correction. Camera convention +X right, +Y image-down, +Z forward.
#include <array>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <optional>

namespace vrfusion::planar_marker_pose_preview {
enum class Provenance { Unknown,Synthetic,DeclaredDetectorReceipt };
struct Scope {
    uint64_t session=0, camera=0, calibrationGeneration=0, marker=0, epoch=0;
    bool Valid() const noexcept {return session!=0&&camera!=0&&calibrationGeneration!=0&&marker!=0&&epoch!=0;}
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&camera==b.camera&&calibrationGeneration==b.calibrationGeneration&&marker==b.marker&&epoch==b.epoch;
    }
};
struct Pixel {double u=0,v=0;};
struct CameraPoint {double x=0,y=0,z=0;};
struct Intrinsics {
    Scope scope{};
    uint32_t width=0,height=0;
    double fx=0,fy=0,cx=0,cy=0,markerSideMetres=0;
    bool rectified=false,declaredValid=false;
};
struct Observation {
    Scope scope{};
    uint64_t sequence=0,capturedMs=0;
    Provenance provenance=Provenance::Unknown;
    bool orderedCornersValid=false;
    // Detector-declared order: top-left, top-right, bottom-right, bottom-left
    // in the marker's own decoded orientation; no identity is inferred here.
    std::array<Pixel,4> corners{};
};
struct Request {bool explicitOptIn=false;Scope selected{};Intrinsics intrinsics{};Observation observation{};uint64_t nowMs=0;};
enum class Status { Off,Unknown,Preview };
struct Pose {
    CameraPoint position,axisX,axisY,axisZ; // marker-local axes in camera coordinates
    double maxReprojectionPx=0;
};
struct Result {
    Status status=Status::Unknown;
    std::optional<Pose> pose;
    bool physicalVerified=false,runtimeApplied=false;
};
inline constexpr uint64_t kMaxAgeMs=100;
inline constexpr double kMinSide=.02,kMaxSide=.12,kMinZ=.4,kMaxZ=3.8;
inline constexpr double kMinArea=16.,kMaxResidualPx=1.5,kMinFrontCos=.573576436351046; // reference hypothesis 55°
namespace detail {
inline CameraPoint Add(CameraPoint a,CameraPoint b) noexcept {return {a.x+b.x,a.y+b.y,a.z+b.z};}
inline CameraPoint Scale(CameraPoint a,double s) noexcept {return {a.x*s,a.y*s,a.z*s};}
inline double Dot(CameraPoint a,CameraPoint b) noexcept {return a.x*b.x+a.y*b.y+a.z*b.z;}
inline double Norm(CameraPoint a) noexcept {return std::hypot(a.x,a.y,a.z);}
inline CameraPoint Cross(CameraPoint a,CameraPoint b) noexcept {return {a.y*b.z-a.z*b.y,a.z*b.x-a.x*b.z,a.x*b.y-a.y*b.x};}
inline bool Finite(CameraPoint a) noexcept {return std::isfinite(a.x)&&std::isfinite(a.y)&&std::isfinite(a.z);}
inline bool CornersValid(const std::array<Pixel,4>& p,uint32_t w,uint32_t h) noexcept {
    for(auto x:p)if(!std::isfinite(x.u)||!std::isfinite(x.v)||x.u<0||x.v<0||x.u>=w||x.v>=h)return false;
    double twiceArea=0;
    for(size_t i=0;i<4;++i){const auto a=p[i],b=p[(i+1)%4],c=p[(i+2)%4];
        const double turn=(b.u-a.u)*(c.v-b.v)-(b.v-a.v)*(c.u-b.u);
        if(turn<=1.0)return false; // reject mirrored, coincident or nonconvex order
        twiceArea+=a.u*b.v-a.v*b.u;
    }
    return twiceArea>=2*kMinArea;
}
using Augmented=std::array<std::array<double,9>,8>;
inline std::optional<std::array<double,8>> Solve(Augmented a) noexcept {
    for(size_t col=0;col<8;++col){size_t pivot=col;
        for(size_t r=col+1;r<8;++r)if(std::abs(a[r][col])>std::abs(a[pivot][col]))pivot=r;
        if(!std::isfinite(a[pivot][col])||std::abs(a[pivot][col])<1e-10)return std::nullopt;
        if(pivot!=col)std::swap(a[pivot],a[col]);
        const double d=a[col][col];for(size_t j=col;j<9;++j)a[col][j]/=d;
        for(size_t r=0;r<8;++r)if(r!=col){const double f=a[r][col];for(size_t j=col;j<9;++j)a[r][j]-=f*a[col][j];}
    }
    std::array<double,8> x{};for(size_t i=0;i<8;++i){x[i]=a[i][8];if(!std::isfinite(x[i]))return std::nullopt;}return x;
}
inline constexpr std::array<Pixel,4> kUnitSquare{{{-1,-1},{1,-1},{1,1},{-1,1}}};
}
inline Result Evaluate(const Request& r) noexcept {
    if(!r.explicitOptIn)return {Status::Off,std::nullopt,false,false};
    const auto& c=r.intrinsics;const auto& o=r.observation;
    if(!r.selected.Valid()||!(c.scope==r.selected)||!(o.scope==r.selected)||
       !c.rectified||!c.declaredValid||!o.orderedCornersValid||o.sequence==0||
       (o.provenance!=Provenance::Synthetic&&o.provenance!=Provenance::DeclaredDetectorReceipt)||
       o.capturedMs>r.nowMs||r.nowMs-o.capturedMs>=kMaxAgeMs||c.width!=640||c.height!=480||
       !std::isfinite(c.fx)||!std::isfinite(c.fy)||c.fx<100||c.fx>2000||c.fy<100||c.fy>2000||
       !std::isfinite(c.cx)||!std::isfinite(c.cy)||c.cx<0||c.cx>=c.width||c.cy<0||c.cy>=c.height||
       !std::isfinite(c.markerSideMetres)||c.markerSideMetres<kMinSide||c.markerSideMetres>kMaxSide||
       !detail::CornersValid(o.corners,c.width,c.height))return {};
    detail::Augmented m{};
    for(size_t i=0;i<4;++i){const double X=detail::kUnitSquare[i].u,Y=detail::kUnitSquare[i].v;
        const double u=(o.corners[i].u-c.cx)/c.fx,v=(o.corners[i].v-c.cy)/c.fy;
        m[2*i]={X,Y,1,0,0,0,-u*X,-u*Y,u};m[2*i+1]={0,0,0,X,Y,1,-v*X,-v*Y,v};
    }
    const auto h=detail::Solve(m);if(!h)return {};
    const CameraPoint c1{(*h)[0],(*h)[3],(*h)[6]},c2{(*h)[1],(*h)[4],(*h)[7]},c3{(*h)[2],(*h)[5],1};
    const double n1=detail::Norm(c1),n2=detail::Norm(c2),avg=(n1+n2)*.5;
    if(!std::isfinite(avg)||avg<1e-10||std::abs(n1-n2)>avg*.1)return {};
    const auto ax=detail::Scale(c1,1/n1),y0=detail::Scale(c2,1/n2);
    const double dot=detail::Dot(ax,y0);if(!std::isfinite(dot)||std::abs(dot)>.1)return {};
    const auto y1=detail::Add(y0,detail::Scale(ax,-dot));const double yn=detail::Norm(y1);if(yn<1e-10)return {};
    const auto ay=detail::Scale(y1,1/yn),az=detail::Cross(ax,ay);
    const auto t=detail::Scale(c3,(c.markerSideMetres*.5)/avg);
    if(!detail::Finite(t)||!detail::Finite(az)||az.z<kMinFrontCos||t.z<kMinZ||t.z>kMaxZ||detail::Norm(t)>4.)return {};
    double worst=0;
    for(size_t i=0;i<4;++i){const double half=c.markerSideMetres*.5;
        const auto p=detail::Add(t,detail::Add(detail::Scale(ax,detail::kUnitSquare[i].u*half),detail::Scale(ay,detail::kUnitSquare[i].v*half)));
        if(!detail::Finite(p)||p.z<=0)return {};
        const double u=c.fx*p.x/p.z+c.cx,v=c.fy*p.y/p.z+c.cy;
        const double e=std::hypot(u-o.corners[i].u,v-o.corners[i].v);
        if(!std::isfinite(e)||e>kMaxResidualPx)return {};
        worst=std::max(worst,e);
    }
    return {Status::Preview,Pose{t,ax,ay,az,worst},false,false};
}
} // namespace vrfusion::planar_marker_pose_preview
