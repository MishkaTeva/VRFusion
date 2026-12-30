#pragma once

// B7/K7 offline stereo PCM reference. 32-tap Blackman-windowed sinc with
// explicit 15-frame history and 16-frame lookahead (no extrapolation).
// Not a real-time throughput/quality claim; not connected to playback or mic.
// The caller must pass non-overlapping input/output buffers, retain all input
// frames after consumedFrames, and append only continuous source frames.
#include "audio_drift_advisor.h"
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>

namespace vraudio::fractional_playback {
struct Result {size_t consumedFrames=0,producedFrames=0;bool accepted=false;};
class Resampler {
public:
    static constexpr size_t kHistory=15,kLookahead=16,kTaps=kHistory+kLookahead+1,kMaxFrames=65536;
    static constexpr uint64_t kOne=uint64_t{1}<<32;
    bool Begin(bool optIn,drift_advisor::Scope scope)noexcept{
        *this=Resampler{};
        if(!optIn||!scope.Valid())return false;
        selected_=scope;active_=true;phase_=kHistory*kOne;return true;
    }
    void Stop()noexcept{*this=Resampler{};}
    Result Process(bool enabled,bool connected,bool currentOwner,bool continuous,drift_advisor::Scope scope,
                   const std::optional<drift_advisor::Advice>& advice,const int16_t* input,size_t frames,
                   int16_t* output,size_t capacity)noexcept{
        if(!enabled||!connected){Stop();return {};}
        if(!active_||!currentOwner||!continuous||!(scope==selected_)||!advice||
           advice->runtimeApplied||advice->physicalDriftVerified||!std::isfinite(advice->correctionPpm)||
           std::abs(advice->correctionPpm)>drift_advisor::kMaxPpm||!std::isfinite(advice->consumeRatio)||
           std::abs(advice->consumeRatio-(1.+advice->correctionPpm/1000000.))>1e-12||
           frames>kMaxFrames||capacity>kMaxFrames||(frames&&!input)||(capacity&&!output)||
           (input&&output&&input==output)){Stop();return {};}
        const auto step=static_cast<uint64_t>(std::llround(advice->consumeRatio*static_cast<double>(kOne)));
        Result r{0,0,true};
        while(r.producedFrames<capacity){
            const auto center=static_cast<size_t>(phase_>>32);
            if(center<kHistory||center>=frames||frames-center<=kLookahead)break;
            const double fraction=static_cast<double>(phase_&(kOne-1))/static_cast<double>(kOne);
            double sum[2]={},norm=0;
            for(size_t j=0;j<kTaps;++j){
                // Symmetric support centred at the requested fractional point.
                const double x=static_cast<double>(j)-static_cast<double>(kHistory)-fraction;
                const double w=Weight(x);
                const size_t index=center-kHistory+j;
                sum[0]+=w*input[2*index];sum[1]+=w*input[2*index+1];norm+=w;
            }
            // Fixed finite bounded domain; guard a hypothetical arithmetic fault.
            if(!std::isfinite(norm)||std::abs(norm)<1e-9){Stop();return {};}
            output[2*r.producedFrames]=Quantize(sum[0]/norm);
            output[2*r.producedFrames+1]=Quantize(sum[1]/norm);
            ++r.producedFrames;phase_+=step;
        }
        // Retain full left history even when stopping because output is full.
        const auto center=static_cast<size_t>(phase_>>32);
        if(center>=kHistory){r.consumedFrames=center-kHistory;phase_-=r.consumedFrames*kOne;}
        return r;
    }
private:
    static double Weight(double x)noexcept{
        constexpr double pi=3.14159265358979323846,cutoff=.94, radius=16.;
        if(std::abs(x)>=radius)return 0;
        const double z=pi*cutoff*x;
        const double sinc=std::abs(z)<1e-12?1.:std::sin(z)/z;
        const double window=.42+.5*std::cos(pi*x/radius)+.08*std::cos(2*pi*x/radius);
        return cutoff*sinc*window;
    }
    static int16_t Quantize(double x)noexcept{
        if(x>=32767.)return 32767;
        if(x<=-32768.)return -32768;
        return static_cast<int16_t>(std::lround(x));
    }
    drift_advisor::Scope selected_{};
    uint64_t phase_=0;
    bool active_=false;
};
} // namespace vraudio::fractional_playback
