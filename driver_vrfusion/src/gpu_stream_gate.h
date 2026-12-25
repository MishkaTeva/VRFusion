#pragma once
#include <cstdint>
namespace vrfusion_gpu_stream {
// Immutable source epochs are even for scene, odd for standby. Black pacing
// has no dependence on incoming frames, and waking never authorizes stale data.
class FrameGate {
    uint64_t epoch_=0, nextBlack_=0, lastInputMs_=0;
    bool exactSourceKnown_=false;
public:
    bool Update(uint64_t epoch) {
        if(epoch<=epoch_)return false;
        epoch_=epoch;nextBlack_=0;return true;
    }
    bool Scene(uint64_t epoch) const {return epoch!=0 && epoch==epoch_ && !(epoch&1);}
    bool BlackDue(uint64_t nowMs) const {return (epoch_&1) && nowMs>=nextBlack_;}
    void BlackPublished(uint64_t nowMs){nextBlack_=nowMs+100;}
    // READY may be idle for seconds before a reader claims it; activation
    // starts a fresh grace period rather than inheriting the READY timestamp.
    void StartInputGrace(uint64_t nowMs){lastInputMs_=nowMs;}
    bool RecordSceneInput(uint64_t epoch,uint64_t nowMs){
        if(!Scene(epoch))return false;
        lastInputMs_=nowMs;return true;
    }
    bool InputStale(uint64_t nowMs) const {
        return !(epoch_&1) && nowMs>=lastInputMs_ && nowMs-lastInputMs_>1000;
    }
    // A validated exact source is remembered across runtime standby. The black
    // output is independently generated; it never reuses a stale scene texture.
    void RememberSource(bool exact){exactSourceKnown_=exact;}
    bool CanRestoreBlack(uint64_t epoch) const {
        return exactSourceKnown_ && epoch==epoch_ && (epoch&1)!=0;
    }
    uint64_t Epoch() const{return epoch_;}
};
}
