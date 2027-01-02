#include "../driver_vrfusion/src/driver_command_dispatch.h"
#include <cassert>
#include <cstdio>
#include <initializer_list>
#include <vector>

namespace {
using namespace vrfusion;
constexpr auto e1="11111111111111111111111111111111";
constexpr auto e2="22222222222222222222222222222222";
constexpr auto e3="33333333333333333333333333333333";
constexpr auto nonce="1234567890abcdef";
KinectInventory Inventory(std::initializer_list<KinectSensorEntry> entries) {
    KinectInventory i;i.complete=true;i.count=entries.size();
    if(i.count<=kMaxKinectSensors)std::copy(entries.begin(),entries.end(),i.entries.begin());
    return NormalizeKinectInventory(std::move(i));
}
void SelectionLifecycle() {
    const auto one=Inventory({{L"private-A",true}});
    const auto two=Inventory({{L"private-B",true},{L"private-A",true}});
    const auto reordered=Inventory({{L"private-A",true},{L"private-B",true}});
    assert(SameKinectInventory(two,reordered));
    KinectSensorSelector autoOne;autoOne.Observe(one,e1);
    assert(autoOne.Pending()&&!autoOne.CanFinish()&&autoOne.State()==KinectSensorState::Initializing);
    assert(autoOne.CommitPending(one,{})==L"private-A");assert(autoOne.CanFinish());
    assert(autoOne.CommitPending(one,{}).empty());
    autoOne.Finish(true);assert(autoOne.Active()&&!autoOne.CanFinish());
    assert(autoOne.Select(e1,1)==KinectSelectResult::Locked);
    autoOne.Disconnect();assert(autoOne.State()==KinectSensorState::Disconnected);
    autoOne.Observe(two,e2);assert(autoOne.State()==KinectSensorState::Disconnected);
    assert(autoOne.Select(e1,1)==KinectSelectResult::Locked);
    assert(autoOne.Format(nonce)==std::string("KINECT_SENSORS_V1:")+nonce+","+e1+",DISCONNECTED,1,1,1:UNAVAILABLE");
    KinectSensorSelector s;s.Observe(two,e1);
    assert(!s.Pending()&&s.State()==KinectSensorState::Waiting);
    assert(s.Format(nonce)==std::string("KINECT_SENSORS_V1:")+nonce+","+e1+",WAITING,0,2,1:READY,2:READY");
    assert(s.Select(e2,2)==KinectSelectResult::Stale);
    assert(s.Select(e1,3)==KinectSelectResult::Invalid);
    assert(s.Select(e1,2)==KinectSelectResult::Queued);
    assert(s.Select(e1,2)==KinectSelectResult::Locked); // duplicate request cannot commit twice
    assert(s.CommitPending(reordered,{})==L"private-B");
    s.Finish(true);assert(s.Active());s.Disconnect();
    assert(s.Format(nonce).find("private-")==std::string::npos);
    KinectSensorSelector stale;stale.Observe(two,e1);assert(stale.Select(e1,2)==KinectSelectResult::Queued);
    assert(stale.CommitPending(one,e2).empty()&&!stale.CanFinish()); // chosen removed, remaining singleton not automatic
    assert(stale.State()==KinectSensorState::Waiting&&!stale.Pending());
    assert(stale.Select(e1,1)==KinectSelectResult::Stale);
    stale.Observe(two,e3);assert(stale.Select(e1,2)==KinectSelectResult::Stale); // observed ABA
    assert(stale.Select(e3,2)==KinectSelectResult::Queued);
    assert(stale.CommitPending(two,{})==L"private-B");
    stale.Finish(false);assert(stale.State()==KinectSensorState::Failed&&stale.Select(e3,1)==KinectSelectResult::Locked);
}
void IncompleteNeverAuto() {
    KinectInventory incomplete;incomplete.count=1;incomplete.entries[0]={L"private-A",true};
    const auto invalid=NormalizeKinectInventory(incomplete);
    assert(!invalid.complete&&invalid.count==0);
    const auto one=Inventory({{L"private-A",true}}),empty=Inventory({}),busy=Inventory({{L"private-A",false}});
    const auto duplicates=Inventory({{L"private-A",true},{L"private-A",true}}),missing=Inventory({{L"",true}});
    const auto oversized=Inventory({{L"1",true},{L"2",true},{L"3",true},{L"4",true},{L"5",true},{L"6",true},{L"7",true},{L"8",true},{L"9",true}});
    assert(!duplicates.complete&&!missing.complete&&!oversized.complete);
    assert(!ValidKinectConnectionId(std::wstring(513,L'x'))&&!ValidKinectConnectionId(std::wstring(L"a\0b",3)));
    for(auto invalidFirst:{invalid,empty,busy,duplicates,missing,oversized}) {
        KinectSensorSelector s;s.Observe(invalidFirst,e1);assert(!s.Pending());
        s.Observe(one,e2);assert(s.State()==KinectSensorState::Waiting&&!s.Pending());
        assert(s.Select(e1,1)==KinectSelectResult::Stale);
        assert(s.Select(e2,1)==KinectSelectResult::Queued);
    }
    KinectSensorSelector oneReadyAmongTwo;oneReadyAmongTwo.Observe(Inventory({{L"A",false},{L"B",true}}),e1);
    assert(!oneReadyAmongTwo.Pending()&&oneReadyAmongTwo.Select(e1,1)==KinectSelectResult::Unavailable);
    assert(oneReadyAmongTwo.Select(e1,2)==KinectSelectResult::Queued);
    KinectSensorSelector noEpoch;noEpoch.Observe(one,{});assert(noEpoch.State()==KinectSensorState::Unavailable);
    noEpoch.Observe(one,e2);assert(!noEpoch.Pending()&&noEpoch.State()==KinectSensorState::Waiting);
    KinectSensorSelector repeatedEpoch;repeatedEpoch.Observe(one,e1);assert(repeatedEpoch.Pending());
    assert(repeatedEpoch.CommitPending(busy,e1).empty());assert(repeatedEpoch.State()==KinectSensorState::Unavailable);
}
void ObservationCausality() {
    const auto one=Inventory({{L"private-A",true}});
    const auto two=Inventory({{L"private-B",true},{L"private-A",true}});
    const auto reversed=Inventory({{L"private-A",true},{L"private-B",true}});
    // Initial singleton remains automatic, but only after its next scan.
    KinectSensorSelector automatic;
    const auto first=automatic.BeginInventoryObservation();assert(!first.slot);
    assert(automatic.CompleteInventoryObservation(first,one,e1).empty()&&automatic.Pending());
    const auto autoPending=automatic.BeginInventoryObservation();assert(autoPending.slot==1);
    assert(automatic.CompleteInventoryObservation(autoPending,one,{})==L"private-A");
    // SELECT arrives while an earlier SDK scan is in flight. Its old result
    // must not commit even if it matches the previously displayed list.
    KinectSensorSelector s;s.Observe(two,e1);
    const auto beforeSelect=s.BeginInventoryObservation();assert(!beforeSelect.slot);
    assert(s.Select(e1,2)==KinectSelectResult::Queued);
    assert(s.CompleteInventoryObservation(beforeSelect,two,{}).empty());
    assert(s.Pending()&&!s.CanFinish());
    const auto exact=s.BeginInventoryObservation();assert(exact.slot==2);
    assert(s.CompleteInventoryObservation(exact,reversed,{})==L"private-B");
    assert(!s.Pending()&&s.CanFinish());s.Finish(true);assert(s.Active());
    // If topology changes before the first post-SELECT scan, retire the pending
    // choice and epoch. Never auto-select the remaining singleton.
    KinectSensorSelector stale;stale.Observe(two,e1);
    const auto oldScan=stale.BeginInventoryObservation();assert(stale.Select(e1,2)==KinectSelectResult::Queued);
    assert(stale.CompleteInventoryObservation(oldScan,two,{}).empty()&&stale.Pending());
    const auto oldPending=stale.BeginInventoryObservation();
    assert(stale.CompleteInventoryObservation(oldPending,one,e2).empty());
    assert(stale.State()==KinectSensorState::Waiting&&!stale.Pending()&&!stale.CanFinish());
    assert(stale.Select(e1,2)==KinectSelectResult::Stale);
    // Reappearance is an observed ABA: original pending receipt remains stale.
    assert(stale.CompleteInventoryObservation(stale.BeginInventoryObservation(),two,e3).empty());
    assert(stale.Select(e3,2)==KinectSelectResult::Queued);
    assert(stale.CompleteInventoryObservation(oldPending,two,{}).empty()&&stale.Pending());
    assert(stale.CompleteInventoryObservation(stale.BeginInventoryObservation(),two,{})==L"private-B");
    // Same-count readiness change cannot use stale evidence; Stop wins too.
    KinectSensorSelector readiness;readiness.Observe(two,e1);assert(readiness.Select(e1,2)==KinectSelectResult::Queued);
    const auto readyPending=readiness.BeginInventoryObservation();
    const auto blocked=Inventory({{L"private-B",false},{L"private-A",true}});
    assert(readiness.CompleteInventoryObservation(readyPending,blocked,e2).empty());
    assert(readiness.Select(e2,2)==KinectSelectResult::Unavailable);
    assert(readiness.Select(e2,1)==KinectSelectResult::Queued);
    const auto stopped=readiness.BeginInventoryObservation();readiness.Stop();
    assert(readiness.CompleteInventoryObservation(stopped,blocked,{}).empty());
    assert(readiness.State()==KinectSensorState::Stopped&&!readiness.CanFinish());
    // Alias ordering is exact private-ID sorting, independent of SDK index.
    std::array<KinectSensorEntry,3> rows{{{L"private-A",true},{L"private-B",false},{L"private-C",true}}};
    const auto order=[](const KinectSensorEntry& a,const KinectSensorEntry& b){return a.id<b.id;};
    do {
        const auto sorted=Inventory({rows[0],rows[1],rows[2]});
        KinectSensorSelector aliases;aliases.Observe(sorted,e1);
        assert(aliases.Select(e1,2)==KinectSelectResult::Unavailable);
        assert(aliases.Select(e1,3)==KinectSelectResult::Queued);
        const auto scan=aliases.BeginInventoryObservation();
        const auto remapped=Inventory({rows[2],rows[1],rows[0]});
        assert(aliases.CompleteInventoryObservation(scan,remapped,{})==L"private-C");
    } while(std::next_permutation(rows.begin(),rows.end(),order));
}
struct FakeSensor {std::wstring id;bool ready=true;int init=0,shutdown=0,release=0;};
struct FakeApi {
    using Handle=FakeSensor*;
    FakeSensor a{L"private-A"},b{L"private-B"};
    bool failInit=false,wrongBefore=false,wrongAfter=false,missing=false;
    std::wstring opened;int opens=0,checks=0;
    Handle OpenById(const std::wstring& chosen){++opens;opened=chosen;return missing?nullptr:(wrongBefore?&a:&b);}
    bool MatchesReady(Handle s,const std::wstring& chosen){++checks;return s->ready&&s->id==chosen;}
    bool Initialize(Handle s){++s->init;if(wrongAfter)s->id=L"changed";return !failInit;}
    void Shutdown(Handle s){++s->shutdown;}
    void Release(Handle s){++s->release;}
};
void ExactInstanceCalls() {
    KinectOpenResult result;
    FakeApi api;auto chosen=OpenChosenKinect(api,L"private-B",result);
    assert(chosen==&api.b&&result==KinectOpenResult::Ready&&api.opens==1&&api.opened==L"private-B"&&api.checks==2);
    assert(api.b.init==1&&api.a.init==0&&api.a.shutdown==0&&api.a.release==0);
    api.Shutdown(chosen);api.Release(chosen);assert(api.b.shutdown==1&&api.b.release==1);
    FakeApi before;before.wrongBefore=true;assert(!OpenChosenKinect(before,L"private-B",result));
    assert(result==KinectOpenResult::IdentityMismatch&&before.opens==1&&before.a.init==0&&before.a.shutdown==0&&before.a.release==1&&before.b.init==0);
    FakeApi after;after.wrongAfter=true;assert(!OpenChosenKinect(after,L"private-B",result));
    assert(result==KinectOpenResult::PostInitializeMismatch&&after.opens==1&&after.b.init==1&&after.b.shutdown==1&&after.b.release==1&&after.a.init==0);
    FakeApi failed;failed.failInit=true;assert(!OpenChosenKinect(failed,L"private-B",result));
    assert(result==KinectOpenResult::InitializeFailed&&failed.b.init==1&&failed.b.shutdown==0&&failed.b.release==1&&failed.a.init==0);
    FakeApi missing;missing.missing=true;assert(!OpenChosenKinect(missing,L"private-B",result));
    assert(result==KinectOpenResult::OpenFailed&&missing.opens==1&&missing.a.init==0&&missing.b.init==0);
}
void FinalAndRuntimeReadiness() {
    const auto two=Inventory({{L"private-A",true},{L"private-B",true}});
    KinectSensorSelector startup;startup.Observe(two,e1);assert(startup.Select(e1,2)==KinectSelectResult::Queued);
    auto id=startup.CommitPending(two,{});FakeApi api;KinectOpenResult result;
    auto sensor=OpenChosenKinect(api,id,result);assert(sensor&&result==KinectOpenResult::Ready);
    // SDK changes to not-ready after successful initialization/open checks.
    api.b.ready=false;
    const bool ready=KinectReadyForOwnedActions(api,sensor,id);assert(!ready);
    startup.Finish(ready);assert(startup.State()==KinectSensorState::Failed&&!startup.Active());
    api.Shutdown(sensor);api.Release(sensor);assert(api.b.shutdown==1&&api.b.release==1&&api.a.init==0);
    api.b.ready=true;startup.Observe(two,e2);assert(startup.Select(e1,1)==KinectSelectResult::Locked&&!startup.Active());
    // A real acquired reference was ready at publication, then loses readiness
    // or identity. Retire that lifetime; never open the other enumerated sensor.
    KinectSensorSelector live;live.Observe(two,e1);assert(live.Select(e1,2)==KinectSelectResult::Queued);
    id=live.CommitPending(two,{});FakeApi running;sensor=OpenChosenKinect(running,id,result);
    assert(sensor&&KinectReadyForOwnedActions(running,sensor,id));live.Finish(true);assert(live.Active());
    running.b.id=L"replaced";assert(!KinectReadyForOwnedActions(running,sensor,id));live.Disconnect();
    assert(live.State()==KinectSensorState::Disconnected&&!live.Active());
    running.b.id=id;live.Observe(two,e2);assert(live.Select(e1,1)==KinectSelectResult::Locked&&!live.Active());
    assert(running.opens==1&&running.a.init==0&&running.b.init==1);
    running.Shutdown(sensor);running.Release(sensor);assert(running.b.shutdown==1&&running.b.release==1);
}
void DetailedStatus() {
    using R=KinectSensorReason;
    auto two=Inventory({{L"private-B",false,R::Bandwidth},{L"private-A",true}});
    auto changed=Inventory({{L"private-A",true},{L"private-B",false,R::NotPowered}});
    assert(!SameKinectInventory(two,changed));
    KinectSensorSelector s;s.Observe(two,e1);
    const std::string prefix=std::string(nonce)+","+e1+",WAITING,0,2,1:READY,2:";
    assert(s.Format(nonce)=="KINECT_SENSORS_V1:"+prefix+"UNAVAILABLE");
    assert(s.Format(nonce,true)=="KINECT_SENSORS_V2:"+prefix+"BANDWIDTH");
    assert(s.Format(nonce,true).find("private-")==std::string::npos);
    assert(s.Select(e1,2)==KinectSelectResult::Unavailable);
    assert(s.Select(e1,1)==KinectSelectResult::Queued);
    // Status change from even the unchosen row invalidates the pending epoch.
    assert(s.CommitPending(changed,e2).empty());assert(s.Select(e1,1)==KinectSelectResult::Stale);
    assert(s.Select(e2,1)==KinectSelectResult::Queued);assert(s.CommitPending(changed,{})==L"private-A");s.Finish(false);
    assert(s.Format(nonce,true)==std::string("KINECT_SENSORS_V2:")+nonce+","+e2+",FAILED,1,2,1:UNAVAILABLE,2:NOT_POWERED");
    const auto all=Inventory({{L"1",false,R::Initializing},{L"2",false,R::Bandwidth},{L"3",false,R::NotConnected},{L"4",false,R::NotReady},
        {L"5",false,R::NotPowered},{L"6",false,R::InUse},{L"7",false,R::NotGenuine},{L"8",false,R::NotSupported}});
    KinectSensorSelector a;a.Observe(all,e1);const auto wire=a.Format(nonce,true);
    assert(wire==std::string("KINECT_SENSORS_V2:")+nonce+","+e1+",WAITING,0,8,1:INITIALIZING,2:BANDWIDTH,3:NOT_CONNECTED,4:NOT_READY,5:NOT_POWERED,6:IN_USE,7:NOT_GENUINE,8:NOT_SUPPORTED");
    assert(wire.size()<256);for(std::size_t n=1;n<=8;++n)assert(a.Select(e1,n)==KinectSelectResult::Unavailable);
    KinectSensorSelector disconnected;disconnected.Observe(two,e1);assert(disconnected.Select(e1,1)==KinectSelectResult::Queued);
    assert(!disconnected.CommitPending(two,{}).empty());disconnected.Finish(true);disconnected.Disconnect();
    assert(disconnected.Format(nonce,true)==std::string("KINECT_SENSORS_V2:")+nonce+","+e1+",DISCONNECTED,1,2,1:UNAVAILABLE,2:BANDWIDTH");
}
void ProtocolAndGates() {
    using K=DriverCommandKind;
    const std::string get=std::string("GET_KINECT_SENSORS ")+nonce,select=std::string("SELECT_KINECT ")+nonce+" "+e1+" 2";
    assert(ParseDriverCommand(get).Is(K::GET_KINECT_SENSORS)&&ParseDriverCommand(get).loopbackOnly);
    const std::string detailed=std::string("GET_KINECT_SENSORS_V2 ")+nonce;
    assert(ParseDriverCommand(detailed).Is(K::GET_KINECT_SENSORS_V2)&&ParseDriverCommand(detailed).loopbackOnly);
    assert(!RequiresActiveKinectSensor(ParseDriverCommand(detailed)));
    for(auto bad:{detailed+" ",detailed+"\n",detailed+std::string("\0x",2),detailed+"0",std::string("GET_KINECT_SENSORS_V2 0000000000000000")})
        assert(!ParseDriverCommand(bad).valid&&ParseDriverCommand(bad).loopbackOnly);
    assert(ParseDriverCommand(select).Is(K::SELECT_KINECT)&&ParseDriverCommand(select).loopbackOnly);
    KinectSelectionCommand req;assert(ParseKinectSensorSelect(std::string_view(select).substr(14),req));
    assert(FormatKinectSelection(req,KinectSelectResult::Queued)==std::string("KINECT_SELECT_V1:")+nonce+","+e1+",QUEUED");
    for(auto bad:{get+" ",get+"\n",get+std::string("\0x",2),get+"0",std::string("GET_KINECT_SENSORS 0000000000000000"),
        select+" 1",select+"0",select+std::string("\0",1),select.substr(0,select.size()-1)+"0",select.substr(0,select.size()-1)+"9",
        select.substr(0,select.size()-1)+"01",std::string("SELECT_KINECT ")+nonce+" "+"00000000000000000000000000000000 1"}) {
        assert(!ParseDriverCommand(bad).valid&&ParseDriverCommand(bad).loopbackOnly);
    }
    for(auto verb:{"KINECT_TILT_UP","SET_KINECT_TILT 5","SET_KINECT_AUTO_TILT 1","SET_KINECT_SEATED 1","TOGGLE_KINECT_SEATED","FBT_AUTO","FBT_FREEZE_CAPTURE","FBT_FREEZE_RENEW"})
        assert(RequiresActiveKinectSensor(ParseDriverCommand(verb)));
    for(auto verb:{"GET_STAT","GET_KINECT_DIAG","FBT_FREEZE_RELEASE","FBT_CANCEL","SET_IPD_SHIFT 0","SET_KINECT_MOTOR_LOCK 1","SET_KINECT_HEIGHT .2","SET_SMOOTH .3"})
        assert(!RequiresActiveKinectSensor(ParseDriverCommand(verb)));
    KinectSensorSelector maxList;maxList.Observe(Inventory({{L"1",true},{L"2",false},{L"3",true},{L"4",false},{L"5",true},{L"6",false},{L"7",true},{L"8",false}}),e1);
    assert(maxList.Format(nonce).size()<256);
}
}
int main(){SelectionLifecycle();IncompleteNeverAuto();ObservationCausality();ExactInstanceCalls();FinalAndRuntimeReadiness();DetailedStatus();ProtocolAndGates();std::puts("KINECT_SENSOR_SELECTION_PASS (7 groups)");}
