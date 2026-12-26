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
// Returns with one validated, unclaimed READY generation mapped. No claim, GPU
// setup or network action occurs here. Check cancellation on every retry.
template<class CancelCheck,class WaitNote>
void WaitReadyMapping(MappingView& view,const wchar_t* name,std::chrono::milliseconds timeout,CancelCheck&& cancel,WaitNote&& note){
    using Clock=std::chrono::steady_clock;
    const auto deadline=Clock::now()+timeout;bool announced=false;std::string reason="absent";
    for(;;){
        cancel();
        view.Close();
        view.handle=OpenFileMappingW(FILE_MAP_READ|FILE_MAP_WRITE,FALSE,name);
        if(!view.handle){const DWORD error=GetLastError();if(error!=ERROR_FILE_NOT_FOUND)throw std::runtime_error("open GPU mapping failed Win32="+std::to_string(error));reason="absent";}
        else{
            view.state=static_cast<State*>(MapViewOfFile(view.handle,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(State)));
            if(!view.state)throw std::runtime_error("incompatible GPU mapping size/access");
            State* s=view.state;const LONG status=Load32(&s->status);const LONG owner=Load32(&s->consumerPid);
            // Never wait behind or race an existing reader. A caller failing here
            // has not claimed a ring and must not clear somebody else's PID.
            if(owner!=0)throw std::runtime_error("GPU mapping already claimed by reader");
            if(status==kReady){
                if(!ValidAbi(s))throw std::runtime_error("invalid GPU state ABI/generation");
                if(!FreshHeartbeat(s))reason="READY heartbeat stale";
                else if(Load32(&s->status)==kReady&&Load32(&s->consumerPid)==0)return;
                else if(Load32(&s->consumerPid)!=0)throw std::runtime_error("GPU mapping reader claimed during startup");
                else reason="READY changed during startup";
            }else if(status==kInitializing)reason="initializing";
            else if(status==kStopped)reason="stopped generation";
            else if(status==kActive)reason="ACTIVE without reader (transitioning)";
            else throw std::runtime_error("invalid GPU producer status");
        }
        view.Close(); // let producer recreate after a stopped/raw-reader grace interval
        const auto now=Clock::now();if(now>=deadline)throw std::runtime_error("GPU mapping not READY after startup wait: "+reason);
        if(!announced){note(reason);announced=true;}
        const auto remainingMs = std::chrono::duration_cast<std::chrono::milliseconds>(deadline - now);
        std::this_thread::sleep_for(remainingMs < std::chrono::milliseconds(1)
            ? std::chrono::milliseconds(1)
            : std::min(std::chrono::milliseconds(50), remainingMs));
    }
}
}
