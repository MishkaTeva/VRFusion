import hashlib
import contextlib
import io
import sys
import importlib.util
import json
import os
import subprocess
from pathlib import Path
import tempfile
import unittest
from unittest import mock
import xml.etree.ElementTree as ET
import zipfile
import re

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("package_pc", ROOT / "tools/release/package_pc.py")
pc = importlib.util.module_from_spec(spec)
assert spec.loader
spec.loader.exec_module(pc)


def synthetic_pe(name, directories=16):
    # Complete bounded headers only, deliberately not a loadable executable.
    optional_size = 112 + directories * 8
    header = bytearray(88 + optional_size + 40)
    header[:2] = b"MZ"
    header[60:64] = (64).to_bytes(4, "little")
    header[64:70] = b"PE\0\0\x64\x86"
    header[70:72] = (1).to_bytes(2, "little")  # section count
    header[84:86] = optional_size.to_bytes(2, "little")
    header[86:88] = (0x2022 if name.endswith(".dll") else 0x22).to_bytes(2, "little")
    header[88:90] = (0x20b).to_bytes(2, "little")
    header[196:200] = directories.to_bytes(4, "little")
    return bytes(header)


class ReleasePackage(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="VRFusion release pack ")
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.repo, self.stage, self.out, self.out2 = [base / n for n in ("checkout", "staging", "release", "release2")]
        for d in (self.repo, self.stage, self.out, self.out2):
            d.mkdir()
        self.version, self.paths = pc.version_and_payload(ROOT)
        for p in self.paths:
            file = self.repo / p
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(self.version.encode("ascii") if p == pc.VERSION_FILE else b"fixture file")
        notices = self.repo / pc.H2_NOTICES
        notices.parent.mkdir(parents=True, exist_ok=True)
        notices.write_bytes(b"H2 fixture notices")
        (self.repo / pc.PAYLOAD_FILE).write_text("\n".join(self.paths) + "\n", encoding="ascii")
        manifest = self.repo / "app_src/AndroidManifest.xml"
        manifest.parent.mkdir(parents=True)
        manifest.write_text(f'<manifest xmlns:android="http://schemas.android.com/apk/res/android" android:versionName="{self.version}"/>',
                            encoding="utf-8")
        self.records = []
        for i, p in enumerate(sorted(pc.BINARIES)):
            name = f"artifact {i}.bin"
            # Manifest aliases cannot be used to smuggle arbitrary filenames:
            # use canonical relative staging names independent of directory spaces.
            name = name.replace(" ", "_")
            data = synthetic_pe(p) + ("synthetic " + p).encode("ascii")
            (self.stage / name).write_bytes(data)
            self.records.append({"path": p, "file": name, "sha256": hashlib.sha256(data).hexdigest()})
        self.manifest = self.stage / "artifacts.json"
        self.write_manifest()

    def write_manifest(self):
        self.manifest.write_text(json.dumps({"artifacts": self.records}), encoding="utf-8")

    def build(self, output=None, tag=None):
        return pc.package(self.repo, self.manifest, output or self.out, tag or ("v" + self.version))

    def bundle_fixture(self):
        manifest = self.repo / "app_src/AndroidManifest.xml"
        manifest.write_text(f'<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.vrfusion.tracker" android:versionName="{self.version}" android:versionCode="20200"/>',
                            encoding="utf-8")
        apk = self.stage / "candidate.apk"
        with zipfile.ZipFile(apk,"w") as archive:
            archive.writestr("AndroidManifest.xml",b"synthetic manifest")
            archive.writestr("classes.dex",b"synthetic dex")
            archive.writestr("lib/arm64-v8a/libfixture.so",b"synthetic library")
        actual = {"package":"com.vrfusion.tracker","version_name":self.version,"version_code":20200,
                  "native_abis":["arm64-v8a"]}
        bundle = {"schema":1,"tag":"v"+self.version,
                  "pc_manifest":{"file":self.manifest.name,"sha256":pc.sha256_file(self.manifest)},
                  "apk":{"file":apk.name,"sha256":pc.sha256_file(apk),**actual}}
        bundle_path=self.stage/"bundle.json"
        return apk,actual,bundle,bundle_path

    def test_h2_license_notices_are_mandatory_without_changing_updater_names(self):
        self.assertNotIn(pc.H2_NOTICES, self.paths)
        self.assertIn("LICENSE", self.paths)
        self.assertTrue((ROOT / pc.H2_NOTICES).is_file())
        archive = self.build()
        with zipfile.ZipFile(archive) as z:
            self.assertEqual(z.read("LICENSE"), b"fixture file\n\nH2 fixture notices")
            self.assertNotIn(pc.H2_NOTICES, z.namelist())
        self.assertEqual((self.repo / "LICENSE").read_bytes(), b"fixture file")
        (self.repo / pc.H2_NOTICES).unlink()
        with self.assertRaises(FileNotFoundError):
            pc.version_and_payload(self.repo)

    def test_verify_bundle_no_writes_and_cross_artifact_identity(self):
        apk,actual,bundle,bundle_path=self.bundle_fixture()
        bundle_path.write_text(json.dumps(bundle),encoding="utf-8")
        before={p.name:pc.sha256_file(p) for p in self.stage.iterdir() if p.is_file()}
        inspected=[]
        def inspect(path):
            inspected.append(path)
            return actual
        result=pc.verify_bundle(self.repo,bundle_path,inspect)
        self.assertEqual(inspected,[apk.resolve()])
        self.assertEqual(result["pc_x64_count"],len(pc.BINARIES))
        self.assertEqual(result["apk"],actual)
        self.assertEqual(result["apk_sha256"],bundle["apk"]["sha256"])
        self.assertEqual(before,{p.name:pc.sha256_file(p) for p in self.stage.iterdir() if p.is_file()})
        self.assertEqual(list(self.out.iterdir()),[])

    def test_verify_bundle_rejects_staged_binary_edit_during_apk_inspection(self):
        apk,actual,bundle,bundle_path=self.bundle_fixture()
        bundle_path.write_text(json.dumps(bundle),encoding="utf-8")
        manifest_hash=pc.sha256_file(self.manifest)
        apk_hash=pc.sha256_file(apk)
        # Each of the seven binaries must be revalidated, even when its
        # staging path, PE header, size, manifest and APK are unchanged.
        for record in self.records:
            with self.subTest(binary=record["path"]):
                binary=self.stage/record["file"]
                original=binary.read_bytes()
                replacement=original[:-1]+bytes([original[-1]^1])
                calls=[]
                def inspect(path):
                    calls.append(path)
                    binary.write_bytes(replacement)
                    return actual
                try:
                    with self.assertRaisesRegex(ValueError,"staged artifact SHA-256 mismatch"):
                        pc.verify_bundle(self.repo,bundle_path,inspect)
                    self.assertEqual(calls,[apk.resolve()])
                    self.assertEqual(binary.read_bytes(),replacement)
                    self.assertEqual(pc.sha256_file(self.manifest),manifest_hash)
                    self.assertEqual(pc.sha256_file(apk),apk_hash)
                    self.assertEqual(list(self.out.iterdir()),[])
                finally:
                    binary.write_bytes(original)

    def test_verify_bundle_rejects_pc_manifest_edit_before_second_read(self):
        apk,actual,bundle,bundle_path=self.bundle_fixture()
        bundle_path.write_text(json.dumps(bundle),encoding="utf-8")
        original=self.manifest.read_bytes()
        def inspect(path):
            self.assertEqual(path,apk.resolve())
            self.manifest.write_bytes(original+b" ")
            return actual
        try:
            with mock.patch.object(pc,"artifact_metadata",wraps=pc.artifact_metadata) as artifacts:
                with self.assertRaisesRegex(ValueError,"bundle changed during verification"):
                    pc.verify_bundle(self.repo,bundle_path,inspect)
                artifacts.assert_called_once_with(self.manifest.resolve())
            self.assertEqual(self.manifest.read_bytes(),original+b" ")
            self.assertEqual(list(self.out.iterdir()),[])
        finally:
            self.manifest.write_bytes(original)

    def test_verify_bundle_rejects_top_level_manifest_change_before_second_read(self):
        apk,actual,bundle,bundle_path=self.bundle_fixture()
        original=json.dumps(bundle).encode("utf-8")
        for kind in ("valid_edit", "valid_replacement", "removed", "oversized"):
            with self.subTest(kind=kind):
                bundle_path.write_bytes(original)
                before={p.name:pc.sha256_file(p) for p in self.stage.iterdir()
                        if p.is_file() and p!=bundle_path}
                def inspect(path):
                    self.assertEqual(path,apk.resolve())
                    if kind=="valid_edit":
                        bundle_path.write_bytes(original+b" ")
                    elif kind=="valid_replacement":
                        replacement=self.stage/"replacement.json"
                        replacement.write_bytes(original+b"\n")
                        replacement.replace(bundle_path)
                    elif kind=="removed":
                        bundle_path.unlink()
                    else:
                        bundle_path.write_bytes(original+b" "*(64*1024+1-len(original)))
                    return actual
                with mock.patch.object(pc,"artifact_metadata",wraps=pc.artifact_metadata) as artifacts:
                    with self.assertRaisesRegex(ValueError,"bundle changed during verification"):
                        pc.verify_bundle(self.repo,bundle_path,inspect)
                    artifacts.assert_called_once_with(self.manifest.resolve())
                self.assertEqual(before,{p.name:pc.sha256_file(p) for p in self.stage.iterdir()
                                         if p.is_file() and p!=bundle_path})
                self.assertEqual(list(self.out.iterdir()),[])

    def test_verify_bundle_rejects_top_level_manifest_change_at_final_fence(self):
        apk,actual,bundle,bundle_path=self.bundle_fixture()
        original=json.dumps(bundle).encode("utf-8")
        bundle_path.write_bytes(original)
        before={p.name:pc.sha256_file(p) for p in self.stage.iterdir()
                if p.is_file() and p!=bundle_path}
        calls=[]
        artifact_metadata=pc.artifact_metadata
        def read_artifacts(path):
            calls.append(path)
            result=artifact_metadata(path)
            if len(calls)==2:
                bundle_path.write_bytes(original+b"\n")  # still valid and same references
            return result
        with mock.patch.object(pc,"artifact_metadata",side_effect=read_artifacts):
            with self.assertRaisesRegex(ValueError,"bundle changed during verification"):
                pc.verify_bundle(self.repo,bundle_path,lambda path:actual)
        self.assertEqual(calls,[self.manifest.resolve()]*2)
        self.assertEqual(before,{p.name:pc.sha256_file(p) for p in self.stage.iterdir()
                                 if p.is_file() and p!=bundle_path})
        self.assertEqual(list(self.out.iterdir()),[])

    def test_verify_bundle_top_level_manifest_exact_byte_limit_and_bom(self):
        _,actual,bundle,bundle_path=self.bundle_fixture()
        original=b"\xef\xbb\xbf"+json.dumps(bundle).encode("utf-8")
        bounded=original+b" "*(64*1024-len(original))
        bundle_path.write_bytes(bounded)
        self.assertEqual(pc.verify_bundle(self.repo,bundle_path,lambda path:actual)["apk"],actual)
        bundle_path.write_bytes(bounded+b" ")
        inspect=mock.Mock(return_value=actual)
        with self.assertRaisesRegex(ValueError,"bundle manifest too large"):
            pc.verify_bundle(self.repo,bundle_path,inspect)
        inspect.assert_not_called()
        self.assertEqual(list(self.out.iterdir()),[])

    def test_bundle_reference_byte_budgets_are_inclusive_before_inspection(self):
        apk,actual,bundle,path=self.bundle_fixture()
        path.write_text(json.dumps(bundle),encoding="utf-8")
        apk_size,manifest_size=apk.stat().st_size,self.manifest.stat().st_size
        exact={"MAX_APK_BYTES":apk_size,"MAX_STAGE_MANIFEST_BYTES":manifest_size}
        before={p.name:p.read_bytes() for p in self.stage.iterdir() if p.is_file()}
        with mock.patch.multiple(pc,**exact):
            inspect=mock.Mock(return_value=actual)
            result=pc.verify_bundle(self.repo,path,inspect)
            self.assertEqual(result["apk"],actual)
            self.assertEqual(result["pc_x64_count"],len(pc.BINARIES))
            inspect.assert_called_once_with(apk.resolve())
        # Valid hashes and synthetic valid APK metadata cannot make a release
        # outside the deployed updater's byte budget acceptable.
        for key,message in (("MAX_APK_BYTES","APK size outside Android updater limit"),
                            ("MAX_STAGE_MANIFEST_BYTES","stage manifest too large")):
            with self.subTest(cap=key),mock.patch.multiple(pc,**{**exact,key:exact[key]-1}):
                inspect=mock.Mock(side_effect=AssertionError("invalid reference reached SDK"))
                with mock.patch.object(pc,"artifact_metadata",wraps=pc.artifact_metadata) as artifacts:
                    with self.assertRaisesRegex(ValueError,message):
                        pc.verify_bundle(self.repo,path,inspect)
                    if key=="MAX_STAGE_MANIFEST_BYTES":artifacts.assert_not_called()
                inspect.assert_not_called()
        self.assertEqual(before,{p.name:p.read_bytes() for p in self.stage.iterdir() if p.is_file()})
        original=apk.read_bytes()
        try:
            apk.write_bytes(b"")
            bundle["apk"]["sha256"]=hashlib.sha256(b"").hexdigest()
            path.write_text(json.dumps(bundle),encoding="utf-8")
            inspect=mock.Mock(return_value=actual)
            with self.assertRaisesRegex(ValueError,"APK size outside Android updater limit"):
                pc.verify_bundle(self.repo,path,inspect)
            inspect.assert_not_called()
        finally:
            apk.write_bytes(original)
        self.assertEqual(list(self.out.iterdir()),[])

    def test_bundle_final_reference_hashes_reapply_same_byte_budgets(self):
        apk,actual,bundle,path=self.bundle_fixture()
        path.write_text(json.dumps(bundle),encoding="utf-8")
        exact={"MAX_APK_BYTES":apk.stat().st_size,"MAX_STAGE_MANIFEST_BYTES":self.manifest.stat().st_size}
        for candidate,error in ((apk,"APK size outside Android updater limit"),
                                (self.manifest,"stage manifest too large")):
            with self.subTest(reference=candidate.name),mock.patch.multiple(pc,**exact):
                original=candidate.read_bytes()
                def inspect(selected):
                    self.assertEqual(selected,apk.resolve())
                    with candidate.open("ab") as stream:stream.write(b" ")
                    return actual
                try:
                    with mock.patch.object(pc,"artifact_metadata",wraps=pc.artifact_metadata) as artifacts:
                        with self.assertRaisesRegex(ValueError,error):
                            pc.verify_bundle(self.repo,path,inspect)
                        self.assertEqual(artifacts.call_count,1 if candidate==self.manifest else 2)
                    self.assertEqual(candidate.read_bytes(),original+b" ")
                    self.assertEqual(list(self.out.iterdir()),[])
                finally:
                    candidate.write_bytes(original)

    def test_bundle_reference_hashes_charge_actual_growth_and_empty_read(self):
        # Small caps exercise an actual streamed growth boundary without
        # creating multi-megabyte synthetic APKs or manifests.
        for suffix,key,error in ((".apk","MAX_APK_BYTES","APK size outside Android updater limit"),
                                 (".json","MAX_STAGE_MANIFEST_BYTES","stage manifest too large")):
            with self.subTest(kind=suffix),mock.patch.object(pc,key,4):
                for data,estimate,accepted,reads in (
                    ([b"abcd",b""],1,True,[mock.call(5),mock.call(1)]),
                    ([b"abcd",b"e"],1,False,[mock.call(5),mock.call(1)]),
                    ([b"abcde"],1,False,[mock.call(5)]),
                    ([b""],1,False,[mock.call(5)]),
                    ([],0,False,[]),([],5,False,[])):
                    stream=mock.MagicMock();stream.__enter__.return_value=stream;stream.read.side_effect=data
                    with mock.patch.object(pc.Path,"open",return_value=stream), \
                         mock.patch.object(pc.os,"fstat",return_value=mock.Mock(st_size=estimate)):
                        if accepted:
                            self.assertEqual(pc.bundle_reference_sha256(Path("fixture"+suffix),suffix),hashlib.sha256(b"abcd").hexdigest())
                        else:
                            with self.assertRaisesRegex(ValueError,error):
                                pc.bundle_reference_sha256(Path("fixture"+suffix),suffix)
                    self.assertEqual(stream.read.call_args_list,reads)
        # Valid reference digests remain the exact generic hash bytes.
        apk,_,_,_=self.bundle_fixture()
        for ref in (apk,self.manifest):
            self.assertEqual(pc.bundle_reference_sha256(ref,ref.suffix),pc.sha256_file(ref))

    def test_inspect_apk_size_preflight_and_between_sdk_phases(self):
        apk,actual,_,sdk,_,_,_,_,result,badging=self.signer_pin_fixture()
        original=apk.read_bytes();size=len(original)
        for candidate in (apk,self.stage/"missing.apk",self.stage):
            with self.subTest(input=candidate.name),mock.patch.object(pc,"MAX_APK_BYTES",size-1), \
                 mock.patch.object(pc,"run_verifier",side_effect=AssertionError("malformed APK accessed SDK")) as verify, \
                 mock.patch.object(pc,"java_launcher",side_effect=AssertionError("malformed APK accessed Java")) as java:
                with self.assertRaises(pc.InvalidApk):pc.inspect_apk(candidate,sdk)
                verify.assert_not_called();java.assert_not_called()
        with mock.patch.object(pc,"MAX_APK_BYTES",size),mock.patch.object(pc,"java_launcher",return_value="fixture-java"):
            with mock.patch.object(pc,"run_verifier",side_effect=[result(0),result(0),result(0),result(0,badging)]) as run:
                self.assertEqual(pc.inspect_apk(apk,sdk),actual)
                self.assertEqual(run.call_count,4)
            # Grow the file during the SDK version check, signature check,
            # or badging. Do not follow up with another tool/ZIP read.
            for grow_at in (1,2,3,4):
                calls=[]
                def verifier(args):
                    calls.append(args)
                    if len(calls)==grow_at:
                        with apk.open("ab") as stream:stream.write(b"x")
                    return result(0,badging if len(calls)==4 else b"")
                try:
                    with mock.patch.object(pc,"run_verifier",side_effect=verifier), \
                         mock.patch.object(pc.zipfile,"ZipFile",wraps=pc.zipfile.ZipFile) as read_zip:
                        with self.assertRaisesRegex(pc.InvalidApk,"APK size outside Android updater limit"):
                            pc.inspect_apk(apk,sdk)
                        self.assertEqual(len(calls),max(2,grow_at))
                        read_zip.assert_not_called()
                finally:apk.write_bytes(original)

    def test_verify_bundle_declared_and_actual_mismatches(self):
        apk,actual,original,bundle_path=self.bundle_fixture()
        for kind in ("apk_hash","pc_hash","pc_binary_hash","tag","schema","apk_path","package",
                     "version","version_code","bool_code","abi_duplicate","abi_unsorted","actual_package",
                     "actual_version","actual_code","actual_abi","change_during_inspection","duplicate_key"):
            with self.subTest(kind=kind):
                bundle=json.loads(json.dumps(original)); observed=dict(actual)
                if kind=="apk_hash": bundle["apk"]["sha256"]="0"*64
                if kind=="pc_hash": bundle["pc_manifest"]["sha256"]="0"*64
                if kind=="pc_binary_hash":
                    self.records[0]["sha256"]="0"*64;self.write_manifest()
                    bundle["pc_manifest"]["sha256"]=pc.sha256_file(self.manifest)
                if kind=="tag": bundle["tag"]="v9.9.9"
                if kind=="schema": bundle["schema"]=True
                if kind=="apk_path": bundle["apk"]["file"]="../candidate.apk"
                if kind=="package": bundle["apk"]["package"]="com.other.app"
                if kind=="version": bundle["apk"]["version_name"]="9.9.9"
                if kind=="version_code": bundle["apk"]["version_code"]=1
                if kind=="bool_code": bundle["apk"]["version_code"]=True
                if kind=="abi_duplicate": bundle["apk"]["native_abis"]=["arm64-v8a","arm64-v8a"]
                if kind=="abi_unsorted": bundle["apk"]["native_abis"]=["x86_64","arm64-v8a"]
                if kind=="actual_package": observed["package"]="com.other.app"
                if kind=="actual_version": observed["version_name"]="9.9.9"
                if kind=="actual_code": observed["version_code"]=1
                if kind=="actual_abi": observed["native_abis"]=[]
                apk_bytes=apk.read_bytes()
                text=json.dumps(bundle)
                if kind=="duplicate_key": text=text.replace('"schema": 1','"schema": 1, "schema": 1')
                bundle_path.write_text(text,encoding="utf-8")
                def inspect(path):
                    if kind=="change_during_inspection": path.write_bytes(b"changed")
                    return observed
                try:
                    with self.assertRaises((ValueError,FileNotFoundError)):
                        pc.verify_bundle(self.repo,bundle_path,inspect)
                finally:
                    if kind=="change_during_inspection": apk.write_bytes(apk_bytes)
                    if kind=="pc_binary_hash":
                        self.records[0]["sha256"]=pc.sha256_file(self.stage/self.records[0]["file"]);self.write_manifest()
                self.assertEqual(list(self.out.iterdir()),[])

    def test_apk_metadata_actual_badging_shape_and_zip_abi(self):
        apk,actual,_,_=self.bundle_fixture()
        badging=(f"package: name='com.vrfusion.tracker' versionCode='20200' versionName='{self.version}' "
                 "platformBuildVersionName='14' platformBuildVersionCode='34'\nsdkVersion:'24'\n")
        self.assertEqual(pc.apk_metadata(badging,apk),actual)
        for invalid in ("",badging+badging,badging.replace("20200","0"),badging.replace("20200","2147483648")):
            with self.assertRaises(ValueError): pc.apk_metadata(invalid,apk)
        with zipfile.ZipFile(apk,"a") as archive:
            archive.writestr("lib/../libfixture.so",b"invalid ABI")
        with self.assertRaises(ValueError): pc.apk_metadata(badging,apk)

    def test_apk_requires_nonempty_primary_dex_and_manifest(self):
        apk,actual,_,_=self.bundle_fixture()
        badging=(f"package: name='com.vrfusion.tracker' versionCode='20200' versionName='{self.version}' "
                 "platformBuildVersionName='14'\n")
        for missing in ("classes.dex","AndroidManifest.xml"):
            for empty in (False,True):
                with self.subTest(missing=missing,empty=empty):
                    with zipfile.ZipFile(apk,"w") as archive:
                        for name in ("classes.dex","AndroidManifest.xml"):
                            if name != missing: archive.writestr(name,b"fixture")
                            elif empty: archive.writestr(name,b"")
                    with self.assertRaises(ValueError): pc.apk_metadata(badging,apk)

    def test_java_home_fallback_and_unavailable_verifier(self):
        home=self.stage/"jdk"
        binary=home/"bin"/("java.exe" if os.name=="nt" else "java")
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b"fixture launcher never executed")
        with mock.patch.object(pc.shutil,"which",return_value=None),mock.patch.dict(os.environ,{"JAVA_HOME":str(home)}):
            self.assertEqual(pc.java_launcher(),str(binary.resolve()))
            binary.unlink()
            with self.assertRaises(pc.VerifierUnavailable): pc.java_launcher()
        with mock.patch.object(pc.shutil,"which",return_value=None),mock.patch.dict(os.environ,{"JAVA_HOME":"relative-jdk"}):
            with self.assertRaises(pc.VerifierUnavailable): pc.java_launcher()

    def test_verifier_availability_distinct_from_apk_rejection(self):
        apk,actual,_,_=self.bundle_fixture()
        sdk=self.stage/"sdk"
        for name in ("build-tools/34.0.0/aapt2"+(".exe" if os.name=="nt" else ""),
                     "build-tools/34.0.0/lib/apksigner.jar"):
            file=sdk/name
            file.parent.mkdir(parents=True,exist_ok=True)
            file.write_bytes(b"fixture never executed")
        result=lambda code,stdout=b"":subprocess.CompletedProcess([],code,stdout=stdout)
        badging=(f"package: name='com.vrfusion.tracker' versionCode='20200' versionName='{self.version}'\n").encode()
        with mock.patch.object(pc,"java_launcher",return_value="fixture-java"):
            for codes in ([1],[0,1]):
                with self.subTest(codes=codes),mock.patch.object(pc,"run_verifier",side_effect=[result(c) for c in codes]):
                    with self.assertRaises(pc.VerifierUnavailable): pc.inspect_apk(apk,sdk)
            for codes in ([0,0,1],[0,0,0,1]):
                with self.subTest(codes=codes),mock.patch.object(pc,"run_verifier",side_effect=[result(c) for c in codes]):
                    with self.assertRaises(pc.InvalidApk): pc.inspect_apk(apk,sdk)
            with mock.patch.object(pc,"run_verifier",side_effect=[result(0),result(0),result(0),result(0,badging)]):
                self.assertEqual(pc.inspect_apk(apk,sdk),actual)
        with self.assertRaises(pc.VerifierUnavailable): pc.inspect_apk(apk,sdk/"missing")
        with mock.patch.object(pc.subprocess,"run",side_effect=FileNotFoundError):
            with self.assertRaises(pc.VerifierUnavailable): pc.run_verifier(["fixture"])

    def signer_pin_fixture(self):
        apk,actual,bundle,path=self.bundle_fixture()
        path.write_text(json.dumps(bundle),encoding="utf-8")
        sdk=self.stage/"sdk"
        signer=sdk/"build-tools/34.0.0/lib/apksigner.jar"
        aapt=sdk/("build-tools/34.0.0/aapt2"+(".exe" if os.name=="nt" else ""))
        for file in (aapt,signer):
            file.parent.mkdir(parents=True,exist_ok=True)
            file.write_bytes(b"fixture never executed")
        pin="ab"*32
        digest=("Signer #1 certificate SHA-256 digest: "+pin+"\n").encode()
        report=(b"Signer #1 certificate DN: CN=private-fixture\r\n"+digest
                +b"Signer #1 certificate SHA-1 digest: "+b"1"*40+b"\n"
                +b"Signer #1 certificate MD5 digest: "+b"2"*32+b"\n"
                +b"Source Stamp Signer certificate SHA-256 digest: "+b"3"*64+b"\n")
        result=lambda code,stdout=b"":subprocess.CompletedProcess([],code,stdout=stdout)
        badging=(f"package: name='com.vrfusion.tracker' versionCode='20200' versionName='{self.version}'\n").encode()
        return apk,actual,path,sdk,signer,pin,digest,report,result,badging

    def test_opt_in_apk_signer_pin_and_default_compatibility(self):
        apk,actual,_,sdk,signer,pin,digest,report,result,badging=self.signer_pin_fixture()
        with mock.patch.object(pc,"java_launcher",return_value="fixture-java"):
            upper_report=b"Number of signers: 1\r\n"+digest.replace(pin.encode(),pin.upper().encode()).replace(b"\n",b"\r\n")
            for expected,verify_stdout in ((None,b""),(pin.upper(),report),(pin,upper_report)):
                with self.subTest(pinned=expected is not None),mock.patch.object(pc.subprocess,"run",side_effect=[result(0),result(0),result(0,verify_stdout),result(0,badging)]) as run:
                    self.assertEqual(pc.inspect_apk(apk,sdk,expected_signer_sha256=expected),actual)
                    argv=["fixture-java","-jar",str(signer.resolve()),"verify"]
                    if expected is not None: argv.append("--print-certs")
                    argv.append(str(apk))
                    self.assertEqual(run.call_args_list[2],mock.call(argv,capture_output=True,timeout=30,check=False))
                    self.assertEqual(run.call_count,4)
            cases={
                "mismatch": (0,digest.replace(pin.encode(),b"4"*64)),
                "unsigned": (1,report), "non_utf8": (0,report+b"\xff"), "absent": (0,b""),
                "source_stamp_only": (0,b"Source Stamp "+digest),
                "public_key_only": (0,digest.replace(b"certificate",b"public key")),
                "duplicate": (0,digest+digest),
                "conflict": (0,digest+digest.replace(pin.encode(),b"4"*64)),
                "multi_signer": (0,digest+digest.replace(b"#1",b"#2")),
                "multi_signer_other_field": (0,digest+b"Signer #2 certificate DN: CN=second\n"),
                "multi_count": (0,b"Number of signers: 2\n"+digest),
                "duplicate_count": (0,b"Number of signers: 1\n"*2+digest),
                "short": (0,digest[:-2]+b"\n"),
                "invalid_hex": (0,digest.replace(pin.encode(),b"g"*64)),
                "suffix": (0,digest.rstrip()+b" extra\n"),
                "indent": (0,b" "+digest), "ambiguous_indent": (0,digest+b" "+digest),
                "embedded_cr": (0,digest+b"Signer #1 certificate DN: fixture\r"+digest),
                "alternate_separator": (0,digest+b"Signer #1 certificate DN: fixture"+"\u2028".encode()+digest),
                "rotation": (0,digest.replace(b"#1",b"(minSdkVersion=33, maxSdkVersion=34)")),
                "mixed_rotation": (0,digest+digest.replace(b"#1",b"(minSdkVersion=33, maxSdkVersion=34)")),
            }
            for kind,(code,output) in cases.items():
                with self.subTest(kind=kind),mock.patch.object(pc.subprocess,"run",side_effect=[result(0),result(0),result(code,output)]) as run:
                    with self.assertRaises(pc.InvalidApk) as error:
                        pc.inspect_apk(apk,sdk,expected_signer_sha256=pin)
                    self.assertNotIn(pin,str(error.exception))
                    self.assertNotIn("private-fixture",str(error.exception))
                    self.assertEqual(run.call_count,3)
            with mock.patch.object(pc.subprocess,"run",side_effect=[result(0),result(0),subprocess.TimeoutExpired("fixture",30)]) as run:
                with self.assertRaises(pc.VerifierUnavailable):
                    pc.inspect_apk(apk,sdk,expected_signer_sha256=pin)
                self.assertEqual(run.call_count,3)
            with mock.patch.object(pc.subprocess,"run",side_effect=AssertionError("invalid pin accessed SDK")):
                for invalid in ("",pin+"0",pin[:-1],"g"*64," "+pin,pin+"\n",123):
                    with self.subTest(invalid=invalid),self.assertRaises(ValueError):
                        pc.inspect_apk(apk,sdk,expected_signer_sha256=invalid)

    def test_opt_in_pin_cli_result_is_only_boolean_and_failure_is_private(self):
        _,_,path,sdk,_,pin,_,report,result,badging=self.signer_pin_fixture()
        args=["package_pc.py","--verify-bundle",str(path),"--sdk-root",str(sdk)]
        before={p: p.read_bytes() for p in self.stage.rglob("*") if p.is_file()}
        outputs=[]
        with mock.patch.object(pc,"REPO",self.repo),mock.patch.object(pc,"java_launcher",return_value="fixture-java"):
            for extra in ([],["--expected-apk-signer-sha256",pin.upper()]):
                out,err=io.StringIO(),io.StringIO()
                with mock.patch.object(sys,"argv",args+extra),mock.patch.object(pc.subprocess,"run",side_effect=[result(0),result(0),result(0,report),result(0,badging)]),contextlib.redirect_stdout(out),contextlib.redirect_stderr(err):
                    pc.main()
                self.assertEqual(err.getvalue(),"")
                self.assertNotIn(pin,out.getvalue())
                self.assertNotIn("private-fixture",out.getvalue())
                outputs.append(json.loads(out.getvalue()))
            self.assertNotIn("apk_signer_pin_verified",outputs[0])
            self.assertIs(outputs[1].pop("apk_signer_pin_verified"),True)
            self.assertEqual(outputs[1],outputs[0])
            out,err=io.StringIO(),io.StringIO()
            with mock.patch.object(sys,"argv",args+["--expected-apk-signer-sha256","4"*64]),mock.patch.object(pc.subprocess,"run",side_effect=[result(0),result(0),result(0,report)]),contextlib.redirect_stdout(out),contextlib.redirect_stderr(err):
                with self.assertRaises(SystemExit) as failure: pc.main()
            self.assertEqual(failure.exception.code,1)
            self.assertEqual(out.getvalue(),"")
            self.assertEqual(err.getvalue(),"APK verification rejected\n")
        self.assertEqual(before,{p: p.read_bytes() for p in self.stage.rglob("*") if p.is_file()})
        self.assertEqual(list(self.out.iterdir()),[])

    def test_archive_payload_digest_proves_content_beyond_internal_crc(self):
        archive = self.out / "fixture.zip"
        expected = {"a.txt": (3, hashlib.sha256(b"abc").hexdigest()),
                    "b.txt": (0, hashlib.sha256(b"").hexdigest())}
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("a.txt", b"abc")
            z.writestr("b.txt", b"")
        pc.verify_archive_payload(archive, expected)
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("a.txt", b"xyz")  # self-consistent ZIP and CRC, wrong bytes
            z.writestr("b.txt", b"")
        with zipfile.ZipFile(archive) as z:
            self.assertIsNone(z.testzip())
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            pc.verify_archive_payload(archive, expected)
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("a.txt", b"ab")
            z.writestr("b.txt", b"")
        with self.assertRaisesRegex(ValueError, "size mismatch"):
            pc.verify_archive_payload(archive, expected)
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("b.txt", b"")
            z.writestr("a.txt", b"abc")
        with self.assertRaisesRegex(ValueError, "names/order mismatch"):
            pc.verify_archive_payload(archive, expected)

    def test_package_never_publishes_or_leaves_temp_on_digest_verifier_failure(self):
        with mock.patch.object(pc, "verify_archive_payload", side_effect=ValueError("ZIP payload digest mismatch")):
            with self.assertRaisesRegex(ValueError, "digest mismatch"):
                pc.package(self.repo, self.manifest, self.out, "v" + self.version)
        self.assertEqual(list(self.out.iterdir()), [])

    def test_pc_package_and_existing_verifier_share_inclusive_updater_budgets(self):
        baseline = self.build()
        original = baseline.read_bytes()
        with zipfile.ZipFile(baseline) as z:
            sizes = [entry.file_size for entry in z.infolist()]
        exact = {"MAX_PC_MEMBER_BYTES": max(sizes), "MAX_PC_EXPANDED_BYTES": sum(sizes),
                 "MAX_PC_ARCHIVE_BYTES": len(original)}
        stage_pin = pc.sha256_file(self.manifest)
        archive_pin = pc.sha256_file(baseline)
        # Every limit is independently inclusive. A failure during packaging
        # must leave neither a destination nor a partial temporary ZIP.
        for key, message in (("MAX_PC_MEMBER_BYTES", "expanded member"),
                             ("MAX_PC_EXPANDED_BYTES", "expanded payload"),
                             ("MAX_PC_ARCHIVE_BYTES", "ZIP exceeds updater")):
            with self.subTest(cap=key), mock.patch.multiple(pc, **{**exact,key:exact[key]-1}):
                with self.assertRaisesRegex(ValueError, message):
                    self.build(self.out2)
                self.assertEqual(list(self.out2.iterdir()), [])
                with self.assertRaisesRegex(ValueError, message):
                    pc.verify_existing_pc_archive(self.repo,self.manifest,baseline,stage_pin,archive_pin)
                self.assertEqual(baseline.read_bytes(),original)
        with mock.patch.multiple(pc, **exact):
            at_limit = self.build(self.out2)
            self.assertEqual(at_limit.read_bytes(),original)
            self.assertEqual(pc.verify_existing_pc_archive(self.repo,self.manifest,at_limit,stage_pin,archive_pin)["archive_sha256"],archive_pin)

    def test_pc_input_growth_cannot_bypass_actual_read_budget(self):
        # A tiny fake regular-file size simulates a file growing after the
        # fstat check. Never allocate large test files to exercise this bound.
        for data, expected in ((b"abcd",b"abcd"),(b"abcde",None)):
            with self.subTest(data=data), mock.patch.object(pc,"MAX_PC_MEMBER_BYTES",4):
                stream=mock.MagicMock()
                stream.__enter__.return_value=stream
                stream.read.return_value=data
                with mock.patch.object(pc.Path,"open",return_value=stream), \
                        mock.patch.object(pc.os,"fstat",return_value=mock.Mock(st_size=1)):
                    if expected is None:
                        with self.assertRaisesRegex(ValueError,"expanded member"):
                            pc.read_pc_input(Path("fixture.bin"))
                    else:
                        self.assertEqual(pc.read_pc_input(Path("fixture.bin")),expected)
                stream.read.assert_called_once_with(5)
        # Pinning opens its own file handle, so enforce actual compressed-byte
        # count there too. Only one overflow byte is ever requested.
        with mock.patch.object(pc,"MAX_PC_ARCHIVE_BYTES",4):
            stream=mock.MagicMock()
            stream.__enter__.return_value=stream
            stream.read.side_effect=[b"abcd",b"e"]
            with mock.patch.object(pc.Path,"open",return_value=stream), \
                    mock.patch.object(pc.os,"fstat",return_value=mock.Mock(st_size=1)):
                with self.assertRaisesRegex(ValueError,"ZIP exceeds updater"):
                    pc.sha256_file(Path("fixture.zip"),pc_archive=True)
            self.assertEqual(stream.read.call_args_list,[mock.call(5),mock.call(1)])

    def test_merged_license_and_nonbinary_payload_obey_member_bound(self):
        # License and mandatory notices are separate inputs but one installed
        # member. Small individually valid files may overflow only after merge.
        limit = 512
        (self.repo/"LICENSE").write_bytes(b"a"*(limit-1))
        (self.repo/pc.H2_NOTICES).write_bytes(b"b")
        with mock.patch.object(pc,"MAX_PC_MEMBER_BYTES",limit):
            with self.assertRaisesRegex(ValueError,"expanded member"):
                self.build()
            self.assertEqual(list(self.out.iterdir()),[])
            (self.repo/"LICENSE").write_bytes(b"a"*(limit-3))
            archive=self.build()
            with zipfile.ZipFile(archive) as z:
                self.assertEqual(z.getinfo("LICENSE").file_size,limit)
            (self.repo/"README.md").write_bytes(b"a"*(limit+1))
            with self.assertRaisesRegex(ValueError,"expanded member"):
                self.build(self.out2)
            self.assertEqual(list(self.out2.iterdir()),[])

    def test_archive_payload_checks_expanded_limits_before_inflation(self):
        archive=self.out/"tiny.zip"
        members={"a.txt":b"abcd","b.txt":b"efgh"}
        with zipfile.ZipFile(archive,"w") as z:
            for name,data in members.items():
                z.writestr(name,data)
        expected={name:(len(data),hashlib.sha256(data).hexdigest()) for name,data in members.items()}
        for caps,message in (({"MAX_PC_MEMBER_BYTES":3},"expanded member"),
                             ({"MAX_PC_EXPANDED_BYTES":7},"expanded payload")):
            with self.subTest(caps=caps),mock.patch.multiple(pc,**caps),mock.patch.object(zipfile.ZipFile,"open") as inflate:
                with self.assertRaisesRegex(ValueError,message):
                    pc.verify_archive_payload(archive,expected)
                inflate.assert_not_called()
        with mock.patch.multiple(pc,MAX_PC_MEMBER_BYTES=4,MAX_PC_EXPANDED_BYTES=8):
            pc.verify_archive_payload(archive,expected)

    def test_existing_archive_verifier_is_read_only_and_requires_both_pins_and_payload(self):
        archive=self.build()
        original=archive.read_bytes()
        stage_pin=pc.sha256_file(self.manifest)
        archive_pin=pc.sha256_file(archive)
        result=pc.verify_existing_pc_archive(self.repo,self.manifest,archive,stage_pin,archive_pin)
        self.assertEqual(result["payload_count"],len(self.paths))
        self.assertEqual(result["pc_x64_count"],len(pc.BINARIES))
        self.assertEqual(result["archive_sha256"],archive_pin)
        self.assertEqual(archive.read_bytes(),original)
        self.assertEqual([entry.resolve() for entry in self.out.iterdir()],[archive.resolve()])
        for manifest_hash,zip_hash in (("0"*64,archive_pin),(stage_pin,"0"*64),(stage_pin,"bad")):
            with self.assertRaises(ValueError):
                pc.verify_existing_pc_archive(self.repo,self.manifest,archive,manifest_hash,zip_hash)
        # A pinned ZIP is still rejected if the current selected payload differs.
        (self.repo/"README.md").write_bytes(b"new selected source")
        with self.assertRaisesRegex(ValueError,"ZIP payload (size|digest) mismatch"):
            pc.verify_existing_pc_archive(self.repo,self.manifest,archive,stage_pin,archive_pin)
        self.assertEqual(archive.read_bytes(),original)

    def test_existing_archive_rejects_link_metadata_even_with_correct_byte_payload_and_pins(self):
        archive=self.build()
        with zipfile.ZipFile(archive) as z:
            entries=[(i,z.read(i)) for i in z.infolist()]
        entries[0][0].external_attr=0o120777 << 16  # symlink mode with correct bytes
        with zipfile.ZipFile(archive,"w") as z:
            for info,data in entries:
                z.writestr(info,data)
        with self.assertRaisesRegex(ValueError,"noncanonical ZIP member metadata"):
            pc.verify_existing_pc_archive(self.repo,self.manifest,archive,pc.sha256_file(self.manifest),pc.sha256_file(archive))

    def test_existing_archive_rechecks_source_and_pins_after_payload_verification(self):
        archive=self.build()
        stage_pin=pc.sha256_file(self.manifest)
        archive_pin=pc.sha256_file(archive)
        original=pc.verify_archive_payload
        def mutate_source(*args,**kwargs):
            original(*args,**kwargs)
            (self.repo/"README.md").write_bytes(b"modified during verification")
        with mock.patch.object(pc,"verify_archive_payload",side_effect=mutate_source):
            with self.assertRaisesRegex(ValueError,"source inputs changed"):
                pc.verify_existing_pc_archive(self.repo,self.manifest,archive,stage_pin,archive_pin)
        (self.repo/"README.md").write_bytes(b"fixture file")
        def mutate_archive(*args,**kwargs):
            original(*args,**kwargs)
            with archive.open("ab") as stream: stream.write(b"trailing bytes")
        with mock.patch.object(pc,"verify_archive_payload",side_effect=mutate_archive):
            with self.assertRaisesRegex(ValueError,"ZIP pin mismatch"):
                pc.verify_existing_pc_archive(self.repo,self.manifest,archive,stage_pin,archive_pin)

    def test_existing_archive_cli_requires_single_independent_pins_and_no_output(self):
        archive=self.build()
        base=["package_pc.py","--verify-pc-archive",str(archive),"--archive-stage-manifest",str(self.manifest)]
        pins=["--expected-archive-sha256",pc.sha256_file(archive),
              "--expected-stage-manifest-sha256",pc.sha256_file(self.manifest)]
        with mock.patch.object(pc,"REPO",self.repo),mock.patch.object(sys,"argv",base+pins),contextlib.redirect_stdout(io.StringIO()) as out:
            pc.main()
        self.assertEqual(json.loads(out.getvalue())["payload_count"],len(self.paths))
        for extra in ([],pins[:2],pins+pins[:2],pins+["--output-dir",str(self.out2)]):
            with mock.patch.object(pc,"REPO",self.repo),mock.patch.object(sys,"argv",base+extra),contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as failure:
                    pc.main()
            self.assertEqual(failure.exception.code,2)
        self.assertEqual(list(self.out2.iterdir()),[])

    def test_exact_reproducible_payload_excludes_private_files(self):
        (self.repo / "vrfusion_ui_cfg.json").write_text("private fixture", encoding="utf-8")
        (self.repo / "vrfusion_stream_presets.json").write_text("local preset fixture", encoding="utf-8")
        (self.repo / "vrfusion_stream_presets.lock").touch()
        (self.repo / "token.txt").write_text("synthetic secret", encoding="utf-8")
        a = self.build()
        b = self.build(self.out2)
        self.assertEqual(a.read_bytes(), b.read_bytes())
        with zipfile.ZipFile(a) as z:
            self.assertEqual(z.namelist(), self.paths)
            self.assertIsNone(z.testzip())
            self.assertNotIn("vrfusion_ui_cfg.json", z.namelist())
            self.assertNotIn("vrfusion_stream_presets.json", z.namelist())
            self.assertNotIn("vrfusion_stream_presets.lock", z.namelist())
            self.assertNotIn("token.txt", z.namelist())
            for p in pc.BINARIES:
                entry = next(x for x in self.records if x["path"] == p)
                self.assertEqual(hashlib.sha256(z.read(p)).hexdigest(), entry["sha256"])

    def test_stage_manifest_exact_byte_limit_and_bom(self):
        expected = {r["path"]: (self.stage / r["file"]).read_bytes()
                    for r in self.records}
        original = b"\xef\xbb\xbf" + self.manifest.read_bytes()
        limit = 64 * 1024
        bounded = original + b" " * (limit - len(original))
        self.manifest.write_bytes(bounded)
        self.assertEqual(pc.artifact_bytes(self.manifest), expected)
        self.assertEqual(self.manifest.read_bytes(), bounded)
        # An oversized but otherwise identical document must be rejected before
        # path resolution, binary reads or package output creation.
        self.manifest.write_bytes(bounded + b" ")
        with mock.patch.object(pc, "inside", side_effect=AssertionError("binary access")):
            with self.assertRaisesRegex(ValueError, "stage manifest too large"):
                pc.artifact_bytes(self.manifest)
        with self.assertRaisesRegex(ValueError, "stage manifest too large"):
            self.build()
        self.assertEqual(self.manifest.read_bytes(), bounded + b" ")
        self.assertEqual(list(self.out.iterdir()), [])

    def test_stage_manifest_actual_read_bound_and_read_error(self):
        # The real file is small; the opened stream simulates concurrent growth
        # or a read failure. The check must use the bytes actually returned.
        original = self.manifest.read_bytes()
        limit = 64 * 1024
        expanded = original + b" " * (limit + 1 - len(original))
        for returned in (expanded, OSError("synthetic manifest read error")):
            with self.subTest(read_error=isinstance(returned, OSError)):
                stream = mock.MagicMock()
                stream.__enter__.return_value = stream
                if isinstance(returned, OSError):
                    stream.read.side_effect = returned
                else:
                    stream.read.return_value = returned
                with mock.patch.object(Path, "open", return_value=stream) as opened, \
                     mock.patch.object(pc, "inside", side_effect=AssertionError("binary access")):
                    if isinstance(returned, OSError):
                        with self.assertRaisesRegex(OSError, "synthetic manifest read error"):
                            pc.artifact_bytes(self.manifest)
                    else:
                        with self.assertRaisesRegex(ValueError, "stage manifest too large"):
                            pc.artifact_bytes(self.manifest)
                    opened.assert_called_once_with("rb")
                    stream.read.assert_called_once_with(limit + 1)
                    stream.__exit__.assert_called_once()
        self.assertEqual(self.manifest.read_bytes(), original)
        self.assertEqual(list(self.out.iterdir()), [])

    def test_stage_manifest_bounded_read_preserves_strict_json(self):
        original = self.manifest.read_bytes()
        for malformed in (b'{"artifacts":[],"artifacts":[]}', b'{"artifacts":\xff}',
                          b'{"artifacts":[]} trailing', b'{"artifacts":[],"extra":0}'):
            with self.subTest(malformed=malformed):
                self.manifest.write_bytes(malformed)
                with mock.patch.object(pc, "inside", side_effect=AssertionError("binary access")):
                    with self.assertRaises(ValueError):
                        pc.artifact_bytes(self.manifest)
        self.manifest.write_bytes(original)

    def test_streamed_zip_matches_legacy_bytes_across_chunk_boundaries(self):
        # Construct a valid PE with its DOS offset and fixed PE header both
        # straddling small chunk boundaries, and a LICENSE with interior-only
        # CR/LF runs plus a mixed run at EOF. Independently write the exact
        # old canonical ZIP format and require byte-for-byte identical output.
        for i, record in enumerate(self.records):
            previous = synthetic_pe(record["path"])
            offset = 73 + i * 19
            moved = bytearray(previous[:64] + b"\0" * (offset - 64) + previous[64:])
            moved[60:64] = offset.to_bytes(4, "little")
            data = bytes(moved) + ("streamed " + record["path"]).encode("ascii") * 13
            (self.stage / record["file"]).write_bytes(data)
            record["sha256"] = hashlib.sha256(data).hexdigest()
        license_bytes = b"before" + b"\r\n\r" * 83 + b"after" + b"\n\r\n" * 59
        notices = b"H2\nfixture\r\nnotices\n" * 11
        (self.repo / "LICENSE").write_bytes(license_bytes)
        (self.repo / pc.H2_NOTICES).write_bytes(notices)
        self.write_manifest()
        expected = {}
        binaries = {r["path"]: (self.stage/r["file"]).read_bytes() for r in self.records}
        for name in sorted(self.paths):
            data = binaries[name] if name in binaries else (self.repo/name).read_bytes()
            if name == "LICENSE":
                data = data.rstrip(b"\r\n") + b"\n\n" + notices
            expected[name] = data
        reference = self.out2/"legacy-reference.zip"
        with zipfile.ZipFile(reference, "w", compression=zipfile.ZIP_DEFLATED,
                             compresslevel=9, allowZip64=True) as z:
            for name, data in expected.items():
                info = zipfile.ZipInfo(name, (1980,1,1,0,0,0))
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                info.compress_type = zipfile.ZIP_DEFLATED
                z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
        # Every production payload read (but not metadata or independent
        # archive verification) must have an explicit small chunk request.
        watched = {self.stage/r["file"] for r in self.records}
        watched.update(self.repo/n for n in self.paths if n not in pc.BINARIES and n != pc.VERSION_FILE)
        watched.add(self.repo/pc.H2_NOTICES)
        watched = {p.resolve() for p in watched}
        original_open = Path.open
        reads = []
        opens = []
        class GuardedSource:
            def __init__(self, path, stream):
                self.path, self.stream = path, stream
                opens.append(path)
            def __enter__(self):
                self.stream.__enter__()
                return self
            def __exit__(self, *exc):
                return self.stream.__exit__(*exc)
            def __getattr__(self, attr):
                return getattr(self.stream, attr)
            def read(self, n=-1):
                self_test.assertTrue(0 < n <= 17, (self.path.name, n))
                reads.append((self.path,n))
                return self.stream.read(n)
        self_test = self
        def open_guarded(path, *args, **kwargs):
            stream = original_open(path,*args,**kwargs)
            resolved = path.resolve()
            return GuardedSource(resolved,stream) if resolved in watched else stream
        apk,actual,bundle,bundle_path=self.bundle_fixture()
        bundle_path.write_text(json.dumps(bundle),encoding="utf-8")
        with mock.patch.object(pc,"PC_CHUNK_BYTES",17), \
                mock.patch.object(Path,"open",open_guarded), \
                mock.patch.object(pc,"artifact_bytes",side_effect=AssertionError("retained all binaries")), \
                mock.patch.object(pc,"read_pc_input",side_effect=AssertionError("retained whole member")):
            archive=self.build()
            # Every staged binary must be opened only once per package, even
            # though its digest and distant PE header are validated.
            for source in watched:
                self.assertEqual(opens.count(source),1)
            self.assertGreater(len(reads),100)
            self.assertEqual(pc.verify_existing_pc_archive(self.repo,self.manifest,archive,
                              pc.sha256_file(self.manifest),pc.sha256_file(archive))["payload_count"],len(expected))
            self.assertEqual(pc.verify_bundle(self.repo,bundle_path,lambda _:actual)["pc_x64_count"],len(pc.BINARIES))
        self.assertEqual(archive.read_bytes(),reference.read_bytes())
        with zipfile.ZipFile(archive) as z:
            self.assertEqual({name:z.read(name) for name in z.namelist()},expected)

    def test_bounded_chunk_growth_stops_before_emitting_overflow(self):
        # fstat is advisory only. Crossing the actual limit after a successful
        # chunk must not yield the overflow chunk to the ZIP or verifier sink.
        for returned, expected in (([b"abc",b"d",b""], b"abcd"),([b"abc",b"de"],None)):
            with self.subTest(returned=returned), mock.patch.object(pc,"PC_CHUNK_BYTES",3):
                stream=mock.Mock()
                stream.read.side_effect=returned
                emitted=[]
                with mock.patch.object(pc.os,"fstat",return_value=mock.Mock(st_size=1)):
                    if expected is None:
                        with self.assertRaisesRegex(ValueError,"expanded member"):
                            emitted.extend(pc.bounded_chunks(stream,4,"expanded member"))
                        self.assertEqual(emitted,[b"abc"])
                    else:
                        emitted.extend(pc.bounded_chunks(stream,4,"expanded member"))
                        self.assertEqual(b"".join(emitted),expected)
                self.assertEqual(stream.read.call_args_list,
                                 [mock.call(3),mock.call(2)]+([] if expected is None else [mock.call(1)]))

    def test_license_reread_changed_aborts_package(self):
        license = (self.repo/"LICENSE").resolve()
        license.write_bytes(b"first\r\nsecond\n")
        original_open = Path.open
        class ChangedOnSeek:
            def __init__(self, stream):
                self.stream = stream
                self.rewound = False
                self.changed = False
            def __enter__(self):
                self.stream.__enter__()
                return self
            def __exit__(self, *exc):
                return self.stream.__exit__(*exc)
            def __getattr__(self, attr):
                return getattr(self.stream, attr)
            def seek(self, offset, *rest):
                self.rewound = True
                return self.stream.seek(offset,*rest)
            def read(self, n):
                data = self.stream.read(n)
                if self.rewound and data and not self.changed:
                    self.changed = True
                    return bytes([data[0] ^ 1]) + data[1:]
                return data
        def open_changed(path,*args,**kwargs):
            stream=original_open(path,*args,**kwargs)
            return ChangedOnSeek(stream) if path.resolve() == license else stream
        with mock.patch.object(pc,"PC_CHUNK_BYTES",3),mock.patch.object(Path,"open",open_changed):
            with self.assertRaisesRegex(ValueError,"LICENSE changed"):
                self.build()
        self.assertEqual(list(self.out.iterdir()),[])
        self.assertEqual(license.read_bytes(),b"first\r\nsecond\n")

    def test_version_changed_after_preflight_never_publishes_or_verifies(self):
        baseline=self.build()
        original=self.repo/pc.VERSION_FILE
        previous=original.read_bytes()
        different=b"99.0.0" if previous!=b"99.0.0" else b"98.0.0"
        original_version_and_payload=pc.version_and_payload
        def changed_after_preflight(repo):
            snapshot=original_version_and_payload(repo)
            original.write_bytes(different)
            return snapshot
        archive_pin=pc.sha256_file(baseline)
        manifest_pin=pc.sha256_file(self.manifest)
        for action in (lambda:self.build(self.out2),
                       lambda:pc.verify_existing_pc_archive(self.repo,self.manifest,baseline,manifest_pin,archive_pin)):
            with mock.patch.object(pc,"version_and_payload",side_effect=changed_after_preflight):
                try:
                    with self.assertRaisesRegex(ValueError,"PC release version changed"):
                        action()
                    self.assertEqual(list(self.out2.iterdir()),[])
                    self.assertEqual(pc.sha256_file(baseline),archive_pin)
                    self.assertEqual(original.read_bytes(),different)
                finally:
                    original.write_bytes(previous)

    def test_streamed_package_peak_memory_not_aggregate_binary_bytes(self):
        # Real local files, but synthetic PE bytes only. Fourteen MiB aggregate
        # staging should not become an in-memory dict in any production mode.
        import tracemalloc
        size = 2*1024*1024 + 17
        for record in self.records:
            header = synthetic_pe(record["path"]) + record["path"].encode("ascii")
            with (self.stage/record["file"]).open("wb") as stream:
                stream.write(header)
                stream.write(bytes(size-len(header)))
            record["sha256"]=pc.sha256_file(self.stage/record["file"])
        self.write_manifest()
        _,actual,bundle,bundle_path=self.bundle_fixture()
        bundle_path.write_text(json.dumps(bundle),encoding="utf-8")
        def measure(action):
            tracemalloc.start()
            try:
                result=action()
                _,peak=tracemalloc.get_traced_memory()
            finally:
                tracemalloc.stop()
            self.assertLess(peak,8*1024*1024,peak)
            return result
        with mock.patch.object(pc,"PC_CHUNK_BYTES",65536):
            archive=measure(self.build)
            measure(lambda:pc.verify_existing_pc_archive(self.repo,self.manifest,archive,
                     pc.sha256_file(self.manifest),pc.sha256_file(archive)))
            measure(lambda:pc.verify_bundle(self.repo,bundle_path,lambda _:actual))

    def test_hash_missing_duplicate_or_unknown_binary_rejected(self):
        original = [dict(x) for x in self.records]
        for kind in ("hash", "missing", "duplicate", "unknown", "escape", "nonpe"):
            with self.subTest(kind=kind):
                self.records = [dict(x) for x in original]
                if kind == "hash":
                    self.records[0]["sha256"] = "0" * 64
                elif kind == "missing":
                    self.records.pop()
                elif kind == "duplicate":
                    self.records.append(dict(self.records[0]))
                elif kind == "unknown":
                    self.records[0]["path"] = "my_private_cfg.json"
                elif kind == "escape":
                    self.records[0]["file"] = "../outside.bin"
                else:
                    (self.stage / "nonpe.bin").write_bytes(b"not executable")
                    self.records[0].update(file="nonpe.bin", sha256=hashlib.sha256(b"not executable").hexdigest())
                self.write_manifest()
                with self.assertRaises((ValueError, FileNotFoundError)):
                    self.build()
                self.assertEqual(list(self.out.iterdir()), [])

    def test_stage_rejects_repeated_source_and_content_across_roles(self):
        # Two distinct EXE roles can each pass PE header sanity using the
        # same bytes. Reject source aliases and independent byte copies.
        first, second = [r for r in self.records if r["path"].endswith(".exe")][:2]
        original = dict(second)
        source = self.stage / first["file"]
        for kind in ("same_source", "case_alias", "byte_copy"):
            with self.subTest(kind=kind):
                second.update(original)
                if kind == "same_source":
                    second.update(file=first["file"], sha256=first["sha256"])
                elif kind == "case_alias":
                    alias = self.stage / first["file"].upper()
                    if not alias.exists():
                        alias.write_bytes((self.stage / original["file"]).read_bytes())
                    second.update(file=alias.name, sha256=pc.sha256_file(alias))
                else:
                    duplicate = self.stage / "duplicate.bin"
                    duplicate.write_bytes(source.read_bytes())
                    second.update(file=duplicate.name, sha256=first["sha256"].upper())
                self.write_manifest()
                error = "duplicate staged artifact " + ("SHA-256" if kind == "byte_copy" else "source")
                with self.assertRaisesRegex(ValueError, error):
                    pc.artifact_bytes(self.manifest)
                with self.assertRaisesRegex(ValueError, error):
                    self.build()
                _, _, bundle, path = self.bundle_fixture()
                path.write_text(json.dumps(bundle), encoding="utf-8")
                with self.assertRaisesRegex(ValueError, error):
                    pc.verify_bundle(self.repo, path, lambda _: self.fail("APK inspection must not run"))
                self.assertEqual(list(self.out.iterdir()), [])

    def test_stage_rejects_hardlinked_roles(self):
        first, second = [r for r in self.records if r["path"].endswith(".dll")][:2]
        source = self.stage / first["file"]
        linked = self.stage / "linked.bin"
        try:
            os.link(source, linked)
        except (OSError, NotImplementedError):
            self.skipTest("hardlink unavailable")
        self.assertTrue(source.samefile(linked))
        second.update(file=linked.name, sha256=first["sha256"])
        self.write_manifest()
        # When stable inode metadata is unavailable the content fence still
        # rejects a duplicate digest rather than treating it as another role.
        error = "source" if source.stat().st_ino else "SHA-256"
        with self.assertRaisesRegex(ValueError, "duplicate staged artifact " + error):
            pc.artifact_bytes(self.manifest)

    def test_pe_header_sanity_accepts_complete_role_headers(self):
        # Stage aliases end in .bin, so role must follow the logical path.
        for record in self.records:
            with self.subTest(binary=record["path"]):
                binary = self.stage / record["file"]
                data = synthetic_pe(record["path"], directories=0) + record["path"].encode("ascii")
                binary.write_bytes(data)
                record["sha256"] = hashlib.sha256(data).hexdigest()
        self.write_manifest()
        self.assertEqual(pc.artifact_bytes(self.manifest),
                         {r["path"]: (self.stage / r["file"]).read_bytes() for r in self.records})

    def test_pe_header_sanity_rejects_rehashed_malformed_headers(self):
        def changed(data, offset, width, value):
            return data[:offset] + value.to_bytes(width, "little") + data[offset+width:]

        # Exercise both roles and require the structural error, not SHA mismatch.
        for suffix in (".dll", ".exe"):
            record = next(r for r in self.records if r["path"].endswith(suffix))
            binary = self.stage / record["file"]
            original = binary.read_bytes()
            old_hash = record["sha256"]
            valid = synthetic_pe(record["path"])
            flags = int.from_bytes(valid[86:88], "little")
            malformed = {
                "short_dos": valid[:63],
                "bad_mz": b"NZ" + valid[2:],
                "offset_before_dos_end": changed(valid, 60, 4, 63),
                "offset_beyond_file": changed(valid, 60, 4, 0xffffffff),
                "short_signature": valid[:67],
                "old_minimal_pe": valid[:70],
                "short_coff": valid[:87],
                "bad_signature": changed(valid, 64, 4, 0),
                "wrong_machine": changed(valid, 68, 2, 0x14c),
                "zero_sections": changed(valid, 70, 2, 0),
                "oversized_sections": changed(valid, 70, 2, 0xffff),
                "not_executable": changed(valid, 86, 2, flags & ~2),
                "wrong_dll_role": changed(valid, 86, 2, flags ^ 0x2000),
                "pe32_magic": changed(valid, 88, 2, 0x10b),
                "wrong_magic": changed(valid, 88, 2, 0),
                "short_optional_declared": changed(valid, 84, 2, 111),
                "oversized_optional_declared": changed(valid, 84, 2, 0xffff),
                "truncated_optional": valid[:327],
                "too_many_directories": changed(valid, 196, 4, 17),
                "huge_directory_count": changed(valid, 196, 4, 0xffffffff),
                "partial_section_header": valid[:-1],
            }
            try:
                for kind, data in malformed.items():
                    with self.subTest(role=suffix, kind=kind):
                        binary.write_bytes(data)
                        record["sha256"] = hashlib.sha256(data).hexdigest()
                        self.write_manifest()
                        with self.assertRaisesRegex(ValueError, "staged binary is not a Windows x64 PE"):
                            pc.artifact_bytes(self.manifest)
                        self.assertEqual(list(self.out.iterdir()), [])
            finally:
                binary.write_bytes(original)
                record["sha256"] = old_hash
                self.write_manifest()

    def test_tag_and_android_version_guard(self):
        with self.assertRaises(ValueError):
            self.build(tag="v999.0.0")
        p = self.repo / "app_src/AndroidManifest.xml"
        p.write_text(p.read_text().replace(self.version, "99.0.0"), encoding="utf-8")
        with self.assertRaises(ValueError):
            self.build()

    def test_version_file_canonical_bytes(self):
        p = self.repo / pc.VERSION_FILE
        version = self.version.encode("ascii")
        for invalid in (version+b"\n", version+b"\r\n", b" "+version,
                        version+b" ", b"\xef\xbb\xbf"+version):
            with self.subTest(invalid=invalid):
                p.write_bytes(invalid)
                with self.assertRaises(ValueError):
                    self.build()
                self.assertEqual(list(self.out.iterdir()), [])

    def test_version_tag_canonical_segments_and_bounds(self):
        version_file = self.repo / pc.VERSION_FILE
        manifest_file = self.repo / "app_src/AndroidManifest.xml"

        def set_version(version):
            version_file.write_bytes(version.encode("ascii"))
            manifest_file.write_text(
                f'<manifest xmlns:android="http://schemas.android.com/apk/res/android" android:versionName="{version}"/>',
                encoding="utf-8")

        # Match the manifest for every invalid version, so only the canonical
        # version contract (not the independent manifest guard) can reject it.
        for invalid in ("02.2.0", "2.02.0", "2.2.00", "00.0.0", "2147483648.0.0",
                        "0.2147483648.0", "0.0.2147483648",
                        "2147483647.2147483647.2147483647"):
            with self.subTest(invalid=invalid):
                set_version(invalid)
                with self.assertRaisesRegex(ValueError, "invalid canonical release version"):
                    self.build(tag="v" + invalid)
                self.assertEqual(list(self.out.iterdir()), [])

        for accepted in ("0.0.0", "2.0.0", "2147483647.0.0", "123456789.2147483647.2147483647"):
            with self.subTest(accepted=accepted):
                set_version(accepted)
                zpath = self.build(tag="v" + accepted)
                self.assertLessEqual(len("v" + accepted), 32)
                with zipfile.ZipFile(zpath) as z:
                    self.assertEqual(z.read(pc.VERSION_FILE), accepted.encode("ascii"))

    def test_existing_output_never_overwritten_and_checkout_rejected(self):
        a = self.build()
        original = a.read_bytes()
        with self.assertRaises(FileExistsError):
            self.build()
        self.assertEqual(a.read_bytes(), original)
        with self.assertRaises(ValueError):
            self.build(self.repo)

    def test_bad_payload_names_rejected(self):
        p = self.repo / pc.PAYLOAD_FILE
        original = p.read_text()
        for extra in ("../escape", "/absolute", "foo:bar", "vrfusion_ui_cfg.json", "VRFUSION_UI.EXE"):
            with self.subTest(extra=extra):
                p.write_text(original + extra + "\n", encoding="ascii")
                with self.assertRaises(ValueError):
                    self.build()

    def test_every_existing_updater_path_is_required_before_staging(self):
        # A ZIP with just the seven EXEs/DLLs, LICENSE and version is not a
        # portable install. A missing alias also breaks deployed exact-name
        # update validation even if a fresh installation could work without it.
        self.assertEqual(len(self.paths), 46)
        p = self.repo / pc.PAYLOAD_FILE
        with mock.patch.object(pc, "ArtifactReader", side_effect=AssertionError("invalid list reached staging")):
            for omitted in self.paths:
                with self.subTest(omitted=omitted):
                    p.write_bytes(("\n".join(path for path in self.paths if path != omitted)+"\n").encode("ascii"))
                    with self.assertRaisesRegex(ValueError, "incomplete PC payload"):
                        self.build()
                    self.assertEqual(list(self.out.iterdir()), [])

    def test_plausible_extra_resource_requires_updater_migration(self):
        p = self.repo / pc.PAYLOAD_FILE
        for extra in ("driver_vrfusion/resources/input/fixture_extra.json",
                      "driver_vrfusion/resources/icons/fixture_extra.png",
                      "driver_vrfusion/resources/fixture_extra.vrresources"):
            with self.subTest(extra=extra):
                # The old packager's wildcard accepted these complete inputs,
                # but an already-deployed updater rejects the unknown ZIP path.
                (self.repo / extra).write_bytes(b"synthetic extra")
                p.write_bytes(("\n".join(self.paths+[extra])+"\n").encode("ascii"))
                with self.assertRaisesRegex(ValueError, "coordinate updater path migration"):
                    self.build()
                self.assertEqual(list(self.out.iterdir()), [])

    def test_payload_line_endings_match_updater_without_archive_byte_change(self):
        p = self.repo / pc.PAYLOAD_FILE
        lf = "\n".join(self.paths).encode("ascii")
        p.write_bytes(lf + b"\n")
        a = self.build()
        p.write_bytes(lf.replace(b"\n", b"\r\n") + b"\r\n")
        b = self.build(self.out2)
        self.assertEqual(a.read_bytes(), b.read_bytes())
        # Both mixed proper separators and an absent final newline remain
        # compatible, since the updater splits on optional CR followed by LF.
        p.write_bytes(lf.replace(b"\n", b"\r\n", 1))
        self.assertEqual(pc.version_and_payload(self.repo), (self.version, self.paths))
        p.write_bytes(lf)
        self.assertEqual(pc.version_and_payload(self.repo), (self.version, self.paths))

    def test_payload_rejects_non_updater_delimiters_and_blank_paths(self):
        p = self.repo / pc.PAYLOAD_FILE
        lf = "\n".join(self.paths).encode("ascii")
        for separator in (b"\r", b"\v", b"\f", b"\x1c", b"\x1d", b"\x1e", b"\r\r\n",
                          b"\x00", b"\x85", b"\xc2\x85", b"\xe2\x80\xa8", b"\n\n"):
            with self.subTest(separator=separator):
                p.write_bytes(lf.replace(b"\n", separator, 1) + b"\n")
                with self.assertRaises(ValueError):
                    self.build()
                self.assertEqual(list(self.out.iterdir()), [])
        for raw in (b"\n"+lf, lf+b"\n\n", b"\xef\xbb\xbf"+lf):
            with self.subTest(variant=raw[:12]):
                p.write_bytes(raw)
                with self.assertRaises(ValueError):
                    self.build()
                self.assertEqual(list(self.out.iterdir()), [])

    def test_payload_list_read_budget_is_inclusive(self):
        p = self.repo / pc.PAYLOAD_FILE
        raw = "\n".join(self.paths).encode("ascii")
        p.write_bytes(raw)
        with mock.patch.object(pc, "MAX_PC_PAYLOAD_LIST_BYTES", len(raw)):
            self.assertEqual(pc.version_and_payload(self.repo), (self.version, self.paths))
            # A terminal LF is valid syntax but would exceed the read budget.
            p.write_bytes(raw+b"\n")
            with self.assertRaisesRegex(ValueError, "PC payload list too large"):
                self.build()
        p.write_bytes(b"x"*(pc.MAX_PC_PAYLOAD_LIST_BYTES+1))
        with self.assertRaisesRegex(ValueError, "PC payload list too large"):
            self.build()
        self.assertEqual(list(self.out.iterdir()), [])

    def test_verify_only_modes_reject_same_incomplete_path_set(self):
        archive = self.build()
        original = archive.read_bytes()
        manifest_hash = pc.sha256_file(self.manifest)
        archive_hash = hashlib.sha256(original).hexdigest()
        _, _, bundle, bundle_path = self.bundle_fixture()
        bundle_path.write_text(json.dumps(bundle), encoding="utf-8")
        p = self.repo / pc.PAYLOAD_FILE
        names = [name for name in self.paths if name != "Start_VR_Session.ps1"]
        p.write_bytes(("\n".join(names)+"\n").encode("ascii"))
        with self.assertRaisesRegex(ValueError, "incomplete PC payload"):
            pc.verify_existing_pc_archive(self.repo, self.manifest, archive, manifest_hash, archive_hash)
        inspect = mock.Mock(side_effect=AssertionError("invalid list reached APK inspection"))
        with self.assertRaisesRegex(ValueError, "incomplete PC payload"):
            pc.verify_bundle(self.repo, bundle_path, inspect)
        inspect.assert_not_called()
        self.assertEqual(archive.read_bytes(), original)
        self.assertEqual(list(self.out2.iterdir()), [])

    def test_linked_source_refused(self):
        file = self.repo / "README.md"
        file.unlink()
        target = self.stage / "outside.txt"
        target.write_text("fixture", encoding="ascii")
        try:
            file.symlink_to(target)
        except (OSError, NotImplementedError):
            self.skipTest("symlink creation not permitted")
        with self.assertRaises(ValueError):
            self.build()


