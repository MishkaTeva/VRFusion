#include "../driver_vrfusion/src/rotational_timewarp_preview.h"
#include "../driver_vrfusion/src/stereo_layout.h"
#include <cstdlib>
#include <iostream>
#include <limits>
#include <type_traits>
#include <array>

using namespace vrfusion::rotational_timewarp_preview;
namespace c=vrfusion::coordinates;
#define CHECK(x) do {if(!(x)){std::cerr<<"failed: "<<#x<<" at "<<__LINE__<<'\n';std::exit(1);}}while(false)
static_assert(kEyeWidth==vrfusion::kEyeWidth&&kEyeHeight==vrfusion::kEyeHeight);
static_assert(!std::is_convertible_v<Uv<Eye::Left>,Uv<Eye::Right>>);
static_assert(!std::is_convertible_v<c::TaggedQuat<c::OpenVrWorld,c::HmdLocal>,Orientation>);
static constexpr Scope scope{0x100000001ULL,0x100000002ULL,0x100000003ULL,
    0x100000004ULL,0x100000005ULL,Provenance::Synthetic};
static constexpr double pi=3.14159265358979323846;
struct Vec {double x,y,z;};
static double Rad(double degrees){return degrees*pi/180.0;}
static Vec Normalize(Vec v){
    const double n=std::sqrt(v.x*v.x+v.y*v.y+v.z*v.z);
    return {v.x/n,v.y/n,v.z/n};
}
// Independent Rodrigues vector oracle, explicitly not TaggedQuat::Rotate.
static Vec Rotate(Vec v,Vec axis,double a){
    axis=Normalize(axis);
    const double cs=std::cos(a),sn=std::sin(a);
    const double dot=v.x*axis.x+v.y*axis.y+v.z*axis.z;
    return {v.x*cs+(axis.y*v.z-axis.z*v.y)*sn+axis.x*dot*(1-cs),
            v.y*cs+(axis.z*v.x-axis.x*v.z)*sn+axis.y*dot*(1-cs),
            v.z*cs+(axis.x*v.y-axis.y*v.x)*sn+axis.z*dot*(1-cs)};
}
static Orientation Axis(Vec axis,double degrees){
    return *Orientation::FromAxisAngle({axis.x,axis.y,axis.z},{Rad(degrees)});
}
static Orientation Negate(Orientation q){
    return *Orientation::FromComponents(-q.w(),-q.x(),-q.y(),-q.z());
}
static Request Make(Orientation rendered,Orientation current){
    Request r{};
    r.explicitOptIn=true;r.selected=scope;
    r.frame={scope,71,100,100000,vrfusion::kStereoWidth,vrfusion::kStereoHeight,
        Color::Sdr,SourceOrientation::UprightUnflipped,true,true,true};
    r.rendered={scope,71,100,99000,rendered};
    r.current={scope,101,110000,current};
    r.outputColor=Color::Sdr;r.outputOrientation=SourceOrientation::UprightUnflipped;
    r.outputUndistortedRaySpace=true;r.nowUs=115000;
    return r;
}
template<Eye E> static void Unknown(const Mapping<E>& m){
    CHECK(m.status==Status::Unknown&&!m.source);
}
template<Eye E> static void ExactBypass(const Mapping<E>& m,Uv<E> uv){
    CHECK(m.status==Status::Bypass&&m.source&&m.source->u==uv.u&&m.source->v==uv.v);
}
template<Eye E> static void CheckOracle(const Request& req,Uv<E> out,Vec expected,Tangents<E> tangents){
    const auto actual=Map(req,out);
    if(expected.z>=-1e-9){
        CHECK(actual.status==Status::Behind&&!actual.source);return;
    }
    const double u=(expected.x/(-expected.z)-tangents.left)/(tangents.right-tangents.left);
    const double v=(-expected.y/(-expected.z)-tangents.top)/(tangents.bottom-tangents.top);
    if(u<0||u>1||v<0||v>1){
        CHECK(actual.status==Status::Outside&&!actual.source);return;
    }
    const double guard=(0.5+req.guardInsetPx)/kEyeWidth;
    if(u<guard||u>1-guard||v<guard||v>1-guard){
        CHECK(actual.status==Status::GuardBand&&!actual.source);return;
    }
    CHECK(actual.status==Status::Warped&&actual.source);
    CHECK(std::abs(actual.source->u-u)<1e-11&&std::abs(actual.source->v-v)<1e-11);
    // Per-eye physical SBS coordinates cannot cross the seam, including
    // bilinear half-texel support. No texture fetch is executed here.
    constexpr double origin=E==Eye::Left?0.0:static_cast<double>(kEyeWidth);
    const double px=origin+actual.source->u*kEyeWidth;
    CHECK(px>=origin+0.5-1e-9&&px<=origin+kEyeWidth-0.5+1e-9);
}
template<Eye E> static Vec Ray(Uv<E> uv,Tangents<E> t){
    return {t.left+(t.right-t.left)*uv.u,-(t.top+(t.bottom-t.top)*uv.v),-1};
}
static void SignAndWrap(){
    const auto identity=Axis({0,1,0},0);
    auto r=Make(identity,Axis({0,1,0},5));
    const auto yaw=Map(r,Uv<Eye::Left>{0.5,0.5});
    CHECK(yaw.status==Status::Warped&&yaw.source);
    CHECK(std::abs(yaw.source->u-(0.5-std::tan(Rad(5))/2))<1e-12);
    CHECK(std::abs(yaw.source->v-0.5)<1e-12);
    r=Make(identity,Axis({1,0,0},5));
    const auto pitch=Map(r,Uv<Eye::Right>{0.5,0.5});
    CHECK(pitch.status==Status::Warped&&pitch.source);
    CHECK(std::abs(pitch.source->v-(0.5-std::tan(Rad(5))/2))<1e-12);
    r=Make(identity,Axis({0,0,1},10));
    const auto roll=Map(r,Uv<Eye::Right>{0.75,0.5});
    CHECK(roll.status==Status::Warped&&roll.source&&roll.source->v<0.5);
    // Wrap orientation across ±180°, geometric delta is +2° not -358°.
    r=Make(Axis({0,1,0},179),Axis({0,1,0},-179));
    const auto wrap=Map(r,Uv<Eye::Left>{0.5,0.5});
    CHECK(wrap.status==Status::Warped&&wrap.source);
    CHECK(std::abs(wrap.source->u-(0.5-std::tan(Rad(2))/2))<1e-12);
    r.current.orientation=Negate(*r.current.orientation);
    const auto neg=Map(r,Uv<Eye::Left>{0.5,0.5});
    CHECK(neg.status==wrap.status&&neg.source&&std::abs(neg.source->u-wrap.source->u)<1e-12);
}
static void GridOracle(){
    unsigned count=0;
    for(Vec axis:std::array<Vec,4>{{{1,0,0},{0,1,0},{0,0,1},{0.7,-0.5,0.2}}}){
        for(double deg:{-14.9,-8.0,-0.2,0.2,8.0,14.9}){
            // Rendered reference is tilted; current = rendered * local delta.
            // Independent oracle applies current local delta once, no world
            // reference factor survives. Include a second direct arbitrary
            // basis composition test below.
            const auto render=Axis({0.4,0.2,0.7},53);
            const auto local=*Delta::FromAxisAngle({axis.x,axis.y,axis.z},{Rad(deg)});
            const auto current=*render.Compose(local);
            auto req=Make(render,current);
            req.left={-1.3,0.75,-0.9,1.4};req.right={-0.8,1.2,-1.1,0.65};
            req.guardInsetPx=3.0;
            for(double u:{0.0,0.01,0.11,0.35,0.5,0.77,0.99,1.0}){
                for(double v:{0.0,0.04,0.25,0.5,0.8,0.97,1.0}){
                    const Uv<Eye::Left> l{u,v};const Uv<Eye::Right> r{u,v};
                    CheckOracle(req,l,Rotate(Ray(l,req.left),axis,Rad(deg)),req.left);
                    CheckOracle(req,r,Rotate(Ray(r,req.right),axis,Rad(deg)),req.right);
                    count+=2;
                }
            }
        }
    }
    // Distinct noncommuting reference rotations, small enough delta.
    auto req=Make(Axis({1,1,0},7),Axis({0,1,1},8));
    const Uv<Eye::Right> p{0.35,0.61};
    const auto expected=Rotate(Rotate(Ray(p,req.right),{0,1,1},Rad(8)),{1,1,0},Rad(-7));
    CheckOracle(req,p,expected,req.right);
    std::cout<<"asymmetric ray oracle cases "<<count+1<<'\n';
}
static void Margins(){
    const auto id=Axis({0,1,0},0);
    auto r=Make(id,Axis({0,1,0},5));
    CHECK(Map(r,Uv<Eye::Left>{0,0.5}).status==Status::Outside);
    // Input ray with tangent chosen so the warped source center is near
    // the left seam margin. Solve inverse angle analytically.
    const double srcU=0.001;
    const double outTan=std::tan(std::atan(2*srcU-1)+Rad(5));
    r.guardInsetPx=3;
    const auto guard=Map(r,Uv<Eye::Left>{(outTan+1)/2,0.5});
    CHECK(guard.status==Status::GuardBand&&!guard.source);
    r.guardInsetPx=0;
    CHECK(Map(r,Uv<Eye::Left>{(outTan+1)/2,0.5}).status==Status::Warped);
    r=Make(id,Axis({0,1,0},14.9));r.left={-4,1,-1,1};
    const auto behind=Map(r,Uv<Eye::Left>{0,0.5});
    CHECK(behind.status==Status::Behind&&!behind.source);
    // Unknown/outside never share a UV, not even a clamped boundary.
    Unknown(Map(r,Uv<Eye::Left>{-0.01,0.5}));
    Unknown(Map(r,Uv<Eye::Right>{0.5,std::numeric_limits<double>::quiet_NaN()}));
}
static void InvalidAndIdentity(){
    const auto id=Axis({0,1,0},0);
    const auto rotated=Axis({0,1,0},5);
    const Uv<Eye::Left> uv{0.123456789,0.987654321};
    for(int f=0;f<31;++f){
        auto r=Make(id,rotated);
        switch(f){
        case 0:r.frame.color=Color::Hdr10;break;
        case 1:r.frame.color=Color::Hlg;break;
        case 2:r.frame.color=Color::Hdr10Plus;break;
        case 3:r.frame.color=Color::DolbyVision;break;
        case 4:r.frame.color=Color::Unknown;break;
        case 5:r.frame.orientation=SourceOrientation::Flipped;break;
        case 6:r.frame.renderValid=false;break;
        case 7:r.frame.undistortedRaySpace=false;break;
        case 8:r.frame.rotationalOnly=false;break;
        case 9:r.frame.sbsWidth=1920;break;
        case 10:r.frame.frameId++;break;
        case 11:r.frame.renderedPoseSeq++;break;
        case 12:r.current.scope.epoch=2;break;
        case 13:r.current.scope.basis=3;break;
        case 14:r.selected.generation=5;break; // all old receipts agree but selected scope changed
        case 15:r.selected.projection=4;break;
        case 16:r.current.atUs=r.nowUs+1;break;
        case 17:r.current.atUs=r.nowUs-kMaxCurrentAgeUs;break;
        case 18:r.nowUs=r.frame.renderedAtUs-1;break;
        case 19:r.current.poseSeq=r.rendered.poseSeq-1;break;
        case 20:r.current.orientation.reset();break;
        case 21:r.current.orientation=Axis({0,1,0},15.1);break;
        case 22:r.left.top=1;break;
        case 23:r.right.bottom=std::numeric_limits<double>::infinity();break;
        case 24:r.guardInsetPx=-1;break;
        case 25:r.current.poseSeq=r.rendered.poseSeq;r.current.atUs=r.rendered.atUs;break;
        case 26:r.current.atUs=r.rendered.atUs;break;
        case 27:r.outputOrientation=SourceOrientation::Flipped;break;
        case 28:r.outputColor=Color::Hdr10;break;
        case 29:r.outputUndistortedRaySpace=false;break;
        case 30:r.outputOrientation=SourceOrientation::Unknown;break;
        }
        Unknown(Map(r,uv));
        r.explicitOptIn=false;ExactBypass(Map(r,uv),uv);
    }
    auto r=Make(id,Negate(id));
    ExactBypass(Map(r,uv),uv);
    r.current.poseSeq=r.rendered.poseSeq;r.current.atUs=r.rendered.atUs;
    ExactBypass(Map(r,uv),uv);
    r=Make(id,rotated);r.nowUs=r.rendered.atUs+kMaxRenderPoseAgeUs;
    r.current.atUs=r.nowUs;Unknown(Map(r,uv)); // exact age bound
    CHECK(!Orientation::FromComponents(0,0,0,0));
    CHECK(!Orientation::FromComponents(std::numeric_limits<double>::quiet_NaN(),0,0,0));
    // Fresh exact identities bounded even at uint64 maximum clock value.
    r=Make(id,rotated);r.nowUs=UINT64_MAX;r.frame.renderedAtUs=UINT64_MAX-100;
    r.rendered.atUs=UINT64_MAX-200;r.current.atUs=UINT64_MAX-10;
    CHECK(Map(r,Uv<Eye::Left>{0.5,0.5}).status==Status::Warped);
}
int main(){
    SignAndWrap();GridOracle();Margins();InvalidAndIdentity();
    std::cout<<"A1/D1 rotational timewarp ray preview PASS\n";
}
