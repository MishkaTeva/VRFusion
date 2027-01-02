"""Passive UI selection on Windows/Linux and mock session lifecycle on Linux.

Run: python tests/test_session_launcher.py (set PWSH if not on PATH).
The UI selector tests never open an executable or touch hardware.
"""
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import zlib


PWSH = os.environ.get("PWSH") or shutil.which("pwsh") or shutil.which("powershell")
LAUNCHER = Path(__file__).resolve().parents[1] / "Start_VR_Session.ps1"
MARKER = LAUNCHER.with_name("Video_Frame_Marker.cs")
POWER_FENCE = LAUNCHER.with_name("Session_Power_Fence.cs")
DIAG_NONCE = "0123456789abcdef0123456789abcdef"
DIAG_ENV = "VRFUSION_UI_DIAG_NONCE"


def assert_diagnostic(test, output, code=None):
    records = [line for line in output.splitlines() if line.startswith("VRFUSION_DIAG_V1")]
    expected = [] if code is None else [f"VRFUSION_DIAG_V1 {DIAG_NONCE} START {code}"]
    test.assertEqual(records, expected, output)
    test.assertEqual(output.count(DIAG_NONCE), 0 if code is None else 1)
FAKE_ENCODER = r"""
import os, pathlib, sys, time
directory = pathlib.Path(__file__).parent
(directory / "encoder-args").write_text("\n".join(sys.argv[1:]))
with (directory / "encoder.log").open("a") as log:
    log.write(f"{os.getpid()} {sys.argv[-1]}\n")
if (directory / "retry").exists():
    (directory / "retry").unlink()
    print("mock encoder failure", file=sys.stderr, flush=True)
    sys.exit(7)
print("fps=95.7", flush=True)
while True:
    time.sleep(1)
"""
FAKE_ADB = r"""
import os, pathlib, sys, time
directory = pathlib.Path(__file__).parent.parent
mode = (directory / "mode").read_text()
if "VRFUSION_UI_DIAG_NONCE" in os.environ:
    (directory / "diagnostic-env-leaked").touch()
args = sys.argv[1:]
with (directory / "adb.log").open("a") as log:
    log.write(" ".join(args) + "\n")
if args == ["devices"]:
    if mode == "usb-slow":
        time.sleep(2)
    print("List of devices attached")
    if mode.startswith("usb"):
        print("PHONE_USB\tdevice")
        if mode == "usb-multiple":
            print("PHONE_OTHER\tdevice")
        if mode in ("usb-multiple", "usb-filtered"):
            print("emulator-5554\tdevice")
            print("192.0.2.33:38587\tdevice")
    else:
        print("192.168.31.124:5555\tdevice")
        if (directory / "connected").exists():
            print("192.0.2.33:38587\tdevice")
elif args == ["mdns", "services"]:
    print("adb-other _adb-tls-connect._tcp. 192.0.2.88:39111")
    print("adb-wanted _adb-tls-connect._tcp. 192.0.2.33:38587")
elif args == ["connect", "192.0.2.33:38587"]:
    (directory / "connected").touch()
elif "ip -4 addr show wlan0" in args:
    wifi = directory / "adb-wifi"
    print(wifi.read_text() if wifi.exists() else " inet 192.0.2.33/24")
elif args == ["forward", "--list"]:
    state = directory / "adb-forwards"
    if state.exists():
        print(state.read_text(), end="")
elif len(args) == 6 and args[0] == "-s" and args[2:4] == ["forward", "--no-rebind"]:
    if mode == "usb-forward-conflict" and args[4] == "tcp:9552":
        sys.exit(1)
    with (directory / "adb-forwards").open("a") as state:
        state.write(f"{args[1]} {args[4]} {args[5]}\n")
elif len(args) == 5 and args[0] == "-s" and args[2:4] == ["forward", "--remove"]:
    state = directory / "adb-forwards"
    rows = state.read_text().splitlines() if state.exists() else []
    state.write_text("".join(row+"\n" for row in rows if row.split()[:2] != [args[1], args[4]]))
"""
WRAPPER = """
param([string]$Path, [string]$Phone)
function global:Get-Process {
    param([string[]]$Name)
    if ($Name -contains 'vrcompositor') { 'FakeSteamVR' }
}
if ($Phone) { & $Path -PhoneAddress $Phone -PcAddress '192.0.2.99' }
else { & $Path -PcAddress '192.0.2.99' }
exit $LASTEXITCODE
"""



class FakeImuDriver:
    """Isolated loopback driver command peer; never uses actual UDP9555."""
    def __init__(self):
        self.socket=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
        self.socket.bind(("127.0.0.1",0))
        self.socket.settimeout(.1)
        self.port=self.socket.getsockname()[1]
        self.requests=[]
        self.bound=None
        self.bind_mode="ok"
        self.renew_mode="ok"
        self.display_supported=False
        self.camera_available=True
        self.camera_mode=0
        self.camera_ready=False
        self.shift=0
        self.done=threading.Event()
        self.thread=threading.Thread(target=self.serve,daemon=True)
        self.thread.start()

    def serve(self):
        import re
        while not self.done.is_set():
            try: data,peer=self.socket.recvfrom(1024)
            except socket.timeout: continue
            except OSError: break
            command=data.decode("ascii")
            self.requests.append(command)
            parts=command.split()
            response=None
            if len(parts)==3 and parts[0]=="BIND_IMU_SESSION" and re.fullmatch("[0-9a-f]{32}",parts[2]):
                self.bound=(parts[1],parts[2])
                self.shift=0
                self.camera_mode=0
                self.camera_ready=False
                if self.bind_mode=="ok": response="OK:IMU_SESSION_BOUND"
                elif self.bind_mode=="bad": response="OK:IMU_SESSION_BOUND unexpected"
            elif len(parts)==2 and parts[0]=="RENEW_IMU_SESSION":
                if self.bound is None or self.bound[1]!=parts[1]: response="ERROR:imu-session-mismatch"
                elif self.renew_mode=="ok": response="OK:IMU_SESSION_RENEWED"
                elif self.renew_mode=="bad": response="ERROR:imu-session-mismatch"
            elif len(parts)==2 and parts[0]=="UNBIND_IMU_SESSION":
                if self.bound and self.bound[1]==parts[1]:
                    self.bound=None
                    response="OK:IMU_SESSION_UNBOUND"
                else: response="ERROR:imu-session-mismatch"
            elif self.bound and self.display_supported and len(parts)==2 and parts[0]=="SET_IPD_SHIFT":
                self.shift=max(-100,min(100,int(parts[1])))
                response=f"OK:IPD_SHIFT={self.shift}"
            elif self.bound and self.display_supported and len(parts)==2 and parts[0]=="SET_CAM_MODE":
                value=max(0,min(4,int(parts[1])))
                if value and not self.camera_available:
                    response="ERROR:camera-unavailable"
                else:
                    self.camera_mode=value
                    self.camera_ready=bool(value and self.camera_available)
                    response=f"OK:CAM_MODE={self.camera_mode}"
            elif self.bound and self.display_supported and command=="GET_DISPLAY_CONTROLS":
                response=f"DISPLAY_CONTROLS:SHIFT={self.shift};CAM_MODE={self.camera_mode};CAM_READY={int(self.camera_ready)}"
            else: response="ERROR:invalid-imu-session"
            if response:
                try: self.socket.sendto(response.encode("ascii"),peer)
                except OSError: pass

    def close(self):
        self.done.set()
        self.socket.close()
        self.thread.join(timeout=1)


class FakeDisplayPeer:
    """Loopback-only GET_STAT peer for a fake ADB forwarded port.

    The test rewrites its temporary launcher port, never the real phone port.
    A None reply deliberately holds the connection until timeout/Stop.
    """
    def __init__(self):
        self.listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen(4)
        self.listener.settimeout(0.1)
        self.port = self.listener.getsockname()[1]
        self.reply = b"STAT:YAW=0\n"
        self.requests = []
        self.codec_commands = []
        self.pc_lease_commands = []
        self.pc_lease_supported = True
        self.pc_manual = False
        self.pc_token = None
        self.pc_renew_ack_limit = None
        self.pc_renew_acks = 0
        self.pc_renew_replies = []  # exact synthetic transition replies, before normal policy
        self.video_idle_supported = False
        self.video_idle_replies = []
        self.video_idle_default = b"IDLE"
        self.video_idle_commands = []
        self.codec_intent_supported = True
        self.codec_intent_requested = False
        self.codec_intent_accept = True
        self.dovi_history_path = None
        self.append_dimensions = True
        self.dimensions = b";DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=2400"
        self.dovi_requested = False
        self.dovi_level = 0
        self.dovi_baseline = 0
        self.dovi_ack = True
        self.dovi_wrong_level = False
        self.dovi_activate = True
        self.done = threading.Event()
        self.thread = threading.Thread(target=self.serve, daemon=True)
        self.thread.start()

    def serve(self):
        while not self.done.is_set():
            try:
                client, _ = self.listener.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            with client:
                client.settimeout(0.1)
                request = b""
                while not self.done.is_set() and len(request) < 128 and b"\n" not in request:
                    try:
                        chunk = client.recv(128)
                    except (socket.timeout, OSError):
                        break
                    if not chunk:
                        break
                    request += chunk
                if request.startswith(b"PC_VIDEO_IDLE "):
                    command, sep, token = request.rstrip(b"\r\n").partition(b" ")
                    self.video_idle_commands.append((command,token))
                    if self.video_idle_supported:
                        state = b"DENIED" if self.pc_manual or token!=self.pc_token else (self.video_idle_replies.pop(0) if self.video_idle_replies else self.video_idle_default)
                        try:client.sendall(b"PC_VIDEO_IDLE:"+state+b"\n")
                        except OSError:pass
                        continue
                if request.startswith((b"PC_RENEW ", b"PC_STOP ")):
                    import re
                    command, sep, token = request.rstrip(b"\r\n").partition(b" ")
                    self.pc_lease_commands.append((command, token))
                    if command == b"PC_RENEW" and self.pc_renew_replies:
                        try: client.sendall(self.pc_renew_replies.pop(0))
                        except OSError: pass
                        continue
                    if self.pc_lease_supported:
                        if not sep or re.fullmatch(b"[0-9a-f]{32}", token) is None:
                            state = b"INVALID"
                        elif self.pc_manual:
                            state = b"MANUAL"
                        elif command == b"PC_RENEW":
                            # Simulate ADB-started modern service acquiring its
                            # launcher token, without launching a real APK.
                            if self.pc_token is None:
                                self.pc_token = token
                            if self.pc_renew_ack_limit is not None and self.pc_renew_acks >= self.pc_renew_ack_limit:
                                continue  # Clean EOF, no new acknowledgement.
                            self.pc_renew_acks += 1
                            state = b"OWNED" if self.pc_token == token else b"STALE"
                        elif self.pc_token == token:
                            self.pc_token = None
                            state = b"STOPPED"
                        else:
                            state = b"STALE"
                        try: client.sendall(b"PC_SESSION:" + state + b"\n")
                        except OSError: pass
                        continue
                    # An older APK answers an unknown command with STAT;
                    # it never executes an unconditional stop.
                elif request == b"GET_STAT\n":
                    self.requests.append(request)
                elif request in (b"CODEC H264\n", b"CODEC HEVC\n", b"CODEC HEVC_HDR10PLUS\n"):
                    self.codec_commands.append(request)
                    if self.codec_intent_supported and self.codec_intent_accept:
                        self.codec_intent_requested = request == b"CODEC HEVC_HDR10PLUS\n"
                elif request.startswith(b"CODEC DOVI_P81 "):
                    self.codec_commands.append(request)
                    self.codec_intent_requested = False
                    if self.dovi_history_path is not None and self.dovi_ack:
                        self.dovi_requested = True
                        record=bytes.fromhex(request.decode().split()[3])
                        self.dovi_level=((record[2]&1)<<5)|(record[3]>>3)
                        self.dovi_baseline=len(self.dovi_history_path.read_text().splitlines()) if self.dovi_history_path.exists() else 0
                else:
                    continue
                response = self.reply
                if response is not None and self.append_dimensions and response.startswith(b"STAT:"):
                    response=response.rstrip(b"\r\n")+self.dimensions+b"\n"
                if response is not None and self.pc_lease_supported and response.startswith(b"STAT:"):
                    response=response.rstrip(b"\r\n")+b";PC_SESSION_V1=1\n"
                if response is not None and self.video_idle_supported and response.startswith(b"STAT:"):
                    response=response.rstrip(b"\r\n")+b";VIDEO_IDLE_V1=1\n"
                if response is not None and self.codec_intent_supported and response.startswith(b"STAT:"):
                    response = response.rstrip(b"\r\n") + b";HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=" + (b"1" if self.codec_intent_requested else b"0") + b"\n"
                if response is not None and self.dovi_history_path is not None and response.startswith(b"STAT:"):
                    count=len(self.dovi_history_path.read_text().splitlines()) if self.dovi_history_path.exists() else 0
                    active=self.dovi_activate and count>self.dovi_baseline and self.dovi_requested
                    response=response.rstrip(b"\r\n")+b";DOVI_P81_AU=1;DOVI_P81_REQUESTED="+(b"1" if self.dovi_requested else b"0")
                    if self.dovi_requested:
                        response+=b";DOVI_P81_LEVEL="+str(self.dovi_level+(1 if self.dovi_wrong_level else 0)).encode()
                    response+=b";DOVI_P81_ACTIVE="+(b"1" if active else b"0")+b"\n"
                if response is not None:
                    try:
                        # Two writes also exercise partial line handling.
                        client.sendall(response[:4])
                        client.sendall(response[4:])
                    except OSError:
                        pass
                else:
                    while not self.done.is_set():
                        try:
                            if not client.recv(1):
                                break
                        except socket.timeout:
                            continue
                        except OSError:
                            break

    def close(self):
        self.done.set()
        self.listener.close()
        self.thread.join(timeout=2)

    def set_rate(self, value):
        self.reply = f"STAT:YAW=0;DISPLAY_HZ={value}\n".encode("ascii")


