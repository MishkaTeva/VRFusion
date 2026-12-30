#pragma once

// B7/K7 bounded playback-buffer PI reference. Caller owns all route and clock
// evidence; this is a proposed consume-rate correction, NOT measured drift.
// No PCM processing, timing API, microphone/capture or runtime route changes.
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <limits>
#include <optional>

namespace vraudio::drift_advisor {
enum class Source { Unknown, Synthetic, DeclaredPlaybackReceipt };
struct Scope {
    uint64_t session=0,stream=0,route=0,endpointGeneration=0,formatGeneration=0;
    Source source=Source::Unknown;
    bool Valid()const noexcept{return session&&stream&&route&&endpointGeneration&&formatGeneration&&
        (source==Source::Synthetic||source==Source::DeclaredPlaybackReceipt);}
    bool operator==(const Scope& b)const noexcept{return session==b.session&&stream==b.stream&&route==b.route&&
        endpointGeneration==b.endpointGeneration&&formatGeneration==b.formatGeneration&&source==b.source;}
};
struct Config {uint32_t framesPerSecond=0,targetFrames=0,capacityFrames=0;};
struct Sample {
    Scope scope{};
    uint64_t sequence=0,capturedMs=0;
    uint32_t fillFrames=0;
    bool exactLedger=false,playbackOnly=false,continuity=false,currentOwner=false;
};
struct Advice {
    // Multiplier of nominal input frames consumed per output frame; >1 drains
    // a high-fill buffer. This is not a measured hardware sample-rate error.
    double consumeRatio=1,correctionPpm=0;
    bool runtimeApplied=false,physicalDriftVerified=false;
};
inline constexpr uint64_t kMaxAgeMs=100,kMinStepMs=50,kMaxStepMs=250;
inline constexpr double kMaxPpm=1000,kPpmPerSecond=1000;
class Advisor {
public:
    bool Begin(bool optIn,Scope s,Config c)noexcept{
        *this=Advisor{};
        if(!optIn||!s.Valid()||c.framesPerSecond!=48000||c.targetFrames<960||c.targetFrames>9600||
           c.capacityFrames>48000||c.capacityFrames<2*c.targetFrames)return false;
        scope_=s;config_=c;active_=true;return true;
    }
    void Stop()noexcept{*this=Advisor{};}
    std::optional<Advice> Observe(bool enabled,bool connected,uint64_t now,const Sample& s)noexcept{
        if(!enabled||!connected){Stop();return std::nullopt;}
        if(!Clock(now)||!(s.scope==scope_))return Retire();
        if(s.sequence==0||s.capturedMs>now||now-s.capturedMs>=kMaxAgeMs||!s.exactLedger||
           !s.playbackOnly||!s.continuity||!s.currentOwner||s.fillFrames==0||s.fillFrames>=config_.capacityFrames)
            return Retire();
        // Large queue excursions are a transport/rebuffer problem, not drift.
        const double error=static_cast<double>(s.fillFrames)-static_cast<double>(config_.targetFrames);
        if(std::abs(error)>static_cast<double>(config_.targetFrames)*.5)return Retire();
        if(!seen_){seen_=true;lastSeq_=s.sequence;lastCapture_=s.capturedMs;return std::nullopt;}
        if(lastSeq_==std::numeric_limits<uint64_t>::max()||s.sequence!=lastSeq_+1||s.capturedMs<=lastCapture_)
            return Retire();
        const auto dtMs=s.capturedMs-lastCapture_;
        if(dtMs<kMinStepMs||dtMs>kMaxStepMs)return Retire();
        lastSeq_=s.sequence;lastCapture_=s.capturedMs;
        const double dt=static_cast<double>(dtMs)*.001;
        // Coefficients and bounds are hypotheses for fixed 48 kHz streams.
        // Conditional integration prevents windup at the requested and slew bounds.
        const double kp=4.,ki=.8;
        const double proposedI=std::clamp(integral_+ki*error*dt,-kMaxPpm,kMaxPpm);
        const double slew=kPpmPerSecond*dt;
        const double lo=std::max(-kMaxPpm,ppm_-slew),hi=std::min(kMaxPpm,ppm_+slew);
        const double proposed=kp*error+proposedI;
        if((proposed>=lo&&proposed<=hi)||(proposed>hi&&error<0)||(proposed<lo&&error>0))integral_=proposedI;
        ppm_=std::clamp(kp*error+integral_,lo,hi);
        advice_=Advice{1.+ppm_/1000000.,ppm_,false,false};return advice_;
    }
    std::optional<Advice> Poll(bool enabled,bool connected,uint64_t now,Scope selected)noexcept{
        if(!enabled||!connected){Stop();return std::nullopt;}
        if(!Clock(now)||!(selected==scope_))return Retire();
        if(seen_&&now-lastCapture_>=kMaxStepMs)return Retire();
        return advice_;
    }
private:
    bool Clock(uint64_t now)noexcept{
        if(!active_||faulted_||(hasNow_&&now<lastNow_))return false;
        hasNow_=true;lastNow_=now;return true;
    }
    std::optional<Advice> Retire()noexcept{faulted_=true;advice_.reset();integral_=ppm_=0;return std::nullopt;}
    Scope scope_{};Config config_{};
    bool active_=false,faulted_=false,hasNow_=false,seen_=false;
    uint64_t lastNow_=0,lastSeq_=0,lastCapture_=0;
    double integral_=0,ppm_=0;
    std::optional<Advice> advice_;
};
} // namespace vraudio::drift_advisor
