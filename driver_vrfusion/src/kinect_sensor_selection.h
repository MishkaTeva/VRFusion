#pragma once
#include <algorithm>
#include <array>
#include <cstddef>
#include <string>
#include <string_view>
#include <utility>

namespace vrfusion {
inline constexpr std::size_t kMaxKinectSensors=8,kMaxKinectConnectionId=512;
inline bool KinectOpaqueHex(std::string_view text,std::size_t size) {
    if(text.size()!=size)return false;
    bool nonzero=false;
    for(char c:text){if(!((c>='0'&&c<='9')||(c>='a'&&c<='f')))return false;nonzero|=c!='0';}
    return nonzero;
}
struct KinectSelectionCommand {
    std::string_view nonce,epoch;
    std::size_t slot=0;
};
inline bool ParseKinectSensorQuery(std::string_view args,KinectSelectionCommand& out) {
    if(!KinectOpaqueHex(args,16))return false;
    out={args,{},0};return true;
}
inline bool ParseKinectSensorSelect(std::string_view args,KinectSelectionCommand& out) {
    if(args.size()!=16+1+32+1+1||args[16]!=' '||args[49]!=' '||args[50]<'1'||args[50]>'8')return false;
    const auto nonce=args.substr(0,16),epoch=args.substr(17,32);
    if(!KinectOpaqueHex(nonce,16)||!KinectOpaqueHex(epoch,32))return false;
    out={nonce,epoch,static_cast<std::size_t>(args[50]-'0')};return true;
}
// Raw SDK connection identifiers stay private to the acquisition thread and
// selector mutex; never serialize them. Exact case-sensitive SDK ID, not a
// hardware serial or stable physical/USB-port identity claim.
// Coarse SDK metadata only; Ready is always derived from the existing bool.
enum class KinectSensorReason { Unknown,Initializing,Bandwidth,NotConnected,NotReady,NotPowered,InUse,NotGenuine,NotSupported };
inline const char* KinectReasonName(KinectSensorReason reason) {
    switch(reason) {
    case KinectSensorReason::Initializing:return "INITIALIZING";
    case KinectSensorReason::Bandwidth:return "BANDWIDTH";
    case KinectSensorReason::NotConnected:return "NOT_CONNECTED";
    case KinectSensorReason::NotReady:return "NOT_READY";
    case KinectSensorReason::NotPowered:return "NOT_POWERED";
    case KinectSensorReason::InUse:return "IN_USE";
    case KinectSensorReason::NotGenuine:return "NOT_GENUINE";
    case KinectSensorReason::NotSupported:return "NOT_SUPPORTED";
    case KinectSensorReason::Unknown:return "UNAVAILABLE";
    }
    return "UNAVAILABLE";
}
struct KinectSensorEntry {std::wstring id;bool ready=false;KinectSensorReason reason=KinectSensorReason::Unknown;};
struct KinectInventory {
    std::array<KinectSensorEntry,kMaxKinectSensors> entries{};
    std::size_t count=0;
    bool complete=false;
};
inline bool ValidKinectConnectionId(const std::wstring& id) {
    return !id.empty()&&id.size()<=kMaxKinectConnectionId&&id.find(L'\0')==std::wstring::npos;
}
inline KinectInventory NormalizeKinectInventory(KinectInventory inventory) {
    if(!inventory.complete||inventory.count>kMaxKinectSensors)return {};
    for(std::size_t i=0;i<inventory.count;++i)if(!ValidKinectConnectionId(inventory.entries[i].id))return {};
    std::sort(inventory.entries.begin(),inventory.entries.begin()+inventory.count,
        [](const KinectSensorEntry& a,const KinectSensorEntry& b){return a.id<b.id;});
    for(std::size_t i=1;i<inventory.count;++i)if(inventory.entries[i-1].id==inventory.entries[i].id)return {};
    return inventory;
}
inline bool SameKinectInventory(const KinectInventory& a,const KinectInventory& b) {
    if(a.complete!=b.complete||a.count!=b.count)return false;
    for(std::size_t i=0;i<a.count;++i) {
        const auto& x=a.entries[i];const auto& y=b.entries[i];
        if(x.id!=y.id||x.ready!=y.ready||(!x.ready&&x.reason!=y.reason))return false;
    }
    return true;
}
enum class KinectSensorState { Waiting,Initializing,Active,Unavailable,Failed,Disconnected,Stopped };
enum class KinectSelectResult { Queued,Stale,Locked,Invalid,Unavailable };
inline const char* KinectStateName(KinectSensorState s) {
    switch(s){case KinectSensorState::Waiting:return "WAITING";case KinectSensorState::Initializing:return "INITIALIZING";
    case KinectSensorState::Active:return "ACTIVE";case KinectSensorState::Unavailable:return "UNAVAILABLE";
    case KinectSensorState::Failed:return "FAILED";case KinectSensorState::Disconnected:return "DISCONNECTED";
    case KinectSensorState::Stopped:return "STOPPED";}return "UNAVAILABLE";
}
inline const char* KinectSelectName(KinectSelectResult s) {
    switch(s){case KinectSelectResult::Queued:return "QUEUED";case KinectSelectResult::Stale:return "STALE";
    case KinectSelectResult::Locked:return "LOCKED";case KinectSelectResult::Invalid:return "INVALID";
    case KinectSelectResult::Unavailable:return "UNAVAILABLE";}return "INVALID";
}
// Value snapshot only. Never return inventory IDs or views into mutable state.
struct KinectActiveRoute {
    std::array<char,32> epoch{};
    std::size_t slot=0;
    bool operator==(const KinectActiveRoute& other) const {return slot==other.slot&&epoch==other.epoch;}
};
// One selector per actual provider lifetime, all calls serialized by caller.
// A pending request must pass a fresh exact inventory comparison before any
// initialization. After commit, no selection/retry occurs in this lifetime.
class KinectSensorSelector {
    KinectInventory inventory_{};
    std::string epoch_;
    KinectSensorState state_=KinectSensorState::Unavailable;
    std::size_t selected_=0;
    bool seen_=false,committed_=false;
    void Update(KinectInventory next,std::string epoch,bool first) {
        selected_=0;inventory_=std::move(next);
        if(!KinectOpaqueHex(epoch,32)||epoch==epoch_) {
            epoch_.clear();inventory_={};state_=KinectSensorState::Unavailable;return;
        }
        epoch_=std::move(epoch);
        state_=inventory_.complete&&inventory_.count?KinectSensorState::Waiting:KinectSensorState::Unavailable;
        if(first&&inventory_.complete&&inventory_.count==1&&inventory_.entries[0].ready) {
            selected_=1;state_=KinectSensorState::Initializing;
        }
    }
public:
    // Capture before the SDK enumeration, under the same selector mutex as
    // Select. This contains no connection ID, only the pending opaque route.
    struct InventoryObservation {
        std::array<char,32> epoch{};
        std::size_t slot=0;
        bool operator==(const InventoryObservation& other) const {return slot==other.slot&&epoch==other.epoch;}
    };
    InventoryObservation BeginInventoryObservation() const {
        InventoryObservation observation;
        if(Pending()&&KinectOpaqueHex(epoch_,32)&&selected_&&selected_<=inventory_.count) {
            std::copy(epoch_.begin(),epoch_.end(),observation.epoch.begin());
            observation.slot=selected_;
        }
        return observation;
    }
    // Only the acquisition worker observes/commits; commands can queue a
    // choice while the SDK enumeration is outside the lock. A scan that began
    // before that choice must neither commit nor retire it. Retry a fresh scan.
    // Stop removes Pending, and Observe ignores the stopped lifecycle.
    std::wstring CompleteInventoryObservation(const InventoryObservation& begun,KinectInventory next,std::string epoch) {
        if(Pending()) {
            if(!begun.slot||!(begun==BeginInventoryObservation()))return {};
            return CommitPending(std::move(next),std::move(epoch));
        }
        Observe(std::move(next),std::move(epoch));return {};
    }
    KinectSensorState State() const {return state_;}
    bool Active() const {return state_==KinectSensorState::Active;}
    KinectActiveRoute ActiveRoute() const {
        KinectActiveRoute route;
        if(Active()&&KinectOpaqueHex(epoch_,32)&&selected_&&selected_<=inventory_.count) {
            std::copy(epoch_.begin(),epoch_.end(),route.epoch.begin());
            route.slot=selected_;
        }
        return route;
    }
    bool Pending() const {return state_==KinectSensorState::Initializing&&!committed_;}
    bool CanFinish() const {return state_==KinectSensorState::Initializing&&committed_;}
    bool NeedsEpoch(const KinectInventory& next) const {return epoch_.empty()||!SameKinectInventory(inventory_,next);}
    void Observe(KinectInventory next,std::string epoch) {
        if(committed_||Pending()||state_==KinectSensorState::Stopped)return;
        const bool first=!seen_;seen_=true;
        if(!first&&!NeedsEpoch(next))return;
        Update(std::move(next),std::move(epoch),first);
    }
    KinectSelectResult Select(std::string_view epoch,std::size_t slot) {
        if(!KinectOpaqueHex(epoch,32)||slot<1||slot>kMaxKinectSensors)return KinectSelectResult::Invalid;
        if(epoch_.empty()||epoch!=epoch_)return KinectSelectResult::Stale;
        if(state_==KinectSensorState::Unavailable)return KinectSelectResult::Unavailable;
        if(state_!=KinectSensorState::Waiting)return KinectSelectResult::Locked;
        if(slot>inventory_.count)return KinectSelectResult::Invalid;
        if(!inventory_.entries[slot-1].ready)return KinectSelectResult::Unavailable;
        selected_=slot;state_=KinectSensorState::Initializing;return KinectSelectResult::Queued;
    }
    std::wstring CommitPending(KinectInventory next,std::string changedEpoch) {
        if(!Pending())return {};
        if(NeedsEpoch(next)) {Update(std::move(next),std::move(changedEpoch),false);return {};}
        if(!selected_||selected_>inventory_.count||!inventory_.entries[selected_-1].ready)return {};
        committed_=true;
        return inventory_.entries[selected_-1].id;
    }
    void Finish(bool ok) {
        if(!committed_||state_!=KinectSensorState::Initializing)return;
        state_=ok?KinectSensorState::Active:KinectSensorState::Failed;
        if(!ok){inventory_.entries[selected_-1].ready=false;inventory_.entries[selected_-1].reason=KinectSensorReason::Unknown;}
    }
    void Disconnect() {
        if(!committed_||state_!=KinectSensorState::Active)return;
        state_=KinectSensorState::Disconnected;inventory_.entries[selected_-1].ready=false;inventory_.entries[selected_-1].reason=KinectSensorReason::Unknown;
    }
    void Stop() {if(state_!=KinectSensorState::Disconnected&&state_!=KinectSensorState::Failed)state_=KinectSensorState::Stopped;}
    std::string Format(std::string_view nonce,bool detailed=false) const {
        if(!KinectOpaqueHex(nonce,16)||epoch_.empty())return "ERROR:kinect-unavailable";
        std::string reply=std::string(detailed?"KINECT_SENSORS_V2:":"KINECT_SENSORS_V1:")+std::string(nonce)+","+epoch_+","+KinectStateName(state_)+","+
            std::to_string(selected_)+","+std::to_string(inventory_.count);
        for(std::size_t i=0;i<inventory_.count;++i)
            reply+=","+std::to_string(i+1)+":"+(inventory_.entries[i].ready?"READY":detailed?KinectReasonName(inventory_.entries[i].reason):"UNAVAILABLE");
        return reply;
    }
};
enum class KinectOpenResult { Ready,OpenFailed,IdentityMismatch,InitializeFailed,PostInitializeMismatch };
// Also called immediately before publishing ACTIVE and on each runtime health
// poll. Readiness is an observation, not an atomic guarantee against unplug.
template<class Api>
bool KinectReadyForOwnedActions(Api& api,typename Api::Handle sensor,const std::wstring& chosen) {
    return sensor && ValidKinectConnectionId(chosen) && api.MatchesReady(sensor,chosen);
}
// Injectable ownership seam: no other interface is initialized when selected
// identity fails. SDK-specific setup/fallback stays on the same returned handle.
template<class Api>
auto OpenChosenKinect(Api& api,const std::wstring& chosen,KinectOpenResult& result) -> typename Api::Handle {
    result=KinectOpenResult::OpenFailed;
    if(!ValidKinectConnectionId(chosen))return {};
    auto sensor=api.OpenById(chosen);
    if(!sensor)return {};
    if(!KinectReadyForOwnedActions(api,sensor,chosen)) {
        result=KinectOpenResult::IdentityMismatch;api.Release(sensor);return {};
    }
    if(!api.Initialize(sensor)) {
        result=KinectOpenResult::InitializeFailed;api.Release(sensor);return {};
    }
    if(!KinectReadyForOwnedActions(api,sensor,chosen)) {
        result=KinectOpenResult::PostInitializeMismatch;api.Shutdown(sensor);api.Release(sensor);return {};
    }
    result=KinectOpenResult::Ready;return sensor;
}
inline std::string FormatKinectSelection(const KinectSelectionCommand& cmd,KinectSelectResult result) {
    if(!KinectOpaqueHex(cmd.nonce,16)||!KinectOpaqueHex(cmd.epoch,32))return "ERROR:invalid-command";
    return "KINECT_SELECT_V1:"+std::string(cmd.nonce)+","+std::string(cmd.epoch)+","+KinectSelectName(result);
}
} // namespace vrfusion
