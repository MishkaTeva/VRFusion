'''Offline tests of the exact embedded Windows portable installer. No downloads or VR.'''
import ctypes
from contextlib import contextmanager
import threading
from ctypes import wintypes
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
import warnings
import zipfile

ROOT = Path(__file__).resolve().parents[1]
PS = shutil.which("powershell.exe")
PAYLOAD = (ROOT / "tools/release/pc_payload.txt").read_text(encoding="utf-8").splitlines()
SOURCE = (ROOT / "vrfusion_ui/src/update_check.rs").read_text(encoding="utf-8")
GUARD = re.search(r'const SESSION_GUARD_PS1: &str = r#"(.*?)"#;', SOURCE, re.S).group(1)
GUARD_PROBE = re.search(r'const GUARD_PROBE_PS1: &str = r#"(.*?)"#;', SOURCE, re.S).group(1)
HASH_PROBE = re.search(r'const HASH_PROBE_PS1: &str = r#"(.*?)"#;', SOURCE, re.S).group(1)
SCRIPT = re.search(r'const UPDATER_PS1: &str = r#"(.*?)"#;', SOURCE, re.S).group(1).replace(
    "__VRFUSION_PAYLOAD__", "\n".join(PAYLOAD)
).replace("__VRFUSION_SESSION_GUARD__",GUARD)
DRIVER = "driver_vrfusion/bin/win64/driver_vrfusion.dll"
VERSION = "tools/release/version.txt"
EXE = "vrfusion_ui.exe"

