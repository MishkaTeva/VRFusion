#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <d3d11.h>
#include <dxgi.h>
#include <atomic>
#include <chrono>
#include <iostream>
#include <thread>
#include <string>
#include "menu_owner_win.h"
int main(){
    using namespace vrfusion::c5;
    const auto id=vrfusion::l4::session::Identity(GetCurrentProcess());
    const auto name=L"\\\\.\\pipe\\VRFusionC5Fixture-"+std::to_wstring(id.pid);
    std::atomic<bool> running{true};LocalMenuOwner owner;
    std::thread worker([&]{owner.Worker(running,name.c_str());});
    Sleep(60);
    std::cout<<id.pid<<' '<<id.created<<' '<<"\\\\.\\pipe\\VRFusionC5Fixture-"<<id.pid<<std::endl;
    const auto start=GetTickCount64();uint64_t armed=0;bool published=false;
    while(GetTickCount64()-start<3000){
        const auto now=GetTickCount64();
        const auto scope=MakeScope(1,armed&&now-armed>=500?2:1,2,"0123456789abcdef0123456789abcdef",true);
        const auto ticket=owner.Observe(scope,now);
        if(ticket){if(!armed)armed=now;owner.Confirm(ticket,scope,now-armed>=90,now);published|=now-armed>=90;}
        if(armed&&now-armed>=750)break;
        Sleep(10);
    }
    running=false;worker.join();return armed&&published?0:1;
}
