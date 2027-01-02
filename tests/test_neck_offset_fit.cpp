#include "../tools/diagnostics/neck_offset_fit.h"
#include "../driver_vrfusion/src/hmd_imu.h"
#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cmath>
#include <limits>
#include <vector>

namespace {
namespace n=vrfusion_diag::neck_fit;
namespace c=vrfusion::coordinates;
constexpr n::Point pivot{1.2,1.4,-2.1},torso{1.2,.9,-2.1};
using Q=n::Quat;
Q q(double yaw,double pitch){
    const double cy=std::cos(yaw/2),sy=std::sin(yaw/2),cp=std::cos(pitch/2),sp=std::sin(pitch/2);
    // R_y(yaw) R_x(pitch); independent analytic quaternion.
    return *Q::FromComponents(cy*cp,cy*sp,sy*cp,-sy*sp);
}
n::Point analyticMarker(double y,double z,double yaw,double pitch){
    // Apply pitch, then yaw directly as a trigonometric matrix, not the fit's quaternion path.
    const double py=std::cos(pitch)*y-std::sin(pitch)*z,pz=std::sin(pitch)*y+std::cos(pitch)*z;
    return {pivot.x+std::sin(yaw)*pz,pivot.y+py,pivot.z+std::cos(yaw)*pz};
}
n::Point analyticEye(double d,double yaw,double pitch){return analyticMarker(d<.02?1.5*d:.03,-d,yaw,pitch);}
std::vector<n::Sample> trace(double d,bool noise=false){
    std::vector<n::Sample> samples;
    unsigned i=0;
    for(double yaw:{0.,-.5,.5})for(double pitch:{0.,-.5,.5}){
        auto eye=analyticEye(d,yaw,pitch);
        if(noise){eye.x+=(int(i%3)-1)*.0003;eye.y+=(int(i%2)*2-1)*.0002;}
        samples.push_back({eye,torso,q(yaw,pitch),{7,1000+10000*++i}});
    }
    return samples;
}
n::Result fit(const std::vector<n::Sample>& samples){return n::Fit(samples.data(),samples.size());}
void close(double a,double b,double tol=1e-9){assert(std::abs(a-b)<=tol);}
void known_offsets(){
    for(double d:{0.,.005,.019,.02,.021,.09,.18,.25}){
        auto samples=trace(d);auto result=fit(samples);
        assert(result.status==n::Status::Accepted&&result.candidate);
        const auto f=*result.candidate;
        close(f.neckOffsetMetres,d);close(f.stationaryPivot.x,pivot.x);close(f.stationaryPivot.y,pivot.y);close(f.stationaryPivot.z,pivot.z);
        assert(f.rmsResidualMetres<1e-10&&f.maxResidualMetres<1e-10&&f.predictorRms>=n::kMinPredictorRms);
        for(const auto& s:samples){
            const auto o=s.orientation;
            const auto live=vrfusion::HmdEyePosition({pivot.x,pivot.y,pivot.z},{o.w(),o.x(),o.y(),o.z()},static_cast<float>(d));
            close(live.x,s.eye.x,1e-7);close(live.y,s.eye.y,1e-7);close(live.z,s.eye.z,1e-7);
        }
    }
    const auto noisy=fit(trace(.09,true));assert(noisy.candidate);
    close(noisy.candidate->neckOffsetMetres,.09,.001);
    assert(noisy.candidate->rmsResidualMetres>0&&noisy.candidate->maxResidualMetres<n::kMaxResidualMetres);
}
void world_transform_and_quaternion_sign(){
    auto samples=trace(.125);
    const auto rotation=*c::TaggedQuat<c::OpenVrWorld,c::OpenVrWorld>::FromAxisAngle({.3,.8,-.4},c::Radians{1.2});
    const auto transform=*c::RigidTransform<c::OpenVrWorld,c::OpenVrWorld>::FromParts(rotation,{45.,-30.,70.});
    for(std::size_t i=0;i<samples.size();++i){
        auto& s=samples[i];s.eye=transform.Point(s.eye);s.torso=transform.Point(s.torso);
        const auto rotated=*rotation.Compose(s.orientation);
        const double sign=i%2?-1.:1.;
        s.orientation=*Q::FromComponents(sign*rotated.w(),sign*rotated.x(),sign*rotated.y(),sign*rotated.z());
    }
    const auto result=fit(samples);assert(result.candidate);
    close(result.candidate->neckOffsetMetres,.125);
    const auto expected=transform.Point(pivot);
    close(result.candidate->stationaryPivot.x,expected.x);close(result.candidate->stationaryPivot.y,expected.y);close(result.candidate->stationaryPivot.z,expected.z);
}
n::ComparisonResult compare(const std::vector<n::Sample>& samples,double saved,double draft){
    return n::CompareFixedOffsets(samples.data(),samples.size(),saved,draft);
}
n::FixedResidual analyticResidual(const std::vector<n::Sample>& actual,double d){
    // Independent analytic matrix oracle, centering the marker differences
    // directly in world coordinates instead of the solver's U/V branch model.
    const auto predicted=trace(d);
    assert(actual.size()==predicted.size());
    std::vector<n::Point> differences;
    n::Point mean{0,0,0};
    for(std::size_t i=0;i<actual.size();++i){
        const auto a=actual[i].eye,b=predicted[i].eye;
        differences.push_back({a.x-b.x,a.y-b.y,a.z-b.z});
        mean.x+=(a.x-b.x)/double(actual.size());
        mean.y+=(a.y-b.y)/double(actual.size());
        mean.z+=(a.z-b.z)/double(actual.size());
    }
    double sum=0.,maximum=0.;
    for(const auto& v:differences){
        const double r=std::hypot(v.x-mean.x,v.y-mean.y,v.z-mean.z);
        sum+=r*r;maximum=std::max(maximum,r);
    }
    const double rms=std::sqrt(sum/double(actual.size()));
    return {rms,maximum,rms<=n::kMaxRmsMetres&&maximum<=n::kMaxResidualMetres};
}
void fixed_comparison(){
    const auto matches=[](const n::FixedResidual& actual,const n::FixedResidual& expected){
        close(actual.rmsResidualMetres,expected.rmsResidualMetres);
        close(actual.maxResidualMetres,expected.maxResidualMetres);
        assert(actual.passesModelLimits==expected.passesModelLimits);
    };
    for(double trueD:{0.,.005,.019,.02,.021,.09,.18,.25}){
        const auto samples=trace(trueD,true);
        for(double saved:{0.,.019,.02,.021,.18,.25}){
            const auto result=compare(samples,saved,trueD);
            assert(result.status==n::Status::Accepted&&result.comparison);
            matches(result.comparison->saved,analyticResidual(samples,saved));
            matches(result.comparison->draft,analyticResidual(samples,trueD));
            assert(result.comparison->draft.passesModelLimits);
        }
    }
    auto actual=trace(.09);
    const auto better=compare(actual,.18,.09);
    assert(better.comparison&&!better.comparison->saved.passesModelLimits&&better.comparison->draft.passesModelLimits);
    const auto worse=compare(actual,.09,.18);
    assert(worse.comparison&&worse.comparison->saved.passesModelLimits&&!worse.comparison->draft.passesModelLimits);
    matches(worse.comparison->saved,better.comparison->draft);
    matches(worse.comparison->draft,better.comparison->saved);
    const auto bothBad=compare(actual,.18,.25);
    assert(bothBad.comparison&&!bothBad.comparison->saved.passesModelLimits&&!bothBad.comparison->draft.passesModelLimits);
    const auto same=compare(actual,.18,.18);
    assert(same.comparison&&same.comparison->saved.rmsResidualMetres==same.comparison->draft.rmsResidualMetres);
    assert(same.comparison->saved.maxResidualMetres==same.comparison->draft.maxResidualMetres);
    // Limits are conjunctive: a low aggregate RMS cannot hide one bad sample.
    auto outlier=trace(.09);
    outlier[4].eye.y+=.012;
    const auto spike=compare(outlier,.09,.09);
    assert(spike.comparison&&spike.comparison->saved.rmsResidualMetres<n::kMaxRmsMetres&&
           spike.comparison->saved.maxResidualMetres>n::kMaxResidualMetres&&!spike.comparison->saved.passesModelLimits);
    const auto rotation=*c::TaggedQuat<c::OpenVrWorld,c::OpenVrWorld>::FromAxisAngle({.3,.8,-.4},c::Radians{1.2});
    const auto transform=*c::RigidTransform<c::OpenVrWorld,c::OpenVrWorld>::FromParts(rotation,{45.,-30.,70.});
    for(auto& row:actual){
        row.eye=transform.Point(row.eye);row.torso=transform.Point(row.torso);
        const auto qRotated=*rotation.Compose(row.orientation);
        row.orientation=*Q::FromComponents(-qRotated.w(),-qRotated.x(),-qRotated.y(),-qRotated.z());
    }
    const auto transformed=compare(actual,.18,.09);
    assert(transformed.comparison);
    matches(transformed.comparison->saved,better.comparison->saved);
    matches(transformed.comparison->draft,better.comparison->draft);
    auto malformed=actual;
    malformed[1].time=malformed[0].time;
    const auto reject=[](const n::ComparisonResult& r,n::Status reason){assert(r.status==reason&&!r.comparison);};
    reject(compare(malformed,.09,.18),n::Status::InvalidInput);
    malformed=actual;malformed[1].time.epoch++;
    reject(compare(malformed,.09,.18),n::Status::InvalidInput);
    malformed=actual;malformed[1].torso.x+=.04;
    reject(compare(malformed,.09,.18),n::Status::MovingTorso);
    malformed=actual;for(auto& row:malformed)row.orientation=q(0,0);
    reject(compare(malformed,.09,.18),n::Status::InsufficientExcitation);
    reject(compare(actual,-.001,.18),n::Status::OutOfRange);
    reject(compare(actual,.09,.251),n::Status::OutOfRange);
    reject(compare(actual,std::numeric_limits<double>::quiet_NaN(),.18),n::Status::InvalidInput);
    reject(compare(actual,.09,std::numeric_limits<double>::infinity()),n::Status::InvalidInput);
}
void refusal(){
    auto original=trace(.09),s=original;
    const auto reject=[](const std::vector<n::Sample>& samples,n::Status reason){const auto r=fit(samples);assert(r.status==reason&&!r.candidate);};
    s[2].time=s[1].time;reject(s,n::Status::InvalidInput);
    s=original;s[2].time.epoch++;reject(s,n::Status::InvalidInput);
    s=original;s[0].time.epoch=0;reject(s,n::Status::InvalidInput);
    s=original;s[0].time.micros=0;reject(s,n::Status::InvalidInput);
    s=original;s[4].eye.x=std::numeric_limits<double>::quiet_NaN();reject(s,n::Status::InvalidInput);
    s=original;s[4].torso.z=std::numeric_limits<double>::infinity();reject(s,n::Status::InvalidInput);
    s=original;s[4].eye.y=1001.;reject(s,n::Status::InvalidInput);
    assert(!Q::FromComponents(0,0,0,0)&&!Q::FromComponents(1,0,0,std::numeric_limits<double>::infinity()));
    s=original;s[1].torso.x+=.016;s[2].torso.x-=.016;reject(s,n::Status::MovingTorso);
    s=original;s[1].torso.x+=.029;assert(fit(s).candidate);
    s=original;s[4].eye.y+=.05;reject(s,n::Status::ResidualTooHigh);
    s=original;for(auto& x:s)x.orientation=q(0,0);reject(s,n::Status::InsufficientExcitation);
    s=original;for(std::size_t i=0;i<s.size();++i)s[i].orientation=q(i%3==0?-.5:i%3==1?0.:.5,0);
    reject(s,n::Status::InsufficientExcitation);
    s=original;for(std::size_t i=0;i<s.size();++i)s[i].orientation=q(.001*double(i%3),.001*double(i/3));
    reject(s,n::Status::InsufficientExcitation);
    // A non-model marker can admit two residual-pass scalar branches with
    // materially different offsets and nearly equal residuals. Refuse both.
    s=original;std::size_t k=0;
    for(double yaw:{0.,-.5,.5})for(double pitch:{0.,-.5,.5})
        s[k++].eye=analyticMarker(.020,-.023,yaw,pitch);
    reject(s,n::Status::Ambiguous);
    reject(trace(.251),n::Status::OutOfRange);
    reject(trace(-.001),n::Status::OutOfRange);
    assert(!n::Fit(nullptr,9).candidate&&!n::Fit(s.data(),7).candidate&&!n::Fit(s.data(),257).candidate);
    // If only the longer low-branch predictor is excited while the high-branch
    // predictor stays below kMinPredictorRms, report InsufficientExcitation rather
    // than misclassifying a valid high-branch offset as OutOfRange.
    {
        auto makeBand=[](int ext){
            std::vector<n::Sample> b;std::uint64_t t=1000;
            for(int i=0;i<256-ext*4;++i)b.push_back({analyticEye(.09,0.,0.),torso,q(0.,0.),{9,t+=1000}});
            for(int i=0;i<ext;++i){
                b.push_back({analyticEye(.09,.5,0.),torso,q(.5,0.),{9,t+=1000}});
                b.push_back({analyticEye(.09,-.5,0.),torso,q(-.5,0.),{9,t+=1000}});
                b.push_back({analyticEye(.09,0.,.5),torso,q(0.,.5),{9,t+=1000}});
                b.push_back({analyticEye(.09,0.,-.5),torso,q(0.,-.5),{9,t+=1000}});
            }
            return b;
        };
        const auto band8=makeBand(8);
        assert(n::detail::FitBranch(band8.data(),band8.size(),true,0.).excited);
        assert(!n::detail::FitBranch(band8.data(),band8.size(),false,0.).excited);
        reject(band8,n::Status::InsufficientExcitation);
        const auto fixed=compare(band8,.01,.09);
        assert(fixed.status==n::Status::InsufficientExcitation&&!fixed.comparison);
        const auto band12=fit(makeBand(12));
        assert(band12.status==n::Status::Accepted&&band12.candidate);
        close(band12.candidate->neckOffsetMetres,.09);
    }
}
}
int main(){known_offsets();world_transform_and_quaternion_sign();refusal();fixed_comparison();}