class ReleaseContracts(unittest.TestCase):
    def test_real_payload_and_android_version(self):
        version, paths = pc.version_and_payload(ROOT)
        self.assertRegex(version, r"^[0-9]+\.[0-9]+\.[0-9]+$")
        self.assertEqual(len(paths), 46)
        self.assertEqual(set(paths), pc.COMPATIBLE_PC_PAYLOAD)
        self.assertIn("tools/hdr10plus/stream.py", paths)  # portable HDR10+ fallback
        for p in set(paths) - pc.BINARIES:
            self.assertTrue(pc.inside(ROOT, p).is_file())
        xml = ET.parse(ROOT / "app_src/AndroidManifest.xml").getroot()
        self.assertGreater(int(xml.get(pc.ANDROID + "versionCode")), 0)

    def test_bundle_apk_limit_matches_deployed_android_update_contract(self):
        source=(ROOT/"app_src/com/vrfusion/tracker/UpdateChecker.java").read_text(encoding="utf-8")
        match=re.search(r"public\s+static\s+final\s+long\s+MAX_APK_BYTES\s*=\s*(\d+)L\s*\*\s*(\d+)L\s*\*\s*(\d+)L\s*;",source)
        self.assertIsNotNone(match,"coordinate verifier and Android byte-budget migration")
        factors=list(map(int,match.groups()))
        self.assertEqual(pc.MAX_APK_BYTES,factors[0]*factors[1]*factors[2])
        self.assertEqual(pc.MAX_APK_BYTES,100*1024*1024)
        self.assertRegex(source,r"info\.apkSize\s*>\s*0\s*&&\s*info\.apkSize\s*<=\s*MAX_APK_BYTES")
        self.assertEqual(pc.MAX_STAGE_MANIFEST_BYTES,64*1024)

    def test_strings_locale_parity(self):
        def names(file):
            result = [(e.tag, e.get("name")) for e in ET.parse(file).getroot() if e.get("name")]
            self.assertEqual(len(result), len(set(result)), file)
            return set(result)
        en = names(ROOT / "app_src/res/values/strings.xml")
        ru = names(ROOT / "app_src/res/values-ru/strings.xml")
        self.assertEqual(en, ru)

    def test_all_pure_java_tests_registered_in_ci(self):
        actual = {p.stem for p in (ROOT / "tests/android").glob("*Test.java")}
        workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        registered = re.findall(r'java -cp "\$classes" com\.vrfusion\.tracker\.(\w+Test)', workflow)
        self.assertEqual(len(registered), len(set(registered)))
        self.assertEqual(set(registered), actual)


if __name__ == "__main__":
    unittest.main()
