#pragma once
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

constexpr bool HasKinectDepthCapacity(int pitchBytes, int sizeBytes) {
    constexpr int rowBytes = 320 * sizeof(std::uint16_t);
    return pitchBytes >= rowBytes && sizeBytes >= rowBytes
        && (sizeBytes - rowBytes) / pitchBytes >= 239;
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

constexpr float PhysicalFloorHeight(const float (&plane)[4], float x, float y, float z) {
    return plane[0]*x + plane[1]*y + plane[2]*z + plane[3];
}
} // namespace vrfusion
