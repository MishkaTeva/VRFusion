#pragma once
#include <array>
#include <cmath>
#include <cstddef>
#include <cstring>
#include <cstdint>
#include <optional>
#include "coordinate_frames.h"
#include "kinect_sensor_selection.h"

namespace vrfusion {
constexpr int kMaxFloorAgeMs = 1000;
constexpr int kUnknownFloorAgeMs = 99999;
// Corruption ceiling for normalized perpendicular camera-to-plane distance.
// A value below this ceiling is not proof of a physically correct floor.
constexpr double kMaxKinectFloorDistanceM = 8.0;

constexpr int FloorSampleAgeMs(std::uint64_t sample, std::uint64_t now) {
    return sample != 0 && now >= sample && now - sample < kUnknownFloorAgeMs
        ? static_cast<int>(now - sample) : kUnknownFloorAgeMs;
}

// Host SDK-receipt evidence, not sensor exposure or display time. Use the same
// strict one-second boundary as the UI; a head is eligible only below 250 ms.
constexpr bool RadarSampleFresh(std::uint64_t sample, std::uint64_t now, std::uint64_t limit) {
    return sample != 0 && now >= sample && now - sample < limit;
}
struct RadarEvidence {
    bool coverage = false, grid = false, tracking = false;
    std::uint64_t obstacleStamp = 0;
};
constexpr RadarEvidence EvaluateRadarEvidence(std::uint64_t now, std::uint64_t depth,
    std::uint64_t floor, std::uint64_t head, std::uint64_t headFloor,
    bool active, bool projectionCurrent, bool measuredPlane, bool matchingHeadBasis,
    bool bodyTracked, bool hasGridData, bool validHeadHeight) {
    RadarEvidence result;
    result.coverage = active && RadarSampleFresh(depth, now, kMaxFloorAgeMs);
    result.grid = result.coverage && projectionCurrent && measuredPlane &&
        RadarSampleFresh(floor, now, kMaxFloorAgeMs);
    result.tracking = result.grid && bodyTracked && matchingHeadBasis &&
        headFloor == floor && headFloor <= head &&
        RadarSampleFresh(headFloor, now, kMaxFloorAgeMs) && RadarSampleFresh(head, now, 250);
    if (result.tracking && hasGridData && validHeadHeight) {
        result.obstacleStamp = depth < floor ? depth : floor;
        if (head < result.obstacleStamp) result.obstacleStamp = head;
    }
    return result;
}

// The equivalent equation with all coefficients negated describes the same plane.
inline bool NormalizeKinectFloor(float a, float b, float c, float d, float (&plane)[4]) {
    const double norm = std::sqrt(double(a)*a + double(b)*b + double(c)*c);
    if (!std::isfinite(norm) || norm <= 0.0001 || !std::isfinite(d)) return false;
    const double sign = b < 0.0f ? -1.0 : 1.0;
    const double scale = sign / norm;
    const float up = static_cast<float>(b * scale);
    const double normalizedOffset = double(d) * scale;
    if (!std::isfinite(normalizedOffset) || normalizedOffset > kMaxKinectFloorDistanceM) return false;
    const float offset = static_cast<float>(normalizedOffset);
    if (up <= 0.5f || !std::isfinite(offset) || offset <= 0.1f) return false;
    plane[0] = static_cast<float>(a * scale);
    plane[1] = up;
    plane[2] = static_cast<float>(c * scale);
    plane[3] = offset;
    return true;
}

// Orthonormal camera-to-level basis: retain the old depth direction in the
// camera YZ plane, but also level X using the full plane normal (including roll).
// Reflection is a separate optional horizontal mirror, applied after rotation.
struct FloorVec3 {float x=0,y=0,z=0;};
constexpr float FloorDot(FloorVec3 a,FloorVec3 b) {return a.x*b.x+a.y*b.y+a.z*b.z;}
constexpr FloorVec3 FloorCross(FloorVec3 a,FloorVec3 b) {return {a.y*b.z-a.z*b.y,a.z*b.x-a.x*b.z,a.x*b.y-a.y*b.x};}
struct KinectFloorBasis {
    FloorVec3 right{1,0,0}, up{0,1,0}, depth{0,0,1};
    float distance=1.f;
    bool measured=false;
    static KinectFloorBasis FromPlane(const float* plane) {
        KinectFloorBasis f{};
        if(!plane) return f;
        float normalized[4]{};
        if(!NormalizeKinectFloor(plane[0],plane[1],plane[2],plane[3],normalized)) return f;
        const FloorVec3 n{normalized[0],normalized[1],normalized[2]};
        const float bc=std::sqrt(n.y*n.y+n.z*n.z);
        if(!std::isfinite(bc)||bc<.0001f) return f;
        f.up=n; f.depth={0,-n.z/bc,n.y/bc}; f.right=FloorCross(f.up,f.depth);
        f.distance=normalized[3]; f.measured=true; return f;
    }
    FloorVec3 Vector(FloorVec3 p,bool mirror) const {
        return {FloorDot(right,p)*(mirror?-1.f:1.f), FloorDot(up,p), FloorDot(depth,p)};
    }
    FloorVec3 Point(FloorVec3 p,bool mirror,float centerZ,float heightOffset) const {
        auto v=Vector(p,mirror); v.y+=distance+heightOffset; v.z-=centerZ; return v;
    }
};

// Anatomical role decisions and limb bases are always in the unmirrored room.
// Keep the existing float basis math; typed inputs/outputs prevent accidental
// mirrored frames, translation on vectors, and non-metre coordinates here.
inline coordinates::TaggedVec3<coordinates::FloorRoom,coordinates::Metres>
KinectUnmirroredRoomVector(const KinectFloorBasis& basis,
        coordinates::TaggedVec3<coordinates::KinectCamera,coordinates::Metres> raw) {
    const auto v=basis.Vector({static_cast<float>(raw.x),static_cast<float>(raw.y),
        static_cast<float>(raw.z)},false);
    return {v.x,v.y,v.z};
}
inline coordinates::TaggedPoint3<coordinates::FloorRoom,coordinates::Metres>
KinectUnmirroredRoomPoint(const KinectFloorBasis& basis,
        coordinates::TaggedPoint3<coordinates::KinectCamera,coordinates::Metres> raw,
        float centerZ,float heightOffset) {
    const auto v=basis.Point({static_cast<float>(raw.x),static_cast<float>(raw.y),
        static_cast<float>(raw.z)},false,centerZ,heightOffset);
    return {v.x,v.y,v.z};
}

// Recenter is a level-frame depth, before subtracting centerZ. Raw camera Z
// disagrees as soon as the measured floor basis levels a tilted camera.
inline bool KinectCenterDepth(const KinectFloorBasis& basis,FloorVec3 rawHead,float& depth) {
    if(!std::isfinite(rawHead.x)||!std::isfinite(rawHead.y)||!std::isfinite(rawHead.z)) return false;
    const float z=basis.Vector(rawHead,false).z;
    if(!std::isfinite(z)||z<=.5f)return false;
    depth=z;return true;
}

// Explicit recenter is a user action, not an instruction to reuse the last
// remembered depth. All evidence belongs to one selected sensor/body and
// stable floor/tilt generation. Caller serializes observation and command.
class KinectRecenterSample {
    KinectActiveRoute route_{};
    std::optional<std::uint64_t> tilt_;
    std::uint64_t sampleMs_=0, floorMs_=0;
    float center_=0.f;
    bool seated_=false;
public:
    static constexpr std::uint64_t kFreshMs=250;
    void Retire() {*this={};}
    bool Observe(const KinectActiveRoute& route,std::uint32_t person,
                 std::optional<std::uint64_t> tilt,bool seated,
                 std::uint64_t sampleMs,std::uint64_t nowMs,
                 std::uint64_t floorMs,std::optional<std::uint64_t> floorTilt,
                 const KinectFloorBasis& basis,bool rawTracked,
                 FloorVec3 rawHead,FloorVec3 selectedHead) {
        Retire();
        float rawDepth=0.f, selectedDepth=0.f;
        if(!route.slot||!person||!tilt||tilt!=floorTilt||!basis.measured||!rawTracked||
           !RadarSampleFresh(sampleMs,nowMs,kFreshMs)||!RadarSampleFresh(floorMs,sampleMs,kMaxFloorAgeMs)||
           !RadarSampleFresh(floorMs,nowMs,kMaxFloorAgeMs)||
           !KinectCenterDepth(basis,rawHead,rawDepth)||!KinectCenterDepth(basis,selectedHead,selectedDepth)||
           rawDepth>kMaxKinectFloorDistanceM||selectedDepth>kMaxKinectFloorDistanceM)return false;
        route_=route;tilt_=tilt;sampleMs_=sampleMs;floorMs_=floorMs;center_=selectedDepth;seated_=seated;
        return true;
    }
    std::optional<float> Read(const KinectActiveRoute& route,std::optional<std::uint64_t> tilt,
                              bool seated,std::uint64_t nowMs) const {
        if(!route.slot||!(route==route_)||!tilt||tilt!=tilt_||seated!=seated_||
           !RadarSampleFresh(sampleMs_,nowMs,kFreshMs)||!RadarSampleFresh(floorMs_,nowMs,kMaxFloorAgeMs))return {};
        return center_;
    }
};

// Differentiate consecutive measured raw head samples, then rotate the
// velocity vector into the current level frame. Do not differentiate centerZ,
// avatar height or per-frame floor estimate changes as physical movement.
// A motor move, mirror/role change, long gap, new person or large spike
// establishes a new baseline, never a velocity from unrelated samples.
class KinectHeadMotion {
    FloorVec3 last_{},filtered_{};
    std::uint64_t time_=0;
    std::uint32_t person_=0;
    long tilt_=0;
    bool mirror_=false,seen_=false,filterValid_=false;
public:
    static constexpr std::uint64_t kFreshMs=100;
    void Reset() {*this={};}
    FloorVec3 Observe(FloorVec3 raw,const KinectFloorBasis& basis,bool mirror,
            std::uint32_t person,long tilt,bool stable,std::uint64_t nowMs) {
        if(!stable||!std::isfinite(raw.x)||!std::isfinite(raw.y)||!std::isfinite(raw.z)) {
            Reset();return {};
        }
        const bool same=seen_&&person_==person&&tilt_==tilt&&mirror_==mirror&&
            nowMs>=time_&&nowMs-time_<kFreshMs;
        FloorVec3 velocity{};
        if(same) {
            if(nowMs-time_<12){filterValid_=false;return {};}
            // Rejected points must not become the next derivative's origin.
            // Keep the accepted anchor until the gap expires; reacquire on a clean seed.
            const float invDt=1000.f/float(nowMs-time_);
            const FloorVec3 v{(raw.x-last_.x)*invDt,(raw.y-last_.y)*invDt,(raw.z-last_.z)*invDt};
            const float speed=std::hypot(v.x,v.y,v.z);
            if(std::isfinite(speed)&&speed<=4.5f) {
                filtered_=filterValid_?FloorVec3{filtered_.x*.45f+v.x*.55f,filtered_.y*.45f+v.y*.55f,
                    filtered_.z*.45f+v.z*.55f}:v;
                filterValid_=true;
                velocity=basis.Vector(filtered_,mirror);
            } else {filterValid_=false;return {};}
        } else filterValid_=false;
        last_=raw;time_=nowMs;person_=person;tilt_=tilt;mirror_=mirror;seen_=true;
        return velocity;
    }
};

constexpr bool HasImageCapacity(int pitchBytes, int sizeBytes, int rowBytes, int rows) {
    return rowBytes > 0 && rows > 0 && pitchBytes >= rowBytes && sizeBytes >= rowBytes
        && (sizeBytes - rowBytes) / pitchBytes >= rows - 1;
}

constexpr bool HasKinectDepthCapacity(int pitchBytes, int sizeBytes) {
    return HasImageCapacity(pitchBytes, sizeBytes, 320 * sizeof(std::uint16_t), 240);
}

inline std::uint16_t KinectDepthPixel(const std::uint8_t* bits, int pitchBytes, int x, int y) {
    std::uint16_t raw;
    std::memcpy(&raw, bits + std::size_t(y)*pitchBytes + std::size_t(x)*sizeof(raw), sizeof(raw));
    return raw;
}

inline float CameraToFloorMeters(const float (&plane)[4]) {
    const float norm = std::sqrt(plane[0]*plane[0] + plane[1]*plane[1] + plane[2]*plane[2]);
    return std::isfinite(norm) && norm > 0.0001f && std::isfinite(plane[3])
        ? std::abs(plane[3]) / norm : 0.0f;
}

// Inclination of camera-horizontal relative to the measured floor normal.
// Not the motor pitch, saved floor offset, or SteamVR Standing tilt.
inline float FloorSideTiltDegrees(const float (&plane)[4]) {
    constexpr float radToDeg = 57.29577951308232f;
    return std::atan2(plane[0], plane[1]) * radToDeg;
}

constexpr bool DepthInRadarRange(int mm) { return mm >= 450 && mm <= 3800; }

// The even-pixel sample represents a 2x2 cell. With continuous image coordinates,
// its cell center is (dx+1,dy+1) relative to a 320x240 center of (160,120).
// This keeps the representative ray grid symmetric: 0..318 about 159, 0..238 about 119.
constexpr FloorVec3 KinectRadarBlockPoint(int dx,int dy,int depthMm) {
    const float z=depthMm*.001f;
    return {(dx-159.f)*z/285.63f,(119.f-dy)*z/285.63f,z};
}

struct DepthCoverage {
    int total[3]{}, measured[3]{};
    void Add(int column, int mm) {
        const int third = column * 3 / 320; // 320x240 Kinect depth format, sampled left to right.
        ++total[third];
        if (DepthInRadarRange(mm)) ++measured[third];
    }
    int Percent(int third) const {
        return total[third] ? (100 * measured[third] + total[third]/2) / total[third] : -1;
    }
};

// 3x3 (9-zone) IR depth quality summary for the existing 320x240 step-2 radar loop (E4 / O2).
// Tracks valid, too-near, too-far, and zero-hole counts per zone without diagnosing causes.
// Zone index: rowThird * 3 + colThird (0=top-left .. 8=bottom-right).
struct DepthCoverageGrid3x3 {
    static constexpr uint8_t kTopLow = 1;
    static constexpr uint8_t kBottomLow = 2;
    static constexpr uint8_t kLeftLow = 4;
    static constexpr uint8_t kRightLow = 8;

