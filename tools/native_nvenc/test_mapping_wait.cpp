#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include "mapping_wait.h"
#include "native_power_fence.h"
#include <cassert>
#include <atomic>
#include <cwchar>
#include <cstdio>
#include <thread>
#include <chrono>
using namespace vrfusion_native;
using namespace vrfusion_gpu_stream;
using namespace std::chrono_literals;
struct Writer {
 HANDLE handle=nullptr;State* s=nullptr;
 Writer(const wchar_t* name){handle=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(State),name);assert(handle&&GetLastError()!=ERROR_ALREADY_EXISTS);s=static_cast<State*>(MapViewOfFile(handle,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(State)));assert(s);ZeroMemory(s,sizeof(State));}
 ~Writer(){if(s)UnmapViewOfFile(s);if(handle)CloseHandle(handle);}
 void Ready(uint64_t gen){s->magic=kMagic;s->version=kVersion;s->bytes=sizeof(State);s->slotCount=kSlots;s->width=kWidth;s->height=kHeight;s->format=kFormat;s->producerPid=GetCurrentProcessId();s->generation=gen;Store64(&s->epoch,2);Store64(&s->producerHeartbeatMs,GetTickCount64());Store32(&s->status,kReady);}
};
static std::wstring name(const wchar_t* suffix){return L"Local\\VRFusionMappingWait_"+std::to_wstring(GetCurrentProcessId())+L"_"+suffix;}
static void noCancel(){} static void noNote(const std::string&){}
struct TestClock {
 static inline std::chrono::milliseconds elapsed{};
 static auto now(){return elapsed;}
};
enum class Edge { Before, FirstCheck, LastCheck, Cancel, Stopped, Claimed, Stale,
                  Generation, Producer, Abi, InvalidInitially, Note };
