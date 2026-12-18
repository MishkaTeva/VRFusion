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
        self.assertIn("stream stopped", stop_result.stdout)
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
        self.assertIn("already running", duplicate.communicate(timeout=5)[0])
        self.assertEqual(duplicate.returncode, 0)
        self.assertEqual(len(self.encoders()), 1)
        self.assertIn("127.0.0.1:6004", self.encoders()[0])
        self.assert_clean_stop(launcher)
        self.assertIsNone(foreign.poll())
        idle = self.stop()
        self.assertEqual(idle.returncode, 0)
        self.assertIn("No running", idle.stdout)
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


if __name__ == "__main__":
    unittest.main(verbosity=2)