    int total[9]{}, measured[9]{}, tooNear[9]{}, tooFar[9]{}, zeroHole[9]{};

    void Add(int column, int row, int mm) noexcept {
        if (column < 0 || column >= 320 || row < 0 || row >= 240) return;
        const int colThird = column * 3 / 320;
        const int rowThird = row * 3 / 240;
        const int zone = rowThird * 3 + colThird;
        ++total[zone];
        if (mm <= 0) {
            ++zeroHole[zone];
        } else if (mm < 450) {
            ++tooNear[zone];
        } else if (mm > 3800) {
            ++tooFar[zone];
        } else {
            ++measured[zone];
        }
    }

    int Percent(int zone) const noexcept {
        if (zone < 0 || zone >= 9 || total[zone] == 0) return -1;
        return (100 * measured[zone] + total[zone] / 2) / total[zone];
    }

    int RowCoveragePercent(int rowThird) const noexcept {
        if (rowThird < 0 || rowThird >= 3) return -1;
        int sumTotal = 0, sumMeasured = 0;
        for (int c = 0; c < 3; ++c) {
            const int z = rowThird * 3 + c;
            sumTotal += total[z];
            sumMeasured += measured[z];
        }
        return sumTotal ? (100 * sumMeasured + sumTotal / 2) / sumTotal : -1;
    }

