#pragma once
#include "l4_local_offer_contract.h"
#include "l4_session_mapping.h"
#include "kinect_camera_pipe.h"

namespace vrfusion::l4::session::local {
inline constexpr wchar_t PipeName[]=L"\\\\.\\pipe\\VRFusionL4LocalOfferV1";
inline constexpr auto IoLimit=std::chrono::milliseconds(2500);
class Handle {
    HANDLE value_=nullptr;
public:
    Handle()=default;
    Handle(const Handle&)=delete;Handle& operator=(const Handle&)=delete;
    ~Handle(){Reset();}
    void Reset(HANDLE h=nullptr){if(value_&&value_!=INVALID_HANDLE_VALUE)CloseHandle(value_);value_=h==INVALID_HANDLE_VALUE?nullptr:h;}
    HANDLE Get()const{return value_;}
    explicit operator bool()const{return value_!=nullptr;}
};
// One exact message; oversized (ERROR_MORE_DATA), truncated and cancelled
// messages fail closed, never interpreted as an authorization.
inline bool Message(HANDLE pipe,void* data,DWORD size,bool write,const std::atomic<bool>& running){
    if(!running.load())return false;
    Handle event;event.Reset(CreateEventW(nullptr,TRUE,FALSE,nullptr));if(!event)return false;
    OVERLAPPED op{};op.hEvent=event.Get();DWORD actual=0;
    const auto deadline=std::chrono::steady_clock::now()+IoLimit;
    const BOOL done=write?WriteFile(pipe,data,size,nullptr,&op):ReadFile(pipe,data,size,nullptr,&op);
    if(done){if(!GetOverlappedResult(pipe,&op,&actual,FALSE))return false;}
    else if(GetLastError()!=ERROR_IO_PENDING||!vrfusion::FinishCameraPipeIo(pipe,op,actual,running,deadline))return false;
    return actual==size&&running.load();
}
inline bool Connect(HANDLE pipe,HANDLE event,const std::atomic<bool>& running){
    if(!running.load())return false;
    OVERLAPPED op{};op.hEvent=event;
    if(ConnectNamedPipe(pipe,&op))return true;
    const auto error=GetLastError();DWORD ignored=0;
    return error==ERROR_PIPE_CONNECTED||(error==ERROR_IO_PENDING&&vrfusion::FinishCameraPipeIo(
        pipe,op,ignored,running,std::chrono::steady_clock::now()+IoLimit));
}
inline bool Peer(HANDLE pipe,bool server,Handle& pinned,Process& identity){
    identity={};ULONG pid=0,again=0;
    if(!(server?GetNamedPipeClientProcessId(pipe,&pid):GetNamedPipeServerProcessId(pipe,&pid))||
        !pid||pid==GetCurrentProcessId())return false;
    pinned.Reset(OpenProcess(SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION,FALSE,pid));
    if(!pinned||WaitForSingleObject(pinned.Get(),0)!=WAIT_TIMEOUT)return false;
    identity=Identity(pinned.Get());
    return session::Valid(identity)&&identity.pid==pid&&
        (server?GetNamedPipeClientProcessId(pipe,&again):GetNamedPipeServerProcessId(pipe,&again))&&again==pid;
}
inline bool SilentConnected(HANDLE pipe,HANDLE peer){
    DWORD available=0;
    return pipe&&peer&&WaitForSingleObject(peer,0)==WAIT_TIMEOUT&&
        PeekNamedPipe(pipe,nullptr,0,nullptr,&available,nullptr)&&available==0;
}
class Server {
    Handle pipe_,peer_;
    Request request_{};
    Process client_{};
    bool accepted_=false,offered_=false;
public:
    Server()=default;Server(const Server&)=delete;Server& operator=(const Server&)=delete;
    ~Server(){Close();}
    void Close(){pipe_.Reset();peer_.Reset();request_={};client_={};accepted_=offered_=false;}
    // Called only on a dedicated local rendezvous worker. No UDP or TCP
    // command can construct an offer, and remote pipe clients are rejected.
    bool Accept(const std::atomic<bool>& running,const wchar_t* name=PipeName){
        if(pipe_)return false;
        vrfusion_gpu_stream::UserSecurity security;if(!security.Init())return false;
        pipe_.Reset(CreateNamedPipeW(name,PIPE_ACCESS_DUPLEX|FILE_FLAG_OVERLAPPED|FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE|PIPE_READMODE_MESSAGE|PIPE_WAIT|PIPE_REJECT_REMOTE_CLIENTS,1,4096,4096,0,&security.sa));
        if(!pipe_)return false;
        Handle event;event.Reset(CreateEventW(nullptr,TRUE,FALSE,nullptr));
        if(!event||!Connect(pipe_.Get(),event.Get(),running)||
           !Peer(pipe_.Get(),true,peer_,client_)||
           !Message(pipe_.Get(),&request_,sizeof(request_),false,running)||!Valid(request_)||
           !SilentConnected(pipe_.Get(),peer_.Get())){Close();return false;}
        accepted_=true;return true;
    }
    Process Client()const{return accepted_?client_:Process{};}
    bool Alive()const{return accepted_&&SilentConnected(pipe_.Get(),peer_.Get());}
    // Only the capture worker's completed, matching ring reservation can be
    // offered by the caller. The actual peer PID is never read from a request.
    bool Offer(const Owner& owner,LUID adapter,const std::atomic<bool>& running){
        if(!accepted_||offered_||!Alive())return false;
        Reply reply{};reply.challengeHigh=request_.challengeHigh;reply.challengeLow=request_.challengeLow;
        reply.owner=owner;reply.adapterLow=adapter.LowPart;reply.adapterHigh=adapter.HighPart;
        if(!Match(reply,request_,Identity(GetCurrentProcess()),client_)||
            !Message(pipe_.Get(),&reply,sizeof(reply),true,running)){Close();return false;}
        offered_=true;return true;
    }
};
class Client {
    Handle pipe_,peer_;
    Process server_{};
    Request request_{};
    bool received_=false;
public:
    Client()=default;Client(const Client&)=delete;Client& operator=(const Client&)=delete;
    ~Client(){Close();}
    void Close(){pipe_.Reset();peer_.Reset();server_={};request_={};received_=false;}
    // The launcher supplies an independently identified expected vrserver
    // process. A rogue/old same-user pipe cannot substitute another PID.
    // Same-user code with access to that process is not a security boundary.
    bool Open(Process expectedServer,const std::atomic<bool>& running,const wchar_t* name=PipeName){
        if(pipe_||!session::Valid(expectedServer)||!running.load())return false;
        const auto start=GetTickCount64();
        do {
            pipe_.Reset(CreateFileW(name,GENERIC_READ|GENERIC_WRITE,0,nullptr,OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED|SECURITY_SQOS_PRESENT|SECURITY_IDENTIFICATION,nullptr));
            if(pipe_)break;
            const auto err=GetLastError();
            if(err!=ERROR_PIPE_BUSY&&err!=ERROR_FILE_NOT_FOUND)return false;
            Sleep(20);
        }while(running.load()&&GetTickCount64()-start<2500);
        DWORD mode=PIPE_READMODE_MESSAGE;
        if(!pipe_||!SetNamedPipeHandleState(pipe_.Get(),&mode,nullptr,nullptr)||
           !Peer(pipe_.Get(),false,peer_,server_)||!Same(server_,expectedServer)){Close();return false;}
        uint64_t challenge[2]{};
        if(BCryptGenRandom(nullptr,reinterpret_cast<PUCHAR>(challenge),sizeof(challenge),BCRYPT_USE_SYSTEM_PREFERRED_RNG)<0){Close();return false;}
        request_.challengeHigh=challenge[0];request_.challengeLow=challenge[1];
        if(!Valid(request_)||!Message(pipe_.Get(),&request_,sizeof(request_),true,running)){Close();return false;}
        return true;
    }
    bool Receive(Owner& owner,LUID& adapter,const std::atomic<bool>& running){
        owner={};adapter={};
        if(!pipe_||received_)return false;
        Reply reply{};
        if(!Message(pipe_.Get(),&reply,sizeof(reply),false,running)||
           !Match(reply,request_,server_,Identity(GetCurrentProcess()))||
           !SilentConnected(pipe_.Get(),peer_.Get())){Close();return false;}
        owner=reply.owner;adapter.LowPart=reply.adapterLow;adapter.HighPart=reply.adapterHigh;received_=true;return true;
    }
    bool Alive()const{return received_&&SilentConnected(pipe_.Get(),peer_.Get());}
};
} // namespace vrfusion::l4::session::local
