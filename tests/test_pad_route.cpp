#include "../driver_vrfusion/src/pad_route.h"
#include "../driver_vrfusion/src/driver_command_dispatch.h"
#include <cassert>
#include <iostream>
using namespace vrfusion;
int main() {
    constexpr auto a="11111111111111111111111111111111";
    constexpr auto b="22222222222222222222222222222222";
    constexpr auto c="33333333333333333333333333333333";
    constexpr auto n="1234567890abcdef";
    static_assert(PadRoute::ReadWindowCurrent(100,100));
    static_assert(PadRoute::ReadWindowCurrent(100,349));
    static_assert(!PadRoute::ReadWindowCurrent(100,350));
    static_assert(!PadRoute::ReadWindowCurrent(100,99));
    static_assert(PadRoute::ReadWindowCurrent(UINT64_MAX-249,UINT64_MAX));
    static_assert(!PadRoute::ReadWindowCurrent(UINT64_MAX-250,UINT64_MAX));
    static_assert(!PadRoute::ReadWindowCurrent(UINT64_MAX,0));
    PadRoute r;
    r.Reset(-1);
    auto poll=r.BeginPoll();
    assert(r.Format(n,100)=="PAD_ROUTE:REQ=1234567890abcdef;EPOCH=;IDX=-1;SLOT=-1;MASK=0;AGE_MS=99999");
    assert(r.PrepareObservation(poll,1,false,100));
    r.Observe(poll,1,16,false,100,a);
    PadRouteCommand map{n,a,-1,1,2,8,1};
    assert(r.Authorizes(map,350)&&!r.Authorizes(map,351));
    assert(r.Format(n,101)=="PAD_ROUTE:REQ=1234567890abcdef;EPOCH=11111111111111111111111111111111;IDX=-1;SLOT=1;MASK=16;AGE_MS=1");
    assert(!r.PrepareObservation(poll,1,false,110));
    r.Observe(poll,1,32,false,110,b); // no rotation when same route
    assert(r.Authorizes(map,110));
    r.Lose(poll);assert(!r.Authorizes(map,110));
    assert(r.PrepareObservation(poll,1,true,111));
    r.Observe(poll,1,8,true,111,b);
    assert(!r.Authorizes(map,111));map.epoch=b;assert(r.Authorizes(map,111));
    r.Request(0);r.Request(-1); // ABA before old poll returns
    r.Observe(poll,1,4,false,112,c);
    assert(!r.Authorizes(map,112));
    poll=r.BeginPoll();
    assert(r.PrepareObservation(poll,1,false,113));
    r.Observe(poll,1,4,false,113,c);
    map.epoch=c;assert(r.Authorizes(map,113));
    assert(r.PrepareObservation(poll,1,false,364)); // observation gap invalidates epoch
    assert(!r.Authorizes(map,364));
    r.Observe(poll,1,4,false,364,a); // old epoch never reused
    assert(!r.Authorizes(map,364));
    assert(!r.PrepareObservation(poll,1,false,365)); // failed RNG/collision remains unknown
    r.Observe(poll,1,4,false,365);
    assert(!r.Authorizes(map,365));
    r.Reset(-1);poll=r.BeginPoll();
    r.Observe(poll,1,0,false,366,b);assert(!r.Fresh(366)); // provider reuse rejected
    r.Observe(poll,-1,65535,false,367);
    assert(r.Format(n,367)=="PAD_ROUTE:REQ=1234567890abcdef;EPOCH=;IDX=-1;SLOT=-1;MASK=0;AGE_MS=0");
    r.Request(2);poll=r.BeginPoll();
    r.Observe(poll,1,2,false,368,c);assert(!r.Fresh(368));
    {
        PadRoute menu;menu.Reset(-1);auto p=menu.BeginPoll();menu.Observe(p,2,0,false,100,a);
        assert(!menu.MenuScope(1,true,101).Valid()); // auto slot is not an explicit selection
        menu.Request(2);p=menu.BeginPoll();menu.Observe(p,2,0,false,110,b);
        auto scope=menu.MenuScope(1,true,110);assert(scope.Valid());
        assert(!menu.MenuScope(1,false,110).Valid()&&!menu.MenuScope(0,true,110).Valid());
        assert(!menu.MenuScope(1,true,360).Valid());
        menu.Lose(p);assert(!menu.MenuScope(1,true,111).Valid());menu.Observe(p,2,0,true,112,c);
        assert(menu.MenuScope(1,true,112).Valid()&&!(scope==menu.MenuScope(1,true,112)));
    }
    PadRouteCommand req;
    const std::string prefix=std::string(n)+" "+a+" ";
    assert(ParsePadRouteMap(prefix+"-1 1 4 8",false,req)&&req.first==4&&req.second==8);
    assert(ParsePadRouteMap(prefix+"1 1 2 5 -1",true,req)&&req.inv==-1);
    for(const auto* bad:{"-1 1 4 0","-1 1 16 8","-1 4 4 8","2 1 4 8","-01 1 4 8","-1 1 04 8","-1 1 4 8 ","-1 1 4 8 x","-1 1 4 999999999999"})
        assert(!ParsePadRouteMap(prefix+bad,false,req));
    for(const auto* bad:{"-1 1 4 5 -1","-1 1 2 -1 -1","-1 1 2 5 0","-1 1 2 6 1"})
        assert(!ParsePadRouteMap(prefix+bad,true,req));
    assert(ParseDriverCommand("GET_PAD").valid&&!ParseDriverCommand("GET_PAD").loopbackOnly);
    assert(ParseDriverCommand(std::string("GET_PAD_ROUTE ")+n).loopbackOnly);
    assert(ParseDriverCommand(std::string("MAP_BTN_ROUTE ")+prefix+"-1 1 4 8").valid);
    assert(!ParseDriverCommand(std::string("MAP_BTN_ROUTE ")+prefix+"-1 1 4 0").valid);
    assert(!ParseDriverCommand(std::string("MAP_BTN_ROUTE ")+prefix+"-1 1 4 8"+std::string("\0",1)).valid);
    int mapping[16]={8,8,3,7,0,8};
    CapturePadButton(mapping,2,8);
    assert(mapping[0]==0&&mapping[1]==0&&mapping[2]==8&&mapping[3]==7&&mapping[5]==0);
    struct Map {int buttons[16]{};int axes[4]{-1,-1,-1,-1};int invert[4]{1,1,1,1};float deadzone=.08f,sensitivity=1.0f;} m;
    PhysicalPadInput phys{};
    phys.buttons[0]=1;phys.buttons[14]=1.0f/255.0f;phys.axes[0]=.5f;
    auto neutral=[&](){return MapPadInput(phys,m,true).Neutral()&&MapPadInput(phys,m,false).Neutral();};
    assert(neutral()); // unmapped held controls do not block
    m.buttons[14]=1;assert(!neutral()); // smallest analog trigger is real scalar activity
    m.buttons[14]=2;assert(neutral()); // same tiny trigger as mapped digital grip is inactive
    phys.buttons[14]=.5f;assert(neutral());phys.buttons[14]=.501f;assert(!neutral());
    m.buttons[14]=0;m.buttons[0]=12;assert(!neutral());m.buttons[0]=0;
    m.axes[3]=0;m.invert[3]=-1;assert(!neutral());
    phys.axes[0]=m.deadzone;assert(neutral());phys.axes[0]=-m.deadzone;assert(neutral());
    phys.axes[0]=.081f;assert(!neutral()); // not joyTouch, but scalar still nonzero
    m.axes[3]=-1;assert(neutral());
    m.axes[0]=4;phys.axes[4]=.2f;assert(!neutral());phys.axes[4]=.01f;assert(neutral());
    PadRouteInputGate gate;
    assert(gate.Begin(true,false,true)); // immediately connected startup unchanged
    assert(!gate.Begin(true,true,true));gate.CompleteNeutral(true,true);assert(gate.Waiting()); // loss, same poll never clears
    assert(!gate.Begin(true,false,false));gate.CompleteNeutral(true,false);assert(gate.Waiting()); // dirty ack
    assert(!gate.Begin(true,false,false));gate.CompleteNeutral(false,true);assert(gate.Waiting()); // no stale release
    assert(!gate.Begin(true,false,false));gate.CompleteNeutral(true,true);assert(!gate.Waiting());
    assert(gate.Begin(true,false,false));
    assert(!gate.Begin(true,false,true));gate.CompleteNeutral(true,true);assert(gate.Waiting()); // stale epoch
    assert(!gate.Begin(false,false,false));gate.CompleteNeutral(true,true);assert(gate.Waiting()); // no physical sample
    assert(!gate.Begin(true,false,true));gate.CompleteNeutral(true,true);assert(gate.Waiting()); // reconnect boundary
    assert(!gate.Begin(true,false,false));gate.CompleteNeutral(true,true);assert(!gate.Waiting());
    PadRouteInputGate disconnected;
    assert(!disconnected.Begin(false,false,false));disconnected.CompleteNeutral(true,true);
    assert(!disconnected.Begin(true,false,true));disconnected.CompleteNeutral(true,true);assert(disconnected.Waiting());
    assert(!disconnected.Begin(true,false,false));disconnected.CompleteNeutral(true,true);assert(!disconnected.Waiting());
    std::cout<<"pad route PASS\n";
}
