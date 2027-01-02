#pragma once

// F2: advisory-only fit and fixed-offset comparisons of the existing scalar HMD neck model.
// A separately measured eye marker and nearly stationary torso are assumptions,
// not evidence supplied by VRFusion's generated eye pose or raw Kinect head.
// Thresholds below are conservative prototype hypotheses, not a live calibration.
#include "../../driver_vrfusion/src/coordinate_frames.h"
#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <optional>

namespace vrfusion_diag {
namespace neck_fit {
namespace c = vrfusion::coordinates;
using Point = c::TaggedPoint3<c::OpenVrWorld,c::Metres>;
using Quat = c::TaggedQuat<c::OpenVrWorld,c::HmdLocal>;
struct SyntheticClock {};
using Stamp = c::StampUs<SyntheticClock>;
struct Sample {
    Point eye;
    Point torso;
    Quat orientation;
    Stamp time;
};
enum class Status { Accepted, InvalidInput, InsufficientExcitation, MovingTorso,
                    OutOfRange, ResidualTooHigh, Ambiguous };
struct Candidate {
    double neckOffsetMetres;
    Point stationaryPivot;
    double rmsResidualMetres, maxResidualMetres, predictorRms, torsoSpanMetres;
};
struct Result {
    Status status;
    std::optional<Candidate> candidate;
};
// Fixed comparisons never solve or choose the scalar neck offset. Each
// candidate removes only its own unknown stationary pivot on the same sweep.
struct FixedResidual {
    double rmsResidualMetres,maxResidualMetres;
    bool passesModelLimits;
};
struct FixedComparison {
    FixedResidual saved,draft;
};
struct ComparisonResult {
    Status status;
    std::optional<FixedComparison> comparison;
};
constexpr std::size_t kMinSamples=8, kMaxSamples=256;
constexpr double kMaxCoordinateMetres=1000., kMaxTorsoSpanMetres=.03;
constexpr double kMinDirectionSpan=.60, kMinPredictorRms=.20;
constexpr double kMaxRmsMetres=.004, kMaxResidualMetres=.010;
constexpr double kMaxOffsetMetres=.25, kRampEndMetres=.02;
constexpr double kRoundoffMetres=1e-12;
constexpr double kAmbiguousDeltaMetres=.005, kAmbiguousRmsGapMetres=.001;

namespace detail {
// Numeric arithmetic is confined here, after the typed metre/quaternion boundary.
// Predictor U is displacement per metre of unknown scalar d; V is metres.
struct Vec { double x=0,y=0,z=0; };
inline Vec operator+(Vec a,Vec b){return {a.x+b.x,a.y+b.y,a.z+b.z};}
inline Vec operator-(Vec a,Vec b){return {a.x-b.x,a.y-b.y,a.z-b.z};}
inline Vec operator*(Vec a,double s){return {a.x*s,a.y*s,a.z*s};}
inline double Dot(Vec a,Vec b){return a.x*b.x+a.y*b.y+a.z*b.z;}
inline double Norm(Vec a){return std::hypot(a.x,a.y,a.z);}
inline Vec Difference(Point a,Point b){return {a.x-b.x,a.y-b.y,a.z-b.z};}
inline bool Bounded(Point p){return c::IsFinite(p)&&std::abs(p.x)<=kMaxCoordinateMetres&&
    std::abs(p.y)<=kMaxCoordinateMetres&&std::abs(p.z)<=kMaxCoordinateMetres;}
inline Vec Rotate(const Quat& q,double x,double y,double z){
    const auto v=q.Rotate(c::TaggedVec3<c::HmdLocal,c::Metres>{x,y,z});return {v.x,v.y,v.z};
}
struct Model { Vec u,v; };
inline Model Terms(const Quat& q,bool low){
    return low?Model{Rotate(q,0.,1.5,-1.),{}}:
               Model{Rotate(q,0.,0.,-1.),Rotate(q,0.,.03,0.)};
}
struct Branch {
    bool excited=false, inRange=false;
    Candidate fit{};
};
struct Moments {
    Vec meanU,meanY;
    double numerator,denominator,excitation;
};
inline Moments MeasureBranch(const Sample* samples,std::size_t count,bool low){
    // Center relative to the first point to remove the unknown pivot and avoid
    // subtracting two large absolute world-coordinate means.
    Vec meanU{},meanY{};
    const double inv=1./static_cast<double>(count);
    for(std::size_t i=0;i<count;++i){
        const auto m=Terms(samples[i].orientation,low);
        meanU=meanU+m.u;meanY=meanY+Difference(samples[i].eye,samples[0].eye)-m.v;
    }
    meanU=meanU*inv;meanY=meanY*inv;
    double numerator=0,denominator=0;
    for(std::size_t i=0;i<count;++i){
        const auto m=Terms(samples[i].orientation,low);
        const auto u=m.u-meanU,y=Difference(samples[i].eye,samples[0].eye)-m.v-meanY;
        numerator+=Dot(u,y);denominator+=Dot(u,u);
    }
    return {meanU,meanY,numerator,denominator,std::sqrt(denominator*inv)};
}
inline bool Excited(const Moments& m){
    return std::isfinite(m.excitation)&&m.excitation>=kMinPredictorRms;
}
inline Candidate EvaluateBranch(const Sample* samples,std::size_t count,bool low,
                               double torsoSpan,const Moments& moments,double d){
    const double inv=1./static_cast<double>(count);
    const auto meanY=moments.meanY,meanU=moments.meanU;
    const Vec pivotRelative=meanY-meanU*d;
    const Point pivot{samples[0].eye.x+pivotRelative.x,samples[0].eye.y+pivotRelative.y,
                      samples[0].eye.z+pivotRelative.z};
    double sum=0,maximum=0;
    for(std::size_t i=0;i<count;++i){
        const auto m=Terms(samples[i].orientation,low);
        const double residual=Norm(Difference(samples[i].eye,samples[0].eye)-pivotRelative-m.v-m.u*d);
        sum+=residual*residual;maximum=std::max(maximum,residual);
    }
    return {d,pivot,std::sqrt(sum*inv),maximum,moments.excitation,torsoSpan};
}
inline Branch FitBranch(const Sample* samples,std::size_t count,bool low,double torsoSpan){
    const auto moments=MeasureBranch(samples,count,low);
    Branch branch;
    if(!Excited(moments))return branch;
    branch.excited=true;
    double d=moments.numerator/moments.denominator;
    const double lo=low?0.:kRampEndMetres,hi=low?kRampEndMetres:kMaxOffsetMetres;
    if(!std::isfinite(d)||d<lo-kRoundoffMetres||d>hi+kRoundoffMetres)return branch;
    // Snap only numerical roundoff at an exact representable boundary, not a
    // physically out-of-range estimate or a constrained residual minimizer.
    d=std::max(lo,std::min(hi,d));
    branch.inRange=true;
    branch.fit=EvaluateBranch(samples,count,low,torsoSpan,moments,d);
    return branch;
}
inline bool FiniteCandidate(const Candidate& f){return c::IsFinite(f.stationaryPivot)&&
    std::isfinite(f.rmsResidualMetres)&&std::isfinite(f.maxResidualMetres);}
inline bool Passed(const Candidate& f){return FiniteCandidate(f)&&
    f.rmsResidualMetres<=kMaxRmsMetres&&f.maxResidualMetres<=kMaxResidualMetres;}
inline bool Passed(const Branch& b){return b.inRange&&Passed(b.fit);}
struct SweepValidation { Status status; double torsoSpan; };
inline SweepValidation ValidateSweep(const Sample* samples,std::size_t count){
    if(!samples||count<kMinSamples||count>kMaxSamples)return {Status::InvalidInput,0.};
    const auto epoch=samples[0].time.epoch;
    if(!epoch)return {Status::InvalidInput,0.};
    double span=0,minX=1.,maxX=-1.,minY=1.,maxY=-1.;
    const auto reference=samples[0].orientation.Inverse();
    for(std::size_t i=0;i<count;++i){
        const auto& s=samples[i];
        if(!Bounded(s.eye)||!Bounded(s.torso)||s.time.epoch!=epoch||!s.time.micros||
            (i&&s.time.micros<=samples[i-1].time.micros))return {Status::InvalidInput,0.};
        const auto forward=s.orientation.Rotate(c::TaggedVec3<c::HmdLocal,c::UnitDirection>{0.,0.,-1.});
        const auto local=reference.Rotate(forward);
        if(!c::IsFinite(local))return {Status::InvalidInput,0.};
        minX=std::min(minX,local.x);maxX=std::max(maxX,local.x);
        minY=std::min(minY,local.y);maxY=std::max(maxY,local.y);
        for(std::size_t j=0;j<i;++j)span=std::max(span,Norm(Difference(s.torso,samples[j].torso)));
    }
    if(span>kMaxTorsoSpanMetres)return {Status::MovingTorso,0.};
    // Approximate both nod and turn in the first HMD local basis (world
    // rotation invariant). A scalar may mathematically fit single-axis motion,
    // but this conservative diagnostic asks for both to reduce ambiguity.
    if(maxX-minX<kMinDirectionSpan||maxY-minY<kMinDirectionSpan)
        return {Status::InsufficientExcitation,0.};
    return {Status::Accepted,span};
}
} // namespace detail

inline Result Fit(const Sample* samples,std::size_t count){
    using namespace detail;
    const auto validation=ValidateSweep(samples,count);
    if(validation.status!=Status::Accepted)return {validation.status,std::nullopt};
    const double span=validation.torsoSpan;
    const auto low=FitBranch(samples,count,true,span),high=FitBranch(samples,count,false,span);
    if(!low.excited||!high.excited)return {Status::InsufficientExcitation,std::nullopt};
    if(!low.inRange&&!high.inRange)return {Status::OutOfRange,std::nullopt};
    const bool lp=Passed(low),hp=Passed(high);
    if(!lp&&!hp)return {Status::ResidualTooHigh,std::nullopt};
    if(lp&&hp&&std::abs(low.fit.neckOffsetMetres-high.fit.neckOffsetMetres)>=kAmbiguousDeltaMetres&&
        std::abs(low.fit.rmsResidualMetres-high.fit.rmsResidualMetres)<kAmbiguousRmsGapMetres)
        return {Status::Ambiguous,std::nullopt};
    return {Status::Accepted,lp&&(!hp||low.fit.rmsResidualMetres<=high.fit.rmsResidualMetres)?low.fit:high.fit};
}
inline ComparisonResult CompareFixedOffsets(const Sample* samples,std::size_t count,
                                            double saved,double draft){
    using namespace detail;
    if(!std::isfinite(saved)||!std::isfinite(draft))return {Status::InvalidInput,std::nullopt};
    if(saved<0.||saved>kMaxOffsetMetres||draft<0.||draft>kMaxOffsetMetres)
        return {Status::OutOfRange,std::nullopt};
    const auto validation=ValidateSweep(samples,count);
    if(validation.status!=Status::Accepted)return {validation.status,std::nullopt};
    // Require both predictor gates just as in Fit. Sparse excitation must not
    // make a low-offset candidate look persuasive against a high-offset one.
    const auto low=MeasureBranch(samples,count,true),high=MeasureBranch(samples,count,false);
    if(!Excited(low)||!Excited(high))return {Status::InsufficientExcitation,std::nullopt};
    const auto evaluate=[&](double d){
        const bool ramp=d<kRampEndMetres;
        return EvaluateBranch(samples,count,ramp,validation.torsoSpan,ramp?low:high,d);
    };
    const auto a=evaluate(saved),b=evaluate(draft);
    if(!FiniteCandidate(a)||!FiniteCandidate(b))return {Status::InvalidInput,std::nullopt};
    // Ready means reportable residuals, not a winning offset or a calibrated
    // physical device. In particular, both candidates may fail model limits.
    const auto residual=[](const Candidate& f){
        return FixedResidual{f.rmsResidualMetres,f.maxResidualMetres,Passed(f)};
    };
    return {Status::Accepted,FixedComparison{residual(a),residual(b)}};
}
} // namespace neck_fit
} // namespace vrfusion_diag
