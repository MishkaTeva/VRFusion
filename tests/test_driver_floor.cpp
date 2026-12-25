#include "../driver_vrfusion/src/floor_geometry.h"
#include "../driver_vrfusion/src/kinect_camera.h"

#include <array>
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

void measured_side_tilt_is_not_camera_pitch() {
    float plane[4]{};
    assert(vrfusion::NormalizeKinectFloor(0, 3, 4, 4, plane));
    assert(near(vrfusion::FloorSideTiltDegrees(plane), 0.0f));
    assert(vrfusion::NormalizeKinectFloor(1, 2, 1, 2, plane));
    assert(near(vrfusion::FloorSideTiltDegrees(plane), 26.56505f));
    assert(vrfusion::NormalizeKinectFloor(-1, 2, 1, 2, plane));
    assert(near(vrfusion::FloorSideTiltDegrees(plane), -26.56505f));
}

void floor_basis_preserves_lengths_and_height_under_pitch_roll_and_mirror() {
    using namespace vrfusion;
    const float flat[4]={0,1,0,1};
    const auto identity=KinectFloorBasis::FromPlane(flat);
    assert(identity.measured);
    auto p=identity.Point({.4f,.3f,2},false,1.8f,.05f);
    assert(near(p.x,.4f)&&near(p.y,1.35f)&&near(p.z,.2f));
    auto invalid=KinectFloorBasis::FromPlane(nullptr);
    assert(!invalid.measured);
    p=invalid.Point({.4f,.3f,2},false,1.8f,.05f);
    assert(near(p.x,.4f)&&near(p.y,1.35f)&&near(p.z,.2f));
    // Pitch-only retains the original x and z formula.
    const float pitch[4]={0,.8f,-.6f,1};
    const auto pitched=KinectFloorBasis::FromPlane(pitch);
    auto v=pitched.Vector({.2f,.3f,2},false);
    assert(near(v.x,.2f)&&near(v.z,.6f*.3f+.8f*2));
    // Pure roll: points along the actual horizontal floor axis stay level and metrically correct.
    const float roll[4]={.6f,.8f,0,1};
    const auto rolled=KinectFloorBasis::FromPlane(roll);
    const auto aligned=rolled.Vector({.8f,-.6f,0},false);
    assert(near(aligned.x,1)&&near(aligned.y,0)&&near(aligned.z,0));
    const auto mirrored=rolled.Vector({.8f,-.6f,0},true);
    assert(near(mirrored.x,-1)&&near(mirrored.y,0)&&near(mirrored.z,0));
    const auto vertical=rolled.Vector({.6f,.8f,0},false);
    assert(near(vertical.x,0)&&near(vertical.y,1)&&near(vertical.z,0));
    // Combined pitch and roll, all transformed vectors orthogonal, unit and right-handed.
    float combined[4]{}; assert(NormalizeKinectFloor(.3f,.85f,-.4f,1,combined));
    const auto basis=KinectFloorBasis::FromPlane(combined);
    assert(basis.measured&&near(FloorDot(basis.up,basis.up),1)&&near(FloorDot(basis.right,basis.right),1)&&near(FloorDot(basis.depth,basis.depth),1));
    assert(near(FloorDot(basis.right,basis.up),0)&&near(FloorDot(basis.right,basis.depth),0)&&near(FloorDot(basis.up,basis.depth),0));
    assert(near(FloorDot(FloorCross(basis.right,basis.up),basis.depth),1));
    const FloorVec3 a{.22f,.33f,2.1f}, b{-.15f,.12f,1.8f};
    const FloorVec3 delta{a.x-b.x,a.y-b.y,a.z-b.z};
    for(bool mirror:{false,true}) {
        const auto aw=basis.Point(a,mirror,2,.07f), bw=basis.Point(b,mirror,2,.07f), dw=basis.Vector(delta,mirror);
        assert(near(aw.x-bw.x,dw.x)&&near(aw.y-bw.y,dw.y)&&near(aw.z-bw.z,dw.z));
        assert(near(FloorDot(dw,dw),FloorDot(delta,delta)));
        // Radar and skeleton use the same x/z; radar uses physical floor height without avatar height offset.
        const auto radar=basis.Point(a,mirror,2,0);
        assert(near(radar.x,aw.x)&&near(radar.z,aw.z)&&near(radar.y+.07f,aw.y));
        assert(near(radar.y,PhysicalFloorHeight(combined,a.x,a.y,a.z)));
        RadarSkeleton skeleton;
        skeleton.Observe({aw.x,aw.y,aw.z},{bw.x,bw.y,bw.z},true,{0,0,0},false);
        assert(near(skeleton.DistanceSquared(radar.x,radar.z),0));
    }
}

