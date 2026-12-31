#pragma once
#include "menu_owner_wire.h"
#include "l4_local_offer_win.h" // shared bounded Win32 pipe I/O and kernel identity helpers only
#include <mutex>

namespace vrfusion::c5 {
inline constexpr wchar_t PipeName[]=L"\\\\.\\pipe\\VRFusionC5ViewMenuV1";
class LocalMenuOwner {
    std::mutex mutex_;
    Lease lease_;
public:
    Ticket Observe(const Scope& s,uint64_t now){std::lock_guard<std::mutex> l(mutex_);return lease_.Observe(s,now);}
    void Confirm(Ticket t,const Scope& s,bool visible,uint64_t now){std::lock_guard<std::mutex> l(mutex_);lease_.Confirm(t,s,visible,now);}
    void Retire(){std::lock_guard<std::mutex> l(mutex_);lease_.Retire();}
    // One background worker per driver; no Win32 or OpenVR I/O under lease
    // mutex. A stopped/expired pipe may not reacquire its old session.
    void Worker(const std::atomic<bool>& running,const wchar_t* name=PipeName){
        namespace io=vrfusion::l4::session::local;
        while(running.load()){
            vrfusion_gpu_stream::UserSecurity security;
            if(!security.Init())return;
            io::Handle pipe;pipe.Reset(CreateNamedPipeW(name,PIPE_ACCESS_DUPLEX|FILE_FLAG_OVERLAPPED|FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE|PIPE_READMODE_MESSAGE|PIPE_WAIT|PIPE_REJECT_REMOTE_CLIENTS,1,4096,4096,0,&security.sa));
            if(!pipe){Sleep(100);continue;}
            io::Handle event;event.Reset(CreateEventW(nullptr,TRUE,FALSE,nullptr));
            if(!event||!io::Connect(pipe.Get(),event.Get(),running))continue;
            io::Handle peer;vrfusion::l4::session::Process kernelPeer{};
            if(!io::Peer(pipe.Get(),true,peer,kernelPeer))continue;
            const auto self=vrfusion::l4::session::Identity(GetCurrentProcess());
            const Peer local{self.pid,self.created};
            Request first{};
            if(!io::Message(pipe.Get(),&first,sizeof(first),false,running)||!Valid(first,local)||first.heartbeat!=1||
                WaitForSingleObject(peer.Get(),0)!=WAIT_TIMEOUT)continue;
            const Identity id{{kernelPeer.pid,kernelPeer.created},first.nonceHigh,first.nonceLow};
            {std::lock_guard<std::mutex> l(mutex_);if(!lease_.Start(id,static_cast<int>(first.slot),GetTickCount64()))continue;}
            Request q=first;
            while(running.load()&&WaitForSingleObject(peer.Get(),0)==WAIT_TIMEOUT){
                Receipt r{};
                {std::lock_guard<std::mutex> l(mutex_);r=lease_.Read(id,GetTickCount64());}
                auto reply=MakeReply(q,r);
                if(!io::Message(pipe.Get(),&reply,sizeof(reply),true,running)||r.state==State::Retired||r.state==State::Idle)break;
                if(!io::Message(pipe.Get(),&q,sizeof(q),false,running)||!Valid(q,local)||!SameSession(first,q)||
                    WaitForSingleObject(peer.Get(),0)!=WAIT_TIMEOUT)break;
                {std::lock_guard<std::mutex> l(mutex_);if(!lease_.Renew(id,q.heartbeat,GetTickCount64()))break;}
            }
            {std::lock_guard<std::mutex> l(mutex_);lease_.Close(id);}
        }
        Retire();
    }
};
} // namespace vrfusion::c5
