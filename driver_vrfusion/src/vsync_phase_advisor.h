#pragma once

// C1 offline advisor for software VSync callback timing only. No driver,
// compositor, renderer, encoder or display state is read or changed here.
// Caller must authenticate the selected session and clock domains, supply
// actual callback timestamps (not arrivals/predicted scanout), and construct
// a new advisor for every route, generation, clock discontinuity or rate
// change. An offset receipt is external evidence, not a clock measurement
// performed by this class. Never interpret the report as photon timing.
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <optional>

namespace vrfusion::vsync_phase {
struct PcNs { int64_t value=0; };
struct SourceNs { int64_t value=0; };
struct Scope {
    uint64_t session=0, generation=0, pcClock=0, sourceClock=0;
    bool Valid() const noexcept {
        return session!=0 && generation!=0 && pcClock!=0 && sourceClock!=0;
    }
    bool operator==(const Scope& b) const noexcept {
        return session==b.session && generation==b.generation &&
            pcClock==b.pcClock && sourceClock==b.sourceClock;
    }
};
// Offset-only affine translation at anchors. maxDriftPpm bounds the possible
// divergence after the anchor; uncertaintyNs is a caller-provided worst-case
// anchor error, not a statistical confidence. No extrapolation before anchor.
struct ClockReceipt {
    Scope scope{};
    SourceNs sourceAnchor{};
    PcNs pcAnchor{}, issued{}, expires{};
    double uncertaintyNs=0, maxDriftPpm=0;
};
struct Callback {
    Scope scope{};
    uint64_t sequence=0;
    SourceNs timestamp{};
    PcNs received{};
};
struct VirtualTick {
    Scope scope{};
    PcNs timestamp{}; // actual PC software virtual VSync grid anchor
};
struct Report {
    double periodNs=0, estimatedHz=0;
    // Signed nearest phone callback minus virtual PC tick. Negative = phone
    // earlier, positive = phone later. Ambiguous half-period wrap => no report.
    double phaseNs=0, uncertaintyNs=0, maxResidualNs=0, modelDriftPpm=0;
};
class Advisor {
public:
    static constexpr std::size_t kWindow=8;
    static constexpr double kMinHz=1.0, kMaxHz=1000.0;
    static constexpr double kMaxRateErrorPpm=5000.0;
    static constexpr int64_t kMaxReceiptLifetimeNs=30000000000LL;
    static constexpr double kMaxReceiptErrorNs=1000000.0;
    static constexpr double kMaxReceiptDriftPpm=1000.0;

    // Explicit opt-in; disabled is inert. Immutable rate/scope/receipt, so
    // changing any of them requires an externally authorized new lifecycle.
    Advisor(bool enabled, Scope scope, double nominalHz,
            std::optional<ClockReceipt> receipt=std::nullopt) noexcept
        :scope_(scope), receipt_(receipt) {
        if(!enabled)return;
        if(!scope.Valid() || !Finite(nominalHz) ||
           nominalHz<kMinHz || nominalHz>kMaxHz)return;
        nominalPeriod_=1.0e9/nominalHz;
        if(scope.pcClock==scope.sourceClock){
            if(receipt_)return; // reject conflicting evidence
        }else if(!receipt_ || !ValidReceipt(*receipt_))return;
        enabled_=true;
    }

    bool Observe(const Callback& s) noexcept {
        if(!enabled_ || fault_)return false;
        if(!(s.scope==scope_) || s.sequence==0 ||
           s.timestamp.value<0 || !Advance(s.received))return Fail();
        int64_t mapped=0;
        double uncertainty=0;
        if(!Map(s.timestamp,s.received,mapped,uncertainty))return Fail();
        // Stale/batched arrivals cannot silently become phase evidence.
        if(static_cast<double>(s.received.value-mapped)+uncertainty>
           2.0*nominalPeriod_)return Fail();
        if(count_!=0){
            const auto& prev=window_[count_-1];
            if(prev.sequence==std::numeric_limits<uint64_t>::max() ||
               s.sequence!=prev.sequence+1 || mapped<=prev.mapped)return Fail();
            const double interval=static_cast<double>(mapped-prev.mapped);
            // Bound individual step/jitter before fitting the full window.
            if(std::abs(interval-nominalPeriod_)>
               nominalPeriod_*kMaxRateErrorPpm/1.0e6+2.0*JitterBudget())
                return Fail();
        }
        if(count_==kWindow){
            for(std::size_t i=1;i<kWindow;++i)window_[i-1]=window_[i];
            --count_;
        }
        window_[count_++]={s.sequence,mapped,uncertainty};
        if(count_==kWindow && !Fit())return Fail();
        return true;
    }