void radar_grid_edges_and_depth_gaps() {
    assert(vrfusion::RadarGridAxis(-2.01f) == -1);
    assert(vrfusion::RadarGridAxis(-2.0f) == 0);
    assert(vrfusion::RadarGridAxis(0.0f) == 32);
    assert(vrfusion::RadarGridAxis(std::nextafter(2.0f, 0.0f)) == 63);
    assert(vrfusion::RadarGridAxis(2.0f) == -1);
    assert(vrfusion::RadarGridAxis(std::numeric_limits<float>::quiet_NaN()) == -1);
    vrfusion::DepthCoverage c;
    assert(c.Percent(0) == -1);
    c.Add(0, 0); c.Add(106, 450);
    c.Add(107, 3800); c.Add(213, 8191);
    c.Add(214, 3801); c.Add(319, 4095);
    assert(c.Percent(0) == 50 && c.Percent(1) == 50 && c.Percent(2) == 0);
}

void radar_distances_ignore_only_unmeasured_hands() {
    vrfusion::RadarSkeleton radar;
    const vrfusion::RadarPoint head{0.0f, 1.65f, 0.0f};
    const vrfusion::RadarPoint left{-1.0f, 0.2f, 0.0f}, right{1.0f, 0.2f, 0.0f};
    radar.Observe(head, left, true, right, true);
    assert(radar.DistanceSquared(-1.0f, 0.0f) == 0.0f);
    assert(radar.DistanceSquared(1.0f, 0.0f) == 0.0f);
    radar.Observe(head, left, false, right, true);
    assert(radar.left == head && radar.right == right);
    assert(radar.DistanceSquared(-1.0f, 0.0f) == 1.0f);
    assert(radar.DistanceSquared(1.0f, 0.0f) == 0.0f);
    auto invalid = right;
    invalid[1] = std::numeric_limits<float>::quiet_NaN();
    radar.Observe(head, left, true, invalid, true);
    assert(radar.left == left && radar.right == head);
    assert(radar.DistanceSquared(1.0f, 0.0f) == 1.0f);
    radar.ClearHands();
    assert(radar.head == head && radar.left == head && radar.right == head);
    assert(radar.DistanceSquared(-1.0f, 0.0f) == 1.0f);
    radar.Observe(head, left, true, right, false);
    assert(radar.DistanceSquared(-1.0f, 0.0f) == 0.0f);
}

void color_conversion_respects_padded_and_truncated_frames() {
    constexpr int pitch = 640*4 + 16, exact = pitch*479 + 640*4;
    std::vector<std::uint8_t> in(exact, 0x7d), out(vrfusion::kCameraRgbaBytes, 0x42);
    constexpr std::array<std::uint8_t, 4> bgra{9, 15, 127, 3}, rgba{127, 15, 9, 255};
    std::memcpy(in.data() + pitch, bgra.data(), 4);
    std::memcpy(in.data() + exact - 4, bgra.data(), 4);
    assert(!vrfusion::ConvertKinectColor(in.data(), pitch, exact-1, out.data(), out.size()));
    assert(!vrfusion::ConvertKinectColor(in.data(), -pitch, exact, out.data(), out.size()));
    assert(!vrfusion::ConvertKinectColor(nullptr, pitch, exact, out.data(), out.size()));
    assert(!vrfusion::ConvertKinectColor(in.data(), pitch, exact, out.data(), out.size()-1));
    assert(out.front() == 0x42 && out.back() == 0x42);
    assert(vrfusion::ConvertKinectColor(in.data(), pitch, exact, out.data(), out.size()));
    assert(std::memcmp(out.data() + 640*4, rgba.data(), 4) == 0);
    assert(std::memcmp(out.data() + out.size() - 4, rgba.data(), 4) == 0);
}