@unittest.skipUnless(os.name == "nt" and PS, "requires Windows PowerShell")
class InstallerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="VRFusion QA ")
        self.addCleanup(self.temp.cleanup)
        self.base = Path(self.temp.name)
        self.root = self.base / "portable папка O'Brien"
        self.root.mkdir()
        self.stage = self.base / f"vrfusion-update-{os.getpid()}-123456"
        self.stage.mkdir()
        self.zip = self.stage / "update.zip"
        self.script = self.stage / "apply_update.ps1"
        self.original = {}
        for rel in PAYLOAD:
            dst = self.root / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            data = ("old:"+rel).encode()
            dst.write_bytes(data)
            self.original[rel] = data
        for rel in ["vrfusion_ui_cfg.json", "vrfusion_ui_win.json", "vrfusion_stream_cfg.json", "unrelated.txt"]:
            (self.root / rel).write_bytes(b"synthetic preserve")
            self.original[rel] = b"synthetic preserve"

    def snapshot(self):
        return {p.relative_to(self.root).as_posix():p.read_bytes() for p in self.root.rglob("*") if p.is_file()}

    def archive(self, extra=(), missing=None, version=b"2.2.1", dest=None, prefix="new:"):
        expected = {}
        with zipfile.ZipFile(dest or self.zip, "w", zipfile.ZIP_DEFLATED) as z:
            for rel in PAYLOAD:
                if rel == missing:
                    continue
                data = version if rel == VERSION else (prefix+rel).encode()
                expected[rel] = data
                z.writestr(rel, data)
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", UserWarning)
                for rel,data in extra:
                    z.writestr(rel,data)
        return expected

    def execute(self, script=SCRIPT, sha=None, version="2.2.1", mock_restart=False):
        if mock_restart:
            # Exercise the real restart condition with no UI/executable
            # launch. A synthetic nonexistent PID models an exited UI.
            for old,new in [
                ("Add-Type -AssemblyName System.Windows.Forms","$null=$null"),
                ("[void][System.Windows.Forms.MessageBox]::Show($msg,'VRFusion Update')","Write-Output 'MOCK_DIALOG'"),
                ("Start-Process -FilePath $exe -WorkingDirectory $root","Write-Output 'MOCK_RESTART'"),
            ]:
                self.assertEqual(script.count(old),1)
                script=script.replace(old,new)
        self.script.write_text(script, encoding="utf-8")
        sha = sha or hashlib.sha256(self.zip.read_bytes()).hexdigest()
        env = dict(os.environ, TEMP=str(self.base), TMP=str(self.base))
        args=[PS,"-NoProfile","-NonInteractive","-ExecutionPolicy","Bypass",
            "-File",str(self.script),"-ZipPath",str(self.zip),"-RootDir",str(self.root),
            "-CurrentExe",str(self.root/EXE),"-WaitPid","2147483647" if mock_restart else "0",
            "-WaitStartedTicks","1" if mock_restart else "0","-StageDir",str(self.stage),"-ExpectedSha",sha,"-ExpectedVersion",version]
        if not mock_restart:args.append("-NoRestart")
        result = subprocess.run(args,cwd=self.base,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,
            timeout=40,text=True,errors="replace")
        return result

    @contextmanager
    def launcher_mutex(self,kind,abandoned=False):
        # Exact Windows launcher namespace on this synthetic path only.
        key=hashlib.sha256(str(self.root.resolve()).upper().encode("utf-8")).hexdigest().upper()
        name=f"VRFusion-{kind}-{key}"
        k32=ctypes.WinDLL("kernel32",use_last_error=True)
        k32.CreateMutexW.argtypes=[ctypes.c_void_p,wintypes.BOOL,wintypes.LPCWSTR]
        k32.CreateMutexW.restype=wintypes.HANDLE
        k32.ReleaseMutex.argtypes=[wintypes.HANDLE]
        k32.ReleaseMutex.restype=wintypes.BOOL
        k32.CloseHandle.argtypes=[wintypes.HANDLE]
        k32.WaitForSingleObject.argtypes=[wintypes.HANDLE,wintypes.DWORD]
        k32.WaitForSingleObject.restype=wintypes.DWORD
        ctypes.set_last_error(0)
        handle=k32.CreateMutexW(None,not abandoned,name)
        self.assertTrue(handle)
        self.assertNotEqual(ctypes.get_last_error(),183,"unexpected preexisting synthetic mutex")
        acquired=[]
        try:
            if abandoned:
                # A private native thread exits while owning the mutex; keep
                # this separate handle alive so the child sees abandonment.
                t=threading.Thread(target=lambda:acquired.append(k32.WaitForSingleObject(handle,2000)))
                t.start();t.join(3)
                self.assertEqual(acquired,[0])
            yield
        finally:
            if not abandoned:self.assertTrue(k32.ReleaseMutex(handle))
            k32.CloseHandle(handle)

    def guard_probe(self,root=None):
        env=dict(os.environ,VRFUSION_UPDATE_PATH=str(root or self.root),VRFUSION_UPDATE_PID=str(os.getpid()))
        return subprocess.run([PS,"-NoProfile","-NonInteractive","-Command",GUARD+"\n"+GUARD_PROBE],
            cwd=self.base,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,errors="replace",timeout=10)

    def hash_probe(self,path):
        env=dict(os.environ,VRFUSION_UPDATE_PATH=str(path))
        return subprocess.run([PS,"-NoProfile","-NonInteractive","-Command",HASH_PROBE],
            cwd=self.base,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,errors="replace",timeout=10)

    def test_smart_quote_paths_are_data_for_both_real_winps_children(self):
        for cp in [0x2018,0x2019,0x201a,0x201b]:
            with self.subTest(cp=f"U+{cp:04X}"):
                root=self.base/("synthetic папка O'Brien "+chr(cp))
                root.mkdir()
                archive=root/"update.zip"
                archive.write_bytes(b"synthetic smart quote path")
                guard=self.guard_probe(root)
                self.assertEqual(guard.returncode,0,guard.stdout)
                self.assertGreater(int(guard.stdout.strip()),0)
                hashed=self.hash_probe(archive)
                self.assertEqual(hashed.returncode,0,hashed.stdout)
                self.assertEqual(hashed.stdout.strip(),hashlib.sha256(archive.read_bytes()).hexdigest())

    def test_exact_wait_process_state_seam_and_drive_root_normalization(self):
        # Parse but do not execute the installer. Only its exact focused
        # functions are sourced, then fed synthetic process-object state.
        source=self.base/"wait-source.ps1"
        source.write_text(SCRIPT,encoding="utf-8")
        script=self.base/"wait-fixture.ps1"
        script.write_text(GUARD+r"""
$ErrorActionPreference='Stop'
$ast=[System.Management.Automation.Language.Parser]::ParseFile($env:VRF_WAIT_SOURCE,[ref]$null,[ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Wait-OriginalUi','Get-OriginalUiProcess','Assert-Portable')},$true)){
    . ([ScriptBlock]::Create($node.Extent.Text))
}
$stamp=133000000000000000L
function New-Fake([string]$mode){
    $p=[pscustomobject]@{Mode=$mode; Exited=($mode -eq 'already-exited'); Stamp=$stamp; Reads=0; Waits=0; Disposed=0}
    $p|Add-Member ScriptProperty HasExited {$this.Exited}
    $p|Add-Member ScriptProperty StartTime {
        if($this.Mode -eq 'stamp-exit'){$this.Exited=$true;throw 'synthetic start exit'}
        if($this.Mode -eq 'stamp-unknown'){throw 'synthetic start denial'}
        if($this.Mode -eq 'reused'){return [DateTime]::FromFileTimeUtc($this.Stamp+1)}
        [DateTime]::FromFileTimeUtc($this.Stamp)
    }
    $p|Add-Member ScriptProperty Path {
        $this.Reads++
        switch($this.Mode){
            'null-exit' {$this.Exited=$true;return $null}
            'throw-exit' {$this.Exited=$true;throw 'synthetic path exit'}
            'wrong-exit' {$this.Exited=$true;return 'wrong.exe'}
            'live-null' {return $null}
            'live-throw' {throw 'synthetic path denial'}
            'live-wrong' {return 'wrong.exe'}
            default {return 'expected.exe'}
        }
    }
    $p|Add-Member ScriptMethod WaitForExit {param($ms)
        if($ms -ne 15000){throw 'wrong wait bound'}
        $this.Waits++
        if($this.Mode -eq 'wait-exit'){$this.Exited=$true;throw 'synthetic wait exit'}
        return ($this.Mode -ne 'timeout')
    }
    $p|Add-Member ScriptMethod Dispose {$this.Disposed++}
    return $p
}
$ok=@('already-exited','stamp-exit','null-exit','throw-exit','normal','wait-exit')
$bad=@('stamp-unknown','reused','wrong-exit','live-null','live-throw','live-wrong','timeout')
foreach($mode in ($ok+$bad)){
    $p=New-Fake $mode
    $rejected=$false
    try{Wait-OriginalUi $p $stamp 'expected.exe'}catch{$rejected=$true}
    if($rejected -ne ($bad -contains $mode)){throw "unexpected outcome: $mode rejected=$rejected"}
    if($p.Disposed -ne 1){throw "not disposed exactly once: $mode"}
    if($mode -eq 'reused' -and ($p.Reads -ne 0 -or $p.Waits -ne 0)){throw 'reused PID progressed'}
    if($mode -in @('live-null','live-throw','live-wrong','wrong-exit') -and $p.Waits -ne 0){throw 'unverified path waited'}
}
# Actual missing lookup branch (no process started).
if(Get-OriginalUiProcess 2147483647){throw 'unexpected process at synthetic missing PID'}
# Inject a non-missing error before data access. It must not be swallowed.
function Get-Process {throw 'synthetic lookup access denied'}
$rejected=$false
try{Get-OriginalUiProcess 1}catch{$rejected=$true}
if(-not $rejected){throw 'lookup failure swallowed'}
$volume=[IO.Path]::GetPathRoot([IO.Path]::GetFullPath($env:VRF_WAIT_SOURCE))
if((Normalize-UpdateDirectory $volume) -cne $volume){throw 'drive root separator lost'}
$rejected=$false
try{Assert-Portable $volume (Join-Path $volume 'vrfusion_ui.exe')}catch{
    $rejected=$_.Exception.Message -like '*portable installation root*'
}
if(-not $rejected){throw 'drive-root portable accepted or wrong rejection'}
Write-Output 'WAIT_STATES_OK'
""",encoding="utf-8")
        env=dict(os.environ,VRF_WAIT_SOURCE=str(source))
        result=subprocess.run([PS,"-NoProfile","-NonInteractive","-File",str(script)],cwd=self.base,env=env,
            stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,errors="replace",timeout=15)
        self.assertEqual(result.returncode,0,result.stdout)
        self.assertIn("WAIT_STATES_OK",result.stdout)

    def assert_rejected(self, result, detail=None):
        self.assertNotEqual(result.returncode,0,result.stdout)
        self.assertIn("UPDATE_FAILED",result.stdout)
        if detail:self.assertIn(detail,result.stdout)
        self.assertNotIn("RECOVERY_REQUIRED",result.stdout)
        self.assertEqual(self.snapshot(),self.original)
        self.assertFalse(self.stage.exists(),result.stdout)

    def test_portable_all_files_with_unicode_space_apostrophe_and_configs_preserved(self):
        expected=self.archive()
        result=self.execute()
        self.assertEqual(result.returncode,0,result.stdout)
        self.assertIn("UPDATE_OK",result.stdout)
        self.assertEqual(self.snapshot(),self.original|expected)
        self.assertFalse(self.stage.exists())

    def test_stage_prefix_must_match_exact_rust_producer_case(self):
        # A distinct synthetic directory name, never an actual user's temp.
        self.stage.rmdir()
        self.stage=self.base/self.stage.name.upper()
        self.stage.mkdir()
        self.zip=self.stage/"update.zip"
        self.script=self.stage/"apply_update.ps1"
        self.archive()
        before=self.zip.read_bytes()
        result=self.execute()
        self.assertNotEqual(result.returncode,0,result.stdout)
        self.assertIn("Invalid private update staging path",result.stdout)
        self.assertNotIn("RECOVERY_REQUIRED",result.stdout)
        self.assertEqual(self.snapshot(),self.original)
        # An unrecognized stage must not be deleted by the installer.
        self.assertTrue(self.stage.is_dir())
        self.assertEqual(self.zip.read_bytes(),before)

    def test_uppercase_sha_is_equivalent_hex_digest(self):
        expected=self.archive()
        sha=hashlib.sha256(self.zip.read_bytes()).hexdigest().upper()
        result=self.execute(sha=sha)
        self.assertEqual(result.returncode,0,result.stdout)
        self.assertIn("UPDATE_OK",result.stdout)
        self.assertEqual(self.snapshot(),self.original|expected)
        self.assertFalse(self.stage.exists())

    def test_missing_managed_file_is_created(self):
        (self.root/DRIVER).unlink()
        del self.original[DRIVER]
        expected=self.archive()
        result=self.execute()
        self.assertEqual(result.returncode,0,result.stdout)
        self.assertEqual(self.snapshot(),self.original|expected)
        self.assertFalse(self.stage.exists())

    def test_git_checkout_is_never_replaced(self):
        marker=self.root/".git"
        marker.write_text("synthetic gitfile")
        self.original[".git"]=marker.read_bytes()
        self.archive()
        self.assert_rejected(self.execute(),"Git checkout")

    def test_launcher_gate_busy_refuses_before_mutation_and_download(self):
        self.archive()
        with self.launcher_mutex("Gate"):
            self.assertNotEqual(self.guard_probe().returncode,0)
            result=self.execute()
        self.assert_rejected(result,"Launcher gate is busy")
        # No gate or owner leaked by failed preflight.
        self.assertEqual(self.guard_probe().returncode,0)

    def test_busy_gate_never_restarts_ui_but_intact_locked_failure_can(self):
        self.archive()
        with self.launcher_mutex("Gate"):
            result=self.execute(mock_restart=True)
        self.assert_rejected(result,"Launcher gate is busy")
        self.assertIn("MOCK_DIALOG",result.stdout)
        self.assertNotIn("MOCK_RESTART",result.stdout)

    def test_acquired_locks_then_invalid_digest_restarts_intact_ui(self):
        self.archive()
        result=self.execute(sha="0"*64,mock_restart=True)
        self.assert_rejected(result,"SHA-256 mismatch")
        self.assertIn("MOCK_DIALOG",result.stdout)
        self.assertIn("MOCK_RESTART",result.stdout)
        self.assertEqual(self.guard_probe().returncode,0)

    def test_launcher_owner_busy_releases_first_gate_and_refuses(self):
        self.archive()
        with self.launcher_mutex("Owner"):
            self.assertNotEqual(self.guard_probe().returncode,0)
            result=self.execute()
        self.assert_rejected(result,"Launcher owner is busy")
        self.assertEqual(self.guard_probe().returncode,0)

    def test_abandoned_launcher_owner_fails_closed(self):
        self.archive()
        with self.launcher_mutex("Owner",abandoned=True):
            result=self.execute()
        self.assert_rejected(result,"Launcher owner was abandoned")
        self.assertEqual(self.guard_probe().returncode,0)

    def test_noncanonical_expected_version_rejected(self):
        self.archive(version=b"02.2.1")
        self.assert_rejected(self.execute(version="02.2.1"),"Invalid expected release version")

    def test_locked_driver_preflight_preserves_every_original(self):
        self.archive()
        k32=ctypes.WinDLL("kernel32",use_last_error=True)
        k32.CreateFileW.argtypes=[wintypes.LPCWSTR,wintypes.DWORD,wintypes.DWORD,ctypes.c_void_p,
            wintypes.DWORD,wintypes.DWORD,wintypes.HANDLE]
        k32.CreateFileW.restype=wintypes.HANDLE
        k32.CloseHandle.argtypes=[wintypes.HANDLE]
        lock=k32.CreateFileW(str(self.root/DRIVER),0x80000000,0,None,3,0,None)
        self.assertNotEqual(lock,ctypes.c_void_p(-1).value)
        try:
            result=self.execute()
        finally:k32.CloseHandle(lock)
        self.assert_rejected(result)

    def test_zip_slip_is_rejected_before_change(self):
        self.archive(extra=[("../escape.txt",b"unsafe")])
        self.assert_rejected(self.execute(),"Unexpected or duplicate ZIP path")
        self.assertFalse((self.base/"escape.txt").exists())

    def test_config_entry_is_rejected(self):
        self.archive(extra=[("vrfusion_ui_cfg.json",b"replace")])
        self.assert_rejected(self.execute(),"Unexpected or duplicate ZIP path")

    def test_duplicate_entry_is_rejected(self):
        self.archive(extra=[(EXE,b"duplicate")])
        self.assert_rejected(self.execute(),"Unexpected or duplicate ZIP path")

    def test_missing_payload_is_rejected(self):
        self.archive(missing=DRIVER)
        self.assert_rejected(self.execute(),"payload is incomplete")

    def test_wrong_version_or_digest_is_rejected(self):
        self.archive(version=b"2.2.9")
        self.assert_rejected(self.execute(),"version file does not match")

    def test_bom_version_bytes_rejected(self):
        self.archive(version=b"\xef\xbb\xbf2.2.1")
        self.assert_rejected(self.execute(),"version file does not match")

    def test_lf_version_bytes_rejected(self):
        self.archive(version=b"2.2.1\n")
        self.assert_rejected(self.execute(),"version file does not match")

    def test_non_ascii_version_bytes_rejected(self):
        self.archive(version="2.2.1".encode("utf-16"))
        self.assert_rejected(self.execute(),"version file does not match")

    def test_trailing_lf_expected_version_rejected(self):
        self.archive(version=b"2.2.1\n")
        self.assert_rejected(self.execute(version="2.2.1\n"),"Invalid expected release version")

    def test_overlong_expected_version_rejected(self):
        version="4294967295.4294967295.4294967295"
        self.assertEqual(len(version),32)
        self.archive(version=version.encode("ascii"))
        self.assert_rejected(self.execute(version=version),"Invalid expected release version")

    def test_signed_component_overflow_rejected(self):
        version="2147483648.0.0"
        self.archive(version=version.encode("ascii"))
        self.assert_rejected(self.execute(version=version),"Invalid expected release version")

    def test_signed_maximum_component_and_bare_length31_are_accepted(self):
        version="2147483647.2147483647.214748364"
        self.assertEqual(len(version),31)
        expected=self.archive(version=version.encode("ascii"))
        result=self.execute(version=version)
        self.assertEqual(result.returncode,0,result.stdout)
        self.assertEqual(self.snapshot(),self.original|expected)
        self.assertFalse(self.stage.exists())

    def test_wrong_digest_is_rejected(self):
        self.archive()
        self.assert_rejected(self.execute(sha="0"*64),"SHA-256 mismatch")

    def test_hash_and_extraction_use_same_read_handle(self):
        expected=self.archive()
        sha=hashlib.sha256(self.zip.read_bytes()).hexdigest()
        # A different valid archive has the same exact allowlist and release
        # version, so schema/version validation alone cannot detect this swap.
        alternative=self.stage/"replacement.zip"
        changed=self.archive(dest=alternative,prefix="replacement:")
        self.assertNotEqual(changed,expected)
        self.assertNotEqual(hashlib.sha256(alternative.read_bytes()).hexdigest(),sha)
        # Attempt actual Windows Replace immediately after the verified digest,
        # before seeking/opening ZipArchive. The same read handle must deny
        # replacement, and the original verified bytes must be installed.
        needle="$zipStream.Position=0"
        self.assertEqual(SCRIPT.count(needle),1)
        script=SCRIPT.replace(needle,r"""
    $replaceDenied=$false
    try{[IO.File]::Replace((Join-Path $stage 'replacement.zip'),$zip,(Join-Path $stage 'replacement.bak'))}
    catch{$replaceDenied=$true}
    if(-not $replaceDenied){throw 'synthetic replacement was not denied'}
    Write-Output 'SYNTHETIC_REPLACEMENT_DENIED'
    """+needle)
        result=self.execute(script,sha=sha)
        self.assertEqual(result.returncode,0,result.stdout)
        self.assertIn("SYNTHETIC_REPLACEMENT_DENIED",result.stdout)
        self.assertIn("UPDATE_OK",result.stdout)
        self.assertEqual(self.snapshot(),self.original|expected)
        self.assertFalse(self.stage.exists())

    def test_existing_write_handle_refuses_before_mutation_even_if_it_shares_reads(self):
        self.archive()
        sha=hashlib.sha256(self.zip.read_bytes()).hexdigest()
        k32=ctypes.WinDLL("kernel32",use_last_error=True)
        k32.CreateFileW.argtypes=[wintypes.LPCWSTR,wintypes.DWORD,wintypes.DWORD,ctypes.c_void_p,
            wintypes.DWORD,wintypes.DWORD,wintypes.HANDLE]
        k32.CreateFileW.restype=wintypes.HANDLE
        k32.CloseHandle.argtypes=[wintypes.HANDLE]
        # The existing writer allows read/write/delete sharing. It is the
        # installer's reciprocal FileShare.Read that must refuse the writer.
        lock=k32.CreateFileW(str(self.zip),0x40000000,7,None,3,0,None)
        self.assertNotEqual(lock,ctypes.c_void_p(-1).value)
        try:
            result=self.execute(sha=sha)
        finally:
            k32.CloseHandle(lock)
        self.assertNotEqual(result.returncode,0,result.stdout)
        self.assertIn("UPDATE_FAILED",result.stdout)
        self.assertNotIn("UPDATE_OK",result.stdout)
        self.assertNotIn("RECOVERY_REQUIRED",result.stdout)
        self.assertEqual(self.snapshot(),self.original)
        # A held external handle can defer best-effort stage removal; never
        # require deletion while it is held. TemporaryDirectory owns cleanup.

    def test_empty_archive_refuses_opened_size(self):
        self.zip.write_bytes(b"")
        self.assert_rejected(self.execute(),"ZIP size exceeds limit")

    def test_mid_commit_failure_rolls_back_first_real_replacement(self):
        self.archive()
        # Insert a deterministic failure immediately after the first real
        # File.Replace. All staging, mutation and rollback code stays exact.
        needle="$j.Applied=$true"
        self.assertEqual(SCRIPT.count(needle),1)
        script=SCRIPT.replace(needle,needle+"\n        throw 'synthetic mid-commit fault'")
        self.assert_rejected(self.execute(script),"synthetic mid-commit fault")

    def test_mid_commit_new_file_is_removed_on_rollback(self):
        (self.root/DRIVER).unlink()
        del self.original[DRIVER]
        self.archive()
        needle="$j.Applied=$true"
        script=SCRIPT.replace(needle,needle+"\n        throw 'synthetic new-file fault'")
        self.assert_rejected(self.execute(script),"synthetic new-file fault")

if __name__=="__main__":
    unittest.main()
