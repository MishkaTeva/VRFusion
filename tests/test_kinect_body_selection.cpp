#include "../driver_vrfusion/src/kinect_body_selection.h"
#include "../driver_vrfusion/src/kinect_smoothing.h"
#include "../driver_vrfusion/src/kinect_pair_cadence.h"
#include "../driver_vrfusion/src/kinect_diagnostic.h"
#include "../driver_vrfusion/src/driver_command_dispatch.h"
#include <cassert>
#include <cstdio>
#include <limits>

namespace {
using vrfusion::KinectBodySelection;
using Body=vrfusion::KinectBodyCandidate;
using Frame=std::array<Body,6>;
constexpr Body a{true,123},b{true,456},invalid{true,0},absent{};
void Check(vrfusion::KinectBodyDecision d,std::optional<std::size_t> index,bool invalidate=false) {
    assert(d.index==index&&d.invalidate==invalidate);
}
void InitialAmbiguityAndReorder() {
    KinectBodySelection s;
    Check(s.Observe(Frame{a,b},10),std::nullopt);
    Check(s.Observe(Frame{a,a},20),std::nullopt);
    Check(s.Observe(Frame{invalid},30),std::nullopt);
    Check(s.Observe(Frame{invalid,a},40),std::nullopt);
    Check(s.Observe(Frame{absent,a},0),std::nullopt); // missing clock cannot bind
    Check(s.Observe(Frame{absent,a},50),1);
    Check(s.Observe(Frame{b,absent,a},80),2);
    Check(s.Observe(Frame{a,b},110),0);
    Check(s.Observe(Frame{b,absent,absent,a},140),3);
    // Position-only/untracked slots do not qualify as a tracked body.
    Check(s.Observe(Frame{Body{false,a.id},b},150),std::nullopt,true);
    Check(s.Observe(Frame{Body{false,b.id},a},160),1);
}
void ForeignAndTemporaryOcclusion() {
    KinectBodySelection s;Check(s.Observe(Frame{a},100),0);
    Check(s.Observe(Frame{},130),std::nullopt); // existing brief no-body grace
    Check(s.Observe(Frame{b},160),std::nullopt,true); // neutral immediately, never b
    Check(s.Observe(Frame{invalid},180),std::nullopt,true);
    Check(s.Observe(Frame{a,a},200),std::nullopt,true); // ambiguous matching identity
    Check(s.Observe(Frame{b,a},220),1); // only same selected ID may resume before timeout
    Check(s.Observe(Frame{b},300),std::nullopt,true);
    Check(s.Observe(Frame{b,absent,a},1000),2);
}
void ExactTimeoutAndNoAutoReselect() {
    KinectBodySelection s;Check(s.Observe(Frame{a},100),0);
    assert(!s.Expire(1249));
    Check(s.Observe(Frame{b},1249),std::nullopt,true); // foreign never renews timer
    assert(s.Expire(1250));
    Check(s.Observe(Frame{a},1250),std::nullopt,true); // ID may be reused after gap
    Check(s.Observe(Frame{b},1300),std::nullopt,true);
    // The only reset here is constructing a new SDK/driver session selection.
    KinectBodySelection replacement;Check(replacement.Observe(Frame{b},1300),0);
    KinectBodySelection same;Check(same.Observe(Frame{a},100),0);
    Check(same.Observe(Frame{a},1249),0); // strict inside boundary renews original
    assert(!same.Expire(2398));assert(same.Expire(2399));
    KinectBodySelection direct;Check(direct.Observe(Frame{a},100),0);
    Check(direct.Observe(Frame{a},1250),std::nullopt,true); // before processing late frame
}
void BackwardsAndSdkDisconnect() {
    KinectBodySelection s;Check(s.Observe(Frame{a},100),0);
    Check(s.Observe(Frame{a},99),std::nullopt,true);
    Check(s.Observe(Frame{a},101),std::nullopt,true);
    KinectBodySelection d;assert(!d.Disconnect()); // no selected identity yet
    Check(d.Observe(Frame{a},100),0);assert(d.Disconnect());
    Check(d.Observe(Frame{a},101),std::nullopt,true); // reconnect same SDK ID no regrant
    Check(d.Observe(Frame{b},102),std::nullopt,true);
    KinectBodySelection zero;Check(zero.Observe(Frame{a},100),0);assert(zero.Expire(0));
    KinectBodySelection top;
    const auto max=std::numeric_limits<std::uint64_t>::max();
    Check(top.Observe(Frame{a},max-1150),0);assert(!top.Expire(max-1));assert(top.Expire(max));
}
void RollbackDuringGrace() {
    using namespace vrfusion;
    for (const Frame& missed : {Frame{},Frame{b},Frame{a,a},Frame{invalid}}) {
        KinectBodySelection s;
        Check(s.Observe(Frame{a},100),0);
        Check(s.Observe(missed,300),std::nullopt,missed[0].tracked);
        // The rejected frame advances the clock, but cannot renew the body.
        Check(s.Observe(Frame{a},299),std::nullopt,true);
        assert(s.Terminal()==KinectSelectionTerminal::InvalidClock);
        Check(s.Observe(Frame{a},301),std::nullopt,true);
        assert(s.Disconnect()&&s.Terminal()==KinectSelectionTerminal::InvalidClock);

        KinectBodySelection grace;
        Check(grace.Observe(Frame{a},100),0);
        Check(grace.Observe(missed,1249),std::nullopt,missed[0].tracked);
        assert(grace.Expire(1250)&&grace.Terminal()==KinectSelectionTerminal::Gap);
    }
    KinectBodySelection poll;
    Check(poll.Observe(Frame{a},100),0);
    assert(!poll.Expire(350));
    assert(poll.Expire(349)&&poll.Terminal()==KinectSelectionTerminal::InvalidClock);
    KinectBodySelection sameTick;
    Check(sameTick.Observe(Frame{a},100),0);
    assert(!sameTick.Expire(200));
    Check(sameTick.Observe(Frame{b,a},200),1);
    assert(!sameTick.Expire(1349)&&sameTick.Expire(1350));
}
bool RegressedBodyCannotFeedDepth() {
    using namespace vrfusion;
    KinectBodySelection s;
    DepthPairWindow pair;
    KinectActiveRoute route;
    route.slot=1;route.epoch.fill('a');
    Check(s.Observe(Frame{a},100),0);
    assert(pair.Skeleton(route,a.id,0,false,900,100));
    assert(pair.Depth(route,0,false,901,101));
    Check(s.Observe(Frame{b},300),std::nullopt,true);
    pair.Reset();
    // Both SDK clocks increase, yet the host clock moved back after loss.
    // Only selected skeletons may start a fresh metadata pair.
    const auto d=s.Observe(Frame{a},299);
    if(d.index)pair.Skeleton(route,a.id,0,false,1000,299);
    const bool paired=pair.Depth(route,0,false,1001,300);
    return !paired&&!d.index&&d.invalidate&&s.Terminal()==KinectSelectionTerminal::InvalidClock;
}
void DiagnosticsOnly() {
    using namespace vrfusion;
    KinectBodySelection selector;
    KinectDiagnostic diag;
    const auto observe=[&](Frame frame,int count,uint64_t now) {
        diag.Acquisition(KinectAcquisition::Frame,now);
        const auto d=selector.Observe(frame,now);
        int invalidCount=0;for(auto body:frame)if(body.tracked&&body.id==0)++invalidCount;
        diag.Observe(selector,count,count==0?1:0,invalidCount,d.index.has_value(),now);
        return d;
    };
    assert(diag.Format(90).find("FRAME_AGE_MS=99999")!=std::string::npos);
    diag.init=KinectInit::Running;diag.connection=KinectConnection::Connected;
    diag.Enable(KinectEnable::EventMissing);diag.Enable(KinectEnable::Failed);diag.Enable(KinectEnable::Enabled);
    assert(diag.enableFailed==2&&diag.enable==KinectEnable::Enabled);
    Check(observe(Frame{},0,10),std::nullopt);assert(diag.outcome==KinectSelectionOutcome::Empty&&diag.matches==-1&&diag.positionOnly==1);
    Check(observe(Frame{a,b},2,20),std::nullopt);assert(diag.outcome==KinectSelectionOutcome::Ambiguous);
    Check(observe(Frame{invalid},1,30),std::nullopt);assert(diag.outcome==KinectSelectionOutcome::InvalidId&&diag.invalidId==1);
    Check(observe(Frame{a},1,0),std::nullopt);assert(diag.outcome==KinectSelectionOutcome::InvalidClock);
    Check(observe(Frame{a},1,100),0);assert(diag.lastAccept==100&&diag.selection==KinectSelectionState::Selected);
    Check(observe(Frame{b},1,200),std::nullopt,true);assert(diag.outcome==KinectSelectionOutcome::Foreign&&diag.matches==0);
    Check(observe(Frame{a,a},2,300),std::nullopt,true);assert(diag.outcome==KinectSelectionOutcome::Duplicate&&diag.matches==2);
    Check(observe(Frame{b,a},2,400),1);assert(diag.outcome==KinectSelectionOutcome::Selected&&diag.matches==1&&diag.lastAccept==400);
    diag.Acquisition(KinectAcquisition::Timeout,0);diag.Acquisition(KinectAcquisition::WaitFailed,0);diag.Acquisition(KinectAcquisition::ReadFailed,0);
    assert(diag.frames==8&&diag.lastFrame==400&&diag.timeouts==1&&diag.waitFailed==1&&diag.readFailed==1);
    assert(!selector.Expire(1549));assert(selector.Expire(1550));diag.Selection(selector);
    assert(diag.selection==KinectSelectionState::ReselectRequired&&diag.terminal==KinectSelectionTerminal::Gap);
    assert(selector.Disconnect()); // first terminal cause remains unchanged
    Check(observe(Frame{a},1,1551),std::nullopt,true);assert(diag.outcome==KinectSelectionOutcome::Terminal&&diag.terminal==KinectSelectionTerminal::Gap);
    diag.lastPoll=1552;
    const auto reply=diag.Format(1560,true);
    for(auto field:{"INIT=running","ENABLE=enabled","CONNECTION=connected","ACQUIRE=frame","SELECT=reselect_required","LAST_OUTCOME=terminal","TERMINAL=gap","LAST_TRACKED=1","LAST_POSITION_ONLY=0","LAST_INVALID_ID=0","LAST_MATCHES=-1","FBT_MASK_FRESH=1","POLL_AGE_MS=8","FRAME_AGE_MS=9","ACCEPT_AGE_MS=1160","FRAMES=9","WAIT_TIMEOUT=1","WAIT_FAILED=1","READ_FAILED=1","ENABLE_FAILED=2","SELECTED=2","EMPTY=1","AMBIGUOUS=1","INVALID_ID=1","FOREIGN=1","DUPLICATE=1","INVALID_CLOCK=1","BLOCKED=1"})
        assert(reply.find(field)!=std::string::npos);
    assert(reply.find("123")==std::string::npos&&reply.find("456")==std::string::npos);
    assert(KinectDiagnostic::Age(0,100)==99999&&KinectDiagnostic::Age(101,100)==99999&&KinectDiagnostic::Age(1,100000)==99999);
    KinectBodySelection disconnect;Check(disconnect.Observe(Frame{a},100),0);assert(disconnect.Disconnect());
    assert(disconnect.Terminal()==KinectSelectionTerminal::Disconnect);assert(disconnect.Expire(10000));assert(disconnect.Terminal()==KinectSelectionTerminal::Disconnect);
    KinectBodySelection backwards;Check(backwards.Observe(Frame{a},100),0);assert(backwards.Expire(99));assert(backwards.Terminal()==KinectSelectionTerminal::InvalidClock);
    const auto max=(std::numeric_limits<uint32_t>::max)();
    diag.frames=diag.timeouts=diag.waitFailed=diag.readFailed=diag.enableFailed=max;diag.outcomes.fill(max);
    diag.Acquisition(KinectAcquisition::Frame,2000);diag.Acquisition(KinectAcquisition::Timeout,0);
    diag.Acquisition(KinectAcquisition::WaitFailed,0);diag.Acquisition(KinectAcquisition::ReadFailed,0);diag.Enable(KinectEnable::Failed);
    diag.Observe(selector,1,0,0,false,2000);
    assert(diag.frames==max&&diag.timeouts==max&&diag.waitFailed==max&&diag.readFailed==max&&diag.enableFailed==max&&diag.outcomes.back()==max);
    assert(diag.Format(2000).size()<1024);
    const auto shadow=ParseDriverCommand("GET_JOINT_CONFIDENCE");
    assert(shadow.Is(DriverCommandKind::GET_JOINT_CONFIDENCE)&&shadow.loopbackOnly&&!RequiresActiveKinectSensor(shadow));
    for(auto bad:{"GET_JOINT_CONFIDENCE 1","GET_JOINT_CONFIDENCE ","GET_JOINT_CONFIDENCE\n","get_joint_confidence","GET_JOINT_CONFIDENCE_EXTRA"})
        assert(!ParseDriverCommand(bad).valid);
    const auto budgetRoute=ParseDriverCommand("GET_KINECT_BUDGET");
    assert(budgetRoute.Is(DriverCommandKind::GET_KINECT_BUDGET)&&budgetRoute.loopbackOnly&&!RequiresActiveKinectSensor(budgetRoute));
    for(auto bad:{"GET_KINECT_BUDGET 1","GET_KINECT_BUDGET ","GET_KINECT_BUDGET\n","get_kinect_budget","GET_KINECT_BUDGET_EXTRA"})
        assert(!ParseDriverCommand(bad).valid);
    KinectDiagnostic budgetDiag;
    constexpr const char* unknown="KINECT_BUDGET_V1:STATE=unknown";
    assert(budgetDiag.FormatBudget(0,true)==unknown);
    budgetDiag.init=KinectInit::Running;
    budgetDiag.enable=KinectEnable::Enabled;
    budgetDiag.connection=KinectConnection::Connected;
    budgetDiag.acquisition=KinectAcquisition::Frame;
    KinectFrameBudget budget;
    budget.ObserveSkeletonWorkMs(0,20);
    budget.ObserveSkeletonWorkMs(33,20);
    budget.ObserveSkeletonWorkMs(66,20);
    budgetDiag.budget=budget.Snapshot();
    assert(budgetDiag.FormatBudget(66,true)=="KINECT_BUDGET_V1:STATE=observed;TIER=half;AGE_MS=0");
    assert(budgetDiag.FormatBudget(215,true)=="KINECT_BUDGET_V1:STATE=observed;TIER=half;AGE_MS=149");
    assert(budgetDiag.FormatBudget(216,true)==unknown&&budgetDiag.FormatBudget(65,true)==unknown);
    assert(budgetDiag.FormatBudget(66,false)==unknown);
    budget.InterruptSkeletonWork();budgetDiag.budget=budget.Snapshot();
    assert(budgetDiag.FormatBudget(67,true)==unknown);
    budget.ObserveSkeletonWorkMs(99,20);budgetDiag.budget=budget.Snapshot();
    assert(budgetDiag.FormatBudget(99,true)=="KINECT_BUDGET_V1:STATE=observed;TIER=half;AGE_MS=0");
    budgetDiag.connection=KinectConnection::Disconnected;
    assert(budgetDiag.FormatBudget(99,true)==unknown);
    const auto route=ParseDriverCommand("GET_KINECT_DIAG");assert(route.Is(DriverCommandKind::GET_KINECT_DIAG)&&route.loopbackOnly);
    for(auto bad:{"GET_KINECT_DIAG 1","GET_KINECT_DIAG ","GET_KINECT_DIAG\n"," GET_KINECT_DIAG","get_kinect_diag","GET_KINECT_DIAG_EXTRA"})
        assert(!ParseDriverCommand(bad).valid);
}
// Shared SDK-shaped fixture, with explicit raw metadata and mutable positions.
struct SmoothVector { float x=0,y=0,z=0,w=0; };
struct SmoothBody {
    uint32_t eTrackingState=0,dwTrackingID=0,dwEnrollmentIndex=0,dwUserIndex=0,dwQualityFlags=0;
    uint32_t eSkeletonPositionTrackingState[3]{};
    SmoothVector Position{},SkeletonPositions[3]{};
};
struct SmoothFrame {
    struct { int64_t QuadPart=1; } liTimeStamp;
    uint32_t dwFrameNumber=1,dwFlags=0;
    SmoothVector vFloorClipPlane{},vNormalToGravity{};
    SmoothBody SkeletonData[6]{};
};
void SmoothingTransaction() {
    using namespace vrfusion;
    SmoothFrame raw;
    raw.vFloorClipPlane.x=std::numeric_limits<float>::quiet_NaN();
    raw.SkeletonData[0].eTrackingState=2;
    raw.SkeletonData[0].dwTrackingID=123;
    raw.SkeletonData[0].eSkeletonPositionTrackingState[0]=2;
    raw.SkeletonData[0].SkeletonPositions[0].x=0.1f;
    SmoothFrame working=raw;
    KinectSdkSmoothing mode;
    int calls=0;
    const auto run=[&](float requested,int mutation) {
        working=raw;
        return mode.Observe(requested,[&](float amount){
            return ApplyKinectSdkSmoothing(raw,working,amount,[&](auto& f,float sm){
                assert(sm>0.0f&&sm<=0.9f);
                ++calls;
                f.SkeletonData[0].SkeletonPositions[0].x=0.2f;
                f.SkeletonData[0].Position.x=0.3f;
                switch(mutation){
                    case 1:return false; // partial in/out write then SDK error
                    case 2:++f.liTimeStamp.QuadPart;break;
                    case 3:++f.dwFrameNumber;break;
                    case 4:++f.dwFlags;break;
                    case 5:f.vFloorClipPlane.x=0;break;
                    case 6:f.vNormalToGravity.w=1;break;
                    case 7:f.SkeletonData[0].eTrackingState=0;break;
                    case 8:++f.SkeletonData[0].dwTrackingID;break;
                    case 9:++f.SkeletonData[0].dwEnrollmentIndex;break;
                    case 10:++f.SkeletonData[0].dwUserIndex;break;
                    case 11:++f.SkeletonData[0].dwQualityFlags;break;
                    case 12:f.SkeletonData[0].eSkeletonPositionTrackingState[0]=1;break;
                    case 13:f.SkeletonData[5].eTrackingState=2;f.SkeletonData[5].dwTrackingID=123;break;
                }
                return true;
            });
        });
    };
    auto d=run(0.35f,0);
    assert(d.enabled&&!d.modeChanged&&working.SkeletonData[0].SkeletonPositions[0].x==0.2f);
    assert(working.SkeletonData[0].Position.x==0.3f&&SameKinectSmoothingMetadata(raw,working));
    for(int mutation=1;mutation<=13;++mutation){
        d=run(0.35f,mutation);
        assert(!d.enabled&&d.modeChanged==(mutation==1));
        assert(SameKinectSmoothingMetadata(raw,working));
        assert(working.SkeletonData[0].SkeletonPositions[0].x==0.1f&&working.SkeletonData[0].Position.x==0.0f);
    }
    const int before=calls;
    d=run(0.f,0);assert(!d.enabled&&!d.modeChanged&&calls==before);
    d=run(0.35f,0);assert(d.enabled&&d.modeChanged);
    d=run(0.f,0);assert(!d.enabled&&d.modeChanged&&calls==before+1);
}
void SdkPhaseDiagnostics() {
    using namespace vrfusion;
    KinectSdkPhaseSnapshot p;
    assert(p.Format(100).find("PHASE=none;PHASE_STATUS=none;PHASE_AGE_MS=99999")!=std::string::npos);
    p.Enter(KinectSdkPhase::InitializeFull,100);
    auto s=p.Format(151);assert(s.find("PHASE=initialize_full;PHASE_STATUS=entering;PHASE_AGE_MS=51;PHASE_UPDATE_AGE_MS=51;PHASE_CALLS=1")!=std::string::npos);
    assert(p.Format(100100).find("PHASE_AGE_MS=99999")!=std::string::npos);
    p.Complete(false,200);s=p.Format(210);
    assert(s.find("PHASE_STATUS=error;PHASE_AGE_MS=110;PHASE_UPDATE_AGE_MS=10")!=std::string::npos);
    assert(s.find("PHASE_LAST_ERROR=initialize_full;PHASE_LAST_ERROR_AGE_MS=10")!=std::string::npos);
    p.Enter(KinectSdkPhase::InitializeSkeleton,220);p.Complete(true,230);
    s=p.Format(240);assert(s.find("PHASE_STATUS=complete;PHASE_AGE_MS=20;PHASE_UPDATE_AGE_MS=10;PHASE_CALLS=2")!=std::string::npos);
    assert(s.find("PHASE_LAST_ERROR=initialize_full")!=std::string::npos);
    p.Enter(KinectSdkPhase::WorkerJoin,250);assert(p.Format(300).find("PHASE=worker_join;PHASE_STATUS=entering")!=std::string::npos);
    p.Complete(true,310);p.Stopped(320);s=p.Format(330);
    assert(s.find("PHASE=stopped;PHASE_STATUS=complete;PHASE_AGE_MS=10;PHASE_UPDATE_AGE_MS=10;PHASE_CALLS=3")!=std::string::npos);
    assert(s.find("PHASE_LAST_ERROR=initialize_full;PHASE_LAST_ERROR_AGE_MS=130")!=std::string::npos);
    p.calls=(std::numeric_limits<uint32_t>::max)();p.Enter(KinectSdkPhase::FinalReadyStatus,400);
    assert(p.calls==(std::numeric_limits<uint32_t>::max)());assert(p.Format(399).find("PHASE_AGE_MS=99999")!=std::string::npos);
    KinectDiagnostic diag;diag.frames=diag.timeouts=diag.waitFailed=diag.readFailed=diag.enableFailed=p.calls;diag.outcomes.fill(p.calls);
    assert((diag.Format(500)+p.Format(500)).size()<1024);
}
}
int main() {
    InitialAmbiguityAndReorder();ForeignAndTemporaryOcclusion();
    ExactTimeoutAndNoAutoReselect();BackwardsAndSdkDisconnect();
    if(!RegressedBodyCannotFeedDepth()) {
        std::puts("FAIL: selected body admitted after host clock rollback during loss");
        return 1;
    }
    RollbackDuringGrace();DiagnosticsOnly();SdkPhaseDiagnostics();SmoothingTransaction();
    std::puts("KINECT_BODY_SELECTION_PASS (9 groups, including failed SDK smoothing transaction)");
}