@unittest.skipUnless(PWSH, "requires PowerShell")
@unittest.skipUnless(PWSH, "PowerShell unavailable")
class NativeStageChannel(unittest.TestCase):
    def test_partial_epoch_abort_disarms_audio_without_native_retry(self):
        # Exercise only the native exit decisions, with no launcher or audio process.
        code = r"""
$ErrorActionPreference='Stop'
$errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_TEST_LAUNCHER,[ref]$null,[ref]$errors)
if($errors.Count){throw 'launcher parse failed'}
foreach($name in 'Test-TransientNativeNetworkError','Get-NativeRetryDelayMs'){
    $fn=$ast.Find({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    . ([scriptblock]::Create($fn.Extent.Text))
}
$start=$ast.Find({param($n) $n -is [System.Management.Automation.Language.AssignmentStatementAst] -and
    $n.Left.Extent.Text -eq '$transientNativeNetwork'},$true)
$end=$start.Parent.Statements[-1]
if($end.Left.Extent.Text -ne '$nativeFailed'){throw 'unexpected fallback block'}
$exitPolicy=[scriptblock]::Create($ast.Extent.Text.Substring($start.Extent.StartOffset,
    $end.Extent.EndOffset-$start.Extent.StartOffset))
function Clear-CaptureClockUiReport($bridge){$events.Add('clear')}
function Stop-PcAudioBridge($bridge){
    if($bridge -ne 'owned' -or $audioRequested -or $phoneTrackingLease.AudioRequested){throw 'invalid audio stop'}
    $events.Add('stop')
}
function Write-Warning($text){
    if($text -like 'Native GPU *'){$events.Add('fallback')}
}
function CheckExit($nativeExitError,$disarm,$retry,$requested=$true){
    $events=[Collections.Generic.List[string]]::new()
    $audioCleanupRequested=$audioRequested=$requested
    $phoneTrackingLease=@{AudioRequested=$requested}
    $pcAudio=if($requested){'owned'}
    $colorMode='h264';$ffmpegProcess=@{ExitCode=1}
    $nativeFailed=$false;$nativeNetworkRetryCount=0
    . $exitPolicy
    $expected=if($disarm){'clear,stop,fallback'}else{'fallback'}
    $live=$requested -and !$disarm
    if(($events -join ',') -ne $expected -or $audioRequested -ne $live -or
       $phoneTrackingLease.AudioRequested -ne $live -or [bool]$pcAudio -ne $live -or
       $audioCleanupRequested -ne $requested){throw "audio policy failed: $nativeExitError"}
    if(!$nativeFailed -or $fallbackName -ne 'FFmpeg' -or [bool]$nativeRetryClock -ne $retry -or
       $nativeNetworkRetryCount -ne [int]$retry -or $nativeRetryDelayMs -ne (15000*[int]$retry)){
        throw "retry policy failed: $nativeExitError"
    }
}
$reason='epoch changed mid-TCP access unit; restart transport'
$abort="GPU_NATIVE_FAILED: $reason"
CheckExit $abort $true $false
CheckExit $abort $false $false $false
foreach($other in @($reason,"$abort extra",$abort.ToLowerInvariant(),"GPU_QA_FAILED: $reason",
                    'GPU_NATIVE_FAILED: producer generation/epoch/status/heartbeat changed','GPU_NATIVE_FAILED: invalid codec AU')){
    CheckExit $other $false $false
}
CheckExit 'GPU_NATIVE_FAILED: TCP send failed/timeout stage=send WSA=10060' $true $true
CheckExit 'connect SO_ERROR' $true $true
Write-Output 'PASS'
"""
        result = subprocess.run([PWSH, "-NoProfile", "-NonInteractive", "-Command", code],
                                env=dict(os.environ, VRF_TEST_LAUNCHER=str(LAUNCHER)),
                                capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("PASS", result.stdout)

    def test_exact_native_adapter_failure_requires_complete_stderr_pair_and_exit(self):
        code = r"""
$ErrorActionPreference='Stop'
$tokens=$null;$errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_TEST_LAUNCHER,[ref]$tokens,[ref]$errors)
if($errors.Count){throw 'launcher parse failed'}
foreach($name in 'New-NativeAdapterEvidence','Read-NativeAdapterEvidence','Get-NativeAdapterEvidence'){
    $node=$ast.Find({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    if(!$node){throw 'function missing'}
    . ([scriptblock]::Create($node.Extent.Text))
}
$m='GPU_NATIVE_ADAPTER_V1 200 END_ADAPTER'
$r='GPU_NATIVE_FAILED: matching NVIDIA adapter unavailable [200:NO_NVIDIA_ADAPTER]'
$other='GPU_NATIVE_FAILED: matching NVIDIA adapter unavailable [201:ADAPTER_LUID_MISMATCH]'
function Expect($lines,$exited,$exitCode,$active,$expected){
    $e=New-NativeAdapterEvidence
    foreach($line in $lines){Read-NativeAdapterEvidence $e $line}
    if((Get-NativeAdapterEvidence $e $exited $exitCode $active) -ne $expected){throw 'adapter evidence diverged'}
}
Expect @($m,$r) $true 1 $false 200
Expect @('GPU_NATIVE_ADAPTER_V1 201 END_ADAPTER',$other) $true 1 $false 201
Expect @($m) $true 1 $false 0
Expect @($r) $true 1 $false 0
Expect @($m,$r,$m) $true 1 $false 0
Expect @($m,$other) $true 1 $false 0
Expect @($m,$r,$other) $true 1 $false 0
Expect @('GPU_NATIVE_ADAPTER_V1 200 END_ADAPTE',$r) $true 1 $false 0
Expect @($m,$r) $false 1 $false 0
Expect @($m,$r) $true 0 $false 0
Expect @($m,$r) $true 1 $true 0
Write-Output 'PASS'
"""
        env = dict(os.environ, VRF_TEST_LAUNCHER=str(LAUNCHER))
        result = subprocess.run([PWSH, "-NoProfile", "-NonInteractive", "-Command", code],
                                env=env, capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("PASS", result.stdout)


    def test_device_loss_requires_complete_stderr_pair_and_failed_exit(self):
        code = r"""
$ErrorActionPreference='Stop'
$tokens=$null;$errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_TEST_LAUNCHER,[ref]$tokens,[ref]$errors)
if($errors.Count){throw 'launcher parse failed'}
foreach($name in 'New-NativeDeviceLossEvidence','Read-NativeDeviceLossEvidence','Get-NativeDeviceLossEvidence'){
    $node=$ast.Find({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    if(!$node){throw 'function missing'}
    . ([scriptblock]::Create($node.Extent.Text))
}
$m='GPU_NATIVE_DEVICE_LOSS_V1 202 END_DEVICE'
$r='GPU_NATIVE_FAILED: GPU device removed or reset [202:DEVICE_REMOVED]'
function Expect($lines,$exited,$exitCode,$expected){
    $e=New-NativeDeviceLossEvidence
    foreach($line in $lines){Read-NativeDeviceLossEvidence $e $line}
    if((Get-NativeDeviceLossEvidence $e $exited $exitCode) -ne $expected){throw 'device evidence diverged'}
}
Expect @($m,$r) $true 1 $true
Expect @($m) $true 1 $false
Expect @($r) $true 1 $false
Expect @($m,$r,$m) $true 1 $false
Expect @($m,$r,$r) $true 1 $false
Expect @($m,'GPU_NATIVE_FAILED: NVENC completion timeout') $true 1 $false
Expect @('GPU_NATIVE_DEVICE_LOSS_V1 202 END_DEVICE extra',$r) $true 1 $false
Expect @($m,$r) $false 1 $false
Expect @($m,$r) $true 0 $false
Write-Output 'PASS'
"""
        env = dict(os.environ, VRF_TEST_LAUNCHER=str(LAUNCHER))
        result = subprocess.run([PWSH, "-NoProfile", "-NonInteractive", "-Command", code],
                                env=env, capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("PASS", result.stdout)

    def test_power_fence_requires_exact_pair_and_failed_exit(self):
        code = r"""
$ErrorActionPreference='Stop'
$tokens=$null;$errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_TEST_LAUNCHER,[ref]$tokens,[ref]$errors)
if($errors.Count){throw 'launcher parse failed'}
foreach($name in 'New-NativePowerEvidence','Read-NativePowerEvidence','Get-NativePowerEvidence'){
    $node=$ast.Find({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    if(!$node){throw 'function missing'}
    . ([scriptblock]::Create($node.Extent.Text))
}
$m='GPU_NATIVE_POWER_FENCE_V1 SLEEP_BIAS END_POWER'
$mc='GPU_NATIVE_POWER_FENCE_V1 CLOCK_UNKNOWN END_POWER'
$r='GPU_NATIVE_FAILED: native Windows sleep bias increased'
$rc='GPU_NATIVE_FAILED: native Windows power-clock evidence unavailable or regressed'
function Expect($lines,$exited,$exitCode,$expected){
    $e=New-NativePowerEvidence
    foreach($line in $lines){Read-NativePowerEvidence $e $line}
    if((Get-NativePowerEvidence $e $exited $exitCode) -ne $expected){throw 'power evidence diverged'}
}
Expect @($m,$r) $true 1 'SLEEP_BIAS'
Expect @($mc,$rc) $true 1 'CLOCK_UNKNOWN'
Expect @($m,$rc) $true 1 ''
Expect @($mc,$r) $true 1 ''
Expect @($m) $true 1 ''
Expect @($r) $true 1 ''
Expect @($m,$r,$m) $true 1 ''
Expect @($m,$r,$r) $true 1 ''
Expect @($m,'GPU_NATIVE_FAILED: NVENC completion timeout') $true 1 ''
Expect @('GPU_NATIVE_POWER_FENCE_V1 SLEEP_BIAS END_POWER extra',$r) $true 1 ''
Expect @($m,$r) $false 1 ''
Expect @($m,$r) $true 0 ''
Write-Output 'PASS'
"""
        env = dict(os.environ, VRF_TEST_LAUNCHER=str(LAUNCHER))
        result = subprocess.run([PWSH, "-NoProfile", "-NonInteractive", "-Command", code],
                                env=env, capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("PASS", result.stdout)

    def test_managed_session_power_fence_synthetic_and_awake_clock(self):
        code = r"""
$ErrorActionPreference='Stop'
Add-Type -Path $env:VRF_TEST_POWER
function Expect($actual,$expected){if($actual.ToString() -cne $expected){throw "power fence: expected $expected got $actual"}}
$f=[VrfusionSessionPowerFence]::new()
Expect ($f.Observe(1000,900,1002,$true)) Stable
Expect ($f.Observe(2000,1900,2002,$true)) Stable
Expect ($f.Observe(3000,0,3200,$true)) Unavailable
Expect ($f.Observe(3001,2900,3002,$false)) Unavailable
Expect ($f.Observe(3001,2900,3002,$true)) Stable
Expect ($f.Observe(4000,3648,4002,$true)) Stable
Expect ($f.Observe(5000,4647,5002,$true)) SleepBiasIncreased
Expect ($f.Observe(6000,5900,6002,$true)) SleepBiasIncreased
$f=[VrfusionSessionPowerFence]::new()
Expect ($f.Observe(1000,990,1002,$true)) Stable
Expect ($f.Observe(1001,991,1002,$true)) ClockRegressed
$f=[VrfusionSessionPowerFence]::new()
Expect ($f.Observe(1000,990,1001,$true)) Stable
Expect ($f.Observe(1002,989,1003,$true)) ClockRegressed
$f=[VrfusionSessionPowerFence]::new()
Expect ($f.Observe(10,1000,11,$true)) Unavailable
Expect ($f.Observe(2000,1800,2001,$true)) Stable
Expect ($f.Observe(3000,2800,3001,$true)) Stable
if([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) {
    $f=[VrfusionSessionPowerFence]::new()
    Expect ($f.Check()) Stable
    Start-Sleep -Milliseconds 350
    Expect ($f.Check()) Stable
}
Write-Output 'PASS'
"""
        env=dict(os.environ,VRF_TEST_POWER=str(POWER_FENCE))
        result=subprocess.run([PWSH,"-NoProfile","-NonInteractive","-Command",code],
                              env=env,capture_output=True,text=True,timeout=30)
        self.assertEqual(result.returncode,0,result.stderr)
        self.assertIn("PASS",result.stdout)

    def test_exact_native_stdout_parser(self):
        # Extract only the two actual function definitions, never source/execute launcher.
        code = r"""
$ErrorActionPreference='Stop'
$tokens=$null;$errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_TEST_LAUNCHER,[ref]$tokens,[ref]$errors)
if($errors.Count){throw 'launcher parse failed'}
foreach($name in 'New-NativeStageOwner','Read-NativeStageLine'){
    $node=$ast.Find({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    if(!$node){throw 'function missing'}
    . ([scriptblock]::Create($node.Extent.Text))
}
$o=New-NativeStageOwner
function Expect($line,$expected){$actual=Read-NativeStageLine $o $line;if($actual -cne $expected){throw "unexpected record: $actual"}}
Expect 'GPU_NATIVE_STAGE_V1 ff 2 3 1 100 1 2 3 5' $null
Expect 'GPU_QA_ACTIVE generation=ff producer=1 epoch=2 codec=h264' $null
Expect 'GPU_NATIVE_ACTIVE generation=ff producer=1 epoch=2 codec=h264' 'VRFUSION_STAGE_OWNER_V1 ff 2'
Expect 'GPU_NATIVE_STAGE_V1 ff 2 3 1 100 1 2 3 5' 'VRFUSION_STAGE_V1 ff 2 3 1 100 1 2 3 5'
Expect 'GPU_NATIVE_RATE_V1 ff 2 1 1100 1000 2 250000 END_RATE' 'VRFUSION_STAGE_RATE_V1 ff 2 1 1100 1000 2 250000 END_RATE'
Expect 'GPU_NATIVE_RATE_V1 ff 2 1 1200 1000 2 250000 END_RATE' $null
Expect 'GPU_NATIVE_RATE_V1 ff 2 2 1200 899 2 250000 END_RATE' $null
Expect 'GPU_NATIVE_RATE_V1 ff 2 2 1200 1000 2 33554433 END_RATE' $null
Expect 'GPU_NATIVE_RATE_V1 ff 2 2 1200 1000 2 250000' $null
Expect 'GPU_NATIVE_RATE_V1 aa 2 2 1200 1000 2 250000 END_RATE' $null
Expect 'GPU_NATIVE_RATE_V1 ff 2 2 1200 1000 0 0 END_RATE' $null
Expect 'GPU_NATIVE_RATE_V1 ff 2 2 1200 1000 2 250000 END_RATE' 'VRFUSION_STAGE_RATE_V1 ff 2 2 1200 1000 2 250000 END_RATE'
Expect 'GPU_NATIVE_AGE_DROPS_V1 ff 2 1 100 0 2 END_DROPS' 'VRFUSION_STAGE_AGE_DROPS_V1 ff 2 1 100 0 2 END_DROPS'
Expect 'GPU_NATIVE_AGE_DROPS_V1 ff 2 1 101 0 3 END_DROPS' $null
Expect 'GPU_NATIVE_AGE_DROPS_V1 ff 2 2 101 0 1 END_DROPS' $null
Expect 'GPU_NATIVE_AGE_DROPS_V1 aa 2 2 101 0 3 END_DROPS' $null
Expect 'GPU_NATIVE_AGE_DROPS_V1 ff 2 2 101 0 3' $null
Expect 'GPU_NATIVE_AGE_DROPS_V1 ff 2 2 101 0 3 END_DROPS' 'VRFUSION_STAGE_AGE_DROPS_V1 ff 2 2 101 0 3 END_DROPS'
Expect 'GPU_NATIVE_STAGE_V1 ff 2 3 1 200 1 2 3 5' $null
Expect 'GPU_NATIVE_STAGE_V1 aa 2 4 1 100 1 2 3 5' $null
Expect 'GPU_NATIVE_STAGE_V1 ff 2 4 129 100 1 2 3 5' $null
Expect 'GPU_NATIVE_STAGE_V1 ff 2 4 1 100 1 2 6 5' $null
Expect 'GPU_NATIVE_STAGE_V1 ff 2 4 1 100 1 2 3 5 extra' $null
Expect 'GPU_NATIVE_EPOCH epoch=3 black=0' $null
Expect 'GPU_NATIVE_EPOCH epoch=3 black=1' 'VRFUSION_STAGE_EPOCH_V1 ff 3'
Expect 'GPU_NATIVE_RATE_V1 ff 3 3 2200 1000 2 250000 END_RATE' $null
Expect 'GPU_NATIVE_STAGE_V1 ff 3 4 1 100 1 2 3 5' $null
Expect 'GPU_NATIVE_AGE_DROPS_V1 ff 3 3 102 0 0 END_DROPS' $null
Expect 'GPU_NATIVE_EPOCH epoch=2 black=0' $null
Expect 'GPU_NATIVE_EPOCH epoch=4 black=0' 'VRFUSION_STAGE_EPOCH_V1 ff 4'
Expect 'GPU_NATIVE_STAGE_V1 ff 4 4 1 100 1 2 3 5' 'VRFUSION_STAGE_V1 ff 4 4 1 100 1 2 3 5'
Expect 'GPU_NATIVE_AGE_DROPS_V1 ff 4 3 102 0 0 END_DROPS' 'VRFUSION_STAGE_AGE_DROPS_V1 ff 4 3 102 0 0 END_DROPS'
Expect 'GPU_NATIVE_AGE_DROPS_V1 ff 2 4 103 1 1 END_DROPS' $null
Expect 'GPU_NATIVE_VRAM_V1 pressure=high usage_pm=950 shrink_pm=220 suggest_lower_scale=1 suppress_net_blame=1' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 1 100 high 950 220 1 1 END_VRAM' 'VRFUSION_VRAM_V2 ff 4 1 100 high 950 220 1 1 END_VRAM'
Expect 'GPU_NATIVE_VRAM_V2 ff 4 1 101 normal 100 0 0 0 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 2 100 normal 100 0 0 0 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 2 101 over_budget 1050 1001 1 1 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 2 101 over_budget 1050 1000 1 1 END_VRAM' 'VRFUSION_VRAM_V2 ff 4 2 101 over_budget 1050 1000 1 1 END_VRAM'
Expect 'GPU_NATIVE_VRAM_V2 aa 4 3 102 high 950 220 1 1 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 2 3 102 high 950 220 1 1 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 3 102 bogus 950 220 1 1 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 3 102 high 4294967296 0 1 1 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 18446744073709551616 102 high 950 0 1 1 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 3 102 normal 100 0 0 0' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 3 102 normal 100 0 0 0 END_VRA' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 3 102 normal 100 0 0 0 END_VRAM extra' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 3 102 high 100 0 0 1 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 4 3 102 unknown 100 0 0 0 END_VRAM' $null
Expect 'GPU_NATIVE_EPOCH epoch=5 black=1' 'VRFUSION_STAGE_EPOCH_V1 ff 5'
Expect 'GPU_NATIVE_VRAM_V2 ff 4 3 102 normal 100 0 0 0 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 5 2 102 normal 100 0 0 0 END_VRAM' $null
Expect 'GPU_NATIVE_VRAM_V2 ff 5 3 102 normal 100 0 0 0 END_VRAM' 'VRFUSION_VRAM_V2 ff 5 3 102 normal 100 0 0 0 END_VRAM'
$o=New-NativeStageOwner
Expect 'GPU_NATIVE_VRAM_V2 ff 5 4 103 normal 100 0 0 0 END_VRAM' $null
Expect 'GPU_NATIVE_STAGE_V1 ff 4 5 1 100 1 2 3 5' $null
Write-Output 'PASS'
"""
        env = dict(os.environ, VRF_TEST_LAUNCHER=str(LAUNCHER))
        result = subprocess.run([PWSH, "-NoProfile", "-NonInteractive", "-Command", code],
                                env=env, capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("PASS", result.stdout)

class FrameMarker(unittest.TestCase):
    @staticmethod
    def record(payload, checksum=None):
        if checksum is None:
            checksum = zlib.adler32(payload, 0)
        return f"0, 0, 0, 1, {len(payload)}, 0x{checksum:08x}, F=0x0\n".encode() + payload

    def relay(self, content, hevc=False):
        with tempfile.TemporaryDirectory(prefix="vrfusion marker test ") as directory:
            root = Path(directory)
            (root / "input.bin").write_bytes(content)
            (root / "relay.ps1").write_text("""
param([string]$Source, [string]$Dir, [string]$Hevc)
$ErrorActionPreference = 'Stop'
Add-Type -Path $Source
$inputStream = [IO.File]::OpenRead((Join-Path $Dir 'input.bin'))
$outputStream = [IO.File]::Create((Join-Path $Dir 'output.bin'))
try { [VrfusionFrameMarker]::Relay($inputStream, $outputStream, ($Hevc -eq 'yes')) }
finally { $outputStream.Dispose(); $inputStream.Dispose() }
""", encoding="ascii")
            result = subprocess.run(
                [PWSH, "-NoProfile", "-File", str(root / "relay.ps1"),
                 str(MARKER), str(root), "yes" if hevc else "no"],
                capture_output=True, timeout=30
            )
            return result, (root / "output.bin").read_bytes()

    def test_exact_payload_and_markers_for_both_codecs(self):
        for hevc, header, marker in [(False, b"\x65", bytes.fromhex("0000000109f0")),
                                     (True, b"\x26\x01", bytes.fromhex("00000001460150"))]:
            a = b"\0\0\1" + header + b"A" * 80000
            b = b"\0\0\0\1" + header + b"B\n0, 0, 0"
            r, out = self.relay(b"#codec_id 0: video\n" + self.record(a) + self.record(b), hevc)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(out, a + marker + b + marker)

    def test_corrupted_or_truncated_packet_is_never_forwarded(self):
        a = b"\0\0\1\x65abc"
        marker = bytes.fromhex("0000000109f0")
        for broken in (self.record(a, 0), self.record(a)[:-1], b"0, 0, 0, 1, 9000000, 0x00000000\n"):
            r, out = self.relay(self.record(a) + broken)
            self.assertNotEqual(r.returncode, 0)
            self.assertEqual(out, a + marker)

    @unittest.skipUnless(sys.platform == "win32", "requires Windows redirected process stdout")
    def test_cancel_completes_reader_while_stdout_writer_is_still_alive(self):
        # Actual process stdout: the socket must receive the first complete
        # AU before cancellation is requested. The writer then holds a partial
        # second packet open, or exits normally in the separate EOF case.
        import base64
        script = r"""
param([string]$Source, [string]$FixturePath, [string]$ExpectedPath, [string]$Mode)
$ErrorActionPreference = 'Stop'
Add-Type -Path $Source
$holder = $null; $reader = $null; $task = $null; $peer = $null
$markerSocket = [Net.Sockets.TcpClient]::new()
$cts = [Threading.CancellationTokenSource]::new()
$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
try {
    $self = Get-Process -Id $PID
    try { $shell = $self.Path } finally { $self.Dispose() }
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $shell
    $pathEncoded=[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($FixturePath))
    $writer = '$raw=[IO.File]::ReadAllBytes([Text.Encoding]::Unicode.GetString([Convert]::FromBase64String("' + $pathEncoded + '"))); $stdout=[Console]::OpenStandardOutput(); $stdout.Write($raw,0,$raw.Length); $stdout.Flush();'
    if ($Mode -eq 'cancel') { $writer += ' Start-Sleep -Seconds 30' }
    $psi.Arguments = '-NoProfile -NonInteractive -EncodedCommand ' + [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($writer))
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $holder = [Diagnostics.Process]::Start($psi)
    $pipeReader=[VrfusionFrameMarker].GetNestedType('ProcessOutputReader',[Reflection.BindingFlags]::NonPublic)
    $eof=$pipeReader.GetMethod('IsPipeEof',([Reflection.BindingFlags]::NonPublic -bor [Reflection.BindingFlags]::Static))
    foreach($code in @(109,232,233)){if(!$eof.Invoke($null,@([int]$code))){throw 'EOF classification rejected'}}
    if($eof.Invoke($null,@([int]5))){throw 'access denied misclassified as EOF'}
    $reader = $holder.StandardOutput.BaseStream
    $listener.Start()
    $task = [VrfusionFrameMarker]::StartProcessOutput($reader, $markerSocket, '127.0.0.1', $listener.LocalEndpoint.Port, $false, $cts.Token)
    $accept = $listener.AcceptTcpClientAsync()
    if (!$accept.Wait(5000)) { throw 'Fixture did not connect.' }
    $peer = $accept.GetAwaiter().GetResult()
    $expected=[IO.File]::ReadAllBytes($ExpectedPath)
    $data = [byte[]]::new($expected.Length)
    $stream = $peer.GetStream()
    $stream.ReadTimeout = 5000
    for ($offset=0; $offset -lt $data.Length;) {
        $count = $stream.Read($data, $offset, $data.Length-$offset)
        if ($count -le 0) { throw 'Marker stopped before forwarding the complete packet.' }
        $offset += $count
    }
    if ([Convert]::ToBase64String($data) -cne [Convert]::ToBase64String($expected)) { throw 'Marker payload/AUD changed.' }
    if ($Mode -eq 'cancel') {
        Start-Sleep -Milliseconds 100
        if ($task.IsCompleted -or $holder.HasExited) { throw 'Fixture did not remain open for the partial next packet.' }
        $cts.Cancel()
        try { [void]$task.Wait(2000) } catch { if (!$task.IsCompleted) { throw } }
        if (!$task.IsCanceled -or $holder.HasExited) { throw "Marker did not cancel before the writer closed: $($task.Status) $($task.Exception)" }
    } else {
        if (!$task.Wait(5000) -or $task.Status -ne 'RanToCompletion' -or !$holder.WaitForExit(2000)) {
            throw 'Complete packet followed by writer EOF did not finish normally.'
        }
    }
} finally {
    try { $cts.Cancel() } catch {}
    $markerSocket.Dispose()
    if ($holder) {
        if (!$holder.HasExited) { $holder.Kill() }
        [void]$holder.WaitForExit(2000)
    }
    if ($task -and !$task.IsCompleted) { try { [void]$task.Wait(2000) } catch {} }
    if (!$task -or $task.IsCompleted) {
        if ($reader) { $reader.Dispose() }
        $cts.Dispose()
    }
    if ($peer) { $peer.Dispose() }
    $listener.Stop()
    if ($holder) { $holder.Dispose() }
}
"""
        payload = b"\x00\x00\x01\x65abc"
        completed = self.record(payload)
        pending = completed + self.record(b"\x00\x00\x01\x65other")[:-3]
        marker = bytes.fromhex("0000000109f0")
        expected = payload + marker
        large_frames = [b"\0\0\1\x65" + b"A" * 180000, b"\0\0\1\x65" + b"B" * 140000, payload]
        large = b"".join(self.record(frame) for frame in large_frames)
        large_expected = b"".join(frame + marker for frame in large_frames)
        shells = dict.fromkeys(filter(None, (shutil.which("powershell.exe"), shutil.which("pwsh"), PWSH)))
        with tempfile.TemporaryDirectory(prefix="vrfusion marker cancellation ") as directory:
            fixture = Path(directory) / "pending-reader.ps1"
            fixture.write_text(script, encoding="ascii")
            for shell in shells:
                for mode, data, wanted in (("cancel", pending, expected), ("eof", completed, expected), ("large", large, large_expected)):
                    with self.subTest(shell=shell, mode=mode):
                        input_path=Path(directory)/"input.bin";expected_path=Path(directory)/"expected.bin"
                        input_path.write_bytes(data);expected_path.write_bytes(wanted)
                        r = subprocess.run([shell, "-NoProfile", "-NonInteractive", "-File",
                                            str(fixture), str(MARKER), str(input_path), str(expected_path), mode],
                                           capture_output=True, timeout=30)
                        self.assertEqual(r.returncode, 0, (r.stdout, r.stderr))


@unittest.skipUnless(PWSH, "requires PowerShell")
class UiSelection(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="vrfusion ui selection ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.launcher = self.root / LAUNCHER.name
        self.bat = self.root / "VRFusion_Control_Center.bat"
        shutil.copyfile(LAUNCHER, self.launcher)
        shutil.copyfile(LAUNCHER.with_name(self.bat.name), self.bat)

    def invoke(self, batch=False, diagnostic_nonce=None):
        if batch:
            args = ["cmd.exe", "/d", "/c", "call", str(self.bat), "-ResolveUi"]
        else:
            args = [PWSH, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(self.launcher), "-ResolveUi"]
        env = os.environ.copy()
        env.update({key: str(self.root) for key in ("TEMP", "TMP", "TMPDIR")})
        env.pop(DIAG_ENV, None)
        if diagnostic_nonce is not None:
            env[DIAG_ENV] = diagnostic_nonce
        return subprocess.run(args, cwd=self.root, env=env, capture_output=True, text=True, timeout=15)

    def assert_selects(self, path):
        for batch in ([False, True] if sys.platform == "win32" else [False]):
            result = self.invoke(batch)
            self.assertEqual(result.returncode, 0, (result.stdout, result.stderr))
            resolved = Path(result.stdout.strip())
            self.assertTrue(resolved.is_absolute(), result.stdout)
            self.assertTrue(os.path.samefile(resolved, path), (resolved, path))
        self.assertFalse(any(self.root.glob("*.session*")))

    def test_prefers_checkout_then_root_then_python_without_running_any(self):
        root_exe = self.root / "vrfusion_ui.exe"
        checkout_exe = self.root / "vrfusion_ui" / "target" / "release" / root_exe.name
        python_source = self.root / "VRFusion_Control_Center.py"
        checkout_exe.parent.mkdir(parents=True)
        for file in (root_exe, checkout_exe, python_source):
            file.write_text("invalid executable: the resolver must not run this")
        self.assert_selects(checkout_exe)
        checkout_exe.unlink()
        self.assert_selects(root_exe)
        root_exe.unlink()
        self.assert_selects(python_source)

    def test_missing_ui_has_nonzero_exit(self):
        for batch in ([False, True] if sys.platform == "win32" else [False]):
            result = self.invoke(batch)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("not found", result.stderr)

    def test_diagnostic_ui_only_has_no_marker(self):
        result = self.invoke(diagnostic_nonce=DIAG_NONCE)
        self.assertNotEqual(result.returncode, 0)
        assert_diagnostic(self, result.stdout)
        self.assertNotIn(DIAG_NONCE, result.stderr)

    def local_setup_fixture(self):
        # Inert dummy binaries and invalid managed source files prove that
        # CheckSetup only checks paths; it cannot start or compile them.
        for name in ("ffmpeg.exe","Session_Power_Fence.cs","SteamVR_Render_Settings.cs","SteamVR_Render_Cap_Watchdog.ps1"):
            (self.root/name).write_text("not executable or compilable",encoding="ascii")
        shutil.copyfile(LAUNCHER.with_name("SteamVR_Render_Cap.ps1"),self.root/"SteamVR_Render_Cap.ps1")
        shutil.copyfile(LAUNCHER.with_name("Start_VR_Session.bat"),self.root/"Start_VR_Session.bat")
        local=self.root/"local-appdata"
        registration=local/"openvr/openvrpaths.vrpath"
        registration.parent.mkdir(parents=True)
        runtime=self.root/"fixture runtime"
        config=self.root/"fixture config"
        (runtime/"bin/win64").mkdir(parents=True)
        (runtime/"bin/win64/openvr_api.dll").write_bytes(b"not a DLL")
        config.mkdir()
        (config/"steamvr.vrsettings").write_text("not settings; only path read allowed",encoding="ascii")
        import json
        registration.write_text(json.dumps({"runtime":[str(runtime)],"config":[str(config)]}),encoding="utf-8")
        return local

    def check_setup(self, local, *args, batch=False):
        # Hide PATH applications; only inert local files can satisfy paths.
        env={**os.environ,"LOCALAPPDATA":str(local),"PATH":str(Path(os.environ["SystemRoot"])/"System32")}
        env.update({key:str(self.root) for key in ("TEMP","TMP","TMPDIR")})
        for key in ("VRFUSION_PHONE_IP","VRFUSION_PC_IP","VRFUSION_ADB_SERIAL"):
            env.pop(key,None)
        env[DIAG_ENV]=DIAG_NONCE
        before={str(p.relative_to(self.root)):p.read_bytes() if p.is_file() else None for p in self.root.rglob('*')}
        command=([str(Path(os.environ["SystemRoot"])/"System32/cmd.exe"),"/d","/c","Start_VR_Session.bat"]
                 if batch else [PWSH,"-NoProfile","-NonInteractive","-ExecutionPolicy","Bypass","-File",str(self.launcher)])
        res=subprocess.run([*command,"-CheckSetup",*args],cwd=self.root,env=env,
                           capture_output=True,text=True,errors="replace",timeout=15)
        after={str(p.relative_to(self.root)):p.read_bytes() if p.is_file() else None for p in self.root.rglob('*')}
        self.assertEqual(after,before,"local setup check wrote files")
        self.assertNotIn("VRFUSION_START status=",res.stdout)
        self.assertNotIn(DIAG_NONCE,res.stdout+res.stderr)
        return res

    @unittest.skipUnless(sys.platform == "win32", "requires Windows OpenVR path fixture")
    def test_check_setup_local_only_manual_lan_and_selected_phone(self):
        local=self.local_setup_fixture()
        for args in (("-PhoneAddress","192.0.2.33"),("-DirectLan","-PhoneAddress","192.168.77.33")):
            with self.subTest(args=args):
                result=self.check_setup(local,*args)
                self.assertEqual(result.returncode,0,(result.stdout,result.stderr))
                self.assertIn("VRFUSION_SETUP status=local_ready",result.stdout)
                self.assertIn("openvr_registration: present",result.stdout)
                self.assertIn("active VRFusion headset are unverified",result.stdout)
        # The actual portable BAT entry point uses Windows PowerShell 5.1.
        via_batch=self.check_setup(local,"-DirectLan","-PhoneAddress","192.168.77.33",batch=True)
        self.assertEqual(via_batch.returncode,0,(via_batch.stdout,via_batch.stderr))
        self.assertIn("VRFUSION_SETUP status=local_ready",via_batch.stdout)
        missing=self.check_setup(local,"-AdbSerial","MockUSB")
        self.assertEqual(missing.returncode,1,(missing.stdout,missing.stderr))
        self.assertIn("adb_helper: missing",missing.stdout)
        adb=self.root/"platform-tools/adb.exe"
        adb.parent.mkdir()
        adb.write_bytes(b"not executable")
        valid=self.check_setup(local,"-AdbSerial","MockUSB")
        self.assertEqual(valid.returncode,0,(valid.stdout,valid.stderr))
        self.assertIn("adb_helper: present",valid.stdout)
        self.assertNotIn("MockUSB",valid.stdout)
        audio=self.check_setup(local,"-AdbSerial","MockUSB","-AudioMic")
        self.assertEqual(audio.returncode,1,(audio.stdout,audio.stderr))
        self.assertIn("audio_helper: missing",audio.stdout)
        helper=self.root/"tools/pc_audio/vrfusion_audio_bridge.exe"
        helper.parent.mkdir(parents=True)
        helper.write_bytes(b"not executable")
        audio=self.check_setup(local,"-AdbSerial","MockUSB","-AudioMic")
        self.assertEqual(audio.returncode,0,(audio.stdout,audio.stderr))
        self.assertIn("audio_helper: present",audio.stdout)

    @unittest.skipUnless(sys.platform == "win32", "requires Windows OpenVR path fixture")
    def test_check_setup_native_only_and_shared_saved_profile(self):
        local=self.local_setup_fixture()
        (self.root/"ffmpeg.exe").unlink()
        config=self.root/"vrfusion_stream_cfg.json"
        config.write_text('{"codec":"hevc_dovi_p81","bitrate_mbps":20,"fps":60}',encoding="ascii")
        missing=self.check_setup(local,"-PhoneAddress","192.0.2.33")
        self.assertEqual(missing.returncode,1,(missing.stdout,missing.stderr))
        self.assertIn("mode=hevc_dovi_p81 profile=saved",missing.stdout)
        self.assertIn("native_consumer: missing",missing.stdout)
        self.assertIn("dovi_dll: missing",missing.stdout)
        native=self.root/"tools/native_nvenc/vrfusion_gpu_consumer.exe"
        native.parent.mkdir(parents=True)
        native.write_bytes(b"not executable; no capabilities probe")
        native.with_name("vrfusion_dovi_live.dll").write_bytes(b"not a DLL")
        ok=self.check_setup(local,"-PhoneAddress","192.0.2.33")
        self.assertEqual(ok.returncode,0,(ok.stdout,ok.stderr))
        self.assertIn("ffmpeg_fallback: optional_or_not_requested",ok.stdout)
        override=self.check_setup(local,"-PhoneAddress","192.0.2.33","-Codec","h264")
        self.assertEqual(override.returncode,1,(override.stdout,override.stderr))
        self.assertIn("mode=h264 profile=saved",override.stdout)
        self.assertIn("ffmpeg_fallback: missing",override.stdout)
        config.write_text('{"codec":"hevc_dovi_p81","codec":"h264"}',encoding="ascii")
        (self.root/"ffmpeg.exe").write_bytes(b"not executable")
        invalid=self.check_setup(local,"-PhoneAddress","192.0.2.33")
        self.assertEqual(invalid.returncode,0,(invalid.stdout,invalid.stderr))
        self.assertIn("mode=h264 profile=invalid_defaults",invalid.stdout)

    @unittest.skipUnless(sys.platform == "win32", "requires Windows OpenVR path fixture")
    def test_check_setup_rejects_static_request_errors_without_probes(self):
        local=self.local_setup_fixture()
        for args,message in (
                (("-PhoneAddress","192.0.2.33","-Codec","hevc_dovi_p81","-BitrateMbps","0"),"not CQP"),
                (("-PhoneAddress","192.0.2.33","-AudioMicRenderEndpoint","fixture-endpoint"),"explicit microphone opt-in"),
                (("-PhoneAddress","not-an-ip"),"Phone address must be a non-loopback unicast IPv4 address"),
                (("-PhoneAddress","192.0.2.33","-ExperimentalCenterQp","-OutputFps","120"),"1-60 FPS")):
            with self.subTest(args=args):
                result=self.check_setup(local,*args)
                self.assertEqual(result.returncode,1,(result.stdout,result.stderr))
                self.assertIn("request: invalid",result.stdout)
                self.assertIn(message,result.stdout)
                self.assertNotIn("fixture-endpoint",result.stdout)
                self.assertNotIn("not-an-ip",result.stdout)

    @unittest.skipUnless(sys.platform == "win32", "requires Windows OpenVR path fixture")
    def test_check_setup_missing_registration_and_conflicting_actions(self):
        local=self.local_setup_fixture()
        (local/"openvr/openvrpaths.vrpath").unlink()
        result=self.check_setup(local,"-PhoneAddress","192.0.2.33")
        self.assertEqual(result.returncode,1,(result.stdout,result.stderr))
        self.assertIn("openvr_registration: missing_or_invalid",result.stdout)
        for action in ("-Stop","-ResolveUi","-OpenUi"):
            with self.subTest(action=action):
                result=self.check_setup(local,action)
                self.assertNotEqual(result.returncode,0,(result.stdout,result.stderr))
                self.assertNotIn("VRFUSION_STOP status=",result.stdout)
        source=self.launcher.read_text(encoding="utf-8-sig")
        self.assertLess(source.index("if ($CheckSetup) {"),source.index("$gate = [Threading.Mutex]::new"))

    def test_diagnostic_actual_start_gate_contention(self):
        # Hold only the exact isolated launcher gate, not a real session gate.
        holder = self.root / "gate-holder.ps1"
        holder.write_text(r"""
param([string]$Root)
$ErrorActionPreference='Stop'
$keyPath=[IO.Path]::GetFullPath($Root)
if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) { $keyPath=$keyPath.ToUpperInvariant() }
$hash=[Security.Cryptography.SHA256]::Create()
try { $key=[BitConverter]::ToString($hash.ComputeHash([Text.Encoding]::UTF8.GetBytes($keyPath))).Replace('-','') }
finally { $hash.Dispose() }
$gate=[Threading.Mutex]::new($false,"VRFusion-Gate-$key")
try {
    if (!$gate.WaitOne(3000)) { throw 'fixture gate not acquired' }
    try {
        [IO.File]::WriteAllText((Join-Path $Root 'gate-ready'),'')
        $clock=[Diagnostics.Stopwatch]::StartNew()
        while (![IO.File]::Exists((Join-Path $Root 'gate-release')) -and $clock.ElapsedMilliseconds -lt 20000) {
            Start-Sleep -Milliseconds 25
        }
    } finally { $gate.ReleaseMutex() }
} finally { $gate.Dispose() }
""", encoding="ascii")
        env = os.environ.copy()
        env.update({key: str(self.root) for key in ("TEMP", "TMP", "TMPDIR")})
        env[DIAG_ENV] = DIAG_NONCE
        cmd = [PWSH, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]
        proc = subprocess.Popen([*cmd, str(holder), str(self.root)], env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True)
        try:
            until = time.monotonic() + 8
            while not (self.root / "gate-ready").exists() and proc.poll() is None and time.monotonic() < until:
                time.sleep(0.025)
            self.assertTrue((self.root / "gate-ready").exists())
            result = subprocess.run([*cmd, str(self.launcher)], env=env, capture_output=True,
                                    text=True, timeout=12)
            self.assertEqual(result.returncode, 1, (result.stdout, result.stderr))
            assert_diagnostic(self, result.stdout, 107)
            self.assertNotIn("VRFUSION_START status=accepted", result.stdout)
            self.assertNotIn(DIAG_NONCE, result.stderr)
        finally:
            (self.root / "gate-release").touch()
            try:
                proc.communicate(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.communicate(timeout=5)
        self.assertEqual(proc.returncode, 0)

    def test_phone_lease_exact_deadline_precedes_throttle_and_late_ack(self):
        script=self.root / "phone-lease-deadline.ps1"
        script.write_text(r"""
param([string]$Launcher)
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Update-PhoneTrackingLease','Throw-PhoneTrackingLeaseLost','Assert-SessionPowerLifetime')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
$script:sessionPowerFence=$null;$script:sessionPowerCleanup=$false
function Test-Cancelled { return $false }
$script:calls=0;$script:response='OWNED';$script:completeAt=0L
function Invoke-PhoneTrackingLeaseCommand($Lease,$Verb) {
    if($Verb -cne 'PC_RENEW'){throw 'unexpected command'}
    $script:calls++
    $Lease.Clock.ElapsedMilliseconds=$script:completeAt
    return $script:response
}
function New-FakeLease([long]$Now,[long]$LastAttempt) {
    return @{Mode='Owned';AudioRequested=$false;Clock=[pscustomobject]@{ElapsedMilliseconds=$Now};LastAck=0L;LastAttempt=$LastAttempt;Phase='steamvr-render-cap';UnknownRenewals=0}
}
function Assert-Expired($Lease) {
    $failed=$false
    try { Update-PhoneTrackingLease $Lease } catch [System.OperationCanceledException] {
        $failed=$_.Exception.Message -like '*ack_age_ms=8000*'
    }
    if(!$failed -or $Lease.LastAck -ne 0){throw 'late lease accepted or wrong diagnostic'}
}
$lease=New-FakeLease 7999 7998
Update-PhoneTrackingLease $lease
if($script:calls -ne 0){throw 'retry throttle ignored before deadline'}
$lease.Clock.ElapsedMilliseconds=8000
Assert-Expired $lease
if($script:calls -ne 0){throw 'expired lease retried despite throttle'}
$lease=New-FakeLease 7999 0;$script:completeAt=8000
Assert-Expired $lease
if($script:calls -ne 1){throw 'late ACK fixture not attempted'}
$lease=New-FakeLease 2000 0;$script:completeAt=2100;$script:response='UNKNOWN'
Update-PhoneTrackingLease $lease
if($lease.UnknownRenewals -ne 1 -or $lease.LastAck -ne 0){throw 'unknown renewal advanced acknowledgement'}
$lease.Clock.ElapsedMilliseconds=2600;$script:completeAt=2700;$script:response='OWNED'
Update-PhoneTrackingLease $lease
if($lease.LastAck -ne 2700 -or $lease.UnknownRenewals -ne 0){throw 'fresh exact ACK not accepted'}
""",encoding="ascii")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher)],capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))

    def test_imu_lease_exact_deadline_precedes_every_retry_and_late_ack(self):
        script=self.root / "imu-lease-deadline.ps1"
        script.write_text(r"""
param([string]$Launcher)
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Update-ImuSession','Assert-SessionPowerLifetime')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
$script:sessionPowerFence=$null;$script:sessionPowerCleanup=$false
function Test-Cancelled { return $false }
$script:calls=0;$script:completeAt=0L;$script:response='timeout'
function Invoke-ImuSessionCommand($Command,$Expected) {
    if($Command -cne 'RENEW_IMU_SESSION synthetic' -or $Expected -cne 'OK:IMU_SESSION_RENEWED'){throw 'unexpected command'}
    $script:calls++
    $script:lease.Clock.ElapsedMilliseconds=$script:completeAt
    switch($script:response){
        'ok' {return @{Cancelled=$false;Ok=$true;Reply='OK:IMU_SESSION_RENEWED'}}
        'mismatch' {return @{Cancelled=$false;Ok=$false;Reply='ERROR:imu-session-mismatch'}}
        'cancel' {return @{Cancelled=$true;Ok=$false;Reply=$null}}
        default {return @{Cancelled=$false;Ok=$false;Reply=$null}}
    }
}
function New-FakeLease([long]$Now) {
    $script:calls=0
    $script:lease=@{Bound=$true;Nonce='synthetic';Clock=[pscustomobject]@{ElapsedMilliseconds=$Now};LastAck=0L}
}
function Assert-Stopped([string]$Expected,[int]$Calls) {
    $message=''
    try { Update-ImuSession $script:lease } catch [System.OperationCanceledException] {$message=$_.Exception.Message}
    if($message -cne $Expected -or $script:lease.LastAck -ne 0 -or $script:calls -ne $Calls){throw 'lease acceptance, error or send count differed'}
}
$expiry='Selected IMU source lease expired or renewal became unsafe; stopping video session.'
$rejected='SteamVR driver lost or rejected the selected IMU session renewal; stopping video session.'
New-FakeLease -1
Assert-Stopped $expiry 0
New-FakeLease 1001
$script:completeAt=1000;$script:response='ok'
Assert-Stopped $expiry 1
New-FakeLease 1001
$script:completeAt=1000;$script:response='timeout'
Assert-Stopped $expiry 1
New-FakeLease 5000
Assert-Stopped $expiry 0
New-FakeLease 4999
$script:completeAt=5000;$script:response='timeout'
Assert-Stopped $expiry 1
New-FakeLease 4999
$script:completeAt=5000;$script:response='ok'
Assert-Stopped $expiry 1
New-FakeLease 4998
$script:completeAt=4999;$script:response='ok'
Update-ImuSession $script:lease
if($script:lease.LastAck -ne 4999 -or $script:calls -ne 1){throw 'fresh ACK rejected'}
New-FakeLease 4999
$script:completeAt=5000;$script:response='mismatch'
Assert-Stopped $rejected 1
New-FakeLease 4999
$script:completeAt=5000;$script:response='cancel'
Update-ImuSession $script:lease
if($script:lease.LastAck -ne 0 -or $script:calls -ne 1){throw 'cancelled renewal changed state'}
""",encoding="ascii")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher)],capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))

    def test_direct_lan_exact_start_validation_and_no_adb_branch(self):
        script=self.root / "direct-lan-pure.ps1"
        script.write_text(r"""
param([string]$Launcher,[string]$TempRoot)
$ErrorActionPreference='Stop'
$tokens=$null;$errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$tokens,[ref]$errors)
if($errors){throw 'launcher parse error'}
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Confirm-IPv4','Test-DirectLanRequest')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
foreach($ip in @('10.0.0.2','172.16.0.2','192.168.4.5')) {
    if(!(Test-DirectLanRequest $ip '' $false $false)){throw 'private IP refused'}
}
foreach($ip in @('192.0.2.5','127.0.0.1','172.32.0.2','192.168.04.1','192.168.4.5 ','0.0.0.0','::1')) {
    if(Test-DirectLanRequest $ip '' $false $false){throw 'invalid IP accepted'}
}
if((Test-DirectLanRequest '192.168.4.5' 'USB' $false $false) -or
   (Test-DirectLanRequest '192.168.4.5' '' $true $false) -or
   (Test-DirectLanRequest '192.168.4.5' '' $false $true)){throw 'contradictory mode accepted'}
$root=$TempRoot
$adb=Join-Path $root 'fake-adb.exe';[IO.File]::WriteAllText($adb,'never executable')
$script:adbCalls=0
function Get-AdbDevices {param($Path);$script:adbCalls++;return 'fixture'}
$hasAdbAst=@($ast.FindAll({param($n) $n -is [System.Management.Automation.Language.AssignmentStatementAst] -and $n.Left.Extent.Text -eq '$hasAdb'},$true))
$devicesAst=@($ast.FindAll({param($n) $n -is [System.Management.Automation.Language.AssignmentStatementAst] -and $n.Left.Extent.Text -eq '$devices' -and $n.Right.Extent.Text -like '*if ($hasAdb)*'},$true))
if($hasAdbAst.Count -ne 1 -or $devicesAst.Count -ne 1){throw 'unexpected launcher branch'}
$DirectLan=$true
. ([scriptblock]::Create($hasAdbAst[0].Extent.Text))
. ([scriptblock]::Create($devicesAst[0].Extent.Text))
if($hasAdb -or $script:adbCalls -ne 0 -or @($devices).Count -ne 0){throw 'direct LAN attempted ADB'}
$DirectLan=$false
. ([scriptblock]::Create($hasAdbAst[0].Extent.Text))
. ([scriptblock]::Create($devicesAst[0].Extent.Text))
if(!$hasAdb -or $script:adbCalls -ne 1 -or $devices -ne 'fixture'){throw 'ordinary ADB path changed'}
$blocks=@($ast.FindAll({param($n) $n -is [System.Management.Automation.Language.IfStatementAst] -and $n.Extent.Text -match '\Aif \(\$DirectLan\) \{\s*try \{\s*\$routeSource=Get-DirectLanRouteSource'},$true))
if($blocks.Count -ne 1){throw 'missing direct route recheck'}
$DirectLan=$true;$PhoneAddress='192.168.4.5';$script:source='192.168.4.2';$PcAddress=$script:source
function Get-DirectLanRouteSource([string]$Address){return $script:source}
. ([scriptblock]::Create($blocks[0].Extent.Text))
if($PcAddress -ne '192.168.4.2'){throw 'valid source lost'}
$PcAddress='192.168.4.3';$script:uiDiagnosticCode=0;$rejected=$false
try{. ([scriptblock]::Create($blocks[0].Extent.Text))}catch{$rejected=$true}
if(!$rejected -or $script:uiDiagnosticCode -ne 114){throw 'changed route not rejected'}
""",encoding="utf-8")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher),str(self.root)],capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))

    def test_strict_ipv4_bitrate_and_planned_stop_heartbeats(self):
        script=self.root / "round2-pure.ps1"
        script.write_text(r"""
param([string]$Launcher,[string]$TempRoot)
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Confirm-IPv4','Test-StreamBitrateValue','Wait-StreamExit','Stop-OwnedProcess','Stop-StreamProcess')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
if((Confirm-IPv4 '192.0.2.33') -cne '192.0.2.33'){throw 'valid IPv4 rejected'}
foreach($address in @('192.168.010.1','192.168.1.01','192.168.256.1','127.0.0.1','0.0.0.0','224.1.1.1','192.168.1','192.168.1.1 ')){
    $rejected=$false;try { $null=Confirm-IPv4 $address } catch {$rejected=$true};if(!$rejected){throw 'invalid IPv4 accepted'}
}
foreach($value in @([int]0,[long]5,[int]150)){if(!(Test-StreamBitrateValue $value)){throw 'integer bitrate rejected'}}
foreach($value in @($false,$true,'0','20',20.5,20.0,4,151)){if(Test-StreamBitrateValue $value){throw 'invalid bitrate accepted'}}
$script:beats=0;$script:cancelled=$false;$script:loseLease=$false
function Test-Cancelled { return $script:cancelled }
function Update-ImuSession($Lease) { if($script:loseLease){throw 'fixture lease lost'} }
function Update-PhoneTrackingLease($Lease) { }
function Update-PcAudioBridge($Audio) { $script:beats++ }
function New-FakeProcess {
    $proc=[pscustomobject]@{HasExited=$false;Killed=$false;Disposed=$false;Waits=0}
    $proc | Add-Member ScriptMethod WaitForExit { param([int]$ms); $this.Waits++; if($this.Killed -or $this.Waits -ge 3){$this.HasExited=$true}; return $this.HasExited }
    $proc | Add-Member ScriptMethod Kill { $this.Killed=$true;$this.HasExited=$true }
    $proc | Add-Member ScriptMethod Dispose { $this.Disposed=$true }
    return $proc
}
$stop=Join-Path $TempRoot 'synthetic.stop'
$p=New-FakeProcess;Stop-StreamProcess $p $stop -KeepLeases
if($script:beats -ne 3 -or !$p.Disposed -or $p.Killed -or (Test-Path $stop)){throw 'planned exit did not service leases'}
$script:cancelled=$true;$script:beats=0;$p=New-FakeProcess;Stop-StreamProcess $p $stop -KeepLeases
if($script:beats -ne 0 -or !$p.Disposed){throw 'cancelled stop renewed leases'}
$script:cancelled=$false;$script:loseLease=$true;$p=New-FakeProcess;$failed=$false
try { Stop-StreamProcess $p $stop -KeepLeases } catch { $failed=$_.Exception.Message -like '*fixture lease lost*' }
if(!$failed -or !$p.Killed -or !$p.Disposed -or (Test-Path $stop)){throw 'lease loss masked or owned child leaked'}
""",encoding="ascii")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher),str(self.root)],capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))

    def test_owned_audio_age_forwarding_and_clear(self):
        script=self.root / "audio-age.ps1"
        script.write_text(r"""
param([string]$Launcher)
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-AudioAgeFields','Write-AudioAgeUiReport','Clear-AudioAgeUiReport','Update-PcAudioBridge','Clear-CaptureClockUiReport','Assert-SessionPowerLifetime')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
$script:sessionPowerFence=$null;$script:sessionPowerCleanup=$false
$script:uiDiagnosticNonce='1234567890abcdef1234567890abcdef'
function Test-Cancelled {return $false}
function Write-Host($line){}
$good='VRAUDIO_AGE_V1 1000 2 3 1 END_AGE'
if((Get-AudioAgeFields $good) -cne '1000 2 3 END_AGE'){throw 'valid age report rejected'}
foreach($bad in @($good+' ', $good+' extra',$good.Replace('1000','01000'),$good.Replace('1000','18446744073709551616'),$good.Replace(' 1 END',' 0 END'))){
    if(Get-AudioAgeFields $bad){throw 'bad age report accepted'}
}
function Fixture([string]$Text,[string]$Err=''){
    $outReader=[IO.StringReader]::new($Text);$errReader=[IO.StringReader]::new($Err)
    $hb=[pscustomobject]@{Beats=0};$hb|Add-Member ScriptMethod Set {$this.Beats++;return $true}
    return @{Process=[pscustomobject]@{HasExited=$false;StandardOutput=$outReader;StandardError=$errReader};Heartbeat=$hb;
        Out=$outReader.ReadLineAsync();Err=$errReader.ReadLineAsync();Active=$false;
        AgeUiEnabled=$true;AgeUiConnected=$false;AgeUiRetired=$false}
}
$connected='VRAUDIO_CONNECTED desired_playback=1 desired_mic=0 mic_route=none'
$report="VRFUSION_AUDIO_AGE_V1 $script:uiDiagnosticNonce 1000 2 3 END_AGE"
$clear="VRFUSION_AUDIO_AGE_CLEAR_V1 $script:uiDiagnosticNonce"
$original=[Console]::Out;$w=[IO.StringWriter]::new()
try {
    [Console]::SetOut($w)
    $audio=Fixture ($connected+"`n"+$good+"`n"+"other")
    Update-PcAudioBridge $audio;Update-PcAudioBridge $audio;Update-PcAudioBridge $audio;Update-PcAudioBridge $audio
    $lines=@($w.ToString() -split '\r?\n' | Where-Object {$_ -ne ''})
    if(($lines -join '|') -cne "$report|$clear"){throw 'owned age forwarding or EOF clear mismatch'}
    $audio.Out=[IO.StringReader]::new($good).ReadLineAsync();Update-PcAudioBridge $audio
    if(@($w.ToString() -split '\r?\n' | Where-Object {$_ -ne ''}).Count -ne 2){throw 'retired owner revived'}
    $w.GetStringBuilder().Clear()|Out-Null
    $audio=Fixture ($good+"`nother") $connected
    Update-PcAudioBridge $audio
    if(($w.ToString().Trim()) -cne $clear){throw 'stderr connected granted age evidence'}
} finally {[Console]::SetOut($original)}
""",encoding="ascii")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher)],capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))

    def test_capture_clock_evidence_explicit_guard_and_local_output(self):
        script=self.root / "capture-clock-evidence.ps1"
        script.write_text(r"""
param([string]$Launcher)
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Test-CaptureClockRequest','Test-CaptureClockLine','Get-TimedCaptureClockFields','Clear-CaptureClockUiReport','Write-CaptureClockUiReport','Update-PcAudioBridge','Assert-SessionPowerLifetime')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
$script:sessionPowerFence=$null;$script:sessionPowerCleanup=$false
if (!(Test-CaptureClockRequest $false '' $true 'render' $true)){throw 'default behavior changed'}
if (!(Test-CaptureClockRequest $true 'playback' $false '' $false)){throw 'valid opt-in rejected'}
foreach($case in @(@('',$false,'',$false),@(' ',$false,'',$false),@('playback',$true,'',$false),@('playback',$false,'render',$false),@('playback',$false,'',$true))){
    if(Test-CaptureClockRequest $true $case[0] $case[1] $case[2] $case[3]){throw 'invalid opt-in accepted'}
}
$good='VRAUDIO_CAPTURE_CLOCK_V1 packets=10 pairs=6 unusable=1 no_delta=3 exact=1'
$max='VRAUDIO_CAPTURE_CLOCK_V1 packets=18446744073709551615 pairs=18446744073709551614 unusable=0 no_delta=1 exact=0'
foreach($line in @($good,$max,'VRAUDIO_CAPTURE_CLOCK_V1 packets=0 pairs=0 unusable=0 no_delta=0 exact=1')){
    if(!(Test-CaptureClockLine $line)){throw 'valid aggregate rejected'}
}
foreach($line in @($good+' ', $good+"`n", $good+' extra',$good.Replace('packets=10','packets=010'),
    $good.Replace('pairs=6','pairs=7'),$good.Replace('exact=1','exact=0'),
    $max.Replace('packets=18446744073709551615','packets=18446744073709551616'),
    $max.Replace('no_delta=1','no_delta=2'),$good.ToLowerInvariant())){
    if(Test-CaptureClockLine $line){throw 'invalid aggregate accepted'}
}
$script:printed=@()
function Write-Host($line){$script:printed+=@($line)}
function Test-Cancelled {return $false}
function New-AudioFixture([string]$Line,[bool]$Enabled,[bool]$Err){
    $reader=[IO.StringReader]::new($Line)
    $heartbeat=[pscustomobject]@{Beats=0}
    $heartbeat|Add-Member ScriptMethod Set {$this.Beats++;return $true}
    $proc=[pscustomobject]@{HasExited=$false;StandardOutput=$reader;StandardError=$reader}
    $audio=@{Process=$proc;Heartbeat=$heartbeat;Active=$false;LastError=$null;CaptureClockEvidence=$Enabled}
    $audio[$(if($Err){'Err'}else{'Out'})]=$reader.ReadLineAsync()
    return $audio
}
foreach($case in @(@($good,$true,$false,1),@($good,$false,$false,0),@($good,$true,$true,0),
    @($good.Replace('pairs=6','pairs=7'),$true,$false,0))){
    $script:printed=@();$audio=New-AudioFixture $case[0] $case[1] $case[2]
    Update-PcAudioBridge $audio
    if($script:printed.Count -ne $case[3] -or $audio.Active -or $audio.LastError -or $audio.Heartbeat.Beats -ne 1){throw 'diagnostic affected transport state or output'}
    if($case[3] -eq 1 -and $script:printed[0] -cne $good){throw 'diagnostic output changed'}
}
$status='VRAUDIO_STATUS playback_actual=1 mic_actual=0 mic_channels=0 tx_frames=480 rx_frames=0 dropped=0 mic_route=none'
$script:printed=@();$audio=New-AudioFixture $status $false $false;Update-PcAudioBridge $audio
if($script:printed.Count -ne 1 -or $script:printed[0] -cne $status){throw 'ordinary status changed'}
""",encoding="ascii")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher)],capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))
        for args in (["-AudioCaptureClockEvidence"],["-AudioCaptureClockEvidence","-AudioPlaybackEndpoint","fixture","-AudioMic"],
                     ["-AudioCaptureClockEvidence","-AudioPlaybackEndpoint","fixture","-ResolveUi"]):
            result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(self.launcher),*args],capture_output=True,text=True,timeout=15)
            self.assertNotEqual(result.returncode,0)
            self.assertIn("Capture clock evidence requires explicit playback only","".join(result.stderr.splitlines()))

    def test_render_clock_evidence_explicit_guard_and_local_output(self):
        script=self.root / "render-clock-evidence.ps1"
        script.write_text(r"""
param([string]$Launcher)
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Test-RenderClockRequest','Test-RenderClockLine','Update-PcAudioBridge','Clear-CaptureClockUiReport','Assert-SessionPowerLifetime')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
$script:sessionPowerFence=$null;$script:sessionPowerCleanup=$false
if (!(Test-RenderClockRequest $true '' $true 'render' $false)){throw 'explicit mic-only render rejected'}
if (!(Test-RenderClockRequest $false 'playback' $false '' $true)){throw 'default behavior changed'}
foreach($case in @(@('',$false,'render',$false),@('',$true,' ',$false),@('playback',$true,'render',$false),@('',$true,'render',$true))){
    if(Test-RenderClockRequest $true $case[0] $case[1] $case[2] $case[3]){throw 'invalid render diagnostic accepted'}
}
$good='VRAUDIO_RENDER_CLOCK_V1 10 6 1 3 1'
$max='VRAUDIO_RENDER_CLOCK_V1 18446744073709551615 18446744073709551614 0 1 0'
foreach($line in @($good,$max,'VRAUDIO_RENDER_CLOCK_V1 0 0 0 0 1')){if(!(Test-RenderClockLine $line)){throw 'valid line rejected'}}
foreach($line in @($good+' ', $good+"`n",$good.Replace('10 6','010 6'),$good.Replace('10 6','10 7'),$good.Replace('3 1','3 0'),$max.Replace('61615','61616'),$good.ToLowerInvariant(),'VRAUDIO_CAPTURE_CLOCK_V1 10 6 1 3 1')){
    if(Test-RenderClockLine $line){throw 'invalid line accepted'}
}
$script:printed=@()
function Write-Host($line){$script:printed+=@($line)}
function Test-Cancelled {return $false}
foreach($case in @(@($good,$true,'Out',1),@($good,$false,'Out',0),@($good,$true,'Err',0),@($good.Replace('10 6','10 7'),$true,'Out',0))){
    $script:printed=@();$reader=[IO.StringReader]::new($case[0]);$heartbeat=[pscustomobject]@{Beats=0}
    $heartbeat|Add-Member ScriptMethod Set {$this.Beats++;return $true}
    $proc=[pscustomobject]@{HasExited=$false;StandardOutput=$reader;StandardError=$reader}
    $audio=@{Process=$proc;Heartbeat=$heartbeat;Active=$false;LastError=$null;RenderClockEvidence=$case[1]}
    $audio[$case[2]]=$reader.ReadLineAsync();Update-PcAudioBridge $audio
    if($script:printed.Count -ne $case[3] -or $audio.Active -or $audio.LastError -or $heartbeat.Beats -ne 1){throw 'diagnostic affected transport state or output'}
    if($case[3] -eq 1 -and $script:printed[0] -cne $good){throw 'diagnostic output changed'}
}
""",encoding="ascii")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher)],capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))
        for args in (["-AudioRenderClockEvidence"],["-AudioRenderClockEvidence","-AudioMic","-AudioMicRenderEndpoint","fixture","-AudioPlaybackEndpoint","other"],
                     ["-AudioRenderClockEvidence","-AudioMic","-AudioMicRenderEndpoint","fixture","-ResolveUi"]):
            result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(self.launcher),*args],capture_output=True,text=True,timeout=15)
            self.assertNotEqual(result.returncode,0)
            self.assertIn("Render clock evidence requires explicit mic render only","".join(result.stderr.splitlines()))

    def test_timed_capture_clock_owned_report_fences(self):
        script=self.root / "capture-clock-timed.ps1"
        script.write_text(r"""
param([string]$Launcher,[string]$Nonce)
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Test-CaptureClockLine','Get-TimedCaptureClockFields','Clear-CaptureClockUiReport','Write-CaptureClockUiReport','Update-PcAudioBridge','Stop-PcAudioBridge','Assert-SessionPowerLifetime')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
$script:sessionPowerFence=$null;$script:sessionPowerCleanup=$false
$script:uiDiagnosticNonce=$Nonce
$script:cancelled=$false
$script:legacyPrinted=@()
function Test-Cancelled {return $script:cancelled}
function Write-Host($line){$script:legacyPrinted+=@($line)}
$good='VRAUDIO_CAPTURE_CLOCK_TIMED_V1 1234567 10 6 1 3 1'
$maximum='VRAUDIO_CAPTURE_CLOCK_TIMED_V1 18446744073709551615 18446744073709551615 18446744073709551613 1 1 0'
$zero='VRAUDIO_CAPTURE_CLOCK_TIMED_V1 1 0 0 0 0 1'
foreach($line in @($good,$maximum,$zero)){
    if((Get-TimedCaptureClockFields $line) -cne $line.Substring('VRAUDIO_CAPTURE_CLOCK_TIMED_V1 '.Length)){throw 'valid timed fields rejected'}
}
foreach($bad in @($good+' ', $good+"`n", ' '+$good, $good+' extra',
    $good.Replace('1234567','0'),$good.Replace('1234567','01234567'),$good.Replace('1234567','18446744073709551616'),
    $good.Replace(' 10 6 1 3 1',' 11 6 1 3 1'),$good.Replace(' 10 6 1 3 1',' 10 9 1 0 1'),
    $good.Replace(' 10 6 1 3 1',' 10 6 1 3 0'),$good.Replace(' 10 6 1 3 1',' 0 18446744073709551615 1 0 1'),
    $maximum.Replace('18446744073709551613','18446744073709551614'),$good.ToLowerInvariant())){
    if(Get-TimedCaptureClockFields $bad){throw 'invalid timed fields accepted'}
}
function New-AudioFixture([string]$Out,[string]$Err,[bool]$Enabled=$true,[bool]$Active=$true){
    $stdout=[IO.StringReader]::new($Out);$stderr=[IO.StringReader]::new($Err)
    $heartbeat=[pscustomobject]@{Beats=0}
    $heartbeat|Add-Member ScriptMethod Set {$this.Beats++;return $true}
    $heartbeat|Add-Member ScriptMethod Dispose {}
    $proc=[pscustomobject]@{HasExited=$false;ExitCode=7;StandardOutput=$stdout;StandardError=$stderr}
    return @{Process=$proc;Heartbeat=$heartbeat;Active=$Active;LastError=$null;CaptureClockEvidence=$true;
        CaptureClockUiEnabled=$Enabled;CaptureClockUiRetired=$false;Out=$stdout.ReadLineAsync();Err=$stderr.ReadLineAsync()}
}
function Markers {
    return @($script:writer.ToString() -split '\r?\n' | Where-Object { $_ -ne '' })
}
function Assert-Markers([string[]]$Expected){
    $actual=@(Markers)
    if(($actual -join '|') -cne ($Expected -join '|')){throw 'outer diagnostic marker mismatch'}
}
function Reset-Fixture {
    $script:writer.GetStringBuilder().Clear()|Out-Null
    $script:legacyPrinted=@()
    $script:cancelled=$false
}
$report="VRFUSION_AUDIO_CLOCK_V1 $Nonce 1234567 10 6 1 3 1"
$clear="VRFUSION_AUDIO_CLOCK_CLEAR_V1 $Nonce"
$original=[Console]::Out;$script:writer=[IO.StringWriter]::new()
try{
    [Console]::SetOut($script:writer)
    $legacy='VRAUDIO_CAPTURE_CLOCK_V1 packets=10 pairs=6 unusable=1 no_delta=3 exact=1'
    $audio=New-AudioFixture ($legacy+"`n"+$good+"`nother") ''
    Update-PcAudioBridge $audio
    Assert-Markers @()
    if($script:legacyPrinted.Count -ne 1 -or $script:legacyPrinted[0] -cne $legacy){throw 'legacy V1 output changed'}
    Update-PcAudioBridge $audio;Assert-Markers @($report)
    if($audio.Heartbeat.Beats -ne 2){throw 'normal heartbeat changed'}
    Update-PcAudioBridge $audio;Assert-Markers @($report)
    Update-PcAudioBridge $audio;Assert-Markers @($report,$clear) # stdout EOF
    $audio.Out=[IO.StringReader]::new($good).ReadLineAsync()
    Update-PcAudioBridge $audio;Clear-CaptureClockUiReport $audio
    Assert-Markers @($report,$clear) # late queued report and duplicate clear cannot revive

    Reset-Fixture
    $audio=New-AudioFixture $good '' $false
    Update-PcAudioBridge $audio;Clear-CaptureClockUiReport $audio;Assert-Markers @()

    foreach($bad in @($good+' extra',"VRFUSION_AUDIO_CLOCK_V1 $Nonce 1234567 10 6 1 3 1")){
        Reset-Fixture
        $audio=New-AudioFixture ($bad+"`n"+$good) ''
        Update-PcAudioBridge $audio;Update-PcAudioBridge $audio
        Assert-Markers @($clear)
        if(!$audio.CaptureClockUiRetired -or $audio.Heartbeat.Beats -ne 2){throw 'malformed diagnostic affected transport'}
    }
    Reset-Fixture
    $audio=New-AudioFixture ($good+"`n"+$good) '' $true $false
    Update-PcAudioBridge $audio;$audio.Active=$true;Update-PcAudioBridge $audio
    Assert-Markers @($clear) # not yet authenticated => no report even later

    Reset-Fixture
    $audio=New-AudioFixture 'other' $good
    Update-PcAudioBridge $audio;Assert-Markers @($clear) # wrong stream

    Reset-Fixture
    $audio=New-AudioFixture $good ''
    $audio.Process.HasExited=$true
    $failed=$false;try{Update-PcAudioBridge $audio}catch{$failed=$true}
    if(!$failed){throw 'existing helper exit failure hidden'}
    Assert-Markers @($clear) # queued stdout from exited helper not accepted

    Reset-Fixture
    $audio=New-AudioFixture $good ''
    Update-PcAudioBridge $audio;Assert-Markers @($clear) # complete-looking last line with already observed EOF

    Reset-Fixture
    $audio=New-AudioFixture ($good+"`nVRAUDIO_FAILED: fixture") ''
    Update-PcAudioBridge $audio;Update-PcAudioBridge $audio
    Assert-Markers @($report,$clear)
    if($audio.LastError -cne 'VRAUDIO_FAILED: fixture'){throw 'existing failure hidden'}

    Reset-Fixture
    $audio=New-AudioFixture $good ''
    $script:cancelled=$true;Update-PcAudioBridge $audio
    Assert-Markers @($clear)
    if($audio.Heartbeat.Beats -ne 0){throw 'cancelled heartbeat changed'}

    Reset-Fixture
    $audio=New-AudioFixture $good ''
    $audio.StopFile=Join-Path $PSScriptRoot 'synthetic-stop'
    $audio.Process|Add-Member ScriptMethod WaitForExit {
        param([int]$Milliseconds)
        Assert-Markers @($clear)
        if($Milliseconds -ne 1000){throw 'existing wait changed'}
        throw 'fixture cleanup failure'
    }
    function Stop-OwnedProcess($proc){Assert-Markers @($clear)}
    $failed=$false;try{Stop-PcAudioBridge $audio}catch{$failed=$true}
    if(!$failed){throw 'cleanup failure hidden'}
    Assert-Markers @($clear)
}finally{[Console]::SetOut($original);$script:writer.Dispose()}
""",encoding="ascii")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher),DIAG_NONCE],
                              capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))
        self.assertNotIn(DIAG_NONCE,result.stdout+result.stderr)

    def test_audio_capabilities_requires_exact_duplex_ready(self):
        script=self.root / "audio-capabilities.ps1"
        script.write_text(r"""
param([string]$Launcher)
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedAudioCapabilities','Test-PhoneAudioReady')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
if (!(Test-PhoneAudioReady (Get-ReportedAudioCapabilities 'STAT:AUDIO_DUPLEX=1;AUDIO_READY=1'))){throw 'verified audio denied'}
foreach($line in @('STAT:DISPLAY_HZ=60','STAT:AUDIO_DUPLEX=1','STAT:AUDIO_DUPLEX=0;AUDIO_READY=1','STAT:AUDIO_DUPLEX=1;AUDIO_READY=0','STAT:AUDIO_DUPLEX=1;AUDIO_READY=1;AUDIO_READY=1','STAT:AUDIO_DUPLEX=yes;AUDIO_READY=1','BAD:AUDIO_DUPLEX=1;AUDIO_READY=1')){
    if(Test-PhoneAudioReady (Get-ReportedAudioCapabilities $line)){throw "invalid/legacy audio enabled: $line"}
}
""",encoding="ascii")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher)],capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))

    def test_audio_stop_attempts_owned_cleanup_after_graceful_failure(self):
        script = self.root / "audio-stop.ps1"
        script.write_text(r"""
param([string]$Launcher)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Clear-CaptureClockUiReport','Stop-PcAudioBridge','Stop-OwnedProcess')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
foreach ($scenario in @('write','wait','wait_and_hard','hard')) {
    $proc=[pscustomobject]@{ Scenario=$scenario; HasExited=$false; Killed=$false; Disposed=$false; WaitCalls=[Collections.Generic.List[int]]::new() }
    $proc | Add-Member ScriptMethod WaitForExit {
        param([int]$Milliseconds)
        $this.WaitCalls.Add($Milliseconds)
        if ($Milliseconds -eq 1000) {
            if ($this.Scenario -in @('wait','wait_and_hard')) { throw 'fixture graceful wait failure' }
            return $false
        }
        if ($Milliseconds -ne 3000) { throw 'unexpected cleanup deadline' }
        if ($this.Scenario -in @('hard','wait_and_hard')) { throw 'fixture hard wait failure' }
        return $true
    }
    $proc | Add-Member ScriptMethod Kill { $this.Killed=$true; $this.HasExited=$true }
    $proc | Add-Member ScriptMethod Dispose { $this.Disposed=$true }
    $heartbeat=[pscustomobject]@{ Disposed=$false }
    $heartbeat | Add-Member ScriptMethod Dispose { $this.Disposed=$true }
    $stopFile=Join-Path $PSScriptRoot ('audio-' + $scenario + '.stop')
    if ($scenario -eq 'write') { $null=[IO.Directory]::CreateDirectory($stopFile) }
    $failure=$null
    try { Stop-PcAudioBridge @{ Process=$proc; Heartbeat=$heartbeat; StopFile=$stopFile } }
    catch { $failure=$_.Exception.Message }
    if (!$failure -or !$proc.Killed -or !$proc.Disposed -or !$heartbeat.Disposed -or [IO.File]::Exists($stopFile)) {
        throw "Cleanup was not attempted independently or failure was hidden in $scenario"
    }
    $expectedCalls=if ($scenario -eq 'write') { '3000' } else { '1000,3000' }
    if (($proc.WaitCalls -join ',') -cne $expectedCalls) { throw "Unexpected waits in $scenario" }
    if ($scenario -in @('wait','wait_and_hard') -and !$failure.Contains('fixture graceful wait failure')) { throw 'First graceful fault was lost.' }
    if ($scenario -eq 'hard' -and !$failure.Contains('fixture hard wait failure')) { throw 'Hard cleanup fault was hidden.' }
}
""", encoding="ascii")
        shells = dict.fromkeys(filter(None, (shutil.which("powershell.exe"), shutil.which("pwsh"), PWSH)))
        for shell in shells:
            with self.subTest(shell=shell):
                result = subprocess.run([shell, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
                                         str(script), str(self.launcher)], capture_output=True, timeout=15)
                self.assertEqual(result.returncode, 0, (result.stdout, result.stderr))

    def test_selected_adb_wifi_address_is_unambiguous_unicast(self):
        script=self.root / "wifi-address.ps1"
        script.write_text(r"""
param([string]$Launcher)
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$null)
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Confirm-IPv4','Get-AdbWifiAddress')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
if((Get-AdbWifiAddress @('wlan0: flags','    inet 192.0.2.33/24 scope global wlan0')) -cne '192.0.2.33'){throw 'unique Wi-Fi address not parsed'}
if(Get-AdbWifiAddress @('inet 192.0.2.33/24','inet 192.0.2.44/24')){throw 'ambiguous address accepted'}
foreach($line in @('inet 127.0.0.1/8','inet 0.0.0.0/0','inet 224.1.1.1/24','inet 255.255.255.255/32','inet 192.0.2.33/99','other inet 192.0.2.33/24')){
    if(Get-AdbWifiAddress @($line)){throw "invalid source address accepted: $line"}
}
""",encoding="ascii")
        result=subprocess.run([PWSH,"-NoProfile","-ExecutionPolicy","Bypass","-File",str(script),str(self.launcher)],capture_output=True,text=True,timeout=15)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))

    def test_wireless_discovery_selects_only_unique_connect_service(self):
        script = self.root / "check-discovery.ps1"
        script.write_text(r'''
param([string]$Launcher)
$ErrorActionPreference = 'Stop'
$tokens = $null; $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($Launcher, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw $errors[0] }
foreach ($node in $ast.FindAll({ param($x) $x -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $x.Name -in @('Find-WirelessDebugService','Find-ConnectedPhone') }, $false)) {
    . ([scriptblock]::Create($node.Extent.Text))
}
$wanted = 'adb-phone _adb-tls-connect._tcp. 192.0.2.6:38587'
$other = 'adb-other _adb-tls-connect._tcp. 192.0.2.60:38587'
$pair = 'adb-phone _adb-tls-pairing._tcp. 192.0.2.6:39999'
$name, $port = Find-WirelessDebugService @($wanted, $other, $pair, $wanted) '192.0.2.6'
if ($name -cne 'adb-phone._adb-tls-connect._tcp' -or $port -ne '192.0.2.6:38587') { throw 'Wrong connection service' }
if (Find-WirelessDebugService @($wanted, $wanted.Replace('38587', '38588')) '192.0.2.6') { throw 'Ambiguous service selected' }
if (Find-WirelessDebugService @($pair, $other, $wanted.Replace('38587', '65536')) '192.0.2.6') { throw 'Unusable service selected' }
# A selected record alone is insufficient if the alias also identifies
# another usable endpoint. Pairing rows and malformed rows do not count.
foreach ($aliasConflict in @(
    $wanted.Replace('192.0.2.6:', '192.0.2.61:'),
    $wanted.Replace('192.0.2.6:', '[2001:db8::1]:'),
    $wanted.Replace('adb-phone ', 'adb-phone. ').Replace('192.0.2.6:', '192.0.2.61:'))) {
    if (Find-WirelessDebugService @($wanted,$aliasConflict) '192.0.2.6') { throw 'Cross-address service alias selected' }
}
$invalidOther=$wanted.Replace('192.0.2.6:38587','192.0.2.61:0')
$invalidIp=$wanted.Replace('192.0.2.6:38587','192.0.2.061:38587')
$name,$port=Find-WirelessDebugService @($wanted,$invalidOther,$invalidIp,$pair) '192.0.2.6'
if ($name -cne 'adb-phone._adb-tls-connect._tcp' -or $port -cne '192.0.2.6:38587') { throw 'Invalid alias conflict poisoned the valid record' }
if (Find-WirelessDebugService @($wanted.Replace('38587','0')) '192.0.2.6') { throw 'Zero service port accepted' }
if (Find-WirelessDebugService @($wanted.Replace('192.0.2.6:','192.0.2.006:')) '192.0.2.6') { throw 'Noncanonical service IP accepted' }
$name,$port=Find-WirelessDebugService @($wanted.Replace('38587','65535')) '192.0.2.6'
if ($port -cne '192.0.2.6:65535') { throw 'Maximum valid port rejected' }
$valid='192.0.2.6:65535'
if ((Find-ConnectedPhone @($valid,$valid,'192.0.2.6:0','192.0.2.6:65536','192.0.2.60:5555','adb-phone._adb-tls-connect._tcp') '192.0.2.6') -cne $valid) { throw 'Valid connected endpoint rejected' }
if (Find-ConnectedPhone @($valid,'192.0.2.6:5555') '192.0.2.6') { throw 'Mixed connected endpoints selected' }
if (Find-ConnectedPhone @('192.0.2.6:0','192.0.2.6:65536','192.0.2.006:5555') '192.0.2.6') { throw 'Invalid connected endpoint selected' }
''', encoding="ascii")
        result = subprocess.run([PWSH, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                                 str(script), str(self.launcher)], capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 0, (result.stdout, result.stderr))


