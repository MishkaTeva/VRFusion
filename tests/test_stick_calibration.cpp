#include "../tools/diagnostics/stick_calibration.h"
#include <cassert>
#include <cmath>
#include <cstdio>
#include <vector>

namespace {
namespace s=vrfusion_diag::stick_calibration;
using Samples=std::vector<s::Sample>;
constexpr std::size_t idleCount=41,sweepCount=97;
struct Fixture { int cx=2000,cy=-1200,xNeg=24000,xPos=26000,yNeg=26000,yPos=28000; };
Samples trace(Fixture f={},int noise=0){
    Samples out;std::uint64_t time=100;
    for(std::size_t i=0;i<idleCount;++i){
        const int n=(static_cast<int>(i%4)==0?1:static_cast<int>(i%4)==2?-1:0)*noise;
        out.push_back({{f.cx+n,f.cy+n},9,time,s::Stick::Left,s::Phase::Idle});time+=50;
    }
    for(int pass=0;pass<2;++pass){
        for(std::size_t i=0;i<sweepCount;++i){
            const double a=(pass?-1.:1.)*2*s::kPi*static_cast<double>(i)/static_cast<double>(sweepCount-1);
            const double x=std::cos(a),y=std::sin(a);
            out.push_back({{f.cx+static_cast<int>(std::lround(x*(x<0?f.xNeg:f.xPos))),
                             f.cy+static_cast<int>(std::lround(y*(y<0?f.yNeg:f.yPos)))},9,time,s::Stick::Left,
                            pass?s::Phase::SweepSecond:s::Phase::SweepFirst});time+=20;
        }
    }
    return out;
}
s::Result fit(const Samples& v){return s::Fit(v.data(),v.size());}
void close(double a,double b,double tolerance=1e-9){assert(std::abs(a-b)<=tolerance);}
void reject(const Samples& v,s::Status reason){const auto r=fit(v);if(r.status!=reason||r.candidate)std::fprintf(stderr,"expected status %d, got %d\n",static_cast<int>(reason),static_cast<int>(r.status));assert(r.status==reason&&!r.candidate);}
void good(){
    const auto min=s::Normalize({-32768,32767});assert(min);close(min->x,-1.);close(min->y,1.);
    assert(!s::Normalize({-32769,0})&&!s::Normalize({0,32768}));
    auto t=trace();const auto r=fit(t);assert(r.status==s::Status::Accepted&&r.candidate);
    const auto c=*r.candidate;
    close(c.center.x,2000./32767.);close(c.center.y,-1200./32767.);
    close(c.repeatableObserved.negative.x,24000./32767.);close(c.repeatableObserved.positive.x,26000./32767.);
    close(c.repeatableObserved.negative.y,26000./32767.);close(c.repeatableObserved.positive.y,28000./32767.);
    assert(!c.noise.angleDefined&&c.noise.majorStdDev==0.&&c.noise.minorStdDev==0.&&c.noise.envelopeMajor==0.&&c.noise.envelopeMinor==0.);
    const auto neutral=s::Preview(c,{2000,-1200});assert(neutral);close(neutral->x,0.);close(neutral->y,0.);
    const auto halves=s::Preview(c,{15000,-1200-13000});assert(halves);close(halves->x,.5);close(halves->y,-.5);
    const auto ends=s::Preview(c,{-32768,32767});assert(ends);close(ends->x,-1);close(ends->y,1);
    double previous=-1.;for(int raw=-32768;raw<=32767;raw+=17){const auto p=s::Preview(c,{raw,-1200});assert(p&&p->x>=previous);previous=p->x;}
    auto malformed=c;malformed.repeatableObserved.negative.x=0;assert(!s::Preview(malformed,{0,0}));
    assert(!s::Preview(c,{32768,0}));
    t=trace({0,0,32768,32767,32768,32767});for(auto& sample:t)sample.stick=s::Stick::Right;
    const auto full=fit(t);assert(full.candidate&&full.candidate->stick==s::Stick::Right);
    close(full.candidate->repeatableObserved.negative.x,1.);close(full.candidate->repeatableObserved.positive.y,1.);
}
void noise(){
    auto t=trace({},300);auto r=fit(t);assert(r.candidate);
    const auto n=r.candidate->noise;
    assert(n.angleDefined&&n.covarianceXX>0&&n.covarianceXY>0);
    close(n.covarianceXX,n.covarianceYY);close(n.covarianceXX,n.covarianceXY);
    close(n.minorStdDev,0.,1e-9);close(n.angleRadians,s::kPi/4.);
    // Real rank-one covariance, empirical regularized envelope contains all idle samples.
    assert(n.majorStdDev>0&&n.envelopeMajor>0&&n.envelopeMinor>0);
    for(std::size_t i=0;i<idleCount;++i){
        const auto p=*s::Normalize(t[i].raw);const double x=p.x-r.candidate->center.x,y=p.y-r.candidate->center.y;
        const double a=(x*std::cos(n.angleRadians)+y*std::sin(n.angleRadians))/n.envelopeMajor;
        const double b=(-x*std::sin(n.angleRadians)+y*std::cos(n.angleRadians))/n.envelopeMinor;
        assert(std::hypot(a,b)<=1.+1e-9);
    }
    // Finite anisotropic, non-singular covariance with known axis ordering.
    t=trace();for(std::size_t i=0;i<idleCount;++i){t[i].raw.x+=((i%2)?300:-300);t[i].raw.y+=((i%4)<2?100:-100);}
    r=fit(t);assert(r.candidate);assert(r.candidate->noise.majorStdDev>r.candidate->noise.minorStdDev&&r.candidate->noise.minorStdDev>0);
}
// Construct actual continuous synthetic timestamps, without treating omitted
// intervals as observation. The inserted points can be anywhere on the stick.
void transition(Samples& t,std::size_t next,s::Phase phase,std::size_t count,std::uint64_t duration){
    const auto end=t[next-1].timeMs,oldStart=t[next].timeMs;
    Samples points;points.reserve(count);
    for(std::size_t i=0;i<count;++i){
        const auto timestamp=end+duration*(i+1)/(count+1);
        points.push_back({{i%2?32767:-32768,i%3?0:32767},t[next].epoch,timestamp,t[next].stick,phase});
    }
    for(std::size_t i=next;i<t.size();++i)t[i].timeMs+=end+duration-oldStart;
    t.insert(t.begin()+static_cast<Samples::difference_type>(next),points.begin(),points.end());
}
void transition_phases(){
    const auto original=trace({},300);const auto baseline=fit(original);assert(baseline.candidate);
    const auto same=[&](const Samples& samples){
        const auto result=fit(samples);assert(result.candidate);
        const auto a=*baseline.candidate,b=*result.candidate;
        assert(a.center.x==b.center.x&&a.center.y==b.center.y);
        assert(a.noise.covarianceXX==b.noise.covarianceXX&&a.noise.covarianceXY==b.noise.covarianceXY&&a.noise.covarianceYY==b.noise.covarianceYY);
        assert(a.noise.envelopeMajor==b.noise.envelopeMajor&&a.noise.envelopeMinor==b.noise.envelopeMinor);
        assert(a.repeatableObserved.negative.x==b.repeatableObserved.negative.x&&a.repeatableObserved.negative.y==b.repeatableObserved.negative.y&&
               a.repeatableObserved.positive.x==b.repeatableObserved.positive.x&&a.repeatableObserved.positive.y==b.repeatableObserved.positive.y);
    };
    auto t=original;transition(t,idleCount,s::Phase::TransitionFirst,19,2000);same(t);
    transition(t,idleCount+19+sweepCount,s::Phase::TransitionSecond,11,1200);same(t);
    t=original;transition(t,idleCount+sweepCount,s::Phase::TransitionSecond,19,2000);same(t);
    t=original;transition(t,idleCount,s::Phase::TransitionFirst,256,3000);same(t); // both bounds inclusive
    t=original;transition(t,idleCount,s::Phase::TransitionFirst,257,3000);reject(t,s::Status::InvalidInput);
    t=original;transition(t,idleCount,s::Phase::TransitionFirst,29,3001);reject(t,s::Status::InvalidInput);
    t=original;transition(t,idleCount+sweepCount,s::Phase::TransitionSecond,29,3001);reject(t,s::Status::InvalidInput);
    t=original;transition(t,idleCount,s::Phase::TransitionFirst,9,2010);reject(t,s::Status::InvalidInput); // actual 201ms gaps
    t=original;transition(t,idleCount,s::Phase::TransitionFirst,9,2000);same(t); // exact 200ms gaps
    t[idleCount+1].epoch++;reject(t,s::Status::InvalidInput);
    t=original;transition(t,idleCount,s::Phase::TransitionFirst,19,2000);t[idleCount+1].stick=s::Stick::Right;reject(t,s::Status::InvalidInput);
    t=original;transition(t,idleCount,s::Phase::TransitionFirst,19,2000);t[idleCount+1].timeMs=t[idleCount].timeMs;reject(t,s::Status::InvalidInput);
    t=original;transition(t,idleCount,s::Phase::TransitionSecond,19,2000);reject(t,s::Status::InvalidInput);
    t=original;transition(t,idleCount+sweepCount,s::Phase::TransitionFirst,19,2000);reject(t,s::Status::InvalidInput);
    // Interesting positions in transition cannot replace a missing sweep.
    t=original;for(std::size_t i=idleCount;i<idleCount+sweepCount;++i)t[i].phase=s::Phase::TransitionFirst;
    reject(t,s::Status::InvalidInput); // cannot skip required SweepFirst
    t=original;transition(t,idleCount,s::Phase::TransitionFirst,19,2000);
    for(std::size_t i=idleCount+19;i<idleCount+19+sweepCount;++i)t[i].raw=t[idleCount+19].raw;
    reject(t,s::Status::InsufficientSweep);
    // Explicit max total: 5s idle + 3s reposition + 15s sweep + 3s
    // reposition + 15s sweep. Every individual gap remains <=200ms.
    t=original;
    for(std::size_t i=0;i<idleCount;++i)t[i].timeMs=100+5000*i/(idleCount-1);
    for(std::size_t i=0;i<sweepCount;++i){
        t[idleCount+i].timeMs=5120+15000*i/(sweepCount-1);
        t[idleCount+sweepCount+i].timeMs=20140+15000*i/(sweepCount-1);
    }
    transition(t,idleCount,s::Phase::TransitionFirst,29,3000);
    transition(t,idleCount+29+sweepCount,s::Phase::TransitionSecond,29,3000);
    assert(t.back().timeMs-t.front().timeMs==s::kMaxCaptureMs);same(t);
    t.back().timeMs++;reject(t,s::Status::InvalidInput);
}
void refusal(){
    const auto original=trace();auto t=original;
    t[3].epoch++;reject(t,s::Status::InvalidInput);
    t=original;t[3].stick=s::Stick::Right;reject(t,s::Status::InvalidInput);
    t=original;t[3].timeMs=t[2].timeMs;reject(t,s::Status::InvalidInput);
    t=original;for(std::size_t i=3;i<t.size();++i)t[i].timeMs+=150;assert(fit(t).candidate); // exactly 200 ms gap
    for(std::size_t i=3;i<t.size();++i){t[i].timeMs++;}
    reject(t,s::Status::InvalidInput); // 201 ms
    t=original;t[3].raw.x=32768;reject(t,s::Status::InvalidInput);
    t=original;t[3].phase=s::Phase::SweepSecond;reject(t,s::Status::InvalidInput);
    t=original;t[3].phase=static_cast<s::Phase>(-1);reject(t,s::Status::InvalidInput);
    t=original;t[0].epoch=0;reject(t,s::Status::InvalidInput);
    t=original;t[0].timeMs=0;reject(t,s::Status::InvalidInput);
    t=original;for(std::size_t i=0;i<t.size();++i)t[i].timeMs=100+i;reject(t,s::Status::InsufficientIdle);
    t=original;std::uint64_t time=100;for(auto& sample:t){sample.timeMs=time;time+=sample.phase==s::Phase::Idle?150:20;}reject(t,s::Status::InsufficientIdle);
    t=original;time=100;for(auto& sample:t){sample.timeMs=time;time+=sample.phase==s::Phase::Idle?50:10;}reject(t,s::Status::InsufficientSweep);
    t=original;for(std::size_t i=0;i<sweepCount;++i)t[idleCount+i].raw=original[idleCount+i/2].raw;reject(t,s::Status::InsufficientSweep);
    t=original;for(std::size_t i=0;i<idleCount;++i)t[i].raw.x=9000;reject(t,s::Status::ExcessiveCenter);
    t=original;for(std::size_t i=0;i<idleCount;++i)t[i].raw.x+=i<idleCount/2?1000:-1000;reject(t,s::Status::UnstableIdle);
    t=original;t[2].raw.y+=5000;reject(t,s::Status::UnstableIdle);
    t=original;for(std::size_t i=idleCount;i<idleCount+sweepCount;++i)t[i].raw={2000+26000,-1200};reject(t,s::Status::InsufficientSweep);
    t=original;t[idleCount+10].raw={2000,-1200};reject(t,s::Status::InsufficientSweep);
    t=original;std::swap(t[idleCount+10].raw,t[idleCount+50].raw);reject(t,s::Status::InsufficientSweep);
    // Same covered angles, but multiple windings are not one ordered circle.
    t=original;for(std::size_t i=0;i<sweepCount;++i)t[idleCount+i].raw=original[idleCount+(i*2)%(sweepCount-1)].raw;
    reject(t,s::Status::InsufficientSweep);
    t=original;for(std::size_t i=idleCount+sweepCount;i<t.size();++i)t[i].raw.x=2000+static_cast<int>((t[i].raw.x-2000)*.86);
    reject(t,s::Status::InconsistentSweep);
    assert(!s::Fit(nullptr,original.size()).candidate&&!s::Fit(original.data(),s::kMaxSamples+1).candidate);
}
}
int main(){good();noise();refusal();transition_phases();}
