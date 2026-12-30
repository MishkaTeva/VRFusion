#pragma once
#include "joint_confidence.h"
#include <array>
#include <cstdint>
#include <optional>
#include <string>

namespace vrfusion {
// Category-only shadow observations from the raw SDK-selected skeleton.
// No output positions, body identity, camera data, or pose control authority.
inline constexpr std::size_t kShadowJoints=20;
struct KinectShadowJoint {
    vrfusion_fbt::Vec3f position{};
    vrfusion_fbt::JointTrackKind kind=vrfusion_fbt::JointTrackKind::NotTracked;
};
struct KinectJointShadowSnapshot {
    std::array<char,kShadowJoints> states{};
    std::uint64_t receiptMs=0,tiltGeneration=0;
    bool seated=false;
    static constexpr std::uint64_t kFreshMs=150;
    std::string Format(std::uint64_t now,bool selected,
                       std::optional<std::uint64_t> tilt,bool currentSeated) const {
        const bool current=selected&&tilt&&*tilt==tiltGeneration&&seated==currentSeated
            &&receiptMs&&now>=receiptMs&&now-receiptMs<kFreshMs;
        return std::string("JOINT_CONFIDENCE_V1:STATE=")+(current?"observed":"unknown")+
            ";AGE_MS="+std::to_string(current?now-receiptMs:99999)+
            ";JOINTS="+(current?std::string(states.begin(),states.end()):std::string(kShadowJoints,'-'));
    }
};
class KinectJointShadow {
    std::array<vrfusion_fbt::JointConfidenceTracker,kShadowJoints> joints_{};
    KinectJointShadowSnapshot snapshot_{};
    std::uint32_t body_=0;
    std::uint64_t highestSource_=0,highestReceipt_=0,tilt_=0;
    bool seated_=false;
public:
    // The raw SDK source/receipt high-water marks survive a scope retirement.
    // A genuinely new owned SDK thread constructs a new instance.
    void Retire() noexcept {
        for(auto& joint:joints_) joint.Reset();
        snapshot_={};body_=0;tilt_=0;seated_=false;
    }
    void RetireAt(std::uint64_t source,std::uint64_t receipt) noexcept {
        if(source>highestSource_)highestSource_=source;
        if(receipt>highestReceipt_)highestReceipt_=receipt;
        Retire();
    }
    const KinectJointShadowSnapshot& Snapshot() const noexcept {return snapshot_;}
    bool Observe(std::uint32_t body,std::uint64_t source,std::uint64_t receipt,
                 std::optional<std::uint64_t> tilt,bool seated,
                 const std::array<KinectShadowJoint,kShadowJoints>& input) noexcept {
        if(!body||!source||!receipt||source<=highestSource_||receipt<=highestReceipt_||!tilt) {
            // Advance each monotonic boundary independently, never regress or
            // allow an old source frame to be reclassified as a fresh receipt.
            RetireAt(source,receipt);return false;
        }
        highestSource_=source;highestReceipt_=receipt;
        if(body_!=body||tilt_!=*tilt||seated_!=seated) Retire();
        body_=body;tilt_=*tilt;seated_=seated;
        snapshot_.receiptMs=receipt;snapshot_.tiltGeneration=*tilt;snapshot_.seated=seated;
        using namespace vrfusion_fbt;
        for(std::size_t i=0;i<joints_.size();++i) {
            const auto& observed=input[i];
            const auto decision=joints_[i].Observe({receipt,observed.position,observed.kind,false,0.f});
            char state='L';
            if(decision.state==JointState::Measured&&decision.isMeasured&&decision.isFresh&&!decision.isSynthetic)state='M';
            else if(decision.state==JointState::Held&&decision.isSynthetic&&!decision.isMeasured&&!decision.isFresh)state='H';
            else if(decision.state==JointState::Reacquiring&&decision.isSynthetic&&!decision.isMeasured&&!decision.isFresh)state='R';
            snapshot_.states[i]=state;
        }
        return true;
    }
};
} // namespace vrfusion