@unittest.skipUnless(sys.platform.startswith("linux") and PWSH, "requires Linux and pwsh")
class Launcher(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="vrfusion session ")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.script = self.root / LAUNCHER.name
        self.display = FakeDisplayPeer()
        self.addCleanup(self.display.close)
        self.imu = FakeImuDriver()
        self.addCleanup(self.imu.close)
        self.script.write_text(LAUNCHER.read_text(encoding='utf-8').replace('$statusAddress = $PhoneAddress', "$statusAddress = '127.0.0.1'").replace('$statusPort = 9552', f'$statusPort = {self.display.port}').replace('$imuDriverPort = 9555', f'$imuDriverPort = {self.imu.port}'), encoding='utf-8')
        self.mock_launcher = self.root / "mock.ps1"
        self.mock_launcher.write_text(WRAPPER)
        self.env = os.environ.copy()
        for key in ("VRFUSION_PHONE_IP", "VRFUSION_PC_IP", "VRFUSION_ADB_SERIAL", "VRFUSION_STEAM_EXE"):
            self.env.pop(key, None)
        self.env.pop(DIAG_ENV, None)
        self.env["TMPDIR"] = str(self.root)
        (self.root / "platform-tools").mkdir()
        self.make_exe(self.root / "platform-tools" / "adb.exe", FAKE_ADB)
        self.make_exe(self.root / "ffmpeg.exe", FAKE_ENCODER)
        (self.root / "mode").write_text("usb")

    def make_exe(self, path, source):
        path.write_text(f"#!{sys.executable}\n" + source)
        path.chmod(0o755)

    def shell(self, script, *args):
        return [PWSH, "-NoLogo", "-NoProfile", "-NonInteractive", "-File", str(script), *args]

    def start(self, phone=None):
        opts = ["-Phone", phone] if phone else []
        launch = subprocess.Popen(
            self.shell(self.mock_launcher, "-Path", str(self.script), *opts),
            env=self.env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
            process_group=0,
        )
        self.addCleanup(self.cleanup_process, launch)
        return launch

    def stop(self):
        return subprocess.run(
            self.shell(self.script, "-Stop"), env=self.env, capture_output=True,
            text=True, timeout=20,
        )

    @staticmethod
    def cleanup_process(proc):
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGKILL)
        proc.communicate(timeout=5)

    def encoders(self):
        log = self.root / "encoder.log"
        return log.read_text().splitlines() if log.exists() else []

    def wait_encoder(self, launcher, count=1):
        until = time.monotonic() + 10
        while len(self.encoders()) < count and time.monotonic() < until:
            if launcher.poll() is not None:
                self.fail(launcher.communicate()[0])
            time.sleep(0.05)
        self.assertGreaterEqual(len(self.encoders()), count)

    def assert_clean_stop(self, launcher):
        stop_result = self.stop()
        self.assertEqual(stop_result.returncode, 0, (stop_result.stdout, stop_result.stderr))
        self.assertIn("VRFUSION_STOP status=stopped", stop_result.stdout)
        output = launcher.communicate(timeout=7)[0]
        self.assertEqual(launcher.returncode, 0, output)
        for row in self.encoders():
            with self.assertRaises(ProcessLookupError):
                os.kill(int(row.split()[0]), 0)
        self.assertEqual(list(self.root.glob("*.session*")), [])
        return output

    def test_terminal_adb_diagnostics_and_nonce_fences(self):
        mode = self.root / "mode"
        mode.write_text("usb")
        self.env["VRFUSION_ADB_SERIAL"] = "NOT_CONNECTED"
        for nonce, code in ((DIAG_NONCE, 110), (None, None), ("0"*32, None),
                            (DIAG_NONCE.upper(), None), (DIAG_NONCE+"x", None),
                            (" "+DIAG_NONCE, None), (DIAG_NONCE+"\n", None)):
            if nonce is None:
                self.env.pop(DIAG_ENV, None)
            else:
                self.env[DIAG_ENV] = nonce
            result = self.start()
            output = result.communicate(timeout=10)[0]
            self.assertEqual(result.returncode, 1, output)
            self.assertIn("VRFUSION_START status=accepted", output)
            assert_diagnostic(self, output, code)
            self.assertEqual(list(self.root.glob("*.session*")), [])
        self.env.pop("VRFUSION_ADB_SERIAL")
        self.env[DIAG_ENV] = DIAG_NONCE
        mode.write_text("usb-multiple")
        result = self.start()
        output = result.communicate(timeout=10)[0]
        self.assertEqual(result.returncode, 1, output)
        assert_diagnostic(self, output, 111)
        self.assertFalse((self.root / "diagnostic-env-leaked").exists())
        self.assertEqual(self.encoders(), [])

    def test_diagnostic_filtered_adb_and_clean_duplicate_stop(self):
        self.env[DIAG_ENV] = DIAG_NONCE
        (self.root / "mode").write_text("usb-filtered")
        launcher = self.start()
        self.wait_encoder(launcher)
        duplicate = self.start()
        output = duplicate.communicate(timeout=5)[0]
        self.assertEqual(duplicate.returncode, 0)
        self.assertIn("VRFUSION_START status=already_running", output)
        assert_diagnostic(self, output)
        assert_diagnostic(self, self.assert_clean_stop(launcher))
        stop_result = self.stop()
        self.assertEqual(stop_result.returncode, 0)
        assert_diagnostic(self, stop_result.stdout)
        self.assertFalse((self.root / "diagnostic-env-leaked").exists())

    def test_duplicate_stop_and_foreign_encoder(self):
        # Same process name, different owner: the launcher must not kill it.
        foreign_path = self.root / "foreign"
        foreign_path.mkdir()
        foreign_exe = foreign_path / "ffmpeg.exe"
        shutil.copy2(self.root / "ffmpeg.exe", foreign_exe)
        foreign = subprocess.Popen([str(foreign_exe)], stdout=subprocess.DEVNULL, process_group=0)
        self.addCleanup(self.cleanup_process, foreign)
        launcher = self.start()
        self.wait_encoder(launcher)
        duplicate = self.start()
        self.assertIn("VRFUSION_START status=already_running", duplicate.communicate(timeout=5)[0])
        self.assertEqual(duplicate.returncode, 0)
        self.assertEqual(len(self.encoders()), 1)
        self.assertIn("127.0.0.1:6004", self.encoders()[0])
        ffmpeg_args = (self.root / "encoder-args").read_text().splitlines()
        self.assertEqual(ffmpeg_args[ffmpeg_args.index("-video_size") + 1], "2160x1080")
        self.assertEqual(ffmpeg_args[ffmpeg_args.index("-i") + 1], r"\\.\pipe\vrfusion_stream_sbs2160")
        self.assert_clean_stop(launcher)
        self.assertIsNone(foreign.poll())
        idle = self.stop()
        self.assertEqual(idle.returncode, 0)
        self.assertIn("VRFUSION_STOP status=idle", idle.stdout)
        log = (self.root / "adb.log").read_text()
        self.assertIn("extra_ip 192.0.2.99", log)
        self.assertIn("forward --remove tcp:6004", log)
        self.assertIn("forward --remove tcp:9552", log)
        self.assertNotIn("tcp:9550", log)

    def test_retry_wireless_matches_explicit_phone_only(self):
        (self.root / "mode").write_text("wifi")
        (self.root / "retry").touch()
        launcher = self.start("192.0.2.33")
        self.wait_encoder(launcher, 2)
        self.assertTrue(all(row.endswith("tcp://192.0.2.33:6004") for row in self.encoders()))
        self.assertIn("mock encoder failure", self.assert_clean_stop(launcher))
        log = (self.root / "adb.log").read_text()
        self.assertIn("connect 192.0.2.33:38587", log)
        self.assertIn("-s 192.0.2.33:38587 shell ", log)
        self.assertNotIn("192.0.2.88", log)
        self.assertNotIn("192.168.31.124", log)
        self.assertNotIn("forward", log)

    def test_usb_wlan_source_unknown_stops_before_transport(self):
        # ADB's USB transport does not carry the phone-to-PC UDP IMU stream.
        # Never guess its physical source from the loopback video endpoint,
        # or choose one of several reported addresses arbitrarily.
        for reply in ("", "inet 192.0.2.33/24\ninet 192.0.2.44/24\n"):
            with self.subTest(reply=reply):
                (self.root / "adb-wifi").write_text(reply, encoding="ascii")
                launcher = self.start()
                output = launcher.communicate(timeout=12)[0]
                self.assertEqual(launcher.returncode, 1, output)
                self.assertIn("unavailableorambiguous", "".join(output.split()))
                self.assertFalse(self.imu.requests)
                self.assertFalse(self.display.requests)
                self.assertFalse(self.display.pc_lease_commands)
                self.assertEqual(self.encoders(), [])
        rows = (self.root / "adb.log").read_text().splitlines()
        self.assertEqual(rows, ["devices", "-s PHONE_USB shell ip -4 addr show wlan0"] * 2)

    def test_modern_status_after_legacy_renew_refusal_never_starts_encoder(self):
        # The first unknown command response looks old, then GET_STAT proves
        # modern support; exact token refusal must stop before encoder start.
        self.display.pc_renew_replies=[b"STAT:YAW=0;DISPLAY_HZ=60\n",b"PC_SESSION:STALE\n"]
        launcher=self.start()
        output=launcher.communicate(timeout=15)[0]
        self.assertEqual(launcher.returncode,1,output)
        self.assertFalse(self.encoders())
        commands=self.display.pc_lease_commands
        self.assertEqual([x[0] for x in commands],[b"PC_RENEW",b"PC_RENEW",b"PC_STOP"])
        self.assertEqual(len({x[1] for x in commands}),1)
        log=(self.root/"adb.log").read_text()
        self.assertIn("forward --remove tcp:6004",log)
        self.assertIn("forward --remove tcp:9552",log)

    def test_modern_status_after_legacy_renew_reconfirmed(self):
        self.display.pc_renew_replies=[b"STAT:YAW=0;DISPLAY_HZ=60\n"]
        launcher=self.start()
        self.wait_encoder(launcher)
        self.assertGreaterEqual(len(self.display.pc_lease_commands),2)
        self.assertEqual([x[0] for x in self.display.pc_lease_commands[:2]],[b"PC_RENEW",b"PC_RENEW"])
        self.assertIsNotNone(self.display.pc_token)
        self.assert_clean_stop(launcher)
        self.assertIsNone(self.display.pc_token)
        self.assertEqual(self.display.pc_lease_commands[-1][0],b"PC_STOP")
        self.assertEqual(len({x[1] for x in self.display.pc_lease_commands}),1)

    def test_active_legacy_late_modern_status_stops_without_auto_rebind(self):
        self.display.pc_lease_supported=False
        launcher=self.start()
        self.wait_encoder(launcher)
        self.assertEqual([x[0] for x in self.display.pc_lease_commands],[b"PC_RENEW"])
        self.display.pc_lease_supported=True
        output=launcher.communicate(timeout=15)[0]
        self.assertEqual(launcher.returncode,1,output)
        self.assertEqual(len(self.encoders()),1)
        commands=self.display.pc_lease_commands
        self.assertEqual([x[0] for x in commands],[b"PC_RENEW",b"PC_STOP"])
        self.assertEqual(commands[0][1],commands[1][1])
        log=(self.root/"adb.log").read_text()
        self.assertIn("forward --remove tcp:6004",log)
        self.assertIn("forward --remove tcp:9552",log)

    def test_stop_during_startup(self):
        (self.root / "mode").write_text("usb-slow")
        self.env[DIAG_ENV] = DIAG_NONCE
        launcher = self.start()
        log = self.root / "adb.log"
        until = time.monotonic() + 8
        while not log.exists() and time.monotonic() < until:
            time.sleep(0.05)
        self.assertTrue(log.exists())
        assert_diagnostic(self, self.assert_clean_stop(launcher))
        self.assertEqual(self.encoders(), [])
        self.assertEqual(log.read_text().splitlines(), ["devices"])

    def test_rollback_of_only_created_forward(self):
        (self.root / "mode").write_text("usb-forward-conflict")
        launcher = self.start()
        output = launcher.communicate(timeout=8)[0]
        self.assertEqual(launcher.returncode, 1, output)
        self.assertEqual(self.encoders(), [])
        log = (self.root / "adb.log").read_text()
        self.assertIn("forward --remove tcp:6004", log)
        self.assertNotIn("forward --remove tcp:9552", log)
        self.assertEqual(list(self.root.glob("*.session*")), [])

    def test_no_implicit_network_device(self):
        (self.root / "mode").write_text("wifi")
        launcher = self.start()
        self.assertIn("No phone Wi-Fi address", launcher.communicate(timeout=8)[0])
        self.assertEqual(launcher.returncode, 1)
        self.assertEqual((self.root / "adb.log").read_text().splitlines(), ["devices"])


