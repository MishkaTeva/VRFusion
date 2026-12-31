"""Actual native IMU authority/parser + real launcher UDP, synthetic locally.
No driver DLL, Kinect, SteamVR, ADB, or external network."""
from pathlib import Path
import queue
import shutil
import subprocess
import tempfile
import threading
import unittest
from test_phone_tracking_lease import PREAMBLE, PWSH

ROOT=Path(__file__).resolve().parents[1]
CXX=shutil.which("cl") or shutil.which("g++")

@unittest.skipUnless(PWSH and CXX,"PowerShell or C++17 compiler unavailable")
class ImuSessionLoopback(unittest.TestCase):
    def test_native_lease_and_launcher_over_udp(self):
        with tempfile.TemporaryDirectory(prefix="vrfusion-i4-imu-") as temp:
            temp=Path(temp)
            windows=Path(CXX).name.lower().startswith("cl")
            exe=temp/("imu-peer.exe" if windows else "imu-peer")
            src=ROOT/"tests/imu_session_loopback.cpp"
            cmd=([CXX,"/nologo","/W4","/WX","/EHsc","/std:c++17",f"/Fo:{temp/'peer.obj'}",f"/Fe:{exe}",str(src),"/link","ws2_32.lib"] if windows else
                 [CXX,"-std=c++17","-Wall","-Wextra","-Werror","-pedantic",str(src),"-o",str(exe)])
            built=subprocess.run(cmd,capture_output=True,text=True,timeout=60)
            self.assertEqual(built.returncode,0,built.stdout+built.stderr)
            for scenario,n in (("owned",2),("expired",1),("exclusive",2)):
                with self.subTest(scenario=scenario):
                    peer=subprocess.Popen([str(exe),scenario],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
                    try:
                        port_line=queue.Queue(maxsize=1)
                        reader=threading.Thread(target=lambda:port_line.put(peer.stdout.readline()),daemon=True)
                        reader.start()
                        line=port_line.get(timeout=10).strip()
                        self.assertRegex(line,r"^PORT [1-9][0-9]{0,4}$")
                        port=int(line.split()[1]);self.assertLessEqual(port,65535)
                        ps=temp/"fixture.ps1"
                        ps.write_text(PREAMBLE+r"""
$imuDriverPort=$Port;$phoneTrackingLease=$null;$script:uiDiagnosticCode=0
$lease=New-ImuSession '192.0.2.6' -Exclusive:EXPECT_EXCLUSIVE;$lease.Nonce='0123456789abcdef0123456789abcdef'
Bind-ImuSession $lease
Equal $lease.Bound $true 'native exact bind'
if(EXPECT_EXCLUSIVE){
    $intruder=Invoke-ImuSessionCommand 'BIND_IMU_SESSION 192.0.2.7 fedcba9876543210fedcba9876543210' 'OK:IMU_SESSION_BOUND'
    Equal $intruder.Ok $false 'live exclusive cannot be overwritten'
    Equal $intruder.Reply 'ERROR:imu-session-mismatch' 'exclusive refusal'
}
if(!EXPECT_EXPIRED){
    $wrong=Invoke-ImuSessionCommand 'RENEW_IMU_SESSION fedcba9876543210fedcba9876543210' 'OK:IMU_SESSION_RENEWED'
    Equal $wrong.Ok $false 'native foreign nonce refused'
    Equal $wrong.Reply 'ERROR:imu-session-mismatch' 'exact native refusal'
}
$lease.Clock=@{ElapsedMilliseconds=1000L};$lease.LastAck=0L
$failed=$false
try {Update-ImuSession $lease} catch [System.OperationCanceledException] {$failed=$true}
Equal $failed EXPECT_FAILED 'native renewal verdict'
Equal $lease.LastAck EXPECT_ACK 'renewal authority'
Stop-ImuSession $lease
""".replace("EXPECT_EXCLUSIVE","$true" if scenario=="exclusive" else "$false")
   .replace("EXPECT_EXPIRED","$true" if scenario=="expired" else "$false")
   .replace("EXPECT_FAILED","$true" if scenario=="expired" else "$false")
   .replace("EXPECT_ACK","0L" if scenario=="expired" else "1000L"),encoding="utf-8-sig")
                        run=subprocess.run([PWSH,"-NoProfile","-NonInteractive","-File",str(ps),
                            str(ROOT/"Start_VR_Session.ps1"),str(port)],capture_output=True,text=True,timeout=15)
                        self.assertEqual(run.returncode,0,run.stdout+run.stderr)
                        stdout,stderr=peer.communicate(timeout=10)
                        self.assertEqual(peer.returncode,0,(stdout,stderr))
                        self.assertEqual(stdout.strip(),f"RESULT bind={2 if scenario=='exclusive' else 1} renew={n} stop=1 resets=2 bound=false")
                    finally:
                        if peer.poll() is None:peer.kill()
                        peer.communicate(timeout=5)

if __name__=="__main__":
    unittest.main()
