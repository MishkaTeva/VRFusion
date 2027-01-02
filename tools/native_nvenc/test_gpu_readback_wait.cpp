#if defined(_WIN32) && defined(VRFUSION_TEST_METADATA_CONSUMER)
// Compile the actual consumer with a fake analysis object; no driver/device,
// shared mapping, remote endpoint or consumer entry point is used.
#define wmain metadata_fixture_unused_wmain
#include "consumer.cpp"
#undef wmain
#else
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#endif
#include "gpu_readback_wait.h"
#endif
#include <array>
#include <cstdint>
#include <cstdlib>
#include <iostream>
#include <string>
#define CHECK(x) do{if(!(x)){std::cerr<<"CHECK failed line "<<__LINE__<<": " #x "\n";std::abort();}}while(false)
namespace rb=vrfusion_native::metadata_readback;
using TestClock=rb::Clock;
using namespace std::chrono_literals;
namespace {
struct Retired{};
struct NativeError{};
enum class At {Current,Map,Read,Unmap,Wait,None};
enum class Fault {None,Expire,Regress,Retire,Throw};
struct Fake {
    TestClock::time_point at{};
    unsigned currents=0,maps=0,reads=0,unmaps=0,waits=0,busy=0;
    bool mapped=false,retired=false;
    At edge=At::None;
    Fault fault=Fault::None;
    unsigned edgeN=1;
    std::chrono::milliseconds delay=0ms;
    const std::array<uint32_t,5> value{1,2,0xffffffffu,4,16200};
    void Act(At stage,unsigned n){
        if(edge!=stage||edgeN!=n)return;
        switch(fault){
        case Fault::Expire:at+=delay;break;
        case Fault::Regress:at-=stage==At::Wait?2ms:1ms;break;
        case Fault::Retire:retired=true;break;
        case Fault::Throw:throw NativeError{};
        default:break;
        }
    }
    auto Run(){
        return rb::Copy([&]{++currents;Act(At::Current,currents);if(retired)throw Retired{};},[&]{
            CHECK(!mapped);++maps;Act(At::Map,maps);
            if(maps<=busy)return false;
            mapped=true;return true;
        },[&]{CHECK(mapped);++reads;Act(At::Read,reads);return value;},[&]{
            CHECK(mapped);mapped=false;++unmaps;Act(At::Unmap,unmaps);
        },[&]{CHECK(!mapped);++waits;at+=1ms;Act(At::Wait,waits);},[&]{return at;});
    }
};
void ExpectDeadline(Fake& f,bool timeout=true){
    std::string error;try{(void)f.Run();}catch(const std::runtime_error& e){error=e.what();}
    CHECK(error==(timeout?"GPU metadata readback timeout; abandon generation":"GPU metadata readback clock regressed; abandon generation"));
    CHECK(!f.mapped&&f.unmaps<=1);
}
void PureContract(){
    {Fake f;CHECK(f.Run()==f.value&&f.maps==1&&f.reads==1&&f.unmaps==1&&!f.waits&&f.currents==4&&!f.mapped);}
    {Fake f;f.busy=3;CHECK(f.Run()==f.value&&f.maps==4&&f.reads==1&&f.unmaps==1&&f.waits==3&&f.currents==10&&!f.mapped);}
    unsigned boundaries=0;
    // Same absolute 999/1000/1001ms bound at every callback, including
    // final Unmap and owner check. A late successful Map is released but
    // never copied or returned. A still-drawing Map owns no Unmap.
    for(auto edge:{At::Map,At::Read,At::Unmap,At::Wait,At::Current}){
        const unsigned last=edge==At::Current?4u:1u;
        for(unsigned n=1;n<=last;++n)for(auto elapsed:{999ms,1000ms,1001ms}){
            Fake f;f.edge=edge;f.edgeN=n;f.fault=Fault::Expire;
            if(edge==At::Wait)f.busy=1;
            f.delay=elapsed-(edge==At::Wait?1ms:0ms);
            if(elapsed<1s){CHECK(f.Run()==f.value&&f.reads==1&&f.unmaps==1&&!f.mapped);}
            else{
                ExpectDeadline(f);
                if(edge==At::Map)CHECK(f.maps==1&&!f.reads&&f.unmaps==1);
                if(edge==At::Read||edge==At::Unmap)CHECK(f.maps==1&&f.reads==1&&f.unmaps==1);
                if(edge==At::Wait)CHECK(f.maps==1&&!f.reads&&!f.unmaps&&f.waits==1);
                if(edge==At::Current){CHECK(f.maps==(n>1?1u:0u)&&f.unmaps==f.maps&&f.reads==(n>=3?1u:0u));}
            }
            ++boundaries;
        }
    }
    for(auto elapsed:{999ms,1000ms,1001ms}){
        Fake f;f.busy=1;f.edge=At::Map;f.fault=Fault::Expire;f.delay=elapsed;
        // At t=999ms a successful later attempt needs its own 1ms poll;
        // it must not start when that poll crosses the original deadline.
        ExpectDeadline(f);CHECK(f.maps==1&&!f.reads&&!f.unmaps&&f.waits==(elapsed<1s?1u:0u));++boundaries;
    }
    // Busy retries cannot extend the budget, even with repeated progress
    // in ownership checks. 999ms is still admitted; 1000ms exactly is not.
    {Fake f;f.busy=999;CHECK(f.Run()==f.value&&f.maps==1000&&f.waits==999&&f.unmaps==1);++boundaries;}
    {Fake f;f.busy=1000;ExpectDeadline(f);CHECK(f.maps==1000&&f.waits==1000&&!f.unmaps&&!f.reads);++boundaries;}
    // Retirement during a native operation, read, wait or owner observation
    // denies publication; a successful Map has exactly one matching Unmap.
    for(auto edge:{At::Map,At::Read,At::Unmap,At::Wait,At::Current}){
        const unsigned last=edge==At::Current?4u:1u;
        for(unsigned n=1;n<=last;++n)for(auto fault:{Fault::Retire,Fault::Regress,Fault::Throw}){
            Fake f;f.edge=edge;f.edgeN=n;f.fault=fault;
            if(edge==At::Wait)f.busy=1;
            bool rejected=false;
            if(fault==Fault::Regress){ExpectDeadline(f,false);rejected=true;}
            else try{(void)f.Run();}catch(const Retired&){rejected=fault==Fault::Retire;}catch(const NativeError&){rejected=fault==Fault::Throw;}
            CHECK(rejected&&!f.mapped);
            if(edge==At::Map)CHECK(f.maps==1&&!f.reads&&f.unmaps==(fault==Fault::Throw?0u:1u));
            if(edge==At::Read||edge==At::Unmap)CHECK(f.maps==1&&f.reads==1&&f.unmaps==1);
            if(edge==At::Wait)CHECK(f.maps==1&&f.waits==1&&!f.reads&&!f.unmaps);
            if(edge==At::Current){CHECK(f.maps==(n>1?1u:0u)&&f.unmaps==f.maps&&f.reads==(n>=3?1u:0u));}
            ++boundaries;
        }
    }
    // Ordered extremes are safe without signed duration subtraction.
    {rb::Budget b(TestClock::time_point::min());b.Check(TestClock::time_point::min()+999ms);
        bool failed=false;try{b.Check(TestClock::time_point::max());}catch(const std::runtime_error&){failed=true;}CHECK(failed);}
    {rb::Budget b(TestClock::time_point::max()-1s);b.Check(TestClock::time_point::max()-1ms);
        bool failed=false;try{b.Check(TestClock::time_point::max());}catch(const std::runtime_error&){failed=true;}CHECK(failed);}
    // A pathological frozen clock plus a non-yielding wait still cannot spin
    // forever or make an unbounded number of native Map probes.
    {unsigned probes=0,waits=0;std::string error;
        try{(void)rb::Copy([]{},[&]{++probes;return false;},[]{return 0;},[]{CHECK(false);},[&]{++waits;},[]{return TestClock::time_point{};});}
        catch(const std::runtime_error& e){error=e.what();}
        CHECK(error=="GPU metadata readback probe limit; abandon generation"&&probes==rb::kMaxProbes&&waits+1==probes);}
    std::cout<<"GPU metadata wait: "<<boundaries<<" deterministic deadline/owner/error boundaries, exact unmap and bounded probes PASS\n";
}
#ifdef _WIN32
struct FakeContext {
    // Actual D3D adapter consumes these fake calls with precise native flags.
    TestClock::time_point at{};
    std::array<uint32_t,2037> stats{};
    unsigned maps=0,unmaps=0,copies=0,busy=0;
    bool mapped=false,nullData=false,late=false;
    HRESULT final=S_OK;
    int resource=17;
    HRESULT Map(int* r,UINT sub,D3D11_MAP mode,UINT flags,D3D11_MAPPED_SUBRESOURCE* m){
        CHECK(r==&resource&&sub==0&&mode==D3D11_MAP_READ&&flags==D3D11_MAP_FLAG_DO_NOT_WAIT&&!mapped&&!m->pData);
        ++maps;
        if(maps<=busy)return DXGI_ERROR_WAS_STILL_DRAWING;
        if(final!=S_OK)return final;
        mapped=true;
        if(late)at+=1s;
        m->pData=nullData?nullptr:stats.data();return S_OK;
    }
    void Unmap(int* r,UINT sub){CHECK(r==&resource&&sub==0&&mapped);mapped=false;++unmaps;}
    auto Copy(){
        return rb::CopyStaging(this,&resource,"fixture Map",[]{},[&](const void* data){
            CHECK(mapped&&data==stats.data());++copies;return stats;
        },[&]{at+=1ms;},[&]{return at;});
    }
};
void NativeAdapterContract(){
    {FakeContext f;for(size_t i=0;i<f.stats.size();++i)f.stats[i]=static_cast<uint32_t>(i*31+7);
        f.busy=2;CHECK(f.Copy()==f.stats&&f.maps==3&&f.copies==1&&f.unmaps==1&&!f.mapped);}
    for(auto code:{E_FAIL,DXGI_ERROR_DEVICE_REMOVED,S_FALSE}){
        FakeContext f;f.final=code;std::string error;
        try{(void)f.Copy();}catch(const std::runtime_error& e){error=e.what();}
        CHECK(error=="fixture Map HRESULT="+std::to_string(static_cast<unsigned>(code))&&f.maps==1&&!f.copies&&!f.unmaps&&!f.mapped);
    }
    for(bool late:{false,true}){
        FakeContext f;f.nullData=!late;f.late=late;std::string error;
        try{(void)f.Copy();}catch(const std::runtime_error& e){error=e.what();}
        CHECK(error==(late?"GPU metadata readback timeout; abandon generation":"GPU metadata readback null mapping"));
        CHECK(f.maps==1&&!f.copies&&f.unmaps==1&&!f.mapped);
    }
    std::cout<<"GPU metadata actual D3D adapter flags, hard HRESULT, late/null successful Map PASS\n";
}
#endif
#if defined(_WIN32) && defined(VRFUSION_TEST_METADATA_CONSUMER)
enum class ConsumerChange {None,Epoch,Claim,Generation,Stop,Power,ReadError};
struct FixtureAnalysis {
    Consumer& consumer;
    State& state;
    ConsumerChange change;
    unsigned observations=0;
    template<class Current,class Wait>
    unsigned Readback(ID3D11DeviceContext* ctx,Current&& current,Wait&&){
        CHECK(!ctx);current();++observations;
        switch(change){
        case ConsumerChange::Epoch:Store64(&state.epoch,4);break;
        case ConsumerChange::Claim:Store32(&state.consumerPid,0);break;
        case ConsumerChange::Generation:++state.generation;break;
        case ConsumerChange::Stop:consumer.a.seconds=1;consumer.deadline=TestClock::now();break;
        case ConsumerChange::Power:{
            // Deliberately regressed synthetic power evidence retires this
            // private fence; no system sleep/wake or power mutation.
            (void)consumer.powerFence.Observe({0,0,0,true});break;
        }
        case ConsumerChange::ReadError:throw NativeError{};
        default:break;
        }
        current();++observations;return 17;
    }
};
void ConsumerContract(){
    for(auto change:{ConsumerChange::None,ConsumerChange::Epoch,ConsumerChange::Claim,ConsumerChange::Generation,
                     ConsumerChange::Stop,ConsumerChange::Power,ConsumerChange::ReadError}){
        Consumer c(Args{});State state{};state.generation=7;state.producerPid=GetCurrentProcessId();
        Store32(&state.status,kActive);Store64(&state.epoch,2);Store32(&state.consumerPid,static_cast<LONG>(c.pid));
        Store64(&state.producerHeartbeatMs,static_cast<LONG64>(GetTickCount64()));
        c.st=&state;c.gen=7;c.producer=state.producerPid;c.claimed=c.active=true;
        struct Detach {Consumer& c;~Detach(){c.claimed=false;c.st=nullptr;}} detach{c};
        FixtureAnalysis a{c,state,change};bool rejected=false;unsigned result=0;
        try{result=c.readCurrentMetadata(a);}
        catch(const Stop&){rejected=change==ConsumerChange::Stop;}
        catch(const NativeError&){rejected=change==ConsumerChange::ReadError;}
        catch(const vrfusion_native::NativePowerFenceError&){rejected=change==ConsumerChange::Power;}
        catch(const std::runtime_error&){rejected=change==ConsumerChange::Claim||change==ConsumerChange::Generation;}
        const bool ok=change==ConsumerChange::None||change==ConsumerChange::Epoch;
        CHECK(rejected!=ok&&c.abandoned!=ok&&a.observations==(ok?2u:1u)&&result==(ok?17u:0u));
        CHECK(Load64(&state.consumerHeartbeatMs)>0); // prior exact owner observed
        if(change==ConsumerChange::Epoch)CHECK(c.currentEpoch()==4); // caller still finishes/discards normally
    }
    std::cout<<"GPU metadata actual consumer guard, heartbeat, epoch, Stop and abandon PASS\n";
}
#endif
}
int main(){
    PureContract();
#ifdef _WIN32
    NativeAdapterContract();
#endif
#if defined(_WIN32) && defined(VRFUSION_TEST_METADATA_CONSUMER)
    ConsumerContract();
#endif
}
