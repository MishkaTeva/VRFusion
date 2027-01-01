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
    unsigned writes=0;
    void probe(Revoke at){if(revoke==at)live=false;}
};
extern "C" {
H2SelectedHandle* h2_selected_begin(const uint16_t*,size_t,H2SelectedRoute,H2SelectedCallbacks cb){
    return static_cast<H2SelectedHandle*>(cb.context);
}
void h2_selected_free(H2SelectedHandle*){}
void h2_selected_retire(H2SelectedHandle* h){h->retired=true;}
int32_t h2_selected_open(H2SelectedHandle* h,H2SelectedScope,uint32_t){return !h->retired;}
int32_t h2_selected_current(H2SelectedHandle* h){h->probe(Revoke::Current);return !h->retired;}
int32_t h2_selected_window(H2SelectedHandle* h,uint32_t){h->probe(Revoke::Window);return !h->retired;}
ptrdiff_t h2_selected_write(H2SelectedHandle* h,const uint8_t*,size_t n){
    ++h->writes;h->probe(Revoke::Write);return static_cast<ptrdiff_t>(n);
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
int main(){
    bool pass=true;
    const struct {Revoke at;const char* name;} cases[]={
        {Revoke::Current,"current before write"},{Revoke::Window,"window"},
        {Revoke::Bind,"bind"},{Revoke::Throw,"throwing bind"},{Revoke::Write,"write"},
        {Revoke::Poll,"poll"},{Revoke::Flush,"flush"},{Revoke::Never,"explicit close"}};
    for(const auto& test:cases){
        if(!CheckLease(test.at)){std::cerr<<"source fence failure: "<<test.name<<'\n';pass=false;}
    }
    if(!pass)return 1;
    std::cout<<"H2 selected source revocation PASS\n";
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
