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
    assert(!vrfusion::NormalizeKinectFloor(0.0f, 1.0f, 0.0f, -1.5f, plane)); // Reject overhead/ceiling planes.
    assert(!vrfusion::NormalizeKinectFloor(0.0f, -1.0f, 0.0f, 1.5f, plane));
    assert(!vrfusion::NormalizeKinectFloor(0.0f, 1.0f, 0.0f, std::numeric_limits<float>::quiet_NaN(), plane));
    assert(near(vrfusion::CameraToFloorMeters(plane), 0.8f)); // Rejecting bad data leaves the last sample intact.
}

void corrupt_floor_distance_preserves_the_last_valid_plane() {
    using namespace vrfusion;
    float plane[4]{};
    assert(NormalizeKinectFloor(0, 3, -4, 4, plane));
    const std::array<float, 4> valid{plane[0], plane[1], plane[2], plane[3]};
    const float huge = std::numeric_limits<float>::max();
    const float above = std::nextafter(8.f, std::numeric_limits<float>::infinity());
    const std::array<std::array<float, 4>, 6> bad{{
        {{0, 1, 0, 1.0e9f}}, {{0, -1, 0, -1.0e9f}},
        {{0, 1, 0, huge}}, {{0, .25f, 0, 2.25f}},
        {{0, 1, 0, above}}, {{0, .001f, 0, huge}},
    }};
    for (const auto& candidate : bad) {
        assert(!NormalizeKinectFloor(candidate[0], candidate[1], candidate[2], candidate[3], plane));
        for (std::size_t i = 0; i < valid.size(); ++i) assert(plane[i] == valid[i]);
        const auto fallback = KinectFloorBasis::FromPlane(candidate.data());
        assert(!fallback.measured && near(fallback.distance, 1.f));
        const auto p = fallback.Point({.4f, .3f, 2.f}, false, 1.8f, .05f);
        assert(near(p.x, .4f) && near(p.y, 1.35f) && near(p.z, .2f));
    }
    // The limit is a normalized distance, not a limit on the raw coefficient.
    for (const auto& candidate : std::array<std::array<float, 4>, 3>{{
            {{0, 1, 0, 8}}, {{0, 2, 0, 16}}, {{0, -2, 0, -16}},
        }}) {
        assert(NormalizeKinectFloor(candidate[0], candidate[1], candidate[2], candidate[3], plane));
        assert(near(plane[1], 1.f) && near(plane[3], 8.f));
        const auto basis = KinectFloorBasis::FromPlane(candidate.data());
        assert(basis.measured && near(basis.distance, 8.f));
    }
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

void explicit_recenter_requires_current_measured_level_head() {
    using namespace vrfusion;
    KinectActiveRoute route{},replacement{};route.slot=replacement.slot=1;
    route.epoch.fill('a');replacement.epoch.fill('b');
    const float plane[4]={0,.8f,-.6f,1};
    const auto basis=KinectFloorBasis::FromPlane(plane);
    const FloorVec3 head{0,.4f,2.f},selected{0,.42f,2.1f};
    KinectRecenterSample center;
    const auto publish=[&](uint64_t time=1000,uint64_t floor=950,std::optional<uint64_t> tilt=3,
                         std::optional<uint64_t> floorTilt=3,bool tracked=true,FloorVec3 raw={0,.4f,2.f},
                         FloorVec3 smoothed={0,.42f,2.1f},bool seated=false) {
        return center.Observe(route,7,tilt,seated,time,time,floor,floorTilt,basis,tracked,raw,smoothed);
    };
    assert(!center.Read(route,3,false,1000));
    assert(publish());
    const auto first=center.Read(route,3,false,1249);
    assert(first&&near(*first,basis.Vector(selected,false).z));
    assert(near(basis.Point(selected,true,*first,0).z,0));
    assert(!center.Read(route,3,false,1250));
    assert(!center.Read(route,3,false,999));
    assert(!center.Read(replacement,3,false,1001));
    assert(!center.Read(route,4,false,1001));
    assert(!center.Read(route,std::nullopt,false,1001));
    assert(!center.Read(route,3,true,1001));
    assert(!publish(1001,950,3,3,false));
    assert(!center.Read(route,3,false,1001));
    const float nan=std::numeric_limits<float>::quiet_NaN(), inf=std::numeric_limits<float>::infinity();
    for (const auto& bad : {FloorVec3{nan,0,2},FloorVec3{0,inf,2},FloorVec3{0,0,nan},FloorVec3{0,0,0},FloorVec3{0,0,100}}) {
        assert(publish());assert(!publish(1001,950,3,3,true,bad,selected));
        assert(!center.Read(route,3,false,1001));
        assert(publish());assert(!publish(1001,950,3,3,true,head,bad));
    }
    assert(!publish(1001,950,4,3)); // stale floor after same-angle move
    assert(!publish(1001,950,std::nullopt,std::nullopt));
    assert(!publish(1001,1,3,3));
    assert(!publish(1001,1002,3,3));
    assert(!center.Observe(route,7,3,false,1001,1251,950,3,basis,true,head,selected));
    assert(!center.Observe(route,7,3,false,1001,1000,950,3,basis,true,head,selected));
    assert(!center.Observe(route,0,3,false,1001,1001,950,3,basis,true,head,selected));
    assert(!center.Observe({},7,3,false,1001,1001,950,3,basis,true,head,selected));
    assert(!center.Observe(route,7,3,false,1001,1001,950,3,{},true,head,selected));
    assert(publish(1001,2,3,3,true,head,selected,true));
    assert(center.Read(route,3,true,1001));
    assert(!center.Read(route,3,true,1002)); // measured plane expired independently
    assert(publish(1002,1002,4,4,true,head,selected,true));
    assert(center.Read(route,4,true,1003));
    center.Retire();assert(!center.Read(route,4,true,1003));
}

void center_depth_and_head_velocity_use_level_coordinates() {
    using namespace vrfusion;
    // +27° pitch and -27° pitch: centerZ must be leveled depth, not raw camera Z.
    for(float tilt:{-27.f,27.f}) {
        const float angle=tilt*.01745329252f;
        const float plane[4]={0,std::cos(angle),-std::sin(angle),1};
        const auto basis=KinectFloorBasis::FromPlane(plane);
        const FloorVec3 raw{0,.4f,2.f};float center=0;
        assert(KinectCenterDepth(basis,raw,center));
        assert(std::abs(center-2.f)>.03f);
        assert(near(basis.Point(raw,false,center,0).z,0));
        assert(!KinectCenterDepth(basis,{0,0,std::numeric_limits<float>::quiet_NaN()},center));
        // 1 m/s right, 2 m/s raw depth; transform the vector (no origin translation).
        KinectHeadMotion motion;
        auto first=motion.Observe(raw,basis,false,1,27,true,1000);
        assert(near(FloorDot(first,first),0));
        FloorVec3 next{.033f,.4f,2.066f};
        auto v=motion.Observe(next,basis,false,1,27,true,1033);
        auto expected=basis.Vector({1,0,2},false);
        assert(near(v.x,expected.x)&&near(v.y,expected.y)&&near(v.z,expected.z));
        auto checkZero=[&](FloorVec3 point,bool mirror,std::uint32_t person,long poseTilt,bool stable,std::uint64_t time) {
            auto value=motion.Observe(point,basis,mirror,person,poseTilt,stable,time);
            assert(near(FloorDot(value,value),0));
        };
        checkZero(next,true,1,27,true,1066); // mirror change
        checkZero(next,true,2,27,true,1099); // new skeleton ID
        checkZero(next,true,2,26,true,1132); // motor changed
        checkZero(next,true,2,26,false,1165); // motor pending
        checkZero(next,true,2,26,true,1198); // new baseline after motor
        checkZero(next,true,2,26,true,1298); // stale gap
        checkZero({3,3,3},true,2,26,true,1331); // implausible spike
        motion.Reset();checkZero(next,false,1,27,true,1364);
        // Camera floor/center estimate can change even when measured raw head is still.
        const auto other=KinectFloorBasis::FromPlane(nullptr);
        v=motion.Observe(next,other,false,1,27,true,1397);
        assert(near(FloorDot(v,v),0));
    }
}

void head_velocity_rejected_points_do_not_seed_next_derivative() {
    using namespace vrfusion;
    const auto basis=KinectFloorBasis::FromPlane(nullptr);
    KinectHeadMotion motion;
    const auto obs=[&](float x,uint64_t t){return motion.Observe({x,0,2},basis,false,1,0,true,t).x;};
    assert(near(obs(0,1000),0));
    assert(near(obs(.18f,1033),0)); // 5.45 m/s rejected; old anchor .18 was wrong
    assert(near(obs(.04f,1066),.04f/.066f)); // +.606, not -4.242 m/s
    motion.Reset();assert(near(obs(0,2000),0));
    assert(near(obs(.18f,2033),0)&&near(obs(.36f,2066),0));
    assert(near(obs(.05f,2099),.05f/.099f));
    motion.Reset();assert(near(obs(0,3000),0));
    assert(near(obs(.18f,3033),0)&&near(obs(.36f,3066),0)&&near(obs(.54f,3099),0));
    assert(near(obs(.04f,3132),0)); // expired accepted anchor; first clean sample seeds only
    assert(near(obs(.073f,3165),1.f));
    motion.Reset();assert(near(obs(0,4000),0));
    assert(near(obs(.1f,4005),0)); // subminimum interval must not redefine anchor
    assert(near(obs(.033f,4033),1.f));
}

void radar_block_centers_are_symmetric() {
    using namespace vrfusion;
    const auto a=KinectRadarBlockPoint(0,0,2000), b=KinectRadarBlockPoint(318,238,2000);
    assert(near(a.x,-b.x)&&near(a.y,-b.y)&&near(a.z,2.f)&&near(b.z,2.f));
    const auto l=KinectRadarBlockPoint(158,118,2000),r=KinectRadarBlockPoint(160,120,2000);
    assert(near(l.x,-r.x)&&near(l.y,-r.y));
    assert(near(r.x,2.f/285.63f)&&near(r.y,-2.f/285.63f));
    double sumX=0,sumY=0;
    for(int y=0;y<240;y+=2) for(int x=0;x<320;x+=2) {
        const auto p=KinectRadarBlockPoint(x,y,2000);sumX+=p.x;sumY+=p.y;
    }
    assert(std::abs(sumX)<.001&&std::abs(sumY)<.001);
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
    corrupt_floor_distance_preserves_the_last_valid_plane();
    storage_must_cover_the_last_padded_depth_row();
    measured_side_tilt_is_not_camera_pitch();
    floor_basis_preserves_lengths_and_height_under_pitch_roll_and_mirror();
    explicit_recenter_requires_current_measured_level_head();
    center_depth_and_head_velocity_use_level_coordinates();
    head_velocity_rejected_points_do_not_seed_next_derivative();
    radar_block_centers_are_symmetric();
    radar_grid_edges_and_depth_gaps();
    radar_distances_ignore_only_unmeasured_hands();
    color_conversion_respects_padded_and_truncated_frames();
    camera_cache_rejects_old_modes_and_expired_frames();
    depth_preview_matches_old_palette_for_every_raw_value();
    // E4 / O2: 3x3 IR depth quality grid counters, bounds, unknown=-1, conservative edge bits.
    {
        vrfusion::DepthCoverageGrid3x3 grid;
        assert(grid.Percent(0) == -1 && grid.Percent(-1) == -1 && grid.Percent(9) == -1);
        assert(grid.RowCoveragePercent(0) == -1 && grid.ColCoveragePercent(0) == -1);
        assert(grid.LowCoverageEdgeBits() == 0); // unmeasured must not trigger false warnings.
        // Out-of-bounds pixels ignored safely.
        grid.Add(-1, 0, 1500);
        grid.Add(320, 100, 1500);
        grid.Add(100, -1, 1500);
        grid.Add(100, 240, 1500);
        assert(grid.Percent(0) == -1);
        // Zone 0 (top-left): 1 valid, 1 zero hole, 1 too near, 1 too far -> 25%.
        grid.Add(10, 10, 1500);
        grid.Add(10, 10, 0);
        grid.Add(10, 10, 300);
        grid.Add(10, 10, 4200);
        assert(grid.total[0] == 4 && grid.measured[0] == 1);
        assert(grid.zeroHole[0] == 1 && grid.tooNear[0] == 1 && grid.tooFar[0] == 1);
        assert(grid.Percent(0) == 25);
        // Zone 8 (bottom-right): 2 zero holes -> 0%, triggers bottom + right low-coverage bits.
        grid.Add(300, 220, 0);
        grid.Add(300, 220, -5);
        assert(grid.Percent(8) == 0 && grid.zeroHole[8] == 2);
        const auto bits = grid.LowCoverageEdgeBits(20);
        assert((bits & vrfusion::DepthCoverageGrid3x3::kTopLow) == 0);
        assert((bits & vrfusion::DepthCoverageGrid3x3::kLeftLow) == 0);
        assert((bits & vrfusion::DepthCoverageGrid3x3::kBottomLow) != 0);
        assert((bits & vrfusion::DepthCoverageGrid3x3::kRightLow) != 0);
        assert(grid.RowCoveragePercent(2) == 0 && grid.ColCoveragePercent(2) == 0);
    }
    // Actual host receipt time, not scan completion, controls publication.
    {
        using vrfusion::EvaluateRadarEvidence;
        constexpr uint64_t now=2000;
        const auto check=[&](uint64_t depth,uint64_t floor,uint64_t head,uint64_t headFloor,
                             bool active=true,bool projection=true,bool measured=true,bool basis=true,
                             bool tracked=true,bool grid=true,bool height=true) {
            return EvaluateRadarEvidence(now,depth,floor,head,headFloor,active,projection,measured,basis,tracked,grid,height);
        };
        auto e=check(1900,1001,1751,1001);
        assert(e.coverage&&e.grid&&e.tracking&&e.obstacleStamp==1001);
        e=check(1001,1900,1950,1900);assert(e.obstacleStamp==1001);
        e=check(1900,1000,1950,1000);assert(e.coverage&&!e.grid&&!e.tracking&&!e.obstacleStamp);
        e=check(1000,1900,1950,1900);assert(!e.coverage&&!e.grid&&!e.tracking&&!e.obstacleStamp);
        e=check(1900,1750,1750,1750);assert(e.coverage&&e.grid&&!e.tracking&&!e.obstacleStamp);
        e=check(1900,1751,1751,1751);assert(e.tracking&&e.obstacleStamp==1751);
        for (auto bad : {uint64_t{0},now+1}) {
            e=check(bad,1900,1950,1900);assert(!e.coverage&&!e.grid&&!e.tracking&&!e.obstacleStamp);
            e=check(1900,bad,1950,bad);assert(e.coverage&&!e.grid&&!e.tracking&&!e.obstacleStamp);
            e=check(1900,1900,bad,1900);assert(e.coverage&&e.grid&&!e.tracking&&!e.obstacleStamp);
        }
        e=check(1900,1950,1900,1950);assert(e.grid&&!e.tracking&&!e.obstacleStamp); // plane newer than head
        e=check(1900,1900,1950,1899);assert(e.grid&&!e.tracking&&!e.obstacleStamp); // different basis receipt
        e=check(1900,1900,1950,1900,true,true,true,false);assert(e.grid&&!e.tracking&&!e.obstacleStamp); // same tick, different plane
        e=check(1900,1900,1950,1900,false);assert(!e.coverage&&!e.grid&&!e.tracking&&!e.obstacleStamp);
        e=check(1900,1900,1950,1900,true,false);assert(e.coverage&&!e.grid&&!e.tracking&&!e.obstacleStamp);
        e=check(1900,1900,1950,1900,true,true,false);assert(e.coverage&&!e.grid&&!e.tracking&&!e.obstacleStamp);
        e=check(1900,1900,1950,1900,true,true,true,true,false);assert(e.coverage&&e.grid&&!e.tracking&&!e.obstacleStamp);
        e=check(1900,1900,1950,1900,true,true,true,true,true,false);assert(e.coverage&&e.grid&&e.tracking&&!e.obstacleStamp);
        e=check(1900,1900,1950,1900,true,true,true,true,true,true,false);assert(e.tracking&&!e.obstacleStamp);
        // Same immutable observations can be eligible before a delayed scan,
        // then expire before publication. No processing-time renewal.
        const auto early=EvaluateRadarEvidence(1999,1900,1750,1750,1750,true,true,true,true,true,true,true);
        const auto late=EvaluateRadarEvidence(2000,1900,1750,1750,1750,true,true,true,true,true,true,true);
        assert(early.obstacleStamp==1750&&late.coverage&&late.grid&&!late.tracking&&!late.obstacleStamp);
    }
    static_assert(vrfusion::FloorSampleAgeMs(50, 1050) == vrfusion::kMaxFloorAgeMs);
    static_assert(vrfusion::FloorSampleAgeMs(0, 100) == vrfusion::kUnknownFloorAgeMs);
    static_assert(vrfusion::FloorSampleAgeMs(150, 100) == vrfusion::kUnknownFloorAgeMs);
    static_assert(vrfusion::FloorSampleAgeMs(1, 200000) == vrfusion::kUnknownFloorAgeMs);
}
