#pragma once

// T5 offline local flat-window preview; never apply to HMD/world/FBT pose,
// predicted tracking, physical horizon, optics, or live renderer. The caller
// must establish provenance and operator authorization independently.
// Thresholds are hypotheses for synthetic tests, not comfort/safety proofs.
#include "coordinate_frames.h"
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <optional>
#include <limits>

namespace vrfusion::reading_lock_preview {
struct FlatWindow {};
struct FlatReference {};
using Orientation=coordinates::TaggedQuat<FlatReference,FlatWindow>;
using Correction=coordinates::TaggedQuat<FlatWindow,FlatWindow>;
enum class Provenance { Unknown, Synthetic, OperatorDeclaredFlat };
struct Scope {
    uint64_t session=0,owner=0,route=0,generation=0,window=0;
    Provenance provenance=Provenance::Unknown;
    bool Valid() const noexcept {
        return session!=0&&owner!=0&&route!=0&&generation!=0&&window!=0&&
            (provenance==Provenance::Synthetic||
             provenance==Provenance::OperatorDeclaredFlat);
    }
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&owner==b.owner&&route==b.route&&
            generation==b.generation&&window==b.window&&provenance==b.provenance;
    }
};
struct Input {
    Scope scope{};
    uint64_t sequence=0,observedUs=0; // same monotonic clock as caller nowUs
    bool localOptIn=false,visibleFlatWindow=false,connected=false,trackingValid=false;
    std::optional<Orientation> orientation;
    double declaredSpeedRadS=0;
};
struct Decision {
    // null correction is exact identity/bypass; do not normalize or replace
    // raw orientation when absent. Composition (if ever rendered) is
    // raw.Compose(localCorrection), not correction in OpenVR/world space.
    std::optional<Correction> localCorrection;
    double rawBlend=1.0; // instantaneous weighting, not a measured gain/latency
};
// Render-time observation of the exact raw flat-window sample. This is
// separate from Update because an owner, window or route can be retired
// before the renderer receives another motion sample.
struct Presentation {
    Scope scope{};
    uint64_t sequence=0,observedUs=0;
    bool localOptIn=false,visibleFlatWindow=false,connected=false,trackingValid=false;
};
class Preview {
public:
    static constexpr double kPi=3.14159265358979323846;
    static constexpr double kMaxCorrectionRad=0.35*kPi/180.0;
    static constexpr double kAngleFadeStartRad=0.25*kPi/180.0;
    static constexpr double kQuietSpeedRadS=0.06;
    static constexpr double kDeliberateSpeedRadS=0.15;
    static constexpr double kCutoffHz=1.5;
    static constexpr uint64_t kMaxAgeUs=100000;
    static constexpr uint64_t kMaxGapUs=50000;
    static constexpr uint64_t kQuietDwellUs=100000;
    static constexpr uint64_t kQuietRampUs=150000;

