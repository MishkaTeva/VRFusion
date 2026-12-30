#pragma once
#include "kinect_body_selection.h"
#include "kinect_joint_shadow.h"
#include "kinect_frame_budget.h"
#include <array>
#include <limits>
#include <string>

namespace vrfusion {
// Single-thread writer; publish one coherent copy to the local reader. No SDK IDs,
// poses, device names, timestamps, profile writes, or action authorization.
enum class KinectInit { NotStarted, Starting, EnumerateFailed, NoSensor, CreateFailed, InitializeFailed, Running, Stopped };
enum class KinectEnable { NotAttempted, EventMissing, Failed, Enabled };
enum class KinectConnection { Unknown, Connected, Disconnected, Other };
enum class KinectAcquisition { None, Timeout, WaitFailed, ReadFailed, Frame };
struct KinectDiagnostic {
    KinectInit init=KinectInit::NotStarted;
    KinectEnable enable=KinectEnable::NotAttempted;
    KinectConnection connection=KinectConnection::Unknown;
    KinectAcquisition acquisition=KinectAcquisition::None;
    KinectSelectionState selection=KinectSelectionState::Waiting;
    KinectSelectionOutcome outcome=KinectSelectionOutcome::None;
    KinectSelectionTerminal terminal=KinectSelectionTerminal::None;
    int tracked=-1, positionOnly=-1, invalidId=-1, matches=-1;
    uint64_t lastPoll=0, lastFrame=0, lastAccept=0;
    KinectJointShadowSnapshot jointShadow{};
    KinectBudgetSnapshot budget{};
    uint32_t frames=0,timeouts=0,waitFailed=0,readFailed=0,enableFailed=0;
    std::array<uint32_t,9> outcomes{};
    static void Inc(uint32_t& n) {if(n!=(std::numeric_limits<uint32_t>::max)())++n;}
    void Enable(KinectEnable value) {
        enable=value;
        if(value==KinectEnable::EventMissing||value==KinectEnable::Failed)Inc(enableFailed);
    }
    void Acquisition(KinectAcquisition value,uint64_t now) {
        acquisition=value;
        switch(value) {
        case KinectAcquisition::Timeout:Inc(timeouts);break;
        case KinectAcquisition::WaitFailed:Inc(waitFailed);break;
        case KinectAcquisition::ReadFailed:Inc(readFailed);break;
        case KinectAcquisition::Frame:Inc(frames);lastFrame=now;break;
        default:break;
        }
    }
    void Selection(const KinectBodySelection& selector) {
        selection=selector.SelectionState();terminal=selector.Terminal();
    }
    void Observe(const KinectBodySelection& selector,int trackedCount,int positionOnlyCount,int invalidIdCount,bool accepted,uint64_t now) {
        Selection(selector);outcome=selector.Outcome();tracked=trackedCount;positionOnly=positionOnlyCount;invalidId=invalidIdCount;matches=selector.LastMatchCount();
        Inc(outcomes[static_cast<std::size_t>(outcome)]);
        if(accepted)lastAccept=now;
    }
    static uint64_t Age(uint64_t stamp,uint64_t now) {
        return !stamp||now<stamp||now-stamp>=99999?99999:now-stamp;
    }
    // Independent one-shot policy observation, never measured FPS or authority.
    std::string FormatBudget(uint64_t now,bool active) const {
        constexpr const char* unknown="KINECT_BUDGET_V1:STATE=unknown";
        if(!active||init!=KinectInit::Running||enable!=KinectEnable::Enabled||
            connection!=KinectConnection::Connected||acquisition!=KinectAcquisition::Frame||
            !budget.valid||now<budget.sampledAtMs||now-budget.sampledAtMs>=150) return unknown;
        const char* tier=nullptr;
        switch(budget.tier){
        case AuxiliaryRateTier::Full30Hz:tier="full";break;
        case AuxiliaryRateTier::Half15Hz:tier="half";break;
        case AuxiliaryRateTier::Low10Hz:tier="low";break;
        }
        if(!tier)return unknown;
        return std::string("KINECT_BUDGET_V1:STATE=observed;TIER=")+tier+
            ";AGE_MS="+std::to_string(now-budget.sampledAtMs);
    }
    std::string Format(uint64_t now,bool maskFresh=false) const {
        static constexpr const char* initNames[]={"not_started","starting","enumerate_failed","no_sensor","create_failed","initialize_failed","running","stopped"};
        static constexpr const char* enableNames[]={"not_attempted","event_missing","failed","enabled"};
        static constexpr const char* connectionNames[]={"unknown","connected","disconnected","other"};
        static constexpr const char* acquisitionNames[]={"none","timeout","wait_failed","read_failed","frame"};
        static constexpr const char* selectionNames[]={"waiting","selected","reselect_required"};
        static constexpr const char* outcomeNames[]={"none","selected","empty","ambiguous","invalid_id","foreign","duplicate","invalid_clock","terminal"};
        static constexpr const char* terminalNames[]={"none","gap","invalid_clock","disconnect"};
        std::string reply=std::string("KINECT_DIAG_V1:INIT=")+initNames[static_cast<std::size_t>(init)]+
            ";ENABLE="+enableNames[static_cast<std::size_t>(enable)]+";CONNECTION="+connectionNames[static_cast<std::size_t>(connection)]+
            ";ACQUIRE="+acquisitionNames[static_cast<std::size_t>(acquisition)]+";SELECT="+selectionNames[static_cast<std::size_t>(selection)]+
            ";LAST_OUTCOME="+outcomeNames[static_cast<std::size_t>(outcome)]+";TERMINAL="+terminalNames[static_cast<std::size_t>(terminal)];
        const auto add=[&](const char* key,auto value){reply+=";"+std::string(key)+"="+std::to_string(value);};
        add("LAST_TRACKED",tracked);add("LAST_POSITION_ONLY",positionOnly);add("LAST_INVALID_ID",invalidId);
        add("LAST_MATCHES",matches);add("FBT_MASK_FRESH",maskFresh?1:0);add("POLL_AGE_MS",Age(lastPoll,now));
        add("FRAME_AGE_MS",Age(lastFrame,now));add("ACCEPT_AGE_MS",Age(lastAccept,now));
        add("FRAMES",frames);add("WAIT_TIMEOUT",timeouts);add("WAIT_FAILED",waitFailed);add("READ_FAILED",readFailed);add("ENABLE_FAILED",enableFailed);
        static constexpr const char* counters[]={"NONE","SELECTED","EMPTY","AMBIGUOUS","INVALID_ID","FOREIGN","DUPLICATE","INVALID_CLOCK","BLOCKED"};
        for(std::size_t i=1;i<outcomes.size();++i)add(counters[i],outcomes[i]);
        return reply;
    }
};
// Independent, category-only snapshot of the last lifecycle SDK call. Enter
// before invoking native code, complete only after it returns. A long entering
// age identifies where observations stopped, not why a native call is stalled.
enum class KinectSdkPhase { None,InventoryCount,InventoryCreate,InventoryId,InventoryStatus,InventoryRelease,InventoryFinalCount,
    OpenById,SelectedId,SelectedStatus,InitializeFull,InitializeSkeleton,EnableSkeleton,OpenColor,OpenDepth,
    PreIrId,PreIrStatus,IrOn,FinalReadyId,FinalReadyStatus,RuntimeReadyId,RuntimeReadyStatus,
    CleanupReadyId,CleanupReadyStatus,IrOff,WorkerJoin,Shutdown,Release,Stopped };
enum class KinectSdkPhaseStatus { None,Entering,Complete,Error };
struct KinectSdkPhaseSnapshot {
    KinectSdkPhase phase=KinectSdkPhase::None;
    KinectSdkPhaseStatus status=KinectSdkPhaseStatus::None;
    KinectSdkPhase lastError=KinectSdkPhase::None;
    uint64_t entered=0,updated=0,lastErrorAt=0;
    uint32_t calls=0;
    void Enter(KinectSdkPhase next,uint64_t now) {
        phase=next;status=KinectSdkPhaseStatus::Entering;entered=updated=now;KinectDiagnostic::Inc(calls);
    }
    void Complete(bool ok,uint64_t now) {
        if(status!=KinectSdkPhaseStatus::Entering)return;
        status=ok?KinectSdkPhaseStatus::Complete:KinectSdkPhaseStatus::Error;updated=now;
        if(!ok){lastError=phase;lastErrorAt=now;}
    }
    void Stopped(uint64_t now) {
        phase=KinectSdkPhase::Stopped;status=KinectSdkPhaseStatus::Complete;entered=updated=now;
    }
    std::string Format(uint64_t now) const {
        static constexpr const char* names[]={"none","inventory_count","inventory_create","inventory_id","inventory_status","inventory_release","inventory_final_count",
            "open_by_id","selected_id","selected_status","initialize_full","initialize_skeleton","enable_skeleton","open_color","open_depth",
            "pre_ir_id","pre_ir_status","ir_on","final_ready_id","final_ready_status","runtime_ready_id","runtime_ready_status",
            "cleanup_ready_id","cleanup_ready_status","ir_off","worker_join","shutdown","release","stopped"};
        static constexpr const char* statuses[]={"none","entering","complete","error"};
        return std::string(";PHASE=")+names[static_cast<std::size_t>(phase)]+";PHASE_STATUS="+statuses[static_cast<std::size_t>(status)]+
            ";PHASE_AGE_MS="+std::to_string(KinectDiagnostic::Age(entered,now))+
            ";PHASE_UPDATE_AGE_MS="+std::to_string(KinectDiagnostic::Age(updated,now))+";PHASE_CALLS="+std::to_string(calls)+
            ";PHASE_LAST_ERROR="+names[static_cast<std::size_t>(lastError)]+";PHASE_LAST_ERROR_AGE_MS="+std::to_string(KinectDiagnostic::Age(lastErrorAt,now));
    }
};
} // namespace vrfusion
