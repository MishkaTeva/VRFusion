"""Exercise the release CLI boundary without an Android SDK or real artifacts."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


CLI = Path(__file__).resolve().parents[1] / "tools/release/package_pc.py"


class BundleCli(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory(prefix="bundle cli ")
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.bundle = self.root / "candidate bundle.json"
        self.bundle.write_bytes(b"{}")

    def snapshot(self):
        return {p.relative_to(self.root): p.read_bytes() if p.is_file() else None
                for p in self.root.rglob("*")}

    def reject(self, args, expected_error=None):
        original = self.snapshot()
        result = subprocess.run(
            [sys.executable, "-B", str(CLI), *args],
            cwd=self.root, capture_output=True, timeout=30,
        )
        if expected_error is None:
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn(b"usage:", result.stderr)
        else:
            self.assertEqual(result.returncode, 1)
            self.assertEqual(result.stderr.splitlines(), [expected_error])
        self.assertEqual(result.stdout, b"")
        self.assertEqual(self.snapshot(), original)

    def test_non_utf8_bundle_rejected_without_echoing_input(self):
        self.bundle.write_bytes(b'{"private-fixture":"\xff"}')
        self.reject(["--verify-bundle", str(self.bundle), "--sdk-root", "sdk"],
                    expected_error=b"bundle verification rejected")

    def test_valid_manifest_with_empty_sdk(self):
        # Share the staging fixture, including the complete synthetic x64 list.
        if __package__:
            from .test_release_package import ReleasePackage
        else:
            from test_release_package import ReleasePackage
        fixture = ReleasePackage()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        _, _, bundle, path = fixture.bundle_fixture()
        path.write_text(json.dumps(bundle), encoding="utf-8")
        self.root = fixture.stage
        (self.root / "sdk").mkdir()
        self.reject(["--verify-bundle", str(path), "--sdk-root", "sdk"],
                    expected_error=b"APK verifier unavailable")

    def test_verify_requires_sdk_and_excludes_package_options(self):
        verify = ["--verify-bundle", str(self.bundle)]
        self.reject(verify)
        for flag, value in (("--stage-manifest", "pc.json"),
                            ("--output-dir", "release"), ("--tag", "v2.2.0")):
            with self.subTest(flag=flag):
                self.reject(verify + ["--sdk-root", "sdk", flag, value])

    def test_package_rejects_verifier_sdk(self):
        self.reject(["--stage-manifest", "pc.json", "--output-dir", "release",
                     "--tag", "v2.2.0", "--sdk-root", "sdk"])

    def test_signer_pin_verify_only_strict_hex_and_single_occurrence(self):
        pin="ab"*32
        flag="--expected-apk-signer-sha256"
        verify=["--verify-bundle",str(self.bundle),"--sdk-root","sdk"]
        self.reject(["--stage-manifest","pc.json","--output-dir","release","--tag","v2.2.0",flag,pin])
        for value in ("",pin[:-1],pin+"0","g"*64," "+pin,pin+"\n"):
            with self.subTest(value=value): self.reject(verify+[flag,value])
        self.reject(verify+[flag,pin,flag,pin])
        # A valid pin does not bypass the ordinary bundle schema gate.
        self.reject(verify+[flag,pin.upper()],expected_error=b"invalid bundle schema/tag")

    def test_invalid_bundle_emits_no_success_output_or_files(self):
        self.reject(["--verify-bundle", str(self.bundle), "--sdk-root", "sdk"],
                    expected_error=b"invalid bundle schema/tag")

    def test_malformed_json_is_rejected_without_echoing_input(self):
        self.bundle.write_bytes(b'{"private-fixture":')
        self.reject(["--verify-bundle", str(self.bundle), "--sdk-root", "sdk"],
                    expected_error=b"bundle verification rejected")

    def test_missing_bundle_has_no_traceback_or_path(self):
        missing = self.root / "missing fixture.json"
        self.reject(["--verify-bundle", str(missing), "--sdk-root", "sdk"],
                    expected_error=b"bundle input unavailable")


if __name__ == "__main__":
    unittest.main()
