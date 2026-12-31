#pragma once
#include "l4_local_offer_win.h"
#include "l4_session_ring.h"
#include <mutex>

namespace vrfusion::l4::session::local {
// The worker owns only the control pipe. The existing capture thread owns the
// D3D ring. The same lock orders external scope changes with frame publication;
// worker never holds it during a pipe operation or wait.
class CaptureCoordinator {
    enum class Phase { Empty,Pending,Ready,Cancelled };
    std::mutex mutex_;
    Phase phase_=Phase::Empty;
    std::atomic<bool> reserved_{false};
    Process client_{};
    uint64_t ticket_=0,serial_=0,epoch_=0;
    Owner owner_{};
    LUID adapter_{};
    ProducerRing ring_;
    void RetireLocked(){
        if(phase_==Phase::Pending||phase_==Phase::Ready){ring_.Retire();phase_=Phase::Cancelled;reserved_.store(false);}
    }
    void ResetLocked(){
        ring_.Close();reserved_.store(false);phase_=Phase::Empty;client_={};ticket_=epoch_=0;owner_={};adapter_={};
    }
    uint64_t Begin(Process client){
        std::lock_guard<std::mutex> lock(mutex_);
        if(phase_!=Phase::Empty||!session::Valid(client)||serial_>=MaxCounter)return 0;
        client_=client;ticket_=++serial_;phase_=Phase::Pending;return ticket_;
    }
    void Cancel(uint64_t ticket){
        std::lock_guard<std::mutex> lock(mutex_);
        if(ticket&&ticket==ticket_)RetireLocked();
    }
public:
    CaptureCoordinator()=default;
    CaptureCoordinator(const CaptureCoordinator&)=delete;CaptureCoordinator& operator=(const CaptureCoordinator&)=delete;
    // Actual scope setter must retire previous map BEFORE making the new
    // selection/epoch/reader visible. Never call this for unchanged values.
    template<class Change> void ScopeChange(Change&& change){
        std::lock_guard<std::mutex> lock(mutex_);RetireLocked();change();
    }
    void Worker(const std::atomic<bool>& running,const wchar_t* name=PipeName){
        while(running.load()){
            Server server;
            if(!server.Accept(running,name)){if(running.load())Sleep(20);continue;}
            const auto ticket=Begin(server.Client());
            if(!ticket)continue;
            const auto started=GetTickCount64();bool offered=false;
            while(running.load()&&server.Alive()){
                Owner owner{};LUID adapter{};Phase phase;
                {
                    std::lock_guard<std::mutex> lock(mutex_);
                    if(ticket!=ticket_)break;
                    phase=phase_;owner=owner_;adapter=adapter_;
                }
                if(phase==Phase::Cancelled||phase==Phase::Empty)break;
                if(!offered&&phase==Phase::Ready){
                    if(!server.Offer(owner,adapter,running))break;
                    offered=true;
                }
                if(!offered&&GetTickCount64()-started>=2000)break;
                Sleep(5);
            }
            Cancel(ticket);
        }
    }
    // scope() is invoked under the same lock as ScopeChange; it must return
    // the current selection, epoch and eligibility without taking locks.
    struct Scope {uint64_t selection=0,epoch=0;bool eligible=false;};
    template<class GetScope> bool Tick(ID3D11Device* device,bool exactSource,GetScope&& scope){
        std::unique_lock<std::mutex> lock(mutex_,std::try_to_lock);
        if(!lock.owns_lock())return reserved_.load();
        if(phase_==Phase::Cancelled){ResetLocked();return false;}
        if(phase_==Phase::Empty)return false;
        const Scope current=scope();
        if(!current.eligible||!current.epoch||current.selection<=4||(current.selection&7u)!=4u){
            RetireLocked();return false;
        }
        if(phase_==Phase::Pending){
            if(!exactSource)return false; // wait only within the worker's bounded offer deadline
            Owner owner{Identity(GetCurrentProcess()),client_,0,0,ticket_,current.selection,
                Interpretation::ExplicitLegacySrgbFull709Assumption,0};
            LUID adapter{};
            if(!FillNonce(owner)||!AdapterOf(device,adapter)||!ring_.Init(device,owner,current.epoch)){
                RetireLocked();return false;
            }
            owner_=owner;adapter_=adapter;epoch_=current.epoch;phase_=Phase::Ready;reserved_.store(true);
        }
        if(owner_.cameraSelection!=current.selection||epoch_!=current.epoch||!exactSource){RetireLocked();return false;}
        ring_.Tick(current.selection,current.epoch);
        if(ring_.Retired()){RetireLocked();return false;}
        return true; // reserved, even if the exact consumer has not claimed yet
    }
    template<class GetScope> Result Publish(ID3D11DeviceContext* ctx,ID3D11Texture2D* source,
        bool sourceKeyChecked,IDXGIKeyedMutex* sourceKey,const uint8_t* camera,size_t cameraBytes,
        uint64_t selection,uint64_t cameraSequence,uint64_t cameraAtMs,uint64_t epoch,uint64_t qpc,int shift,GetScope&& scope){
        std::unique_lock<std::mutex> lock(mutex_,std::try_to_lock);
        if(!lock.owns_lock()||phase_!=Phase::Ready)return Result::NotReady;
        const Scope current=scope();
        if(!current.eligible||current.selection!=selection||current.epoch!=epoch||
            epoch_!=epoch||owner_.cameraSelection!=selection||((epoch&1)==0&&!sourceKeyChecked)){
            RetireLocked();return Result::Retired;
        }
        if(sourceKey){
            const auto acquired=ClassifyProducerKeyAcquire(static_cast<uint32_t>(sourceKey->AcquireSync(0,0)));
            if(acquired==ProducerKeyAcquire::Retry)return Result::NotReady;
            if(acquired!=ProducerKeyAcquire::Acquired){RetireLocked();return Result::Retired;}
        }
        bool sourceReturned=!sourceKey;
        const auto finish=[&]{
            if(sourceReturned)return true;
            const auto result=sourceKey->ReleaseSync(0);sourceReturned=true;
            return ProducerKeyReleased(static_cast<uint32_t>(result));
        };
        const auto result=ring_.PublishHeldSourceChecked(ctx,source,camera,cameraBytes,selection,cameraSequence,cameraAtMs,epoch,qpc,shift,finish);
        // Return the source key exactly once even when the atlas is retired.
        // The acquired source is independently owned; never strand its key.
        if(!finish()){RetireLocked();return Result::Retired;}
        if(result==Result::Retired)RetireLocked();
        return result;
    }
    void CaptureExit(){std::lock_guard<std::mutex> lock(mutex_);ResetLocked();}
};
} // namespace vrfusion::l4::session::local
