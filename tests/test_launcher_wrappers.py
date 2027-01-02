"""Portable Windows batch entry-point fixtures; never start SteamVR or a phone."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
WRAPPERS = ("Start_VR_Session.bat", "Stop_VR_Session.bat", "VRFusion_Control_Center.bat")
SENTINEL = r"""
param([switch]$Stop,[switch]$ResolveUi,[switch]$OpenUi,[string]$PhoneAddress,[string]$Marker)
$ErrorActionPreference='Stop'
$record=@{path=$PSCommandPath;stop=[bool]$Stop;resolve=[bool]$ResolveUi;open=[bool]$OpenUi;phone=$PhoneAddress;marker=$Marker}
[Console]::WriteLine('WRAPPER_SENTINEL '+($record | ConvertTo-Json -Compress))
exit ([int]$env:VRF_WRAPPER_FIXTURE_EXIT)
"""


@unittest.skipUnless(sys.platform == "win32", "requires Windows cmd and PowerShell")
class LauncherWrappers(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="vrfusion wrappers ")
        self.addCleanup(temp.cleanup)
        self.parent = Path(temp.name).resolve()
        self.root = self.parent / "portable !portable! folder"
        self.root.mkdir()
        self.cmd = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
        self.powershell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
        if not (self.cmd.is_file() and self.powershell.is_file()):
            self.skipTest("Windows system cmd or Windows PowerShell missing")
        for name in WRAPPERS:
            shutil.copyfile(ROOT / name, self.root / name)
        self.script = self.root / "Start_VR_Session.ps1"
        self.script.write_text(SENTINEL, encoding="ascii")
        self.env = {**os.environ, "portable": "WRONG_FOLDER", "VRF_WRAPPER_FIXTURE_EXIT": "0"}
        self.env.pop("ERRORLEVEL", None)

    def run_wrapper(self, wrapper, *args, delayed=False, code=0, env=None):
        # Relative wrapper name: CMD must not pre-expand the *invocation*
        # itself. This tests expansion inside the actual copied batch file.
        values={**self.env, **(env or {}), "VRF_WRAPPER_FIXTURE_EXIT": str(code)}
        return subprocess.run(
            [str(self.cmd), "/d", "/v:on" if delayed else "/v:off", "/c", wrapper, *args],
            cwd=self.root, env=values, input="\n", capture_output=True, text=True, errors="replace",
            timeout=15, creationflags=subprocess.CREATE_NO_WINDOW,
        )

    def assert_receipt(self, result, code, *, stop=False, resolve=False, opened=False, phone="", marker=""):
        self.assertEqual(result.returncode, code, (result.stdout, result.stderr))
        lines=[line.removeprefix("WRAPPER_SENTINEL ") for line in result.stdout.splitlines()
               if line.startswith("WRAPPER_SENTINEL ")]
        self.assertEqual(len(lines), 1, (result.stdout, result.stderr))
        receipt=json.loads(lines[0])
        self.assertTrue(os.path.samefile(receipt.pop("path"), self.script), receipt)
        self.assertEqual(receipt, {"stop":stop,"resolve":resolve,"open":opened,"phone":phone,"marker":marker})

    def test_inherited_delayed_expansion_keeps_portable_script_path(self):
        self.assert_receipt(self.run_wrapper(WRAPPERS[0], "-PhoneAddress", "192.0.2.33", delayed=True, code=37),
                            37, phone="192.0.2.33")
        self.assert_receipt(self.run_wrapper(WRAPPERS[1], delayed=True, code=2), 2, stop=True)
        self.assert_receipt(self.run_wrapper(WRAPPERS[2], "-ResolveUi", delayed=True, code=9), 9, resolve=True)
        self.assert_receipt(self.run_wrapper(WRAPPERS[2], delayed=True), 0, opened=True)

    def test_cwd_and_path_cannot_shadow_windows_powershell(self):
        # An invalid executable is an inert sentinel, not a program: a bad
        # bare-name lookup fails rather than executing any third-party code.
        shadow=self.parent / "path shadow"
        shadow.mkdir()
        (shadow / "powershell.exe").write_bytes(b"not a PE executable")
        env={"PATH": str(shadow)+os.pathsep+self.env.get("PATH", "")}
        for mode in ("path", "cwd-and-path"):
            with self.subTest(mode=mode):
                if mode == "cwd-and-path":
                    (self.root / "powershell.exe").write_bytes(b"not a PE executable")
                self.assert_receipt(self.run_wrapper(WRAPPERS[0], code=37, env=env), 37)
                self.assert_receipt(self.run_wrapper(WRAPPERS[1], code=2, env=env), 2, stop=True)
                self.assert_receipt(self.run_wrapper(WRAPPERS[2], "-ResolveUi", code=9, env=env), 9, resolve=True)
                self.assert_receipt(self.run_wrapper(WRAPPERS[2], env=env), 0, opened=True)

    def test_start_keeps_quoted_arguments_and_exact_exit_code(self):
        # A caller with expansion disabled may pass literal exclamation marks.
        # The wrapper cannot recover arguments already expanded by its caller.
        self.assert_receipt(self.run_wrapper(WRAPPERS[0], "-PhoneAddress", "192.0.2.33",
                                            "-Marker", "two words !portable! & safe",
                                            code=37, env={"ERRORLEVEL":"88"}),
                            37, phone="192.0.2.33", marker="two words !portable! & safe")
        self.assert_receipt(self.run_wrapper(WRAPPERS[1], code=2, env={"ERRORLEVEL":"88"}), 2, stop=True)
        self.assert_receipt(self.run_wrapper(WRAPPERS[2], "-ResolveUi", code=9, env={"ERRORLEVEL":"88"}), 9, resolve=True)

    def test_control_center_normal_failure_preserves_interactive_status(self):
        for code in (7, -1):
            with self.subTest(code=code):
                result=self.run_wrapper(WRAPPERS[2], code=code)
                self.assert_receipt(result, 1, opened=True)
                self.assertIn("Failed to launch the Control Center", result.stdout)


if __name__ == "__main__":
    unittest.main(verbosity=2)
