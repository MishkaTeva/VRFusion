#pragma once

// A7/D7 offline depth-hand geometry and hypothetical game-input intent.
// No Kinect capture/SDK, real segmentation, tracking association, persistent
// identity, gamepad publication, camera/IR/microphone action, or input binding.
// Caller must establish exact body/hand association and segmentation separately.
// The conservative rules are synthetic hypotheses, not a gesture accuracy claim.
#include <array>
#include <cstddef>
#include <cstdint>

namespace vrfusion::depth_hand_preview {
enum class Hand { Unknown, Left, Right };
enum class Provenance { Unknown, Synthetic, OperatorDeclared };
enum class Label : uint8_t { Unknown, Background, SelectedHand, OtherHand, Foreign, Occluder };
enum class Shape { Unknown, OpenPalm, Fist };
struct Scope {
    uint64_t session=0,epoch=0,generation=0;
    uint32_t body=0; // ephemeral selected SDK session tracking ID, never durable identity
    Hand hand=Hand::Unknown;
    Provenance provenance=Provenance::Unknown;
    bool Valid() const noexcept {
        return session!=0&&epoch!=0&&generation!=0&&body!=0&&
            (hand==Hand::Left||hand==Hand::Right)&&
            (provenance==Provenance::Synthetic||provenance==Provenance::OperatorDeclared);
    }
    bool operator==(const Scope& b) const noexcept {
        return session==b.session&&epoch==b.epoch&&generation==b.generation&&
            body==b.body&&hand==b.hand&&provenance==b.provenance;
    }
};
struct Pixel { uint16_t depthMm=0; Label label=Label::Unknown; };
struct Roi {
    const Pixel* data=nullptr; // caller owns exactly count readable Pixel elements
    std::size_t count=0;
    unsigned originX=0,originY=0,width=0,height=0; // local ROI in 320x240
    unsigned centerX=0,centerY=0,palmRadiusPx=0,centerDepthMm=0;
};
struct Frame {
    Scope scope{};
    uint64_t sequence=0,capturedMs=0; // same monotonic clock as nowMs
    bool uniqueMeasuredHand=false; // NOT inferred/predicted/stale tracking
    bool separatedHands=false; // positive isolation, not a coupled/synthetic hand
    bool segmentationKnown=false; // caller-confirmed hand-only mask, not body index
    Roi roi{};
};
struct Evidence {
    Shape shape=Shape::Unknown;
    // Counts of satisfied geometric predicates (0..4), NOT confidence or
    // calibrated probabilities. Equal/partial scores always Unknown.
    unsigned openScore=0,fistScore=0,handPixels=0,validLobes=0;
};
inline constexpr unsigned kSourceWidth=320,kSourceHeight=240,kMaxSide=64;
inline constexpr unsigned kMinRadius=6,kMaxRadius=10;
inline constexpr uint64_t kMaxAgeMs=100;
inline bool ValidDepth(unsigned mm) noexcept {return mm>=450&&mm<=3800;}
inline unsigned Difference(unsigned a,unsigned b) noexcept {return a>b?a-b:b-a;}
inline bool Fresh(const Frame& f,const Scope& scope,uint64_t nowMs) noexcept {
    return scope.Valid()&&f.scope==scope&&f.sequence!=0&&f.capturedMs<=nowMs&&
        nowMs-f.capturedMs<kMaxAgeMs;
}
inline Evidence Analyze(const Frame& f,const Scope& scope,uint64_t nowMs) noexcept {
    if(!Fresh(f,scope,nowMs)||!f.uniqueMeasuredHand||!f.separatedHands||
       !f.segmentationKnown)return {};
    const auto& r=f.roi;
    if(!r.data||r.width==0||r.height==0||r.width>kMaxSide||r.height>kMaxSide||
       r.originX>=kSourceWidth||r.originY>=kSourceHeight||
       r.width>kSourceWidth-r.originX||r.height>kSourceHeight-r.originY||
       r.count!=std::size_t(r.width)*r.height||
       r.palmRadiusPx<kMinRadius||r.palmRadiusPx>kMaxRadius||
       !ValidDepth(r.centerDepthMm)||r.centerX>=r.width||r.centerY>=r.height)return {};
    // Entire maximum hypothesized 2.8r silhouette must fit strictly inside ROI.
    const unsigned guard=(28*r.palmRadiusPx+9)/10+1;
    if(r.centerX<guard||r.centerY<guard||r.width-1-r.centerX<guard||
       r.height-1-r.centerY<guard)return {};
    constexpr std::size_t capacity=std::size_t(kMaxSide)*kMaxSide;
    std::array<uint8_t,capacity> hand{},outer{},visited{};
    std::array<unsigned,capacity> queue{};
    const unsigned rr=r.palmRadiusPx*r.palmRadiusPx;
    const unsigned core=(r.palmRadiusPx-1)*(r.palmRadiusPx-1);
    unsigned total=0,maxSquared=0,far=0;
    const auto index=[&](unsigned x,unsigned y){return y*r.width+x;};
    const auto distance=[&](unsigned x,unsigned y){
        const int dx=static_cast<int>(x)-static_cast<int>(r.centerX);
        const int dy=static_cast<int>(y)-static_cast<int>(r.centerY);
        return static_cast<unsigned>(dx*dx+dy*dy);
    };
    for(unsigned y=0;y<r.height;++y)for(unsigned x=0;x<r.width;++x){
        const unsigned i=index(x,y),d=distance(x,y);
        const auto p=r.data[i];
        if(!ValidDepth(p.depthMm))return {};
        if(p.label==Label::Background){
            // Nearer/overlapping background could be an occluder. Never infer
            // gesture from a silhouette with unexplained foreground/depth gap.
            if(d<=core||p.depthMm<r.centerDepthMm+120)return {};
            continue;
        }
        if(p.label!=Label::SelectedHand||Difference(p.depthMm,r.centerDepthMm)>50||
           x==0||y==0||x+1==r.width||y+1==r.height||25*d>196*rr)return {};
        hand[i]=1;
        outer[i]=16*d>25*rr?1:0; // strip radius 1.25r for separated outer lobes
        ++total;if(d>maxSquared)maxSquared=d;
        if(4*d>9*rr)++far; // strictly beyond 1.5r
        // Explicit adjacent-depth continuity, including pixels on the far tips.
        if(x>0&&hand[i-1]&&Difference(p.depthMm,r.data[i-1].depthMm)>25)return {};
        if(y>0&&hand[i-r.width]&&Difference(p.depthMm,r.data[i-r.width].depthMm)>25)return {};
    }
    if(total*10<24*rr||total>8*rr)return {}; // sparse/oversized mask
    const auto flood=[&](const auto& mask,unsigned start,unsigned& componentMax){
        unsigned head=0,tail=0;
        visited[start]=1;queue[tail++]=start;componentMax=0;
        const auto add=[&](unsigned i){
            if(mask[i]&&!visited[i]){visited[i]=1;queue[tail++]=i;}
        };
        while(head<tail){
            const unsigned i=queue[head++],x=i%r.width,y=i/r.width;
            const unsigned d=distance(x,y);
            if(d>componentMax)componentMax=d;
            if(x>0)add(i-1);
            if(x+1<r.width)add(i+1);
            if(y>0)add(i-r.width);
            if(y+1<r.height)add(i+r.width);
        }
        return tail; // at most width*height (one visit per element)
    };
    unsigned componentMax=0;
    const unsigned center=index(r.centerX,r.centerY);
    if(!hand[center]||flood(hand,center,componentMax)!=total)return {};
    visited.fill(0);
    unsigned lobes=0,badLobes=0;
    const unsigned minLobe=r.palmRadiusPx/2;
    for(unsigned i=0;i<r.width*r.height;++i){
        if(!outer[i]||visited[i])continue;
        const unsigned area=flood(outer,i,componentMax);
        if(area>=minLobe&&4*componentMax>9*rr)++lobes;
        else ++badLobes;
    }
    Evidence e{};
    e.handPixels=total;e.validLobes=lobes;
    e.fistScore=unsigned(400*maxSquared<=729*rr)+ // compact <=1.35r
        unsigned(total*10<=45*rr)+unsigned(far==0)+unsigned(lobes==0);
    e.openScore=unsigned(100*maxSquared>=289*rr)+ // extends >=1.7r
        unsigned(total*10>=37*rr)+unsigned(far*3>=rr)+
        unsigned(lobes>=3&&lobes<=5&&badLobes==0);
    if(e.fistScore==4&&e.openScore<4)e.shape=Shape::Fist;
    else if(e.openScore==4&&e.fistScore<4)e.shape=Shape::OpenPalm;
    return e;
}

struct Controls {
    bool localOptIn=false,connected=false,trackingValid=false,menuOpen=false;
};
enum class DraftAction { Neutral,Grip }; // Pinch/trigger intentionally unsupported.
struct Intent {
    DraftAction action=DraftAction::Neutral;
    Shape evidence=Shape::Unknown;
    bool grip() const noexcept {return action==DraftAction::Grip;}
    bool trigger() const noexcept {return false;}
};

class Preview {
public:
    // Distinct release/activation dwell; no hysteresis holds a grip when the
    // shape becomes Unknown or open. Valid open palm is the explicit neutral
    // release/rearm proof, not an absent, disabled, or disconnected frame.
    static constexpr uint64_t kReleaseDwellMs=120,kGripDwellMs=90;
    static constexpr unsigned kReleaseSamples=4,kGripSamples=3;
    Preview(bool enabled,Scope scope) noexcept:scope_(scope),enabled_(enabled&&scope.Valid()) {}
    Intent Update(const Frame& f,Controls c,uint64_t nowMs) noexcept {
        if(!enabled_||fault_)return {};
        if(!Advance(nowMs)||!(f.scope==scope_))return Fault();
        if(!Fresh(f,scope_,nowMs))return Cancel();
        if(seen_&&f.capturedMs<lastFrame_)return Fault();
        if(seen_&&(f.sequence<=sequence_||f.capturedMs==lastFrame_))return Cancel();
        const bool contiguous=!seen_||(sequence_!=UINT64_MAX&&f.sequence==sequence_+1&&
            f.capturedMs-lastFrame_<kMaxAgeMs&&nowMs-lastFrame_<kMaxAgeMs);
        seen_=true;sequence_=f.sequence;lastFrame_=f.capturedMs;
        if(!contiguous||!c.localOptIn||!c.connected||!c.trackingValid||c.menuOpen)
            return Cancel();
        const auto e=Analyze(f,scope_,nowMs);
        if(e.shape==Shape::Unknown)return Cancel();
        if(e.shape==Shape::OpenPalm){
            // Grip release is immediate; a full open dwell is required again.
            if(run_!=Shape::OpenPalm){
                armed_=false;gripping_=false;run_=e.shape;
                runStart_=f.capturedMs;runCount_=0;
            }
            Bump();
            if(runCount_>=kReleaseSamples&&f.capturedMs-runStart_>=kReleaseDwellMs)
                armed_=true;
            return {DraftAction::Neutral,e.shape};
        }
        if(!armed_)return Cancel();
        if(run_!=Shape::Fist){run_=e.shape;runStart_=f.capturedMs;runCount_=0;}
        Bump();
        if(runCount_>=kGripSamples&&f.capturedMs-runStart_>=kGripDwellMs)
            gripping_=true;
        return {gripping_?DraftAction::Grip:DraftAction::Neutral,e.shape};
    }
    // No consumer may retain a non-neutral draft past freshness. Menu and
    // authority can change between depth frames, so Poll also requires their
    // current evidence, and cancels immediately without needing another ROI.
    Intent Poll(const Scope& scope,Controls c,uint64_t nowMs) noexcept {
        if(!enabled_||fault_)return {};
        if(!Advance(nowMs)||!(scope==scope_))return Fault();
        if(!c.localOptIn||!c.connected||!c.trackingValid||c.menuOpen||
           (seen_&&nowMs-lastFrame_>=kMaxAgeMs))return Cancel();
        return {gripping_?DraftAction::Grip:DraftAction::Neutral,
                run_};
    }
private:
    bool Advance(uint64_t now) noexcept {
        if(hasNow_&&now<lastNow_)return false;
        hasNow_=true;lastNow_=now;return true;
    }
    void Bump() noexcept {if(runCount_<kReleaseSamples)++runCount_;}
    Intent Cancel() noexcept {
        armed_=false;gripping_=false;run_=Shape::Unknown;runCount_=0;return {};
    }
    Intent Fault() noexcept {fault_=true;return Cancel();}
    Scope scope_{};
    bool enabled_=false,fault_=false,hasNow_=false,seen_=false;
    bool armed_=false,gripping_=false;
    uint64_t lastNow_=0,lastFrame_=0,sequence_=0,runStart_=0;
    Shape run_=Shape::Unknown;
    unsigned runCount_=0;
};
} // namespace vrfusion::depth_hand_preview
