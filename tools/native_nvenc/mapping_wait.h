#pragma once
#include "gpu_stream_protocol.h"
#include <chrono>
#include <algorithm>
#include <stdexcept>
#include <string>
#include <thread>
namespace vrfusion_native {
using namespace vrfusion_gpu_stream;
// A retry must release both the view and handle: an obsolete STOPPED mapping
// otherwise prevents the producer from recreating the name with a new generation.
struct MappingView {
    HANDLE handle=nullptr;
    State* state=nullptr;
    MappingView()=default;
    MappingView(const MappingView&)=delete;
    MappingView& operator=(const MappingView&)=delete;
    ~MappingView(){Close();}
    void Close(){if(state)UnmapViewOfFile(state);state=nullptr;if(handle)CloseHandle(handle);handle=nullptr;}
    void Transfer(HANDLE& h,State*& s){h=handle;s=state;handle=nullptr;state=nullptr;}
};
inline bool ValidAbi(const State* s){return s&&s->magic==kMagic&&s->version==kVersion&&s->bytes==sizeof(State)&&s->slotCount==kSlots&&s->width==kWidth&&s->height==kHeight&&s->format==kFormat&&s->generation&&s->producerPid;}
inline bool FreshHeartbeat(State* s){const LONG64 hb=Load64(&s->producerHeartbeatMs);const auto now=GetTickCount64();return hb>0&&now>=static_cast<ULONGLONG>(hb)&&now-static_cast<ULONGLONG>(hb)<=kHeartbeatTimeoutMs;}

// A successful reader claim is single-use for that mapping generation.
// Clearing the PID before GPU cleanup would allow a delayed competing CAS
// to reclaim an ACTIVE ring. Signal retirement by heartbeat=0 instead;
// only the producer creates a fresh mapping with owner=0. Cleanup may touch
// only its exact original producer/generation/consumer identity.
inline bool RetireOwnedClaim(State* s,uint64_t generation,uint32_t producerPid,LONG consumerPid){
    if(!s||!generation||!producerPid||!consumerPid||s->generation!=generation||
       s->producerPid!=producerPid||Load32(&s->consumerPid)!=consumerPid)return false;
    Store64(&s->consumerHeartbeatMs,0);
    return true;
}
// Returns with one validated, unclaimed READY generation mapped. No claim, GPU
// setup or network action occurs here. Check cancellation on every retry.
template<class Clock=std::chrono::steady_clock,class CancelCheck,class WaitNote>
void WaitReadyMapping(MappingView& view,const wchar_t* name,std::chrono::milliseconds timeout,CancelCheck&& cancel,WaitNote&& note){
    const auto deadline=Clock::now()+timeout;bool announced=false;std::string reason="absent";
    view.Close();
    const auto checkTime=[&]{
        const auto now=Clock::now();
        if(now>=deadline)throw std::runtime_error("GPU mapping not READY after startup wait: "+reason);
        return now;
    };
    for(;;){
        checkTime();
        cancel();
        checkTime();
        MappingView candidate;
        candidate.handle=OpenFileMappingW(FILE_MAP_READ|FILE_MAP_WRITE,FALSE,name);
        if(!candidate.handle){const DWORD error=GetLastError();if(error!=ERROR_FILE_NOT_FOUND)throw std::runtime_error("open GPU mapping failed Win32="+std::to_string(error));reason="absent";}
        else{
            candidate.state=static_cast<State*>(MapViewOfFile(candidate.handle,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(State)));
            if(!candidate.state)throw std::runtime_error("incompatible GPU mapping size/access");
            State* s=candidate.state;const LONG status=Load32(&s->status);const LONG owner=Load32(&s->consumerPid);
            // An owner is never reusable within its generation. STOPPED and
            // owner-with-zero-heartbeat are nonclaimable transitions (including
            // the tiny initial claim/heartbeat gap). Drop the mapping view and
            // wait for retirement/recreation, or reject once a live owner appears.
            if(status==kStopped)reason="stopped generation";
            else if(status!=kReady&&status!=kInitializing&&status!=kActive)
                throw std::runtime_error("invalid GPU producer status");
            else if(owner!=0){
                if(Load64(&s->consumerHeartbeatMs)!=0)
                    throw std::runtime_error("GPU mapping already claimed by reader");
                reason="reader claim transitioning or retiring";
            }else if(status==kReady){
                if(!ValidAbi(s))throw std::runtime_error("invalid GPU state ABI/generation");
                if(!FreshHeartbeat(s))reason="READY heartbeat stale";
                else{
                    // Cancellation and power checks can yield. Keep the candidate
                    // private until the same unclaimed generation is still READY.
                    const auto generation=s->generation;
                    const auto producer=s->producerPid;
                    checkTime();
                    cancel();
                    checkTime();
                    if(!ValidAbi(s)||s->generation!=generation||s->producerPid!=producer)
                        throw std::runtime_error("GPU mapping identity changed during startup");
                    if(FreshHeartbeat(s)&&Load32(&s->status)==kReady&&Load32(&s->consumerPid)==0){
                        checkTime();
                        candidate.Transfer(view.handle,view.state);
                        return;
                    }
                    if(Load32(&s->consumerPid)!=0&&Load64(&s->consumerHeartbeatMs)!=0)
                        throw std::runtime_error("GPU mapping reader claimed during startup");
                    reason="READY changed during startup";
                }
            }else if(status==kInitializing)reason="initializing";
            else reason="ACTIVE without reader (transitioning)";
        }
        candidate.Close(); // let producer recreate before reporting or sleeping
        checkTime();
        if(!announced){note(reason);announced=true;}
        const auto remainingMs = std::chrono::duration_cast<std::chrono::milliseconds>(deadline - checkTime());
        std::this_thread::sleep_for(remainingMs < std::chrono::milliseconds(1)
            ? std::chrono::milliseconds(1)
            : std::min(std::chrono::milliseconds(50), remainingMs));
    }
}
}
