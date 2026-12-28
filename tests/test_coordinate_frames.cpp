#include "../driver_vrfusion/src/coordinate_frames.h"
#include "../driver_vrfusion/src/floor_geometry.h"
#include "../driver_vrfusion/src/hmd_imu.h"
#include "../driver_vrfusion/src/fbt_calibration.h"

#include <cassert>
#include <cstdio>
#include <limits>
#include <utility>

namespace {
namespace c=vrfusion::coordinates;
constexpr double pi=3.14159265358979323846;

template<class Q,class V,class=void> struct CanRotate:std::false_type {};
template<class Q,class V> struct CanRotate<Q,V,std::void_t<
    decltype(std::declval<Q>().Rotate(std::declval<V>()))>>:std::true_type {};
template<class Q,class N,class=void> struct CanCompose:std::false_type {};
template<class Q,class N> struct CanCompose<Q,N,std::void_t<
    decltype(std::declval<Q>().Compose(std::declval<N>()))>>:std::true_type {};
template<class A,class B,class=void> struct CanAdd:std::false_type {};
template<class A,class B> struct CanAdd<A,B,std::void_t<
    decltype(std::declval<A>()+std::declval<B>())>>:std::true_type {};
template<class V,class=void> struct CanLengthConvert:std::false_type {};
template<class V> struct CanLengthConvert<V,std::void_t<
    decltype(c::ConvertLength<c::Metres>(std::declval<V>()))>>:std::true_type {};
template<class V,class=void> struct CanPolarReflect:std::false_type {};
template<class V> struct CanPolarReflect<V,std::void_t<
    decltype(c::ReflectPolarX<c::MirroredRoom>(std::declval<V>()))>>:std::true_type {};
template<class A,class B,class=void> struct CanTimeDelta:std::false_type {};
template<class A,class B> struct CanTimeDelta<A,B,std::void_t<
    decltype(c::DeltaSeconds(std::declval<A>(),std::declval<B>(),10000))>>:std::true_type {};
template<class V,class W,class=void> struct CanLeverArm:std::false_type {};
template<class V,class W> struct CanLeverArm<V,W,std::void_t<
    decltype(c::LeverArmVelocity(std::declval<V>(),std::declval<W>()))>>:std::true_type {};

template<class V,class=void> struct CanWorldLever:std::false_type {};
template<class V> struct CanWorldLever<V,std::void_t<
    decltype(vrfusion::HmdWorldLeverArmVelocity(
        std::declval<vrfusion::HmdOrientation>(),std::declval<V>(),.1f))>>:std::true_type {};
template<class V,class=void> struct CanBodyOmega:std::false_type {};
template<class V> struct CanBodyOmega<V,std::void_t<
    decltype(vrfusion::HmdBodyAngularVelocity(
        std::declval<vrfusion::HmdOrientation>(),std::declval<V>()))>>:std::true_type {};
template<class V,class=void> struct CanUnmirroredVector:std::false_type {};
template<class V> struct CanUnmirroredVector<V,std::void_t<
    decltype(vrfusion::KinectUnmirroredRoomVector(
        std::declval<const vrfusion::KinectFloorBasis&>(),std::declval<V>()))>>:std::true_type {};
template<class P,class=void> struct CanUnmirroredPoint:std::false_type {};
template<class P> struct CanUnmirroredPoint<P,std::void_t<
    decltype(vrfusion::KinectUnmirroredRoomPoint(
        std::declval<const vrfusion::KinectFloorBasis&>(),std::declval<P>(),2.f,.1f))>>:std::true_type {};
using WorldAngular=c::TaggedVec3<c::OpenVrWorld,c::RadiansPerSecond>;
using BodyAngular=c::TaggedVec3<c::HmdLocal,c::RadiansPerSecond>;
using WorldLinear=c::TaggedVec3<c::OpenVrWorld,c::MetresPerSecond>;

using FloorRotation=c::TaggedQuat<c::FloorRoom,c::KinectCamera>;
using HeadRotation=c::TaggedQuat<c::OpenVrWorld,c::HmdLocal>;
using CameraPoint=c::TaggedPoint3<c::KinectCamera,c::Metres>;
using CameraMetres=c::TaggedVec3<c::KinectCamera,c::Metres>;
using RoomMetres=c::TaggedVec3<c::FloorRoom,c::Metres>;
using RoomLinear=c::TaggedVec3<c::FloorRoom,c::MetresPerSecond>;
using RoomAngular=c::TaggedVec3<c::FloorRoom,c::RadiansPerSecond>;

using RoomPoint=c::TaggedPoint3<c::FloorRoom,c::Metres>;
// The production anatomy boundary cannot take a reflected coordinate, apply
// a translation to a vector, or interpret centimetres as metres.
static_assert(CanUnmirroredVector<CameraMetres>::value);
static_assert(!CanUnmirroredVector<CameraPoint>::value);
static_assert(!CanUnmirroredVector<RoomMetres>::value);
static_assert(!CanUnmirroredVector<c::TaggedVec3<c::MirroredRoom,c::Metres>>::value);
static_assert(!CanUnmirroredVector<c::TaggedVec3<c::KinectCamera,c::Centimetres>>::value);
static_assert(!CanUnmirroredVector<c::TaggedVec3<c::KinectCamera,c::MetresPerSecond>>::value);
static_assert(CanUnmirroredPoint<CameraPoint>::value);
static_assert(!CanUnmirroredPoint<CameraMetres>::value);
static_assert(!CanUnmirroredPoint<RoomPoint>::value);
static_assert(!CanUnmirroredPoint<c::TaggedPoint3<c::MirroredRoom,c::Metres>>::value);
static_assert(!CanUnmirroredPoint<c::TaggedPoint3<c::KinectCamera,c::Millimetres>>::value);
static_assert(std::is_same_v<decltype(vrfusion::KinectUnmirroredRoomVector(
    std::declval<const vrfusion::KinectFloorBasis&>(), CameraMetres{})),RoomMetres>);
static_assert(std::is_same_v<decltype(vrfusion::KinectUnmirroredRoomPoint(
    std::declval<const vrfusion::KinectFloorBasis&>(), CameraPoint{},2.f,.1f)),RoomPoint>);

static_assert(sizeof(CameraPoint)==sizeof(double)*3);
static_assert(sizeof(CameraMetres)==sizeof(double)*3);
static_assert(sizeof(FloorRotation)==sizeof(double)*4);
static_assert(std::is_trivially_copyable_v<FloorRotation>);
static_assert(CanRotate<FloorRotation,CameraMetres>::value);
static_assert(!CanRotate<FloorRotation,RoomMetres>::value);
static_assert(!CanRotate<FloorRotation,CameraPoint>::value); // point needs a rigid transform
static_assert(CanCompose<FloorRotation,c::TaggedQuat<c::KinectCamera,c::HmdLocal>>::value);
static_assert(!CanCompose<FloorRotation,HeadRotation>::value);
static_assert(CanAdd<CameraPoint,CameraMetres>::value);
static_assert(!CanAdd<CameraPoint,RoomMetres>::value);
static_assert(!CanAdd<CameraPoint,c::TaggedVec3<c::KinectCamera,c::Millimetres>>::value);
static_assert(!CanAdd<CameraPoint,CameraPoint>::value);
static_assert(!CanAdd<RoomLinear,RoomAngular>::value);
static_assert(CanLengthConvert<c::TaggedVec3<c::KinectCamera,c::Millimetres>>::value);
static_assert(!CanLengthConvert<RoomAngular>::value);
static_assert(!CanLengthConvert<RoomLinear>::value);
static_assert(CanPolarReflect<RoomLinear>::value);
static_assert(!CanPolarReflect<RoomAngular>::value);
static_assert(!CanPolarReflect<CameraMetres>::value);
static_assert(!c::kSameHandedness<c::FloorRoom,c::MirroredRoom>);
static_assert(c::kSameHandedness<c::FloorRoom,c::KinectCamera>);
static_assert(CanTimeDelta<c::StampUs<c::KinectArrivalClock>,
                           c::StampUs<c::KinectArrivalClock>>::value);
static_assert(!CanTimeDelta<c::StampUs<c::KinectArrivalClock>,
                            c::StampUs<c::PhoneSensorClock>>::value);
static_assert(CanLeverArm<RoomAngular,RoomMetres>::value);
static_assert(!CanLeverArm<RoomLinear,RoomMetres>::value);
static_assert(!CanLeverArm<RoomAngular,CameraMetres>::value);
static_assert(!std::is_same_v<c::TaggedPoint3<c::EyeLeft,c::Metres>,
                             c::TaggedPoint3<c::EyeRight,c::Metres>>);

// The actual GetPose adapters, not only the independent oracle, reject
// a body-local omega at the world lever-arm boundary.
static_assert(CanWorldLever<WorldAngular>::value);
static_assert(!CanWorldLever<BodyAngular>::value);
static_assert(!CanWorldLever<WorldLinear>::value);
static_assert(CanBodyOmega<WorldAngular>::value);
static_assert(!CanBodyOmega<BodyAngular>::value);
static_assert(!CanBodyOmega<WorldLinear>::value);
static_assert(std::is_same_v<decltype(vrfusion::HmdWorldAngularVelocity(
    std::declval<const vrfusion::ImuSample&>(),c::Radians{})),WorldAngular>);
static_assert(std::is_same_v<decltype(vrfusion::HmdBodyAngularVelocity(
    std::declval<vrfusion::HmdOrientation>(),std::declval<WorldAngular>())),BodyAngular>);
static_assert(std::is_same_v<decltype(vrfusion::HmdWorldLeverArmVelocity(
    std::declval<vrfusion::HmdOrientation>(),std::declval<WorldAngular>(),0.f)),WorldLinear>);

template<class A,class B> void Check3(A a,B b,double tolerance=1e-6) {
    assert(std::abs(a.x-b.x)<=tolerance);
    assert(std::abs(a.y-b.y)<=tolerance);
    assert(std::abs(a.z-b.z)<=tolerance);
}
void CheckUnit(FloorRotation q) {
    assert(std::abs(q.w()*q.w()+q.x()*q.x()+q.y()*q.y()+q.z()*q.z()-1.)<1e-12);
}

void RotationAndComposition() {
    // Right-handed active axes; the sign is asserted independently of the
    // quaternion implementation, including both 90° directions and 180°.
    using Q=c::TaggedQuat<c::KinectCamera,c::KinectCamera>;
    using V=c::TaggedVec3<c::KinectCamera,c::Metres>;
    const auto xp=Q::FromAxisAngle({1,0,0},{pi/2}).value();
    const auto xn=Q::FromAxisAngle({1,0,0},{-pi/2}).value();
    const auto yp=Q::FromAxisAngle({0,1,0},{pi/2}).value();
    const auto yn=Q::FromAxisAngle({0,1,0},{-pi/2}).value();
    const auto zp=Q::FromAxisAngle({0,0,1},{pi/2}).value();
    const auto zn=Q::FromAxisAngle({0,0,1},{-pi/2}).value();
    Check3(xp.Rotate(V{0,1,0}),V{0,0,1}); Check3(xn.Rotate(V{0,1,0}),V{0,0,-1});
    Check3(yp.Rotate(V{0,0,1}),V{1,0,0}); Check3(yn.Rotate(V{0,0,1}),V{-1,0,0});
    Check3(zp.Rotate(V{1,0,0}),V{0,1,0}); Check3(zn.Rotate(V{1,0,0}),V{0,-1,0});
    Check3(Q::FromAxisAngle({1,0,0},{pi}).value().Rotate(V{0,1,0}),V{0,-1,0});
    Check3(Q::FromAxisAngle({0,1,0},{pi}).value().Rotate(V{0,0,1}),V{0,0,-1});
    Check3(Q::FromAxisAngle({0,0,1},{pi}).value().Rotate(V{1,0,0}),V{-1,0,0});
    const auto q=FloorRotation::FromComponents(2,2,0,0).value();
    CheckUnit(q); Check3(q.Rotate(CameraMetres{0,1,0}),RoomMetres{0,0,1});
    const CameraMetres v{.23,-.52,1.67};
    Check3(q.Inverse().Rotate(q.Rotate(v)),v);
    Check3(q.Compose(zp).value().Rotate(v),q.Rotate(zp.Rotate(v)));
    // No silent identity fallback for invalid boundary components.
    const double nan=std::numeric_limits<double>::quiet_NaN(),inf=std::numeric_limits<double>::infinity();
    assert(!FloorRotation::FromComponents(0,0,0,0));
    assert(!FloorRotation::FromComponents(1,nan,0,0));
    assert(!FloorRotation::FromComponents(1,inf,0,0));
    assert(!FloorRotation::FromAxisAngle({0,0,0},{1}));
    assert(!FloorRotation::FromAxisAngle({1,0,0},{nan}));
}

void FloorProductionParity() {
    // Independently compose the expected leveled basis Rz(roll)*Rx(pitch).
    // For this normalized plane its Y row is exactly the floor normal.
    // Do not infer sensor/room alignment from a real headset here.
    using X=c::TaggedQuat<c::KinectCamera,c::KinectCamera>;
    using T=c::RigidTransform<c::FloorRoom,c::KinectCamera>;
    const CameraPoint raw{.22,.33,2.1},raw2{-.15,.12,1.8};
    for(double pitch:{-.47,0.,.47})for(double roll:{-.30,0.,.30}) {
        const float plane[4]={static_cast<float>(std::sin(roll)),
            static_cast<float>(std::cos(roll)*std::cos(pitch)),
            static_cast<float>(-std::cos(roll)*std::sin(pitch)),1.2f};
        const auto basis=vrfusion::KinectFloorBasis::FromPlane(plane);
        assert(basis.measured);
        const auto x=X::FromAxisAngle({1,0,0},{pitch}).value();
        const auto z=FloorRotation::FromAxisAngle({0,0,1},{roll}).value();
        const auto rotation=z.Compose(x).value();
        CheckUnit(rotation);
        const auto t=T::FromParts(rotation,{0,1.2+.07,-2.0}).value();
        const auto a=t.Point(raw),b=t.Point(raw2);
        const auto v=t.Vector(raw-raw2);
        constexpr double tolerance=4e-7;
        Check3(a,basis.Point({.22f,.33f,2.1f},false,2,.07f),tolerance);
        Check3(v,basis.Vector({.37f,.21f,.30f},false),tolerance);
        Check3(a-b,v);
        Check3(t.Inverse().value().Point(a),raw);
        Check3(c::ReflectPointX<c::MirroredRoom>(a),
               basis.Point({.22f,.33f,2.1f},true,2,.07f),tolerance);
        Check3(c::ReflectPolarX<c::MirroredRoom>(v),
               basis.Vector({.37f,.21f,.30f},true),tolerance);
        Check3(t.Compose(t.Inverse().value()).value().Point(a),a);
        const c::TaggedVec3<c::KinectCamera,c::MetresPerSecond> velocity{1,2,-3};
        const auto translated=T::FromParts(rotation,{10,20,30}).value();
        Check3(translated.Vector(velocity),t.Vector(velocity));
        assert(!T::FromParts(rotation,{0,std::numeric_limits<double>::infinity(),0}));
    }
}

// Compare exact old float results, including signed zero and NaN classification.
void CheckOldFloat(double tagged,float old) {
    const float actual=static_cast<float>(tagged);
    if(std::isnan(old)) {assert(std::isnan(actual));return;}
    assert(actual==old);
    assert(std::signbit(actual)==std::signbit(old));
}
template<class A,class B> void CheckOldFloat3(A a,B b) {
    CheckOldFloat(a.x,b.x); CheckOldFloat(a.y,b.y); CheckOldFloat(a.z,b.z);
}
void UnmirroredAnatomicalBoundary() {
    const float flat[4]={0,1,0,1.2f},tilted[4]={.2f,.9f,-.3f,1.1f},
        reversed[4]={-.2f,-.9f,.3f,-1.1f},invalid[4]={1,0,0,1};
    const float nan=std::numeric_limits<float>::quiet_NaN(),inf=std::numeric_limits<float>::infinity();
    const vrfusion::FloorVec3 raw[]={ {-.37f,.21f,2.1f}, {0,0,0}, {-0.f,-0.f,-0.f},
        {-0.f,0.f,.2f}, {nan,1,2}, {1,inf,2} };
    for(const float* plane : {static_cast<const float*>(nullptr),flat,tilted,reversed,invalid}) {
        const auto basis=vrfusion::KinectFloorBasis::FromPlane(plane);
        for(const auto a:raw) {
            CheckOldFloat3(vrfusion::KinectUnmirroredRoomVector(basis,{a.x,a.y,a.z}),basis.Vector(a,false));
            for(const float height:{-.2f,0.f,.15f})for(const float center:{.4f,2.f,3.8f}) {
                CheckOldFloat3(vrfusion::KinectUnmirroredRoomPoint(basis,{a.x,a.y,a.z},center,height),
                    basis.Point(a,false,center,height));
            }
        }
        // Recreate the actual role-decision float operations, not double hypot.
        const vrfusion::FloorVec3 shoulder{.11f,-.02f,.06f},hip{.2f,.03f,-.09f};
        const auto rs=basis.Vector(shoulder,false),rh=basis.Vector(hip,false);
        const auto ts=vrfusion::KinectUnmirroredRoomVector(basis,{shoulder.x,shoulder.y,shoulder.z});
        const auto th=vrfusion::KinectUnmirroredRoomVector(basis,{hip.x,hip.y,hip.z});
        const float tx=static_cast<float>(ts.x),tz=static_cast<float>(ts.z);
        CheckOldFloat(std::hypot(tx,tz),std::hypot(rs.x,rs.z));
        float x=tz,z=-tx,oldX=rs.z,oldZ=-rs.x;
        x+=static_cast<float>(th.z);z-=static_cast<float>(th.x);
        oldX+=rh.z;oldZ-=rh.x;
        CheckOldFloat(x,oldX);CheckOldFloat(z,oldZ);
        // FBT's anatomical axes use unmirrored points; compare old float
        // subtraction and actual BuildFbtFrame outputs after the new boundary.
        auto pointOld=[&](vrfusion::FloorVec3 a){const auto v=basis.Point(a,false,2.f,.1f);
            return vrfusion::FbtPoint3{v.x,v.y,v.z};};
        auto pointTyped=[&](vrfusion::FloorVec3 a){const auto v=vrfusion::KinectUnmirroredRoomPoint(basis,{a.x,a.y,a.z},2.f,.1f);
            return vrfusion::FbtPoint3{static_cast<float>(v.x),static_cast<float>(v.y),static_cast<float>(v.z)};};
        const vrfusion::FloorVec3 l{-.22f,.3f,2},r{.22f,.3f,2},hipCenter{0,0,2},chest{0,.4f,2};
        vrfusion::FbtFrame a{},b{};
        assert(vrfusion::BuildFbtFrame(vrfusion::FbtSub(pointOld(r),pointOld(l)),
            vrfusion::FbtSub(pointOld(chest),pointOld(hipCenter)),a));
        assert(vrfusion::BuildFbtFrame(vrfusion::FbtSub(pointTyped(r),pointTyped(l)),
            vrfusion::FbtSub(pointTyped(chest),pointTyped(hipCenter)),b));
        CheckOldFloat3(b.right,a.right);CheckOldFloat3(b.up,a.up);CheckOldFloat3(b.forward,a.forward);
    }
    const auto basis=vrfusion::KinectFloorBasis::FromPlane(flat);
    const auto v=vrfusion::KinectUnmirroredRoomVector(basis,{-0.4f,0,2});
    const auto p=vrfusion::KinectUnmirroredRoomPoint(basis,{-0.4f,0,2},2.f,.1f);
    assert(v.x<0&&p.x<0&&basis.Point({-.4f,0,2},true,2.f,.1f).x>0);
    assert(v.y==0&&v.z==2&&p.y>1&&p.z==0); // translation never applies to vectors
}

void UnitsAndReflection() {
    const auto depth=c::ConvertLength<c::Metres>(
        c::TaggedPoint3<c::KinectCamera,c::Millimetres>{0,0,2000});
    Check3(depth,CameraPoint{0,0,2});
    const auto converted=c::ConvertLength<c::Millimetres>(
        c::TaggedVec3<c::FloorRoom,c::Centimetres>{3,-4,5});
    Check3(converted,c::TaggedVec3<c::FloorRoom,c::Millimetres>{30,-40,50});
    const auto polar=RoomLinear{1,2,3}; const auto axial=RoomAngular{1,2,3};
    Check3(c::ReflectPolarX<c::MirroredRoom>(polar),
           c::TaggedVec3<c::MirroredRoom,c::MetresPerSecond>{-1,2,3});
    Check3(c::ReflectAxialX<c::MirroredRoom>(axial),
           c::TaggedVec3<c::MirroredRoom,c::RadiansPerSecond>{1,-2,-3});
    Check3(c::ReflectPolarX<c::FloorRoom>(c::ReflectPolarX<c::MirroredRoom>(polar)),polar);
    Check3(c::ReflectAxialX<c::FloorRoom>(c::ReflectAxialX<c::MirroredRoom>(axial)),axial);
    const auto offset=RoomMetres{.07,.03,-.12};
    // An axial vector must not be reflected like a linear velocity.
    Check3(c::ReflectPolarX<c::MirroredRoom>(c::LeverArmVelocity(axial,offset)),
           c::LeverArmVelocity(c::ReflectAxialX<c::MirroredRoom>(axial),
                              c::ReflectPolarX<c::MirroredRoom>(offset)));
    // Existing FBT uses signed centimetres, +Z anatomical forward (world -Z).
    const vrfusion::FbtFrame frame{{1,0,0},{0,1,0},{0,0,-1}};
    const c::TaggedPoint3<c::FloorRoom,c::Metres> base{.5,1.2,-.4};
    const auto expected=base+c::ConvertLength<c::Metres>(
        c::TaggedVec3<c::FloorRoom,c::Centimetres>{3,4,-5});
    bool applied=false;
    const auto actual=vrfusion::ApplyFbtOffset({.5f,1.2f,-.4f},{3,4,5},frame,true,applied,false);
    assert(applied); Check3(actual,expected);
    const auto mirror=vrfusion::ApplyFbtOffset({.5f,1.2f,-.4f},{3,4,5},frame,true,applied,true);
    assert(applied); Check3(mirror,c::ReflectPointX<c::MirroredRoom>(expected));
    const auto zero=vrfusion::ApplyFbtOffset({.5f,1.2f,-.4f},{0,0,0},frame,true,applied,false);
    assert(!applied); Check3(zero,base);
}

void HeadProductionParity() {
    using WorldOmega=c::TaggedVec3<c::OpenVrWorld,c::RadiansPerSecond>;
    using LocalOffset=c::TaggedVec3<c::HmdLocal,c::Metres>;
    using DeviceOrientation=c::TaggedQuat<c::ImuReference,c::HmdLocal>;
    using YawCorrection=c::TaggedQuat<c::OpenVrWorld,c::ImuReference>;
    using ImuOmega=c::TaggedVec3<c::ImuReference,c::RadiansPerSecond>;
    // Nonzero, noncommuting yaw and pitch: protects body/world distinctions.
    const auto raw=DeviceOrientation::FromAxisAngle({1,0,0},{.43}).value();
    vrfusion::ImuSample sample{};
    sample.qw=static_cast<float>(raw.w()); sample.qx=static_cast<float>(raw.x());
    sample.qy=static_cast<float>(raw.y()); sample.qz=static_cast<float>(raw.z());
    sample.gx=.8f; sample.gy=-.3f; sample.gz=.65f;
    const auto exactRaw=DeviceOrientation::FromComponents(sample.qw,sample.qx,sample.qy,sample.qz).value();
    for(double yaw:{-pi/2,.61,pi}) {
        const auto correction=YawCorrection::FromAxisAngle({0,1,0},{yaw}).value();
        const auto rotation=correction.Compose(exactRaw).value();
        const auto actual=vrfusion::CorrectHmdOrientation(sample,yaw);
        assert(std::abs(std::abs(actual.w*rotation.w()+actual.x*rotation.x()+
                                actual.y*rotation.y()+actual.z*rotation.z())-1.)<1e-7);
        const auto omega=correction.Rotate(ImuOmega{sample.gx,sample.gy,sample.gz});
        const auto world=vrfusion::CorrectHmdAngularVelocity(sample,yaw);
        Check3(world,omega);
        const auto typedWorld=vrfusion::HmdWorldAngularVelocity(sample,c::Radians{yaw});
        Check3(typedWorld,world,0.); // exact delegation, no alternate arithmetic
        const auto body=rotation.Inverse().Rotate(WorldOmega{world.x,world.y,world.z});
        Check3(vrfusion::HmdAngularVelocityBody(actual,world),body);
        const auto typedBody=vrfusion::HmdBodyAngularVelocity(actual,typedWorld);
        Check3(typedBody,vrfusion::HmdAngularVelocityBody(actual,world),0.);
        Check3(rotation.Rotate(body),omega);
        const auto anchor=c::TaggedPoint3<c::OpenVrWorld,c::Metres>{.2,1.6,-.3};
        for(float neck:{0.f,.01f,.10f}) {
            const double d=neck;
            const auto eyeOffset=rotation.Rotate(LocalOffset{0,.03*(d<.02?d/.02:1.),-d});
            Check3(vrfusion::HmdEyeOffsetWorld(actual,neck),eyeOffset);
            Check3(vrfusion::HmdEyePosition({anchor.x,anchor.y,anchor.z},actual,neck),anchor+eyeOffset);
            Check3(vrfusion::HmdLeverArmVelocity(actual,world,neck),
                   c::LeverArmVelocity(omega,eyeOffset));
            Check3(vrfusion::HmdWorldLeverArmVelocity(actual,typedWorld,neck),
                   vrfusion::HmdLeverArmVelocity(actual,world,neck),0.);
        }
    }
    // Preserve the established invalid-quaternion fallback at the typed boundary.
    const auto zero=vrfusion::HmdBodyAngularVelocity({0,0,0,0},WorldAngular{1,2,3});
    Check3(zero,BodyAngular{},0.);
}

void TimeAndEpoch() {
    using S=c::StampUs<c::KinectArrivalClock>;
    const CameraPoint previous{0,0,0},next{.033,-.066,.099};
    const auto valid=c::DifferenceVelocity(previous,S{7,1000000},next,S{7,1033000},100000);
    assert(valid); Check3(*valid,c::TaggedVec3<c::KinectCamera,c::MetresPerSecond>{1,-2,3});
    assert(!c::DifferenceVelocity(previous,S{7,1000000},next,S{8,1033000},100000));
    assert(!c::DifferenceVelocity(previous,S{7,1000000},next,S{7,1000000},100000));
    assert(!c::DifferenceVelocity(previous,S{7,1000000},next,S{7,999999},100000));
    assert(!c::DifferenceVelocity(previous,S{7,1000000},next,S{7,1100001},100000));
    assert(c::DifferenceVelocity(previous,S{7,1000000},next,S{7,1100000},100000));
    assert(!c::DifferenceVelocity(previous,S{7,1000000},
        CameraPoint{std::numeric_limits<double>::quiet_NaN(),0,0},S{7,1033000},100000));
    assert(!c::DifferenceVelocity(CameraPoint{-1e308,0,0},S{7,1000000},
        CameraPoint{1e308,0,0},S{7,1033000},100000)); // finite inputs, overflow output
    const auto top=std::numeric_limits<std::uint64_t>::max();
    assert(c::DeltaSeconds(S{7,top-5},S{7,top},5));
    assert(!c::DeltaSeconds(S{7,top},S{7,0},10)); // never wrap a sample clock
}
} // namespace

int main() {
    RotationAndComposition(); FloorProductionParity(); UnmirroredAnatomicalBoundary(); UnitsAndReflection();
    HeadProductionParity(); TimeAndEpoch();
    std::puts("COORDINATE_FRAMES_PASS (6 groups + compile-time misuse assertions)");
}
