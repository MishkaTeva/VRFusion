// B5/I4 deterministic SYNTHETIC replay of actual production pose math.
// No device, OpenVR runtime, file trace, network, audio, or image access.
#include "pose_math.h"
#include <cassert>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <iostream>
#include <stdexcept>

namespace {
constexpr uint32_t kSeed=0x9e3779b9u;
constexpr uint64_t kSampleMs=33, kPresentationMs=16;
constexpr int kStationarySamples=120;
struct ReplayClock {
    using time_point=std::chrono::steady_clock::time_point;
    inline static time_point value{};
    static time_point now(){return value;}
    static void at(uint64_t ms){value=time_point{}+std::chrono::milliseconds(ms);}
};
using Interpolator=BasicPoseInterpolator<ReplayClock>;
using MeasuredLeg=BasicMeasuredKinectLeg<Interpolator>;
const vr::HmdQuaternion_t identity{1,0,0,0};

uint32_t next(uint32_t &state){
    // Fixed portable xorshift32; never depends on wall clock or implementation RNG.
    state^=state<<13;state^=state>>17;state^=state<<5;return state;
}
long long micrometres(double metres){
    if(!std::isfinite(metres)||metres<0.0||metres>1000.0)
        throw std::runtime_error("nonfinite/out-of-range synthetic metric");
    return std::llround(metres*1000000.0);
}
struct Rms {
    double sum=0;uint64_t count=0;
    void add(double value){
        if(!std::isfinite(value))throw std::runtime_error("nonfinite synthetic pose");
        sum+=value*value;++count;
    }
    long long value()const{
        if(!count)throw std::runtime_error("empty replay metric");
        return micrometres(std::sqrt(sum/static_cast<double>(count)));
    }
};
vr::DriverPose_t presented(Interpolator& pose,uint64_t time){
    ReplayClock::at(time);vr::DriverPose_t result{};result.poseIsValid=true;
    pose.FillPose(result);
    if(!result.poseIsValid||!std::isfinite(result.vecPosition[0])||!std::isfinite(result.vecVelocity[0]))
        throw std::runtime_error("invalid synthetic presentation");
    return result;
}
struct Stationary {
    long long rawRms,presentedRms,rawJitter,presentedJitter;
};
Stationary stationary(){
    Interpolator pose;uint32_t seed=kSeed;
    Rms raw,published,rawJitter,publishedJitter;
    double priorRaw=0,priorPublished=0;
    for(int frame=0;frame<kStationarySamples;++frame){
        const uint64_t time=1000+static_cast<uint64_t>(frame)*kSampleMs;
        ReplayClock::at(time);
        // Fixed synthetic stationary X noise in [-5,+5] mm around zero.
        const float x=static_cast<float>(static_cast<int>(next(seed)%11)-5)/1000.f;
        if(!pose.OnKinectSample(x,0,0,identity,false,true,4.5f))
            throw std::runtime_error("stationary trace rejected");
        const auto output=presented(pose,time+kPresentationMs);
        raw.add(x);published.add(output.vecPosition[0]);
        if(frame){rawJitter.add(x-priorRaw);publishedJitter.add(output.vecPosition[0]-priorPublished);}
        priorRaw=x;priorPublished=output.vecPosition[0];
    }
    return {raw.value(),published.value(),rawJitter.value(),publishedJitter.value()};
}
struct StepStop {long long overshoot;int settleMs;};
StepStop step_stop(){
    Interpolator pose;
    constexpr int movingFrames=10, stationaryFrames=30;
    constexpr float end=0.30f;
    double peakOver=0;int settleMs=-1;
    // Settled means the first frame from which every remaining sample stays
    // within 1 mm and 0.01 m/s; do not report a transient crossing as recovery.
    for(int frame=0;frame<movingFrames+stationaryFrames;++frame){
        const auto time=20000+static_cast<uint64_t>(frame)*kSampleMs;
        const float x=frame<movingFrames?end*static_cast<float>(frame)/static_cast<float>(movingFrames):end;
        ReplayClock::at(time);
        if(!pose.OnKinectSample(x,0,0,identity,false,true,4.5f))
            throw std::runtime_error("step-stop trace rejected");
        const auto output=presented(pose,time+kPresentationMs);
        if(frame>=movingFrames){
            peakOver=std::max(peakOver,output.vecPosition[0]-static_cast<double>(end));
            if(std::abs(output.vecPosition[0]-static_cast<double>(end))<=.001
                &&std::abs(output.vecVelocity[0])<=.01){
                if(settleMs<0)settleMs=(frame-movingFrames)*static_cast<int>(kSampleMs)+static_cast<int>(kPresentationMs);
            }else settleMs=-1;
        }
    }
    return {micrometres(peakOver),settleMs};
}
struct Dropout {int held,expired,firstExpiryAge;long long reacquireVelocityUmPerSec;};
Dropout dropout(){
    Interpolator pose;MeasuredLeg leg;
    uint64_t time=40000;
    for(int sample=0;sample<3;++sample){
        ReplayClock::at(time);
        if(!leg.Update(pose,time,true,true,.02f*static_cast<float>(sample),.4f,.3f,identity))
            throw std::runtime_error("leg trace rejected");
        time+=kSampleMs;
    }
    const uint64_t lastMeasured=time-kSampleMs;
    int held=0,expired=0,firstExpired=-1;
    constexpr int lostSamples=12;
    for(int frame=0;frame<lostSamples;++frame,time+=kSampleMs){
        ReplayClock::at(time);
        // Missing/inferred positions must never refresh measured validity.
        if(leg.Update(pose,time,true,false,9,9,9,identity))
            throw std::runtime_error("missing leg accepted");
        vr::DriverPose_t output{};
        leg.FillPose(pose,output,time,true);
        const auto phase=leg.Phase(time);
        if(phase==KinectLegPhase::Held && output.poseIsValid)++held;
        else if(phase==KinectLegPhase::Expired && !output.poseIsValid){
            ++expired;
            if(firstExpired<0)firstExpired=static_cast<int>(time-lastMeasured);
        }else throw std::runtime_error("unexpected synthetic dropout phase");
        if(output.vecVelocity[0]!=0.0)throw std::runtime_error("dropout velocity was not held");
    }
    ReplayClock::at(time);
    if(!leg.Update(pose,time,true,true,.2f,.4f,.3f,identity))
        throw std::runtime_error("leg reacquisition rejected");
    vr::DriverPose_t output{};leg.FillPose(pose,output,time,true);
    if(!output.poseIsValid||leg.Phase(time)!=KinectLegPhase::Measured)
        throw std::runtime_error("leg did not reacquire");
    return {held,expired,firstExpired,micrometres(std::abs(output.vecVelocity[0]))};
}
}
int main(){
    try{
        const auto a=stationary();
        const auto b=step_stop();
        const auto c=dropout();
        std::cout<<"{\"schema\":1,\"scope\":\"synthetic_pose_replay\",\"seed\":"<<kSeed
            <<",\"sample_ms\":"<<kSampleMs<<",\"presentation_offset_ms\":"<<kPresentationMs
            <<",\"stationary\":{\"samples\":"<<kStationarySamples<<",\"raw_rms_um\":"<<a.rawRms
            <<",\"presented_rms_um\":"<<a.presentedRms<<",\"raw_jitter_rms_um\":"<<a.rawJitter
            <<",\"presented_jitter_rms_um\":"<<a.presentedJitter<<"},\"step_stop\":{\"peak_overshoot_um\":"<<b.overshoot
            <<",\"settled_after_ms\":";
        if(b.settleMs<0)std::cout<<"null";else std::cout<<b.settleMs;
        std::cout<<"},\"leg_dropout\":{\"held_valid_samples\":"<<c.held<<",\"expired_samples\":"<<c.expired
            <<",\"first_expiry_age_ms\":"<<c.firstExpiryAge
            <<",\"reacquire_velocity_um_per_s\":"<<c.reacquireVelocityUmPerSec<<"}}\n";
        return 0;
    }catch(const std::exception& e){std::cerr<<"synthetic replay failed: "<<e.what()<<"\n";return 1;}
}
