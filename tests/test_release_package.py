import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile
import re

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("package_pc", ROOT / "tools/release/package_pc.py")
pc = importlib.util.module_from_spec(spec)
assert spec.loader
spec.loader.exec_module(pc)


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
            header = bytearray(70)
            header[:2] = b"MZ"
            header[60:64] = (64).to_bytes(4, "little")
            header[64:70] = b"PE\0\0\x64\x86"
            data = bytes(header) + ("synthetic " + p).encode("ascii")
            (self.stage / name).write_bytes(data)
            self.records.append({"path": p, "file": name, "sha256": hashlib.sha256(data).hexdigest()})
        self.manifest = self.stage / "artifacts.json"
        self.write_manifest()

    def write_manifest(self):
        self.manifest.write_text(json.dumps({"artifacts": self.records}), encoding="utf-8")

    def build(self, output=None, tag=None):
        return pc.package(self.repo, self.manifest, output or self.out, tag or ("v" + self.version))

    def test_exact_reproducible_payload_excludes_private_files(self):
        (self.repo / "vrfusion_ui_cfg.json").write_text("private fixture", encoding="utf-8")
        (self.repo / "token.txt").write_text("synthetic secret", encoding="utf-8")
        a = self.build()
        b = self.build(self.out2)
        self.assertEqual(a.read_bytes(), b.read_bytes())
        with zipfile.ZipFile(a) as z:
            self.assertEqual(z.namelist(), self.paths)
            self.assertIsNone(z.testzip())
            self.assertNotIn("vrfusion_ui_cfg.json", z.namelist())
            self.assertNotIn("token.txt", z.namelist())
            for p in pc.BINARIES:
                entry = next(x for x in self.records if x["path"] == p)
                self.assertEqual(hashlib.sha256(z.read(p)).hexdigest(), entry["sha256"])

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
        self.assertIn("tools/hdr10plus/stream.py", paths)  # portable HDR10+ fallback
        for p in set(paths) - pc.BINARIES:
            self.assertTrue(pc.inside(ROOT, p).is_file())
        xml = ET.parse(ROOT / "app_src/AndroidManifest.xml").getroot()
        self.assertGreater(int(xml.get(pc.ANDROID + "versionCode")), 0)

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
