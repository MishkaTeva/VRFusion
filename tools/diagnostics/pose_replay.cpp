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
// Synthetic orientation diagnostics use the shortest geodesic distance on
// SO(3), not Euler differences: q and -q represent the same orientation.
constexpr double kPi=3.14159265358979323846;
vr::HmdQuaternion_t yaw_degrees(double degrees){
    const double half=degrees*kPi/360.0;
    return {std::cos(half),0,std::sin(half),0};
}
vr::HmdQuaternion_t negate(vr::HmdQuaternion_t q){return {-q.w,-q.x,-q.y,-q.z};}
double angular_degrees(vr::HmdQuaternion_t a,vr::HmdQuaternion_t b){
    if(!NormalizePoseQuat(a)||!NormalizePoseQuat(b))throw std::runtime_error("invalid synthetic orientation");
    const double dot=std::abs(a.w*b.w+a.x*b.x+a.y*b.y+a.z*b.z);
    return 2.0*std::acos(std::clamp(dot,0.0,1.0))*180.0/kPi;
}
long long millidegrees(double degrees){
    if(!std::isfinite(degrees)||degrees<0||degrees>180.000001)
        throw std::runtime_error("nonfinite/out-of-range synthetic angle");
    return std::llround(degrees*1000.0);
}
struct AngularRms {
    double sum=0;uint64_t count=0;
    void add(double degrees){(void)millidegrees(degrees);sum+=degrees*degrees;++count;}
    long long value()const{
        if(!count)throw std::runtime_error("empty synthetic angular metric");
        return millidegrees(std::sqrt(sum/static_cast<double>(count)));
    }
};
struct AngularStationary {
    long long rawRms,presentedRms,rawJitter,presentedJitter,signMaxError;
    int signFlips;
};
AngularStationary angular_stationary(){
    Interpolator pose,alternate;uint32_t seed=kSeed;
    AngularRms raw,published,rawJitter,publishedJitter;
    constexpr double trueYaw=17.0, signToleranceDegrees=0.00005;
    const auto reference=yaw_degrees(trueYaw);
    auto priorRaw=reference,priorPublished=reference;
    double signMaxError=0;int signFlips=0;
    for(int frame=0;frame<kStationarySamples;++frame){
        const auto time=60000+static_cast<uint64_t>(frame)*kSampleMs;
        // Independent, repeatable stationary yaw noise in [-0.5,+0.5] degrees.
        const double noise=static_cast<int>(next(seed)%11)-5;
        const auto sample=yaw_degrees(trueYaw+noise/10.0);
        const auto alternateSample=(frame%2)?negate(sample):sample;
        if(frame%2)++signFlips;
        if(angular_degrees(sample,alternateSample)>signToleranceDegrees)
            throw std::runtime_error("equivalent synthetic quaternion representation differs");
        ReplayClock::at(time);
        if(!pose.OnKinectSample(0,0,0,sample,false,true,4.5f)||
           !alternate.OnKinectSample(0,0,0,alternateSample,false,true,4.5f))
            throw std::runtime_error("angular stationary trace rejected");
        const auto q=presented(pose,time+kPresentationMs).qRotation;
        const auto equivalent=presented(alternate,time+kPresentationMs).qRotation;
        const double signError=angular_degrees(q,equivalent);
        if(signError>signToleranceDegrees)throw std::runtime_error("orientation presentation depends on quaternion sign");
        signMaxError=std::max(signMaxError,signError);
        raw.add(angular_degrees(sample,reference));published.add(angular_degrees(q,reference));
        if(frame){rawJitter.add(angular_degrees(sample,priorRaw));publishedJitter.add(angular_degrees(q,priorPublished));}
        priorRaw=sample;priorPublished=q;
    }
    if(raw.count!=kStationarySamples||published.count!=kStationarySamples||
       rawJitter.count!=kStationarySamples-1||publishedJitter.count!=kStationarySamples-1)
        throw std::runtime_error("incomplete synthetic angular trace");
    return {raw.value(),published.value(),rawJitter.value(),publishedJitter.value(),millidegrees(signMaxError),signFlips};
}
constexpr int kYawRampSamples=10,kYawStopSamples=30;
constexpr double kYawTargetDegrees=30.0,kYawSettleDegrees=0.1;
struct AngularRampStop {long long peakError;int settleMs;};
AngularRampStop angular_ramp_stop(){
    Interpolator pose;
    const auto target=yaw_degrees(kYawTargetDegrees);
    auto prior=identity;
    double peakError=0;int settleMs=-1;
    // Settling is the first sample after the ramp from which both total
    // orientation error and consecutive presentation delta stay <=0.1 deg
    // throughout the remaining finite stop trace. Not a real-time guarantee.
    for(int frame=0;frame<kYawRampSamples+kYawStopSamples;++frame){
        const auto time=70000+static_cast<uint64_t>(frame)*kSampleMs;
        const double yaw=frame<kYawRampSamples?kYawTargetDegrees*frame/kYawRampSamples:kYawTargetDegrees;
        ReplayClock::at(time);
        if(!pose.OnKinectSample(0,0,0,yaw_degrees(yaw),false,true,4.5f))
            throw std::runtime_error("angular ramp trace rejected");
        const auto q=presented(pose,time+kPresentationMs).qRotation;
        const double error=angular_degrees(q,target),delta=angular_degrees(q,prior);
        if(frame>=kYawRampSamples){
            peakError=std::max(peakError,error);
            if(error<=kYawSettleDegrees&&delta<=kYawSettleDegrees){
                if(settleMs<0)settleMs=(frame-kYawRampSamples)*static_cast<int>(kSampleMs)+static_cast<int>(kPresentationMs);
            }else settleMs=-1;
        }
        prior=q;
    }
    return {millidegrees(peakError),settleMs};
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
        const auto angular=angular_stationary();
        const auto ramp=angular_ramp_stop();
        std::cout<<"{\"schema\":1,\"scope\":\"synthetic_pose_replay\",\"seed\":"<<kSeed
            <<",\"sample_ms\":"<<kSampleMs<<",\"presentation_offset_ms\":"<<kPresentationMs
            <<",\"stationary\":{\"samples\":"<<kStationarySamples<<",\"raw_rms_um\":"<<a.rawRms
            <<",\"presented_rms_um\":"<<a.presentedRms<<",\"raw_jitter_rms_um\":"<<a.rawJitter
            <<",\"presented_jitter_rms_um\":"<<a.presentedJitter<<"},\"step_stop\":{\"peak_overshoot_um\":"<<b.overshoot
            <<",\"settled_after_ms\":";
        if(b.settleMs<0)std::cout<<"null";else std::cout<<b.settleMs;
        std::cout<<"},\"leg_dropout\":{\"held_valid_samples\":"<<c.held<<",\"expired_samples\":"<<c.expired
            <<",\"first_expiry_age_ms\":"<<c.firstExpiryAge
            <<",\"reacquire_velocity_um_per_s\":"<<c.reacquireVelocityUmPerSec<<"},\"orientation\":{\"stationary\":{\"samples\":"<<kStationarySamples
            <<",\"jitter_samples\":"<<kStationarySamples-1<<",\"raw_rms_mdeg\":"<<angular.rawRms
            <<",\"presented_rms_mdeg\":"<<angular.presentedRms<<",\"raw_jitter_rms_mdeg\":"<<angular.rawJitter
            <<",\"presented_jitter_rms_mdeg\":"<<angular.presentedJitter<<",\"sign_flip_samples\":"<<angular.signFlips
            <<",\"sign_max_difference_mdeg\":"<<angular.signMaxError<<"},\"ramp_stop\":{\"ramp_samples\":"<<kYawRampSamples
            <<",\"stop_samples\":"<<kYawStopSamples<<",\"target_yaw_mdeg\":"<<millidegrees(kYawTargetDegrees)
            <<",\"settle_error_mdeg\":"<<millidegrees(kYawSettleDegrees)<<",\"settle_delta_mdeg\":"<<millidegrees(kYawSettleDegrees)
            <<",\"peak_error_mdeg\":"<<ramp.peakError<<",\"settled_after_ms\":";
        if(ramp.settleMs<0)std::cout<<"null";else std::cout<<ramp.settleMs;
        std::cout<<"}}}\n";
        return 0;
    }catch(const std::exception& e){std::cerr<<"synthetic replay failed: "<<e.what()<<"\n";return 1;}
}
