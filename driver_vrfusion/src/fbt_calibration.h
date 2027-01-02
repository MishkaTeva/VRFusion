#pragma once
#include "kinect_sensor_selection.h"
#include <array>
#include <charconv>
#include <string_view>
#include <cmath>
#include <cstdint>
#include <sstream>
#include <string>
#include <locale>

namespace vrfusion {
// Percent along an anatomical segment, joint -> proximal joint. Zero retains legacy placement.
using FbtProfile = std::array<int, 8>;
using FbtLengths = std::array<float, 8>;
enum class FbtStatus { Idle, Sampling, Ready, FitLimited, BadFit, Timeout, SaveError };
inline const char* FbtStatusName(FbtStatus s) {
    switch (s) {
    case FbtStatus::Sampling: return "sampling";
    case FbtStatus::Ready: return "ready";
    case FbtStatus::FitLimited: return "fit_limited";
    case FbtStatus::BadFit: return "bad_fit";
    case FbtStatus::Timeout: return "timeout";
    case FbtStatus::SaveError: return "save_error";
    default: return "idle";
    }
}
inline bool ParseFbtProfile(const std::string& text, FbtProfile& result) {
    FbtProfile next{};
    std::istringstream in(text);
    in.imbue(std::locale::classic());
    for (size_t i = 0; i < next.size(); ++i) {
        if (!(in >> next[i]) || next[i] < 0 || next[i] > 100) return false;
        if (i + 1 != next.size()) { char comma; if (!(in >> comma) || comma != ',') return false; }
    }
    in >> std::ws;
    if (!in.eof()) return false;
    result = next;
    return true;
}
inline std::string FormatFbtProfile(const FbtProfile& value) {
    std::string out;
    for (int v : value) {
        if (!out.empty()) out += ',';
        out += std::to_string(v);
    }
    return out;
}
template<class V> float FbtLength(const V& a, const V& b) {
    const float x = b.x-a.x, y = b.y-a.y, z = b.z-a.z;
    return std::sqrt(x*x+y*y+z*z);
}
template<class V> V FbtPoint(const V& joint, const V& proximal, int percent) {
    if (percent <= 0) return joint;
    const float length = FbtLength(joint, proximal);
    if (!std::isfinite(length) || length < 0.02f || length > 1.0f) return joint;
    const float t = float(percent > 100 ? 100 : percent) / 100.0f;
    V result = joint;
    result.x += (proximal.x-joint.x)*t;
    result.y += (proximal.y-joint.y)*t;
    result.z += (proximal.z-joint.z)*t;
    return result;
}
// Versioned frontal T-pose anchors, normalized by head-to-lowest-foot height.
// x points anatomically right, with the pelvis as horizontal origin; y starts at the lowest foot/toe.
// Only the explicitly exported local avatar is represented, never an arbitrary game process.
struct FbtPoint2 { float x=0, y=0; };
struct FbtPoint3 { float x=0, y=0, z=0; };
// Offsets are signed integral centimetres. Keep placement percentages independent.
using FbtOffset = std::array<int,3>;
using FbtOffsets = std::array<FbtOffset,8>;
constexpr int FbtOffsetAxisMaxCm=20, FbtOffsetRadiusMaxCm=25;
inline bool ValidFbtOffset(const FbtOffset& offset) {
    int squared=0;
    for (int c:offset) { if(c < -FbtOffsetAxisMaxCm || c>FbtOffsetAxisMaxCm) return false; squared+=c*c; }
    return squared<=FbtOffsetRadiusMaxCm*FbtOffsetRadiusMaxCm;
}
inline bool HasFbtOffset(const FbtOffset& offset) { return offset[0]||offset[1]||offset[2]; }
inline bool ParseFbtOffsets(const std::string& value,FbtOffsets& result) {
    if(value.size()>160) return false;
    std::istringstream in(value); in.imbue(std::locale::classic());
    FbtOffsets next{};
    for(size_t i=0;i<8;i++) {
        for(size_t j=0;j<3;j++) {
            if (!(in>>next[i][j])) return false;
            if(i!=7||j!=2) { char comma; if(!(in>>comma)||comma!=',') return false; }
        }
        if(!ValidFbtOffset(next[i])) return false;
    }
    in>>std::ws; if(!in.eof()) return false;
    result=next; return true;
}
inline std::string FormatFbtOffsets(const FbtOffsets& offsets) {
    std::string out;
    for(const auto& offset:offsets) for(int c:offset) { if(!out.empty()) out+=','; out+=std::to_string(c); }
    return out;
}
inline FbtPoint3 FbtSub(FbtPoint3 a,FbtPoint3 b) { return {a.x-b.x,a.y-b.y,a.z-b.z}; }
inline FbtPoint3 FbtAdd(FbtPoint3 a,FbtPoint3 b) { return {a.x+b.x,a.y+b.y,a.z+b.z}; }
inline FbtPoint3 FbtMul(FbtPoint3 a,float s) { return {a.x*s,a.y*s,a.z*s}; }
inline float FbtDot(FbtPoint3 a,FbtPoint3 b) { return a.x*b.x+a.y*b.y+a.z*b.z; }
inline FbtPoint3 FbtCross(FbtPoint3 a,FbtPoint3 b) { return {a.y*b.z-a.z*b.y,a.z*b.x-a.x*b.z,a.x*b.y-a.y*b.x}; }
inline bool FbtFinite(FbtPoint3 a) { return std::isfinite(a.x)&&std::isfinite(a.y)&&std::isfinite(a.z); }
inline bool FbtUnit(FbtPoint3 v,FbtPoint3& unit,float minLength=.025f,float maxLength=1.2f) {
    const float length=std::sqrt(FbtDot(v,v));
    if(!std::isfinite(length)||length<minLength||length>maxLength) return false;
    unit=FbtMul(v,1.f/length); return true;
}
// +X anatomical right, +Y up, +Z anatomical forward (OpenVR world forward is normally -Z).
struct FbtFrame { FbtPoint3 right{}, up{}, forward{}; };
inline bool BuildFbtFrame(FbtPoint3 rightHint,FbtPoint3 upHint,FbtFrame& result) {
    FbtFrame f{};
    if(!FbtUnit(rightHint,f.right,.08f)||!FbtUnit(upHint,f.up,.05f)) return false;
    // Reject collapsed lateral/torso axes instead of using historical or HMD orientation.
    if(!FbtUnit(FbtSub(f.up,FbtMul(f.right,FbtDot(f.up,f.right))),f.up,.2f) ||
       !FbtUnit(FbtCross(f.up,f.right),f.forward,.8f)) return false;
    result=f; return true;
}
// Minimal rotation of the body frame to the measured limb segment. No arbitrary twist estimate.
// This preserves intuitive T-pose axes yet follows the limb in motion. Near 180 degrees is ambiguous.
inline bool SwingFbtFrame(const FbtFrame& body,FbtPoint3 reference,FbtPoint3 measured,FbtFrame& result) {
    FbtPoint3 a{},b{};
    if(!FbtUnit(reference,a,.8f)||!FbtUnit(measured,b,.025f,.85f)) return false;
    const float c=FbtDot(a,b);
    if(!std::isfinite(c)||c<-.95f) return false;
    const auto k=FbtCross(a,b);
    auto rotate=[&](FbtPoint3 v) { auto kv=FbtCross(k,v); return FbtAdd(FbtAdd(v,kv),FbtMul(FbtCross(k,kv),1.f/(1.f+c))); };
    FbtFrame f{rotate(body.right),rotate(body.up),rotate(body.forward)};
    // Re-orthogonalize to suppress floating point drift; fail on corrupted input.
    if(!BuildFbtFrame(f.right,f.up,f)) return false;
    result=f; return true;
}
inline FbtPoint3 ApplyFbtOffset(FbtPoint3 base,const FbtOffset& offset,const FbtFrame& frame,bool frameValid,bool& applied,bool mirror=false) {
    // Reflect only the resulting world position. Building a right-handed frame
    // from already mirrored axes would reverse anatomical forward independently.
    auto finish=[&](FbtPoint3 p){if(mirror)p.x=-p.x;return p;};
    applied=false;
    if(!frameValid||!FbtFinite(base)||!ValidFbtOffset(offset)||!HasFbtOffset(offset)) return finish(base);
    for(auto axis:{frame.right,frame.up,frame.forward}) if(!FbtFinite(axis)||std::abs(FbtDot(axis,axis)-1.f)>.002f) return finish(base);
    if(std::abs(FbtDot(frame.right,frame.up))>.002f||std::abs(FbtDot(frame.right,frame.forward))>.002f||
       std::abs(FbtDot(frame.up,frame.forward))>.002f||FbtDot(FbtCross(frame.up,frame.right),frame.forward)<.998f) return finish(base);
    const auto v=FbtMul(FbtAdd(FbtAdd(FbtMul(frame.right,float(offset[0])),FbtMul(frame.up,float(offset[1]))),FbtMul(frame.forward,float(offset[2]))),.01f);
    const auto result=FbtAdd(base,v);
    // Defensive check: normalized basis makes the actual offset at most 25 cm.
    if(!FbtFinite(result)||FbtDot(v,v)>.2501f*.2501f) return finish(base);
    applied=true; return finish(result);
}

// Temporary calibration-only freeze. Never persist these measured coordinates.
struct FbtQuaternion { double w=1,x=0,y=0,z=0; };
struct FbtFrozenPose { FbtPoint3 position{}; FbtQuaternion orientation{}; };
struct FbtFreezeFrame {
    std::array<FbtPoint3,8> joints{}, proximal{};
    std::array<FbtFrame,8> axes{};
    std::array<FbtQuaternion,8> legacyOrientation{}, proximalOrientation{};
    bool mirror=false; bool swapped=false;
    std::array<FbtFrozenPose,3> desktop{}; // HMD, left, right; measured on same Kinect frame
    bool desktopValid=false; unsigned desktopMask=0;
};
enum class FbtFreezeStatus { Idle, Capturing, Frozen, Timeout, Expired };
inline const char* FbtFreezeStatusName(FbtFreezeStatus status) {
    switch(status) {
    case FbtFreezeStatus::Capturing:return "capturing";
    case FbtFreezeStatus::Frozen:return "frozen";
    case FbtFreezeStatus::Timeout:return "timeout";
    case FbtFreezeStatus::Expired:return "expired";
    default:return "idle";
    }
}
constexpr uint64_t kFbtFreezeCaptureMs=15000, kFbtFreezeHoldMs=300000;
inline bool ValidFreezeQuaternion(FbtQuaternion q) {
    double n=q.w*q.w+q.x*q.x+q.y*q.y+q.z*q.z;
    return std::isfinite(n)&&std::abs(n-1.0)<.01;
}
// Same angular tolerance as the desktop freeze check (about 16 degrees).
// Compare normalized rotations, not quaternion signs or small norm drift.
constexpr double kFbtFreezeQuaternionDot=.99;
inline bool CoherentFreezeQuaternion(FbtQuaternion a,FbtQuaternion b) {
    if(!ValidFreezeQuaternion(a)||!ValidFreezeQuaternion(b))return false;
    const double dot=a.w*b.w+a.x*b.x+a.y*b.y+a.z*b.z;
    const double aa=a.w*a.w+a.x*a.x+a.y*a.y+a.z*a.z;
    const double bb=b.w*b.w+b.x*b.x+b.y*b.y+b.z*b.z;
    return std::abs(dot)/std::sqrt(aa*bb)>kFbtFreezeQuaternionDot;
}
inline bool CoherentFreezeAxes(const FbtFrame& a,const FbtFrame& b) {
    // Both frames have validated orthonormal axes. The trace of their
    // relative rotation is 1+2*cos(angle); unlike quaternion sign, flipped
    // anatomical directions really reverse signed XYZ offsets.
    const auto normalizedDot=[](FbtPoint3 u,FbtPoint3 v) {
        const double uu=FbtDot(u,u),vv=FbtDot(v,v);
        if(!std::isfinite(uu)||!std::isfinite(vv)||uu<=0||vv<=0)return -2.0;
        return double(FbtDot(u,v))/std::sqrt(uu*vv);
    };
    const double trace=normalizedDot(a.right,b.right)+normalizedDot(a.up,b.up)+normalizedDot(a.forward,b.forward);
    constexpr double minTrace=1+2*(2*kFbtFreezeQuaternionDot*kFbtFreezeQuaternionDot-1);
    return std::isfinite(trace)&&trace>minTrace;
}
inline bool ValidFreezeFrame(const FbtFreezeFrame& f) {
    for(size_t i=0;i<8;i++) {
        if(!FbtFinite(f.joints[i])||!FbtFinite(f.proximal[i])) return false;
        const float length=FbtLength(f.joints[i],f.proximal[i]);
        if(!std::isfinite(length)||length<.025f||length>.85f||!ValidFreezeQuaternion(f.legacyOrientation[i])||!ValidFreezeQuaternion(f.proximalOrientation[i])) return false;
        // Validate the actual anatomical basis by applying a one-centimetre displacement.
        bool applied=false; (void)ApplyFbtOffset({}, {1,0,0}, f.axes[i],true,applied);
        if(!applied) return false;
    }
    return true;
}
// Provider-local sequence, deliberately independent of FbtFreeze::Release.
// Never reissue a generation, even when two snapshots have the same clock tick.
struct FbtCaptureSequence {
    uint64_t last=0;
    uint64_t Next() {return last==UINT64_MAX?0:++last;}
};
struct FbtFreeze {
    KinectActiveRoute route{};
    uint64_t generation=0;
    FbtFreezeStatus status=FbtFreezeStatus::Idle;
    uint64_t started=0, first=0, last=0, frozenAt=0, renewedAt=0, desktopFirst=0;
    unsigned count=0, desktopCount=0, desktopMask=0;
    bool desktopLocked=false, requireDesktop=false;
    const char* reason="idle";
    FbtFreezeFrame reference{}, snapshot{};
    void ClearSamples() {first=last=desktopFirst=0;count=desktopCount=0;reference={};}
    void Release() {*this={};}
    bool Busy() const {return status==FbtFreezeStatus::Capturing||status==FbtFreezeStatus::Frozen;}
    void Begin(uint64_t now,bool full=false,KinectActiveRoute owner={},uint64_t serial=0) {
        Release();requireDesktop=full;started=now;status=FbtFreezeStatus::Capturing;reason="waiting";
        route=owner;generation=serial;
    }
    bool OwnedBy(const KinectActiveRoute& active) const {
        return generation!=0&&active.slot!=0&&route==active;
    }
    uint64_t CaptureGeneration(const KinectActiveRoute& active) const {
        return status==FbtFreezeStatus::Capturing&&OwnedBy(active)?generation:0;
    }
    bool AcceptsFrame(const KinectActiveRoute& active,uint64_t serial) const {
        return serial!=0&&serial==CaptureGeneration(active);
    }
    void Tick(uint64_t now) {
        if(status==FbtFreezeStatus::Capturing && now>=started && now-started>=kFbtFreezeCaptureMs) {
            status=FbtFreezeStatus::Timeout; reason="timeout"; ClearSamples(); snapshot={};
        }
        if(status==FbtFreezeStatus::Frozen && now>=renewedAt && now-renewedAt>=kFbtFreezeHoldMs) {
            status=FbtFreezeStatus::Expired; reason="expired"; desktopLocked=false; snapshot={}; ClearSamples();
        }
    }
    uint64_t LeftMs(uint64_t now) const {
        if(status==FbtFreezeStatus::Capturing&&now>=started&&now-started<kFbtFreezeCaptureMs) return kFbtFreezeCaptureMs-(now-started);
        if(status==FbtFreezeStatus::Frozen&&now>=renewedAt&&now-renewedAt<kFbtFreezeHoldMs) return kFbtFreezeHoldMs-(now-renewedAt);
        return 0;
    }
    bool Renew(uint64_t now) {Tick(now);if(status!=FbtFreezeStatus::Frozen)return false;renewedAt=now;return true;}
    bool DesktopAvailable() const {return status==FbtFreezeStatus::Frozen&&snapshot.desktopValid;}
    bool LockDesktop(uint64_t now) {Tick(now);if(!DesktopAvailable())return false;desktopLocked=true;renewedAt=now;return true;}
    bool ResolveDesktop(size_t i,FbtFrozenPose& out) const {
        if(!desktopLocked||!DesktopAvailable()||i>=3)return false;
        out=snapshot.desktop[i];return true;
    }
    bool Observe(uint64_t now,bool measuredTpose,const FbtFreezeFrame& frame) {
        Tick(now);
        if(status!=FbtFreezeStatus::Capturing||now<started)return false;
        if(!measuredTpose||!ValidFreezeFrame(frame)) {reason="pose_or_tracking";ClearSamples();return false;}
        if(count&&(now<=last||now-last>400)) {reason="gap";ClearSamples();}
        if(count) {
            if(frame.mirror!=reference.mirror||frame.swapped!=reference.swapped) {reason="mapping_changed";ClearSamples();}
            else for(size_t i=0;i<8;i++) {
                // A fixed joint position cannot prove a stable 6DoF pose:
                // both placement orientations and the signed offset frame
                // must agree with the same stable reference window.
                if(FbtLength(frame.joints[i],reference.joints[i])>.06f||FbtLength(frame.proximal[i],reference.proximal[i])>.06f||
                   !CoherentFreezeQuaternion(frame.legacyOrientation[i],reference.legacyOrientation[i])||
                   !CoherentFreezeQuaternion(frame.proximalOrientation[i],reference.proximalOrientation[i])||
                   !CoherentFreezeAxes(frame.axes[i],reference.axes[i])) {
                    reason="motion";ClearSamples();break;
                }
            }
        }
        if(!count){reference=frame;first=now;}
        desktopMask=frame.desktopMask; bool desktopOk=frame.desktopValid;
        for(size_t i=0;i<3;i++) {
            const auto& a=frame.desktop[i];const auto& b=reference.desktop[i];
            desktopOk=desktopOk&&FbtFinite(a.position)&&ValidFreezeQuaternion(a.orientation);
            if(desktopCount) {
                desktopOk=desktopOk&&FbtLength(a.position,b.position)<.06f&&CoherentFreezeQuaternion(a.orientation,b.orientation);
            }
        }
        if(!desktopOk) {desktopCount=0;desktopFirst=0;}
        else {if(!desktopCount){reference.desktop=frame.desktop;desktopFirst=now;} ++desktopCount;}
        last=now; ++count;
        if(!requireDesktop&&(count<24||now-first<700)){reason="sampling";return false;}
        if(requireDesktop&&(desktopCount<6||now-desktopFirst<150)){reason="desktop_sampling";return false;}
        snapshot=frame; snapshot.desktopValid=requireDesktop?desktopCount>=6:desktopCount>=24; frozenAt=renewedAt=now; status=FbtFreezeStatus::Frozen;reason="complete";return true;
    }
    bool Resolve(size_t i,const FbtProfile& profile,const FbtOffsets& offsets,FbtFrozenPose& out) const {
        if(status!=FbtFreezeStatus::Frozen||i>=8)return false;
        bool applied=false;
        const auto base=FbtPoint(snapshot.joints[i],snapshot.proximal[i],profile[i]);
        const auto point=ApplyFbtOffset(base,offsets[i],snapshot.axes[i],true,applied,snapshot.mirror);
        if(!FbtFinite(point))return false;
        out={point,profile[i]>0?snapshot.proximalOrientation[i]:snapshot.legacyOrientation[i]};
        return ValidFreezeQuaternion(out.orientation);
    }
};
// Pure preview: both placements use one immutable snapshot; never renew or persist it.
struct FbtPreviewRequest {
    uint64_t nonce=0,id=0;FbtProfile saved{},draft{};FbtOffsets savedOffsets{},draftOffsets{};
};
inline bool ParseFbtPreviewRequest(std::string_view args,FbtPreviewRequest& out) {
    if(args.empty()||args.size()>480)return false;
    std::array<std::string_view,6> values{};
    for(size_t i=0;i<values.size();i++){
        const auto sep=args.find(' ');
        if((sep==std::string_view::npos)!=(i==values.size()-1))return false;
        values[i]=args.substr(0,sep);
        if(values[i].empty())return false;
        if(sep!=std::string_view::npos)args.remove_prefix(sep+1);
    }
    auto u64=[](std::string_view value,uint64_t& v){
        const auto result=std::from_chars(value.data(),value.data()+value.size(),v);
        return result.ec==std::errc{}&&result.ptr==value.data()+value.size()&&v>0;
    };
    FbtPreviewRequest next{};
    if(!u64(values[0],next.nonce)||!u64(values[1],next.id)||
        !ParseFbtProfile(std::string(values[2]),next.saved)||FormatFbtProfile(next.saved)!=values[2]||
        !ParseFbtOffsets(std::string(values[3]),next.savedOffsets)||FormatFbtOffsets(next.savedOffsets)!=values[3]||
        !ParseFbtProfile(std::string(values[4]),next.draft)||FormatFbtProfile(next.draft)!=values[4]||
        !ParseFbtOffsets(std::string(values[5]),next.draftOffsets)||FormatFbtOffsets(next.draftOffsets)!=values[5])return false;
    out=next;return true;
}
// Scoped V2 adds only a public current selector epoch/slot to the read-only
// comparison. V1 remains unchanged for older callers, with no fallback from V2.
struct FbtPreviewRequestV2 {KinectActiveRoute route{};FbtPreviewRequest preview{};};
inline bool ParseFbtPreviewRequestV2(std::string_view args,FbtPreviewRequestV2& out) {
    if(args.size()>520)return false;
    const auto first=args.find(' ');if(first==std::string_view::npos)return false;
    const auto epoch=args.substr(0,first);if(!KinectOpaqueHex(epoch,32))return false;
    args.remove_prefix(first+1);const auto second=args.find(' ');if(second==std::string_view::npos||second!=1)return false;
    const char slot=args.front();if(slot<'1'||slot>'8')return false;
    args.remove_prefix(second+1);const auto nonceEnd=args.find(' ');if(nonceEnd==std::string_view::npos||args.empty()||args.front()=='0')return false;
    const auto idStart=nonceEnd+1;if(idStart>=args.size()||args[idStart]=='0')return false;
    FbtPreviewRequestV2 next{};for(size_t i=0;i<32;++i)next.route.epoch[i]=epoch[i];next.route.slot=static_cast<size_t>(slot-'0');
    if(!ParseFbtPreviewRequest(args,next.preview))return false;
    out=next;return true;
}
struct FbtPreviewDelta { unsigned mm=0, angleTenths=0; };
using FbtPreviewDeltas = std::array<FbtPreviewDelta,8>;
inline bool CompareFbtFrozen(const FbtFreeze& freeze,uint64_t now,uint64_t id,
    const FbtProfile& saved,const FbtOffsets& savedOffsets,const FbtProfile& draft,
    const FbtOffsets& draftOffsets,FbtPreviewDeltas& out) {
    if(!id||freeze.status!=FbtFreezeStatus::Frozen||id!=freeze.frozenAt||now<id||!freeze.LeftMs(now)) return false;
    FbtPreviewDeltas next{};
    for(size_t i=0;i<8;i++) {
        if(saved[i]<0||saved[i]>100||draft[i]<0||draft[i]>100||
            !ValidFbtOffset(savedOffsets[i])||!ValidFbtOffset(draftOffsets[i])) return false;
        FbtFrozenPose a{},b{};
        if(!freeze.Resolve(i,saved,savedOffsets,a)||!freeze.Resolve(i,draft,draftOffsets,b)) return false;
        const float distance=FbtLength(a.position,b.position);
        if(!std::isfinite(distance)||distance>1.351f) return false;
        const auto q=a.orientation,r=b.orientation;
        const double n=std::sqrt((q.w*q.w+q.x*q.x+q.y*q.y+q.z*q.z)*(r.w*r.w+r.x*r.x+r.y*r.y+r.z*r.z));
        if(!std::isfinite(n)||n<=0) return false;
        double dot=std::abs((q.w*r.w+q.x*r.x+q.y*r.y+q.z*r.z)/n);
        if(!std::isfinite(dot))return false;
        if(dot>1.0)dot=1.0;
        next[i]={static_cast<unsigned>(std::lround(1000*distance)),static_cast<unsigned>(std::lround(3600.0/std::acos(-1.0)*std::acos(dot)))};
    }
    out=next;return true;
}
inline bool CompareFbtFrozenV2(const FbtFreeze& freeze,const KinectActiveRoute& active,uint64_t now,
        const FbtPreviewRequestV2& request,FbtPreviewDeltas& out) {
    if(!(request.route==active)||!freeze.OwnedBy(active))return false;
    const auto& p=request.preview;
    return CompareFbtFrozen(freeze,now,p.id,p.saved,p.savedOffsets,p.draft,p.draftOffsets,out);
}
using FbtAvatarTargets = std::array<FbtPoint2, 8>;
struct FbtAvatarPose { FbtAvatarTargets joints{}, proximal{}; };
inline bool ParseFbtAvatarTargets(const std::string& code, FbtAvatarTargets& result) {
    constexpr const char* prefix = "VRFAV1:";
    if (code.rfind(prefix,0)!=0 || code.size()>160) return false;
    std::istringstream in(code.substr(7)); in.imbue(std::locale::classic());
    FbtAvatarTargets next{};
    for (size_t i=0; i<next.size(); ++i) {
        int x,y; char comma;
        if (!(in>>x>>comma) || comma!=',' || !(in>>y) || x < -1000 || x>1000 || y < -100 || y>1200) return false;
        if (i+1!=next.size() && (!(in>>comma) || comma!=',')) return false;
        next[i] = {x/1000.f,y/1000.f};
    }
    in>>std::ws; if (!in.eof()) return false;
    // Reject malformed role geometry rather than applying a corrupt/incorrectly ordered profile.
    if (next[0].y<.25f || next[0].y>.85f || std::abs(next[0].x)>.12f || next[1].y<=next[0].y ||
        std::abs(next[1].x)>.25f || next[2].y>.3f || next[3].y>.3f ||
        next[4].y<=next[2].y || next[5].y<=next[3].y || next[4].y>next[0].y+.15f || next[5].y>next[0].y+.15f ||
        next[2].x>next[3].x || next[4].x>next[5].x || next[6].x>=-.07f || next[7].x<=.07f ||
        next[6].y<next[0].y || next[7].y<next[0].y) return false;
    result=next; return true;
}
inline float FbtDist2(const FbtPoint2& a,const FbtPoint2& b) {
    const float x=a.x-b.x,y=a.y-b.y; return x*x+y*y;
}
inline bool FbtNormalisePose(const FbtPoint3& head, const FbtPoint3& hip,
    const FbtPoint3& leftShoulder,const FbtPoint3& rightShoulder,
    const std::array<FbtPoint3,8>& joints, const std::array<FbtPoint3,8>& proximal, FbtAvatarPose& result) {
    const float ground=joints[2].y<joints[3].y?joints[2].y:joints[3].y;
    const float height=head.y-ground;
    const float dx=rightShoulder.x-leftShoulder.x,dz=rightShoulder.z-leftShoulder.z;
    const float width=std::sqrt(dx*dx+dz*dz);
    if (!std::isfinite(height)||height<.55f||height>2.6f||!std::isfinite(width)||width<.12f||width>.85f) return false;
    // Stable lengths alone are insufficient: a squat may be stable but is not a T-pose.
    auto upright=[&](const FbtPoint3& top,const FbtPoint3& bottom) {
        const float length=FbtLength(top,bottom), up=top.y-bottom.y;
        return std::isfinite(length)&&length>.09f&&up>.75f*length;
    };
    if (!upright(proximal[4],joints[4])||!upright(proximal[5],joints[5])||
        !upright(joints[4],proximal[2])||!upright(joints[5],proximal[3])) return false;
    auto project=[&](const FbtPoint3& p) { return FbtPoint2{((p.x-hip.x)*dx+(p.z-hip.z)*dz)/(width*height),(p.y-ground)/height}; };
    FbtAvatarPose next{};
    for (size_t i=0;i<8;i++) {
        next.joints[i]=project(joints[i]); next.proximal[i]=project(proximal[i]);
        for (auto v:{next.joints[i],next.proximal[i]}) if (!std::isfinite(v.x)||!std::isfinite(v.y)||std::abs(v.x)>1.5f||v.y<-.3f||v.y>1.3f) return false;
    }
    result=next; return true;
}
struct FbtFitResult { unsigned limited=0; int errorPermille=0; std::array<int,8> errors{}; };
inline FbtFitResult FitFbtAvatar(const FbtAvatarTargets& targets,const FbtAvatarPose& pose,FbtProfile& candidate) {
    FbtFitResult report{};
    for (size_t i=0;i<8;i++) {
        const auto a=pose.joints[i], b=pose.proximal[i], t=targets[i];
        const float dx=b.x-a.x,dy=b.y-a.y,den=dx*dx+dy*dy;
        if (den<.000025f) { report.limited|=1u<<i; } // Near-degenerate frontal projection: retain previous percent.
        else {
            float p=((t.x-a.x)*dx+(t.y-a.y)*dy)/den;
            if (p<0.f||p>1.f) report.limited|=1u<<i;
            p=p<0.f?0.f:p>1.f?1.f:p;
            candidate[i]=static_cast<int>(std::lround(100*p));
        }
        const float p=candidate[i]/100.f;
        int error=static_cast<int>(std::lround(1000*std::sqrt(FbtDist2(t,{a.x+p*dx,a.y+p*dy}))));
        report.errors[i]=error;
        if (error>60) report.limited|=1u<<i;
        if (error>report.errorPermille) report.errorPermille=error;
    }
    return report;
}
// Auto calibration is explicitly a standing, frontal T-pose operation.
// Physical floor-levelled room coordinates, with the current anatomical
// role mapping. Body fit needs only the torso, thighs and upper arms; it
// deliberately does NOT infer hand/foot/ankle visibility from that posture.
struct FbtAutoPose {
    FbtPoint3 head{};
    std::array<FbtPoint3,8> joints{}, proximal{};
    bool mirror=false, swapped=false;
};
inline bool FbtAutoPhysicalRole(size_t i,bool avatarMode) {
    return avatarMode || i==0 || i==1 || i>=4;
}
inline bool ValidFbtAutoTpose(const FbtAutoPose& frame,bool avatarMode) {
    if(frame.swapped || !FbtFinite(frame.head)) return false;
    for(size_t i=0;i<8;i++) if(FbtAutoPhysicalRole(i,avatarMode)) {
        if(!FbtFinite(frame.joints[i]) || !FbtFinite(frame.proximal[i])) return false;
    }
    const auto leftShoulder=frame.proximal[6],rightShoulder=frame.proximal[7];
    const auto lateral=FbtSub(rightShoulder,leftShoulder);
    FbtPoint3 right{};
    if(!FbtUnit({lateral.x,0.f,lateral.z},right,.12f,.85f) ||
       std::abs(lateral.y)>.35f*FbtLength(leftShoulder,rightShoulder))
        return false;
    // The driver's unmirrored body forward has Z=-right.x. A person
    // facing the Kinect (toward -Z) needs positive unmirrored right.x;
    // absolute X would also grant a 180-degree rear view. Reflection of
    // room X does not change this physical facing test.
    if((frame.mirror ? -right.x : right.x)<.8f)return false;
    const auto outward=[&](size_t i,float sign) {
        const auto arm=FbtSub(frame.joints[i],frame.proximal[i]);
        const float reach=sign*FbtDot(arm,right);
        const float length=FbtLength(frame.joints[i],frame.proximal[i]);
        return std::isfinite(length)&&std::abs(arm.y)<.19f&&reach>.10f&&reach>.75f*length;
    };
    if(!outward(6,-1.f)||!outward(7,1.f))return false;
    const auto upright=[](FbtPoint3 top,FbtPoint3 bottom,float minLength) {
        const float length=FbtLength(top,bottom);
        return std::isfinite(length)&&length>minLength&&length<.85f&&top.y-bottom.y>.75f*length;
    };
    // Upright thighs reject sitting/squatting with arms extended; no shin or
    // foot is required for body-only fitting. Avatar mode has its additional
    // full-leg geometry check in FbtNormalisePose.
    return frame.head.y>frame.proximal[1].y+.03f &&
        upright(frame.joints[1],frame.joints[0],.05f) &&
        upright(frame.proximal[1],frame.joints[1],.05f) &&
        upright(frame.proximal[4],frame.joints[4],.09f) &&
        upright(frame.proximal[5],frame.joints[5],.09f);
}
inline bool CoherentFbtAutoPose(const FbtAutoPose& frame,const FbtAutoPose& reference,bool avatarMode) {
    // Match the calibration freeze's conservative 6cm motion tolerance.
    if(frame.mirror!=reference.mirror || frame.swapped!=reference.swapped ||
       FbtLength(frame.head,reference.head)>.06f) return false;
    for(size_t i=0;i<8;i++) if(FbtAutoPhysicalRole(i,avatarMode)) {
        if(FbtLength(frame.joints[i],reference.joints[i])>.06f ||
           FbtLength(frame.proximal[i],reference.proximal[i])>.06f)return false;
    }
    return true;
}
// Body-only and explicitly imported avatar modes share the stable-frame gate.

struct FbtAuto {
    KinectActiveRoute route{};
    uint64_t generation=0;
    static constexpr uint64_t kCaptureMs=15000;
    FbtStatus status = FbtStatus::Idle;
    uint64_t started = 0, first = 0, last = 0;
    unsigned count = 0;
    const char* reason = "waiting";
    FbtLengths sums{}, reference{};
    bool avatarMode=false;
    FbtAvatarTargets avatarTargets{};
    FbtAvatarPose poseSums{}, poseReference{};
    FbtAutoPose physicalReference{};
    FbtFitResult fit{};
    void ResetSamples() { first = last = 0; count = 0; sums = {}; poseSums = {}; physicalReference={}; }
    void Begin(uint64_t now,KinectActiveRoute owner={},uint64_t serial=0) {
        route=owner;generation=serial;
        started = now; ResetSamples(); reason = "waiting"; status = FbtStatus::Sampling; avatarMode=false; fit={};
    }
    void BeginAvatar(uint64_t now,const FbtAvatarTargets& target,KinectActiveRoute owner={},uint64_t serial=0) {
        Begin(now,owner,serial); avatarMode=true; avatarTargets=target;
    }
    uint64_t CaptureGeneration(const KinectActiveRoute& active) const {
        return status==FbtStatus::Sampling&&generation!=0&&active.slot!=0&&route==active?generation:0;
    }
    bool AcceptsFrame(const KinectActiveRoute& active,uint64_t serial) const {
        return serial!=0&&serial==CaptureGeneration(active);
    }
    void Tick(uint64_t now) {
        if (status == FbtStatus::Sampling && now >= started && now-started >= kCaptureMs)
            status = FbtStatus::Timeout;
    }
    // The ticket was captured before SDK acquisition. An older frame cannot
    // count or reset a new attempt; processing time authorizes the deadline,
    // while host acquisition-receipt time measures the stable sample span.
    bool ObserveOwned(const KinectActiveRoute& active,uint64_t serial,uint64_t sampleTime,uint64_t processingTime,
            bool poseValid,const FbtLengths& lengths,FbtProfile& candidate,
            const FbtAutoPose& physical,const FbtAvatarPose* pose=nullptr) {
        if(!AcceptsFrame(active,serial))return false;
        Tick(processingTime);
        if(status!=FbtStatus::Sampling||!sampleTime||sampleTime<started||sampleTime>processingTime||
            sampleTime-started>=kCaptureMs||(count&&sampleTime<=last))return false;
        return Observe(sampleTime,poseValid,lengths,candidate,physical,pose);
    }
    bool Observe(uint64_t now, bool poseValid, const FbtLengths& lengths, FbtProfile& candidate,
                 const FbtAutoPose& physical,const FbtAvatarPose* pose=nullptr) {
        Tick(now);
        if (status != FbtStatus::Sampling) return false;
        auto used=[&](size_t i){return avatarMode || i==1 || i>=4;};
        if (!poseValid || !ValidFbtAutoTpose(physical,avatarMode) || (avatarMode && !pose)) {
            reason = "pose"; ResetSamples(); return false;
        }
        for (size_t i=0;i<8;i++) if (used(i)) {
            float v=lengths[i];
            if (!std::isfinite(v) || v < (avatarMode ? .025f : .06f) || v > .85f) {
                reason = "length"; ResetSamples(); return false;
            }
        }
        if (count && (now <= last || now-last > 400)) { reason = "gap"; ResetSamples(); }
        if (count && !CoherentFbtAutoPose(physical,physicalReference,avatarMode)) {
            reason = "motion"; ResetSamples();
        }
        if (count) {
            for (size_t i=0;i<8;i++) if (used(i)) {
                if (std::abs(lengths[i]-reference[i]) > .065f || (avatarMode &&
                    (FbtDist2(pose->joints[i],poseReference.joints[i])>.0016f || FbtDist2(pose->proximal[i],poseReference.proximal[i])>.0016f))) { reason = "motion"; ResetSamples(); break; }
            }
        }
        if (!count) { reference = lengths; physicalReference=physical; if (avatarMode) poseReference=*pose; first = now; }
        last = now;
        ++count;
        for (size_t i=0;i<8;i++) if (used(i)) {
            sums[i] += lengths[i];
            if (avatarMode) {
                poseSums.joints[i].x+=pose->joints[i].x; poseSums.joints[i].y+=pose->joints[i].y;
                poseSums.proximal[i].x+=pose->proximal[i].x; poseSums.proximal[i].y+=pose->proximal[i].y;
            }
        }
        if (count < 24 || now-first < 700) { if (count>1) reason="sampling"; return false; }
        reason = "complete";
        if (avatarMode) {
            FbtAvatarPose mean=poseSums;
            for (size_t i=0;i<8;i++) {
                mean.joints[i].x/=count; mean.joints[i].y/=count;
                mean.proximal[i].x/=count; mean.proximal[i].y/=count;
            }
            auto adjusted=candidate;
            fit=FitFbtAvatar(avatarTargets,mean,adjusted);
            // Extreme mismatch (wrong avatar/scale/pose): retain the entire working profile.
            if (fit.errorPermille>180) { reason="avatar_mismatch"; status=FbtStatus::BadFit; return false; }
            candidate=adjusted;
            status=fit.limited?FbtStatus::FitLimited:FbtStatus::Ready;
            reason=fit.limited?"avatar_limited":"avatar_complete";
            return true;
        }
        // Move torso marker into chest, knees onto thighs, elbows onto upper arms.
        // Leave the working waist/feet alone unless adjusted manually.
        auto fraction = [&](size_t i, float centimeters, int cap) {
            float mean = sums[i]/float(count);
            int p = static_cast<int>(std::lround(centimeters / mean));
            return p > cap ? cap : p;
        };
        candidate[1] = fraction(1, 8.f, 60);
        candidate[4] = fraction(4, 10.f, 60);
        candidate[5] = fraction(5, 10.f, 60);
        candidate[6] = fraction(6, 8.f, 65);
        candidate[7] = fraction(7, 8.f, 65);
        status = FbtStatus::Ready;
        return true;
    }
};
}
