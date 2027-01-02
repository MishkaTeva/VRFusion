"""Replay P6 acquisition boundaries outside the ordinary controller pose fixture."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

if __package__:
    from .test_driver_pose import coupled_hands_fixture, root, section
else:
    from test_driver_pose import coupled_hands_fixture, root, section


def fixture():
    # Keep the actual driver controller calls and the production failure branches.
    head_tail = section("if(g_hmd) g_hmd->UpdatePosition(hx,", "bool ctrlLeftInferred =")
    preflight = head_tail.split("if(g_hmd)g_hmd->HoldHeadVelocity();", 1)[1].split("}", 1)[1]
    invalidate = section("const auto invalidateBody = [&]()", "guardRoomEpoch.Reset();")
    selection_gate = section("if(selection.invalidate) invalidateBody();", "// B2: use exactly")
    empty = section("if (found) {", "jointRollMemory={};").split("} else {", 1)[1]
    failed = section("frameBudget.ObserveSkeletonWorkMs(GetTickCount64(), skeletonWorkMs);",
                     "// The SDK may stop delivering frames altogether.").split("} else {", 1)[1]
    sample = coupled_hands_fixture.split("static bool near(", 1)[0]
    return PREAMBLE + sample.replace("bool ctrlLeftInferred =", preflight + "bool ctrlLeftInferred =") + r"""
