#undef NDEBUG
#include "l4_native_intent.h"
#include <cassert>
#include <iostream>
using namespace vrfusion_native::l4;
int main(){
    const auto p=ParseProducer(L"123:133444555666777888");
    assert(p.pid==123&&p.created==133444555666777888ULL&&Allowed(p,true,true,true,false));
    assert(!Allowed(p,false,true,true,false)&&!Allowed(p,true,false,true,false)&&
           !Allowed(p,true,true,false,false)&&!Allowed(p,true,true,true,true));
    for(auto invalid:{L"",L"0:12",L"01:12",L"1:0",L"1:01",L":1",L"1:",L"1:2:3",L"+1:2",L"1: 2",L"1:2\n",
            L"4294967296:2",L"1:18446744073709551616",L"1:-1"}){
        assert(!ParseProducer(invalid).pid);
    }
    const auto max=ParseProducer(L"4294967295:18446744073709551615");
    assert(max.pid==UINT32_MAX&&max.created==UINT64_MAX);
    std::cout<<"L4_NATIVE_INTENT_PASS\n";
}
