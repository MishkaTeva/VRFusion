#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include "mapping_wait.h"
#include <cassert>
#include <atomic>
#include <cwchar>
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
int main(){
 // Actual Windows mapping appears 1.2 seconds after consumer startup.
 const auto delayed=name(L"delayed");std::atomic<bool> release{false};
 std::thread producer([&]{std::this_thread::sleep_for(1200ms);Writer w(delayed.c_str());w.Ready(11);while(!release.load())std::this_thread::sleep_for(10ms);});
 MappingView v;auto start=std::chrono::steady_clock::now();WaitReadyMapping(v,delayed.c_str(),5s,noCancel,noNote);assert(v.state->generation==11&&Load32(&v.state->consumerPid)==0);assert(std::chrono::steady_clock::now()-start>=1s);v.Close();release=true;producer.join();
 // Old STOPPED generation is not retained by retry. Writer can recreate name.
 const auto retired=name(L"retired");release=false;std::atomic<bool> oldReady{false};
 std::thread recycle([&]{{Writer w(retired.c_str());w.Ready(21);Store32(&w.s->status,kStopped);oldReady=true;std::this_thread::sleep_for(350ms);}std::this_thread::sleep_for(100ms);Writer w(retired.c_str());w.Ready(22);while(!release.load())std::this_thread::sleep_for(10ms);});
 while(!oldReady.load())std::this_thread::sleep_for(1ms);WaitReadyMapping(v,retired.c_str(),5s,noCancel,noNote);assert(v.state->generation==22&&Load32(&v.state->consumerPid)==0);v.Close();release=true;recycle.join();
 // Do not wait/reclaim existing owner, or trust incompatible ABI.
 {const auto duplicate=name(L"duplicate");Writer w(duplicate.c_str());w.Ready(31);Store32(&w.s->consumerPid,1234);bool rejected=false;try{WaitReadyMapping(v,duplicate.c_str(),5s,noCancel,noNote);}catch(const std::runtime_error&){rejected=true;}assert(rejected&&Load32(&w.s->consumerPid)==1234);v.Close();}
 {const auto bad=name(L"bad");Writer w(bad.c_str());w.Ready(41);w.s->magic=0;bool rejected=false;try{WaitReadyMapping(v,bad.c_str(),5s,noCancel,noNote);}catch(const std::runtime_error&){rejected=true;}assert(rejected);v.Close();}
 // Absent map times out in bounded time; cancellation before timeout interrupts.
 const auto absent=name(L"absent");bool rejected=false;start=std::chrono::steady_clock::now();try{WaitReadyMapping(v,absent.c_str(),150ms,noCancel,noNote);}catch(const std::runtime_error&){rejected=true;}assert(rejected&&std::chrono::steady_clock::now()-start<1s);v.Close();
 struct Cancelled{};unsigned checks=0;bool canceled=false;try{WaitReadyMapping(v,absent.c_str(),5s,[&]{if(++checks>=3)throw Cancelled();},noNote);}catch(const Cancelled&){canceled=true;}assert(canceled&&checks==3&&!v.state&&!v.handle);
 return 0;
}
