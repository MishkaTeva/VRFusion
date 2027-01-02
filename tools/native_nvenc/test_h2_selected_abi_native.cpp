// No ADB server or device query. The default build links the real Rust ABI.
// Also build /DVRFUSION_TEST_SELECTED_SOURCE without the Rust library to
// revoke the source synchronously inside otherwise successful ABI calls.
#include "h2_selected_transport.h"
#include <cassert>
#include <iostream>
#ifdef _WIN32
#ifdef VRFUSION_TEST_SELECTED_SOURCE
enum class Revoke { Bind, Throw, Current, Window, Write, Poll, Flush, Never };
struct H2SelectedHandle {
    Revoke revoke;
    bool live=true,retired=false;
    unsigned writes=0,currentProbes=0;
    int64_t tick=0,currentDelay=-1;
    size_t writeLimit=(std::numeric_limits<size_t>::max)();
    void probe(Revoke at){if(revoke==at)live=false;}
};
extern "C" {
H2SelectedHandle* h2_selected_begin(const uint16_t*,size_t,H2SelectedRoute,H2SelectedCallbacks cb){
    return static_cast<H2SelectedHandle*>(cb.context);
}
void h2_selected_free(H2SelectedHandle*){}
void h2_selected_retire(H2SelectedHandle* h){h->retired=true;}
int32_t h2_selected_open(H2SelectedHandle* h,H2SelectedScope,uint32_t){return !h->retired;}
int32_t h2_selected_current(H2SelectedHandle* h){
    ++h->currentProbes;
    if(h->currentDelay>=0){h->tick=h->currentDelay;h->currentDelay=-1;}
    h->probe(Revoke::Current);return !h->retired;
}
int32_t h2_selected_window(H2SelectedHandle* h,uint32_t){h->probe(Revoke::Window);return !h->retired;}
ptrdiff_t h2_selected_write(H2SelectedHandle* h,const uint8_t*,size_t n){
    ++h->writes;h->probe(Revoke::Write);return static_cast<ptrdiff_t>((std::min)(n,h->writeLimit));
}
ptrdiff_t h2_selected_poll(H2SelectedHandle* h,uint8_t*,size_t){h->probe(Revoke::Poll);return 0;}
int32_t h2_selected_flush(H2SelectedHandle* h){h->probe(Revoke::Flush);return 1;}
}
static bool CheckLease(Revoke at){
    using namespace vrfusion_native::h2;
    H2SelectedHandle h{at};
    auto t=SelectedSenderTransport::Begin(L"",{},{&h,nullptr,nullptr});
    if(!t||!t->Open({1,2,-3,4,1,1600,800,60000}))return false;
    unsigned probes=0;
    bool ok=t->BindSourceFence([&]{
        ++probes;
        if(at==Revoke::Throw&&probes==1)throw 1;
        if(at==Revoke::Bind&&probes==1)return false;
        return h.live;
    });
    uint8_t byte=0;
    if(at!=Revoke::Bind&&at!=Revoke::Throw){
        if(!ok)return false;
        if(at==Revoke::Window)ok=t->Window(500);
        else if(at==Revoke::Poll)ok=t->Poll(&byte,1)>=0;
        else if(at==Revoke::Flush)ok=t->Flush();
        else ok=t->Write(&byte,1)==1; // Current must fence the write itself.
    }
    if(at==Revoke::Never){
        if(!ok||!t->Window(500)||t->Poll(&byte,1)!=0||!t->Flush())return false;
        t->Close();
    }else if(ok||(at!=Revoke::Bind&&at!=Revoke::Throw&&h.live))return false;
    h.live=true;
    const unsigned before=probes;
    return !t->Current()&&t->Write(&byte,1)<0&&probes==before&&h.retired&&!t->Intent()
        &&h.writes==((at==Revoke::Write||at==Revoke::Never)?1u:0u);
}
static bool CheckFirstWriteAge(int delay,bool invalid=false,bool throwing=false,bool revoke=false){
    using namespace vrfusion_native;
    using namespace vrfusion_native::h2;
    H2SelectedHandle h{Revoke::Never};
    auto t=SelectedSenderTransport::Begin(L"",{},{&h,nullptr,nullptr});
    if(!t||!t->Open({1,2,-3,4,1,1600,800,60000})||!t->BindSourceFence([&]{return h.live;}))return false;
    unsigned observations=0;
    const auto age=[&]()->FrameAge{
        ++observations;
        // The real C++ selected transport calls the actual ABI Current
        // before this fence. Simulate latency inside that exact callback.
        if(h.currentProbes!=1||h.tick!=delay)return FrameAge::Invalid;
        if(throwing)throw std::runtime_error("synthetic age observer");
        if(invalid)return FrameAge::Invalid;
        return ClassifySourceAge(1000,1000+h.tick,1000);
    };
    h.currentDelay=delay;h.writeLimit=1;
    if(revoke)h.revoke=Revoke::Current;
    const uint8_t data[]={1,2,3};
    const auto written=t->WriteFirst(data,sizeof(data),SourceAgeFence::Bind(age));
    if(revoke)return written<0&&h.writes==0&&observations==0&&h.retired&&!t->Intent();
    if(observations!=1||h.currentProbes!=1)return false;
    if(invalid||throwing||delay>100){
        // SenderSession retires the already-admitted record on this failure;
        // no native write happened. The borrowed fence cannot be reused.
        if(written!=-1||h.writes!=0)return false;
        t->Close();return h.retired&&!t->Intent()&&t->Write(data,1)<0&&h.writes==0;
    }
    if(written!=1||h.writes!=1||h.retired)return false;
    // A positive header prefix already entered the ABI, so age cannot cut
    // its continuation. The exact owner fence remains in force instead.
    h.tick=101;h.writeLimit=2;
    if(t->Write(data+1,2)!=2||h.writes!=2||observations!=1)return false;
    h.revoke=Revoke::Current;
    return t->Write(data,1)<0&&h.writes==2&&h.retired&&!t->Intent();
}
int main(){
    bool pass=true;
    const struct {Revoke at;const char* name;} cases[]={
        {Revoke::Current,"current before write"},{Revoke::Window,"window"},
        {Revoke::Bind,"bind"},{Revoke::Throw,"throwing bind"},{Revoke::Write,"write"},
        {Revoke::Poll,"poll"},{Revoke::Flush,"flush"},{Revoke::Never,"explicit close"}};
    for(const auto& test:cases){
        if(!CheckLease(test.at)){std::cerr<<"source fence failure: "<<test.name<<'\n';pass=false;}
    }
    for(int age:{99,100,101}){
        if(!CheckFirstWriteAge(age)){std::cerr<<"first ABI source age failure: "<<age<<'\n';pass=false;}
    }
    if(!CheckFirstWriteAge(99,true)||!CheckFirstWriteAge(99,false,true)||!CheckFirstWriteAge(101,false,false,true)){
        std::cerr<<"first ABI invalid age or owner revoke failure\n";pass=false;
    }
    if(!pass)return 1;
    std::cout<<"H2 selected source revocation and first ABI frame age PASS\n";
}
#else
namespace {
int32_t Current(void*,uint64_t,uint64_t,const H2SelectedScope*){assert(false&&"invalid route must not touch owner");return 0;}
void Close(void* context){++*static_cast<unsigned*>(context);}
}
int main(){
    using namespace vrfusion_native::h2;
    static_assert(sizeof(H2SelectedRoute)==48&&sizeof(H2SelectedCallbacks)==24&&sizeof(H2SelectedScope)==48);
    unsigned closes=0;H2SelectedCallbacks cb{&closes,Current,Close};H2SelectedRoute invalid{};
    assert(!SelectedSenderTransport::Begin(L"",invalid,cb));assert(closes==1);
    const Scope s{1,2,-3,4,1,1600,800,60000};const auto ffi=NativeScope(s);assert(ffi.generation==UINT64_MAX-2&&ffi.width==1600);
    assert(h2_selected_prepare(nullptr,100)==0&&h2_selected_open(nullptr,ffi,100)==0&&h2_selected_poll(nullptr,nullptr,0)==-1);
    h2_selected_free(nullptr);std::cout<<"H2 selected native ABI invalid route ownership PASS\n";
}
#endif
#endif
