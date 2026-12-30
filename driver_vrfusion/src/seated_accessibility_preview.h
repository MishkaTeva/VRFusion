#pragma once
#include "seated_accessibility.h"
#include <cstdint>
#include <optional>

namespace vrfusion {
// E2 session-local advisory preview. No live input, pose, floor, radar,
// chaperone or settings access. An external caller must establish the owner
// and route; these are synthetic opaque nonzero lifetimes, not hardware IDs.
struct SeatedPreviewScope {
    uint64_t ownerEpoch=0, routeEpoch=0, ticket=0;
    bool Valid() const noexcept { return ownerEpoch&&routeEpoch&&ticket; }
    bool operator==(const SeatedPreviewScope& o) const noexcept {
        return ownerEpoch==o.ownerEpoch&&routeEpoch==o.routeEpoch&&ticket==o.ticket;
    }
};
struct SeatedPreviewSample {
    SeatedPreviewScope scope{};
    uint64_t sequence=0, capturedAtMs=0, receivedAtMs=0;
    bool connected=false, optIn=false, axesKnown=false;
    double heightAxis=0, leanAxis=0;
};
enum class SeatedPreviewState { Rejected, AwaitNeutral, Preview, Revoked };
struct SeatedPreviewResult {
    SeatedPreviewState state=SeatedPreviewState::Rejected;
    // Only a current armed preview returns a value; no stale cached offset.
    std::optional<SeatedAccessOffset> offset;
};

class SeatedAccessibilityPreview {
public:
    // A strict limit on both sample and receipt gaps, including first input.
    SeatedAccessibilityPreview()=default;
    SeatedAccessibilityPreview(const SeatedAccessibilityPreview&)=delete;
    SeatedAccessibilityPreview& operator=(const SeatedAccessibilityPreview&)=delete;
    static constexpr uint64_t kFreshMs=100;
    static constexpr double kNeutralAxis=0.08;

    SeatedPreviewResult Begin(const SeatedPreviewScope& scope,bool explicitOptIn,uint64_t nowMs) noexcept {
        // Monotonic tickets are reserved once per gate, across route/owner ABA.
        // Old/foreign tickets cannot disturb a newer owner or advance its clock.
        if(!scope.Valid()||scope.ticket<=highestTicket_)return {};
        highestTicket_=scope.ticket;
        Retire();
        if(!Clock(nowMs)||!explicitOptIn)return {SeatedPreviewState::Revoked,{}};
        scope_=scope; notBefore_=lastReceived_=nowMs;
        return Waiting();
    }

    SeatedPreviewResult Sample(const SeatedPreviewSample& in) noexcept {
        if(!Match(in.scope))return {};
        if(!Current(in.receivedAtMs)||!in.connected||!in.optIn||!in.axesKnown||
           !Axis(in.heightAxis)||!Axis(in.leanAxis)||!in.sequence||
           in.sequence<=lastSequence_||in.capturedAtMs<notBefore_||
           in.capturedAtMs>in.receivedAtMs||in.receivedAtMs-in.capturedAtMs>=kFreshMs||
           (haveSample_&&(in.capturedAtMs<=lastCaptured_||
               in.capturedAtMs-lastCaptured_>=kFreshMs||in.receivedAtMs<=lastReceived_)))return Fail();
        haveSample_=true;lastSequence_=in.sequence;lastCaptured_=in.capturedAtMs;lastReceived_=in.receivedAtMs;
        if(!armed_) {
            // Held controls on start/reset never seed motion. A fresh exact
            // neutral sample primes the original integrator before movement.
            if(std::fabs(in.heightAxis)>=kNeutralAxis||std::fabs(in.leanAxis)>=kNeutralAxis)return Waiting();
            armed_=true;
        }
        const auto offset=core_.Update({true,false,in.capturedAtMs,in.heightAxis,in.leanAxis});
        return {SeatedPreviewState::Preview,offset};
    }

    SeatedPreviewResult Poll(const SeatedPreviewScope& scope,uint64_t nowMs,bool connected,bool optIn) noexcept {
        if(!Match(scope))return {};
        if(!Current(nowMs)||!connected||!optIn)return Fail();
        if(!armed_)return Waiting();
        return {SeatedPreviewState::Preview,core_.Current()};
    }

    SeatedPreviewResult ResetNeutral(const SeatedPreviewScope& scope,uint64_t nowMs,bool connected,bool optIn) noexcept {
        if(!Match(scope))return {};
        if(!Current(nowMs)||!connected||!optIn)return Fail();
        // Keep sequence/capture watermarks: reset must not replay old samples.
        core_.Reset();armed_=false;notBefore_=nowMs;lastReceived_=nowMs;
        return Waiting();
    }

    SeatedPreviewResult Revoke(const SeatedPreviewScope& scope) noexcept {
        if(!Match(scope))return {};
        return Fail();
    }

private:
    SeatedAccessibility core_;
    std::optional<SeatedPreviewScope> scope_;
    uint64_t highestTicket_=0, highClock_=0, notBefore_=0, lastSequence_=0,
             lastCaptured_=0,lastReceived_=0;
    bool haveSample_=false,armed_=false;

    static bool Axis(double axis) noexcept {
        return std::isfinite(axis)&&axis>=-1.0&&axis<=1.0;
    }
    static SeatedPreviewResult Waiting() noexcept { return {SeatedPreviewState::AwaitNeutral,{}}; }
    bool Clock(uint64_t now) noexcept {
        if(!now||now<highClock_)return false;
        highClock_=now;return true;
    }
    bool Match(const SeatedPreviewScope& candidate) noexcept {
        if(!scope_||candidate.ticket!=scope_->ticket)return false;
        // A contradictory route/owner with the current exact ticket cannot
        // supply authority. Retire rather than retaining stale offsets.
        if(!(*scope_==candidate)){Retire();return false;}
        return true;
    }
    bool Current(uint64_t now) noexcept {
        return Clock(now)&&now>=lastReceived_&&now-lastReceived_<kFreshMs&&
            (!haveSample_||(now>=lastCaptured_&&now-lastCaptured_<kFreshMs));
    }
    void Retire() noexcept {
        scope_.reset();core_.Reset();armed_=false;haveSample_=false;
        notBefore_=lastSequence_=lastCaptured_=lastReceived_=0;
        // Never reset highestTicket_ or highClock_ on retirement.
    }
    SeatedPreviewResult Fail() noexcept { Retire();return {SeatedPreviewState::Revoked,{}}; }
};
} // namespace vrfusion