void camera_cache_rejects_old_modes_and_expired_frames() {
    using namespace std::chrono;
    const auto now = steady_clock::time_point{} + seconds(1);
    const auto rgb = vrfusion::SelectCameraMode(0, 1);
    const auto depth = vrfusion::SelectCameraMode(rgb, 2);
    const auto rgbAgain = vrfusion::SelectCameraMode(depth, 1);
    const auto off = vrfusion::SelectCameraMode(rgbAgain, 0);
    assert(vrfusion::CameraMode(rgbAgain) == 1 && rgbAgain != rgb);
    assert(vrfusion::CameraMode(off) == 0 && off != 0);
    assert(vrfusion::SelectCameraMode(rgbAgain, 1) == rgbAgain);
    assert(!vrfusion::CameraFrameStamp{}.Current(0, now));
    const vrfusion::CameraFrameStamp first{rgb, 1, now};
    assert(first.Current(rgb, now));
    assert(first.Current(rgb, now + milliseconds(499)));
    assert(!first.Current(rgb, now + milliseconds(500)));
    assert(!first.Current(rgb, now - milliseconds(1)));
    assert(!first.Current(depth, now));
    assert(!first.Current(rgbAgain, now));
    assert(!first.Current(off, now));
    const vrfusion::CameraFrameStamp recovered{rgbAgain, 2, now + seconds(2)};
    assert(recovered.Current(rgbAgain, now + seconds(2)));
}

void depth_preview_matches_old_palette_for_every_raw_value() {
    constexpr int pitch = 320*2 + 20, exact = pitch*239 + 320*2;
    std::vector<std::uint8_t> in(exact, 0xc3), out(vrfusion::kCameraRgbaBytes, 0x42);
    for (unsigned i = 0; i < 65536; i++) {
        std::uint16_t raw = static_cast<std::uint16_t>(i);
        std::memcpy(in.data() + (i/320)*pitch + (i%320)*2, &raw, 2);
    }
    assert(!vrfusion::ConvertKinectDepth(in.data(), pitch, exact-1, false, out.data(), out.size()));
    assert(!vrfusion::ConvertKinectDepth(in.data(), 0, exact, false, out.data(), out.size()));
    assert(!vrfusion::ConvertKinectDepth(nullptr, pitch, exact, false, out.data(), out.size()));
    assert(out.front() == 0x42 && out.back() == 0x42);
    for (bool ir : {false, true}) {
        assert(vrfusion::ConvertKinectDepth(in.data(), pitch, exact, ir, out.data(), out.size()));
        for (unsigned i = 0; i < 65536; i++) {
            std::array<std::uint8_t, 4> expected{0, 0, 0, 255};
            const auto mm = i >> 3;
            if (!ir && (i & 7)) expected = {0, 255, 120, 255};
            else if (mm > 500 && mm < 4500) {
                const float n = (float)(mm - 500) / 4000.0f;
                if (ir) expected[0] = expected[1] = expected[2] = (uint8_t)((1.0f - n)*255.0f);
                else if (n < 0.25f) expected = {0, (uint8_t)(n*4.0f*255.0f), 255, 255};
                else if (n < 0.5f) expected = {0, 255, (uint8_t)((1.0f - (n - 0.25f)*4.0f)*255.0f), 255};
                else if (n < 0.75f) expected = {(uint8_t)((n - 0.5f)*4.0f*255.0f), 255, 0, 255};
                else expected = {255, (uint8_t)((1.0f - (n - 0.75f)*4.0f)*255.0f), 0, 255};
            }
            const auto x = (i%320)*2, y = (i/320)*2;
            for (int dy = 0; dy < 2; dy++) for (int dx = 0; dx < 2; dx++)
                assert(std::memcmp(out.data() + ((y + dy)*640 + x + dx)*4, expected.data(), 4) == 0);
        }
    }
}
} // namespace

int main() {
    measured_plane_is_upward_and_scale_independent();
    storage_must_cover_the_last_padded_depth_row();
    measured_side_tilt_is_not_camera_pitch();
    floor_basis_preserves_lengths_and_height_under_pitch_roll_and_mirror();
    radar_grid_edges_and_depth_gaps();
    radar_distances_ignore_only_unmeasured_hands();
    color_conversion_respects_padded_and_truncated_frames();
    camera_cache_rejects_old_modes_and_expired_frames();
    depth_preview_matches_old_palette_for_every_raw_value();
    static_assert(vrfusion::FloorSampleAgeMs(50, 1050) == vrfusion::kMaxFloorAgeMs);
    static_assert(vrfusion::FloorSampleAgeMs(0, 100) == vrfusion::kUnknownFloorAgeMs);
    static_assert(vrfusion::FloorSampleAgeMs(150, 100) == vrfusion::kUnknownFloorAgeMs);
    static_assert(vrfusion::FloorSampleAgeMs(1, 200000) == vrfusion::kUnknownFloorAgeMs);
}
