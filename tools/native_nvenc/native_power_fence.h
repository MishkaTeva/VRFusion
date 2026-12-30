#pragma once
#include <cstdint>
#include <stdexcept>
#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#endif

namespace vrfusion_native {
// Windows biased uptime includes sleep/hibernate; unbiased interrupt time
// excludes it. Bracket the unbiased read with biased reads, rather than
// comparing two sequential point samples as if atomic. All fields are ms.
struct NativePowerSample { uint64_t before{},unbiased{},after{}; bool available=false; };
enum class NativePowerObservation { Stable, SleepBiasIncreased, ClockRegressed, Unavailable };
class NativePowerFence {
    bool initialized_=false, retired_=false;
    uint64_t baselineHigh_{},lastAfter_{},lastUnbiased_{};
    NativePowerObservation terminal_=NativePowerObservation::Stable;
public:
    // These are conservative software bounds, not a physical suspend timestamp.
    static constexpr uint64_t kMaxBracketMs=50,kQuantizationAllowanceMs=32,kSleepBiasThresholdMs=250;
    NativePowerObservation Observe(const NativePowerSample& s) noexcept {
        if(retired_)return terminal_;
        if(!s.available||s.after<s.before||s.after-s.before>kMaxBracketMs)
            return NativePowerObservation::Unavailable;
        if(s.unbiased>s.after&&s.unbiased-s.after>kQuantizationAllowanceMs)
            return NativePowerObservation::Unavailable;
        const uint64_t lower=s.before>s.unbiased?s.before-s.unbiased:0;
        const uint64_t upper=s.after>s.unbiased?s.after-s.unbiased:0;
        if(!initialized_){
            initialized_=true;baselineHigh_=upper;lastAfter_=s.after;lastUnbiased_=s.unbiased;
            return NativePowerObservation::Stable;
        }
        if(s.before<lastAfter_||s.unbiased<lastUnbiased_){
            retired_=true;terminal_=NativePowerObservation::ClockRegressed;return terminal_;
        }
        lastAfter_=s.after;lastUnbiased_=s.unbiased;
        // Keep the original baseline: multiple small power gaps cannot be
        // erased by updating the reference on every observation.
        if(lower>baselineHigh_&&lower-baselineHigh_>kSleepBiasThresholdMs){
            retired_=true;terminal_=NativePowerObservation::SleepBiasIncreased;return terminal_;
        }
        return NativePowerObservation::Stable;
    }
};
inline constexpr const char* NativePowerMarker(NativePowerObservation observation) noexcept {
    return observation==NativePowerObservation::SleepBiasIncreased
        ?"GPU_NATIVE_POWER_FENCE_V1 SLEEP_BIAS END_POWER"
        :"GPU_NATIVE_POWER_FENCE_V1 CLOCK_UNKNOWN END_POWER";
}
inline constexpr const char* NativePowerText(NativePowerObservation observation) noexcept {
    return observation==NativePowerObservation::SleepBiasIncreased
        ?"native Windows sleep bias increased"
        :"native Windows power-clock evidence unavailable or regressed";
}
class NativePowerFenceError final:public std::runtime_error {
public:
    const NativePowerObservation observation;
    explicit NativePowerFenceError(NativePowerObservation value):std::runtime_error(NativePowerText(value)),observation(value){}
};
#ifdef _WIN32
// No device, timer resolution, power setting
// or wake operation is requested. QueryUnbiasedInterruptTime is a read only.
inline NativePowerSample ReadNativePowerSample() noexcept {
    const auto before=GetTickCount64();
    ULONGLONG awake=0;
    const bool ok=QueryUnbiasedInterruptTime(&awake)!=FALSE;
    const auto after=GetTickCount64();
    return {before,awake/10000u,after,ok};
}
inline NativePowerObservation CheckNativePowerFence(NativePowerFence& fence) noexcept {
    for(unsigned attempt=0;attempt<3;++attempt){
        const auto result=fence.Observe(ReadNativePowerSample());
        if(result!=NativePowerObservation::Unavailable)return result;
    }
    return NativePowerObservation::Unavailable;
}
#endif
}
