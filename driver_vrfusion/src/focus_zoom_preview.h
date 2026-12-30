#pragma once

// R4 offline, synthetic geometry preview. This is NOT a renderer, lens model,
// optical calibration, SteamVR action binding, or readability/comfort claim.
// Coordinates are continuous pixel-edge coordinates in ONE eye (origin top
// left, first texel center 0.5). A zoom maps output points to source points
// around that eye's own optical center, NOT around the SBS frame center.
// Caller must authenticate all scope and local button evidence; no live use.
#include "reading_aid_policy.h"
#include <cstdint>
#include <cmath>

namespace vrfusion::focus_zoom_preview {
enum class Eye { Left, Right };
enum class Color { Unknown, Sdr, Hdr10, Hlg, Hdr10Plus, DolbyVision };
template<Eye E> struct Point { double x=0,y=0; };
template<Eye E> struct Rect { double x0=0,y0=0,x1=0,y1=0; };
struct Geometry {
    uint32_t eyeWidth=0,eyeHeight=0; // SBS full width exactly 2*eyeWidth
    Point<Eye::Left> left{};
    Point<Eye::Right> right{};
};
struct Scope {
    uint64_t session=0,route=0,generation=0;
    bool Valid() const noexcept {return session!=0&&route!=0&&generation!=0;}
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&route==b.route&&generation==b.generation;
    }
};
struct Input {
    Scope scope{};
    uint64_t sequence=0,observedMs=0,holdTicket=0;
    uint32_t sbsWidth=0,height=0;
    bool localOptIn=false,stillPreview=false,connected=false,trackingValid=false;
    bool held=false; // valid released sample MUST carry holdTicket=0
    Color color=Color::Unknown;
    double headAngularSpeedRadS=0;
};
struct Decision {
    // Geometry describes the immutable preview hypothesis, not proof of the
    // current input. An inactive decision is identity/bypass, never crop work.
    // Invalid configured dimensions are unknown. Do not treat zero-sized
    // rectangles as an instruction to crop pixels.
    bool geometryKnown=false,active=false;
    double zoom=1.0;
    Rect<Eye::Left> left{};
    Rect<Eye::Right> right{};
};
class Preview {
public:
    static constexpr uint32_t kMaxEyeSide=8192;
    static constexpr uint64_t kMaxSampleAgeMs=250;
    // Explicit construction only. Inputs are scoped to this immutable
    // geometry and opt-in hypothesis; new route/rate/optics requires a new
    // externally authorized lifecycle, never implicit transfer of a hold.
    Preview(bool enabled,Scope scope,Geometry geometry,double requestedZoom) noexcept
        :scope_(scope),geometry_(geometry),zoom_(requestedZoom) {
        const double w=static_cast<double>(geometry.eyeWidth);
        const double h=static_cast<double>(geometry.eyeHeight);
        const bool dimensions=geometry.eyeWidth!=0&&geometry.eyeHeight!=0&&
            geometry.eyeWidth<=kMaxEyeSide&&geometry.eyeHeight<=kMaxEyeSide;
        if(dimensions)off_={true,false,1.0,{0,0,w,h},{0,0,w,h}};
        enabled_=enabled&&scope.Valid()&&dimensions&&
            CenterValid(geometry.left,w,h)&&CenterValid(geometry.right,w,h)&&
            std::isfinite(requestedZoom)&&requestedZoom>=FocusZoomPolicy::kMinZoom&&
            requestedZoom<=FocusZoomPolicy::kMaxZoom;
    }

