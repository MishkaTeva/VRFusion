"""CPU replay of the actual Kinect auxiliary admission lambda, no SDK/device."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SRC = (ROOT / 'driver_vrfusion/src/driver_vrfusion.cpp').read_text(encoding='utf-8')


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


if __name__ == '__main__':
    unittest.main()
