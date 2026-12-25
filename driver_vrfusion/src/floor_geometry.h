#pragma once
#include <array>
#include <cmath>
#include <cstddef>
#include <cstring>
#include <cstdint>

namespace vrfusion {
constexpr int kMaxFloorAgeMs = 1000;
constexpr int kUnknownFloorAgeMs = 99999;

constexpr int FloorSampleAgeMs(std::uint64_t sample, std::uint64_t now) {
    return sample != 0 && now >= sample && now - sample < kUnknownFloorAgeMs
        ? static_cast<int>(now - sample) : kUnknownFloorAgeMs;
}

// The equivalent equation with all coefficients negated describes the same plane.
inline bool NormalizeKinectFloor(float a, float b, float c, float d, float (&plane)[4]) {
    const double norm = std::sqrt(double(a)*a + double(b)*b + double(c)*c);
    if (!std::isfinite(norm) || norm <= 0.0001 || !std::isfinite(d)) return false;
    const double sign = b < 0.0f ? -1.0 : 1.0;
    const double scale = sign / norm;
    const float up = static_cast<float>(b * scale);
    const float offset = static_cast<float>(d * scale);
    if (up <= 0.5f || !std::isfinite(offset) || std::abs(offset) <= 0.1f) return false;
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