WINDOWS_CONTROL_PEER = r"""
param([ValidateSet('legacy','failed','timeout','delayed')][string]$Mode)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$hash = [Security.Cryptography.SHA256]::Create()
try {
    $key = [BitConverter]::ToString($hash.ComputeHash([Text.Encoding]::UTF8.GetBytes([IO.Path]::GetFullPath($root).ToUpperInvariant()))).Replace('-', '')
} finally { $hash.Dispose() }
$owner = [Threading.Mutex]::new($false, "VRFusion-Owner-$key")
if (!$owner.WaitOne(0)) { throw 'Fixture owner mutex unexpectedly held.' }
try {
    if ($Mode -eq 'legacy') {
        $state = Join-Path ([IO.Path]::GetTempPath()) "vrfusion-$key.session"
        $token = [Guid]::NewGuid().ToString('N')
        $request = "$state.$token.stop"
        [IO.File]::WriteAllText($state, $token)
        [IO.File]::WriteAllText((Join-Path $root 'peer.ready'), '')
        $clock = [Diagnostics.Stopwatch]::StartNew()
        while (![IO.File]::Exists($request) -and $clock.Elapsed.TotalSeconds -lt 12) { Start-Sleep -Milliseconds 50 }
        if (![IO.File]::Exists($request)) { throw 'Fixture never received the legacy Stop request.' }
        [IO.File]::Delete($state)
        [IO.File]::Delete($request)
    } else {
        $prefix = "Local\VRFusion-Session-$key"
        $stop = [Threading.EventWaitHandle]::new($false, [Threading.EventResetMode]::ManualReset, "$prefix-Stop")
        $stopped = [Threading.EventWaitHandle]::new($false, [Threading.EventResetMode]::ManualReset, "$prefix-Stopped")
        $failed = [Threading.EventWaitHandle]::new($false, [Threading.EventResetMode]::ManualReset, "$prefix-Failed")
        try {
            [IO.File]::WriteAllText((Join-Path $root 'peer.ready'), '')
            if (!$stop.WaitOne(10000)) { throw 'Fixture never received the Stop event.' }
            if ($Mode -eq 'failed') { [void]$failed.Set() }
            elseif ($Mode -eq 'delayed') { Start-Sleep -Seconds 16; [void]$stopped.Set() }
            else { Start-Sleep -Seconds 18 }
        } finally { $stop.Dispose(); $stopped.Dispose(); $failed.Dispose() }
    }
} finally { $owner.ReleaseMutex(); $owner.Dispose() }
"""


MOCK_ENCODER_CS = r"""
using System;
using System.IO;
using System.Diagnostics;
using System.Threading;
public class MockEncoder {
    public static void Main(string[] args) {
        File.WriteAllLines(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "encoder-args"), args);
        var path = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "encoder.pid");
        File.WriteAllText(path, Process.GetCurrentProcess().Id.ToString());
        // Observe audio-stop evidence at raw encoder entry, not after the test polls.
        if (File.Exists(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "audio.history"))) {
            File.AppendAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "encoder.audio-at-start"),
                (File.Exists(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "audio.stopped")) ? "stopped" : "not-stopped") + "\n");
        }
        File.AppendAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "encoder.history"),
            Process.GetCurrentProcess().Id.ToString() + "\t" +
            String.Join("\t", args) + "\n");
        Thread.Sleep(Timeout.Infinite);
    }
}
"""

MOCK_ADB_CS = r'''
using System;
using System.Diagnostics;
using System.IO;
using System.Threading;
public class MockAdb {
    public static void Main(string[] args) {
        var root = Path.GetFullPath(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, ".."));
        if (args.Length == 1 && args[0] == "pipe-holder") {
            Thread.Sleep(Timeout.Infinite);
            return;
        }
        var mode = File.ReadAllText(Path.Combine(root, "adb-mode"));
        if (Environment.GetEnvironmentVariable("VRFUSION_UI_DIAG_NONCE") != null)
            File.WriteAllText(Path.Combine(root, "diagnostic-env-leaked"), "");
        File.AppendAllText(Path.Combine(root, "adb-args"), String.Join("|", args) + "\n");
        bool listing = args.Length == 1 && args[0] == "devices";
        if (listing && mode == "slow-first-list") {
            var first = Path.Combine(root, "first-list");
            if (!File.Exists(first)) {
                File.WriteAllText(first, "1");
                Thread.Sleep(Timeout.Infinite);
            }
        }
        bool removal = args.Length == 5 && args[3] == "--remove";
        bool creating = args.Length == 6 && args[3] == "--no-rebind";
        if ((listing && mode == "hang-devices") || (removal && mode == "hang-cleanup" && args[4] == "tcp:6004")) {
            File.WriteAllText(Path.Combine(root, "adb-hang.pid"), Process.GetCurrentProcess().Id.ToString());
            Thread.Sleep(Timeout.Infinite);
        }
        if (creating && mode == "slow-forward" && args[4] == "tcp:6004") {
            File.WriteAllText(Path.Combine(root, "forward-started"), "1");
            Thread.Sleep(1500);
        }
        if (creating && mode == "inherit-pipe" && args[4] == "tcp:6004") {
            var start = new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, "pipe-holder");
            start.UseShellExecute = false;
            start.CreateNoWindow = true;
            using (var child = Process.Start(start)) {
                File.WriteAllText(Path.Combine(root, "adb-hang.pid"), child.Id.ToString());
            }
        }
        var forwardState = Path.Combine(root, "adb-forwards");
        if (args.Length == 2 && args[0] == "forward" && args[1] == "--list") {
            if (File.Exists(Path.Combine(root, "fixture-forward-list-fail"))) {
                Environment.Exit(7);
            }
            var hangOnce = Path.Combine(root, "fixture-forward-list-hang-once");
            if (File.Exists(hangOnce)) {
                File.Delete(hangOnce);
                File.WriteAllText(Path.Combine(root, "adb-hang.pid"), Process.GetCurrentProcess().Id.ToString());
                Thread.Sleep(Timeout.Infinite);
            }
            if (File.Exists(forwardState)) Console.Write(File.ReadAllText(forwardState));
            return;
        }
        if (creating) {
            File.AppendAllText(forwardState, args[1]+" "+args[4]+" "+args[5]+"\n");
            return;
        }
        if (removal) {
            var keep = new System.Collections.Generic.List<string>();
            if (File.Exists(forwardState)) {
                foreach (var row in File.ReadAllLines(forwardState)) {
                    var fields = row.Split(new char[]{' '}, StringSplitOptions.RemoveEmptyEntries);
                    if (fields.Length < 2 || fields[0] != args[1] || fields[1] != args[4]) keep.Add(row);
                }
            }
            File.WriteAllLines(forwardState, keep.ToArray());
            return;
        }
        if (args.Length==4 && args[2]=="shell" && args[3]=="ip -4 addr show wlan0") {
            string file=Path.Combine(root,"adb-wifi");
            Console.WriteLine(File.Exists(file) ? File.ReadAllText(file) : "    inet 192.0.2.33/24 scope global wlan0");
            return;
        }
        if (args.Length==4 && args[2]=="shell" && args[3]=="wm size") {
            string file=Path.Combine(root,"adb-display");
            Console.WriteLine(File.Exists(file) ? File.ReadAllText(file) : "Physical size: 1080x2400");
            return;
        }
        if (mode == "rotated-wireless") {
            if (listing) Console.WriteLine("List of devices attached\nMockUSB\tdevice" +
                (File.Exists(Path.Combine(root, "new-port")) ? "\n192.0.2.33:39501\tdevice" : ""));
            if (args.Length == 2 && args[0] == "mdns" && args[1] == "services")
                Console.WriteLine("adb-new _adb-tls-connect._tcp. 192.0.2.33:39501");
            if (args.Length == 2 && args[0] == "connect" && args[1] == "192.0.2.33:39501")
                File.WriteAllText(Path.Combine(root, "new-port"), "1");
        } else if (listing) {
            if (mode == "missing-selected") Console.WriteLine("List of devices attached\nOtherUSB\tdevice");
            else if (mode == "multiple-selected") Console.WriteLine("List of devices attached\nMockUSB\tdevice\nOtherUSB\tdevice\nemulator-5554\tdevice\n192.0.2.33:38587\tdevice");
            else Console.WriteLine("List of devices attached\nMockUSB\tdevice");
        }
    }
}
'''

MOCK_NATIVE_CS = r'''
using System;
using System.IO;
using System.Diagnostics;
using System.Threading;
public class MockNative {
    public static int Main(string[] args) {
        var root = Path.GetFullPath(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "..", ".."));
        int pid = Process.GetCurrentProcess().Id;
        if (args.Length==1 && args[0]=="--capabilities") {
            File.AppendAllText(Path.Combine(root,"native.probe"),"probe\n");
            if(File.ReadAllText(Path.Combine(root,"native-mode"))=="legacy") return 2;
            Console.WriteLine("GPU_NATIVE_CAPS:H264=1;HEVC=1"); return 0;
        }
        if (args.Length==1 && args[0]=="--native-sdr-contrast-capabilities") {
            if(File.ReadAllText(Path.Combine(root,"native-mode"))=="legacycontrast") return 2;
            Console.WriteLine("GPU_NATIVE_SDR_CONTRAST_CAPS:V1=1"); return 0;
        }
        if (args.Length==1 && args[0]=="--native-center-qp-capabilities") {
            if(File.ReadAllText(Path.Combine(root,"native-mode"))=="legacyqp") return 2;
            Console.WriteLine("GPU_NATIVE_CENTER_QP_CAPS:V1=1"); return 0;
        }
        if (args.Length==1 && args[0]=="--native10-capabilities") {
            File.AppendAllText(Path.Combine(root,"native.probe10"),"probe10\n");
            if(File.ReadAllText(Path.Combine(root,"native-mode"))=="legacy10") return 2;
            Console.WriteLine("GPU_NATIVE_10BIT_CAPS:SDR10=1;HDR10=1;HLG=1"); return 0;
        }
        if (args.Length==1 && args[0]=="--native-hdr10plus-capabilities") {
            File.AppendAllText(Path.Combine(root,"native.probeplus"),"probeplus\n");
            if(File.ReadAllText(Path.Combine(root,"native-mode"))=="legacyplus") return 2;
            if(File.ReadAllText(Path.Combine(root,"native-mode"))=="badplus") {
                Console.WriteLine("GPU_NATIVE_HDR10PLUS_CAPS:HDR10PLUS=1;EXTRA=1"); return 0;
            }
            Console.WriteLine("GPU_NATIVE_HDR10PLUS_CAPS:HDR10PLUS=1"); return 0;
        }
        if (args.Length==1 && args[0]=="--native-dovi-capabilities") {
            if(File.ReadAllText(Path.Combine(root,"native-mode"))=="legacydovi") return 2;
            Console.WriteLine("GPU_NATIVE_DOVI_CAPS:P81=1"); return 0;
        }
        if (args.Length==3 && args[0]=="--dovi-config") {
            double fps=Double.Parse(args[1],System.Globalization.CultureInfo.InvariantCulture);
            Console.WriteLine(fps>85 ? "GPU_NATIVE_DOVI_CONFIG:010010451000000000000000000000000000000000000000" : "GPU_NATIVE_DOVI_CONFIG:010010351000000000000000000000000000000000000000"); return 0;
        }
        File.AppendAllText(Path.Combine(root, "native.history"), pid + "\t" + String.Join("\t", args) + "\n");
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "networkfail-gated") {
            Console.WriteLine("GPU_NATIVE_ACTIVE generation=1 producer=1 epoch=2");
            Console.WriteLine("GPU_NATIVE_PROGRESS frames=120 fps=120.0 black=0");
            var gate=Path.Combine(root,"fixture-report-observed");
            var timer=Stopwatch.StartNew();
            while(!File.Exists(gate)&&timer.ElapsedMilliseconds<12000)Thread.Sleep(20);
            if(!File.Exists(gate)){Console.Error.WriteLine("GPU_NATIVE_FAILED: fixture report not observed");return 1;}
            File.WriteAllText(Path.Combine(root,"native-mode"),"ok");
            Console.Error.WriteLine("GPU_NATIVE_FAILED: connect SO_ERROR");return 1;
        }
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "networkfail") {
            File.WriteAllText(Path.Combine(root,"native-mode"),"ok");
            Console.Error.WriteLine("GPU_NATIVE_FAILED: connect SO_ERROR");
            Console.Error.WriteLine("fixture trailing cleanup diagnostic"); return 1;
        }
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "networkfail-legacy") {
            File.WriteAllText(Path.Combine(root,"native-mode"),"ok");
            Console.Error.WriteLine("connect SO_ERROR"); return 1;
        }
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "networkfail-lookalike") {
            Console.Error.WriteLine("connect SO_ERROR unexpected context"); return 1;
        }
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "power-fence") {
            Console.WriteLine("GPU_NATIVE_ACTIVE generation=1 producer=1 epoch=2");
            Console.Error.WriteLine("GPU_NATIVE_POWER_FENCE_V1 SLEEP_BIAS END_POWER");
            Console.Error.WriteLine("GPU_NATIVE_FAILED: native Windows sleep bias increased");
            return 1;
        }
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "power-clock-unknown") {
            Console.WriteLine("GPU_NATIVE_ACTIVE generation=1 producer=1 epoch=2");
            Console.Error.WriteLine("GPU_NATIVE_POWER_FENCE_V1 CLOCK_UNKNOWN END_POWER");
            Console.Error.WriteLine("GPU_NATIVE_FAILED: native Windows power-clock evidence unavailable or regressed");
            return 1;
        }
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "device-loss") {
            Console.WriteLine("GPU_NATIVE_ACTIVE generation=1 producer=1 epoch=2");
            Console.Error.WriteLine("GPU_NATIVE_DEVICE_LOSS_V1 202 END_DEVICE");
            Console.Error.WriteLine("GPU_NATIVE_FAILED: GPU device removed or reset [202:DEVICE_REMOVED]");
            return 1;
        }
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "adapter-mismatch") {
            Console.Error.WriteLine("GPU_NATIVE_ADAPTER_V1 201 END_ADAPTER");
            Console.Error.WriteLine("GPU_NATIVE_FAILED: matching NVIDIA adapter unavailable [201:ADAPTER_LUID_MISMATCH]");
            return 1;
        }
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "fail") {
            Console.Error.WriteLine("GPU_NATIVE_FAILED: fixture unsupported source"); return 1;
        }
        if (File.ReadAllText(Path.Combine(root,"native-mode")) == "stage") {
            Console.WriteLine("GPU_NATIVE_ACTIVE generation=ff producer=1 epoch=2 codec=h264");
            Console.Error.WriteLine("GPU_NATIVE_STAGE_V1 ff 2 99 1 100 1 2 3 6");
            Console.Error.WriteLine("GPU_NATIVE_AGE_DROPS_V1 ff 2 99 100 9 9 END_DROPS");
            Console.Error.WriteLine("GPU_NATIVE_RATE_V1 ff 2 99 2000 1000 2 250000 END_RATE");
            Console.WriteLine("GPU_NATIVE_RATE_V1 ff 2 1 2000 1000 2 250000 END_RATE");
            Console.WriteLine("GPU_NATIVE_RATE_V1 ff 2 1 2001 1000 2 250001 END_RATE");
            Console.WriteLine("GPU_NATIVE_AGE_DROPS_V1 ff 2 1 100 1 2 END_DROPS");
            Console.WriteLine("GPU_NATIVE_AGE_DROPS_V1 ff 2 1 101 1 3 END_DROPS");
            Console.WriteLine("GPU_NATIVE_STAGE_V1 ff 2 3 2 100 1 2 3 5");
            Console.WriteLine("GPU_NATIVE_STAGE_V1 ff 2 3 2 200 1 2 3 5");
            Console.WriteLine("GPU_NATIVE_EPOCH epoch=3 black=1");
            Console.WriteLine("GPU_NATIVE_STAGE_V1 ff 3 4 2 100 1 2 3 5");
            Console.WriteLine("GPU_NATIVE_AGE_DROPS_V1 ff 3 2 102 0 0 END_DROPS");
            Console.WriteLine("GPU_NATIVE_RATE_V1 ff 3 2 3000 1000 2 250000 END_RATE");
            Console.WriteLine("GPU_NATIVE_EPOCH epoch=4 black=0");
            Console.WriteLine("GPU_NATIVE_STAGE_V1 ff 4 5 2 200 1 2 3 5");
            Console.WriteLine("GPU_NATIVE_AGE_DROPS_V1 ff 4 2 103 0 0 END_DROPS");
            Console.WriteLine("GPU_NATIVE_RATE_V1 ff 4 2 4000 1000 3 375000 END_RATE");
        } else Console.WriteLine("GPU_NATIVE_ACTIVE generation=1 producer=1 epoch=2");
        Console.WriteLine("GPU_NATIVE_PROGRESS frames=120 fps=120.0 black=0");
        int index=Array.IndexOf(args,"--stop-file");
        if(index<0||index+1>=args.Length) return 2;
        while(!File.Exists(args[index+1])) Thread.Sleep(20);
        File.AppendAllText(Path.Combine(root,"native.stopped"),pid+"\n");
        return 0;
    }
}
'''

MOCK_AUDIO_CS = r"""
using System;
using System.IO;
using System.Diagnostics;
using System.Threading;
using System.Security.Cryptography;
using System.Text;
public class MockAudio {
    [System.Runtime.InteropServices.DllImport("kernel32.dll", CharSet=System.Runtime.InteropServices.CharSet.Unicode, SetLastError=true)]
    static extern Microsoft.Win32.SafeHandles.SafePipeHandle CreateFile(string path,uint access,uint share,IntPtr security,uint disposition,uint flags,IntPtr template);
    [System.Runtime.InteropServices.DllImport("kernel32.dll")]
    static extern ulong GetTickCount64();
    public static int Main(string[] args) {
        var root=Path.GetFullPath(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"..",".."));
        if(Environment.GetEnvironmentVariable("VRFUSION_UI_DIAG_NONCE")!=null)
            File.WriteAllText(Path.Combine(root,"audio-diagnostic-env-leaked"),"");
        int pipeIndex=Array.IndexOf(args,"--lease-pipe");if(pipeIndex<0)return 2;
        string token;
        string path=@"\\.\pipe\"+args[pipeIndex+1];
        // Generic write includes FILE_CREATE_PIPE_INSTANCE and must be denied.
        using(var broad=CreateFile(path,0xc0000000,0,IntPtr.Zero,3,0x00110000,IntPtr.Zero)) {
            int error=System.Runtime.InteropServices.Marshal.GetLastWin32Error();
            if(!broad.IsInvalid || error!=5)return 6;
        }
        using(var handle=CreateFile(path,0x0012008b,0,IntPtr.Zero,3,0x00110000,IntPtr.Zero)) {
            if(handle.IsInvalid)return 7;
            using(var pipe=new System.IO.Pipes.NamedPipeClientStream(System.IO.Pipes.PipeDirection.InOut,false,true,handle)) {
            var rules=pipe.GetAccessControl().GetAccessRules(true,true,typeof(System.Security.Principal.SecurityIdentifier));
            if(rules.Count!=1)return 9;
            var rule=(System.IO.Pipes.PipeAccessRule)rules[0];
            using(var identity=System.Security.Principal.WindowsIdentity.GetCurrent()) {
                if(rule.IdentityReference!=identity.User || rule.AccessControlType!=System.Security.AccessControl.AccessControlType.Allow || (int)rule.PipeAccessRights!=0x0012008b)return 9;
            }
            var bytes=new byte[33];int used=0;
            while(used<bytes.Length){int n=pipe.Read(bytes,used,bytes.Length-used);if(n==0)return 2;used+=n;}
            if(bytes[32]!=10)return 2;token=Encoding.ASCII.GetString(bytes,0,32);
            foreach(char c in token)if(!(c>='0'&&c<='9'||c>='a'&&c<='f'))return 2;
            pipe.WriteByte(1);pipe.Flush();
            }
        }
        using(var sha=SHA256.Create()) File.WriteAllText(Path.Combine(root,"audio.tokenhash"),BitConverter.ToString(sha.ComputeHash(Encoding.ASCII.GetBytes(token))).Replace("-","").ToLowerInvariant());
        File.AppendAllText(Path.Combine(root,"audio.history"),Process.GetCurrentProcess().Id+"\t"+String.Join("\t",args)+"\n");
        int parentIndex=Array.IndexOf(args,"--parent-pid"), timeIndex=Array.IndexOf(args,"--parent-filetime");
        if(parentIndex<0||timeIndex<0)return 3;
        using(var parent=Process.GetProcessById(Int32.Parse(args[parentIndex+1]))) {
            if(parent.StartTime.ToUniversalTime().ToFileTimeUtc()!=Int64.Parse(args[timeIndex+1]))return 4;
        }
        if(File.ReadAllText(Path.Combine(root,"audio-mode"))=="fail"){Console.Error.WriteLine("VRAUDIO_FAILED: fixture handshake rejected");return 1;}
        int playback=Array.IndexOf(args,"--playback-endpoint")>=0?1:0, mic=Array.IndexOf(args,"--mic")>=0?1:0;
        string route=Array.IndexOf(args,"--mic-render-endpoint")>=0?"explicit-render":"none";
        Console.WriteLine("VRAUDIO_CONNECTED desired_playback="+playback+" desired_mic="+mic+" mic_route="+route);
        Console.WriteLine("VRAUDIO_STATUS playback_actual="+playback+" mic_actual="+mic+" mic_channels="+mic+" tx_frames=480 rx_frames=480 dropped=0 mic_route="+route);
        if(Array.IndexOf(args,"--capture-clock-evidence")>=0){
            if(playback!=1||mic!=0||route!="none")return 10;
            Console.WriteLine("VRAUDIO_CAPTURE_CLOCK_V1 packets=10 pairs=6 unusable=1 no_delta=3 exact=1");
            Console.WriteLine("VRAUDIO_CAPTURE_CLOCK_TIMED_V1 "+GetTickCount64().ToString(System.Globalization.CultureInfo.InvariantCulture)+" 10 6 1 3 1");
        }
        if(Array.IndexOf(args,"--render-clock-evidence")>=0){
            if(playback!=0||mic!=1||route!="explicit-render")return 11;
            Console.WriteLine("VRAUDIO_RENDER_CLOCK_V1 10 6 1 3 1");
        }
        int index=Array.IndexOf(args,"--stop-file");if(index<0)return 5;
        while(!File.Exists(args[index+1]))Thread.Sleep(20);
        File.WriteAllText(Path.Combine(root,"audio.stopped"),"yes");return 0;
    }
}
"""

