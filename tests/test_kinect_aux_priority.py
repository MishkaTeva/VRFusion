"""CPU replay of the actual Kinect auxiliary admission lambda, no SDK/device."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SRC = (ROOT / 'driver_vrfusion/src/driver_vrfusion.cpp').read_text(encoding='utf-8')


def run_fixture(fixture):
    with tempfile.TemporaryDirectory(prefix='vrfusion-kinect-aux-') as tmp:
        path = Path(tmp); cpp = path / 'replay.cpp'; exe = path / 'replay.exe'
        cpp.write_text(fixture, encoding='utf-8')
        compiler = os.environ.get('CXX', 'cl' if os.name == 'nt' else 'g++')
        include = ROOT / 'driver_vrfusion/src'
        if Path(compiler).stem.lower() == 'cl':
            cmd = [compiler, '/nologo', '/std:c++17', '/EHsc', '/W4', '/WX', '/utf-8', f'/I{include}', f'/Fo{path / "replay.obj"}', f'/Fe{exe}', str(cpp)]
        else:
            cmd = [compiler, '-std=c++17', '-Wall', '-Wextra', '-Werror', '-pedantic', '-I', str(include), str(cpp), '-o', str(exe)]
        subprocess.run(cmd, check=True, cwd=path, timeout=60)
        subprocess.run([str(exe)], check=True, cwd=path, timeout=15)

class KinectAuxPriority(unittest.TestCase):
    def test_real_gate_uses_current_clock_and_manual_reset_signal(self):
        # A zero-time wait is observational only for the actual manual-reset event.
        self.assertIn('g_hKinectSkelEvent = CreateEvent(nullptr, TRUE, FALSE, nullptr)', SRC)
        first = SRC.index('const auto skeletonPending = [&]')
        last = SRC.index('const bool depthPreview =', first)
        end = SRC.index('sensorRunning.store(false);', last)
        production = SRC[last:end]
        self.assertIn('radarDue && !skeletonPending()', production)
        self.assertIn('depthPreview && allowAuxiliary(true)', production)
        self.assertIn('allowAuxiliary(false) && hColorStream', production)
        self.assertIn('if (allowAuxiliary(true))', production)
        self.assertNotIn('AllowAuxiliary(bodyNow', production)
        self.assertIn('depthFrames.Observe(', production)
        self.assertIn('INuiFrameTexture* pTex = freshDepth ? imgFrame.pFrameTexture : nullptr;', production)
        self.assertIn('colorFrames.Observe(', production)
        self.assertIn('if (auto* tex = freshColor ? imgFrame.pFrameTexture : nullptr)', production)
        self.assertIn('SafeReleaseImageFrame(sensor, hDepthStream, &imgFrame);', production)
        self.assertIn('SafeReleaseImageFrame(sensor, hColorStream, &imgFrame);', production)
        fixture = r'''
#include <cassert>
#include <cstdint>
#include "kinect_frame_budget.h"
constexpr int WAIT_OBJECT_0=0, WAIT_TIMEOUT=258, WAIT_FAILED=-1;
int g_hKinectSkelEvent=1, signal=WAIT_TIMEOUT;
uint64_t timeMs=0;
int WaitForSingleObject(int event, int timeout){ assert(event==1&&timeout==0); return signal; }
uint64_t GetTickCount64(){ return timeMs; }
int main(){
 vrfusion::KinectFrameBudget frameBudget;
 frameBudget.ObserveSkeletonWorkMs(100,15);
 frameBudget.ObserveSkeletonWorkMs(133,15);
 frameBudget.ObserveSkeletonWorkMs(166,15);
''' + SRC[first:last] + r'''
 timeMs=170; assert(allowAuxiliary(false));
 timeMs=190; signal=WAIT_OBJECT_0; assert(skeletonPending());
 assert(!allowAuxiliary(true)); assert(skeletonPending());
 timeMs=200; signal=WAIT_TIMEOUT; assert(allowAuxiliary(true));
 timeMs=265; assert(!allowAuxiliary(false));
 timeMs=266; assert(allowAuxiliary(false));
 // Signal arrives between acquisition and conversion. No spacing consumed.
 signal=WAIT_OBJECT_0; assert(!allowAuxiliary(true));
 signal=WAIT_TIMEOUT; assert(allowAuxiliary(true));
 timeMs=332; signal=WAIT_FAILED; assert(!skeletonPending()); assert(allowAuxiliary(true));
 timeMs=398; g_hKinectSkelEvent=0; signal=WAIT_OBJECT_0;
 assert(!skeletonPending()); assert(allowAuxiliary(true));
}
'''
        run_fixture(fixture)

    def test_real_skeleton_admission_does_not_renew_duplicate_or_late_source(self):
        start = SRC.index('const bool skeletonRead=SafeGetSkeletonFrame(sensor, 100, &frame);')
        body = SRC.index('skeletonDiag.Acquisition(vrfusion::KinectAcquisition::Frame,skeletonSampleMs);', start)
        admission = SRC[start:body]
        # Execute the actual admission callsite, not a second implementation of
        # the two-clock fence. The return represents entering the body that
        # updates tracking state, floor and all ordinary poses.
        fixture = r'''
#include <cassert>
#include <cstdint>
#include "latency_alignment.h"
struct Frame { struct { int64_t QuadPart=0; } liTimeStamp; };
int sensor=1;
bool readable=true;
int64_t sdk=0;
uint64_t receipt=0;
bool SafeGetSkeletonFrame(int device,int timeout,Frame* frame){
 assert(device==1&&timeout==100); frame->liTimeStamp.QuadPart=sdk;return readable;
}
uint64_t GetTickCount64(){return receipt;}
int main(){
 vrfusion::KinectAlignmentFrameFence alignmentFrames;
 auto measured=[&](){
  Frame frame{};
''' + admission + r'''
   return skeletonSampleMs;
  }
  return uint64_t{0};
 };
 auto sample=[&](bool ok,int64_t source,uint64_t local){readable=ok;sdk=source;receipt=local;return measured();};
 assert(sample(true,100,1000)==1000);
 // Repeated/reordered source samples cannot refresh tracking, even when
 // later SDK reads return success and the host receipt is strictly newer.
 assert(sample(true,100,1033)==0);
 assert(sample(true,99,1066)==0);
 assert(sample(false,99999,1100)==0); // failed read must not advance fence
 assert(sample(true,101,1101)==1101);
 assert(sample(true,102,1101)==0); // distinct SDK frame, same host receipt
 assert(sample(true,103,1099)==0); // regressed host clock
 assert(sample(true,103,1102)==0); // rejected SDK stamp must not resurrect
 assert(sample(true,104,1103)==1103);
 assert(sample(true,-1,1130)==0);
 assert(sample(true,0,1131)==0);
 assert(sample(true,105,1132)==1132);
}
'''
        run_fixture(fixture)



if __name__ == '__main__':
    unittest.main()
