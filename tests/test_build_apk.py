"""Offline behavior checks for the APK entry point; no SDK or device is needed."""

import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


REPO = Path(__file__).resolve().parents[1]
PWSH = shutil.which("pwsh") or shutil.which("powershell")
EXE = ".exe" if os.name == "nt" else ""


@unittest.skipUnless(PWSH, "PowerShell is not installed")
class BuildApkTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="vrfusion APK test ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.java = self.root / "some jdk"
        self.sdk = self.root / "some sdk"
        for path in [
            *(self.java / "bin" / f"{tool}{EXE}" for tool in ("java", "javac", "jar")),
            self.sdk / "platforms" / "android-34" / "android.jar",
            *(self.sdk / "build-tools" / "34.0.0" / tool for tool in (
                f"aapt2{EXE}", f"zipalign{EXE}", "lib/apksigner.jar"
            )),
        ]:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        self.output = self.root / "output" / "offline.apk"
        self.env = {
            **os.environ,
            "JAVA_HOME": str(self.java),
            "ANDROID_HOME": str(self.sdk),
        }

    def run_script(self, *args, env=None):
        return subprocess.run(
            [PWSH, "-NoProfile", "-NonInteractive", "-File", str(REPO / "build_apk.ps1"), *args],
            cwd=self.root, env=env or self.env, text=True, errors="replace",
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30, check=False,
        )

    def assert_failed(self, result, message):
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn(message, result.stdout)

    def test_plan_resolves_environment_paths_without_running_tools_or_writing(self):
        result = self.run_script("-Plan", "-SkipInstall", "-OutputPath", "output/offline.apk")
        self.assertEqual(result.returncode, 0, result.stdout)
        paths = dict(line.split(": ", 1) for line in result.stdout.splitlines() if ": " in line)
        # Windows TEMP can use an 8.3 alias while PowerShell prints the long path.
        self.assertEqual(Path(paths["APK output"]).resolve(), self.output.resolve())
        self.assertEqual(Path(paths["JDK compiler"]).resolve(), (self.java / "bin" / f"javac{EXE}").resolve())
        self.assertIn("Device install disabled.", result.stdout)
        self.assertFalse(self.output.parent.exists())

    def test_explicit_roots_override_environment(self):
        result = self.run_script(
            "-Plan", "-JavaHome", str(self.java), "-SdkRoot", str(self.sdk),
            "-OutputPath", str(self.output),
            env={**self.env, "JAVA_HOME": "/missing", "ANDROID_HOME": "/missing"},
        )
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertFalse(self.output.exists())

    def test_shipped_apk_cannot_be_overwritten(self):
        shipped = REPO / "VRFusion.apk"
        original = hashlib.sha256(shipped.read_bytes()).digest()
        self.assert_failed(self.run_script("-OutputPath", str(shipped)), "Refusing to overwrite")
        self.assertEqual(hashlib.sha256(shipped.read_bytes()).digest(), original)

    def test_existing_output_cannot_be_overwritten(self):
        self.output.parent.mkdir()
        self.output.write_bytes(b"existing APK")
        self.assert_failed(self.run_script("-OutputPath", str(self.output)), "Refusing to overwrite")
        self.assertEqual(self.output.read_bytes(), b"existing APK")

    def test_deploy_requires_explicit_target_and_cannot_combine_with_skip(self):
        self.assert_failed(self.run_script("-Deploy"), "requires -DeviceSerial")
        self.assert_failed(self.run_script("-Deploy", "-SkipInstall"), "not both")
        self.assert_failed(self.run_script("-DeviceSerial", "unused"), "requires -Deploy")

    def test_native_runner_reports_actual_exit_status(self):
        # Exercise the production native invocation helper with a real
        # executable on either platform, without packaging/installation.
        script = self.root / "native-runner.ps1"
        script.write_text(r"""
param([string]$BuildScript,[string]$Shell)
$ErrorActionPreference='Stop'
$onWindows=$env:OS -eq 'Windows_NT'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($BuildScript,[ref]$null,[ref]$null)
$node=$ast.Find({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Invoke-Native'},$false)
. ([scriptblock]::Create($node.Extent.Text))
Invoke-Native $Shell @('-NoProfile','-NonInteractive','-Command','exit 17')
""", encoding="ascii")
        result = subprocess.run(
            [PWSH, "-NoProfile", "-NonInteractive", "-File", str(script),
             str(REPO / "build_apk.ps1"), PWSH],
            cwd=self.root, text=True, errors="replace", timeout=15,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.assert_failed(result, "exit code 17")

    @unittest.skipIf(os.name == "nt", "POSIX executable permission")
    def test_non_executable_native_tool_is_not_opened_as_document(self):
        result = self.run_script("-OutputPath", str(self.output))
        self.assert_failed(result, "not executable")
        self.assertNotIn("xdg-open", result.stdout)
        self.assertFalse(self.output.exists())

    @unittest.skipIf(os.name == "nt", "uses a POSIX stub executable")
    def test_native_failure_does_not_publish_success_or_create_an_apk(self):
        # aapt2 executes before javac. Supply an executable success stub
        # rather than making PowerShell hand an empty non-executable file
        # to xdg-open. We intend to exercise javac's native exit status.
        aapt2 = self.sdk / "build-tools" / "34.0.0" / "aapt2"
        aapt2.write_text("#!/bin/sh\nexit 0\n", encoding="ascii")
        aapt2.chmod(0o700)
        compiler = self.java / "bin" / "javac"
        compiler.write_text("#!/bin/sh\nexit 17\n", encoding="ascii")
        compiler.chmod(0o700)
        result = self.run_script("-OutputPath", str(self.output))
        self.assert_failed(result, "exit code 17")
        self.assertNotIn("APK built and signature verified", result.stdout)
        self.assertFalse(self.output.parent.exists())


if __name__ == "__main__":
    unittest.main()
