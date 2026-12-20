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
import time
import unittest
import zlib


PWSH = os.environ.get("PWSH") or shutil.which("pwsh") or shutil.which("powershell")
LAUNCHER = Path(__file__).resolve().parents[1] / "Start_VR_Session.ps1"
MARKER = LAUNCHER.with_name("Video_Frame_Marker.cs")
FAKE_ENCODER = r"""
import os, pathlib, sys, time
directory = pathlib.Path(__file__).parent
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
args = sys.argv[1:]
with (directory / "adb.log").open("a") as log:
    log.write(" ".join(args) + "\n")
if args == ["devices"]:
    if mode == "usb-slow":
        time.sleep(2)
    print("List of devices attached")
    if mode.startswith("usb"):
        print("PHONE_USB\tdevice")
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
    print(" inet 192.0.2.33/24")
elif mode == "usb-forward-conflict" and args[-4:] == ["forward", "--no-rebind", "tcp:9552", "tcp:9552"]:
    sys.exit(1)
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


@unittest.skipUnless(PWSH, "requires PowerShell")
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

    def invoke(self, batch=False):
        if batch:
            args = ["cmd.exe", "/d", "/c", "call", str(self.bat), "-ResolveUi"]
        else:
            args = [PWSH, "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(self.launcher), "-ResolveUi"]
        env = os.environ.copy()
        env.update({key: str(self.root) for key in ("TEMP", "TMP", "TMPDIR")})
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

    def test_wireless_discovery_selects_only_unique_connect_service(self):
        script = self.root / "check-discovery.ps1"
        script.write_text(r'''
param([string]$Launcher)
$ErrorActionPreference = 'Stop'
$tokens = $null; $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($Launcher, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw $errors[0] }
$node = $ast.Find({ param($x) $x -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $x.Name -eq 'Find-WirelessDebugService' }, $false)
. ([scriptblock]::Create($node.Extent.Text))
$wanted = 'adb-phone _adb-tls-connect._tcp. 192.0.2.6:38587'
$other = 'adb-other _adb-tls-connect._tcp. 192.0.2.60:38587'
$pair = 'adb-phone _adb-tls-pairing._tcp. 192.0.2.6:39999'
$name, $port = Find-WirelessDebugService @($wanted, $other, $pair, $wanted) '192.0.2.6'
if ($name -cne 'adb-phone._adb-tls-connect._tcp' -or $port -ne '192.0.2.6:38587') { throw 'Wrong connection service' }
if (Find-WirelessDebugService @($wanted, $wanted.Replace('38587', '38588')) '192.0.2.6') { throw 'Ambiguous service selected' }
if (Find-WirelessDebugService @($pair, $other, $wanted.Replace('38587', '65536')) '192.0.2.6') { throw 'Unusable service selected' }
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
        shutil.copyfile(LAUNCHER, self.script)
        self.mock_launcher = self.root / "mock.ps1"
        self.mock_launcher.write_text(WRAPPER)
        self.env = os.environ.copy()
        for key in ("VRFUSION_PHONE_IP", "VRFUSION_PC_IP", "VRFUSION_ADB_SERIAL", "VRFUSION_STEAM_EXE"):
            self.env.pop(key, None)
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

    def test_stop_during_startup(self):
        (self.root / "mode").write_text("usb-slow")
        launcher = self.start()
        log = self.root / "adb.log"
        until = time.monotonic() + 8
        while not log.exists() and time.monotonic() < until:
            time.sleep(0.05)
        self.assertTrue(log.exists())
        self.assert_clean_stop(launcher)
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
param([ValidateSet('legacy','failed','timeout')][string]$Mode)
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
            else { Start-Sleep -Seconds 18 }
        } finally { $stop.Dispose(); $stopped.Dispose(); $failed.Dispose() }
    }
} finally { $owner.ReleaseMutex(); $owner.Dispose() }
"""


