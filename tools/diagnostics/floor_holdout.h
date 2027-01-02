#pragma once

// R7 optional model check against explicitly supplied independent, withheld
// floor-contact observations. This is numerical validation within the FIT
// point domain only: never a physical floor or a safe-boundary assertion.
#include "../../driver_vrfusion/src/floor_contact_fit.h"
#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <limits>

namespace vrfusion_diag::floor_holdout {
namespace f=vrfusion_fbt;
constexpr std::size_t kMaxRows=256;

enum class Reason {
    Passed, Invalid, FitTooFew, CheckMissing, CheckUnconfirmed, DuplicatePosition,
    FitRefused, OutsideFitInterior, CheckResidual
};
struct Result {
    Reason reason=Reason::Invalid;
    std::size_t fitRows=0, fitConfident=0, checkRows=0, checkConfident=0;
    bool checkEvaluated=false;
    double checkRmsM=0.0, checkMaxM=0.0;
    // Populated only on pass, never an accepted training plane alone.
    f::FloorFitResult candidate{};
};

namespace detail {
struct Xz {double x=0.0,z=0.0;};
inline Xz XzOf(const f::FloorContactSample& s) noexcept {return {s.pos.x,s.pos.z};}
inline bool Same(Xz a,Xz b) noexcept {return a.x==b.x&&a.z==b.z;}
inline bool Valid(const f::FloorContactSample& s) noexcept {
    return std::isfinite(s.pos.x)&&std::isfinite(s.pos.y)&&std::isfinite(s.pos.z)&&
        std::abs(s.pos.x)<=1000.0&&std::abs(s.pos.y)<=1000.0&&std::abs(s.pos.z)<=1000.0&&
        std::isfinite(s.weight)&&s.weight>0.0&&s.weight<=1.0;
}
inline double Cross(Xz a,Xz b,Xz c) noexcept{
    return (b.x-a.x)*(c.z-a.z)-(b.z-a.z)*(c.x-a.x);
}
// A conservative roundoff guard on edge orientation; this is not a physical
// distance or a movement clearance. Boundary/near-boundary checks refuse.
inline bool StrictLeft(Xz a,Xz b,Xz c) noexcept{
    const double u=(b.x-a.x)*(c.z-a.z),v=(b.z-a.z)*(c.x-a.x);
    const double tolerance=(std::max)(1e-9,64.0*std::numeric_limits<double>::epsilon()*
        (std::abs(u)+std::abs(v)));
    return std::isfinite(u-v)&&u-v>tolerance;
}
struct Hull {
    std::array<Xz,2*kMaxRows> vertices{};
    std::size_t size=0;
    bool StrictlyContains(Xz p) const noexcept {
        if(size<3)return false;
        for(std::size_t i=0;i<size;++i)
            if(!StrictLeft(vertices[i],vertices[(i+1)%size],p))return false;
        return true;
    }
};
inline Hull MakeHull(std::array<Xz,kMaxRows>& points,std::size_t count) noexcept {
    Hull hull{};
    if(count<3||count>points.size())return hull;
    std::sort(points.begin(),points.begin()+static_cast<std::ptrdiff_t>(count),
        [](Xz a,Xz b){return a.x<b.x||(a.x==b.x&&a.z<b.z);});
    for(std::size_t i=0;i<count;++i){
        while(hull.size>=2&&Cross(hull.vertices[hull.size-2],hull.vertices[hull.size-1],points[i])<=0.0)
            --hull.size;
        hull.vertices[hull.size++]=points[i];
    }
    const std::size_t upperStart=hull.size+1;
    for(std::size_t i=count-1;i>0;--i){
        const Xz p=points[i-1];
        while(hull.size>=upperStart&&Cross(hull.vertices[hull.size-2],hull.vertices[hull.size-1],p)<=0.0)
            --hull.size;
        hull.vertices[hull.size++]=p;
    }
    --hull.size; // final point duplicates first
    return hull;
}
inline bool FiniteFit(const f::FloorFitResult& r) noexcept{
    return r.accepted&&std::isfinite(r.plane.slopeX)&&std::isfinite(r.plane.slopeZ)&&
        std::isfinite(r.plane.offsetY)&&std::isfinite(r.rmsMeters)&&
        std::isfinite(r.maxAbsResidualMeters)&&std::isfinite(r.minorSpreadMeters)&&
        std::isfinite(r.tiltDegrees);
}
} // namespace detail

inline Result Verify(const f::FloorContactSample* fit,std::size_t fitCount,
                     const f::FloorContactSample* check,std::size_t checkCount) noexcept {
    Result out{};
    if(fitCount>kMaxRows||checkCount>kMaxRows-fitCount||
       (fitCount!=0&&!fit)||(checkCount!=0&&!check))return out;
    out.fitRows=fitCount;out.checkRows=checkCount;
    std::array<detail::Xz,kMaxRows> positions{},fitPositions{};
    std::size_t seen=0;
    // Validate all explicit inputs first. No point, even unconfident FIT,
    // can masquerade as an independent held-out position.
    for(std::size_t i=0;i<fitCount+checkCount;++i){
        const bool training=i<fitCount;
        const auto& s=training?fit[i]:check[i-fitCount];
        if(!detail::Valid(s))return out;
        const auto p=detail::XzOf(s);
        positions[seen++]=p;
        if(training&&s.confident)fitPositions[out.fitConfident++]=p;
        else if(!training&&s.confident)++out.checkConfident;
    }
    for(std::size_t i=0;i<seen;++i){
        for(std::size_t j=0;j<i;++j){
            if(detail::Same(positions[j],positions[i])){out.reason=Reason::DuplicatePosition;return out;}
        }
    }
    if(out.fitConfident<4){out.reason=Reason::FitTooFew;return out;}
    if(checkCount==0){out.reason=Reason::CheckMissing;return out;}
    // An unconfirmed CHECK must not be discarded to obtain a pass on the
    // remaining rows. Unconfident FIT rows are excluded from fit and hull.
    if(out.checkConfident!=checkCount){out.reason=Reason::CheckUnconfirmed;return out;}
    const f::FloorFitConfig limits{};
    const auto candidate=f::FitWalkAroundFloorPlane(fit,fitCount,{},limits);
    if(!detail::FiniteFit(candidate)){out.reason=Reason::FitRefused;return out;}
    const auto hull=detail::MakeHull(fitPositions,out.fitConfident);
    double maxWeight=0.0;
    for(std::size_t i=0;i<checkCount;++i){
        if(!hull.StrictlyContains(detail::XzOf(check[i]))){
            out.reason=Reason::OutsideFitInterior;return out;
        }
        maxWeight=(std::max)(maxWeight,check[i].weight);
    }
    // Normalize CHECK weights independently; a uniform very small weight
    // cannot underflow the RMS into a false pass.
    double weightSum=0.0,squared=0.0,maxResidual=0.0;
    for(std::size_t i=0;i<checkCount;++i){
        const auto& s=check[i];
        const double residual=std::abs(s.pos.y-candidate.plane.HeightAt(s.pos.x,s.pos.z));
        const double weight=s.weight/maxWeight;
        if(!std::isfinite(residual)||!std::isfinite(weight))return out;
        weightSum+=weight;squared+=weight*residual*residual;
        maxResidual=(std::max)(maxResidual,residual);
    }
    const double rms=std::sqrt(squared/weightSum);
    if(!std::isfinite(rms)||!std::isfinite(maxResidual))return out;
    out.checkEvaluated=true;out.checkRmsM=rms;out.checkMaxM=maxResidual;
    if(rms>limits.maxRmsMeters||maxResidual>limits.maxOutlierMeters){
        out.reason=Reason::CheckResidual;return out;
    }
    out.reason=Reason::Passed;out.candidate=candidate;return out;
}
} // namespace vrfusion_diag::floor_holdout