    int ColCoveragePercent(int colThird) const noexcept {
        if (colThird < 0 || colThird >= 3) return -1;
        int sumTotal = 0, sumMeasured = 0;
        for (int r = 0; r < 3; ++r) {
            const int z = r * 3 + colThird;
            sumTotal += total[z];
            sumMeasured += measured[z];
        }
        return sumTotal ? (100 * sumMeasured + sumTotal / 2) / sumTotal : -1;
    }

    // Conservative low-coverage edge flags (unknown/-1 rows or cols never trigger false warnings).
    uint8_t LowCoverageEdgeBits(int minPercent = 20) const noexcept {
        uint8_t bits = 0;
        const int top = RowCoveragePercent(0);
        const int bot = RowCoveragePercent(2);
        const int left = ColCoveragePercent(0);
        const int right = ColCoveragePercent(2);
        if (top >= 0 && top < minPercent) bits |= kTopLow;
        if (bot >= 0 && bot < minPercent) bits |= kBottomLow;
        if (left >= 0 && left < minPercent) bits |= kLeftLow;
        if (right >= 0 && right < minPercent) bits |= kRightLow;
        return bits;
    }
};

inline int RadarGridAxis(float meters) {
    if (!(meters >= -2.0f && meters < 2.0f)) return -1;
    const int cell = static_cast<int>((meters + 2.0f) * 16.0f);
    return cell < 64 ? cell : 63; // Float rounding immediately inside the upper edge.
}

using RadarPoint = std::array<float, 3>;

struct RadarSkeleton {
    RadarPoint head{0.0f, 1.65f, 0.0f}, left = head, right = head;

    // VFRD has no hand-validity fields. A duplicate head contributes no
    // extra distance and the legacy renderer paints over it with the head.
    void ClearHands() { left = right = head; }
    void Observe(RadarPoint measuredHead, RadarPoint l, bool leftTracked,
                 RadarPoint r, bool rightTracked) {
        head = measuredHead;
        left = leftTracked && Finite(l) ? l : head;
        right = rightTracked && Finite(r) ? r : head;
    }
    float DistanceSquared(float x, float z) const {
        const auto sq = [&](const RadarPoint& p) {
            const float dx = x - p[0], dz = z - p[2];
            return dx*dx + dz*dz;
        };
        const float h = sq(head), l = sq(left), r = sq(right);
        const float hl = h < l ? h : l;
        return hl < r ? hl : r;
    }
private:
    static bool Finite(const RadarPoint& p) {
        return std::isfinite(p[0]) && std::isfinite(p[1]) && std::isfinite(p[2]);
    }
};

constexpr float PhysicalFloorHeight(const float (&plane)[4], float x, float y, float z) {
    return plane[0]*x + plane[1]*y + plane[2]*z + plane[3];
}
} // namespace vrfusion
