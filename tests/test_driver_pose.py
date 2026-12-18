#!/usr/bin/env python3
"""Exercise isolated production driver math without Windows, SteamVR or hardware."""
import os
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parents[1]
src = (root / "driver_vrfusion/src/driver_vrfusion.cpp").read_text(encoding="utf-8")


def section(start, end):
    return src[src.index(start):src.index(end, src.index(start))]


slerp = section("static vr::HmdQuaternion_t SlerpQuat(", "static std::string g_phoneSenderIp")
pose = section("struct PoseInterpolator {", "class CVRFusionHMD").replace(
    "std::chrono::steady_clock", "FixtureClock"
)
flip = section("if (hmdHorizValid &&", "g_isFacingBack.store(s_isFacingBack);")
yaw = section("if (g_autoYawDriftFix.load() &&", "// Helper: build full 3D orientation")

fixture = r'''
#include <atomic>
#include <cassert>
#include <chrono>
#include <cmath>

namespace vr {
struct HmdQuaternion_t { double w, x, y, z; };
struct DriverPose_t { double vecPosition[3], vecVelocity[3]; HmdQuaternion_t qRotation; };
}
struct FixtureClock {
    using time_point = std::chrono::steady_clock::time_point;
    inline static time_point value{};
    static time_point now() { return value; }
    static void step(int milliseconds) { value += std::chrono::milliseconds(milliseconds); }
};
''' + slerp + pose + r'''
static bool near(double actual, double expected, double tolerance = 0.0001) {
    return std::abs(actual - expected) < tolerance;
}

static void testPose() {
    PoseInterpolator p;
    vr::DriverPose_t output{};
    const vr::HmdQuaternion_t identity{1, 0, 0, 0};
    const vr::HmdQuaternion_t turn{0.707106781187, 0, 0.707106781187, 0};
    p.OnKinectSample(0, 1, 2, identity, false, true, 6);
    FixtureClock::step(8);
    p.OnKinectSample(1, 1, 2, identity, false, true, 6); // Too fast to be a new Kinect sample.
    p.FillPose(output);
    assert(near(output.vecPosition[0], 0));
    FixtureClock::step(25);
    p.OnKinectSample(0.033f, 1, 2, turn, false, true, 6);
    FixtureClock::step(8);
    p.FillPose(output);
    assert(near(output.vecVelocity[0], 0.55));
    assert(near(output.vecPosition[0], 0.033 + 0.55 * 0.008));
    assert(output.qRotation.y > 0.0 && output.qRotation.y < turn.y);
    FixtureClock::step(25);
    p.OnKinectSample(0.066f, 1, 2, turn, true, true, 6);
    p.FillPose(output);
    assert(near(output.vecVelocity[0], 0));
    FixtureClock::step(8);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 0.066)); // Inferred joint shouldn't continue old drift.
    FixtureClock::step(25);
    p.OnKinectSample(0.099f, 1, 2, turn, false, true, 6);
    FixtureClock::step(60);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 0.099 + 0.55 * 0.045));
    assert(near(output.vecVelocity[0], 0));
    p.OnKinectSample(10, 10, 10, turn, false, false, 6);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 0.099));
    p.OnKinectSample(1, 1, 2, identity, false, true, 6);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 1) && near(output.vecVelocity[0], 0));
    FixtureClock::step(251);
    p.OnKinectSample(3, 1, 2, identity, false, true, 6);
    p.FillPose(output);
    assert(near(output.vecPosition[0], 3) && near(output.vecVelocity[0], 0));
}

struct FacingFixture {
    bool s_isFacingBack = false;
    int s_flipConfirmFrames = 0;
    bool step(float dot, bool valid = true) {
        const bool hmdHorizValid = valid;
        constexpr int NUI_SKELETON_POSITION_TRACKED = 1;
        const int st_lsh = 1, st_rsh = 1;
        struct Point { float x; };
        const Point lshoulder{-0.2f}, rshoulder{0.2f};
        const float rawBodyFwdX = 0, rawBodyFwdZ = -1;
        const float hmdUnitX = std::sqrt(1.0f - dot * dot), hmdUnitZ = -dot;
''' + flip + r'''
        return s_isFacingBack;
    }
};

static void testFlip() {
    FacingFixture f;
    for (int i = 0; i < 10; ++i) assert(!f.step(0));
    for (int i = 0; i < 5; ++i) assert(!f.step(-0.7f));
    assert(!f.step(-0.9f, false));
    for (int i = 0; i < 5; ++i) assert(!f.step(-0.7f));
    assert(f.step(-0.7f));
    for (int i = 0; i < 8; ++i) assert(f.step(0.1f));
    for (int i = 0; i < 5; ++i) assert(f.step(0.6f));
    assert(!f.step(0.6f));
}

float yawStep(float correction, float bYaw, float hYaw, float hmdGyroMag = 0,
              bool tracked = true, bool s_isFacingBack = false, bool enabled = true) {
    std::atomic<float> g_hmdYawCorrectionRad{correction};
    std::atomic<bool> g_autoYawDriftFix{enabled};
    constexpr int NUI_SKELETON_POSITION_TRACKED = 1;
    const int st_lsh = 1, st_rsh = 1, st_head = int(tracked);
    struct Point { float x; };
    const Point lshoulder{-0.2f}, rshoulder{0.2f};
    const bool hmdHorizValid = true;
    const float hmdFwdY = 0;
    const float rawBodyFwdX = -std::sin(bYaw), rawBodyFwdZ = -std::cos(bYaw);
    hYaw += correction; // GetRawRotation() returns the world-corrected quaternion.
    const float hmdUnitX = -std::sin(hYaw), hmdUnitZ = -std::cos(hYaw);
''' + yaw + r'''
    return g_hmdYawCorrectionRad.load();
}
static void testYaw() {
    assert(yawStep(0, 0.15f, 0.0f) > 0);
    assert(near(yawStep(0.0, 0.3f, 0.0f), 0.0)); // Large intended turn shouldn't be corrected.
    assert(near(yawStep(0.0, 0.1f, 0.0f, 0.10f), 0.0));
    assert(near(yawStep(0.0, 0.1f, 0.0f, 0.0f, false), 0.0));
    assert(near(yawStep(0.0, 0.1f, 0.0f, 0.0f, true, true), 0.0));
    assert(near(yawStep(0.0, 0.1f, 0.0f, 0.0f, true, false, false), 0.0));
    assert(near(yawStep(0, 3.13f, -3.13f), (6.26f - 6.28318530f) * 0.004f));
    float correction = 0;
    for (int i = 0; i < 1000; ++i) correction = yawStep(correction, 0.12f, 0.0f);
    assert(correction > 0.117f && correction <= 0.120f);
}
int main() { testPose(); testFlip(); testYaw(); }
'''

with tempfile.TemporaryDirectory(prefix="vrfusion-pose-") as temp:
    binary = Path(temp) / "pose-fixture"
    subprocess.run(
        [
            os.environ.get("CXX", "g++"), "-std=c++17", "-Wall", "-Wextra",
            "-Werror", "-pedantic", "-x", "c++", "-o", str(binary), "-",
        ],
        input=fixture,
        text=True,
        check=True,
    )
    subprocess.run([binary], check=True)

print("Pose, back-facing hysteresis and yaw fixtures passed")
