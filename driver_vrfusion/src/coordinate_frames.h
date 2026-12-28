#pragma once

// J3/M6 offline coordinate-contract oracle. The tags carry no runtime state.
// Existing wire layouts and production pose functions are intentionally unchanged.
// Frame names describe the sampled math, not a measured physical calibration.
#include <cmath>
#include <cstdint>
#include <optional>
#include <type_traits>

namespace vrfusion::coordinates {

// Kinect depth is +Z. FloorRoom uses the level basis and room origin;
// MirroredRoom is the explicit horizontal reflection, not a quaternion.
// OpenVrWorld is the submitted driver/world frame; HmdLocal is body-local.
// ImuReference is the Android reference frame before yaw correction.
// Eye tags reserve distinct local origins; no optical calibration implied.
struct KinectCamera {};
struct FloorRoom {};
struct MirroredRoom {};
struct OpenVrWorld {};
struct HmdLocal {};
struct ImuReference {};
struct EyeLeft {};
struct EyeRight {};

struct Metres {};
struct Centimetres {};
struct Millimetres {};
struct MetresPerSecond {};
struct RadiansPerSecond {};
struct UnitDirection {};
struct Radians { double value; };

template<class Frame, class Unit> struct TaggedVec3 {
    double x{}, y{}, z{};
};
template<class Frame, class Unit> struct TaggedPoint3 {
    static_assert(std::is_same_v<Unit,Metres>||std::is_same_v<Unit,Centimetres>||
                  std::is_same_v<Unit,Millimetres>, "positions use length units only");
    double x{}, y{}, z{};
};

template<class Frame, class Unit>
constexpr TaggedVec3<Frame, Unit> operator-(TaggedPoint3<Frame, Unit> a,
                                           TaggedPoint3<Frame, Unit> b) {
    return {a.x-b.x, a.y-b.y, a.z-b.z};
}
template<class Frame, class Unit>
constexpr TaggedPoint3<Frame, Unit> operator+(TaggedPoint3<Frame, Unit> p,
                                             TaggedVec3<Frame, Unit> v) {
    return {p.x+v.x, p.y+v.y, p.z+v.z};
}
template<class Frame, class Unit>
constexpr TaggedVec3<Frame, Unit> operator+(TaggedVec3<Frame, Unit> a,
                                           TaggedVec3<Frame, Unit> b) {
    return {a.x+b.x, a.y+b.y, a.z+b.z};
}
template<class Frame, class Unit>
constexpr TaggedVec3<Frame, Unit> operator-(TaggedVec3<Frame, Unit> v) {
    return {-v.x,-v.y,-v.z};
}
template<class Frame, class Unit>
inline bool IsFinite(TaggedVec3<Frame, Unit> v) {
    return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
}
template<class Frame, class Unit>
inline bool IsFinite(TaggedPoint3<Frame, Unit> v) {
    return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
}

template<class Unit> struct LengthScale;
template<> struct LengthScale<Metres> { static constexpr double value=1.; };
template<> struct LengthScale<Centimetres> { static constexpr double value=.01; };
template<> struct LengthScale<Millimetres> { static constexpr double value=.001; };

template<class ToUnit, class FromUnit, class Frame,
    class = std::void_t<decltype(LengthScale<ToUnit>::value), decltype(LengthScale<FromUnit>::value)>>
constexpr TaggedVec3<Frame, ToUnit> ConvertLength(TaggedVec3<Frame, FromUnit> v) {
    constexpr double s=LengthScale<FromUnit>::value/LengthScale<ToUnit>::value;
    return {v.x*s,v.y*s,v.z*s};
}
template<class ToUnit, class FromUnit, class Frame,
    class = std::void_t<decltype(LengthScale<ToUnit>::value), decltype(LengthScale<FromUnit>::value)>>
constexpr TaggedPoint3<Frame, ToUnit> ConvertLength(TaggedPoint3<Frame, FromUnit> p) {
    constexpr double s=LengthScale<FromUnit>::value/LengthScale<ToUnit>::value;
    return {p.x*s,p.y*s,p.z*s};
}

// A proper rotation maps From coordinates into To coordinates. It cannot
// encode reflection; its components are normalized at the untyped boundary.
template<class To,class From> inline constexpr bool kSameHandedness =
    std::is_same_v<To,MirroredRoom> == std::is_same_v<From,MirroredRoom>;

template<class To, class From> class TaggedQuat {
    static_assert(kSameHandedness<To,From>, "a room mirror requires explicit reflection");
    double w_,x_,y_,z_;
    constexpr TaggedQuat(double w,double x,double y,double z) : w_(w),x_(x),y_(y),z_(z) {}
    template<class, class> friend class TaggedQuat;
public:
    static std::optional<TaggedQuat> FromComponents(double w,double x,double y,double z) {
        const double n=std::hypot(std::hypot(w,x),std::hypot(y,z));
        if(!std::isfinite(n)||n<1e-12) return std::nullopt;
        return TaggedQuat(w/n,x/n,y/n,z/n);
    }
    static std::optional<TaggedQuat> FromAxisAngle(TaggedVec3<To,UnitDirection> axis,
                                                  Radians radians) {
        const double n=std::hypot(axis.x,axis.y,axis.z);
        if(!std::isfinite(n)||n<1e-12||!std::isfinite(radians.value)) return std::nullopt;
        const double half=radians.value*.5;
        const double s=std::sin(half);
        return FromComponents(std::cos(half),(axis.x/n)*s,(axis.y/n)*s,(axis.z/n)*s);
    }
    constexpr double w() const { return w_; }
    constexpr double x() const { return x_; }
    constexpr double y() const { return y_; }
    constexpr double z() const { return z_; }

    template<class Unit> constexpr TaggedVec3<To,Unit> Rotate(TaggedVec3<From,Unit> v) const {
        const double tx=2.*(y_*v.z-z_*v.y),ty=2.*(z_*v.x-x_*v.z),tz=2.*(x_*v.y-y_*v.x);
        return {v.x+w_*tx+y_*tz-z_*ty, v.y+w_*ty+z_*tx-x_*tz,
                v.z+w_*tz+x_*ty-y_*tx};
    }
    constexpr TaggedQuat<From,To> Inverse() const {
        return TaggedQuat<From,To>(w_,-x_,-y_,-z_);
    }

    // Composition is only available when intermediate frame types match.
    template<class Source>
    std::optional<TaggedQuat<To,Source>> Compose(const TaggedQuat<From,Source>& rhs) const {
        return TaggedQuat<To,Source>::FromComponents(
            w_*rhs.w()-x_*rhs.x()-y_*rhs.y()-z_*rhs.z(),
            w_*rhs.x()+x_*rhs.w()+y_*rhs.z()-z_*rhs.y(),
            w_*rhs.y()-x_*rhs.z()+y_*rhs.w()+z_*rhs.x(),
            w_*rhs.z()+x_*rhs.y()-y_*rhs.x()+z_*rhs.w());
    }
};

template<class To, class From> class RigidTransform {
    TaggedQuat<To,From> rotation_;
    TaggedVec3<To,Metres> translation_;
    RigidTransform(TaggedQuat<To,From> r,TaggedVec3<To,Metres> t) : rotation_(r),translation_(t) {}
public:
    static std::optional<RigidTransform> FromParts(TaggedQuat<To,From> r,
                                                   TaggedVec3<To,Metres> t) {
        if(!IsFinite(t))return std::nullopt;
        return RigidTransform(r,t);
    }
    // Translation applies to points only, never velocity or displacements.
    TaggedPoint3<To,Metres> Point(TaggedPoint3<From,Metres> p) const {
        const auto v=rotation_.Rotate(TaggedVec3<From,Metres>{p.x,p.y,p.z});
        return TaggedPoint3<To,Metres>{v.x,v.y,v.z}+translation_;
    }
    template<class Unit> TaggedVec3<To,Unit> Vector(TaggedVec3<From,Unit> v) const {
        return rotation_.Rotate(v);
    }
    std::optional<RigidTransform<From,To>> Inverse() const {
        const auto r=rotation_.Inverse();
        return RigidTransform<From,To>::FromParts(r,r.Rotate(-translation_));
    }
    const TaggedQuat<To,From>& rotation() const {return rotation_;}
    TaggedVec3<To,Metres> translation() const {return translation_;}

    template<class Source>
    std::optional<RigidTransform<To,Source>> Compose(const RigidTransform<From,Source>& rhs) const {
        const auto r=rotation_.Compose(rhs.rotation());
        if(!r)return std::nullopt;
        return RigidTransform<To,Source>::FromParts(*r,rotation_.Rotate(rhs.translation())+translation_);
    }
};

// For an X reflection of room coordinates, polar vectors/positions map
// (-x,+y,+z). Axial vectors (angular velocity) instead map (+x,-y,-z),
// preserving cross products across the change of handedness.
template<class To, class From> inline constexpr bool kRoomReflection =
    (std::is_same_v<To,MirroredRoom>&&std::is_same_v<From,FloorRoom>) ||
    (std::is_same_v<To,FloorRoom>&&std::is_same_v<From,MirroredRoom>);
template<class To, class From, class Unit,
    std::enable_if_t<kRoomReflection<To,From> && !std::is_same_v<Unit,RadiansPerSecond>,int> =0>
constexpr TaggedVec3<To,Unit> ReflectPolarX(TaggedVec3<From,Unit> v) {
    return {-v.x,v.y,v.z};
}
template<class To, class From, class Unit,
    std::enable_if_t<kRoomReflection<To,From>,int> =0>
constexpr TaggedPoint3<To,Unit> ReflectPointX(TaggedPoint3<From,Unit> p) {
    return {-p.x,p.y,p.z};
}
template<class To, class From, std::enable_if_t<kRoomReflection<To,From>,int> =0>
constexpr TaggedVec3<To,RadiansPerSecond> ReflectAxialX(TaggedVec3<From,RadiansPerSecond> v) {
    return {v.x,-v.y,-v.z};
}

template<class Frame>
constexpr TaggedVec3<Frame,MetresPerSecond> LeverArmVelocity(
        TaggedVec3<Frame,RadiansPerSecond> omega,TaggedVec3<Frame,Metres> offset) {
    return {omega.y*offset.z-omega.z*offset.y,
            omega.z*offset.x-omega.x*offset.z,
            omega.x*offset.y-omega.y*offset.x};
}

struct KinectArrivalClock {};
struct PhoneSensorClock {};
// A stamp uses one explicit clock domain and microsecond unit. An epoch
// change makes a derivative unavailable; no cross-clock synchronization claim.
template<class Clock> struct StampUs {
    std::uint64_t epoch{}, micros{};
};
template<class Clock>
inline std::optional<double> DeltaSeconds(StampUs<Clock> previous,StampUs<Clock> next,
                                          std::uint64_t maximumGapUs) {
    if(previous.epoch!=next.epoch||next.micros<=previous.micros) return std::nullopt;
    const auto delta=next.micros-previous.micros;
    if(delta>maximumGapUs)return std::nullopt;
    return static_cast<double>(delta)*.000001;
}
template<class Frame, class Clock>
inline std::optional<TaggedVec3<Frame,MetresPerSecond>> DifferenceVelocity(
        TaggedPoint3<Frame,Metres> previous,StampUs<Clock> previousTime,
        TaggedPoint3<Frame,Metres> next,StampUs<Clock> nextTime,std::uint64_t maximumGapUs) {
    const auto dt=DeltaSeconds(previousTime,nextTime,maximumGapUs);
    if(!dt||!IsFinite(previous)||!IsFinite(next))return std::nullopt;
    const auto d=next-previous;
    const TaggedVec3<Frame,MetresPerSecond> v{d.x/ *dt,d.y/ *dt,d.z/ *dt};
    return IsFinite(v)?std::optional<TaggedVec3<Frame,MetresPerSecond>>{v}:std::nullopt;
}

} // namespace vrfusion::coordinates
