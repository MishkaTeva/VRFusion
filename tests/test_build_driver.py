"""Read-only standalone driver build planning/argument fixtures; no compiler or install."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


@unittest.skipUnless(sys.platform == "win32", "requires Windows PowerShell and CMD")
class DriverBuildPlanTests(unittest.TestCase):
    def setUp(self):
        temp=tempfile.TemporaryDirectory(prefix="vrfusion driver setup ")
        self.addCleanup(temp.cleanup)
        self.parent=Path(temp.name).resolve()
        self.root=self.parent/"VRFusion !portable! folder"
        self.root.mkdir()
        for name in ("build_driver.ps1","build_driver.bat"):
            shutil.copyfile(ROOT/name,self.root/name)
        self.local=self.parent/"local fixture"
        self.registration=self.local/"openvr/openvrpaths.vrpath"
        self.registration.parent.mkdir(parents=True)
        self.runtime=self.parent/"moved Steam library !runtime!/SteamVR"
        self.make_runtime(self.runtime)
        self.env={**os.environ,"LOCALAPPDATA":str(self.local),"portable":"WRONG_FOLDER", "runtime":"WRONG_RUNTIME"}
        self.env.pop("ERRORLEVEL",None)
        system=Path(os.environ["SystemRoot"])/"System32"
        self.cmd=system/"cmd.exe"
        self.ps=system/"WindowsPowerShell/v1.0/powershell.exe"
        if not (self.ps.is_file() and self.cmd.is_file()):
            self.skipTest("Windows system PowerShell/CMD unavailable")

    @staticmethod
    def make_runtime(path):
        marker=path/"bin/win64/vrserver.exe"
        marker.parent.mkdir(parents=True)
        marker.write_bytes(b"not an executable; plan must not launch this")
        (path/"drivers").mkdir()

    def write_registration(self, runtime):
        self.registration.write_text(json.dumps({"runtime":runtime}),encoding="utf-8")

    def snapshot(self):
        # Include directory creation and exact existing file bytes. All paths
        # are inside the isolated fixture; never inspect actual Steam settings.
        return {str(p.relative_to(self.parent)):p.read_bytes() if p.is_file() else None
                for p in self.parent.rglob("*")}

    def invoke(self,*args,batch=False,delayed=False,env=None):
        # Every invocation carries -Plan. Even a failed validation must never
        # compile, start a process from the dummy runtime or copy a driver.
        argv=([str(self.cmd),"/d","/v:on" if delayed else "/v:off","/c","build_driver.bat"]
              if batch else [str(self.ps),"-NoProfile","-NonInteractive","-File",str(self.root/"build_driver.ps1")])
        before=self.snapshot()
        result=subprocess.run([*argv,"-Plan",*args],cwd=self.root,env={**self.env,**(env or {})},
                              capture_output=True,text=True,errors="replace",timeout=15,
                              creationflags=subprocess.CREATE_NO_WINDOW)
        self.assertEqual(self.snapshot(),before,"plan changed fixture files or directories")
        return result

    def assert_plan(self,result,runtime=None):
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))
        lines=result.stdout.splitlines()
        fields=dict(line.split(": ",1) for line in lines if ": " in line)
        self.assertEqual(Path(fields["Driver output"]).resolve(),self.root/"driver_vrfusion/bin/win64/driver_vrfusion.dll")
        self.assertIn("Plan only; no compiler or install executed.",lines)
        if runtime is None:
            self.assertEqual(fields["SteamVR install"],"disabled")
            self.assertNotIn("SteamVR runtime",fields)
            self.assertNotIn("SteamVR driver output",fields)
        else:
            self.assertEqual(Path(fields["SteamVR runtime"]).resolve(),runtime.resolve())
            self.assertEqual(Path(fields["SteamVR driver output"]).resolve(),runtime/"drivers/vrfusion/bin/win64/driver_vrfusion.dll")
        self.assertEqual(result.stderr,"")

    def assert_refused(self,result,phrase):
        self.assertNotEqual(result.returncode,0,result.stdout)
        self.assertIn(phrase," ".join((result.stdout+" "+result.stderr).split()))
        self.assertNotIn("Plan only",result.stdout)

    def test_drive_root_normalization_and_install_revalidation_wiring(self):
        # Exercise only the pure path normalizer, not the actual drive or
        # runtime. A root must not silently become drive-relative.
        fixture=r"""
