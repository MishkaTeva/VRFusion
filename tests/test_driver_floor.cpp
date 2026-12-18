#include "../driver_vrfusion/src/floor_geometry.h"

#include <cassert>
#include <cmath>
#include <limits>
#include <vector>

namespace {
bool near(float actual, float want) {
    return std::abs(actual - want) < 0.0001f;
}

void measured_plane_is_upward_and_scale_independent() {
    float plane[4]{}, reversed[4]{};
    assert(vrfusion::NormalizeKinectFloor(0.0f, 3.0f, -4.0f, 4.0f, plane));
    assert(vrfusion::NormalizeKinectFloor(0.0f, -6.0f, 8.0f, -8.0f, reversed));
    for (int i = 0; i < 4; ++i) assert(near(plane[i], reversed[i]));
    assert(near(vrfusion::CameraToFloorMeters(plane), 0.8f));
    assert(near(vrfusion::PhysicalFloorHeight(plane, 0.0f, 0.0f, 1.0f), 0.0f));
    assert(near(vrfusion::PhysicalFloorHeight(plane, 0.0f, 0.06f, 0.92f), 0.1f));

    assert(!vrfusion::NormalizeKinectFloor(0.0f, 0.0f, 0.0f, 2.0f, plane));
    assert(!vrfusion::NormalizeKinectFloor(0.0f, 0.0f, 1.0f, 1.0f, plane));
    assert(!vrfusion::NormalizeKinectFloor(0.0f, 1.0f, 0.0f, std::numeric_limits<float>::quiet_NaN(), plane));
    assert(near(vrfusion::CameraToFloorMeters(plane), 0.8f)); // Rejecting bad data leaves the last sample intact.
}

void storage_must_cover_the_last_padded_depth_row() {
    constexpr int widthBytes = 640, pitch = 656;
    constexpr int size = pitch * 239 + widthBytes;
    assert(vrfusion::HasKinectDepthCapacity(pitch, size));
    assert(!vrfusion::HasKinectDepthCapacity(pitch, size - 1));
    assert(!vrfusion::HasKinectDepthCapacity(widthBytes - 1, size));
    assert(!vrfusion::HasKinectDepthCapacity(0, size));

    std::vector<std::uint8_t> depth(size);
    constexpr std::uint16_t lastPixel = 0x1234;
    std::memcpy(depth.data() + size - sizeof(lastPixel), &lastPixel, sizeof(lastPixel));
    assert(vrfusion::KinectDepthPixel(depth.data(), pitch, 319, 239) == lastPixel);
}
} // namespace

int main() {
    measured_plane_is_upward_and_scale_independent();
    storage_must_cover_the_last_padded_depth_row();
    static_assert(vrfusion::FloorSampleAgeMs(50, 1050) == vrfusion::kMaxFloorAgeMs);
    static_assert(vrfusion::FloorSampleAgeMs(0, 100) == vrfusion::kUnknownFloorAgeMs);
    static_assert(vrfusion::FloorSampleAgeMs(150, 100) == vrfusion::kUnknownFloorAgeMs);
    static_assert(vrfusion::FloorSampleAgeMs(1, 200000) == vrfusion::kUnknownFloorAgeMs);
}
