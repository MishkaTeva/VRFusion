#pragma once

// A3/D3 position-only reference model. The adapter must supply aligned room-space
// metre deltas (not raw IMU integration), positive camera/VIO preflight evidence,
// and measured Kinect head anchors in the same declared calibration. No ARCore,
// camera, skeleton inference, runtime OpenVR pose, orientation, or hardware proof.
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <limits>
#include <optional>

namespace vrfusion::hybrid_position_preview {
enum class Provenance { Unknown, Synthetic, DeclaredAlignedReceipt };
struct Scope {
    uint64_t session=0,phone=0,sensor=0,body=0,epoch=0,calibration=0;
    Provenance provenance=Provenance::Unknown;
    bool Valid() const noexcept {
        return session&&phone&&sensor&&body&&epoch&&calibration&&
            (provenance==Provenance::Synthetic||provenance==Provenance::DeclaredAlignedReceipt);
    }
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&phone==b.phone&&sensor==b.sensor&&body==b.body&&
            epoch==b.epoch&&calibration==b.calibration&&provenance==b.provenance;
    }
};
struct Vec {double x=0,y=0,z=0;};
inline Vec Add(Vec a,Vec b) noexcept {return {a.x+b.x,a.y+b.y,a.z+b.z};}
inline Vec Sub(Vec a,Vec b) noexcept {return {a.x-b.x,a.y-b.y,a.z-b.z};}
inline Vec Scale(Vec a,double s) noexcept {return {a.x*s,a.y*s,a.z*s};}
inline double Norm(Vec a) noexcept {return std::hypot(a.x,a.y,a.z);}
inline bool Finite(Vec a) noexcept {return std::isfinite(a.x)&&std::isfinite(a.y)&&std::isfinite(a.z);}
struct Vio {
    Scope scope{};
    uint64_t sequence=0, capturedMs=0;
    Vec delta{}; // previous to current, aligned by the caller
    bool tracking=false, cameraVisible=false, illuminationOk=false, thermalOk=false;
};
struct Anchor {
    Scope scope{};
    uint64_t sequence=0,capturedMs=0;
    Vec position{};
    double confidence=0;
    bool measured=false;
};
struct Preview {
    Vec position{};
    bool anchorUsed=false;
    bool runtimeApplied=false, physicalVerified=false;
};
inline constexpr uint64_t kMaxVioAge=100,kMaxVioGap=100,kMaxAnchorAge=100,kMaxUnanchored=500;
inline constexpr double kMinConfidence=.8,kMaxSpeed=2.5,kMaxDelta=.15,kMaxResidual=.25;
inline constexpr double kMaxUnanchoredTravel=.35,kMaxCorrection=.02,kMaxPosition=6.;

class Filter {
public:
    bool Begin(bool optIn,Scope selected) noexcept {
        *this=Filter{};
        if(!optIn||!selected.Valid())return false;
        scope_=selected;active_=true;return true;
    }
    void Stop() noexcept {*this=Filter{};}
    std::optional<Preview> Update(bool enabled,bool connected,uint64_t now,const Vio& v,
                                  const std::optional<Anchor>& anchor) noexcept {
        if(!enabled||!connected){Stop();return std::nullopt;}
        if(!Clock(now)||!(v.scope==scope_))return Retire();
        if(v.sequence==0||v.capturedMs>now||now-v.capturedMs>=kMaxVioAge||
           !v.tracking||!v.cameraVisible||!v.illuminationOk||!v.thermalOk||!Finite(v.delta))return Retire();
        if(initialized_&&(lastVioSeq_==std::numeric_limits<uint64_t>::max()||v.sequence!=lastVioSeq_+1||
           v.capturedMs<=lastVioMs_||v.capturedMs-lastVioMs_>kMaxVioGap))return Retire();
        if(anchor){
            const auto& a=*anchor;
            if(!(a.scope==scope_)||a.sequence==0||a.capturedMs>now||now-a.capturedMs>=kMaxAnchorAge||
               a.capturedMs!=v.capturedMs|| // adapter must time-align both receipts
               (observedAnchor_&&(a.sequence<=lastObservedAnchorSeq_||a.capturedMs<=lastObservedAnchorMs_))||
               !std::isfinite(a.confidence)||a.confidence<0||a.confidence>1||!Finite(a.position)||Norm(a.position)>kMaxPosition)
                return Retire();
            // Keep receipt high-water even for low confidence, without extending expiry.
            observedAnchor_=true;lastObservedAnchorSeq_=a.sequence;lastObservedAnchorMs_=a.capturedMs;
        }
        const bool good=anchor&&anchor->measured&&anchor->confidence>=kMinConfidence;
        if(!initialized_){
            // A new explicit session needs an absolute seed and a zero-delta baseline.
            if(!good||Norm(v.delta)>1e-9)return Retire();
            position_=anchor->position;lastAnchorMs_=anchor->capturedMs;
            initialized_=true;lastVioSeq_=v.sequence;lastVioMs_=v.capturedMs;
            return Preview{position_,true,false,false};
        }
        const double dt=static_cast<double>(v.capturedMs-lastVioMs_)*.001;
        const double distance=Norm(v.delta);
        if(distance>kMaxDelta||distance>kMaxSpeed*dt||now-lastAnchorMs_>=kMaxUnanchored)return Retire();
        const auto predicted=Add(position_,v.delta);
        if(!Finite(predicted)||Norm(predicted)>kMaxPosition)return Retire();
        travel_+=distance;
        if(travel_>kMaxUnanchoredTravel)return Retire();
        position_=predicted;
        if(good){
            const auto residual=Sub(anchor->position,position_);const double magnitude=Norm(residual);
            if(!std::isfinite(magnitude)||magnitude>kMaxResidual)return Retire();
            if(magnitude>0)position_=Add(position_,Scale(residual,std::min(.2,kMaxCorrection/magnitude)));
            lastAnchorMs_=anchor->capturedMs;travel_=0;
        }
        lastVioSeq_=v.sequence;lastVioMs_=v.capturedMs;
        return Preview{position_,good,false,false};
    }
    std::optional<Preview> Poll(bool enabled,bool connected,uint64_t now,Scope selected) noexcept {
        if(!enabled||!connected){Stop();return std::nullopt;}
        if(!Clock(now)||!(selected==scope_))return Retire();
        if(!initialized_)return std::nullopt;
        if(now-lastVioMs_>=kMaxVioAge||now-lastAnchorMs_>=kMaxUnanchored)return Retire();
        return Preview{position_,false,false,false};
    }
private:
    bool Clock(uint64_t now) noexcept {
        if(!active_||faulted_||(hasNow_&&now<lastNow_))return false;
        hasNow_=true;lastNow_=now;return true;
    }
    std::optional<Preview> Retire() noexcept {faulted_=true;initialized_=false;position_={};return std::nullopt;}
    Scope scope_{};
    bool active_=false,faulted_=false,initialized_=false,hasNow_=false,observedAnchor_=false;
    uint64_t lastNow_=0,lastVioSeq_=0,lastVioMs_=0,lastObservedAnchorSeq_=0,lastObservedAnchorMs_=0,lastAnchorMs_=0;
    Vec position_{};
    double travel_=0;
};
} // namespace vrfusion::hybrid_position_preview