$ErrorActionPreference='Stop'
$errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_BUILD_DRIVER,[ref]$null,[ref]$errors)
if($errors.Count){throw ($errors -join '`n')}
$functions=@($ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -ceq 'Get-NormalizedSteamVrPath'},$true))
if($functions.Count -ne 1){throw 'Missing exact normalizer'}
. ([ScriptBlock]::Create($functions[0].Extent.Text))
if((Get-NormalizedSteamVrPath 'Q:\') -cne 'Q:\'){throw 'Drive root became relative'}
if((Get-NormalizedSteamVrPath 'Q:/relocated/SteamVR/') -cne 'Q:\relocated\SteamVR'){throw 'Ordinary normalization changed'}
"""
        result=subprocess.run([str(self.ps),"-NoProfile","-NonInteractive","-Command",fixture],
                              cwd=self.root,env={**self.env,"VRF_BUILD_DRIVER":str(self.root/"build_driver.ps1")},
                              capture_output=True,text=True,errors="replace",timeout=15,creationflags=subprocess.CREATE_NO_WINDOW)
        self.assertEqual(result.returncode,0,(result.stdout,result.stderr))
        source=(self.root/"build_driver.ps1").read_text(encoding="utf-8-sig")
        # The exact post-compile check must be downstream of NoInstall's
        # return, and immediately before the first installation mutation.
        check=source.index("$null=Resolve-DriverSteamVrRuntime $runtime $true")
        self.assertLess(source.index("Skipping SteamVR install copy"),check)
        self.assertLess(check,source.index("New-Item -ItemType Directory -Path $steamvrBin"))
        self.assertLess(check,source.index("Copy-Item -LiteralPath $dll"))

    def test_registered_nonstandard_runtime_and_existing_bytes(self):
        self.write_registration([str(self.runtime)])
        old=self.runtime/"drivers/vrfusion/bin/win64/driver_vrfusion.dll"
        old.parent.mkdir(parents=True)
        old.write_bytes(b"existing driver must be untouched")
        output=self.root/"driver_vrfusion/bin/win64/driver_vrfusion.dll"
        output.parent.mkdir(parents=True)
        output.write_bytes(b"existing build must be untouched")
        self.assert_plan(self.invoke(),self.runtime)
        # The same normalized path, not two distinct installations.
        self.write_registration([str(self.runtime)+"\\",str(self.runtime).replace("\\","/")])
        self.assert_plan(self.invoke(),self.runtime)

    def test_no_install_and_legacy_aliases_ignore_missing_or_bad_registration(self):
        for flag in ("-NoInstall","--no-install","/NoInstall"):
            with self.subTest(flag=flag):
                self.assert_plan(self.invoke(flag))
        self.registration.write_bytes(b"{bad json and UTF8 \xff")
        for flag in ("-NoInstall","--NO-INSTALL","/NOINSTALL"):
            with self.subTest(flag=flag):
                self.assert_plan(self.invoke(flag))

    def test_explicit_runtime_is_independent_and_must_exist(self):
        self.registration.write_text("invalid JSON",encoding="ascii")
        self.assert_plan(self.invoke("-SteamVrRuntime",str(self.runtime)),self.runtime)
        for invalid in ("relative/SteamVR",str(self.parent/"missing runtime"),str(self.runtime/"bin"),""):
            with self.subTest(invalid=invalid):
                self.assert_refused(self.invoke("-SteamVrRuntime",invalid),"SteamVR runtime")
        self.assert_refused(self.invoke("-NoInstall","-SteamVrRuntime",str(self.runtime)),"only valid for an installation")

    def test_invalid_missing_ambiguous_runtime_does_not_guess_default(self):
        self.assert_refused(self.invoke(),"registration missing")
        for raw in (b"not json",b'{"runtime": "C:/SteamVR"}',b'{"runtime": []}',
                    b'{"runtime": [null]}',b'{"runtime": ["relative"]}',b" "*65537):
            with self.subTest(raw=raw[:80]):
                self.registration.write_bytes(raw)
                self.assert_refused(self.invoke(),"Invalid OpenVR runtime registration")
        other=self.parent/"other SteamVR"
        self.make_runtime(other)
        self.write_registration([str(self.runtime),str(other)])
        self.assert_refused(self.invoke(),"Ambiguous OpenVR runtime registration")
        self.write_registration([str(self.parent/"not installed")])
        self.assert_refused(self.invoke(),"not an existing installation")

    def test_duplicate_runtime_members_are_not_last_wins(self):
        other=self.parent/"other registered SteamVR"
        self.make_runtime(other)
        first=json.dumps([str(self.runtime)])
        second=json.dumps([str(other)])
        for name in ('"runtime"','"Runtime"',r'"\u0072untime"'):
            with self.subTest(name=name):
                self.registration.write_text('{"runtime":'+first+','+name+':'+second+'}',encoding="utf-8")
                self.assert_refused(self.invoke(),"Invalid OpenVR runtime registration")

    def test_unknown_and_duplicate_args_do_not_fall_into_installation(self):
        self.write_registration([str(self.runtime)])
        for args in (("--no-instal",),("unknown",),("-NoInstall","unexpected"),
                     ("--no-install","extra"),("/NoInstall","","extra"),
                     ("-NoInstall","--no-install"),("--no-install","/NoInstall")):
            for batch in (False,True):
                with self.subTest(args=args,batch=batch):
                    self.assert_refused(self.invoke(*args,batch=batch),"Unknown or duplicate build_driver argument")

    def test_batch_is_portable_pinned_delegate_with_real_exit_status(self):
        self.registration.write_text("not JSON",encoding="ascii")
        # Harmless invalid image: an accidental bare PowerShell search fails,
        # rather than running any executable code or opening real devices.
        (self.root/"powershell.exe").write_bytes(b"not a PE executable")
        for flag in ("-NoInstall","--no-install","/NoInstall"):
            with self.subTest(flag=flag):
                self.assert_plan(self.invoke(flag,batch=True,delayed=True,env={"ERRORLEVEL":"88"}))
        self.assert_plan(self.invoke("-SteamVrRuntime",str(self.runtime),batch=True),self.runtime)
        self.assert_refused(self.invoke("--no-instal",batch=True,delayed=True,env={"ERRORLEVEL":"0"}),
                            "Unknown or duplicate build_driver argument")


if __name__ == "__main__":
    unittest.main(verbosity=2)
