// ABI layout and invalid-owned-route test only. No ADB server or device query.
#include "h2_selected_transport.h"
#include <cassert>
#include <iostream>
#ifdef _WIN32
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
