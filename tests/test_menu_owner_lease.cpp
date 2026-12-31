#include "../driver_vrfusion/src/menu_owner_wire.h"
#include <cstdlib>
#include <iostream>
using namespace vrfusion::c5;
#define CHECK(x) do{if(!(x)){std::cerr<<#x<<" at "<<__LINE__<<'\n';std::exit(1);}}while(false)
int main(){
    const Identity a{{123,456},1,2},b{{123,457},1,2},c{{123,456},3,2};
    const auto scope=MakeScope(1,1,2,"0123456789abcdef0123456789abcdef",true);
    Lease l;CHECK(!l.Start(a,-1,100));CHECK(l.Start(a,2,100));CHECK(!l.Start(b,2,101));
    CHECK(!l.Renew(b,2,102));CHECK(!l.Renew(c,2,102));CHECK(!l.Renew(a,1,102));CHECK(!l.Renew(a,3,102));
    CHECK(l.Read(a,102).state==State::Pending);CHECK(l.Read(b,102).state==State::Idle);
    const auto t=l.Observe(scope,110);CHECK(t);CHECK(!l.Read(a,110).visible);
    CHECK(!l.Confirm(t,scope,false,111));CHECK(!l.Read(a,111).visible);
    CHECK(!l.Confirm(t,scope,true,112));const auto tFresh=l.Observe(scope,113);CHECK(tFresh);CHECK(l.Confirm(tFresh,scope,true,114));CHECK(l.Read(a,190).visible);
    CHECK(l.Renew(a,2,200));const auto next=l.Observe(scope,201);CHECK(next&&!l.Read(a,201).visible);CHECK(!l.Confirm(tFresh,scope,true,202));

    auto changed=scope;changed.mapVersion++;CHECK(!l.Confirm(next,changed,true,223));
    CHECK(l.Read(a,224).state==State::Retired&&!l.Read(a,224).visible);
    CHECK(!l.Renew(a,3,225));CHECK(!l.Observe(scope,226));l.Close(b);CHECK(!l.Start(c,2,227));l.Close(a);
    CHECK(l.Start(c,2,228));const auto t2=l.Observe(scope,229);CHECK(t2&&t2.session!=t.session);
    CHECK(!l.Confirm(t,scope,true,230));CHECK(!l.Read(c,230).visible);CHECK(l.Confirm(t2,scope,true,231));
    CHECK(!l.Renew(c,2,478));CHECK(l.Read(c,478).state==State::Retired);l.Close(c);
    for(int reason=0;reason<7;++reason){
        CHECK(l.Start(a,2,1000));auto s=scope;
        if(reason==0)s.slot=1;
        if(reason==1)s.reserved=false;
        if(reason==2)s.routeEpoch[0]='?';
        if(reason==3)s.routeGeneration=0;
        if(reason==4)s.mapVersion=0;
        if(reason<5){CHECK(!l.Observe(s,1001));}
        else {CHECK(l.Observe(s,1001)); if(reason==5){s.routeGeneration++;}else{s.routeEpoch[0]='f';}CHECK(!l.Observe(s,1002));}
        CHECK(l.Read(a,1003).state==State::Retired);CHECK(!l.Observe(scope,1004));l.Close(a);
    }
    CHECK(l.Start(a,2,2000));CHECK(l.Observe(scope,2010));CHECK(!l.Observe(scope,2009));CHECK(l.Read(a,2011).state==State::Retired);l.Close(a);
    CHECK(l.Start(a,2,3000));auto stale=l.Observe(scope,3010);CHECK(!l.Confirm(stale,scope,true,3110));CHECK(l.Read(a,3110).state==State::Retired);
    Request q{};q.slot=2;q.expectedPid=11;q.expectedCreated=22;q.nonceHigh=1;q.nonceLow=2;q.heartbeat=1;
    const Peer self{11,22};CHECK(Valid(q,self)&&!Valid(q,{11,23}));
    Receipt r{State::Armed,7,1,4000,true};auto reply=MakeReply(q,r);
    CHECK(Valid(reply,q,7,4099));CHECK(!Valid(reply,q,7,4100));CHECK(!Valid(reply,q,8,4001));
    auto wrong=q;++wrong.heartbeat;CHECK(SameSession(q,wrong)&&!Valid(reply,wrong,7,4001));
    ++wrong.slot;CHECK(!SameSession(q,wrong));wrong=q;wrong.reserved=1;CHECK(!Valid(wrong,self));
    r.state=State::Retired;reply=MakeReply(q,r);CHECK(!reply.visible&&Valid(reply,q,7,4500));
    reply.visible=1;CHECK(!Valid(reply,q,7,4001));
    std::cout<<"C5_MENU_OWNER_LEASE_PASS\n";
}