    Decision Update(const Input& in,uint64_t nowMs) noexcept {
        if(!enabled_||fault_)return off_;
        if(!Advance(nowMs))return Fault();
        // Ignore no mismatches: any observation inconsistent with current
        // authority or freshness cancels preview and invalidates the arming
        // release. Foreign/invalid observations cannot change watermarks.
        if(!(in.scope==scope_)||in.sequence==0||in.observedMs>nowMs||
           nowMs-in.observedMs>=kMaxSampleAgeMs)return Cancel();
        if(hasObservation_&&in.observedMs<lastObserved_)return Fault();
        if(hasObservation_&&in.sequence<=sequence_)return Cancel();
        const bool contiguous=!hasObservation_||
            (sequence_!=UINT64_MAX&&in.sequence==sequence_+1);
        hasObservation_=true;lastObserved_=in.observedMs;sequence_=in.sequence;
        // Consume any fresh ticket seen even during startup/blocked input;
        // that exact hold may never rearm on a later valid release.
        const bool freshTicket=in.holdTicket>maxTicket_;
        if(freshTicket)maxTicket_=in.holdTicket;
        const bool safe=contiguous&&in.localOptIn&&in.stillPreview&&in.connected&&
            in.trackingValid&&in.color==Color::Sdr&&
            in.sbsWidth==geometry_.eyeWidth*2&&in.height==geometry_.eyeHeight&&
            std::isfinite(in.headAngularSpeedRadS)&&in.headAngularSpeedRadS>=0&&
            in.headAngularSpeedRadS<=FocusZoomPolicy::kMaxHeadSpeedRadS;
        if(!safe||in.held!=(in.holdTicket!=0))return Cancel();
        if(!in.held){
            active_=false;armed_=true;activeTicket_=0;lastReleaseObserved_=in.observedMs;
            return off_;
        }
        if(active_){
            if(in.holdTicket!=activeTicket_||
               nowMs-started_>=FocusZoomPolicy::kMaxHoldMs||
               nowMs-lastHeldObserved_>=kMaxSampleAgeMs)return Cancel();
        }else{
            if(!armed_||!freshTicket||nowMs-lastReleaseObserved_>=kMaxSampleAgeMs)
                return Cancel();
            active_=true;armed_=false;activeTicket_=in.holdTicket;
            started_=in.observedMs;
        }
        lastHeldObserved_=in.observedMs;
        return Poll(nowMs);
    }
    // A cached active decision is not authority: query again with current
    // monotonic time, explicit Update on any changed safety evidence.
    Decision Poll(uint64_t nowMs) noexcept {
        if(!enabled_||fault_)return off_;
        if(!Advance(nowMs))return Fault();
        if(!active_){
            if(armed_&&nowMs-lastReleaseObserved_>=kMaxSampleAgeMs)armed_=false;
            return off_;
        }
        if(nowMs-lastHeldObserved_>=kMaxSampleAgeMs||
           nowMs-started_>=FocusZoomPolicy::kMaxHoldMs)return Cancel();
        const double w=static_cast<double>(geometry_.eyeWidth);
        const double h=static_cast<double>(geometry_.eyeHeight);
        return {true,true,zoom_,Crop(geometry_.left,w,h,zoom_),
                Crop(geometry_.right,w,h,zoom_)};
    }

private:
    template<Eye E> static bool CenterValid(Point<E> p,double w,double h) noexcept {
        return std::isfinite(p.x)&&std::isfinite(p.y)&&p.x>=0.5&&p.x<=w-0.5&&
            p.y>=0.5&&p.y<=h-0.5;
    }
    template<Eye E> static Rect<E> Crop(Point<E> c,double w,double h,double zoom) noexcept {
        const double inv=1.0/zoom;
        return {c.x*(1.0-inv),c.y*(1.0-inv),
                c.x+(w-c.x)*inv,c.y+(h-c.y)*inv};
    }
    bool Advance(uint64_t now) noexcept {
        if(hasNow_&&now<lastNow_)return false;
        hasNow_=true;lastNow_=now;return true;
    }
    Decision Cancel() noexcept {active_=false;armed_=false;activeTicket_=0;return off_;}
    Decision Fault() noexcept {fault_=true;return Cancel();}
    Scope scope_{};
    Geometry geometry_{};
    double zoom_=1.0;
    Decision off_{};
    bool enabled_=false,active_=false,armed_=false,fault_=false;
    bool hasNow_=false,hasObservation_=false;
    uint64_t lastNow_=0,lastObserved_=0,sequence_=0,maxTicket_=0;
    uint64_t started_=0,lastHeldObserved_=0,lastReleaseObserved_=0,activeTicket_=0;
};
} // namespace vrfusion::focus_zoom_preview
