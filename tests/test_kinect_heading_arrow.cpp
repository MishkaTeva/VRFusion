#include "../driver_vrfusion/src/kinect_heading_arrow.h"
#include <cassert>
#include <cmath>
#include <iostream>
#include <limits>
#include <random>
#include <type_traits>

namespace {
namespace h=vrfusion::heading;
namespace c=vrfusion::coordinates;
constexpr std::uint64_t now=5000;
constexpr h::Scope scope{1,2,3,4,5};
constexpr double pi=3.14159265358979323846;

template<class To,class From>
c::TaggedQuat<To,From> axis(double x,double y,double z,double radians){
    return *c::TaggedQuat<To,From>::FromAxisAngle({x,y,z},{radians});
}

h::Current current(){return {scope,now,true,true};}
h::Reference reference(h::WorldPoint kinect){
    const auto q=axis<c::FloorRoom,c::OpenVrWorld>(0,1,0,0);
    return {scope,h::Provenance::ExplicitConfirmedMeasuredOriginAndFloor,now,now,kinect,
        h::WorldToFloor::FromParts(q,{0,0,0})};
}
h::Pose pose(h::WorldPoint head){
    return {scope,h::Quality::Measured,h::Quality::Measured,now,now,head,
        axis<c::OpenVrWorld,c::HmdLocal>(0,1,0,0)};
}
void expect(const std::optional<h::Arrow>& a,double right,double forward,double tol=1e-10){
    assert(a);
    assert(std::abs(a->right-right)<tol);
    assert(std::abs(a->forward-forward)<tol);
    assert(std::abs(std::hypot(a->right,a->forward)-1.)<tol);
}

void cardinal(){
    auto c=current();auto p=pose({0,1.7,0});
    expect(h::TowardKinect(c,reference({0,.8,-2}),p,now),0,1);
    expect(h::TowardKinect(c,reference({2,3,0}),p,now),1,0);
    expect(h::TowardKinect(c,reference({-2,-1,0}),p,now),-1,0);
    expect(h::TowardKinect(c,reference({0,1,2}),p,now),0,-1);
    expect(h::TowardKinect(c,reference({2,-1,-2}),p,now),std::sqrt(.5),std::sqrt(.5));
    // Changing only yaw moves a fixed calibrated camera from ahead to right.
    p.hmd_to_world=axis<vrfusion::coordinates::OpenVrWorld,vrfusion::coordinates::HmdLocal>(0,1,0,pi/2);
    expect(h::TowardKinect(c,reference({0,.8,-2}),p,now),1,0);
}

struct Vec { double x,y,z; };
Vec add(Vec a,Vec b){return {a.x+b.x,a.y+b.y,a.z+b.z};}
Vec rx(Vec a,double r){return {a.x,a.y*std::cos(r)-a.z*std::sin(r),a.y*std::sin(r)+a.z*std::cos(r)};}
Vec rz(Vec a,double r){return {a.x*std::cos(r)-a.y*std::sin(r),a.x*std::sin(r)+a.y*std::cos(r),a.z};}
Vec ry(Vec a,double r){return {a.x*std::cos(r)+a.z*std::sin(r),a.y,-a.x*std::sin(r)+a.z*std::cos(r)};}
h::WorldPoint world_point(Vec a){return {a.x,a.y,a.z};}

// Independent oracle uses explicit analytic matrix rotations and relative
// angle identity, not TowardKinect's projection/dot or quaternion Rotate.
void analytic_rotated_room(){
    std::mt19937 rng(17023);
    std::uniform_real_distribution<double> angle(-pi,pi);
    std::uniform_real_distribution<double> tilt(-.8,.8);
    std::uniform_real_distribution<double> pitch(-1.25,1.25);
    std::uniform_real_distribution<double> coordinate(-5,5);
    std::uniform_real_distribution<double> radius(.2,8);
    for(int i=0;i<2000;++i){
        const double roll=tilt(rng),incline=tilt(rng),room_yaw=angle(rng);
        const double yaw=angle(rng),look_pitch=pitch(rng),bearing=angle(rng);
        const double distance=radius(rng);
        const Vec room_translation{coordinate(rng),coordinate(rng),coordinate(rng)};
        const Vec floor_head{coordinate(rng),1.7,coordinate(rng)};
        const Vec floor_camera=add(floor_head,{-std::sin(yaw-bearing)*distance,
            coordinate(rng),-std::cos(yaw-bearing)*distance});
        const auto to_world=[&](Vec p){return add(ry(rz(rx(p,incline),roll),room_yaw),room_translation);};
        auto r=reference(world_point(to_world(floor_camera)));
        auto p=pose(world_point(to_world(floor_head)));

        using Q=c::TaggedQuat<c::OpenVrWorld,c::FloorRoom>;
        const Q qx=axis<c::OpenVrWorld,c::FloorRoom>(1,0,0,incline);
        const auto qz=axis<c::OpenVrWorld,c::OpenVrWorld>(0,0,1,roll);
        const auto qy=axis<c::OpenVrWorld,c::OpenVrWorld>(0,1,0,room_yaw);
        const auto world_q=*qy.Compose(*qz.Compose(qx));
        const auto floor_from_world=(*c::RigidTransform<c::OpenVrWorld,c::FloorRoom>::FromParts(
            world_q,{room_translation.x,room_translation.y,room_translation.z})).Inverse();
        assert(floor_from_world);r.world_to_floor=floor_from_world;
        const auto head_pitch=axis<c::FloorRoom,c::HmdLocal>(1,0,0,look_pitch);
        const auto head_yaw=axis<c::FloorRoom,c::FloorRoom>(0,1,0,yaw);
        p.hmd_to_world=world_q.Compose(*head_yaw.Compose(head_pitch));

        expect(h::TowardKinect(current(),r,p,now),std::sin(bearing),std::cos(bearing));
        // A different coordinate origin (translation only) cannot change
        // a calibrated relative direction.
        r.world_to_floor=h::WorldToFloor::FromParts(r.world_to_floor->rotation(),{1e8,-1e8,1e8});
        expect(h::TowardKinect(current(),r,p,now),std::sin(bearing),std::cos(bearing));
    }
}

void freshness_and_generation(){
    const auto valid_c=current();const auto valid_r=reference({0,1,-2});const auto valid_p=pose({0,1.7,0});
    auto C=valid_c;auto R=valid_r;auto P=valid_p;
    C.observed_ms=now-h::kCurrentFreshMs+1;
    R.origin_observed_ms=now-h::kReferenceFreshMs+1;
    R.floor_observed_ms=now-h::kReferenceFreshMs+1;
    P.position_observed_ms=now-h::kPositionFreshMs+1;
    P.orientation_observed_ms=now-h::kOrientationFreshMs+1;
    expect(h::TowardKinect(C,R,P,now),0,1);
    for(auto time:{std::uint64_t{0},now+1,now-h::kCurrentFreshMs}){
        C=valid_c;C.observed_ms=time;assert(!h::TowardKinect(C,valid_r,valid_p,now));
    }
    for(auto time:{std::uint64_t{0},now+1,now-h::kReferenceFreshMs}){
        R=valid_r;R.origin_observed_ms=time;assert(!h::TowardKinect(valid_c,R,valid_p,now));
        R=valid_r;R.floor_observed_ms=time;assert(!h::TowardKinect(valid_c,R,valid_p,now));
    }
    for(auto time:{std::uint64_t{0},now+1,now-h::kPositionFreshMs}){
        P=valid_p;P.position_observed_ms=time;assert(!h::TowardKinect(valid_c,valid_r,P,now));
    }
    for(auto time:{std::uint64_t{0},now+1,now-h::kOrientationFreshMs}){
        P=valid_p;P.orientation_observed_ms=time;assert(!h::TowardKinect(valid_c,valid_r,P,now));
    }
    // Any independent lifetime change retires both captured evidence sets.
    for(auto member:{&h::Scope::session,&h::Scope::kinect,&h::Scope::calibration,
                     &h::Scope::floor,&h::Scope::pose}){
        C=valid_c;C.scope.*member+=1;assert(!h::TowardKinect(C,valid_r,valid_p,now));
        C=valid_c;C.scope.*member=0;assert(!h::TowardKinect(C,valid_r,valid_p,now));
        R=valid_r;R.scope.*member+=1;assert(!h::TowardKinect(valid_c,R,valid_p,now));
        P=valid_p;P.scope.*member+=1;assert(!h::TowardKinect(valid_c,valid_r,P,now));
    }
    C=valid_c;C.kinect_motion_stable=false;assert(!h::TowardKinect(C,valid_r,valid_p,now));
    C=valid_c;C.reference_current=false;assert(!h::TowardKinect(C,valid_r,valid_p,now));
    R=valid_r;R.provenance=h::Provenance::Unknown;assert(!h::TowardKinect(valid_c,R,valid_p,now));
    for(auto q:{h::Quality::Missing,h::Quality::Held,h::Quality::Inferred,h::Quality::Frozen}){
        P=valid_p;P.position_quality=q;assert(!h::TowardKinect(valid_c,valid_r,P,now));
        P=valid_p;P.orientation_quality=q;assert(!h::TowardKinect(valid_c,valid_r,P,now));
    }
}

void missing_and_degenerate(){
    auto C=current();auto R=reference({0,1,-2});auto P=pose({0,1.7,0});
    auto bad_r=R;bad_r.kinect_origin.reset();assert(!h::TowardKinect(C,bad_r,P,now));
    bad_r=R;bad_r.world_to_floor.reset();assert(!h::TowardKinect(C,bad_r,P,now));
    auto bad_p=P;bad_p.head.reset();assert(!h::TowardKinect(C,R,bad_p,now));
    bad_p=P;bad_p.hmd_to_world.reset();assert(!h::TowardKinect(C,R,bad_p,now));
    const auto nan=std::numeric_limits<double>::quiet_NaN(),inf=std::numeric_limits<double>::infinity();
    for(auto v:{nan,inf}){
        bad_r=R;bad_r.kinect_origin=h::WorldPoint{v,1,-2};assert(!h::TowardKinect(C,bad_r,P,now));
        bad_p=P;bad_p.head=h::WorldPoint{0,v,0};assert(!h::TowardKinect(C,R,bad_p,now));
    }
    assert(!h::TowardKinect(C,reference({0,20,0}),P,now));
    assert(!h::TowardKinect(C,reference({.099,1.7,0}),P,now));
    expect(h::TowardKinect(C,reference({.1,1.7,0}),P,now),1,0);
    assert(!h::TowardKinect(C,reference({0,1.7,100.001}),P,now));
    bad_p=P;bad_p.hmd_to_world=axis<c::OpenVrWorld,c::HmdLocal>(1,0,0,pi/2);
    assert(!h::TowardKinect(C,R,bad_p,now));
    bad_p.hmd_to_world=axis<c::OpenVrWorld,c::HmdLocal>(1,0,0,std::acos(.249));
    assert(!h::TowardKinect(C,R,bad_p,now));
    bad_p.hmd_to_world=axis<c::OpenVrWorld,c::HmdLocal>(1,0,0,std::acos(.251));
    expect(h::TowardKinect(C,R,bad_p,now),0,1);
}
}
int main(){
    cardinal();analytic_rotated_room();freshness_and_generation();missing_and_degenerate();
    std::cout<<"KINECT_HEADING_ARROW_PASS (2000 independent analytic cases)\n";
}