    Preview(bool enabled,Scope scope) noexcept:scope_(scope),enabled_(enabled&&scope.Valid()) {}
    Preview(const Preview&)=delete;
    Preview& operator=(const Preview&)=delete;
    Decision Update(const Input& in,uint64_t nowUs) noexcept {
        if(!enabled_||fault_)return {};
        if(!Advance(nowUs)||!(in.scope==scope_)||!in.localOptIn||
           !in.visibleFlatWindow||!in.connected||!in.trackingValid||
           !in.orientation||!Unit(*in.orientation)||
           !std::isfinite(in.declaredSpeedRadS)||in.declaredSpeedRadS<0||
           in.sequence==0||in.observedUs>nowUs||
           nowUs-in.observedUs>=kMaxAgeUs)return Fault();
        const auto raw=*in.orientation;
        if(!lastRaw_){
            StartQuiet(raw,in.observedUs);
            lastRaw_=raw;lastObserved_=in.observedUs;sequence_=in.sequence;
            return {};
        }
        // No recovery across sample gaps, replay, stale held output, or
        // rollback; external authorization creates a new generation.
        if(sequence_==UINT64_MAX||in.sequence!=sequence_+1||
           in.observedUs<=lastObserved_||in.observedUs-lastObserved_>kMaxGapUs||
           nowUs-lastObserved_>=kMaxAgeUs)return Fault();
        const double dt=static_cast<double>(in.observedUs-lastObserved_)/1.0e6;
        const double step=Angle(*lastRaw_,raw);
        const double speed=std::max(step/dt,in.declaredSpeedRadS);
        // Excursion relative to the low-pass local orientation, not a
        // frozen world/pose anchor. A sinusoid's starting phase must not
        // become an artificial permanent reference.
        const double excursion=Angle(*filtered_,raw);
        lastRaw_=raw;lastObserved_=in.observedUs;sequence_=in.sequence;
        if(!std::isfinite(speed)||!std::isfinite(excursion)||
           speed>=kDeliberateSpeedRadS||excursion>=kMaxCorrectionRad){
            // Exact pass-through on deliberate step/turn, discard filter
            // momentum rather than following old orientation after the turn.
            StartQuiet(raw,in.observedUs);
            return {};
        }
        const double alpha=-std::expm1(-2.0*kPi*kCutoffHz*dt);
        filtered_=Blend(*filtered_,raw,alpha);
        if(!filtered_)return Fault();
        const double error=Angle(raw,*filtered_);
        if(!std::isfinite(error)||error>=kMaxCorrectionRad){
            StartQuiet(raw,in.observedUs);return {};
        }
        const uint64_t elapsed=in.observedUs-quietSince_;
        const double ramp=elapsed<=kQuietDwellUs?0.0:
            Smooth(static_cast<double>(elapsed-kQuietDwellUs)/
                   static_cast<double>(kQuietRampUs));
        const double speedBlend=Smooth((speed-kQuietSpeedRadS)/
                                       (kDeliberateSpeedRadS-kQuietSpeedRadS));
        const double angleBlend=Smooth((excursion-kAngleFadeStartRad)/
                                       (kMaxCorrectionRad-kAngleFadeStartRad));
        // Continuous weight at both thresholds. Since this is only a local
        // preview, even the maximum attenuation cannot change published pose.
        const double attenuation=(1.0-speedBlend)*(1.0-angleBlend)*ramp;
        if(attenuation<=0||error<1e-12){decision_={};return decision_;}
        const auto corrected=Blend(raw,*filtered_,attenuation);
        if(!corrected)return Fault();
        const auto correction=raw.Inverse().Compose(*corrected);
        if(!correction||!Unit(*correction)||
           RotationAngle(*correction)>kMaxCorrectionRad)return Fault();
        decision_={correction,1.0-attenuation};
        return decision_;
    }
    // Never present a cached correction against another raw frame, owner,
    // location or expired/lost window. Closing before the next motion sample
    // retires this preview, not merely the last Update's value.
    Decision Poll(const Presentation& current,uint64_t nowUs) noexcept {
        if(!enabled_||fault_)return {};
        if(!Advance(nowUs)||!(current.scope==scope_)||!current.localOptIn||
           !current.visibleFlatWindow||!current.connected||!current.trackingValid)return Fault();
        if(!lastRaw_)return {};
        if(current.sequence!=sequence_||current.observedUs!=lastObserved_||
           nowUs<lastObserved_||nowUs-lastObserved_>=kMaxAgeUs)return Fault();
        return decision_;
    }

private:
    template<class Q> static bool Unit(const Q& q) noexcept {
        const double norm=std::hypot(std::hypot(q.w(),q.x()),std::hypot(q.y(),q.z()));
        return std::isfinite(norm)&&std::abs(norm-1.0)<=1e-9;
    }
    template<class Q> static double RotationAngle(const Q& q) noexcept {
        return 2.0*std::atan2(std::hypot(q.x(),q.y(),q.z()),std::abs(q.w()));
    }
    static double Angle(Orientation a,Orientation b) noexcept {
        const auto delta=a.Inverse().Compose(b);
        return delta?RotationAngle(*delta):std::numeric_limits<double>::infinity();
    }
    // Shortest-arc normalized interpolation. All filtered deltas are limited
    // to tiny rotations; sign equivalence q/-q is explicitly preserved.
    static std::optional<Orientation> Blend(Orientation a,Orientation b,double t) noexcept {
        if(t<=0)return a;
        if(t>=1)return b;
        const double dot=a.w()*b.w()+a.x()*b.x()+a.y()*b.y()+a.z()*b.z();
        const double sign=dot<0?-1.0:1.0;
        const double u=1.0-t,v=t*sign;
        return Orientation::FromComponents(u*a.w()+v*b.w(),u*a.x()+v*b.x(),
                                            u*a.y()+v*b.y(),u*a.z()+v*b.z());
    }
    static double Smooth(double x) noexcept {
        const double c=std::clamp(x,0.0,1.0);
        return c*c*(3.0-2.0*c);
    }
    bool Advance(uint64_t now) noexcept {
        if(hasNow_&&now<lastNow_)return false;
        hasNow_=true;lastNow_=now;return true;
    }
    void StartQuiet(Orientation raw,uint64_t at) noexcept {
        filtered_=raw;quietSince_=at;decision_={};
    }
    Decision Fault() noexcept {
        fault_=true;lastRaw_.reset();filtered_.reset();decision_={};return {};
    }
    Scope scope_{};
    bool enabled_=false,fault_=false,hasNow_=false;
    uint64_t lastNow_=0,lastObserved_=0,sequence_=0,quietSince_=0;
    std::optional<Orientation> lastRaw_,filtered_;
    Decision decision_{};
};
} // namespace vrfusion::reading_lock_preview