    std::optional<Report> Estimate(PcNs now, const VirtualTick& tick) noexcept {
        if(!enabled_ || fault_)return std::nullopt;
        if(!Advance(now)){Fail();return std::nullopt;}
        if(!(tick.scope==scope_) || tick.timestamp.value<0 ||
           tick.timestamp.value>now.value || count_!=kWindow)return std::nullopt;
        const auto& last=window_[kWindow-1];
        const double age=static_cast<double>(now.value-last.mapped);
        const double delta=static_cast<double>(tick.timestamp.value-last.mapped);
        const double err=ClockError(now);
        // No extrapolation beyond two periods, including absolute clock error.
        if(!Finite(err) || err>JitterBudget() || age+err>2.0*period_ ||
           std::abs(delta)+err>2.0*period_)return std::nullopt;
        // Conservative model envelope: observed max residual + external clock
        // bound, endpoint-fit slope error, and allowed nominal wander over the
        // extrapolation horizon. Not a prediction of actual future jitter.
        const double slopeError=2.0*maxSampleError_/
            static_cast<double>(kWindow-1);
        const double distanceInPeriods=std::abs(delta)/period_+0.5;
        // Future software intervals in the allowed nominal range may move
        // from one edge of that range to the other, not merely from nominal.
        const double nominalTolerance=nominalPeriod_*kMaxRateErrorPpm/1.0e6;
        const double wander=std::abs(period_-nominalPeriod_)+nominalTolerance;
        const double bound=residual_+err+maxSampleError_+
            distanceInPeriods*(slopeError+wander);
        if(!Finite(bound) || bound>=period_/8.0)return std::nullopt;
        const double phase=-std::remainder(delta,period_);
        // A shorter allowed interval can move the nearest-event boundary.
        if(std::abs(phase)+bound>=(nominalPeriod_-nominalTolerance)/2.0)
            return std::nullopt;
        return Report{period_,1.0e9/period_,phase,bound,residual_,
                     (period_/nominalPeriod_-1.0)*1.0e6};
    }

private:
    struct Point { uint64_t sequence=0; int64_t mapped=0; double error=0; };
    static bool Finite(double x) noexcept {return std::isfinite(x);}
    double JitterBudget() const noexcept {
        const double fraction=nominalPeriod_/20.0;
        return fraction<250000.0?fraction:250000.0;
    }
    bool ValidReceipt(const ClockReceipt& r) const noexcept {
        return r.scope==scope_ && r.sourceAnchor.value>=0 &&
            r.pcAnchor.value>=0 && r.issued.value>=r.pcAnchor.value &&
            r.expires.value>r.issued.value &&
            r.expires.value-r.issued.value<=kMaxReceiptLifetimeNs &&
            Finite(r.uncertaintyNs) && r.uncertaintyNs>=0 &&
            r.uncertaintyNs<=kMaxReceiptErrorNs &&
            Finite(r.maxDriftPpm) && r.maxDriftPpm>=0 &&
            r.maxDriftPpm<=kMaxReceiptDriftPpm;
    }
    double ClockError(PcNs at) const noexcept {
        if(!receipt_)return 0;
        const auto& r=*receipt_;
        if(at.value<r.issued.value || at.value>=r.expires.value)
            return std::numeric_limits<double>::infinity();
        return r.uncertaintyNs+
            static_cast<double>(at.value-r.pcAnchor.value)*r.maxDriftPpm/1.0e6;
    }
    bool Map(SourceNs source,PcNs received,int64_t& mapped,
             double& uncertainty) const noexcept {
        if(receipt_){
            const auto& r=*receipt_;
            if(source.value<r.sourceAnchor.value)return false;
            const int64_t elapsed=source.value-r.sourceAnchor.value;
            if(elapsed>std::numeric_limits<int64_t>::max()-r.pcAnchor.value)
                return false;
            mapped=r.pcAnchor.value+elapsed;
        }else mapped=source.value;
        uncertainty=ClockError(received);
        return mapped<=received.value && Finite(uncertainty) &&
            uncertainty<=kMaxReceiptErrorNs &&
            uncertainty<=JitterBudget();
    }
    bool Advance(PcNs now) noexcept {
        if(now.value<0 || (hasNow_ && now.value<lastNow_))return false;
        hasNow_=true;lastNow_=now.value;return true;
    }
    bool Fail() noexcept {fault_=true;count_=0;return false;}
    bool Fit() noexcept {
        const int64_t from=window_[0].mapped;
        period_=static_cast<double>(window_[kWindow-1].mapped-from)/
            static_cast<double>(kWindow-1);
        if(!Finite(period_) || period_<=0 ||
           std::abs(period_/nominalPeriod_-1.0)>
             kMaxRateErrorPpm/1.0e6)return false;
        residual_=0;maxSampleError_=0;
        for(std::size_t i=0;i<kWindow;++i){
            const double err=std::abs(static_cast<double>(window_[i].mapped-from)-
                static_cast<double>(i)*period_);
            if(err>residual_)residual_=err;
            if(window_[i].error>maxSampleError_)maxSampleError_=window_[i].error;
        }
        return residual_<=JitterBudget();
    }
    Scope scope_{};
    std::optional<ClockReceipt> receipt_;
    std::array<Point,kWindow> window_{};
    std::size_t count_=0;
    bool enabled_=false,fault_=false,hasNow_=false;
    int64_t lastNow_=0;
    double nominalPeriod_=0,period_=0,residual_=0,maxSampleError_=0;
};
} // namespace vrfusion::vsync_phase
