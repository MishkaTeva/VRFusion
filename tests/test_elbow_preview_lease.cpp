#include "../driver_vrfusion/src/elbow_preview_lease.h"
#include <cassert>
#include <iostream>
using namespace vrfusion;
int main(){
    using R=ElbowPreviewLease::Reply;
    const std::string epoch="0123456789abcdef0123456789abcdef";
    KinectActiveRoute route;std::copy(epoch.begin(),epoch.end(),route.epoch.begin());route.slot=2;
    auto req=[&](const char* nonce,uint64_t deadline){static_cast<void>(deadline);ElbowPreviewCommand q;q.target={nonce,epoch,2};q.deadline=deadline;return q;};
    ElbowPreviewCommand p;assert(ParseElbowPreview("1234567890abcdef 0123456789abcdef0123456789abcdef 2 1100",p));assert(p.deadline==1100);
    for(auto raw:{"1234567890abcdef 0123456789abcdef0123456789abcdef 2 01100","1234567890abcdef 0123456789abcdef0123456789abcdef 2 0","1234567890abcdef 0123456789abcdef0123456789abcdef 2 18446744073709551616","1234567890abcdef 0123456789abcdef0123456789abcdef 2 1100 extra"})assert(!ParseElbowPreview(raw,p));
    ElbowPreviewLease lease;p=req("1111111111111111",1100);assert(lease.Start(route,p,1000,true)==R::Accepted);
    assert(!lease.ObserveFrame(route,1000,1000,true));assert(lease.ObserveFrame(route,1002,1001,true));assert(!lease.ObserveFrame(route,1002,1003,true));
    assert(lease.Start(route,p,1003,true)==R::Replay);auto q=req("2222222222222222",1200);assert(lease.Start(route,q,1004,true)==R::Busy);
    assert(lease.Cancel(route,q.target)==R::Stale);assert(lease.Cancel(route,p.target)==R::Cancelled);assert(!lease.ObserveFrame(route,1005,1004,true));assert(lease.Start(route,p,1005,true)==R::Replay);
    q=req("3333333333333333",1300);assert(lease.Start(route,q,1006,false)==R::Refused);assert(lease.Start(route,q,1007,true)==R::Replay);
    q=req("4444444444444444",2008);assert(lease.Start(route,q,1007,true)==R::Stale);q.deadline=1300;assert(lease.Start(route,q,1007,true)==R::Accepted);
    assert(!lease.ObserveFrame(route,1010,1009,false));assert(!lease.ObserveFrame(route,1011,1010,true));
    q=req("5555555555555555",1300);assert(lease.Start(route,q,1011,true)==R::Accepted);assert(!lease.ObserveFrame(route,16011,16010,true));
    q=req("6666666666666666",17000);assert(lease.Start(route,q,16012,true)==R::Accepted);auto other=route;other.slot=1;assert(!lease.ObserveFrame(other,16013,16013,true));
    assert(lease.Start(route,q,16014,true)==R::Replay);
    std::cout<<"ELBOW_PREVIEW_LEASE_PASS\n";
}
