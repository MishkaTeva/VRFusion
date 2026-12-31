"""CPU replay of the native consumer's real release and cleanup branches."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SRC = (ROOT / 'tools/native_nvenc/consumer.cpp').read_text(encoding='utf-8')


def section(start, end):
    begin = SRC.index(start)
    return SRC[begin:SRC.index(end, begin)]


PREAMBLE = r'''
#include <cassert>
#include <iostream>
#include <stdexcept>
#include "native_device_loss.h"
using HRESULT = uint32_t;
constexpr HRESULT S_OK = 0;
constexpr int NV_ENC_SUCCESS = 0, NV_ENC_EVENT_PARAMS_VER = 1;
struct NV_ENC_EVENT_PARAMS { int version; int completionEvent; };
namespace vrfusion_native {
enum class NativePowerObservation { Stable, Lost };
NativePowerObservation CheckNativePowerFence(bool stable) {
 return stable ? NativePowerObservation::Stable : NativePowerObservation::Lost;
}
}
struct Device {
 HRESULT reason=S_OK,lateReason=S_OK; unsigned queries=0,after=0;
 HRESULT GetDeviceRemovedReason(){++queries;return after&&queries>=after?lateReason:reason;}
};
struct Key { unsigned returned=0; HRESULT ReleaseSync(int){++returned;return S_OK;} };
struct SlotIn { bool held=true,inFlight=false; void* mapped=nullptr; int reg=1; Key* key=nullptr; };
struct Api {
 unsigned unlock=0,unmap=0,unregisterEvent=0,destroyBitstream=0,unregisterResource=0,destroy=0;
 int nvEncUnlockBitstream(int,int){++unlock;return 0;}
 int nvEncUnmapInputResource(int,void*){++unmap;return 0;}
 int nvEncUnregisterAsyncEvent(int,NV_ENC_EVENT_PARAMS*){++unregisterEvent;return 0;}
 int nvEncDestroyBitstreamBuffer(int,int){++destroyBitstream;return 0;}
 int nvEncUnregisterResource(int,int){++unregisterResource;return 0;}
 int nvEncDestroyEncoder(int){++destroy;return 0;}
};
void hrFailure(HRESULT,const char*){throw std::runtime_error("release failed");}
struct Consumer {
 Device owned; Device* device=&owned; Key key; SlotIn slots[1]={{true,false,nullptr,1,&key}};
 bool abandoned=false,locked=true,powerFence=true,eventRegistered=true,eosRegistered=true;
 int enc=1,bitstream=1,event=1,eos=2; Api api;
 void checkPowerFence(){}
'''

REPLAY = r'''
};
int main(){
 for(uint32_t reason:{0x887A0005u,0x887A0006u,0x887A0007u}){
  Consumer release;release.owned.reason=reason;
  try{release.release(release.slots[0]);return 1;}
  catch(const vrfusion_native::NativeDeviceLossError&){}
  assert(release.abandoned&&release.slots[0].held&&release.key.returned==0);
  Consumer cleanup;cleanup.owned.reason=reason;cleanup.slots[0].mapped=&cleanup;
  cleanup.cleanup();
  assert(cleanup.abandoned&&cleanup.slots[0].held&&cleanup.key.returned==0);
  assert(cleanup.api.unlock==0&&cleanup.api.unmap==0&&cleanup.api.unregisterEvent==0);
  assert(cleanup.api.destroyBitstream==0&&cleanup.api.unregisterResource==0&&cleanup.api.destroy==1);
 }
 for(uint32_t reason:{0u,0x80004005u,0x102u}){
  Consumer c;c.owned.reason=reason;c.release(c.slots[0]);assert(!c.abandoned&&c.key.returned==1);
  Consumer cleanup;cleanup.owned.reason=reason;cleanup.slots[0].mapped=&cleanup;cleanup.cleanup();
  assert(!cleanup.abandoned&&cleanup.key.returned==1&&cleanup.api.unlock==1&&cleanup.api.unmap==1);
  assert(cleanup.api.unregisterEvent==2&&cleanup.api.unregisterResource==1&&cleanup.api.destroy==1);
 }
 Consumer inflight;inflight.slots[0].inFlight=true;inflight.cleanup();
 assert(inflight.abandoned&&inflight.key.returned==0&&inflight.api.destroy==1);
 Consumer late;late.owned.lateReason=0x887A0007u;late.owned.after=3;late.slots[0].mapped=&late;late.cleanup();
 assert(late.abandoned&&late.key.returned==0&&late.api.unlock==1&&late.api.unmap==1);
 assert(late.api.unregisterEvent==0&&late.api.unregisterResource==0&&late.api.destroy==1);
}
'''


class NativeCleanupReplay(unittest.TestCase):
    def test_removed_device_never_returns_or_unmaps_slot(self):
        # Compile production code, not a separate implementation of the policy.
        helper = section(' bool observeOwnedDeviceLoss()', ' void guard(') if ' bool observeOwnedDeviceLoss()' in SRC else ''
        release = section(' void release(SlotIn& sl)', ' int latest()')
        destructor = section(' ~Consumer(){', 'int wmain(')
        cleanup = destructor[destructor.index('  if(enc){'):destructor.index('  if(event)CloseHandle(event);')]
        fixture = PREAMBLE + helper + release + '\n void cleanup(){\n' + cleanup + '\n }\n' + REPLAY
        with tempfile.TemporaryDirectory(prefix='vrfusion-native-cleanup-') as tmp:
            path = Path(tmp); cpp = path / 'replay.cpp'; exe = path / 'replay.exe'
            cpp.write_text(fixture, encoding='utf-8')
            compiler = os.environ.get('CXX', 'cl' if os.name == 'nt' else 'g++')
            include = ROOT / 'tools/native_nvenc'
            if Path(compiler).stem.lower() == 'cl':
                cmd = [compiler, '/nologo', '/std:c++17', '/EHsc', '/W4', '/WX', '/utf-8', f'/I{include}', f'/Fo{path / "replay.obj"}', f'/Fe{exe}', str(cpp)]
            else:
                cmd = [compiler, '-std=c++17', '-Wall', '-Wextra', '-Werror', '-pedantic', '-I', str(include), str(cpp), '-o', str(exe)]
            subprocess.run(cmd, check=True, cwd=path, timeout=60)
            subprocess.run([str(exe)], check=True, cwd=path, timeout=15)


if __name__ == '__main__':
    unittest.main()
