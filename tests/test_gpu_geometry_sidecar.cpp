#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#undef NDEBUG
#include "../driver_vrfusion/src/gpu_geometry_sidecar.h"
#include "../tools/native_nvenc/center_qp_runtime.h"
#include <algorithm>
#include <cassert>
#include <iostream>
using namespace vrfusion_gpu_stream;
using namespace vrfusion_gpu_stream::geometry;
int main(){
    static_assert(sizeof(State)==192&&sizeof(Slot)==24&&kVersion==2);
    using vrfusion::VirtualProjectionCenter2;
    constexpr auto center=VirtualProjectionCenter2(vrfusion::kRawProjection,1080,1080);
    static_assert(center.x2==1080&&center.y2==1080);
    static_assert(VirtualProjectionCenter2({-1,2,-1,1},1080,1080).x2==0);
    const auto pid=GetCurrentProcessId();
    const uint64_t gen=(GetTickCount64()<<16)|static_cast<uint64_t>(pid);
    assert(gen!=0);
    wchar_t name[128];Name(name,pid,gen);
    HANDLE h=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(Table),name);
    assert(h&&GetLastError()!=ERROR_ALREADY_EXISTS);
    auto* p=static_cast<Table*>(MapViewOfFile(h,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(Table)));assert(p);
    Initialize(*p,pid,gen);
    Reader r;Frame f{};
    assert(r.Open(pid,gen));
    assert(!r.ReadHeld(pid,gen,0,1,2,100,true,f));
    for(int shift=-120;shift<=120;++shift){
        p->slots[0]=MakeFrame(1,2,100,shift);
        assert(r.ReadHeld(pid,gen,0,1,2,100,true,f)&&f.shift==shift&&f.leftX2==1080&&f.rightY2==1080);
        assert(!r.ReadHeld(pid,gen,0,1,2,100,false,f)&&f.scene==0);
        assert(!r.ReadHeld(pid,gen,0,2,2,100,true,f));
        assert(!r.ReadHeld(pid,gen,0,1,4,100,true,f));
        assert(!r.ReadHeld(pid,gen,0,1,2,101,true,f));
        assert(!r.ReadHeld(pid,gen^0x100000000ull,0,1,2,100,true,f));
        assert(!r.ReadHeld(pid,gen,kSlots,1,2,100,true,f));
    }
    using namespace vrfusion_native::qp_preview;
    Map map{};
    assert(SessionAllowed(true,true,30,60,false));
    assert(!SessionAllowed(false,true,30,60,false)&&!SessionAllowed(true,false,30,60,false)&&
           !SessionAllowed(true,true,0,60,false)&&!SessionAllowed(true,true,30,61,false)&&
           !SessionAllowed(true,true,30,60,true));
    for(int shift=-120;shift<=120;++shift){
        p->slots[0]=MakeFrame(2,2,200,shift);
        assert(BuildHeld(r,pid,gen,0,2,2,200,true,map));
        assert(std::find(map.begin(),map.end(),int8_t{-3})!=map.end());
        assert(map[67]==0); // SBS seam-crossing macroblock
        assert(!BuildHeld(r,pid,gen,0,2,2,201,true,map));
        assert(std::all_of(map.begin(),map.end(),[](auto n){return n==0;}));
    }
    assert(BuildHeld(r,pid,gen,0,2,3,200,true,map));
    assert(std::all_of(map.begin(),map.end(),[](auto n){return n==0;}));
    assert(!BuildHeld(r,pid,gen,0,2,3,200,false,map));
    p->slots[0]=MakeFrame(1,3,100,0);
    assert(!r.ReadHeld(pid,gen,0,1,3,100,true,f));
    p->slots[0]=MakeFrame(1,2,100,121);
    assert(!r.ReadHeld(pid,gen,0,1,2,100,true,f));
    p->slots[0]=MakeFrame(1,2,100,0);p->slots[0].rightX2=1079;
    assert(!r.ReadHeld(pid,gen,0,1,2,100,true,f));
    p->slots[0]=MakeFrame(1,2,100,0);p->bytes--;
    assert(!r.ReadHeld(pid,gen,0,1,2,100,true,f));
    Initialize(*p,pid,gen);
    p->slots[0]=MakeFrame(1,2,100,0);
    assert(r.ReadHeld(pid,gen,0,1,2,100,true,f));
    r.Close();
    assert(!r.ReadHeld(pid,gen,0,1,2,100,true,f));
    UnmapViewOfFile(p);CloseHandle(h);
    assert(!r.Open(pid,gen));
    std::cout<<"A5 virtual projection exact keyed sidecar receipt, read-only mapping and 241 shifts PASS\n";
}