static bool startupBoundary(Edge edge){
 const auto key=name(L"deadline");
 MappingView view;
 bool returned=false,cancelled=false;
 struct Cancelled{};
 unsigned checks=0;
 TestClock::elapsed=0ms;
 {
  Writer writer(key.c_str());writer.Ready(51);
  if(edge==Edge::InvalidInitially)writer.s->magic=0;
  if(edge==Edge::Note)Store32(&writer.s->status,kInitializing);
  auto probe=[&]{
   ++checks;
   if(checks==1){
    if(edge==Edge::Before)TestClock::elapsed=4999ms;
    if(edge==Edge::FirstCheck)TestClock::elapsed=5s;
    return;
   }
   if(checks>2)throw Cancelled();
   TestClock::elapsed=4999ms;
   switch(edge){
    case Edge::LastCheck:TestClock::elapsed=5s;break;
    case Edge::Cancel:throw Cancelled();
    case Edge::Stopped:Store32(&writer.s->status,kStopped);break;
    case Edge::Claimed:Store32(&writer.s->consumerPid,87);Store64(&writer.s->consumerHeartbeatMs,1);break;
    case Edge::Stale:Store64(&writer.s->producerHeartbeatMs,0);break;
    case Edge::Generation:++writer.s->generation;break;
    case Edge::Producer:++writer.s->producerPid;break;
    case Edge::Abi:writer.s->magic=0;break;
    default:break;
   }
  };
  try{
   WaitReadyMapping<TestClock>(view,key.c_str(),5s,probe,[&](const std::string&){
    // Let the writer become ready during the notification, exactly at expiry.
    if(edge==Edge::Note)writer.Ready(52);
    TestClock::elapsed=5s;
   });
   returned=true;
  }catch(const Cancelled&){cancelled=true;}catch(const std::runtime_error&){}
  if(edge==Edge::Before){
   if(!returned||!view.handle||!view.state||view.state->generation!=51)return false;
   view.Close();
  }else if(returned||view.state||view.handle||cancelled!=(edge==Edge::Cancel))return false;
  if(Load32(&writer.s->consumerPid)!=(edge==Edge::Claimed?87:0))return false;
 }
 // Even while the output object is alive, no failed attempt can pin the name.
 HANDLE stale=OpenFileMappingW(FILE_MAP_READ,FALSE,key.c_str());
 if(stale){CloseHandle(stale);return false;}
 return GetLastError()==ERROR_FILE_NOT_FOUND;
}
int main(){
 unsigned failures=0;
 for(auto edge:{Edge::Before,Edge::FirstCheck,Edge::LastCheck,Edge::Cancel,Edge::Stopped,Edge::Claimed,
                Edge::Stale,Edge::Generation,Edge::Producer,Edge::Abi,Edge::InvalidInitially,Edge::Note}){
  if(!startupBoundary(edge)){std::fprintf(stderr,"mapping boundary failed: %d\n",static_cast<int>(edge));++failures;}
 }
 if(failures)return 1;
 // Read-only Windows clock sampling; thread sleep is ordinary awake time,
 // not a request for the OS to sleep or an actual suspend/resume test.
 NativePowerFence power;
 assert(CheckNativePowerFence(power)==NativePowerObservation::Stable);
 std::this_thread::sleep_for(350ms);
 assert(CheckNativePowerFence(power)==NativePowerObservation::Stable);

 // A contender may have observed READY/owner=0 before the first reader
 // claimed and activated. Its delayed CAS must still fail during/after teardown.
 State claim{};claim.generation=7;claim.producerPid=41;Store32(&claim.status,kReady);
 assert(Load32(&claim.consumerPid)==0);
 assert(InterlockedCompareExchange(&claim.consumerPid,101,0)==0);
 Store64(&claim.consumerHeartbeatMs,123);Store32(&claim.status,kActive);
 assert(!RetireOwnedClaim(&claim,8,41,101)&&!RetireOwnedClaim(&claim,7,42,101)&&
        !RetireOwnedClaim(&claim,7,41,102)&&Load64(&claim.consumerHeartbeatMs)==123);
 assert(RetireOwnedClaim(&claim,7,41,101));
 assert(Load64(&claim.consumerHeartbeatMs)==0&&Load32(&claim.consumerPid)==101);
 assert(InterlockedCompareExchange(&claim.consumerPid,202,0)==101);
 assert(Load32(&claim.status)==kActive&&Load32(&claim.consumerPid)==101);
 // Exact retirement remains idempotent and only affects the old heartbeat.
 assert(RetireOwnedClaim(&claim,7,41,101));
 State replacement{};replacement.generation=8;replacement.producerPid=41;
 Store32(&replacement.consumerPid,202);Store64(&replacement.consumerHeartbeatMs,456);
 assert(!RetireOwnedClaim(&replacement,7,41,101)&&Load64(&replacement.consumerHeartbeatMs)==456);
 // Actual Windows mapping appears 1.2 seconds after consumer startup.
 const auto delayed=name(L"delayed");std::atomic<bool> release{false};
 std::thread producer([&]{std::this_thread::sleep_for(1200ms);Writer w(delayed.c_str());w.Ready(11);while(!release.load())std::this_thread::sleep_for(10ms);});
 MappingView v;auto start=std::chrono::steady_clock::now();WaitReadyMapping(v,delayed.c_str(),5s,noCancel,noNote);assert(v.state->generation==11&&Load32(&v.state->consumerPid)==0);assert(std::chrono::steady_clock::now()-start>=1s);v.Close();release=true;producer.join();
 // Old STOPPED generation is not retained by retry. Writer can recreate name.
 const auto retired=name(L"retired");release=false;std::atomic<bool> oldReady{false};
 std::thread recycle([&]{{Writer w(retired.c_str());w.Ready(21);Store32(&w.s->consumerPid,1234);Store64(&w.s->consumerHeartbeatMs,GetTickCount64());Store32(&w.s->status,kStopped);oldReady=true;std::this_thread::sleep_for(350ms);}std::this_thread::sleep_for(100ms);Writer w(retired.c_str());w.Ready(22);while(!release.load())std::this_thread::sleep_for(10ms);});
 while(!oldReady.load())std::this_thread::sleep_for(1ms);WaitReadyMapping(v,retired.c_str(),5s,noCancel,noNote);assert(v.state->generation==22&&Load32(&v.state->consumerPid)==0);v.Close();release=true;recycle.join();
 // A clean active owner sets heartbeat=0 before the producer's next tick.
 // Immediate restart waits without holding the old mapping or claiming it.
 const auto retiring=name(L"retiring");release=false;oldReady=false;
 std::thread retireActive([&]{{Writer w(retiring.c_str());w.Ready(23);Store32(&w.s->consumerPid,1234);Store64(&w.s->consumerHeartbeatMs,0);Store32(&w.s->status,kActive);oldReady=true;std::this_thread::sleep_for(350ms);Store32(&w.s->status,kStopped);}std::this_thread::sleep_for(100ms);Writer w(retiring.c_str());w.Ready(24);while(!release.load())std::this_thread::sleep_for(10ms);});
 while(!oldReady.load())std::this_thread::sleep_for(1ms);
 WaitReadyMapping(v,retiring.c_str(),5s,noCancel,noNote);assert(v.state->generation==24&&Load32(&v.state->consumerPid)==0);v.Close();release=true;retireActive.join();
 // READY's initial CAS-to-heartbeat gap is not a second claim opportunity.
 // When the first reader's heartbeat appears, the waiter fails closed.
 {const auto pending=name(L"pending");Writer w(pending.c_str());w.Ready(25);Store32(&w.s->consumerPid,1234);std::thread publish([&]{std::this_thread::sleep_for(150ms);Store64(&w.s->consumerHeartbeatMs,GetTickCount64());});bool rejected=false;try{WaitReadyMapping(v,pending.c_str(),5s,noCancel,noNote);}catch(const std::runtime_error&){rejected=true;}publish.join();assert(rejected&&Load32(&w.s->consumerPid)==1234);v.Close();}
 // Do not wait/reclaim existing owner, or trust incompatible ABI.
 {const auto duplicate=name(L"duplicate");Writer w(duplicate.c_str());w.Ready(31);Store32(&w.s->consumerPid,1234);Store64(&w.s->consumerHeartbeatMs,GetTickCount64());bool rejected=false;try{WaitReadyMapping(v,duplicate.c_str(),5s,noCancel,noNote);}catch(const std::runtime_error&){rejected=true;}assert(rejected&&Load32(&w.s->consumerPid)==1234);v.Close();}
 {const auto bad=name(L"bad");Writer w(bad.c_str());w.Ready(41);w.s->magic=0;bool rejected=false;try{WaitReadyMapping(v,bad.c_str(),5s,noCancel,noNote);}catch(const std::runtime_error&){rejected=true;}assert(rejected);v.Close();}
 // Absent map times out in bounded time; cancellation before timeout interrupts.
 const auto absent=name(L"absent");bool rejected=false;start=std::chrono::steady_clock::now();try{WaitReadyMapping(v,absent.c_str(),150ms,noCancel,noNote);}catch(const std::runtime_error&){rejected=true;}assert(rejected&&std::chrono::steady_clock::now()-start<1s);v.Close();
 struct Cancelled{};unsigned checks=0;bool canceled=false;try{WaitReadyMapping(v,absent.c_str(),5s,[&]{if(++checks>=3)throw Cancelled();},noNote);}catch(const Cancelled&){canceled=true;}assert(canceled&&checks==3&&!v.state&&!v.handle);
 return 0;
}
