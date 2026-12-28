#pragma once

// G2 offline diagnostic for one explicitly selected physical thumbstick.
// This models observed samples, not physical identity, physical stops, a
// statistical confidence region, or a calibration applied to the live driver.
#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <optional>

namespace vrfusion_diag::stick_calibration {

enum class Stick { Left, Right };
// Optional repositioning phases are continuously sampled but excluded from
// the diagnostic math. Keep the existing enum values for direct captures.
enum class Phase { Idle, SweepFirst, SweepSecond, TransitionFirst, TransitionSecond };
struct RawPoint { std::int32_t x,y; };
struct Point { double x=0,y=0; };
struct Sample {
    RawPoint raw;
    std::uint64_t epoch, timeMs; // caller-owned explicit capture lifetime, not a physical device ID
    Stick stick;
    Phase phase;
};
enum class Status { Accepted, InvalidInput, InsufficientIdle, ExcessiveCenter,
                    UnstableIdle, InsufficientSweep, InconsistentSweep };
struct Noise {
    double covarianceXX,covarianceXY,covarianceYY;
    double majorStdDev,minorStdDev;
    double angleRadians; bool angleDefined;
    // Empirical all-sample envelope with a one-count regularizer (not a
    // probability ellipse); actual covariance above can legitimately be zero.
    double envelopeMajor,envelopeMinor,maxRadius;
};
struct Range { Point negative,positive; };
struct Candidate {
    Stick stick;
    Point center;
    Noise noise;
    Range repeatableObserved; // conservative minimum observed excursion across both sweeps
    Range firstObserved,secondObserved;
};
struct Result { Status status; std::optional<Candidate> candidate; };

// Prototype hypotheses; not validated controller specifications or safety limits.
constexpr std::size_t kMinIdleSamples=32,kMaxIdleSamples=512;
constexpr std::size_t kMinSweepSamples=64,kMaxSweepSamples=1024;
constexpr std::size_t kMaxTransitionSamples=256;
constexpr std::size_t kMaxSamples=kMaxIdleSamples+2*kMaxSweepSamples+2*kMaxTransitionSamples,kBins=16;
constexpr std::uint64_t kMaxGapMs=200,kMinIdleMs=2000,kMaxIdleMs=5000;
constexpr std::uint64_t kMinSweepMs=1500,kMaxSweepMs=15000,kMaxTransitionMs=3000,kMaxCaptureMs=41000;
constexpr double kMaxCenter=.20,kMaxIdleRadius=.08,kMaxIdleDrift=.02;
constexpr double kMinSweepRadius=.60,kMinAxisSpan=.55,kMaxSpanDifference=.08;
constexpr double kPi=3.14159265358979323846,kMaxAngularStep=kPi/3.,kMaxReverse=kPi/3.;
constexpr double kMinWinding=2*kPi-kPi/8.,kMaxWinding=2*kPi+kPi/4.;
constexpr double kRawCount=1./32767.;

inline std::optional<Point> Normalize(RawPoint raw){
    if(raw.x < -32768 || raw.x > 32767 || raw.y < -32768 || raw.y > 32767)return std::nullopt;
    // Match Control Center's clamped signed XInput normalization. Existing
    // driver /32767 has a one-count negative overshoot before final clamp.
    return Point{std::max(-1.,raw.x/32767.),std::max(-1.,raw.y/32767.)};
}
namespace detail {
inline Point Add(Point a,Point b){return {a.x+b.x,a.y+b.y};}
inline Point Sub(Point a,Point b){return {a.x-b.x,a.y-b.y};}
inline Point Scale(Point a,double s){return {a.x*s,a.y*s};}
inline double Norm(Point a){return std::hypot(a.x,a.y);}
inline double Dot(Point a,Point b){return a.x*b.x+a.y*b.y;}
inline double Cross(Point a,Point b){return a.x*b.y-a.y*b.x;}
inline bool ValidStick(Stick stick){return stick==Stick::Left||stick==Stick::Right;}
inline int PhaseOrder(Phase phase){
    switch(phase){
        case Phase::Idle:return 0;
        case Phase::TransitionFirst:return 1;
        case Phase::SweepFirst:return 2;
        case Phase::TransitionSecond:return 3;
        case Phase::SweepSecond:return 4;
    }
    return -1;
}
inline bool Finite(Point p){return std::isfinite(p.x)&&std::isfinite(p.y);}
struct Sweep { bool adequate=false;Range range{}; };
inline Sweep ObserveSweep(const Sample* samples,std::size_t count,Point center){
    Sweep s;
    if(count<kMinSweepSamples||count>kMaxSweepSamples)return s;
    const auto duration=samples[count-1].timeMs-samples[0].timeMs;
    if(duration<kMinSweepMs||duration>kMaxSweepMs)return s;
    std::array<bool,kBins> bins{};
    Point previous{};double positive=0,negative=0;
    for(std::size_t i=0;i<count;++i){
        const Point current=Sub(*Normalize(samples[i].raw),center);
        if(Norm(current)<kMinSweepRadius)return s; // explicit outer sweep only
        double angle=std::atan2(current.y,current.x);if(angle<0)angle+=2*kPi;
        const auto bin=std::min(kBins-1,static_cast<std::size_t>(angle*kBins/(2*kPi)));
        bins[bin]=true;
        if(i){
            // Dot/cross angle is continuous across the -pi/+pi seam and
            // preserves winding direction. Refuse jumps/backtracking.
            const double step=std::atan2(Cross(previous,current),Dot(previous,current));
            if(std::abs(step)>kMaxAngularStep)return s;
            if(step>=0)positive+=step;else negative-=step;
        }
        previous=current;
        s.range.positive.x=std::max(s.range.positive.x,current.x);
        s.range.positive.y=std::max(s.range.positive.y,current.y);
        s.range.negative.x=std::max(s.range.negative.x,-current.x);
        s.range.negative.y=std::max(s.range.negative.y,-current.y);
    }
    const double winding=std::abs(positive-negative);
    s.adequate=std::all_of(bins.begin(),bins.end(),[](bool covered){return covered;})&&
        winding>=kMinWinding&&winding<=kMaxWinding&&std::min(positive,negative)<=kMaxReverse&&
        s.range.positive.x>=kMinAxisSpan&&s.range.positive.y>=kMinAxisSpan&&
        s.range.negative.x>=kMinAxisSpan&&s.range.negative.y>=kMinAxisSpan;
    return s;
}
inline bool SameRange(Point a,Point b){return std::abs(a.x-b.x)<=kMaxSpanDifference&&std::abs(a.y-b.y)<=kMaxSpanDifference;}
inline Point MinRange(Point a,Point b){return {std::min(a.x,b.x),std::min(a.y,b.y)};}
} // namespace detail

inline Result Fit(const Sample* samples,std::size_t count){
    using namespace detail;
    if(!samples||count>kMaxSamples||count<kMinIdleSamples+2*kMinSweepSamples)
        return {Status::InvalidInput,std::nullopt};
    const auto epoch=samples[0].epoch;const auto stick=samples[0].stick;
    if(!epoch||!ValidStick(stick)||samples[0].phase!=Phase::Idle)return {Status::InvalidInput,std::nullopt};
    std::array<std::size_t,5> counts{};int phase=0;
    for(std::size_t i=0;i<count;++i){
        const auto& s=samples[i];
        if(!Normalize(s.raw)||s.epoch!=epoch||s.stick!=stick||!s.timeMs||
            (i&&(s.timeMs<=samples[i-1].timeMs||s.timeMs-samples[i-1].timeMs>kMaxGapMs)))
            return {Status::InvalidInput,std::nullopt};
        const int next=PhaseOrder(s.phase);
        const bool direct=(phase==0&&next==2)||(phase==2&&next==4);
        if(next<phase||(next>phase+1&&!direct))return {Status::InvalidInput,std::nullopt};
        phase=next;++counts[static_cast<std::size_t>(phase)];
    }
    if(samples[count-1].timeMs-samples[0].timeMs>kMaxCaptureMs)return {Status::InvalidInput,std::nullopt};
    const auto idle=counts[0];
    if(idle<kMinIdleSamples||idle>kMaxIdleSamples||samples[idle-1].timeMs-samples[0].timeMs<kMinIdleMs||
        samples[idle-1].timeMs-samples[0].timeMs>kMaxIdleMs)return {Status::InsufficientIdle,std::nullopt};
    const auto firstSweep=idle+counts[1],secondSweep=firstSweep+counts[2]+counts[3];
    if(counts[1]>kMaxTransitionSamples||counts[3]>kMaxTransitionSamples)
        return {Status::InvalidInput,std::nullopt};
    if(!counts[2]||!counts[4])return {Status::InsufficientSweep,std::nullopt};
    // Bound the *whole* repositioning interval, including both adjacent
    // intersample gaps. Every transition sample already passed the same
    // epoch/stick/monotonic/gap checks as the measurement phases.
    if(samples[firstSweep].timeMs-samples[idle-1].timeMs>kMaxTransitionMs||
        samples[secondSweep].timeMs-samples[firstSweep+counts[2]-1].timeMs>kMaxTransitionMs)
        return {Status::InvalidInput,std::nullopt};
    // Center relative to the first normalized point so a constant raw idle
    // really is zero covariance, without roundoff from summing that offset.
    const auto origin=*Normalize(samples[0].raw);
    Point sum{},first{},second{};
    for(std::size_t i=0;i<idle;++i){
        const auto p=Sub(*Normalize(samples[i].raw),origin);sum=Add(sum,p);
        if(i<idle/2)first=Add(first,p);else second=Add(second,p);
    }
    const Point center=Add(origin,Scale(sum,1./static_cast<double>(idle)));
    if(std::abs(center.x)>kMaxCenter||std::abs(center.y)>kMaxCenter)return {Status::ExcessiveCenter,std::nullopt};
    first=Scale(first,1./static_cast<double>(idle/2));second=Scale(second,1./static_cast<double>(idle-idle/2));
    if(Norm(Sub(first,second))>kMaxIdleDrift)return {Status::UnstableIdle,std::nullopt};
    double xx=0,xy=0,yy=0,maxRadius=0;
    for(std::size_t i=0;i<idle;++i){
        const auto d=Sub(*Normalize(samples[i].raw),center);
        maxRadius=std::max(maxRadius,Norm(d));xx+=d.x*d.x;xy+=d.x*d.y;yy+=d.y*d.y;
    }
    if(maxRadius>kMaxIdleRadius)return {Status::UnstableIdle,std::nullopt};
    const double inv=1./static_cast<double>(idle);xx*=inv;xy*=inv;yy*=inv;
    const double discriminant=std::hypot(xx-yy,2*xy);
    const double major=std::max(0.,(xx+yy+discriminant)/2),minor=std::max(0.,(xx+yy-discriminant)/2);
    const bool defined=discriminant>1e-18;
    const double angle=defined?.5*std::atan2(2*xy,xx-yy):0.;
    const Point u{std::cos(angle),std::sin(angle)},v{-u.y,u.x};
    const double regMajor=std::sqrt(major+kRawCount*kRawCount),regMinor=std::sqrt(minor+kRawCount*kRawCount);
    double radius=0;
    for(std::size_t i=0;i<idle;++i){
        const auto d=Sub(*Normalize(samples[i].raw),center);
        radius=std::max(radius,std::hypot(Dot(d,u)/regMajor,Dot(d,v)/regMinor));
    }
    const Noise noise{xx,xy,yy,std::sqrt(major),std::sqrt(minor),angle,defined,regMajor*radius,regMinor*radius,maxRadius};
    const auto a=ObserveSweep(samples+firstSweep,counts[2],center);
    const auto b=ObserveSweep(samples+secondSweep,counts[4],center);
    if(!a.adequate||!b.adequate)return {Status::InsufficientSweep,std::nullopt};
    if(!SameRange(a.range.negative,b.range.negative)||!SameRange(a.range.positive,b.range.positive))
        return {Status::InconsistentSweep,std::nullopt};
    const Range range{MinRange(a.range.negative,b.range.negative),MinRange(a.range.positive,b.range.positive)};
    return {Status::Accepted,Candidate{stick,center,noise,range,a.range,b.range}};
}

// Synthetic center/range preview only. No ellipse suppression, driver shaping,
// remapping, triggers, route selection, or live setting changes.
inline std::optional<Point> Preview(const Candidate& candidate,RawPoint raw){
    using namespace detail;
    const auto p=Normalize(raw);const auto& range=candidate.repeatableObserved;
    if(!p||!ValidStick(candidate.stick)||!Finite(candidate.center)||!Finite(range.negative)||!Finite(range.positive)||
        std::abs(candidate.center.x)>kMaxCenter||std::abs(candidate.center.y)>kMaxCenter||
        range.negative.x<kMinAxisSpan||range.negative.y<kMinAxisSpan||range.positive.x<kMinAxisSpan||range.positive.y<kMinAxisSpan||
        range.negative.x>1.+candidate.center.x||range.negative.y>1.+candidate.center.y||
        range.positive.x>1.-candidate.center.x||range.positive.y>1.-candidate.center.y)return std::nullopt;
    const auto d=Sub(*p,candidate.center);
    const auto axis=[](double value,double negative,double positive){return std::clamp(value/(value<0?negative:positive),-1.,1.);};
    return Point{axis(d.x,range.negative.x,range.positive.x),axis(d.y,range.negative.y,range.positive.y)};
}
} // namespace vrfusion_diag::stick_calibration
