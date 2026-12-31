#include "../driver_vrfusion/src/physical_yaw_turn_preview.h"
#include <cassert>
#include <cmath>
#include <iostream>
#include <limits>
#include <type_traits>

namespace {
namespace y=vrfusion::physical_yaw;
static_assert(!std::is_copy_constructible_v<y::Preview>);
constexpr y::Scope scope{1,2,3,4,5};
y::Sample sample(std::uint64_t time,double yaw,double error=.2) {
    return {scope,time,yaw,error,true,true,true,true};
}
double wrap(double a) { return a-360.*std::floor((a+180.)/360.); }
void expect(y::Preview& p,std::uint64_t now,double turns,double error=.4/360.) {
    const auto r=p.read(true,scope,true,now);
    assert(r && std::abs(r->net_head_turns-turns)<1e-10);
    assert(std::abs(r->absolute_error_turns-error)<1e-10);
}
void full_turns() {
    for (double direction:{-1.,1.}) {
        y::Preview p; constexpr std::uint64_t start=1000;
        assert(p.reset(true,true,1,sample(start,179.),start));
        expect(p,start,0.);
        for (std::uint64_t i=1;i<=360;++i) {
            // Independent constant yaw path crosses the +/-180 discontinuity
            // three times. Software recenter never appears on this interface.
            const auto time=start+i*10;
            const auto rotation=direction*3.*static_cast<double>(i);
            assert(p.observe(true,sample(time,wrap(179.+rotation)),time));
            expect(p,time,rotation/360.);
        }
        for (std::uint64_t i=1;i<=360;++i) {
            const auto time=start+(360+i)*10;
            const auto rotation=direction*(1080.-3.*static_cast<double>(i));
            assert(p.observe(true,sample(time,wrap(179.+rotation)),time));
            expect(p,time,rotation/360.);
        }
    }
}
void losses() {
    for(int cause=0;cause<14;++cause) {
        y::Preview p; assert(p.reset(true,true,1,sample(1000,0.),1000));
        assert(p.observe(true,sample(1010,3.),1010));
        auto s=sample(1020,6.); auto now=std::uint64_t{1020}; bool enabled=true;
        switch(cause) {
        case 0: s.scope.sensor++; break;
        case 1: s.scope.floor++; break;
        case 2: s.scope.pose_epoch++; break;
        case 3: s.scope.physical_basis++; break;
        case 4: s.measured_physical_basis=false; break;
        case 5: s.basis_stable=false; break;
        case 6: s.drift_bound_valid=false; break;
        case 7: s.observed_ms=1009; break;
        case 8: s.observed_ms=1021; break;
        case 9: enabled=false; break;
        case 10: s.yaw_degrees=180.; break;
        case 11: s.yaw_degrees=std::numeric_limits<double>::quiet_NaN(); break;
        case 12: now=1009; break;
        case 13: s.rate_bound_valid=false; break;
        default: assert(false);
        }
        assert(!p.observe(enabled,s,now));
        assert(!p.read(true,scope,true,1030));
        assert(!p.observe(true,sample(1040,9.),1040));
        assert(!p.reset(true,true,1,sample(1050,0.),1050));
        assert(p.reset(true,true,2,sample(1060,0.),1060)); expect(p,1060,0.);
    }
}
void bounds() {
    y::Preview p;
    assert(!p.reset(false,true,1,sample(1000,0.),1000));
    assert(!p.reset(true,true,1,sample(1000,0.),1000));
    assert(!p.reset(true,false,2,sample(1000,0.),1000));
    assert(!p.reset(true,true,3,sample(1000,0.,5.001),1000));
    assert(!p.reset(true,true,4,sample(1000,0.,-1.),1000));
    assert(p.reset(true,true,5,sample(1000,0.,3.),1000));
    assert(p.observe(true,sample(1010,9.,2.),1010));
    expect(p,1010,9./360.,5./360.);
    assert(p.observe(true,sample(1010,9.,2.),1099));
    expect(p,1109,9./360.,5./360.);
    assert(!p.read(true,scope,true,1110));
    assert(p.reset(true,true,6,sample(1120,0.,0.),1120));
    assert(!p.observe(true,sample(1130,7.201,0.),1130));
    assert(p.reset(true,true,7,sample(1140,0.),1140));
    assert(!p.observe(true,sample(1240,0.),1240)); // exact gap boundary
    assert(p.reset(true,true,8,sample(1250,0.),1250));
    assert(!p.observe(true,sample(1250,1.),1250)); // conflicting duplicate
    assert(p.reset(true,true,9,sample(1260,0.),1260));
    assert(!p.read(true,scope,false,1260));
    assert(!p.read(true,scope,true,1260));
    assert(p.reset(true,true,10,sample(1270,0.),1270));
    p.stop(); assert(!p.read(true,scope,true,1270));
}
void duration_and_overflow() {
    y::Preview p;
    assert(p.reset(true,true,1,sample(1000,0.),1000));
    for(std::uint64_t ms=1010;ms<301000;ms+=10) assert(p.observe(true,sample(ms,0.),ms));
    assert(!p.observe(true,sample(301000,0.),301000));
    const auto end=std::numeric_limits<std::uint64_t>::max();
    assert(p.reset(true,true,2,sample(end-50,0.),end-50));
    assert(p.observe(true,sample(end-40,1.),end-40));
    expect(p,end,1./360.);
    assert(!p.read(true,scope,true,end-1));
}
}
int main() {
    full_turns(); losses(); bounds(); duration_and_overflow();
    std::cout << "PHYSICAL_YAW_TURN_PREVIEW_PASS\n";
}