static void ApplySelection(const vrfusion::KinectBodyDecision& selection) {
    """ + invalidate + "};\n" + selection_gate + r"""
}
static void Interrupt(int kind) {
    const int skeletonWait=kind;
    if(kind<2) {
        if(kind==0) {
""" + empty + """
        } else {
""" + failed + """
}
""" + REPLAY


PREAMBLE = r"""
#include <cstdio>
#include <optional>
#include <mutex>
#include "floor_geometry.h"
#include "kinect_body_selection.h"
#include "latency_alignment.h"
#include "chair_sit_guard.h"
// Seed a real chair session independently of the P6 packet replay. The
// exact acquisition failure branches must retire active posture evidence,
// but only body ownership invalidation retires the qualified reference.
static vrfusion_fbt::ChairSitSessionTracker chairSitSession;
static void resetChairSit(){chairSitSession.Reset();}
// Exercise actual recenter retirement in the same production loss blocks.
static std::mutex g_kinectSensorMutex;
static vrfusion::KinectRecenterSample g_kinectCenterObservation;
static vrfusion::KinectActiveRoute recenterRoute;
""" + section("static void RetireKinectCenterObservation()", "static vrfusion::ElbowPreviewLease") + r"""
namespace vrfusion { enum class KinectAcquisition { ReadFailed, Timeout, WaitFailed }; }
constexpr int WAIT_TIMEOUT=2;
struct Stub {
    void Reset() {}
    void ReleaseLocks() {}
    void Retire() {}
    void HoldHeadVelocity() {}
    void InterruptSkeletonWork() {}
    void Acquisition(vrfusion::KinectAcquisition,int) {}
    int jointShadow=0;
} frameBudget, skeletonDiag, jointShadow, headMotion, legKinematicsGuard;
Stub* g_hmd=nullptr;
// The production loss branches also retire the timed measured-elbow preview.
// Keep those statements in the extracted replay, with independently observable
// stubs rather than dropping the new lifecycle calls from the P6 fixture.
unsigned elbowRetireCalls=0;
void RetireElbowPreview(){++elbowRetireCalls;}
unsigned soleRetireCalls=0;
void RetireSoleReference(){++soleRetireCalls;}
unsigned depthPairRetireCalls=0;
void RetireDepthPair(){++depthPairRetireCalls;}
struct StubElbow {
    bool adaptive=true;unsigned disableCalls=0;
    bool SetAdaptiveElbowOutput(bool enabled){const bool changed=adaptive!=enabled;adaptive=enabled;if(!enabled)++disableCalls;return changed;}
} leftElbow,rightElbow;
StubElbow* g_trackerLeftElbow=&leftElbow;
StubElbow* g_trackerRightElbow=&rightElbow;
void InvalidateHmdYawObservation() {}
bool alignmentFrameCurrent=true;
std::optional<uint64_t> shadowTiltBefore=1,shadowTiltAtReceipt=1;
struct Tilt {
    std::optional<uint64_t> current=1;
    std::optional<uint64_t> StableGeneration() const { return current; }
} g_kinectTiltMailbox;
"""

REPLAY = r"""
int main() {
    g_optInCoupledHandsGuard=true;
    constexpr auto measured=NUI_SKELETON_POSITION_TRACKED, inferred=NUI_SKELETON_POSITION_INFERRED;
    int failures=0;
    recenterRoute.slot=1;recenterRoute.epoch.fill('a');
    const float plane[4]={0,1,0,1};
    const auto floorBasis=vrfusion::KinectFloorBasis::FromPlane(plane);
    for(int kind=0;kind<12;++kind) {
        coupledHandsGuard.Reset();
        chairSitSession.Reset();
        for(uint64_t t=1000;t<=1264;t+=33)
            chairSitSession.MaybeSeedStanding(t,false,true,true,true,true,5.0,5.0,true,1.70,2.0);
        vrfusion_fbt::ChairSitInput posture{};
        posture.enabled=true;posture.standingHeadHeightM=chairSitSession.standingHeadM;
        posture.head={0,1.30,0};posture.pelvis={0,.72,.05};posture.torsoTracked=true;
        posture.leftKneeMeasured=posture.rightKneeMeasured=true;
        posture.leftKneeFlexDeg=posture.rightKneeFlexDeg=90;
        posture.feetGrounded=posture.feetBothMeasured=true;
        posture.timestampMs=1300;chairSitSession.guard.Observe(posture);
        posture.timestampMs=1500;chairSitSession.guard.Observe(posture);
        chairSitSession.RememberConfidentPelvis({0,.85,.05},1500);
        if(std::fabs(chairSitSession.standingHeadM-1.70)>1e-9||!chairSitSession.guard.IsChairSitActive())return 27;
        elbowRetireCalls=0;soleRetireCalls=0;depthPairRetireCalls=0;leftElbow={};rightElbow={};
        shadowTiltBefore=shadowTiltAtReceipt=g_kinectTiltMailbox.current=1;
        if(!g_kinectCenterObservation.Observe(recenterRoute,1,1,false,100,100,100,1,floorBasis,true,{0,.4f,2},{0,.4f,2})||
           !g_kinectCenterObservation.Read(recenterRoute,1,false,100))return 31;
        vrfusion::KinectAlignmentFrameFence frames;
        vrfusion::KinectBodySelection bodies;
        using Frame=std::array<vrfusion::KinectBodyCandidate,2>;
        constexpr vrfusion::KinectBodyCandidate a{true,1},b{true,2};
        if(bodies.Observe(Frame{a},100).index!=0) return 20;
        alignmentFrameCurrent=frames.Observe(10,100);
        Sample(100,measured,measured,-.05f,.05f);
        if(kind==0 || kind>=9) {
            const auto body=bodies.Observe(kind==0?Frame{}:kind==9?Frame{b}:
                                           kind==10?Frame{a,a}:Frame{b,a},133);
            ApplySelection(body);
            if(kind==11) { // SDK slot reorder with the same unique owner
                if(body.index!=1 || !coupledHandsGuard.HasConfidentRelative()) return 21;
                Sample(133,measured,NUI_SKELETON_POSITION_NOT_TRACKED,-.04f,.01f);
            } else {
                if(body.index || body.invalidate!=(kind!=0)) return 22;
                if(kind!=0 && coupledHandsGuard.HasConfidentRelative()) return 24;
                Interrupt(0);
            }
        } else if(kind<4) Interrupt(kind); // read failed, timeout, wait failed
        else if(kind==4) {
            alignmentFrameCurrent=frames.Observe(10,133); // same SDK frame, later host receipt
            Sample(133,measured,measured,-.05f,.05f);
        } else if(kind==5) {
            shadowTiltBefore=shadowTiltAtReceipt=g_kinectTiltMailbox.current=2; // same angle, new epoch
        } else {
            if(kind==6) shadowTiltAtReceipt=2;
            if(kind==7) g_kinectTiltMailbox.current.reset();
            if(kind==8) g_kinectTiltMailbox.current=2;
            Sample(133,measured,measured,-.05f,.05f);
            shadowTiltAtReceipt=g_kinectTiltMailbox.current=1;
        }
        if(kind<4||kind==9||kind==10){
            if(g_kinectCenterObservation.Read(recenterRoute,1,false,133))return 32;
            if(!elbowRetireCalls||!soleRetireCalls||!depthPairRetireCalls||leftElbow.adaptive||rightElbow.adaptive||!leftElbow.disableCalls||!rightElbow.disableCalls)return 25;
        }else if(kind==11){
            if(!g_kinectCenterObservation.Read(recenterRoute,1,false,133))return 33;
            if(elbowRetireCalls||soleRetireCalls||!leftElbow.adaptive||!rightElbow.adaptive||leftElbow.disableCalls||rightElbow.disableCalls)return 26;
        }
        if(kind<4){
            if(std::fabs(chairSitSession.standingHeadM-1.70)>1e-9||chairSitSession.guard.IsChairSitActive()||
                chairSitSession.FreshConfidentPelvis(1501))return 28;
        }else if(kind==9||kind==10){
            if(chairSitSession.standingHeadM!=0||chairSitSession.guard.IsChairSitActive()||
                chairSitSession.FreshConfidentPelvis(1501))return 29;
        }else if(kind==11){
            if(std::fabs(chairSitSession.standingHeadM-1.70)>1e-9||!chairSitSession.guard.IsChairSitActive()||
                !chairSitSession.FreshConfidentPelvis(1501))return 30;
        }
        if(bodies.Observe(Frame{b,a},166).index!=1) return 23;
        alignmentFrameCurrent=frames.Observe(12,166);
        Sample(166,measured,inferred,-.04f,.01f);
        if(right.x!=.01f || !right.inferred || left.x!=-.04f || left.inferred) {
            std::fprintf(stderr,"stale P6 anchor after interruption %d\n",kind);
            ++failures;
        }
        // A genuinely measured crossing re-establishes the opposite direction.
        Sample(199,measured,measured,.05f,-.05f);
        if(left.x!=.05f || right.x!=-.05f || left.inferred || right.inferred) ++failures;
        Sample(232,measured,inferred,.04f,-.01f);
        if(left.x!=.04f || left.inferred || !right.inferred || std::fabs(right.x+.0475f)>1e-5f)
            ++failures;
    }
    return failures;
}
"""


class CoupledHandsDriverTests(unittest.TestCase):
    def test_acquisition_boundaries(self):
        compiler = os.environ.get("CXX") or next(
            (path for name in ("g++", "clang++", "cl") if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("C++17 compiler required")
        with tempfile.TemporaryDirectory(prefix="p6-driver-") as temp:
            path = Path(temp)
            source = path / "replay.cpp"
            source.write_text(fixture(), encoding="utf-8")
            binary = path / ("replay.exe" if os.name == "nt" else "replay")
            include = root / "driver_vrfusion/src"
            if Path(compiler).stem.lower() in ("cl", "clang-cl"):
                flags = ["/nologo", "/W4", "/WX", "/O2", "/std:c++17", "/EHsc", "/utf-8",
                         f"/I{include}", str(source), f"/Fe:{binary}"]
            else:
                flags = ["-std=c++17", "-Wall", "-Wextra", "-Werror", "-pedantic", "-O2",
                         "-I", str(include), str(source), "-o", str(binary)]
            subprocess.run([compiler, *flags], cwd=path, check=True)
            subprocess.run([binary], cwd=path, check=True)


if __name__ == "__main__":
    unittest.main()
