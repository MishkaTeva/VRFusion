#pragma once

// C3 offline, opt-in horizontal beam evidence. No microphone access or PCM,
// no active sound emission, person identification, HMD/FBT pose, 3D localization,
// device steering or real SDK measurement claims. The caller must establish the
// selected sensor/owner and obtain a real SDK receipt separately.
#include <cmath>
#include <cstdint>
#include <limits>
#include <optional>

namespace vrfusion::beam_azimuth_preview {
enum class Provenance { Unknown, Synthetic, DeclaredSdkReceipt };
struct Scope {
    uint64_t session=0, sensor=0, owner=0, epoch=0, generation=0;
    Provenance provenance=Provenance::Unknown;
    bool Valid() const noexcept {
        return session!=0&&sensor!=0&&owner!=0&&epoch!=0&&generation!=0&&
            (provenance==Provenance::Synthetic||provenance==Provenance::DeclaredSdkReceipt);
    }
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&sensor==b.sensor&&owner==b.owner&&
            epoch==b.epoch&&generation==b.generation&&provenance==b.provenance;
    }
};
// Angle is a supplied horizontal array-local angle in radians. Confidence is
// supplied [0,1] evidence, not our estimate of physical accuracy.
struct Sample {
    Scope scope{};
    uint64_t sequence=0, capturedMs=0;
    double azimuthRad=0, confidence=0;
    bool positiveObservation=false;
};
struct Advisory {
    double azimuthRad=0, sourceConfidence=0;
    uint64_t sequence=0,capturedMs=0;
    bool physicalVerified=false, identifiesSpeaker=false;
};
inline constexpr double kPi=3.14159265358979323846;
inline constexpr double kMaxAzimuth=kPi/2.0; // conservative preview domain
inline constexpr double kEnterConfidence=.75,kHoldConfidence=.55;
inline constexpr double kMaxStepRad=20.0*kPi/180.0;
inline constexpr uint64_t kMaxAgeMs=250,kMaxGapMs=150;
inline constexpr unsigned kMinConsecutive=3;

class Gate {
public:
    bool Begin(bool explicitOptIn, Scope selected) noexcept {
        *this=Gate{};
        if(!explicitOptIn||!selected.Valid())return false;
        scope_=selected; active_=true; return true;
    }
    void Stop() noexcept { *this=Gate{}; }
    std::optional<Advisory> Observe(bool enabled, bool connected, uint64_t nowMs,
                                    const Sample& sample) noexcept {
        if(!enabled||!connected){Stop();return std::nullopt;}
        if(!active_||faulted_)return std::nullopt;
        if(!ObserveClock(nowMs))return std::nullopt;
        if(!(sample.scope==scope_)){Retire();return std::nullopt;}
        if(sample.sequence==0||sample.capturedMs>nowMs||
           (hasSample_&&sample.capturedMs<lastCaptured_)){
            Retire();return std::nullopt;
        }
        if(hasSample_&&sample.sequence<=lastSequence_){ClearEvidence();return std::nullopt;}
        const bool gap=hasSample_&&
            (lastSequence_==std::numeric_limits<uint64_t>::max()||
             sample.sequence!=lastSequence_+1||sample.capturedMs==lastCaptured_||
             sample.capturedMs-lastCaptured_>kMaxGapMs);
        hasSample_=true;lastSequence_=sample.sequence;lastCaptured_=sample.capturedMs;
        if(gap||nowMs-sample.capturedMs>=kMaxAgeMs||!sample.positiveObservation||
           !std::isfinite(sample.azimuthRad)||std::abs(sample.azimuthRad)>kMaxAzimuth||
           !std::isfinite(sample.confidence)||sample.confidence<0||sample.confidence>1){
            ClearEvidence();return std::nullopt;
        }
        const double required=advisory_?kHoldConfidence:kEnterConfidence;
        if(sample.confidence<required){ClearEvidence();return std::nullopt;}
        if(hasDirection_&&std::abs(sample.azimuthRad-lastAzimuth_)>kMaxStepRad){
            ClearEvidence(); // a conflicting direction starts a new evidence window
            if(sample.confidence<kEnterConfidence)return std::nullopt;
        }
        hasDirection_=true;lastAzimuth_=sample.azimuthRad;
        if(consecutive_<kMinConsecutive)++consecutive_;
        if(consecutive_<kMinConsecutive)return std::nullopt;
        advisory_=Advisory{sample.azimuthRad,sample.confidence,sample.sequence,sample.capturedMs,false,false};
        return advisory_;
    }
    std::optional<Advisory> Poll(bool enabled,bool connected,uint64_t nowMs,
                                  Scope selected) noexcept {
        if(!enabled||!connected){Stop();return std::nullopt;}
        if(!active_||faulted_||!ObserveClock(nowMs))return std::nullopt;
        if(!(selected==scope_)){Retire();return std::nullopt;}
        if(advisory_&&(nowMs<advisory_->capturedMs||nowMs-advisory_->capturedMs>=kMaxAgeMs))ClearEvidence();
        return advisory_;
    }
private:
    bool ObserveClock(uint64_t now) noexcept {
        if(hasNow_&&now<lastNow_){Retire();return false;}
        lastNow_=now;hasNow_=true;return true;
    }
    void ClearEvidence() noexcept {consecutive_=0;hasDirection_=false;advisory_.reset();}
    void Retire() noexcept {faulted_=true;ClearEvidence();}
    Scope scope_{};
    bool active_=false,faulted_=false,hasNow_=false,hasSample_=false,hasDirection_=false;
    uint64_t lastNow_=0,lastSequence_=0,lastCaptured_=0;
    unsigned consecutive_=0;
    double lastAzimuth_=0;
    std::optional<Advisory> advisory_;
};
} // namespace vrfusion::beam_azimuth_preview
