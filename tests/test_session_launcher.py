"""Passive UI selection on Windows/Linux and mock session lifecycle on Linux.

Run: python tests/test_session_launcher.py (set PWSH if not on PATH).
The UI selector tests never open an executable or touch hardware.
"""
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest


PWSH = os.environ.get("PWSH") or shutil.which("pwsh") or shutil.which("powershell")
LAUNCHER = Path(__file__).resolve().parents[1] / "Start_VR_Session.ps1"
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
    print("other _adb-tls-connect._tcp. 192.0.2.88:39111")
    print("wanted _adb-tls-connect._tcp. 192.0.2.33:38587")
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

    def start(self, slow=False):
        env = self.env("start")
        if slow:
            self.mock_launcher.write_text(WRAPPER.replace(
                "{ 'FakeSteamVR' }",
                "{ [IO.File]::WriteAllText((Join-Path (Split-Path -Parent $Path) 'starting'), ''); Start-Sleep -Seconds 3; 'FakeSteamVR' }",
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