@unittest.skipUnless(sys.platform == "win32" and shutil.which("powershell.exe"), "requires Windows PowerShell")
class WindowsStop(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="vrfusion stop fixture ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.launcher = self.root / LAUNCHER.name
        self.bat = self.root / "Stop_VR_Session.bat"
        shutil.copyfile(LAUNCHER, self.launcher)
        shutil.copyfile(LAUNCHER.with_name(self.bat.name), self.bat)
        self.mock_launcher = self.root / "mock.ps1"
        self.mock_launcher.write_text(WRAPPER)
        self.encoder = self.root / "ffmpeg.exe"
        compiler = self.root / "compile.ps1"
        compiler.write_text("""param([string]$Source, [string]$Path)
$ErrorActionPreference = 'Stop'
Add-Type -OutputType ConsoleApplication -OutputAssembly $Path -Path $Source
""")
        source = self.root / "mock.cs"
        source.write_text("""
using System;
using System.IO;
using System.Diagnostics;
using System.Threading;
public class MockEncoder {
    public static void Main() {
        var path = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "encoder.pid");
        File.WriteAllText(path, Process.GetCurrentProcess().Id.ToString());
        Thread.Sleep(Timeout.Infinite);
    }
}
""")
        subprocess.run(self.shell(compiler, "-Source", str(source), "-Path", str(self.encoder)), check=True, timeout=15)

    def install_adb_fixture(self, mode):
        adb_dir = self.root / "platform-tools"
        adb_dir.mkdir()
        (self.root / "adb-mode").write_text(mode)
        source = self.root / "adb_mock.cs"
        source.write_text(r'''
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
        if (mode == "rotated-wireless") {
            if (listing) Console.WriteLine("List of devices attached\nMockUSB\tdevice" +
                (File.Exists(Path.Combine(root, "new-port")) ? "\n192.0.2.33:39501\tdevice" : ""));
            if (args.Length == 2 && args[0] == "mdns" && args[1] == "services")
                Console.WriteLine("adb-new _adb-tls-connect._tcp. 192.0.2.33:39501");
            if (args.Length == 2 && args[0] == "connect" && args[1] == "192.0.2.33:39501")
                File.WriteAllText(Path.Combine(root, "new-port"), "1");
        } else if (listing) Console.WriteLine("List of devices attached\nMockUSB\tdevice");
    }
}
''', encoding="ascii")
        subprocess.run(self.shell(self.root / "compile.ps1", "-Source", str(source), "-Path", str(adb_dir / "adb.exe")),
                       check=True, timeout=15)
        self.mock_launcher.write_text(WRAPPER.replace("-PhoneAddress $Phone", "-PhoneAddress $Phone -AdbSerial MockUSB"))

    def wait_adb_pid(self, launcher):
        until = time.monotonic() + 10
        pidfile = self.root / "adb-hang.pid"
        while time.monotonic() < until:
            if pidfile.exists() and (pid := pidfile.read_text().strip()).isdigit():
                return int(pid)
            if launcher.poll() is not None:
                self.fail(launcher.communicate()[0])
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
        return env

    def stop(self, temp="stop"):
        return subprocess.run(
            ["cmd.exe", "/d", "/c", "call", str(self.bat)], cwd=self.root,
            env=self.env(temp), capture_output=True, text=True, timeout=24,
        )

    def start(self, slow=False, marker_port=None):
        env = self.env("start")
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
            ), encoding="utf-8")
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

    @staticmethod
    def cleanup_launcher(launcher):
        if launcher.poll() is None:
            subprocess.run(
                ["taskkill.exe", "/T", "/F", "/PID", str(launcher.pid)],
                capture_output=True, timeout=8, creationflags=subprocess.CREATE_NO_WINDOW,
            )
        launcher.communicate(timeout=8)

    def wait_encoder_pid(self, launcher):
        until = time.monotonic() + 10
        pidfile = self.root / "encoder.pid"
        while time.monotonic() < until:
            if launcher.poll() is not None:
                self.fail(launcher.communicate()[0])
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
        self.assertIn("Selected ADB device", exact.communicate(timeout=10)[0])
        self.assertNotEqual(exact.returncode, 0)
        self.assertEqual(adb_args.read_text().splitlines(), ["devices"])

        self.mock_launcher.write_text(WRAPPER)
        automatic = self.start()
        self.wait_encoder_pid(automatic)
        stopped = self.stop()
        self.assertEqual(stopped.returncode, 0, (stopped.stdout, stopped.stderr))
        automatic.communicate(timeout=7)
        self.assertEqual(automatic.returncode, 0)
        rows = adb_args.read_text().splitlines()
        self.assertEqual([row for row in rows if row.startswith("connect|")], ["connect|192.0.2.33:39501"])
        self.assertEqual([row.split("|")[:3] for row in rows if "|shell|" in row],
                         [["-s", "192.0.2.33:39501", "shell"]])
        self.assertFalse(any("|forward|" in row for row in rows))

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
        shell = next(row for row in rows if row.startswith("-s|MockUSB|shell|"))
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

    def test_stop_without_acknowledgement_times_out(self):
        self.start_peer("timeout")
        stop_result = self.stop()
        self.assertEqual(stop_result.returncode, 2, (stop_result.stdout, stop_result.stderr))
        self.assertEqual(stop_result.stdout.strip(), "VRFUSION_STOP status=timeout")
        self.assertIn("not confirmed cleanup", stop_result.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