@unittest.skipUnless(sys.platform == "win32" and shutil.which("powershell.exe"), "requires Windows PowerShell")
class WindowsStop(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._fixture_dir = Path(tempfile.mkdtemp(prefix="vrfusion-mock-bin-")).resolve()
        cls._mock_encoder_exe = cls._fixture_dir / "ffmpeg.exe"
        cls._mock_adb_exe = cls._fixture_dir / "adb.exe"
        cls._mock_native_exe = cls._fixture_dir / "vrfusion_gpu_consumer.exe"
        cls._mock_audio_exe = cls._fixture_dir / "vrfusion_audio_bridge.exe"
        items = [
            ("mock.cs", MOCK_ENCODER_CS, cls._mock_encoder_exe),
            ("adb_mock.cs", MOCK_ADB_CS, cls._mock_adb_exe),
            ("native_mock.cs", MOCK_NATIVE_CS, cls._mock_native_exe),
            ("audio_mock.cs", MOCK_AUDIO_CS, cls._mock_audio_exe),
        ]
        lines = ["$ErrorActionPreference = 'Stop'"]
        for name, code, out_exe in items:
            src = cls._fixture_dir / name
            src.write_text(code, encoding="ascii")
            lines.append(f"Add-Type -OutputType ConsoleApplication -OutputAssembly '{out_exe}' -Path '{src}'")
        compiler = cls._fixture_dir / "compile_all.ps1"
        compiler.write_text("\n".join(lines) + "\n", encoding="ascii")
        subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-File", str(compiler)], check=True, timeout=60)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls._fixture_dir, ignore_errors=True)

    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="vrfusion stop fixture ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.launcher = self.root / LAUNCHER.name
        self.bat = self.root / "Stop_VR_Session.bat"
        self.display = FakeDisplayPeer()
        self.addCleanup(self.display.close)
        self.imu = FakeImuDriver()
        self.addCleanup(self.imu.close)
        self.launcher.write_text(LAUNCHER.read_text(encoding='utf-8').replace('$statusAddress = $PhoneAddress', "$statusAddress = '127.0.0.1'").replace('$statusPort = 9552', f'$statusPort = {self.display.port}').replace('$imuDriverPort = 9555', f'$imuDriverPort = {self.imu.port}'), encoding='utf-8')
        shutil.copyfile(POWER_FENCE,self.root/POWER_FENCE.name)
        for name in ("SteamVR_Render_Settings.cs","SteamVR_Render_Cap_Watchdog.ps1"):
            shutil.copyfile(LAUNCHER.with_name(name),self.root/name)
        shutil.copyfile(LAUNCHER.with_name(self.bat.name), self.bat)
        # Production runtime API is tested independently. The launcher's
        # exact lifecycle uses this isolated fixture instead of live SteamVR.
        (self.root / "SteamVR_Render_Cap.ps1").write_text(r"""
function Initialize-VrfusionRenderCapApiType {
    if (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'cold-warmup')) {
        $adbArgs=Join-Path $PSScriptRoot 'adb-args'
        if ((Test-Path -LiteralPath $adbArgs) -and ([IO.File]::ReadAllText($adbArgs).Contains('am start-foreground-service'))) { throw 'Phone started before managed precompile' }
        Add-Content -LiteralPath (Join-Path $PSScriptRoot 'render-warmup.history') -Value 'BEGIN'
        Start-Sleep -Seconds 9
        if ((Test-Path -LiteralPath $adbArgs) -and ([IO.File]::ReadAllText($adbArgs).Contains('am start-foreground-service'))) { throw 'Phone started during managed precompile' }
        Add-Content -LiteralPath (Join-Path $PSScriptRoot 'render-warmup.history') -Value 'END'
    }
}
function Get-RenderCapPaths {
    if (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'fixture-registration-unavailable')) { throw 'Fixture OpenVR registration unavailable.' }
    return @{Config='fixture';Journal='fixture'}
}
function Prepare-VrfusionRenderCapLease { }
function Start-VrfusionRenderCapLease([int]$Eye,[scriptblock]$Heartbeat,$ColdStartupClock=$null) {
    if (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'cold-render-delay')) {
        $clock=[Diagnostics.Stopwatch]::StartNew()
        while (!(Test-Cancelled) -and $clock.ElapsedMilliseconds -lt 10000) {
            if ($Heartbeat) { & $Heartbeat }
            Start-Sleep -Milliseconds 100
        }
    }
    Add-Content -LiteralPath (Join-Path $PSScriptRoot 'render-cap.history') -Value "START:$Eye"
    return @{Cap=$Eye}
}
function Test-VrfusionRenderCapLease($Lease) { }
function Stop-VrfusionRenderCapLease($Lease) {
    Add-Content -LiteralPath (Join-Path $PSScriptRoot 'render-cap.history') -Value "STOP:$($Lease.Cap)"
}
""",encoding="ascii")
        self.mock_launcher = self.root / "mock.ps1"
        self.mock_launcher.write_text(WRAPPER)
        self.encoder = self.root / "ffmpeg.exe"
        shutil.copy2(self._mock_encoder_exe, self.encoder)

    def install_adb_fixture(self, mode):
        adb_dir = self.root / "platform-tools"
        adb_dir.mkdir()
        (self.root / "adb-mode").write_text(mode)
        shutil.copy2(self._mock_adb_exe, adb_dir / "adb.exe")
        self.mock_launcher.write_text(WRAPPER.replace("-PhoneAddress $Phone", "-PhoneAddress $Phone -AdbSerial MockUSB"))

    def wait_adb_pid(self, launcher):
        until = time.monotonic() + 10
        pidfile = self.root / "adb-hang.pid"
        while time.monotonic() < until:
            if pidfile.exists() and (pid := pidfile.read_text().strip()).isdigit():
                return int(pid)
            if launcher.poll() is not None:
                self.fail(self._launcher_failure_output(launcher))
            time.sleep(0.02)
        self.fail("mock ADB did not reach blocked command")

    def shell(self, script, *args):
        return ["powershell.exe", "-NoProfile", "-NonInteractive", "-File", str(script), *args]

    def env(self, name):
        temp_path = self.root / name
        temp_path.mkdir(exist_ok=True)
        env = {**os.environ, "TEMP": str(temp_path), "TMP": str(temp_path)}
        for key in ("VRFUSION_PHONE_IP", "VRFUSION_PC_IP", "VRFUSION_ADB_SERIAL", "VRFUSION_STEAM_EXE"):
            env.pop(key, None)
        env.pop(DIAG_ENV, None)
        return env

    def stop(self, temp="stop"):
        return subprocess.run(
            ["cmd.exe", "/d", "/c", "call", str(self.bat)], cwd=self.root,
            env=self.env(temp), capture_output=True, text=True, timeout=65,
        )

    def start(self, slow=False, marker_port=None, diagnostic_nonce=None):
        env = self.env("start")
        if diagnostic_nonce is not None:
            env[DIAG_ENV] = diagnostic_nonce
        if slow:
            self.mock_launcher.write_text(WRAPPER.replace(
                "{ 'FakeSteamVR' }",
                "{ [IO.File]::WriteAllText((Join-Path (Split-Path -Parent $Path) 'starting'), ''); Start-Sleep -Seconds 3; 'FakeSteamVR' }",
            ))
        if marker_port is not None:
            shutil.copyfile(MARKER, self.root / MARKER.name)
            self.launcher.write_text(LAUNCHER.read_text(encoding="utf-8").replace(
                '$target = "tcp://$($PhoneAddress):6004"',
                f'$target = "tcp://127.0.0.1:{marker_port}"'
            ).replace('$statusAddress = $PhoneAddress', "$statusAddress = '127.0.0.1'").replace('$statusPort = 9552', f'$statusPort = {self.display.port}').replace('$imuDriverPort = 9555', f'$imuDriverPort = {self.imu.port}'), encoding="utf-8")
            self.mock_launcher.write_text(WRAPPER.replace(
                "-PhoneAddress $Phone", "-ExperimentalFrameMarker -PhoneAddress $Phone"
            ))
        launcher = subprocess.Popen(
            self.shell(self.mock_launcher, "-Path", str(self.launcher), "-Phone", "192.0.2.33"),
            env=env, cwd=self.root,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        self.addCleanup(self.cleanup_launcher, launcher)
        return launcher

    def _stop_fixture_children(self):
        # A failed/killed launcher may leave a fixture child holding its
        # inherited stdout pipe. Never wait unboundedly for that pipe or
        # terminate an unrelated reused PID. Stop only exact fixture paths
        # and validated per-fixture stop tokens recorded by the mock itself.
        import ctypes
        from ctypes import wintypes
        import json
        root=self.root.resolve()
        candidates={}
        def own_stop(value):
            if not isinstance(value,str):return
            path=Path(value).resolve()
            if path.is_relative_to(root) and path.suffix==".stop":
                try:path.touch()
                except OSError:pass
        for history,exe in (
            ("native.history",root/"tools/native_nvenc/vrfusion_gpu_consumer.exe"),
            ("audio.history",root/"tools/pc_audio/vrfusion_audio_bridge.exe"),
            ("encoder.history",root/"ffmpeg.exe"),
        ):
            file=root/history
            if not file.exists():continue
            for line in file.read_text(errors="replace").splitlines():
                parts=line.split("\t")
                if parts and parts[0].isdigit():candidates[int(parts[0])]=exe
                if "--stop-file" in parts:
                    ix=parts.index("--stop-file")
                    if ix+1<len(parts):own_stop(parts[ix+1])
        helper=root/"helper.history"
        if helper.exists():
            for line in helper.read_text(errors="replace").splitlines():
                try:own_stop(json.loads(line).get("--stop-file"))
                except (ValueError,TypeError):pass
        for filename,exe in (("encoder.pid",root/"ffmpeg.exe"),("adb-hang.pid",root/"platform-tools/adb.exe")):
            file=root/filename
            if file.exists():
                value=file.read_text(errors="replace").strip()
                if value.isdigit():candidates[int(value)]=exe
        if not candidates:return
        time.sleep(.15)
        api=ctypes.WinDLL("kernel32",use_last_error=True)
        api.OpenProcess.argtypes=[wintypes.DWORD,wintypes.BOOL,wintypes.DWORD]
        api.OpenProcess.restype=wintypes.HANDLE
        api.QueryFullProcessImageNameW.argtypes=[wintypes.HANDLE,wintypes.DWORD,wintypes.LPWSTR,ctypes.POINTER(wintypes.DWORD)]
        api.QueryFullProcessImageNameW.restype=wintypes.BOOL
        api.WaitForSingleObject.argtypes=[wintypes.HANDLE,wintypes.DWORD]
        api.WaitForSingleObject.restype=wintypes.DWORD
        api.TerminateProcess.argtypes=[wintypes.HANDLE,wintypes.UINT]
        api.TerminateProcess.restype=wintypes.BOOL
        api.CloseHandle.argtypes=[wintypes.HANDLE]
        for pid,expected in candidates.items():
            # PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE | PROCESS_TERMINATE
            handle=api.OpenProcess(0x00101001,False,pid)
            if not handle:continue
            try:
                if api.WaitForSingleObject(handle,0)!=258:continue
                buffer=ctypes.create_unicode_buffer(32768)
                length=wintypes.DWORD(len(buffer))
                if not api.QueryFullProcessImageNameW(handle,0,buffer,ctypes.byref(length)):continue
                try:matched=os.path.samefile(buffer.value,expected)
                except OSError:matched=False
                if not matched:continue
                api.TerminateProcess(handle,1)
                api.WaitForSingleObject(handle,1000)
            finally:api.CloseHandle(handle)

    def _launcher_failure_output(self,launcher):
        self._stop_fixture_children()
        try:return f"Launcher exit code: {launcher.returncode}\n"+launcher.communicate(timeout=5)[0]
        except subprocess.TimeoutExpired as e:
            partial=e.output or ""
            if isinstance(partial,bytes):partial=partial.decode(errors="replace")
            return f"Launcher exit code: {launcher.returncode}\n"+partial+"\nFixture launcher exited but stdout did not drain within five seconds."

    def cleanup_launcher(self, launcher):
        if launcher.poll() is None:
            subprocess.run(
                ["taskkill.exe", "/T", "/F", "/PID", str(launcher.pid)],
                capture_output=True, timeout=8, creationflags=subprocess.CREATE_NO_WINDOW,
            )
        self._stop_fixture_children()
        launcher.communicate(timeout=8)

    def wait_encoder_pid(self, launcher):
        # Initial launch includes ADB discovery/forwards, Android ownership,
        # display and codec preflight, each with its own production deadline.
        # Allow that bounded multi-stage startup; Stop latency is measured
        # separately once the encoder/blocked socket is actually present.
        until = time.monotonic() + 30
        pidfile = self.root / "encoder.pid"
        while time.monotonic() < until:
            if launcher.poll() is not None:
                self.fail(self._launcher_failure_output(launcher))
            if pidfile.exists() and (pid := pidfile.read_text().strip()).isdigit():
                return int(pid)
            time.sleep(0.05)
        self.fail("mock encoder did not start")

    def encoder_handle(self, pid):
        # Hold an actual Windows handle so PID reuse cannot affect the test or cleanup.
        import ctypes
        from ctypes import wintypes

        api = ctypes.WinDLL("kernel32", use_last_error=True)
        api.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        api.OpenProcess.restype = wintypes.HANDLE
        api.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
        api.WaitForSingleObject.restype = wintypes.DWORD
        api.TerminateProcess.argtypes = [wintypes.HANDLE, wintypes.UINT]
        api.CloseHandle.argtypes = [wintypes.HANDLE]
        handle = api.OpenProcess(0x00100001, False, pid)  # SYNCHRONIZE | PROCESS_TERMINATE
        self.assertTrue(handle, ctypes.get_last_error())

        def close():
            if api.WaitForSingleObject(handle, 0) == 258:
                api.TerminateProcess(handle, 1)
            api.CloseHandle(handle)

        self.addCleanup(close)
        return lambda millis: api.WaitForSingleObject(handle, millis) == 0


    def wait_encoder_history(self, launcher, count):
        path = self.root / "encoder.history"
        initial=count==1 and not path.exists() and not (self.root/"native.history").exists()
        until=time.monotonic()+(30 if initial else 12)
        while time.monotonic() < until:
            if launcher.poll() is not None:
                self.fail(self._launcher_failure_output(launcher))
            rows = path.read_text().splitlines() if path.exists() else []
            if len(rows) >= count:
                return [row.split("\t") for row in rows]
            time.sleep(0.05)
        self.fail(f"encoder did not make {count} launches")

    def encoder_rate(self, row):
        self.assertIn("-framerate", row)
        self.assertEqual(row[row.index("-framerate") + 1], "120")
        if "-vf" in row:
            return row[row.index("-vf") + 1].removeprefix("fps=")
        return row[row.index("-r") + 1]

    def test_auto_fps_follows_fractional_modes_and_keeps_same_session(self):
        self.install_adb_fixture("usb")
        self.display.set_rate("120.00001")
        launcher = self.start()
        initial = self.wait_encoder_history(launcher, 1)
        self.assertEqual(self.encoder_rate(initial[0]), "120")
        self.assertEqual(initial[0][initial[0].index("-g") + 1], "30")
        exits = [self.encoder_handle(int(initial[0][0]))]
        expected = ["120"]
        # Explicit quarter-GOP oracle: positive half ties round away from zero (90/4 = 22.5 -> 23).
        for measured, normalized, expected_gop in [
            ("60.000004", "60", "15"), ("90.000004", "90", "23"), ("75.5", "75.5", "19"),
            ("59.94", "59.94", "15"), ("120.00001", "120", "30")
        ]:
            self.display.set_rate(measured)
            expected.append(normalized)
            rows = self.wait_encoder_history(launcher, len(expected))
            self.assertEqual([self.encoder_rate(row) for row in rows], expected)
            self.assertTrue(exits[-1](3000), "old encoder still running after planned switch")
            exits.append(self.encoder_handle(int(rows[-1][0])))
            self.assertEqual(rows[-1][rows[-1].index("-g") + 1], expected_gop)
        # Malformed, legacy and unavailable replies retain the last good rate.
        for reply in [b"STAT:DISPLAY_HZ=60;DISPLAY_HZ=90\n",
                      b"STAT:DISPLAY_HZ=NaN\n", b"STAT:DISPLAY_HZ=60,0\n",
                      b"STAT:OTHER=90\n", None]:
            self.display.reply = reply
            before = len(self.display.requests)
            until = time.monotonic() + 4
            while len(self.display.requests) < before + 2 and time.monotonic() < until:
                time.sleep(0.05)
            self.assertGreaterEqual(len(self.display.requests), before + 2)
            self.assertEqual(len(self.wait_encoder_history(launcher, len(expected))), len(expected))
        # Frame process changes must not repeat phone/ADB setup.
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5), 0)
        self.assertTrue(exits[-1](1000))
        rows = (self.root / "adb-args").read_text().splitlines()
        self.assertEqual(sum("|shell|" in row and "am start" in row for row in rows), 1)
        self.assertTrue(any("am start --user 0" in row and "start-foreground-service --user 0" in row for row in rows))
        self.assertEqual(sum("|--no-rebind|" in row for row in rows), 2)
        self.assertEqual(sum("|--remove|" in row for row in rows), 2)

    def test_initial_rate_and_numeric_cap_without_input_relabel(self):
        self.install_adb_fixture("usb")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"fps":89.9}', encoding="ascii")
        self.display.set_rate("60")
        launcher = self.start()
        rows = self.wait_encoder_history(launcher, 1)
        self.assertEqual(self.encoder_rate(rows[0]), "60")
        first = self.encoder_handle(int(rows[0][0]))
        self.display.set_rate("144")
        rows = self.wait_encoder_history(launcher, 2)
        self.assertEqual(len(rows), 2)
        self.assertEqual(self.encoder_rate(rows[-1]), "89.9")
        self.assertTrue(first(3000))
        last = self.encoder_handle(int(rows[-1][0]))
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5), 0)
        self.assertTrue(last(0))

    def install_native_fixture(self, mode):
        helper = self.root / "tools" / "native_nvenc" / "vrfusion_gpu_consumer.exe"
        helper.parent.mkdir(parents=True)
        (self.root / "native-mode").write_text(mode, encoding="ascii")
        shutil.copy2(self._mock_native_exe, helper)
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"hevc","fps":120,"bitrate_mbps":50}', encoding="ascii")

    def wait_native_history(self, launcher, count, timeout=None):
        path = self.root / "native.history"
        initial=count==1 and not path.exists() and not (self.root/"encoder.history").exists()
        until=time.monotonic()+(timeout if timeout is not None else (30 if initial else 12))
        while time.monotonic() < until:
            if launcher.poll() is not None:
                self.fail(self._launcher_failure_output(launcher))
            rows = path.read_text().splitlines() if path.exists() else []
            if len(rows) >= count:
                return [row.split("\t") for row in rows]
            time.sleep(.05)
        self.fail(f"native helper did not make {count} launches")

    def test_decoder_guard_blocks_explicit_unsupported_before_encoder(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        config = self.root / "vrfusion_stream_cfg.json"
        original = config.read_bytes()
        self.display.reply = b"STAT:DISPLAY_HZ=60;HEVC_DECODE=0;H264_DECODE=1\n"
        launcher = self.start()
        self.assertEqual(launcher.wait(timeout=15), 1)
        self.assertFalse((self.root / "native.history").exists())
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertEqual(config.read_bytes(), original)
        # Windows PowerShell may wrap even inside a word after a long path.
        expected = "Selected phone reports no compatible hardware decoder for hevc at 2160x1080."
        self.assertIn("".join(expected.split()), "".join(launcher.stdout.read().split()))
        rows = (self.root / "adb-args").read_text().splitlines()
        self.assertEqual(sum("|--remove|" in row for row in rows), 2)

    def test_decoder_guard_late_negative_stops_owned_native_and_no_fallback(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        self.display.reply = b"STAT:DISPLAY_HZ=60;HEVC_DECODE=1;H264_DECODE=1\n"
        launcher = self.start()
        first = self.wait_native_history(launcher, 1)[0]
        wait = self.encoder_handle(int(first[0]))
        token = Path(first[first.index("--stop-file")+1])
        self.display.reply = b"STAT:DISPLAY_HZ=60;HEVC_DECODE=0;H264_DECODE=1\n"
        self.assertEqual(launcher.wait(timeout=12), 1)
        self.assertTrue(wait(1000))
        self.assertFalse(token.exists())
        self.assertEqual((self.root / "native.stopped").read_text().strip(), first[0])
        self.assertFalse((self.root / "encoder.history").exists())
        # Windows PowerShell may wrap even inside a word after a long path.
        expected = "Selected phone reports no compatible hardware decoder for hevc at 2160x1080."
        self.assertIn("".join(expected.split()), "".join(launcher.stdout.read().split()))

    def test_sdr_contrast_explicit_native_and_no_fallback(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("fail")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"h264","fps":60,"bitrate_mbps":30}', encoding="ascii")
        self.display.reply = b"STAT:DISPLAY_HZ=60;H264_DECODE=1\n"
        self.mock_launcher.write_text(WRAPPER.replace("-PhoneAddress $Phone","-ExperimentalSdrContrastPercent 20 -PhoneAddress $Phone"))
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=25),1)
        native=(self.root / "native.history").read_text().splitlines()
        self.assertEqual(len(native),1)
        self.assertIn("--experimental-sdr-contrast-percent",native[0])
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertIn("Nofallbackallowed","".join(launcher.stdout.read().split()))

    def test_center_qp_explicit_native_and_no_fallback(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("fail")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"h264","fps":60,"bitrate_mbps":30}', encoding="ascii")
        self.display.reply = b"STAT:DISPLAY_HZ=60;H264_DECODE=1\n"
        self.mock_launcher.write_text(WRAPPER.replace("-PhoneAddress $Phone","-ExperimentalCenterQp -PhoneAddress $Phone"))
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=25),1)
        native=(self.root / "native.history").read_text().splitlines()
        self.assertEqual(len(native),1)
        self.assertIn("--experimental-center-qp",native[0])
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertIn("Nofallbackallowed","".join(launcher.stdout.read().split()))

    def test_center_qp_old_helper_rejected_before_stream(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("legacyqp")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"h264","fps":60,"bitrate_mbps":30}', encoding="ascii")
        self.mock_launcher.write_text(WRAPPER.replace("-PhoneAddress $Phone","-ExperimentalCenterQp -PhoneAddress $Phone"))
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=15),1)
        self.assertFalse((self.root / "native.history").exists())
        self.assertFalse((self.root / "encoder.history").exists())

    def test_h264_native_requires_both_capabilities_and_keeps_rate(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        config = self.root / "vrfusion_stream_cfg.json"
        config.write_text('{"codec":"h264","fps":120,"bitrate_mbps":50}', encoding="ascii")
        self.display.reply = b"STAT:DISPLAY_HZ=60;H264_DECODE=1;HEVC_DECODE=0\n"
        self.display.codec_intent_requested = True  # stale intent from previous HDR10+ session
        launcher = self.start()
        first = self.wait_native_history(launcher, 1)[0]
        self.assertEqual(self.display.codec_commands, [b"CODEC H264\n"])
        self.assertFalse(self.display.codec_intent_requested)
        self.assertEqual(first[first.index("--codec")+1], "h264")
        self.assertEqual(first[first.index("--fps")+1], "60")
        self.assertEqual((self.root / "native.probe").read_text().splitlines(), ["probe"])
        self.assertFalse((self.root / "encoder.history").exists())
        first_exit = self.encoder_handle(int(first[0]))
        self.display.reply = b"STAT:DISPLAY_HZ=59.94;H264_DECODE=1;HEVC_DECODE=0\n"
        second = self.wait_native_history(launcher, 2)[1]
        self.assertEqual(second[second.index("--codec")+1], "h264")
        self.assertEqual(second[second.index("--fps")+1], "59.94")
        self.assertTrue(first_exit(1000))
        self.assertEqual((self.root / "native.probe").read_text().splitlines(), ["probe"])
        last_exit = self.encoder_handle(int(second[0]))
        stopped = self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(last_exit(1000))
        self.assertFalse((self.root / "encoder.history").exists())

    def test_h264_native_old_helper_keeps_existing_ffmpeg_codec(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("legacy")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"h264","fps":120,"bitrate_mbps":50}', encoding="ascii")
        self.display.reply = b"STAT:DISPLAY_HZ=60;H264_DECODE=1\n"
        launcher = self.start()
        first = self.wait_encoder_history(launcher, 1)[0]
        self.assertEqual(first[first.index("-c:v")+1], "h264_nvenc")
        self.assertEqual(self.encoder_rate(first), "60")
        self.assertEqual((self.root / "native.probe").read_text().splitlines(), ["probe"])
        self.assertFalse((self.root / "native.history").exists())
        wait = self.encoder_handle(int(first[0]))
        stopped = self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(wait(1000))

    def test_h264_native_unknown_phone_preserves_raw_until_positive(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"h264","fps":120,"bitrate_mbps":50}', encoding="ascii")
        self.display.reply = b"STAT:DISPLAY_HZ=60\n"
        launcher = self.start()
        first = self.wait_encoder_history(launcher,1)[0]
        self.assertEqual(first[first.index("-c:v")+1], "h264_nvenc")
        self.assertFalse((self.root / "native.history").exists())
        first_exit = self.encoder_handle(int(first[0]))
        self.display.reply = b"STAT:DISPLAY_HZ=60;H264_DECODE=1\n"
        native = self.wait_native_history(launcher,1)[0]
        self.assertEqual(native[native.index("--codec")+1], "h264")
        self.assertEqual(native[native.index("--fps")+1], "60")
        self.assertTrue(first_exit(1000))
        wait = self.encoder_handle(int(native[0]))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(wait(1000))

    def test_h264_native_failure_preserves_raw_h264_once(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("fail")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"h264","fps":120,"bitrate_mbps":50}', encoding="ascii")
        self.display.reply = b"STAT:DISPLAY_HZ=60;H264_DECODE=1\n"
        launcher = self.start()
        native = self.wait_native_history(launcher,1)[0]
        self.assertEqual(native[native.index("--codec")+1], "h264")
        first = self.wait_encoder_history(launcher,1)[0]
        self.assertEqual(first[first.index("-c:v")+1], "h264_nvenc")
        self.assertEqual(self.encoder_rate(first), "60")
        first_exit=self.encoder_handle(int(first[0]))
        self.display.reply = b"STAT:DISPLAY_HZ=90;H264_DECODE=1\n"
        second=self.wait_encoder_history(launcher,2)[1]
        self.assertEqual(second[second.index("-c:v")+1], "h264_nvenc")
        self.assertEqual(self.encoder_rate(second),"90")
        self.assertTrue(first_exit(1000))
        self.assertEqual(len(self.wait_native_history(launcher,1)),1)
        wait=self.encoder_handle(int(second[0]))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(wait(1000))

    def test_native_main10_all_modes_exact_rates_and_codec_intent(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        config=self.root / "vrfusion_stream_cfg.json"
        count=0
        for mode, flag, refresh, capabilities in (
                ("hevc10","sdr10","60","HEVC_MAIN10=1;HEVC_DECODE=0"),
                ("hevc_hdr10","hdr10","120","HEVC_MAIN10=1;HDR_TYPES=2;HEVC_DECODE=0"),
                ("hevc_hlg","hlg","59.94","HEVC_MAIN10=1;HDR_TYPES=3;HEVC_DECODE=0")):
            config.write_text('{"codec":"'+mode+'","fps":120,"bitrate_mbps":50}',encoding="ascii")
            self.display.codec_intent_requested=True
            self.display.reply=f"STAT:DISPLAY_HZ={refresh};{capabilities}\n".encode("ascii")
            launcher=self.start()
            count+=1
            row=self.wait_native_history(launcher,count)[-1]
            self.assertEqual(row[row.index("--hdr")+1],flag)
            self.assertEqual(row[row.index("--fps")+1],refresh)
            self.assertNotIn("--codec",row)
            self.assertEqual(self.display.codec_commands[-1],b"CODEC HEVC\n")
            self.assertFalse(self.display.codec_intent_requested)
            previous=self.encoder_handle(int(row[0]))
            if mode=="hevc10":
                self.display.reply=f"STAT:DISPLAY_HZ=59.94;{capabilities}\n".encode("ascii")
                count+=1
                row=self.wait_native_history(launcher,count)[-1]
                self.assertEqual(row[row.index("--hdr")+1],flag)
                self.assertEqual(row[row.index("--fps")+1],"59.94")
                self.assertTrue(previous(1000))
                previous=self.encoder_handle(int(row[0]))
            stopped=self.stop()
            self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
            self.assertEqual(launcher.wait(timeout=5),0)
            self.assertTrue(previous(1000))
            self.assertFalse((self.root / "encoder.history").exists())
        self.assertEqual((self.root / "native.probe10").read_text().splitlines(),["probe10"]*3)
        self.assertFalse((self.root / "native.probe").exists())

    def test_native_main10_legacy_helper_preserves_hdr10_raw(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("legacy10")
        config=self.root / "vrfusion_stream_cfg.json"
        config.write_text('{"codec":"hevc_hdr10","fps":120,"bitrate_mbps":50}',encoding="ascii")
        self.display.reply=b"STAT:DISPLAY_HZ=60;HEVC_MAIN10=1;HDR_TYPES=2;HEVC_DECODE=0\n"
        launcher=self.start()
        row=self.wait_encoder_history(launcher,1)[0]
        self.assertEqual(row[row.index("-c:v")+1],"hevc_nvenc")
        self.assertEqual(row[row.index("-pix_fmt")+1],"p010le")
        self.assertEqual(row[row.index("-profile:v")+1],"main10")
        self.assertEqual(row[row.index("-color_trc")+1],"smpte2084")
        self.assertIn("fps=60",row[row.index("-vf")+1])
        self.assertIn("zscale",row[row.index("-vf")+1])
        self.assertFalse((self.root / "native.history").exists())
        self.assertEqual((self.root / "native.probe10").read_text().splitlines(),["probe10"])
        wait=self.encoder_handle(int(row[0]))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(wait(1000))

    def test_native_main10_failure_keeps_hlg_raw(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("fail")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"hevc_hlg","fps":120,"bitrate_mbps":50}',encoding="ascii")
        self.display.reply=b"STAT:DISPLAY_HZ=60;HEVC_MAIN10=1;HDR_TYPES=3\n"
        launcher=self.start()
        native=self.wait_native_history(launcher,1)[0]
        self.assertEqual(native[native.index("--hdr")+1],"hlg")
        row=self.wait_encoder_history(launcher,1)[0]
        self.assertEqual(row[row.index("-pix_fmt")+1],"p010le")
        self.assertEqual(row[row.index("-color_trc")+1],"arib-std-b67")
        first_exit=self.encoder_handle(int(row[0]))
        self.display.reply=b"STAT:DISPLAY_HZ=90;HEVC_MAIN10=1;HDR_TYPES=3\n"
        next_row=self.wait_encoder_history(launcher,2)[1]
        self.assertEqual(next_row[next_row.index("-color_trc")+1],"arib-std-b67")
        self.assertTrue(first_exit(1000))
        self.assertEqual(len(self.wait_native_history(launcher,1)),1)
        wait=self.encoder_handle(int(next_row[0]))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(wait(1000))

    def test_linked_scale_and_applied_camera_switch_only_owned_encoder(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        self.imu.display_supported=True
        self.imu.camera_available=False
        # A requested camera with no available Kinect must not force a raw
        # launch. The selected phone's saved shift and scaled render cap do
        # apply before the first encoder starts.
        self.display.reply=b"STAT:DISPLAY_HZ=120;RENDER_SCALE_PERCENT=70;IPD_SHIFT=-25;CAM_MODE=2\n"
        launcher=self.start()
        first=self.wait_native_history(launcher,1)[0]
        self.assertEqual(self.imu.shift,-25)
        self.assertEqual(self.imu.camera_mode,0)
        self.assertEqual((self.root/"render-cap.history").read_text().splitlines(),["START:756"])
        first_exit=self.encoder_handle(int(first[0]))
        time.sleep(1.0)
        self.assertFalse((self.root/"encoder.history").exists())
        self.assertEqual(len(self.wait_native_history(launcher,1)),1)
        # Driver applies an explicit mode, even while the first fresh camera
        # frame has yet to arrive. Leave the VR/IMU session active.
        self.imu.camera_available=True
        self.imu.camera_mode=2
        raw=self.wait_encoder_history(launcher,1)[0]
        self.assertTrue(first_exit(1000))
        self.assertEqual(self.encoder_rate(raw),"120")
        raw_exit=self.encoder_handle(int(raw[0]))
        self.imu.camera_ready=True
        time.sleep(.5)
        self.assertEqual(len(self.wait_encoder_history(launcher,1)),1)
        self.imu.camera_mode=0
        self.imu.camera_ready=False
        second=self.wait_native_history(launcher,2)[1]
        self.assertTrue(raw_exit(1000))
        self.assertEqual(second[second.index("--fps")+1],"120")
        last_exit=self.encoder_handle(int(second[0]))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(last_exit(1000))
        self.assertEqual((self.root/"render-cap.history").read_text().splitlines(),["START:756","STOP:756"])
        self.assertEqual(sum(r.startswith("BIND_IMU_SESSION ") for r in self.imu.requests),1)
        self.assertEqual(sum(r.startswith("UNBIND_IMU_SESSION ") for r in self.imu.requests),1)
        self.assertEqual(sum("|shell|" in row and "am start" in row for row in (self.root/"adb-args").read_text().splitlines()),1)

    def test_native_all_display_rates_restart_only_consumer(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        # A 60-Hz phone should select the native GPU path from initial start,
        # not allocate/start a temporary raw FFmpeg encoder first.
        self.display.set_rate("60.000004")
        launcher = self.start()
        first = self.wait_native_history(launcher, 1)[0]
        self.assertEqual(first[first.index("--host")+1], "127.0.0.1")
        self.assertEqual(first[first.index("--port")+1], "6004")
        self.assertEqual(first[first.index("--fps")+1], "60")
        self.assertEqual(first[first.index("--bitrate")+1], "50")
        self.assertNotIn("--seconds", first)
        self.assertNotIn("--codec", first)
        self.assertFalse((self.root / "native.probe").exists())
        rows = [first]
        exits = [self.encoder_handle(int(first[0]))]
        tokens = [Path(first[first.index("--stop-file")+1])]
        expected = ["60"]
        for measured, normalized in [("59.94","59.94"),("120.000004","120"),("90","90"),("75.5","75.5"),("60","60"),("120","120")]:
            self.display.set_rate(measured)
            expected.append(normalized)
            rows = self.wait_native_history(launcher, len(expected))
            self.assertEqual([row[row.index("--fps")+1] for row in rows], expected)
            self.assertTrue(exits[-1](1000), "old native helper not stopped before replacement")
            self.assertFalse(tokens[-1].exists())
            exits.append(self.encoder_handle(int(rows[-1][0])))
            tokens.append(Path(rows[-1][rows[-1].index("--stop-file")+1]))
            self.assertFalse((self.root / "encoder.history").exists(), "raw pipeline launched on supported display rate")
        self.assertEqual(len(set(tokens)), len(tokens))
        self.assertEqual(len(set(row[0] for row in rows)), len(rows))
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5), 0)
        self.assertTrue(exits[-1](1000))
        self.assertFalse(tokens[-1].exists())
        self.assertEqual((self.root / "native.stopped").read_text().splitlines(), [row[0] for row in rows])
        self.assertEqual(sum("|shell|" in row and "am start" in row for row in (self.root / "adb-args").read_text().splitlines()), 1)

    def test_native_waits_for_confirmed_display_and_uses_actual_rate(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        self.display.reply = b"STAT:OTHER=90\n"
        launcher = self.start()
        raw = self.wait_encoder_history(launcher, 1)[0]
        self.assertEqual(self.encoder_rate(raw), "60")
        self.assertFalse((self.root / "native.history").exists(), "unknown display falsely selected native")
        raw_exit = self.encoder_handle(int(raw[0]))
        self.display.set_rate("59.94")
        native = self.wait_native_history(launcher, 1)[0]
        self.assertEqual(native[native.index("--fps")+1], "59.94")
        self.assertTrue(raw_exit(1000))
        native_exit = self.encoder_handle(int(native[0]))
        # Native mock records its PID before the parent finishes starting
        # the process. Wait for one post-launch status poll before injecting
        # malformed telemetry, rather than assuming process-start timing.
        before=len(self.display.requests)
        until=time.monotonic()+6
        while len(self.display.requests)==before and time.monotonic()<until:
            if launcher.poll() is not None:self.fail(self._launcher_failure_output(launcher))
            time.sleep(.05)
        self.assertGreater(len(self.display.requests),before,"launcher did not enter the native polling loop")
        self.display.reply = b"STAT:DISPLAY_HZ=NaN\n"
        before=len(self.display.requests)
        until=time.monotonic()+6
        while len(self.display.requests)<before+2 and time.monotonic()<until:
            if launcher.poll() is not None:self.fail(self._launcher_failure_output(launcher))
            time.sleep(.05)
        self.assertGreaterEqual(len(self.display.requests),before+2)
        self.assertEqual(len(self.wait_native_history(launcher,1)),1)
        self.assertEqual(len(self.wait_encoder_history(launcher,1)),1)
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(native_exit(1000))

    def test_native_uses_configured_fractional_cap(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"hevc","fps":75.5,"bitrate_mbps":50}', encoding="ascii")
        self.display.set_rate("144")
        launcher = self.start()
        first = self.wait_native_history(launcher, 1)[0]
        self.assertEqual(first[first.index("--fps")+1], "75.5")
        wait = self.encoder_handle(int(first[0]))
        self.assertFalse((self.root / "encoder.history").exists())
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(wait(1000))

    def test_native_transient_old_error_recovers_after_real_backoff(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("networkfail")
        self.display.set_rate("120")
        launcher=self.start()
        first=self.wait_native_history(launcher,1)[0]
        observed=time.monotonic()
        raw=self.wait_encoder_history(launcher,1)[0]
        raw_exit=self.encoder_handle(int(raw[0]))
        recovered=self.wait_native_history(launcher,2,timeout=27)[-1]
        self.assertGreaterEqual(time.monotonic()-observed,14)
        # Windows can reuse a numeric PID after the failed helper exits.
        # Each actual mock launch records its own unique owned stop token.
        first_stop=Path(first[first.index("--stop-file")+1])
        recovered_stop=Path(recovered[recovered.index("--stop-file")+1])
        self.assertNotEqual(first_stop,recovered_stop)
        self.assertFalse(first_stop.exists())
        self.assertTrue(raw_exit(1000))
        native_exit=self.encoder_handle(int(recovered[0]))
        self.assertEqual(self.stop().returncode,0)
        self.assertTrue(native_exit(1000))
        self.assertEqual(launcher.wait(timeout=10),0)
        self.assertFalse(recovered_stop.exists())
        self.assertEqual(len((self.root/"native.history").read_text().splitlines()),2)
        self.assertEqual((self.root/"native.stopped").read_text().splitlines(),[recovered[0]])
        warning="".join(launcher.stdout.read().split())
        self.assertIn("".join("transient network error (GPU_NATIVE_FAILED: connect SO_ERROR)".split()),warning)
        self.assertNotIn("fixturetrailingcleanupdiagnostic",warning)

    def test_owned_native_stage_forwarding_and_clear(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("stage")
        self.display.set_rate("120")
        launcher = self.start()
        self.wait_native_history(launcher, 1)
        time.sleep(1.0)
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5), 0)
        output = launcher.stdout.read()
        events = [line.strip() for line in output.splitlines() if line.strip().startswith("VRFUSION_STAGE_")]
        self.assertIn("VRFUSION_STAGE_OWNER_V1 ff 2", events)
        self.assertEqual([x for x in events if x.startswith("VRFUSION_STAGE_V1 ")],
                         ["VRFUSION_STAGE_V1 ff 2 3 2 100 1 2 3 5", "VRFUSION_STAGE_V1 ff 4 5 2 200 1 2 3 5"])
        self.assertIn("VRFUSION_STAGE_EPOCH_V1 ff 3", events)
        self.assertEqual([x for x in events if x.startswith("VRFUSION_STAGE_AGE_DROPS_V1 ")],
                         ["VRFUSION_STAGE_AGE_DROPS_V1 ff 2 1 100 1 2 END_DROPS", "VRFUSION_STAGE_AGE_DROPS_V1 ff 4 2 103 0 0 END_DROPS"])
        self.assertEqual([x for x in events if x.startswith("VRFUSION_STAGE_RATE_V1 ")],
                         ["VRFUSION_STAGE_RATE_V1 ff 2 1 2000 1000 2 250000 END_RATE", "VRFUSION_STAGE_RATE_V1 ff 4 2 4000 1000 3 375000 END_RATE"])
        self.assertEqual(events[-1], "VRFUSION_STAGE_CLEAR_V1")

    def test_native_adapter_failure_forwarded_only_for_owned_failed_attempt(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("adapter-mismatch")
        self.display.set_rate("120")
        launcher=self.start()
        self.wait_native_history(launcher,1)
        self.wait_encoder_history(launcher,1)
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        lines=[line.strip() for line in launcher.stdout.read().splitlines() if line.startswith("VRFUSION_ADAPTER_")]
        self.assertEqual(lines,["VRFUSION_ADAPTER_V1 1 0 END_ADAPTER","VRFUSION_ADAPTER_V1 2 201 END_ADAPTER"])

    def test_native_confirmed_device_loss_stops_without_fallback(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("device-loss")
        self.display.set_rate("120")
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        output=launcher.communicate(timeout=30)[0]
        self.assertEqual(launcher.returncode,1,output)
        assert_diagnostic(self,output,202)
        self.assertTrue((self.root/"native.history").exists())
        self.assertFalse((self.root/"encoder.history").exists(),output)

    def test_native_power_fence_stops_without_fallback_or_gpu_diagnosis(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("power-fence")
        self.display.set_rate("120")
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        output=launcher.communicate(timeout=30)[0]
        self.assertEqual(launcher.returncode,1,output)
        assert_diagnostic(self,output,112)  # not DEVICE_REMOVED
        self.assertTrue((self.root/"native.history").exists())
        self.assertFalse((self.root/"encoder.history").exists(),output)

    def test_native_power_clock_unknown_has_distinct_diagnostic(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("power-clock-unknown")
        self.display.set_rate("120")
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        output=launcher.communicate(timeout=30)[0]
        self.assertEqual(launcher.returncode,1,output)
        assert_diagnostic(self,output,113)
        self.assertTrue((self.root/"native.history").exists())
        self.assertFalse((self.root/"encoder.history").exists(),output)

    def arm_fixture_power_transition(self, observation="SleepBiasIncreased"):
        # Only the isolated fixture replaces the actual observation; no production
        # environment hook, device sleep, SteamVR or audio capture is involved.
        self.assertIn(observation,("SleepBiasIncreased","Unavailable","ClockRegressed"))
        source=self.launcher.read_text(encoding="utf-8")
        boundary="$observation=$script:sessionPowerFence.Check()"
        self.assertEqual(source.count(boundary),1)
        self.launcher.write_text(source.replace(boundary,
            "if (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'fixture-power-retired')) { "
            "$observation=[VrfusionSessionPowerObservation]::"+observation+" } else { "+boundary+" }"),encoding="utf-8")

    def test_power_transition_during_forward_creation_removes_only_acknowledged_port(self):
        self.install_adb_fixture("slow-forward")
        self.arm_fixture_power_transition()
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        marker=self.root/"forward-started"
        deadline=time.monotonic()+15
        while not marker.exists() and time.monotonic()<deadline and launcher.poll() is None:time.sleep(.03)
        self.assertTrue(marker.exists())
        (self.root/"fixture-power-retired").touch()
        output=launcher.communicate(timeout=15)[0]
        self.assertEqual(launcher.returncode,1,output)
        self.assertIn("Windowssleepbiasincreased","".join(output.split()))
        assert_diagnostic(self,output,112)
        self.assertFalse((self.root/"encoder.history").exists())
        self.assertFalse(self.display.pc_lease_commands)
        self.assertFalse(self.imu.requests)
        rows=(self.root/"adb-args").read_text().splitlines()
        self.assertEqual([row for row in rows if "|forward|" in row],[
            "-s|MockUSB|forward|--no-rebind|tcp:6004|tcp:6004",
            "-s|MockUSB|forward|--remove|tcp:6004",
        ])

    def test_raw_clock_unknown_stops_owned_stream_with_distinct_diagnostic(self):
        self.arm_fixture_power_transition("ClockRegressed")
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        rows=self.wait_encoder_history(launcher,1)
        encoder_exited=self.encoder_handle(int(rows[0][0]))
        (self.root/"fixture-power-retired").touch()
        output=launcher.communicate(timeout=30)[0]
        self.assertEqual(launcher.returncode,1,output)
        assert_diagnostic(self,output,113)
        self.assertTrue(encoder_exited(1000))
        self.assertEqual(len((self.root/"encoder.history").read_text().splitlines()),1)
        self.assertIsNone(self.display.pc_token)
        self.assertIsNone(self.imu.bound)

    def test_raw_session_power_fence_retires_owned_video_audio_and_leases(self):
        self.install_audio_fixture()
        self.arm_fixture_power_transition()
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        rows=self.wait_encoder_history(launcher,1)
        encoder_exited=self.encoder_handle(int(rows[0][0]))
        bind=[r.split() for r in self.imu.requests if r.startswith("BIND_IMU_SESSION ")]
        self.assertEqual(len(bind),1)
        token=self.display.pc_token
        self.assertIsNotNone(token)
        (self.root/"fixture-power-retired").touch()
        output=launcher.communicate(timeout=30)[0]
        self.assertEqual(launcher.returncode,1,output)
        self.assertIn("Windowssleepbiasincreased","".join(output.split()))
        # Owned audio retirement emits exactly one authenticated age clear,
        # independently of the terminal power-fence diagnostic.
        age_clear = f"VRFUSION_AUDIO_AGE_CLEAR_V1 {DIAG_NONCE}"
        lines = output.splitlines()
        self.assertEqual([line for line in lines if line.startswith("VRFUSION_AUDIO_AGE_CLEAR_V1")], [age_clear], output)
        assert_diagnostic(self,"\n".join(line for line in lines if line != age_clear),112)  # not GPU device loss
        self.assertTrue(encoder_exited(1000))
        self.assertEqual(len((self.root/"encoder.history").read_text().splitlines()),1)
        self.assertEqual(len((self.root/"audio.history").read_text().splitlines()),1)
        self.assertIn((b"PC_STOP",token),self.display.pc_lease_commands)
        self.assertIsNone(self.display.pc_token)
        self.assertIn("UNBIND_IMU_SESSION "+bind[0][2],self.imu.requests)
        self.assertIsNone(self.imu.bound)
        adb=(self.root/"adb-args").read_text().splitlines()
        for port in (6004,9552,6005):
            self.assertIn(f"-s|MockUSB|forward|--remove|tcp:{port}",adb)

    def test_owned_video_restart_waits_for_exact_readonly_idle(self):
        self.install_adb_fixture("usb")
        self.display.video_idle_supported=True
        self.display.video_idle_default=b"BUSY"
        self.display.set_rate("60")
        launcher=self.start()
        self.wait_encoder_history(launcher,1)
        token=self.display.pc_token
        self.assertIsNotNone(token)
        self.display.set_rate("90")
        deadline=time.monotonic()+10
        while not self.display.video_idle_commands and time.monotonic()<deadline and launcher.poll() is None:time.sleep(.03)
        self.assertTrue(self.display.video_idle_commands)
        self.assertEqual(len((self.root/"encoder.history").read_text().splitlines()),1)
        self.display.video_idle_default=b"IDLE"
        self.wait_encoder_history(launcher,2)
        self.assertTrue(all(c==b"PC_VIDEO_IDLE" and t==token for c,t in self.display.video_idle_commands))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)

    def test_owned_video_restart_refused_does_not_launch_replacement(self):
        self.install_adb_fixture("usb")
        self.display.video_idle_supported=True
        self.display.video_idle_default=b"DENIED"
        self.display.set_rate("60")
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        self.wait_encoder_history(launcher,1)
        self.display.set_rate("90")
        output=launcher.communicate(timeout=20)[0]
        self.assertEqual(launcher.returncode,1,output)
        assert_diagnostic(self,output,206)
        self.assertEqual(len((self.root/"encoder.history").read_text().splitlines()),1)
        self.assertTrue(self.display.video_idle_commands)
        self.assertIsNone(self.display.pc_token)

    def test_owned_video_restart_busy_deadline_stops_without_replacement(self):
        self.install_adb_fixture("usb")
        self.display.video_idle_supported=True
        self.display.video_idle_default=b"BUSY"
        self.display.set_rate("60")
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        self.wait_encoder_history(launcher,1)
        self.display.set_rate("90")
        output=launcher.communicate(timeout=20)[0]
        self.assertEqual(launcher.returncode,1,output)
        assert_diagnostic(self,output,207)
        self.assertEqual(len((self.root/"encoder.history").read_text().splitlines()),1)
        self.assertGreaterEqual(len(self.display.video_idle_commands),2)
        self.assertIsNone(self.display.pc_token)

    def test_manual_video_restart_does_not_query_owned_barrier(self):
        self.install_adb_fixture("usb")
        self.display.pc_manual=True
        self.display.video_idle_supported=True
        self.display.set_rate("60")
        launcher=self.start()
        self.wait_encoder_history(launcher,1)
        self.display.set_rate("90")
        self.wait_encoder_history(launcher,2)
        self.assertFalse(self.display.video_idle_commands)
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)

    def test_native_unsupported_falls_back_once_and_stays_raw(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("fail")
        self.display.set_rate("120")
        launcher = self.start()
        native = self.wait_native_history(launcher, 1)[0]
        first = self.wait_encoder_history(launcher, 1)[0]
        self.assertEqual(self.encoder_rate(first), "120")
        self.assertFalse(Path(native[native.index("--stop-file")+1]).exists())
        first_exit = self.encoder_handle(int(first[0]))
        self.display.set_rate("60")
        second = self.wait_encoder_history(launcher, 2)[1]
        self.assertEqual(self.encoder_rate(second), "60")
        self.assertTrue(first_exit(1000))
        second_exit = self.encoder_handle(int(second[0]))
        self.display.set_rate("120")
        last = self.wait_encoder_history(launcher, 3)[2]
        self.assertEqual(self.encoder_rate(last), "120")
        self.assertTrue(second_exit(1000))
        self.assertEqual(len(self.wait_native_history(launcher, 1)), 1)
        last_exit = self.encoder_handle(int(last[0]))
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5), 0)
        self.assertTrue(last_exit(1000))
        self.assertIn("Falling back to FFmpeg for this session", " ".join(launcher.stdout.read().split()))
        self.assertEqual(sum("|shell|" in row and "am start" in row for row in (self.root / "adb-args").read_text().splitlines()), 1)

    def install_audio_fixture(self, mode="ok", directions="-AudioPlaybackEndpoint 'fixture-render-A' -AudioMic"):
        self.install_adb_fixture("usb")
        helper=self.root / "tools/pc_audio/vrfusion_audio_bridge.exe"
        helper.parent.mkdir(parents=True)
        (self.root / "audio-mode").write_text(mode,encoding="ascii")
        shutil.copy2(self._mock_audio_exe, helper)
        wrapper=self.mock_launcher.read_text()
        self.mock_launcher.write_text(wrapper.replace("-PcAddress '192.0.2.99'",directions+" -PcAddress '192.0.2.99'"))
        self.display.reply=b"STAT:DISPLAY_HZ=60;AUDIO_DUPLEX=1;AUDIO_READY=1\n"

    def install_cold_steamvr_fixture(self, ready=True):
        # Exercise the actual cold launch + render-cap identity wait in an
        # isolated copy. Only fake process/identity APIs and mock ADB/encoder
        # exist here: the Steam sentinel is not executable, and the module
        # cannot open OpenVR, touch settings, start a watchdog or kill Steam.
        self.install_adb_fixture("usb")
        (self.root/"steam-fixture.exe").write_text("not an executable",encoding="ascii")
        if ready:
            (self.root/"fixture-headset-ready").touch()
        self.display.set_rate("60")
        wrapper=r"""
param([string]$Path, [string]$Phone)
$global:fixtureRoot=Split-Path -Parent $Path
$env:VRFUSION_STEAM_EXE=Join-Path $global:fixtureRoot 'steam-fixture.exe'
$global:fixtureSteamClock=$null
function global:Get-Process {
    param([string[]]$Name)
    if(!$global:fixtureSteamClock){return}
    if(($Name -contains 'vrserver') -and $global:fixtureSteamClock.ElapsedMilliseconds -ge 6500){return 'fixture vrserver'}
    if(($Name -contains 'vrcompositor') -and $global:fixtureSteamClock.ElapsedMilliseconds -ge 8000){return 'fixture vrcompositor'}
}
function global:Start-Process {
    param([string]$FilePath,[string]$ArgumentList)
    if($FilePath -cne $env:VRFUSION_STEAM_EXE -or $ArgumentList -cne '-applaunch 250820' -or $global:fixtureSteamClock){throw 'Unexpected live launch or repeated Steam launch'}
    $global:fixtureSteamClock=[Diagnostics.Stopwatch]::StartNew()
    Add-Content -LiteralPath (Join-Path $global:fixtureRoot 'cold-steam.history') -Value 'LAUNCH'
}
& $Path -PhoneAddress $Phone -AdbSerial MockUSB -PcAddress '192.0.2.99'
exit $LASTEXITCODE
"""
        self.mock_launcher.write_text(wrapper,encoding="ascii")
        module=LAUNCHER.with_name("SteamVR_Render_Cap.ps1").read_text(encoding="utf-8")
        module+=r"""
function Initialize-VrfusionRenderCapApiType {}
function Get-RenderCapPaths { return @{Config='fixture';Journal='fixture'} }
function Recover-RenderCapLease { param($paths,[scriptblock]$Heartbeat) Invoke-RenderCapHeartbeat $Heartbeat }
function Read-RenderCapJournal { return }
function Enter-RenderCapMutex([scriptblock]$Heartbeat) {
    Invoke-RenderCapHeartbeat $Heartbeat
    return [Threading.Mutex]::new($true)
}
function Write-RenderCapJournal { throw 'Unexpected journal write' }
function Start-RenderCapWatchdog { throw 'Unexpected watchdog launch' }
function Open-RenderCapApi {
    if(!$global:fixtureSteamClock -or $global:fixtureSteamClock.ElapsedMilliseconds -lt 8000){throw 'API opened before processes ready'}
    $api=[pscustomobject]@{}
    $api | Add-Member ScriptMethod IsVrfusionHmd {
        return ((Test-Path -LiteralPath (Join-Path $global:fixtureRoot 'fixture-headset-ready')) -and $global:fixtureSteamClock.ElapsedMilliseconds -ge 12500)
    }
    $api | Add-Member ScriptMethod GetCap {
        Add-Content -LiteralPath (Join-Path $global:fixtureRoot 'cold-steam.history') -Value "CAP:$($global:fixtureSteamClock.ElapsedMilliseconds)"
        return 800
    }
    $api | Add-Member ScriptMethod SetCap { throw 'Unexpected cap mutation' }
    $api | Add-Member ScriptMethod GetRecommendedSize { return @(800,800) }
    $api | Add-Member ScriptMethod Dispose {}
    return $api
}
"""
        (self.root/"SteamVR_Render_Cap.ps1").write_text(module,encoding="utf-8")

    def test_cold_process_and_verified_hmd_after_old_deadlines(self):
        self.install_cold_steamvr_fixture()
        launcher=self.start()
        first=self.wait_encoder_history(launcher,1)[0]
        history=(self.root/"cold-steam.history").read_text().splitlines()
        self.assertEqual(history[0],"LAUNCH")
        self.assertGreaterEqual(int(history[1].removeprefix("CAP:")),12500)
        self.assertEqual(history.count("LAUNCH"),1)
        self.assertGreaterEqual(self.display.pc_renew_acks,5)
        self.assertIsNotNone(self.display.pc_token)
        child_exit=self.encoder_handle(int(first[0]))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=10),0)
        self.assertTrue(child_exit(1000))
        self.assertIsNone(self.display.pc_token)
        self.assertTrue(any(command==b"PC_STOP" for command,_ in self.display.pc_lease_commands))

    def test_cancel_during_cold_steam_wait_never_establishes_cap(self):
        self.install_cold_steamvr_fixture(ready=False)
        launcher=self.start()
        history=self.root/"cold-steam.history"
        deadline=time.monotonic()+15
        while time.monotonic()<deadline and (not history.exists() or self.display.pc_renew_acks<2):
            if launcher.poll() is not None:
                self.fail(self._launcher_failure_output(launcher))
            time.sleep(.025)
        self.assertTrue(history.exists())
        self.assertGreaterEqual(self.display.pc_renew_acks,2)
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=10),0)
        self.assertEqual(history.read_text().splitlines(),["LAUNCH"])
        self.assertFalse((self.root/"encoder.history").exists())
        self.assertFalse((self.root/"native.history").exists())
        self.assertIsNone(self.display.pc_token)
        self.assertTrue(any(command==b"PC_STOP" for command,_ in self.display.pc_lease_commands))

    def test_missing_local_render_setup_stops_before_any_adb(self):
        self.install_adb_fixture("usb")
        (self.root/"SteamVR_Render_Cap.ps1").unlink()
        launcher=self.start()
        output=launcher.communicate(timeout=10)[0]
        self.assertEqual(launcher.returncode,1,output)
        self.assertIn("renderceilinghelpermissing","".join(output.split()))
        self.assertFalse((self.root/"adb-args").exists(),"missing local setup still contacted ADB")
        self.assertFalse((self.root/"encoder.history").exists())
        self.assertFalse(self.display.pc_lease_commands)
        self.assertFalse(self.imu.requests)

    def test_invalid_local_runtime_registration_stops_before_any_adb(self):
        self.install_adb_fixture("usb")
        (self.root/"fixture-registration-unavailable").touch()
        launcher=self.start()
        output=launcher.communicate(timeout=10)[0]
        self.assertEqual(launcher.returncode,1,output)
        self.assertIn("FixtureOpenVRregistrationunavailable","".join(output.split()))
        self.assertFalse((self.root/"adb-args").exists(),"missing local setup still contacted ADB")
        self.assertFalse((self.root/"encoder.history").exists())
        self.assertFalse(self.display.pc_lease_commands)
        self.assertFalse(self.imu.requests)

    def test_cold_managed_precompile_precedes_phone_lease(self):
        self.install_adb_fixture("usb")
        self.display.set_rate("60")
        (self.root / "cold-warmup").touch()
        batch_root=self.root / "batch-entry";batch_root.mkdir()
        batch=batch_root / "Start_VR_Session.bat"
        shutil.copyfile(LAUNCHER.with_name(batch.name),batch)
        shutil.copyfile(self.mock_launcher,batch_root / "Start_VR_Session.ps1")
        launcher=subprocess.Popen(["cmd.exe","/d","/c","call",str(batch),"-Path",str(self.launcher),"-Phone","192.0.2.33"],env=self.env("start"),cwd=self.root,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,creationflags=subprocess.CREATE_NO_WINDOW)
        self.addCleanup(self.cleanup_launcher,launcher)
        self.wait_encoder_history(launcher,1)
        self.assertEqual((self.root/"render-warmup.history").read_text().splitlines(),["BEGIN","END"])
        self.assertGreaterEqual(self.display.pc_renew_acks,1)
        self.assertEqual(self.stop().returncode,0)
        self.assertEqual(launcher.wait(timeout=10),0)

    def test_cold_render_wait_missing_renewals_stops_before_encoder(self):
        self.install_adb_fixture("usb")
        self.display.set_rate("60")
        self.display.pc_renew_ack_limit=1
        (self.root/"cold-render-delay").touch()
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=25),1)
        self.assertFalse((self.root/"encoder.history").exists())
        self.assertFalse((self.root/"native.history").exists())
        self.assertFalse((self.root/"render-cap.history").exists())
        # WinPS 5.1 wraps error text in the middle of fields/words.
        log="".join(launcher.stdout.read().split())
        self.assertIn("".join("Selected Android tracking/audio lease lost; stopping the PC stream before the phone lease expires.".split()),log)
        self.assertIn("phase=steamvr-render-cap",log)
        import re
        age=re.search(r"ack_age_ms=([0-9]+)",log)
        self.assertIsNotNone(age,log)
        self.assertGreaterEqual(int(age.group(1)),8000)
        self.assertRegex(log,r"unknown_renewals=[1-9][0-9]*")
        self.assertEqual(self.display.pc_renew_acks,1)
        self.assertTrue(any(command==b"PC_STOP" for command,_ in self.display.pc_lease_commands))
        self.assertIsNone(self.display.pc_token)

    def test_audio_explicit_usb_owns_port_token_and_child_stop(self):
        import hashlib
        self.install_audio_fixture()
        batch_root=self.root / "batch-entry";batch_root.mkdir()
        batch=batch_root / "Start_VR_Session.bat"
        shutil.copyfile(LAUNCHER.with_name(batch.name),batch)
        shutil.copyfile(self.mock_launcher,batch_root / "Start_VR_Session.ps1")
        launcher=subprocess.Popen(["cmd.exe","/d","/c","call",str(batch),"-Path",str(self.launcher),"-Phone","192.0.2.33"],env=self.env("start"),cwd=self.root,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,creationflags=subprocess.CREATE_NO_WINDOW)
        self.addCleanup(self.cleanup_launcher,launcher)
        self.wait_encoder_history(launcher,1)
        row=(self.root/"audio.history").read_text().strip().split("\t")
        self.assertEqual(row[row.index("--host")+1],"127.0.0.1")
        self.assertEqual(row[row.index("--port")+1],"6005")
        self.assertEqual(row[row.index("--playback-endpoint")+1],"fixture-render-A")
        self.assertIn("--mic",row);self.assertNotIn("--mic-render-endpoint",row)
        self.assertNotIn(self.display.pc_token.decode(),row)
        self.assertEqual((self.root/"audio.tokenhash").read_text(),hashlib.sha256(self.display.pc_token).hexdigest())
        audio_exit=self.encoder_handle(int(row[0]))
        token=Path(row[row.index("--stop-file")+1])
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(audio_exit(1000));self.assertTrue((self.root/"audio.stopped").exists());self.assertFalse(token.exists())
        commands=(self.root/"adb-args").read_text().splitlines()
        self.assertIn("-s|MockUSB|forward|--no-rebind|tcp:6005|tcp:6005",commands)
        self.assertIn("-s|MockUSB|forward|--remove|tcp:6005",commands)

    def test_capture_clock_opt_in_forwarded_to_playback_only_mock(self):
        self.install_audio_fixture(directions="-AudioPlaybackEndpoint 'fixture-render-A' -AudioCaptureClockEvidence")
        launcher=self.start()
        self.wait_encoder_history(launcher,1)
        rows=(self.root/"audio.history").read_text().splitlines()
        self.assertEqual(len(rows),1)
        args=rows[0].split("\t")
        self.assertEqual(args.count("--capture-clock-evidence"),1)
        self.assertEqual(args[args.index("--playback-endpoint")+1],"fixture-render-A")
        self.assertNotIn("--mic",args);self.assertNotIn("--mic-render-endpoint",args)
        self.assertEqual(self.stop().returncode,0)
        self.assertEqual(launcher.wait(timeout=10),0)
        output=launcher.stdout.read()
        self.assertIn("VRAUDIO_CAPTURE_CLOCK_V1 packets=10 pairs=6 unusable=1 no_delta=3 exact=1",output)
        self.assertIn("VRAUDIO_STATUS playback_actual=1 mic_actual=0",output)
        self.assertNotIn("VRAUDIO_CAPTURE_CLOCK_TIMED_V1",output)
        self.assertNotIn("VRFUSION_AUDIO_CLOCK_",output)
        self.assertTrue((self.root/"audio.stopped").exists())

    def test_render_clock_opt_in_forwarded_to_mic_render_only_mock(self):
        self.install_audio_fixture(directions="-AudioMic -AudioMicRenderEndpoint 'fixture-render-A' -AudioRenderClockEvidence")
        launcher=self.start()
        self.wait_encoder_history(launcher,1)
        rows=(self.root/"audio.history").read_text().splitlines()
        self.assertEqual(len(rows),1)
        args=rows[0].split("\t")
        self.assertEqual(args.count("--render-clock-evidence"),1)
        self.assertEqual(args[args.index("--mic-render-endpoint")+1],"fixture-render-A")
        self.assertIn("--mic",args)
        self.assertNotIn("--playback-endpoint",args)
        self.assertNotIn("--capture-clock-evidence",args)
        self.assertEqual(self.stop().returncode,0)
        self.assertEqual(launcher.wait(timeout=10),0)
        output=launcher.stdout.read()
        self.assertIn("VRAUDIO_RENDER_CLOCK_V1 10 6 1 3 1",output)
        self.assertIn("VRAUDIO_STATUS playback_actual=0 mic_actual=1",output)
        self.assertNotIn("VRFUSION_AUDIO_CLOCK_",output)
        self.assertTrue((self.root/"audio.stopped").exists())

    def test_owned_capture_clock_report_clears_before_native_network_fallback(self):
        # Real launcher, named-pipe handshake and child lifetimes; all helpers
        # are fixture binaries, no phone/audio capture/VR/GPU. Gate the mock
        # transport failure until the actual correlated report is observed.
        import re
        self.install_audio_fixture(directions="-AudioPlaybackEndpoint 'fixture-render-A' -AudioCaptureClockEvidence")
        self.install_native_fixture("networkfail-gated")
        self.display.reply=b"STAT:DISPLAY_HZ=120;AUDIO_DUPLEX=1;AUDIO_READY=1\n"
        env=self.env("start")
        env[DIAG_ENV]=DIAG_NONCE
        log=self.root/"launcher-output.txt"
        with log.open("w",encoding="utf-8") as output:
            launcher=subprocess.Popen(
                self.shell(self.mock_launcher,"-Path",str(self.launcher),"-Phone","192.0.2.33"),
                env=env,cwd=self.root,stdout=output,stderr=subprocess.STDOUT,
                creationflags=subprocess.CREATE_NO_WINDOW,
            )
        self.addCleanup(self.cleanup_launcher,launcher)
        marker=re.compile(r"(?m)^VRFUSION_AUDIO_CLOCK_V1 "+DIAG_NONCE+r" [1-9][0-9]{0,19} 10 6 1 3 1$")
        deadline=time.monotonic()+35
        while time.monotonic()<deadline and launcher.poll() is None:
            output=log.read_text(errors="replace")
            if marker.search(output) and (self.root/"native.history").exists():
                break
            time.sleep(.025)
        else:
            self.fail(log.read_text(errors="replace"))
        self.assertNotIn("VRFUSION_AUDIO_CLOCK_CLEAR_V1",output)
        self.assertNotIn("VRAUDIO_CAPTURE_CLOCK_TIMED_V1",output)
        (self.root/"fixture-report-observed").touch()
        deadline=time.monotonic()+25
        while time.monotonic()<deadline and launcher.poll() is None:
            if (self.root/"encoder.audio-at-start").exists():
                break
            time.sleep(.025)
        else:
            self.fail(log.read_text(errors="replace"))
        self.assertEqual((self.root/"encoder.audio-at-start").read_text().splitlines(),["stopped"])
        self.assertEqual(len((self.root/"audio.history").read_text().splitlines()),1)
        self.assertEqual(self.stop().returncode,0)
        self.assertEqual(launcher.wait(timeout=10),0)
        output=log.read_text(errors="replace")
        clear="VRFUSION_AUDIO_CLOCK_CLEAR_V1 "+DIAG_NONCE
        reports=list(marker.finditer(output))
        self.assertEqual(len(reports),1)
        self.assertEqual(output.count(clear),1)
        self.assertLess(reports[0].start(),output.index(clear))
        self.assertIn("VRFUSION_STAGE_CLEAR_V1",output[reports[0].end():output.index(clear)])
        self.assertLess(output.index(clear),output.index("Audio disabled for this session after video transport failure"))
        age_clear="VRFUSION_AUDIO_AGE_CLEAR_V1 "+DIAG_NONCE
        self.assertEqual(output.count(age_clear),1)
        self.assertLess(output.index(age_clear),output.index("Audio disabled for this session after video transport failure"))
        self.assertEqual(output.count(DIAG_NONCE),3)
        self.assertNotIn("VRAUDIO_CAPTURE_CLOCK_TIMED_V1",output)
        self.assertFalse((self.root/"audio-diagnostic-env-leaked").exists())
        self.assertFalse((self.root/"diagnostic-env-leaked").exists())
        self.assertEqual(len((self.root/"audio.history").read_text().splitlines()),1)

    def test_native_transport_reconnect_disarms_audio_before_fallback_no_rearm(self):
        self._assert_native_transport_disarms_audio("networkfail")

    def test_legacy_native_transport_reconnect_disarms_audio_before_fallback_no_rearm(self):
        self._assert_native_transport_disarms_audio("networkfail-legacy")

    def _assert_native_transport_disarms_audio(self, mode):
        self.install_audio_fixture()
        self.install_native_fixture(mode)
        self.display.reply=b"STAT:DISPLAY_HZ=120;AUDIO_DUPLEX=1;AUDIO_READY=1\n"
        launcher=self.start()
        self.wait_native_history(launcher,1)
        raw=self.wait_encoder_history(launcher,1)[0]
        self.assertEqual((self.root/"encoder.audio-at-start").read_text().splitlines(),["stopped"])
        audio=(self.root/"audio.history").read_text().splitlines()
        self.assertEqual(len(audio),1)
        self.assertIn("--mic",audio[0].split("\t"))
        self.assertIn("--playback-endpoint",audio[0].split("\t"))
        self.assertFalse(Path(audio[0].split("\t")[audio[0].split("\t").index("--stop-file")+1]).exists())
        raw_exit=self.encoder_handle(int(raw[0]))
        recovered=self.wait_native_history(launcher,2,timeout=27)[-1]
        self.assertTrue(raw_exit(1000))
        self.assertEqual((self.root/"audio.history").read_text().splitlines(),audio)
        native_exit=self.encoder_handle(int(recovered[0]))
        self.assertEqual(self.stop().returncode,0)
        self.assertTrue(native_exit(1000))
        self.assertEqual(launcher.wait(timeout=10),0)
        self.assertEqual((self.root/"audio.history").read_text().splitlines(),audio)
        self.assertIn("Audio disabled for this session after video transport failure", " ".join(launcher.stdout.read().split()))

    def test_native_generic_fallback_keeps_requested_audio(self):
        self._assert_native_nontransport_keeps_audio("fail")

    def test_native_transport_lookalike_fallback_keeps_requested_audio(self):
        self._assert_native_nontransport_keeps_audio("networkfail-lookalike")

    def _assert_native_nontransport_keeps_audio(self, mode):
        self.install_audio_fixture()
        self.install_native_fixture(mode)
        self.display.reply=b"STAT:DISPLAY_HZ=120;AUDIO_DUPLEX=1;AUDIO_READY=1\n"
        launcher=self.start()
        self.wait_native_history(launcher,1)
        self.wait_encoder_history(launcher,1)
        self.assertEqual((self.root/"encoder.audio-at-start").read_text().splitlines(),["not-stopped"])
        self.assertFalse((self.root/"audio.stopped").exists())
        self.assertEqual(len((self.root/"audio.history").read_text().splitlines()),1)
        self.assertEqual(self.stop().returncode,0)
        self.assertEqual(launcher.wait(timeout=10),0)
        self.assertTrue((self.root/"audio.stopped").exists())

    def test_audio_requested_legacy_status_rejects_without_capture(self):
        self.install_audio_fixture()
        self.display.reply=b"STAT:DISPLAY_HZ=60\n"
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=20),1)
        self.assertFalse((self.root/"audio.history").exists())
        self.assertFalse((self.root/"encoder.history").exists())
        self.assertIn("tcp:6005",(self.root/"adb-args").read_text())

    def test_audio_requested_helper_failure_no_video_or_audio_retry(self):
        self.install_audio_fixture("fail",directions="-AudioMic")
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=20),1)
        self.assertEqual(len((self.root/"audio.history").read_text().splitlines()),1)
        row=(self.root/"audio.history").read_text().strip().split("\t")
        self.assertIn("--mic",row);self.assertNotIn("--playback-endpoint",row)
        self.assertFalse((self.root/"encoder.history").exists())
        self.assertIn("Requestedaudiobridgestopped", "".join(launcher.stdout.read().split()))

    def test_imu_usb_binds_physical_phone_renews_and_reconnects_with_new_nonce(self):
        self.install_adb_fixture("usb")
        self.display.set_rate("60")

        def verify_usb_transport(rows, lease_commands):
            # Confirm the exact selected device's WLAN first, then forward
            # only the TCP video and control channels through that serial.
            query = "-s|MockUSB|shell|ip -4 addr show wlan0"
            forwards = [row for row in rows if "|forward|" in row]
            self.assertEqual(rows.count(query), 1)
            self.assertEqual(forwards, [
                "-s|MockUSB|forward|--no-rebind|tcp:6004|tcp:6004",
                "-s|MockUSB|forward|--no-rebind|tcp:9552|tcp:9552",
                "-s|MockUSB|forward|--remove|tcp:6004",
                "-s|MockUSB|forward|--remove|tcp:9552",
            ])
            self.assertLess(rows.index(query), rows.index(forwards[0]))
            startup = [row for row in rows if "|shell|" in row and "am start" in row]
            self.assertEqual(len(startup), 1)
            self.assertTrue(startup[0].startswith("-s|MockUSB|shell|"))
            self.assertTrue(startup[0].endswith("--es extra_ip 192.0.2.99"))
            self.assertLess(rows.index(forwards[1]), rows.index(startup[0]))
            token = startup[0].split("--es extra_pc_session ", 1)[1].split()[0]
            self.assertRegex(token, r"^[0-9a-f]{32}$")
            self.assertIn((b"PC_RENEW", token.encode("ascii")), lease_commands)
            self.assertIn((b"PC_STOP", token.encode("ascii")), lease_commands)
            self.assertTrue(all(actual == token.encode("ascii") for _, actual in lease_commands))
            self.assertIsNone(self.display.pc_token)
            return token

        launcher=self.start()
        rows = self.wait_encoder_history(launcher,1)
        self.assertEqual(rows[0][-1], "tcp://127.0.0.1:6004")
        first=self.imu.requests[0].split()
        self.assertEqual(first[:2],["BIND_IMU_SESSION","192.0.2.33"])
        self.assertRegex(first[2],r"^[0-9a-f]{32}$")
        self.assertNotEqual(first[1],"127.0.0.1")
        deadline=time.monotonic()+3
        while not any(r.startswith("RENEW_IMU_SESSION ") for r in self.imu.requests) and time.monotonic()<deadline: time.sleep(.05)
        self.assertIn("RENEW_IMU_SESSION "+first[2],self.imu.requests)
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertIn("UNBIND_IMU_SESSION "+first[2],self.imu.requests)
        self.assertIsNone(self.imu.bound)
        adb_rows = (self.root / "adb-args").read_text().splitlines()
        first_token = verify_usb_transport(adb_rows, self.display.pc_lease_commands)
        first_lease_count = len(self.display.pc_lease_commands)
        # Reconnect selected ADB phone with new physical Wi-Fi address.
        (self.root / "adb-wifi").write_text("inet 192.0.2.44/24 scope global wlan0")
        self.mock_launcher.write_text(WRAPPER.replace("-PhoneAddress $Phone","-PhoneAddress '192.0.2.44' -AdbSerial MockUSB"))
        second=self.start()
        rows = self.wait_encoder_history(second,2)
        self.assertEqual(rows[1][-1], "tcp://127.0.0.1:6004")
        binds=[r.split() for r in self.imu.requests if r.startswith("BIND_IMU_SESSION ")]
        self.assertEqual(binds[-1][:2],["BIND_IMU_SESSION","192.0.2.44"])
        self.assertNotEqual(binds[-1][2],first[2])
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(second.wait(timeout=5),0)
        self.assertIn("UNBIND_IMU_SESSION "+binds[-1][2],self.imu.requests)
        second_token = verify_usb_transport(
            (self.root / "adb-args").read_text().splitlines()[len(adb_rows):],
            self.display.pc_lease_commands[first_lease_count:],
        )
        self.assertNotEqual(second_token, first_token)
        self.assertIsNone(self.imu.bound)

    def test_imu_usb_ambiguous_or_absent_wlan_source_rejected_before_forward(self):
        self.install_adb_fixture("usb")
        for reply in ("", "inet 192.0.2.33/24\ninet 192.0.2.44/24\n"):
            with self.subTest(reply=reply):
                (self.root / "adb-wifi").write_text(reply, encoding="ascii")
                launcher = self.start()
                output = launcher.communicate(timeout=15)[0]
                self.assertEqual(launcher.returncode, 1, output)
                self.assertIn("unavailableorambiguous", "".join(output.split()))
                self.assertFalse(self.imu.requests)
                self.assertFalse(self.display.requests)
                self.assertFalse(self.display.pc_lease_commands)
                self.assertFalse((self.root / "encoder.history").exists())
        rows = (self.root / "adb-args").read_text().splitlines()
        self.assertEqual(rows, ["devices", "-s|MockUSB|shell|ip -4 addr show wlan0"] * 2)

    def test_imu_mismatched_usb_phone_rejected_before_forward_or_encoder(self):
        self.install_adb_fixture("usb")
        (self.root / "adb-wifi").write_text("inet 192.0.2.44/24 scope global wlan0")
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=12),1)
        self.assertFalse(self.imu.requests)
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertFalse(any("|forward|" in row for row in (self.root / "adb-args").read_text().splitlines()))

    def test_terminal_adb_diagnostics_on_windows(self):
        self.install_adb_fixture("missing-selected")
        launcher = self.start(diagnostic_nonce=DIAG_NONCE)
        output = launcher.communicate(timeout=15)[0]
        self.assertEqual(launcher.returncode, 1, output)
        assert_diagnostic(self, output, 110)
        self.assertFalse((self.root / "diagnostic-env-leaked").exists())
        (self.root / "adb-mode").write_text("multiple-selected")
        self.mock_launcher.write_text(WRAPPER)
        env = self.env("ambiguous")
        env[DIAG_ENV] = DIAG_NONCE
        result = subprocess.run(self.shell(self.mock_launcher, "-Path", str(self.launcher)),
                                env=env, cwd=self.root, capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode, 1, (result.stdout, result.stderr))
        assert_diagnostic(self, result.stdout, 111)
        self.assertNotIn(DIAG_NONCE, result.stderr)
        self.assertFalse((self.root / "diagnostic-env-leaked").exists())
        self.assertFalse((self.root / "encoder.history").exists())

    def test_imu_bind_ack_missing_no_encoder_and_owned_nonce_released(self):
        self.install_adb_fixture("usb")
        self.imu.bind_mode="silent"
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        output=launcher.communicate(timeout=20)[0]
        self.assertEqual(launcher.returncode,1,output)
        assert_diagnostic(self, output, 100)
        binds=[r.split() for r in self.imu.requests if r.startswith("BIND_IMU_SESSION ")]
        self.assertGreater(len(binds),0)
        self.assertEqual(len({r[2] for r in binds}),1)
        self.assertIn("UNBIND_IMU_SESSION "+binds[0][2],self.imu.requests)
        self.assertIsNone(self.imu.bound)
        self.assertFalse((self.root / "encoder.history").exists())

    def test_imu_bind_explicit_rejection_has_no_timeout_marker(self):
        self.install_adb_fixture("usb")
        self.imu.bind_mode="bad"
        launcher=self.start(diagnostic_nonce=DIAG_NONCE)
        output=launcher.communicate(timeout=20)[0]
        self.assertEqual(launcher.returncode,1,output)
        assert_diagnostic(self, output)
        self.assertIsNone(self.imu.bound)
        self.assertFalse((self.root / "encoder.history").exists())

    def test_imu_renew_ack_loss_stops_without_rebind(self):
        self.install_adb_fixture("usb")
        self.display.set_rate("60")
        self.imu.renew_mode="silent"
        launcher=self.start()
        row=self.wait_encoder_history(launcher,1)[0]
        exit_wait=self.encoder_handle(int(row[0]))
        self.assertEqual(launcher.wait(timeout=12),1)
        self.assertTrue(exit_wait(1000))
        binds=[r for r in self.imu.requests if r.startswith("BIND_IMU_SESSION ")]
        self.assertEqual(len(binds),1)
        self.assertIsNone(self.imu.bound)
        self.assertEqual(len((self.root / "encoder.history").read_text().splitlines()),1)

    def test_imu_stale_nonce_cannot_release_replacement_phone(self):
        self.install_adb_fixture("usb")
        self.display.set_rate("60")
        launcher=self.start()
        row=self.wait_encoder_history(launcher,1)[0]
        exit_wait=self.encoder_handle(int(row[0]))
        old=self.imu.bound[1]
        replacement=("192.0.2.44","b"*32)
        self.imu.bound=replacement
        self.assertEqual(launcher.wait(timeout=12),1)
        self.assertTrue(exit_wait(1000))
        self.assertEqual(self.imu.bound,replacement)
        self.assertIn("UNBIND_IMU_SESSION "+old,self.imu.requests)
        self.assertEqual(len([r for r in self.imu.requests if r.startswith("BIND_IMU_SESSION ")]),1)

    def test_phone_physical_render_cap_before_encoder_and_restore(self):
        self.install_adb_fixture("usb")
        self.display.dimensions=b";DISPLAY_WIDTH=1920;DISPLAY_HEIGHT=1080"
        self.display.set_rate("60")
        launcher=self.start()
        self.wait_encoder_history(launcher,1)
        history=self.root / "render-cap.history"
        self.assertEqual(history.read_text().splitlines(),["START:960"])
        self.assertFalse(any("wm size" in row for row in (self.root / "adb-args").read_text().splitlines()))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertEqual(history.read_text().splitlines(),["START:960","STOP:960"])

    def test_active_legacy_modern_marker_and_smaller_display_cleanup(self):
        self.install_adb_fixture("usb")
        self.display.pc_lease_supported=False
        self.display.append_dimensions=False
        self.display.reply=b"STAT:DISPLAY_HZ=60;DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=2400\n"
        launcher=self.start()
        row=self.wait_encoder_history(launcher,1)[0]
        exit_wait=self.encoder_handle(int(row[0]))
        self.assertEqual((self.root/"render-cap.history").read_text().splitlines(),["START:1080"])
        self.assertEqual([x[0] for x in self.display.pc_lease_commands],[b"PC_RENEW"])
        # One atomic mock reply changes both facts. Legacy must lose its
        # cleanup exemption before the reduced render size can fail the session.
        self.display.reply=b"STAT:DISPLAY_HZ=60;DISPLAY_WIDTH=720;DISPLAY_HEIGHT=1280;PC_SESSION_V1=1\n"
        self.assertEqual(launcher.wait(timeout=15),1)
        self.assertTrue(exit_wait(1000))
        self.assertEqual((self.root/"render-cap.history").read_text().splitlines(),["START:1080","STOP:1080"])
        commands=self.display.pc_lease_commands
        self.assertEqual([x[0] for x in commands],[b"PC_RENEW",b"PC_STOP"])
        self.assertEqual(commands[0][1],commands[1][1])
        self.assertEqual(len((self.root/"encoder.history").read_text().splitlines()),1)

    def test_legacy_phone_render_cap_selected_adb_narrower_override(self):
        self.install_adb_fixture("usb")
        self.display.append_dimensions=False
        self.display.set_rate("60")
        (self.root / "adb-display").write_text("Physical size: 1440x2960\nOverride size: 720x1600")
        launcher=self.start()
        self.wait_encoder_history(launcher,1)
        self.assertIn("-s|MockUSB|shell|wm size",(self.root / "adb-args").read_text().splitlines())
        self.assertEqual((self.root / "render-cap.history").read_text().splitlines(),["START:720"])
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)

    def test_unknown_phone_render_dimensions_no_uncapped_encoder(self):
        self.display.append_dimensions=False
        self.display.set_rate("60")
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=10),1)
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertFalse((self.root / "render-cap.history").exists())
        self.assertIn("displaydimensionsunavailable", "".join(launcher.stdout.read().split()))

    def test_reserved_dolby_mode_fails_closed_before_setup(self):
        self.install_adb_fixture("usb")
        config=self.root / "vrfusion_stream_cfg.json"
        config.write_text('{"codec":"hevc_dovi_p81","fps":120}',encoding="ascii")
        original=config.read_bytes()
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=10),1)
        self.assertIn("".join("Dolby Vision P8.1 requires the verified native sender".split()), "".join(launcher.stdout.read().split()))
        self.assertFalse((self.root / "adb-args").exists())
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertFalse((self.root / "native.history").exists())
        self.assertEqual(config.read_bytes(),original)

    def test_dolby_cqp_rejected_early_without_adb_or_ffmpeg(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        (self.root / "tools/native_nvenc/vrfusion_dovi_live.dll").touch()
        self.encoder.unlink()
        config=self.root / "vrfusion_stream_cfg.json"
        config.write_text('{"codec":"hevc_dovi_p81","fps":120,"bitrate_mbps":0}',encoding="ascii")
        original=config.read_bytes()
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=10),1)
        self.assertIn("bounded 5-150 Mbps bitrate, not CQP", " ".join(launcher.stdout.read().split()))
        self.assertFalse((self.root / "adb-args").exists())
        self.assertFalse((self.root / "native.history").exists())
        self.assertEqual(config.read_bytes(),original)

    def test_dolby_p81_does_not_require_ffmpeg(self):
        self.install_dovi_fixture()
        self.encoder.unlink()
        env=self.env("start")
        system_root=os.environ.get("SystemRoot", r"C:\Windows")
        env["PATH"]=os.path.join(system_root,"System32") + os.pathsep + os.path.join(system_root,"System32","WindowsPowerShell","v1.0")
        launcher=subprocess.Popen(
            self.shell(self.mock_launcher,"-Path",str(self.launcher),"-Phone","192.0.2.33"),
            env=env,cwd=self.root,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        self.addCleanup(self.cleanup_launcher,launcher)
        first=self.wait_native_history(launcher,1)[0]
        self.assertEqual(first[first.index("--hdr")+1],"dovi_p81")
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)

    def test_render_settings_cs_compiles(self):
        cs_path=LAUNCHER.with_name("SteamVR_Render_Settings.cs")
        result=subprocess.run(
            ["powershell.exe","-NoProfile","-NonInteractive","-Command",f"Add-Type -Path '{cs_path}'"],
            capture_output=True,text=True,timeout=15,
        )
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))

    def install_dovi_fixture(self, native_mode="ok", reply=None):
        self.install_adb_fixture("usb")
        self.install_native_fixture(native_mode)
        (self.root / "tools/native_nvenc/vrfusion_dovi_live.dll").touch()
        config=self.root / "vrfusion_stream_cfg.json"
        config.write_text('{"codec":"hevc_dovi_p81","fps":120,"bitrate_mbps":50}',encoding="ascii")
        self.display.dovi_history_path=self.root / "native.history"
        self.display.reply=reply or b"STAT:DISPLAY_HZ=120;HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=120\n"
        return config

    def test_dolby_gated_native_rate_renegotiates_and_activates(self):
        config=self.install_dovi_fixture()
        original=config.read_bytes()
        launcher=self.start()
        first=self.wait_native_history(launcher,1)[0]
        self.assertEqual(first[first.index("--hdr")+1],"dovi_p81")
        self.assertEqual(first[first.index("--fps")+1],"120")
        self.assertEqual(self.display.codec_commands[-1],b"CODEC DOVI_P81 120 010010451000000000000000000000000000000000000000\n")
        first_exit=self.encoder_handle(int(first[0]))
        time.sleep(.8)
        self.display.reply=b"STAT:DISPLAY_HZ=59.94;HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=120\n"
        second=self.wait_native_history(launcher,2)[1]
        self.assertEqual(second[second.index("--fps")+1],"59.94")
        self.assertEqual(self.display.codec_commands[-1],b"CODEC DOVI_P81 59.94 010010351000000000000000000000000000000000000000\n")
        self.assertTrue(first_exit(1000))
        time.sleep(.8)
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertIn("Phone Dolby Vision P8.1 hardware decoder active",launcher.stdout.read())
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertEqual(config.read_bytes(),original)

    def test_dolby_display_gate_denied(self):
        config=self.install_dovi_fixture(reply=b"STAT:DISPLAY_HZ=120;HDR_TYPES=2;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=120\n")
        original=config.read_bytes()
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=15),1)
        self.assertFalse((self.root / "native.history").exists())
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertFalse(self.display.codec_commands)
        self.assertEqual(config.read_bytes(),original)

    def test_dolby_decoder_rate_gate_denied(self):
        config=self.install_dovi_fixture(reply=b"STAT:DISPLAY_HZ=120;HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=60\n")
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=15),1)
        self.assertFalse((self.root / "native.history").exists())
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertFalse(self.display.codec_commands)

    def test_dolby_wrong_level_ack_denied(self):
        self.install_dovi_fixture()
        self.display.dovi_wrong_level=True
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=15),1)
        self.assertFalse((self.root / "native.history").exists())
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertIn("".join("did not acknowledge exact Dolby Vision P8.1".split()), "".join(launcher.stdout.read().split()))

    def test_dolby_legacy_native_probe_denied(self):
        self.install_dovi_fixture("legacydovi")
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=10),1)
        self.assertFalse((self.root / "adb-args").exists())
        self.assertFalse((self.root / "native.history").exists())

    def test_dolby_native_failure_never_falls_back(self):
        self.install_dovi_fixture("fail")
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=20),1)
        self.assertEqual(len((self.root / "native.history").read_text().splitlines()),1)
        self.assertFalse((self.root / "encoder.history").exists())
        # Windows PowerShell may wrap an error string mid-word after a long path.
        self.assertIn("Nofallbackallowed", "".join(launcher.stdout.read().split()))

    def test_dolby_receiver_activation_timeout_never_falls_back(self):
        self.install_dovi_fixture()
        self.display.dovi_activate=False
        launcher=self.start()
        self.wait_native_history(launcher,1)
        self.assertEqual(launcher.wait(timeout=30),1)
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertIn("did not activate within 18 seconds", " ".join(launcher.stdout.read().split()))

    def test_native_hdr10plus_rates_without_python_and_ack_each_connection(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        config=self.root / "vrfusion_stream_cfg.json"
        config.write_text('{"codec":"hevc_hdr10plus","fps":120,"bitrate_mbps":50}', encoding="ascii")
        caps=b";HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1\n"
        self.display.reply=b"STAT:DISPLAY_HZ=120"+caps
        launcher=self.start()
        previous=None
        for index, rate in enumerate(("120","59.94","90","120"),1):
            self.display.reply=b"STAT:DISPLAY_HZ="+rate.encode()+caps
            row=self.wait_native_history(launcher,index)[-1]
            self.assertEqual(row[row.index("--fps")+1],rate)
            self.assertEqual(row[row.index("--hdr")+1],"hdr10plus")
            self.assertNotIn("--codec",row)
            self.assertEqual(self.display.codec_commands,[b"CODEC HEVC_HDR10PLUS\n"]*index)
            if previous: self.assertTrue(previous(1000))
            previous=self.encoder_handle(int(row[0]))
        self.assertEqual((self.root / "native.probeplus").read_text().splitlines(),["probeplus"])
        self.assertFalse((self.root / "helper.history").exists())
        self.assertFalse((self.root / "encoder.history").exists())
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(previous(1000))

    def test_active_hdr10plus_revoked_intent_stops_without_fallback(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        config = self.root / "vrfusion_stream_cfg.json"
        config.write_text('{"codec":"hevc_hdr10plus","fps":120,"bitrate_mbps":50}', encoding="ascii")
        original = config.read_bytes()
        self.display.reply = b"STAT:DISPLAY_HZ=120;HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1\n"
        launcher = self.start()
        first = self.wait_native_history(launcher, 1)[0]
        wait = self.encoder_handle(int(first[0]))
        self.assertTrue(self.display.codec_intent_requested)
        self.display.codec_intent_accept = False
        self.display.codec_intent_requested = False
        self.assertEqual(launcher.wait(timeout=12), 1)
        self.assertTrue(wait(1000))
        self.assertEqual((self.root / "native.stopped").read_text().strip(), first[0])
        self.assertEqual(self.display.codec_commands, [b"CODEC HEVC_HDR10PLUS\n"])
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertEqual(config.read_bytes(), original)
        # WinPS 5.1 sometimes wraps the diagnostic inside "revoked".
        # Match the entire expected message, allowing only CRLF/indentation.
        import re
        expected="Phone revoked support for active hevc_hdr10plus; stopping the owned encoder without fallback."
        wrapped=r"(?:\r?\n[ \t]*)?".join(r"(?:[ \t]+|\r?\n[ \t]*)" if ch==" " else re.escape(ch) for ch in expected)
        self.assertRegex(launcher.stdout.read(),wrapped)

    def test_native_hdr10plus_failure_caps_raw_without_sdr_or_native_retry(self):
        import importlib.util
        if importlib.util.find_spec("numpy") is None:
            self.skipTest("HDR10+ runtime not installed")
        self.install_adb_fixture("usb")
        self.install_native_fixture("fail")
        config=self.root / "vrfusion_stream_cfg.json"
        config.write_text('{"codec":"hevc_hdr10plus","fps":120,"bitrate_mbps":50}', encoding="ascii")
        helper=self.root / "tools" / "hdr10plus" / "stream.py"
        helper.parent.mkdir(parents=True)
        helper.write_text("import sys,time,os,json\nfrom pathlib import Path\nargs=dict(zip(sys.argv[1::2],sys.argv[2::2]))\nPath('helper.history').write_text(json.dumps({'pid':os.getpid(),**args})+'\\n')\nPath('helper.fps').write_text(args['--fps'])\nwhile not Path(args['--stop-file']).exists(): time.sleep(.025)\n",encoding="ascii")
        self.display.reply=b"STAT:DISPLAY_HZ=120;HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1\n"
        launcher=self.start()
        self.wait_native_history(launcher,1)
        deadline=time.monotonic()+15
        while not (self.root / "helper.fps").exists() and time.monotonic()<deadline:
            if launcher.poll() is not None: self.fail(self._launcher_failure_output(launcher))
            time.sleep(.05)
        self.assertEqual((self.root / "helper.fps").read_text(),"60")
        self.assertEqual(self.display.codec_commands,[b"CODEC HEVC_HDR10PLUS\n"]*2)
        self.assertEqual(len((self.root / "native.history").read_text().splitlines()),1)
        self.assertFalse((self.root / "encoder.history").exists())
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertIn("raw HDR10+ helper (up to 60 FPS)",launcher.stdout.read())

    def test_hdr10plus_owned_helper_rate_and_stop_file(self):
        import importlib.util
        if importlib.util.find_spec("numpy") is None:
            self.skipTest("HDR10+ runtime not installed")
        self.install_adb_fixture("usb")
        self.install_native_fixture("badplus")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"hevc_hdr10plus","fps":120,"bitrate_mbps":50}', encoding="ascii")
        helper = self.root / "tools" / "hdr10plus" / "stream.py"
        helper.parent.mkdir(parents=True)
        helper.write_text(r'''
import json, os, sys, time
from pathlib import Path
args = dict(zip(sys.argv[1::2], sys.argv[2::2]))
with open('helper.history','a',encoding='utf-8') as f:
    f.write(json.dumps({'pid':os.getpid(), **args})+'\n')
while not Path(args['--stop-file']).exists(): time.sleep(.025)
with open('helper.stopped','a',encoding='utf-8') as f:
    f.write(str(os.getpid())+'\n')
''', encoding="ascii")
        self.display.reply = b"STAT:DISPLAY_HZ=120;HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1\n"
        launcher = self.start()
        import json
        def history(n):
            until = time.monotonic() + 12
            path = self.root / 'helper.history'
            while time.monotonic() < until:
                if launcher.poll() is not None:
                    self.fail(self._launcher_failure_output(launcher))
                rows = path.read_text().splitlines() if path.exists() else []
                if len(rows) >= n:
                    return [json.loads(row) for row in rows]
                time.sleep(.05)
            self.fail("HDR10+ helper did not start")
        first = history(1)[0]
        self.assertEqual(first['--fps'], '60')
        self.assertEqual(first['--source-fps'], '120')
        self.assertEqual(self.display.codec_commands, [b"CODEC HEVC_HDR10PLUS\n"])
        self.assertTrue(self.display.codec_intent_requested)
        self.assertEqual(first['--host'], '127.0.0.1')
        self.assertEqual(first['--port'], '6004')
        self.assertEqual(first['--input'], r'\\.\pipe\vrfusion_stream_sbs2160')
        self.assertEqual(first['--ffmpeg'], str(self.encoder))
        first_exit = self.encoder_handle(first['pid'])
        self.display.reply = b"STAT:DISPLAY_HZ=59.94;HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1\n"
        second = history(2)[1]
        self.assertEqual(second['--fps'], '59.94')
        self.assertEqual(self.display.codec_commands, [b"CODEC HEVC_HDR10PLUS\n", b"CODEC HEVC_HDR10PLUS\n"])
        self.assertTrue(self.display.codec_intent_requested)
        self.assertNotEqual(first['--stop-file'], second['--stop-file'])
        self.assertTrue(first_exit(1000))
        self.assertFalse(Path(first['--stop-file']).exists())
        second_exit = self.encoder_handle(second['pid'])
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5), 0)
        self.assertTrue(second_exit(1000))
        self.assertFalse(Path(second['--stop-file']).exists())
        self.assertEqual((self.root / 'helper.stopped').read_text().splitlines(), [str(first['pid']), str(second['pid'])])
        self.assertFalse((self.root / 'encoder.history').exists())
        self.assertEqual(sum('|shell|' in row and 'am start' in row for row in (self.root / 'adb-args').read_text().splitlines()), 1)

    def test_hdr10plus_codec_intent_old_apk_refuses_before_encoder(self):
        import importlib.util
        if importlib.util.find_spec("numpy") is None:
            self.skipTest("HDR10+ runtime not installed")
        self.install_adb_fixture("usb")
        config=self.root / "vrfusion_stream_cfg.json"
        config.write_text('{"codec":"hevc_hdr10plus","fps":120,"bitrate_mbps":50}', encoding="ascii")
        original=config.read_bytes()
        helper=self.root / "tools" / "hdr10plus" / "stream.py"
        helper.parent.mkdir(parents=True)
        helper.write_text("from pathlib import Path; Path('unexpected.helper').touch()", encoding="ascii")
        self.display.codec_intent_supported=False
        self.display.reply=b"STAT:DISPLAY_HZ=120;HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1\n"
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=20),1)
        self.assertIn(b"CODEC HEVC_HDR10PLUS\n",self.display.codec_commands)
        self.assertFalse((self.root / "unexpected.helper").exists())
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertEqual(config.read_bytes(),original)
        self.assertIn("".join("did not acknowledge HDR10+ AU intent".split()), "".join(launcher.stdout.read().split()))

    def test_ordinary_codec_intent_legacy_ack_preserves_stream(self):
        self.install_adb_fixture("usb")
        self.display.codec_intent_supported=False
        self.display.set_rate("60")
        launcher=self.start()
        row=self.wait_encoder_history(launcher,1)[0]
        self.assertEqual(row[row.index("-c:v")+1],"h264_nvenc")
        self.assertEqual(self.display.codec_commands,[b"CODEC H264\n"])
        wait=self.encoder_handle(int(row[0]))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(wait(1000))

    def test_ordinary_codec_intent_modern_reset_refusal_blocks_stream(self):
        self.install_adb_fixture("usb")
        self.display.codec_intent_requested=True
        self.display.codec_intent_accept=False
        self.display.set_rate("60")
        launcher=self.start()
        self.assertEqual(launcher.wait(timeout=15),1)
        self.assertIn(b"CODEC H264\n",self.display.codec_commands)
        self.assertFalse((self.root / "encoder.history").exists())
        self.assertIn("".join("did not acknowledge ordinary codec intent reset".split()), "".join(launcher.stdout.read().split()))

    def test_late_initial_h264_status_avoids_raw_startup_burst(self):
        self.install_adb_fixture("usb")
        self.install_native_fixture("ok")
        (self.root / "vrfusion_stream_cfg.json").write_text('{"codec":"h264","fps":120,"bitrate_mbps":50}', encoding="ascii")
        # The app can answer before the real display service is ready.
        self.display.reply = b"STAT:H264_DECODE=1\n"
        launcher = self.start()
        until = time.monotonic() + 10
        while len(self.display.requests) < 1 and time.monotonic() < until:
            time.sleep(.025)
        self.assertGreaterEqual(len(self.display.requests),1)
        time.sleep(.6)  # intentionally later than the previous 550ms deadline
        self.display.reply = b"STAT:DISPLAY_HZ=59.94;H264_DECODE=1\n"
        native = self.wait_native_history(launcher,1)[0]
        self.assertEqual(native[native.index("--codec")+1],"h264")
        self.assertEqual(native[native.index("--fps")+1],"59.94")
        self.assertFalse((self.root / "encoder.history").exists(),"raw encoder launched before late actual display status")
        wait=self.encoder_handle(int(native[0]))
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertTrue(wait(1000))

    def test_stop_interrupts_initial_refresh_wait_without_encoder(self):
        self.install_adb_fixture("usb")
        self.display.reply = None
        launcher = self.start()
        until=time.monotonic()+10
        while not self.display.requests and time.monotonic()<until:time.sleep(.02)
        self.assertTrue(self.display.requests)
        before=time.monotonic()
        stopped=self.stop()
        self.assertEqual(stopped.returncode,0,(stopped.stdout,stopped.stderr))
        self.assertLess(time.monotonic()-before,4)
        self.assertEqual(launcher.wait(timeout=5),0)
        self.assertFalse((self.root / "encoder.history").exists())

    def test_stop_with_silent_status_socket(self):
        self.install_adb_fixture("usb")
        self.display.reply = None
        launcher = self.start()
        wait_encoder = self.encoder_handle(self.wait_encoder_pid(launcher))
        before_count = len(self.display.requests)
        until = time.monotonic() + 3
        while len(self.display.requests) == before_count and time.monotonic() < until:
            time.sleep(0.05)
        self.assertGreater(len(self.display.requests), before_count)
        before = time.monotonic()
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        self.assertLess(time.monotonic() - before, 4)
        self.assertTrue(wait_encoder(1000))
        self.assertEqual(launcher.wait(timeout=5), 0)

    def test_stop_while_experimental_encoder_waits_for_video(self):
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen()
            listener.settimeout(10)
            launcher = self.start(marker_port=listener.getsockname()[1])
            encoder_exited = self.encoder_handle(self.wait_encoder_pid(launcher))
            with listener.accept()[0] as peer:
                # Encoder opens its pipes but writes nothing. Stop must end the blocked read.
                stopped = self.stop()
                self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
                self.assertTrue(encoder_exited(3000))
                peer.settimeout(3)
                self.assertEqual(peer.recv(1), b"")
                launcher.communicate(timeout=7)
                self.assertEqual(launcher.returncode, 0)

    def test_stop_interrupts_hung_adb_discovery(self):
        self.install_adb_fixture("hang-devices")
        launcher = self.start()
        wait = self.encoder_handle(self.wait_adb_pid(launcher))
        before = time.monotonic()
        stopped = self.stop()
        launch_output, _ = launcher.communicate(timeout=5)
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr, launch_output))
        self.assertIn("status=stopped", stopped.stdout)
        self.assertLess(time.monotonic() - before, 4)
        self.assertTrue(wait(0))
        self.assertEqual(launcher.wait(timeout=5), 0)
        self.assertFalse((self.root / "encoder.pid").exists())

    def test_wireless_start_resolves_rotated_port_without_switching_explicit_serial(self):
        self.install_adb_fixture("rotated-wireless")
        adb_args = self.root / "adb-args"
        self.mock_launcher.write_text(WRAPPER.replace("-PhoneAddress $Phone",
            "-PhoneAddress $Phone -AdbSerial adb-old._adb-tls-connect._tcp"))
        exact = self.start()
        output=exact.communicate(timeout=10)[0]
        # WinPS 5.1 can wrap the error message mid-word when a long fixture
        # path consumes the terminal width. Match the complete diagnostic,
        # allowing only the terminal's inserted line break/indentation.
        import re
        expected="Selected ADB device is not connected/authorized."
        wrapped=r"(?:\r?\n[ \t]*)?".join(r"(?:[ \t]+|\r?\n[ \t]*)" if ch==" " else re.escape(ch) for ch in expected)
        self.assertRegex(output,wrapped)
        self.assertNotEqual(exact.returncode, 0)
        self.assertEqual(adb_args.read_text().splitlines(), ["devices"])

        self.mock_launcher.write_text(WRAPPER)
        automatic = self.start()
        self.wait_encoder_pid(automatic)
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        automatic.communicate(timeout=7)
        self.assertEqual(automatic.returncode, 0)
        self.assertEqual((self.root / "encoder-args").read_text().splitlines()[-1],
                         "tcp://192.0.2.33:6004")
        rows = adb_args.read_text().splitlines()
        self.assertEqual([row for row in rows if row.startswith("connect|")], ["connect|192.0.2.33:39501"])
        self.assertEqual([row.split("|")[:3] for row in rows if "|shell|" in row],
                         [["-s", "192.0.2.33:39501", "shell"]])
        self.assertFalse(any("|forward|" in row for row in rows))
        binds=[r.split() for r in self.imu.requests if r.startswith("BIND_IMU_SESSION ")]
        self.assertEqual(len(binds),1)
        self.assertEqual(binds[0][1],"192.0.2.33")
        self.assertIn("UNBIND_IMU_SESSION "+binds[0][2],self.imu.requests)

    def primary_forward_cleanup_case(self, rows, *, result, removed, remaining, failure=None):
        self.install_adb_fixture("usb")
        self.display.set_rate("60")
        launcher=self.start()
        first=self.wait_encoder_history(launcher,1)[0]
        encoder_exit=self.encoder_handle(int(first[0]))
        forwards=self.root/"adb-forwards"
        self.assertEqual(forwards.read_text().splitlines(),["MockUSB tcp:6004 tcp:6004", "MockUSB tcp:9552 tcp:9552"])
        # External replacement/removal is modeled only in the isolated fake
        # ADB state; no real routes, device or SteamVR are accessed.
        forwards.write_text("".join(row+"\n" for row in rows),encoding="ascii")
        if failure:
            (self.root/failure).touch()
        before=time.monotonic()
        if failure=="fixture-forward-list-hang-once":
            from concurrent.futures import ThreadPoolExecutor
            with ThreadPoolExecutor() as pool:
                stopping=pool.submit(self.stop)
                wait_adb=self.encoder_handle(self.wait_adb_pid(launcher))
                stopped=stopping.result(timeout=12)
            self.assertTrue(wait_adb(0))
        else:
            stopped=self.stop()
        self.assertEqual(stopped.returncode,result,(stopped.stdout,stopped.stderr))
        self.assertIn("status=stopped" if result==0 else "status=failed",stopped.stdout)
        self.assertLess(time.monotonic()-before,8)
        self.assertEqual(launcher.wait(timeout=10),result)
        self.assertTrue(encoder_exit(1000))
        self.assertIsNone(self.display.pc_token)
        self.assertTrue(any(command==b"PC_STOP" for command,_ in self.display.pc_lease_commands))
        self.assertIsNone(self.imu.bound)
        self.assertEqual(forwards.read_text().splitlines(),remaining)
        commands=(self.root/"adb-args").read_text().splitlines()
        self.assertEqual([row for row in commands if "|--remove|" in row],
                         [f"-s|MockUSB|forward|--remove|tcp:{port}" for port in removed])
        self.assertEqual(commands.count("forward|--list"),2)
        # Exact checks happen before the corresponding destructive command;
        # unrelated private inventory rows must not appear in launcher output.
        for port in removed:
            ix=commands.index(f"-s|MockUSB|forward|--remove|tcp:{port}")
            self.assertEqual(commands[ix-1],"forward|--list")
        output=launcher.stdout.read()
        self.assertNotIn("fixture-private-other",output)
        self.assertNotIn("tcp:7777",output)
        if failure=="fixture-forward-list-hang-once":
            self.assertFalse((self.root/failure).exists())

    def test_primary_forward_cleanup_exact_and_unrelated_untouched(self):
        unrelated="fixture-private-other tcp:6111 localabstract:fixture"
        self.primary_forward_cleanup_case(["MockUSB tcp:6004 tcp:6004","MockUSB tcp:9552 tcp:9552",unrelated],
                                          result=0,removed=[6004,9552],remaining=[unrelated])

    def test_primary_forward_cleanup_replacement_never_removed(self):
        replacement="MockUSB tcp:6004 tcp:7777"
        self.primary_forward_cleanup_case([replacement,"MockUSB tcp:9552 tcp:9552"],
                                          result=1,removed=[9552],remaining=[replacement])

    def test_primary_forward_cleanup_foreign_serial_never_removed(self):
        foreign="fixture-private-other tcp:6004 tcp:6004"
        self.primary_forward_cleanup_case([foreign,"MockUSB tcp:9552 tcp:9552"],
                                          result=1,removed=[9552],remaining=[foreign])

    def test_primary_forward_cleanup_ambiguous_never_removed(self):
        duplicate="MockUSB tcp:6004 tcp:6004"
        self.primary_forward_cleanup_case([duplicate,duplicate,"MockUSB tcp:9552 tcp:9552"],
                                          result=1,removed=[9552],remaining=[duplicate,duplicate])

    def test_primary_forward_cleanup_absent_is_already_clean(self):
        self.primary_forward_cleanup_case(["MockUSB tcp:9552 tcp:9552"],
                                          result=0,removed=[9552],remaining=[])

    def test_primary_forward_cleanup_malformed_receipt_never_removed(self):
        rows=["MockUSB tcp:6004","MockUSB tcp:9552 tcp:9552"]
        self.primary_forward_cleanup_case(rows,result=1,removed=[],remaining=rows)

    def test_primary_forward_cleanup_noncanonical_tcp_is_not_proof_of_absence(self):
        rows=["MockUSB tcp:06004 tcp:6004","MockUSB tcp:9552 tcp:9552"]
        self.primary_forward_cleanup_case(rows,result=1,removed=[],remaining=rows)

    def test_primary_forward_cleanup_list_failure_never_removed(self):
        rows=["MockUSB tcp:6004 tcp:6004","MockUSB tcp:9552 tcp:9552"]
        self.primary_forward_cleanup_case(rows,result=1,removed=[],remaining=rows,
                                          failure="fixture-forward-list-fail")

    def test_primary_forward_cleanup_list_timeout_continues_other_port(self):
        first="MockUSB tcp:6004 tcp:6004"
        self.primary_forward_cleanup_case([first,"MockUSB tcp:9552 tcp:9552"],
                                          result=1,removed=[9552],remaining=[first],
                                          failure="fixture-forward-list-hang-once")

    def test_early_cancel_with_failed_cleanup_returns_nonzero(self):
        self.install_adb_fixture("hang-cleanup")
        # Inject cancellation immediately after a genuine owned forward ACK,
        # before any encoder or phone command. Exercise the original next
        # cancellation check inside the production nested forward loop.
        text=self.launcher.read_text(encoding="utf-8")
        anchor="$forwards += $port"
        self.assertEqual(text.count(anchor),1)
        self.launcher.write_text(text.replace(anchor,anchor+"; [void]$stopEvent.Set()"),encoding="utf-8")
        launcher=self.start()
        output,_=launcher.communicate(timeout=20)
        self.assertEqual(launcher.returncode,1,output)
        self.assertFalse((self.root / "encoder.pid").exists())
        rows=(self.root / "adb-args").read_text().splitlines()
        self.assertEqual([row for row in rows if "|forward|" in row],[
            "-s|MockUSB|forward|--no-rebind|tcp:6004|tcp:6004", "-s|MockUSB|forward|--remove|tcp:6004"])

    def test_stop_reports_hung_adb_cleanup_and_still_removes_other_owned_port(self):
        from concurrent.futures import ThreadPoolExecutor
        self.install_adb_fixture("hang-cleanup")
        launcher = self.start()
        wait_encoder = self.encoder_handle(self.wait_encoder_pid(launcher))
        before = time.monotonic()
        with ThreadPoolExecutor() as pool:
            stopping = pool.submit(self.stop)
            wait_adb = self.encoder_handle(self.wait_adb_pid(launcher))
            stopped = stopping.result(timeout=12)
        self.assertEqual(stopped.returncode, 1, (stopped.stdout, stopped.stderr))
        self.assertIn("status=failed", stopped.stdout)
        self.assertLess(time.monotonic() - before, 8)
        self.assertTrue(wait_encoder(0))
        self.assertTrue(wait_adb(0))
        self.assertEqual(launcher.wait(timeout=5), 1)
        rows = (self.root / "adb-args").read_text().splitlines()
        shell = next(row for row in rows if row.startswith("-s|MockUSB|shell|") and "am start" in row)
        self.assertEqual(shell.count("|"), 3)  # One remote command, no Windows shell re-interpretation.
        self.assertTrue(shell.endswith("--es extra_ip 192.0.2.99"))
        removal = [row for row in rows if "|--remove|" in row]
        self.assertEqual(removal, ["-s|MockUSB|forward|--remove|tcp:6004", "-s|MockUSB|forward|--remove|tcp:9552"])

    def test_stop_during_forward_creation_removes_only_acknowledged_port(self):
        self.install_adb_fixture("slow-forward")
        launcher = self.start()
        marker = self.root / "forward-started"
        until = time.monotonic() + 8
        while not marker.exists() and launcher.poll() is None and time.monotonic() < until:
            time.sleep(0.02)
        self.assertTrue(marker.exists())
        stopped = self.stop()
        launch_output, _ = launcher.communicate(timeout=6)
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr, launch_output))
        self.assertIn("status=stopped", stopped.stdout)
        self.assertEqual(launcher.returncode, 0)
        self.assertFalse((self.root / "encoder.pid").exists())
        rows = (self.root / "adb-args").read_text().splitlines()
        self.assertEqual([row for row in rows if "|forward|" in row], [
            "-s|MockUSB|forward|--no-rebind|tcp:6004|tcp:6004", "-s|MockUSB|forward|--remove|tcp:6004",
        ])

    def test_device_listing_recovers_from_one_timeout_without_reconnecting(self):
        self.install_adb_fixture("slow-first-list")
        launcher = self.start()
        self.encoder_handle(self.wait_encoder_pid(launcher))
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        self.assertEqual(launcher.wait(timeout=5), 0)
        rows = (self.root / "adb-args").read_text().splitlines()
        self.assertEqual(rows.count("devices"), 2)
        self.assertFalse(any(row.startswith("connect|") for row in rows))

    def test_forward_ack_is_not_blocked_by_a_process_holding_adb_output(self):
        self.install_adb_fixture("inherit-pipe")
        launcher = self.start()
        wait_daemon = self.encoder_handle(self.wait_adb_pid(launcher))
        wait_encoder = self.encoder_handle(self.wait_encoder_pid(launcher))
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        self.assertIn("status=stopped", stopped.stdout)
        self.assertTrue(wait_encoder(0))
        self.assertFalse(wait_daemon(0))  # Stop never kills the peer holding the streams.
        self.assertEqual(launcher.wait(timeout=5), 0)
        rows = (self.root / "adb-args").read_text().splitlines()
        self.assertIn("-s|MockUSB|forward|--remove|tcp:6004", rows)

    def test_stop_from_batch_with_different_temp(self):
        foreign_dir = self.root / "foreign"
        foreign_dir.mkdir()
        foreign_exe = foreign_dir / self.encoder.name
        shutil.copyfile(self.encoder, foreign_exe)
        foreign = subprocess.Popen([str(foreign_exe)], creationflags=subprocess.CREATE_NO_WINDOW)

        def close_foreign():
            if foreign.poll() is None:
                foreign.kill()
            foreign.wait(timeout=5)

        self.addCleanup(close_foreign)
        launcher = self.start()
        encoder_exited = self.encoder_handle(self.wait_encoder_pid(launcher))
        ffmpeg_args = (self.root / "encoder-args").read_text().splitlines()
        self.assertEqual(ffmpeg_args[ffmpeg_args.index("-video_size") + 1], "2160x1080")
        self.assertEqual(ffmpeg_args[ffmpeg_args.index("-i") + 1], r"\\.\pipe\vrfusion_stream_sbs2160")
        duplicate = self.start()
        self.assertIn("VRFUSION_START status=already_running", duplicate.communicate(timeout=6)[0])
        self.assertEqual(duplicate.returncode, 0)
        stop_result = self.stop()
        self.assertEqual(stop_result.returncode, 0, (stop_result.stdout, stop_result.stderr))
        self.assertEqual(stop_result.stdout.strip(), "VRFUSION_STOP status=stopped")
        self.assertTrue(encoder_exited(3000))
        out, _ = launcher.communicate(timeout=7)
        self.assertEqual(launcher.returncode, 0, out)
        self.assertIn("VRFUSION_START status=accepted", out)
        self.assertIsNone(foreign.poll())
        idle = self.stop()
        self.assertEqual(idle.returncode, 0, (idle.stdout, idle.stderr))
        self.assertEqual(idle.stdout.strip(), "VRFUSION_STOP status=idle")



    def wait_ready(self, owner, marker):
        until = time.monotonic() + 8
        while not (self.root / marker).exists() and time.monotonic() < until:
            if owner.poll() is not None:
                self.fail(owner.communicate()[0])
            time.sleep(0.05)
        self.assertTrue((self.root / marker).exists())

    def start_peer(self, mode):
        script = self.root / "control_peer.ps1"
        script.write_text(WINDOWS_CONTROL_PEER)
        peer = subprocess.Popen(
            self.shell(script, "-Mode", mode), env=self.env("start"), cwd=self.root,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        self.addCleanup(self.cleanup_launcher, peer)
        self.wait_ready(peer, "peer.ready")
        return peer

    def test_stop_during_startup_and_second_stop_are_consistent(self):
        from concurrent.futures import ThreadPoolExecutor

        launcher = self.start(slow=True)
        self.wait_ready(launcher, "starting")
        with ThreadPoolExecutor(max_workers=2) as pool:
            clients = [pool.submit(self.stop, "stop" + str(i)) for i in range(2)]
            results = [client.result() for client in clients]
        self.assertTrue(all(result.returncode == 0 for result in results))
        self.assertEqual(
            {result.stdout.strip() for result in results},
            {"VRFUSION_STOP status=stopped", "VRFUSION_STOP status=idle"},
        )
        self.assertIn("VRFUSION_START status=accepted", launcher.communicate(timeout=6)[0])
        self.assertFalse((self.root / "encoder.pid").exists())

    def test_old_local_launcher_receives_only_exact_token(self):
        peer = self.start_peer("legacy")
        stop_result = self.stop(temp="start")
        self.assertEqual(stop_result.returncode, 0, (stop_result.stdout, stop_result.stderr))
        self.assertEqual(stop_result.stdout.strip(), "VRFUSION_STOP status=stopped")
        out = peer.communicate(timeout=5)[0]
        self.assertEqual(peer.returncode, 0, out)

    def test_stop_reports_cleanup_failure(self):
        self.start_peer("failed")
        stop_result = self.stop()
        self.assertEqual(stop_result.returncode, 1, (stop_result.stdout, stop_result.stderr))
        self.assertEqual(stop_result.stdout.strip(), "VRFUSION_STOP status=failed")
        self.assertIn("could not finish cleanup", stop_result.stderr)

    def test_stop_accepts_cleanup_ack_after_old_15_second_limit(self):
        self.start_peer("delayed")
        stop_result = self.stop()
        self.assertEqual(stop_result.returncode, 0, (stop_result.stdout, stop_result.stderr))
        self.assertEqual(stop_result.stdout.strip(), "VRFUSION_STOP status=stopped")

    def test_stop_without_acknowledgement_times_out(self):
        # Exercise the actual Stop protocol with a short deadline in this
        # isolated script copy instead of adding a 45s delay to every suite.
        script = self.launcher.read_text(encoding="utf-8")
        anchor = "$stopAckTimeoutMs = 45000"
        self.assertEqual(script.count(anchor), 1)
        self.launcher.write_text(script.replace(anchor, "$stopAckTimeoutMs = 1000"), encoding="utf-8")
        self.start_peer("timeout")
        stop_result = self.stop()
        self.assertEqual(stop_result.returncode, 2, (stop_result.stdout, stop_result.stderr))
        self.assertEqual(stop_result.stdout.strip(), "VRFUSION_STOP status=timeout")
        self.assertIn("not confirmed cleanup", stop_result.stderr)


class WifiRecoveryHelpers(unittest.TestCase):
    def test_wifi_retry_backoff_and_transient_native_error(self):
        shell = shutil.which("powershell.exe") or shutil.which("pwsh")
        if not shell:
            self.skipTest("PowerShell not found")
        script = r"""
$errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER,[ref]$null,[ref]$errors)
if($errors.Count){throw ($errors -join "`n")}
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Test-TransientNativeNetworkError','Get-StreamRetryDelayMs','Get-NativeRetryDelayMs','Test-StableNativeInterval','Get-NextStreamFailureStreak','Initialize-RefreshProbeObserver','Observe-AbandonedTask','Close-StreamReaders')},$true)) {
    Invoke-Expression $n.Extent.Text
}
foreach($msg in @('GPU_NATIVE_FAILED: TCP send failed/timeout','TCP send failed/timeout','GPU_NATIVE_FAILED: connect timed out/failed','GPU_QA_FAILED: TCP send failed/timeout','GPU_NATIVE_FAILED: connect failed','GPU_NATIVE_FAILED: connect SO_ERROR','GPU_NATIVE_FAILED: connect timed out/failed stage=SO_ERROR WSA=10061','GPU_NATIVE_FAILED: TCP send failed/timeout stage=closed WSA=0')) {
    if(!(Test-TransientNativeNetworkError $msg)){throw "Expected transient match: $msg"}
}
foreach($msg in @('GPU_NATIVE_FAILED: NVENC=1 bad state','GPU_NATIVE_FAILED: invalid codec AU','','producer generation/epoch/status/heartbeat changed','GPU_NATIVE_FAILED: connect failed unexpected','GPU_NATIVE_FAILED: TCP send failed/timeout stage=bogus WSA=1','GPU_NATIVE_FAILED: connect timed out/failed stage=send WSA=1')) {
    if(Test-TransientNativeNetworkError $msg){throw "Unexpected transient match: $msg"}
}
if(Test-TransientNativeNetworkError $null){throw 'Null matched transient'}
if((Get-StreamRetryDelayMs 1) -ne 1000 -or (Get-StreamRetryDelayMs 2) -ne 2000 -or (Get-StreamRetryDelayMs 3) -ne 4000 -or (Get-StreamRetryDelayMs 4) -ne 8000 -or (Get-StreamRetryDelayMs 10) -ne 8000){throw 'Bad stream backoff'}
if((Get-NativeRetryDelayMs 0) -ne 15000 -or (Get-NativeRetryDelayMs 1) -ne 30000 -or (Get-NativeRetryDelayMs 2) -ne 60000 -or (Get-NativeRetryDelayMs 5) -ne 60000){throw 'Bad native backoff'}
if((Test-StableNativeInterval $null 40000) -or (Test-StableNativeInterval 11000 20000) -or (Test-StableNativeInterval 11000 30999) -or !(Test-StableNativeInterval 11000 31000) -or !(Test-StableNativeInterval 0 20000)){throw 'Native retry reset before actual stable ACTIVE interval'}
if((Get-NextStreamFailureStreak 0 0) -ne 1 -or (Get-NextStreamFailureStreak 1 9000) -ne 2 -or (Get-NextStreamFailureStreak 3 9999) -ne 4 -or (Get-NextStreamFailureStreak 4 2000) -ne 4 -or (Get-NextStreamFailureStreak 4 10000) -ne 1){throw 'Raw retry reset or saturation incorrect'}
Initialize-RefreshProbeObserver
$script:closedReaders=0
$bad=New-Object PSObject;$bad|Add-Member -MemberType ScriptMethod -Name Dispose -Value {$script:closedReaders++;throw 'synthetic reader close failure'}
$good=New-Object PSObject;$good|Add-Member -MemberType ScriptMethod -Name Dispose -Value {$script:closedReaders++}
$pending=[Threading.Tasks.TaskCompletionSource[int]]::new();$fault=[Threading.Tasks.TaskCompletionSource[int]]::new();$fault.SetException([InvalidOperationException]::new('already faulted'))
$failed=$false;try {Close-StreamReaders $bad $good $pending.Task $fault.Task}catch{$failed=$true}
$pending.SetException([InvalidOperationException]::new('late encoder reader fault'))
if(!$failed -or $script:closedReaders -ne 2 -or !$pending.Task.IsFaulted){throw 'Independent reader cleanup did not run'}
"""
        env = {**os.environ, "VRF_LAUNCHER": str(LAUNCHER)}
        res = subprocess.run([shell, "-NoProfile", "-Command", script], env=env, capture_output=True, text=True, timeout=15)
        self.assertEqual(res.returncode, 0, (res.stdout, res.stderr))


class BoundedNativeHelperOutput(unittest.TestCase):
    """Use the actual launcher pipe reader with harmless local Python children."""

    def run_fixture(self, body):
        shells = list(dict.fromkeys(filter(None, (shutil.which("powershell.exe"), PWSH))))
        if not shells:
            self.skipTest("PowerShell not found")
        preamble = r"""
$ErrorActionPreference='Stop'
$errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER,[ref]$null,[ref]$errors)
if($errors.Count){throw ($errors -join "`n")}
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Initialize-RefreshProbeObserver','Observe-AbandonedTask','Format-NativeArguments','Invoke-SessionAdb')},$true)) {
    Invoke-Expression $n.Extent.Text
}
Initialize-RefreshProbeObserver
$script:cancelled=$false
function Test-Cancelled {return $script:cancelled}
function Assert-SessionPowerLifetime {}
function Update-ImuSession($Lease) {}
function Update-PhoneTrackingLease($Lease) {}
function Update-PcAudioBridge($Audio) {}
$python=$env:VRF_TEST_PYTHON
"""
        env = {**os.environ, "VRF_LAUNCHER": str(LAUNCHER), "VRF_TEST_PYTHON": sys.executable}
        for shell in shells:
            with self.subTest(shell=shell):
                result = subprocess.run([shell, "-NoProfile", "-Command", preamble+body],
                                        env=env, capture_output=True, text=True, timeout=30)
                self.assertEqual(result.returncode, 0, (result.stdout, result.stderr))

    def test_retention_limits_and_structured_output_fail_closed(self):
        self.run_fixture(r"""
# In-memory deterministic proof of bounded retention, independent of OS pipe scheduling.
foreach($count in @(0,4096,4097,1048576)) {
    $memory=[IO.MemoryStream]::new([Text.Encoding]::ASCII.GetBytes(('a'*$count)))
    $reader=[IO.StreamReader]::new($memory)
    try {
        $answer=[VrfusionBoundedReader]::Read($reader,4096).GetAwaiter().GetResult()
        if($answer.Text.Length -ne [Math]::Min(4096,$count) -or $answer.Overflow -ne ($count -gt 4096)){throw 'Capture bound or overflow classification failed'}
    } finally {$reader.Dispose()}
}
$ok=Invoke-SessionAdb $python @('-c','import sys; sys.stdout.write("first\nsecond\n"); sys.stderr.write("note")') -Quiet
if($ok.Code -ne 0 -or $ok.Cancelled -or $ok.Lines.Count -ne 3 -or $ok.Lines[0] -cne 'first' -or $ok.Lines[1] -cne 'second' -or $ok.Lines[2] -cne '' -or $ok.Error -cne 'note'){throw 'Normal exact receipt changed'}
$edge=Invoke-SessionAdb $python @('-c','print("x"*65536,end="")') -Quiet
if($edge.Code -ne 0 -or $edge.Lines.Count -ne 1 -or $edge.Lines[0].Length -ne 65536){throw 'Exact boundary should pass'}
$bad=Invoke-SessionAdb $python @('-c','import sys; sys.stdout.write("GPU_NATIVE_L4_CAPS:V1=1\n"+"x"*2000000); sys.stderr.write("e"*2000000)') -Quiet
if($bad.Code -ne 125 -or $bad.Cancelled -or $bad.Lines.Count -ne 0 -or $bad.Error -cne ''){throw 'Oversized receipt was accepted or leaked its prefix'}
$err=Invoke-SessionAdb $python @('-c','import sys; print("usable"); sys.stderr.write("e"*1000000)') -Quiet
if($err.Code -ne 0 -or $err.Lines[0] -cne 'usable' -or $err.Error -cne ''){throw 'Oversized optional diagnostics changed a valid receipt'}
""")

    def test_forward_ack_with_flood_and_inherited_pipes(self):
        self.run_fixture(r"""
$script:cancelled=$true
# FinishOnStop remains transactional. Read and discard stdout while the child
# is able to exit, even with both pipes larger than OS pipe capacity.
$ack=Invoke-SessionAdb $python @('-c','import sys; sys.stdout.write("x"*2000000); sys.stderr.write("e"*2000000); sys.exit(7)') -FinishOnStop -ExitCodeOnly -Quiet
if($ack.Code -ne 7 -or $ack.Cancelled -or $ack.Lines -or $ack.Error -cne ''){throw 'Flood hid or changed exit ACK'}
# A bounded-lived child inherits both pipes from the exiting helper. Its
# outstanding readers must not hide an exit ACK or wait for EOF/timeout.
$held=Invoke-SessionAdb $python @('-c','import sys,subprocess; subprocess.Popen([sys.executable,"-c","import time; time.sleep(3)"],stdout=sys.stdout,stderr=sys.stderr); sys.exit(9)') -FinishOnStop -ExitCodeOnly -TimeoutMs 1500 -Quiet
if($held.Code -ne 9 -or $held.Cancelled -or $held.Lines){throw 'Inherited pipe hid exit ACK'}
""")

    def test_cancel_and_timeout_do_not_return_partial_output(self):
        self.run_fixture(r"""
$script:cancelled=$true
$cancel=Invoke-SessionAdb $python @('-c','raise Exception("must not run")') -Quiet
if($cancel.Code -ne 124 -or !$cancel.Cancelled -or $cancel.Lines.Count -ne 0){throw 'Pre-start cancellation changed'}
$script:cancelled=$false
$timeout=Invoke-SessionAdb $python @('-c','import sys,time; print("partial",flush=True); time.sleep(3)') -TimeoutMs 400 -Quiet
if($timeout.Code -ne 124 -or $timeout.Cancelled -or $timeout.Lines.Count -ne 0){throw 'Timeout returned partial data'}
""")


if __name__ == "__main__":
    unittest.main(verbosity=2)
