"""Build the portable PC update payload from an explicit, hashed staging manifest.

No checkout files are updated. APK is a separate release asset; existing ADB,
FFmpeg and SteamVR prerequisites are intentionally not redistributed here.
Manifest: {"artifacts":[{"path":"vrfusion_ui.exe","file":"ui/vrfusion_ui.exe",
"sha256":"..."} ...]}; file paths are relative to the manifest directory.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile

REPO = Path(__file__).resolve().parents[2]
VERSION_FILE = "tools/release/version.txt"
PAYLOAD_FILE = "tools/release/pc_payload.txt"
H2_NOTICES = "tools/native_nvenc/H2_THIRD_PARTY_LICENSES.txt"
BINARIES = {
    "vrfusion_ui.exe", "vrfusion_overlay.exe",
    "driver_vrfusion/bin/win64/driver_vrfusion.dll",
    "tools/native_nvenc/vrfusion_gpu_consumer.exe",
    "tools/native_nvenc/vrfusion_dovi_live.dll",
    "tools/pc_audio/vrfusion_audio_bridge.exe",
    "tools/render_cap/vrfusion_render_cap_watchdog.exe",
}
ROOT_FILES = {
    "LICENSE", "README.md", "Start_VR_Session.bat", "Start_VR_Session.ps1",
    "Stop_VR_Session.bat", "Session_Power_Fence.cs", "SteamVR_Render_Cap.ps1",
    "SteamVR_Render_Cap_Watchdog.ps1", "SteamVR_Render_Settings.cs",
    "Video_Frame_Marker.cs", "VRFusion_Control_Center.bat",
    "VRFusion_Control_Center.py", VERSION_FILE, "driver_vrfusion/driver.vrdrivermanifest",
    "tools/hdr10plus/stream.py",
}
ANDROID = "{http://schemas.android.com/apk/res/android}"
REPARSE = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)
# Keep these inclusive byte budgets in sync with the Rust downloader and
# embedded PowerShell installer in vrfusion_ui/src/update_check.rs.
MAX_PC_ARCHIVE_BYTES = 200 * 1024 * 1024
MAX_PC_MEMBER_BYTES = 200 * 1024 * 1024
MAX_PC_EXPANDED_BYTES = 400 * 1024 * 1024


def bounded_read(stream, limit: int, error: str) -> bytes:
    # The actual read is bounded even when a file grows after its size check.
    data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError(error)
    return data


def read_pc_input(path: Path) -> bytes:
    with path.open("rb") as stream:
        if os.fstat(stream.fileno()).st_size > MAX_PC_MEMBER_BYTES:
            raise ValueError("PC expanded member exceeds updater limit")
        return bounded_read(stream, MAX_PC_MEMBER_BYTES, "PC expanded member exceeds updater limit")


def add_pc_member(total: int, size: int) -> int:
    if not 0 <= size <= MAX_PC_MEMBER_BYTES:
        raise ValueError("PC expanded member exceeds updater limit")
    if total + size > MAX_PC_EXPANDED_BYTES:
        raise ValueError("PC expanded payload exceeds updater limit")
    return total + size


def relative_name(name: str) -> str:
    if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9._/-]+", name):
        raise ValueError("noncanonical release path")
    parts = name.split("/")
    if any(p in ("", ".", "..") or p.endswith(".") for p in parts):
        raise ValueError("unsafe release path")
    if PurePosixPath(name).is_absolute():
        raise ValueError("absolute release path")
    return name


def inside(root: Path, relative: str) -> Path:
    """Reject symlinks/reparse points in every child, not just the leaf."""
    root = root.resolve(strict=True)
    path = root
    for part in relative_name(relative).split("/"):
        path = path / part
        s = path.lstat()
        if path.is_symlink() or getattr(s, "st_file_attributes", 0) & REPARSE:
            raise ValueError("linked release input")
    if not path.is_file() or not path.resolve(strict=True).is_relative_to(root):
        raise ValueError("non-file/outside release input")
    return path


def version_and_payload(repo: Path) -> tuple[str, list[str]]:
    # The updater and compiled UI require the exact canonical ASCII bytes.
    # Never accept whitespace here and then copy a version they reject.
    version = inside(repo, VERSION_FILE).read_bytes().decode("ascii")
    if (len(version) > 31 or not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version)
            or any(int(part) > 2147483647 for part in version.split("."))):
        raise ValueError("invalid canonical release version")
    manifest = ET.parse(inside(repo, "app_src/AndroidManifest.xml")).getroot()
    if manifest.get(ANDROID + "versionName") != version:
        raise ValueError("Android manifest and PC release version differ")
    paths = [relative_name(line) for line in
             inside(repo, PAYLOAD_FILE).read_text(encoding="ascii").splitlines()]
    if len(set(p.casefold() for p in paths)) != len(paths):
        raise ValueError("duplicate payload path")
    if not BINARIES | {VERSION_FILE, "LICENSE"} <= set(paths):
        raise ValueError("incomplete PC payload")
    for p in paths:
        low = p.lower()
        if ("_cfg.json" in low or "token" in low or "secret" in low or low.endswith((".apk", ".keystore", ".log", "_win.json"))
                or any(part in (".git", "target", "build", "platform-tools", "sdk")
                       for part in low.split("/"))):
            raise ValueError("forbidden release payload path")
        if p not in BINARIES | ROOT_FILES and not (p.startswith("driver_vrfusion/resources/") and p.endswith((".png", ".json", ".vrresources"))):
            raise ValueError("unexpected portable payload path")
    # Keep the existing updater's exact payload names compatible. The notice
    # source is mandatory, but its bytes travel in the already allowed LICENSE.
    inside(repo, H2_NOTICES)
    return version, sorted(paths)


def portable_bytes(repo: Path, name: str, binaries: dict[str, bytes]) -> bytes:
    if name in BINARIES:
        return binaries[name]
    data = read_pc_input(inside(repo, name))
    if name == "LICENSE":
        notices = read_pc_input(inside(repo, H2_NOTICES))
        if not notices:
            raise ValueError("empty H2 third-party notices")
        data = data.rstrip(b"\r\n")
        add_pc_member(0, len(data) + 2 + len(notices))
        return data + b"\n\n" + notices
    return data


def portable_payload(repo: Path, names: list[str], binaries: dict[str, bytes]):
    total = 0
    for name in names:
        data = portable_bytes(repo, name, binaries)
        total = add_pc_member(total, len(data))
        yield name, data


def unique_pairs(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError("duplicate artifact manifest key")
        result[key] = value
    return result


def valid_x64_pe_headers(data: bytes, name: str) -> bool:
    """Bounded header sanity for the logical payload role, not a loader/signature check."""
    if len(data) < 64 or data[:2] != b"MZ":
        return False
    offset = int.from_bytes(data[60:64], "little")
    if (offset < 64 or offset + 24 > len(data)
            or data[offset:offset+4] != b"PE\0\0"):
        return False
    coff = offset + 4
    machine = int.from_bytes(data[coff:coff+2], "little")
    sections = int.from_bytes(data[coff+2:coff+4], "little")
    optional_size = int.from_bytes(data[coff+16:coff+18], "little")
    characteristics = int.from_bytes(data[coff+18:coff+20], "little")
    if (machine != 0x8664 or sections == 0 or not characteristics & 0x0002
            or bool(characteristics & 0x2000) != name.endswith(".dll")):
        return False
    optional = coff + 20
    # PE32+ fixed optional header is 112 bytes; each data-directory entry
    # is 8 bytes and each section header is 40 bytes. Bounds do not validate
    # section contents, imports, signatures or whether Windows can load it.
    if (optional_size < 112 or optional + optional_size + sections * 40 > len(data)
            or int.from_bytes(data[optional:optional+2], "little") != 0x20b):
        return False
    directories = int.from_bytes(data[optional+108:optional+112], "little")
    return directories <= (optional_size - 112) // 8


def artifact_bytes(manifest_path: Path) -> dict[str, bytes]:
    manifest_path = manifest_path.resolve(strict=True)
    # Bound actual bytes, including BOM and whitespace, before parsing or
    # opening any staged binary. No stat-only size check or second manifest read.
    with manifest_path.open("rb") as stream:
        manifest_bytes = stream.read(64 * 1024 + 1)
    if len(manifest_bytes) > 64 * 1024:
        raise ValueError("stage manifest too large")
    raw = json.loads(manifest_bytes.decode("utf-8-sig"),
                     object_pairs_hook=unique_pairs)
    if not isinstance(raw, dict) or set(raw) != {"artifacts"} or not isinstance(raw["artifacts"], list):
        raise ValueError("invalid stage manifest")
    files: dict[str, bytes] = {}
    sources: set[str] = set()
    identities: set[tuple[int, int]] = set()
    digests: set[str] = set()
    total = 0
    for entry in raw["artifacts"]:
        if not isinstance(entry, dict) or set(entry) != {"path", "file", "sha256"}:
            raise ValueError("invalid artifact entry")
        name, file, digest = entry["path"], entry["file"], entry["sha256"]
        if not isinstance(name, str) or name not in BINARIES or name in files or not isinstance(digest, str) or not re.fullmatch(r"[0-9a-fA-F]{64}", digest):
            raise ValueError("unknown/duplicate/unhashed binary")
        source = inside(manifest_path.parent, file)
        # Portable roles are separate binaries, not aliases of one staged
        # file. The case-folded resolved path catches spelling aliases, and
        # the opened file's identity catches hardlinks where the filesystem
        # reports one. Neither is an atomic pathname/namespace guarantee.
        source_key = str(source.resolve(strict=True)).casefold()
        if source_key in sources:
            raise ValueError("duplicate staged artifact source")
        with source.open("rb") as stream:
            info = os.fstat(stream.fileno())
            identity = (info.st_dev, info.st_ino) if info.st_ino else None
            if identity is not None and identity in identities:
                raise ValueError("duplicate staged artifact source")
            # Reject oversized staging files early and bound the read against
            # both the individual member and aggregate expanded-byte budget.
            add_pc_member(total, info.st_size)
            remaining = MAX_PC_EXPANDED_BYTES - total
            limit = min(MAX_PC_MEMBER_BYTES, remaining)
            error = ("PC expanded member exceeds updater limit" if MAX_PC_MEMBER_BYTES <= remaining
                     else "PC expanded payload exceeds updater limit")
            data = bounded_read(stream, limit, error)
        total = add_pc_member(total, len(data))
        actual_digest = hashlib.sha256(data).hexdigest()
        if not data or actual_digest != digest.lower():
            raise ValueError("staged artifact SHA-256 mismatch")
        if not valid_x64_pe_headers(data, name):
            raise ValueError("staged binary is not a Windows x64 PE")
        if actual_digest in digests:
            raise ValueError("duplicate staged artifact SHA-256")
        sources.add(source_key)
        if identity is not None:
            identities.add(identity)
        digests.add(actual_digest)
        files[name] = data
    if set(files) != BINARIES:
        raise ValueError("missing staged PC binary")
    return files


def sha256_file(path: Path, *, pc_archive=False) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        if pc_archive and not 1 <= os.fstat(stream.fileno()).st_size <= MAX_PC_ARCHIVE_BYTES:
            raise ValueError("PC ZIP exceeds updater size limit")
        total = 0
        while True:
            length = min(1024 * 1024, MAX_PC_ARCHIVE_BYTES - total + 1) if pc_archive else 1024 * 1024
            chunk = stream.read(length)
            if not chunk:
                break
            total += len(chunk)
            if pc_archive and total > MAX_PC_ARCHIVE_BYTES:
                raise ValueError("PC ZIP exceeds updater size limit")
            digest.update(chunk)
        if pc_archive and total == 0:
            raise ValueError("PC ZIP exceeds updater size limit")
    return digest.hexdigest()


def checked_reference(root: Path, entry: dict, expected_suffix: str) -> Path:
    if (not isinstance(entry.get("file"), str)
            or not entry["file"].lower().endswith(expected_suffix)
            or not isinstance(entry.get("sha256"), str)
            or not re.fullmatch(r"[0-9a-fA-F]{64}", entry["sha256"])):
        raise ValueError("invalid bundle file/hash reference")
    file = inside(root, entry["file"])
    if sha256_file(file) != entry["sha256"].lower():
        raise ValueError("bundle artifact SHA-256 mismatch")
    return file


def apk_metadata(badging: str, apk: Path) -> dict:
    """Parse actual SDK badging and ZIP ABI entries; no installation or extraction."""
    package_lines = [line for line in badging.splitlines() if line.startswith("package:")]
    if len(package_lines) != 1:
        raise ValueError("missing/ambiguous APK package metadata")
    match = re.fullmatch(r"package: name='([A-Za-z0-9_.]+)' versionCode='([1-9][0-9]*)' versionName='([0-9.]+)'(?: .*)?",
                         package_lines[0])
    if not match:
        raise ValueError("invalid APK package metadata")
    name, code, version = match.groups()
    if len(code) > 10 or int(code) > 2147483647:
        raise ValueError("invalid APK versionCode")
    with zipfile.ZipFile(apk) as archive:
        names = archive.namelist()
        if len(set(names)) != len(names) or "AndroidManifest.xml" not in names or "classes.dex" not in names:
            raise ValueError("ambiguous/incomplete APK ZIP")
        for required in ("AndroidManifest.xml", "classes.dex"):
            if archive.getinfo(required).file_size == 0:
                raise ValueError("empty APK application payload")
            with archive.open(required) as payload:
                if not payload.read(1):
                    raise ValueError("empty APK application payload")
        abis = set()
        for name_in_zip in names:
            if not name_in_zip.startswith("lib/") or name_in_zip.endswith("/"):
                continue
            parts = name_in_zip.split("/")
            if len(parts) != 3 or not re.fullmatch(r"[A-Za-z0-9_-]+", parts[1]) or not parts[2].endswith(".so"):
                raise ValueError("unexpected APK native library path")
            abis.add(parts[1])
    return {"package": name, "version_name": version, "version_code": int(code), "native_abis": sorted(abis)}


class VerifierUnavailable(ValueError):
    """Required configured local verifier cannot run."""


class InvalidApk(ValueError):
    """An available verifier rejected the APK or its required payload."""


def java_launcher() -> str:
    # Prefer the normal trusted local PATH; support an explicitly configured
    # installed JDK when PATH is absent. Never take an executable from a bundle.
    java = shutil.which("java")
    if java:
        return java
    home = os.environ.get("JAVA_HOME")
    try:
        if home and Path(home).is_absolute():
            return str(inside(Path(home), "bin/java.exe" if os.name == "nt" else "bin/java"))
    except (OSError, ValueError):
        pass
    raise VerifierUnavailable("APK verifier unavailable")


def run_verifier(args):
    try:
        return subprocess.run(args,capture_output=True,timeout=30,check=False)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise VerifierUnavailable("APK verifier unavailable") from exc


def valid_signer_pin(value: str) -> bool:
    return isinstance(value, str) and re.fullmatch(r"[0-9a-fA-F]{64}", value) is not None


def require_signer_pin(stdout: bytes, expected: str) -> None:
    """Accept only the ordinary single application signer certificate report.

    apksigner --print-certs prints certificate (not public key) digests. Source
    stamp and SDK-targeted rotation reports are not application signer #1 evidence.
    No signing lineage or Android update compatibility is inferred here.
    """
    try:
        report = stdout.decode("utf-8", errors="strict")
    except UnicodeDecodeError:
        raise InvalidApk("APK signer certificate report invalid") from None
    digest = None
    signer_count_seen = False
    for raw in report.split("\n"):
        line = raw.removesuffix("\r")
        # Do not let alternate line separators hide an ambiguous second report.
        if any(ch in line for ch in "\r\x00\x0b\x0c\x85\u2028\u2029"):
            raise InvalidApk("APK signer certificate report invalid")
        candidate = line.lstrip().lower()
        if candidate.startswith("number of signers"):
            if signer_count_seen or line != "Number of signers: 1":
                raise InvalidApk("APK signer certificate report invalid")
            signer_count_seen = True
        elif candidate.startswith("signer"):
            match = re.fullmatch(r"Signer #1 certificate SHA-256 digest: ([0-9a-fA-F]{64})", line)
            if match:
                if digest is not None:
                    raise InvalidApk("APK signer certificate report invalid")
                digest = match[1].lower()
            elif not any(line.startswith("Signer #1 " + label) for label in (
                    "certificate DN: ", "certificate SHA-1 digest: ", "certificate MD5 digest: ",
                    "key algorithm: ", "key size (bits): ", "public key SHA-256 digest: ",
                    "public key SHA-1 digest: ", "public key MD5 digest: ")):
                # Reject other signer indexes, malformed fields, and rotation
                # descriptions rather than picking a plausible matching line.
                raise InvalidApk("APK signer certificate report invalid")
    if digest is None or digest != expected.lower():
        raise InvalidApk("APK signer certificate pin did not match")


def inspect_apk(apk: Path, sdk_root: Path, *, expected_signer_sha256: str | None = None) -> dict:
    """Use installed Android SDK34 tools to verify a public signature and read metadata.
    No signing key is accessed. No tool output (which may contain paths) is printed.
    A caller-supplied trusted pin additionally requires one matching certificate.
    """
    if expected_signer_sha256 is not None and not valid_signer_pin(expected_signer_sha256):
        raise ValueError("invalid APK signer SHA-256 pin")
    try:
        sdk_root = sdk_root.resolve(strict=True)
        suffix = ".exe" if os.name == "nt" else ""
        aapt = inside(sdk_root, "build-tools/34.0.0/aapt2" + suffix)
        signer = inside(sdk_root, "build-tools/34.0.0/lib/apksigner.jar")
        java = java_launcher()
    except (OSError, ValueError) as exc:
        raise VerifierUnavailable("APK verifier unavailable") from exc
    # Distinguish an unavailable/incompatible SDK or JRE from an APK rejection.
    if run_verifier([java,"-jar",str(signer),"version"]).returncode != 0:
        raise VerifierUnavailable("APK signature verifier unavailable")
    if run_verifier([str(aapt),"version"]).returncode != 0:
        raise VerifierUnavailable("APK metadata verifier unavailable")
    verify_args = [java,"-jar",str(signer),"verify"]
    if expected_signer_sha256 is not None:
        verify_args.append("--print-certs")
    verify = run_verifier([*verify_args,str(apk)])
    if verify.returncode != 0:
        raise InvalidApk("APK signature verification failed")
    if expected_signer_sha256 is not None:
        require_signer_pin(verify.stdout, expected_signer_sha256)
    badging = run_verifier([str(aapt),"dump","badging",str(apk)])
    if badging.returncode != 0:
        raise InvalidApk("APK SDK metadata read failed")
    try:
        return apk_metadata(badging.stdout.decode("utf-8", errors="strict"), apk)
    except (OSError, ValueError, UnicodeDecodeError, zipfile.BadZipFile) as exc:
        raise InvalidApk("APK metadata or payload invalid") from exc


def verify_bundle(repo: Path, bundle_manifest: Path, inspect) -> dict:
    """Verify-only cross-artifact manifest over the existing exact PC staging list.
    Expected metadata binds the actual APK to the source version contract. This
    proves declared file hashes/x64 PE and APK signature/identity, not that those
    binaries came from a particular commit, or that hardware features work.
    """
    version, _ = version_and_payload(repo)
    source = ET.parse(inside(repo, "app_src/AndroidManifest.xml")).getroot()
    source_code = source.get(ANDROID + "versionCode", "")
    if (not re.fullmatch(r"[1-9][0-9]{0,9}", source_code) or int(source_code) > 2147483647
            or source.get("package") != "com.vrfusion.tracker"):
        raise ValueError("invalid source APK identity")
    # Keep schema separate from the existing package PC manifest; package behavior unchanged.
    bundle_manifest = bundle_manifest.absolute()
    for component in (bundle_manifest, *bundle_manifest.parents):
        if component.is_symlink() or getattr(component.lstat(), "st_file_attributes", 0) & REPARSE:
            raise ValueError("linked bundle manifest")
    bundle_manifest = bundle_manifest.resolve(strict=True)
    def read_manifest_bytes() -> bytes:
        # Bound actual bytes read, not only the size observed before opening.
        for component in (bundle_manifest, *bundle_manifest.parents):
            if component.is_symlink() or getattr(component.lstat(), "st_file_attributes", 0) & REPARSE:
                raise ValueError("linked bundle manifest")
        if not bundle_manifest.is_file() or bundle_manifest.stat().st_size > 64 * 1024:
            raise ValueError("bundle manifest too large")
        with bundle_manifest.open("rb") as stream:
            contents = stream.read(64 * 1024 + 1)
        if len(contents) > 64 * 1024:
            raise ValueError("bundle manifest too large")
        return contents

    manifest_bytes = read_manifest_bytes()
    raw = json.loads(manifest_bytes.decode("utf-8-sig"), object_pairs_hook=unique_pairs)

    def require_unchanged_manifest() -> None:
        try:
            if read_manifest_bytes() == manifest_bytes:
                return
        except (OSError, ValueError):
            pass
        raise ValueError("bundle changed during verification")
    if (not isinstance(raw, dict) or set(raw) != {"schema", "tag", "pc_manifest", "apk"}
            or type(raw["schema"]) is not int or raw["schema"] != 1 or raw["tag"] != "v" + version):
        raise ValueError("invalid bundle schema/tag")
    pc, apk = raw["pc_manifest"], raw["apk"]
    if not isinstance(pc, dict) or set(pc) != {"file", "sha256"}:
        raise ValueError("invalid bundle PC manifest")
    if not isinstance(apk, dict) or set(apk) != {"file","sha256","package","version_name","version_code","native_abis"}:
        raise ValueError("invalid bundle APK manifest")
    expected = {key: apk[key] for key in ("package","version_name","version_code","native_abis")}
    abis = expected["native_abis"]
    if (expected["package"] != source.get("package") or expected["version_name"] != version
            or type(expected["version_code"]) is not int or expected["version_code"] != int(source_code)
            or not isinstance(abis, list) or any(not isinstance(abi, str) or not re.fullmatch(r"[A-Za-z0-9_-]+", abi) for abi in abis)
            or abis != sorted(set(abis))):
        raise ValueError("bundle APK metadata differs from expected source contract")
    pc_path = checked_reference(bundle_manifest.parent, pc, ".json")
    pc_count = len(artifact_bytes(pc_path))
    apk_path = checked_reference(bundle_manifest.parent, apk, ".apk")
    actual = inspect(apk_path)
    if actual != expected:
        raise ValueError("actual APK package/version/ABI does not match bundle")
    # SDK inspection may take time. Revalidate every staged PC binary,
    # not just the unchanged manifest that names it. This detects ordinary
    # local edits during verification, not adversarial ABA or later edits.
    # Do not follow a manifest already known to differ from the original.
    require_unchanged_manifest()
    if sha256_file(pc_path) != pc["sha256"].lower():
        raise ValueError("bundle changed during verification")
    artifact_bytes(pc_path)
    if sha256_file(pc_path) != pc["sha256"].lower() or sha256_file(apk_path) != apk["sha256"].lower():
        raise ValueError("bundle changed during verification")
    require_unchanged_manifest()
    return {"tag": raw["tag"], "pc_x64_count": pc_count, "apk": actual,
            "apk_sha256": apk["sha256"].lower(), "pc_manifest_sha256": pc["sha256"].lower(),
            "scope": "declared hashes, PE architecture and APK identity/signature only"}


def verify_archive_payload(archive: Path, expected: dict[str, tuple[int, str]], *, canonical=False) -> None:
    """Re-read every exact logical payload byte before publishing an archive.

    CRC and paths alone do not prove that the ZIP contains the selected input.
    Hash and size bind each entry to the bytes handed to ZipFile in this same
    package transaction; no source file is reopened or trusted after writing.
    """
    with archive.open("rb") as archive_stream:
        if not 1 <= os.fstat(archive_stream.fileno()).st_size <= MAX_PC_ARCHIVE_BYTES:
            raise ValueError("PC ZIP exceeds updater size limit")
        with zipfile.ZipFile(archive_stream, "r") as z:
            infos = z.infolist()
            if [info.filename for info in infos] != list(expected):
                raise ValueError("ZIP payload names/order mismatch")
            total = 0
            for info in infos:
                total = add_pc_member(total, info.file_size)
            for info in infos:
                if canonical and (info.is_dir() or info.create_system != 3
                                  or info.external_attr != 0o100644 << 16
                                  or info.compress_type != zipfile.ZIP_DEFLATED
                                  or info.flag_bits & 1):
                    raise ValueError("noncanonical ZIP member metadata")
                size, digest = expected[info.filename]
                if info.file_size != size:
                    raise ValueError("ZIP payload size mismatch")
                observed = 0
                actual = hashlib.sha256()
                with z.open(info, "r") as stream:
                    while chunk := stream.read(1024 * 1024):
                        observed += len(chunk)
                        if observed > size:
                            raise ValueError("ZIP payload size mismatch")
                        actual.update(chunk)
                if observed != size or actual.hexdigest() != digest:
                    raise ValueError("ZIP payload digest mismatch")


def verify_existing_pc_archive(repo: Path, stage_manifest: Path, archive: Path,
                               expected_manifest_sha256: str, expected_archive_sha256: str) -> dict:
    """Recheck an existing portable ZIP, without producing or extracting files.

    Caller-supplied SHA-256 pins bind the exact archive and staged manifest;
    contents must also match canonical source allowlist and validated x64 bytes.
    This is current local byte consistency, not build provenance or attestation.
    """
    if not valid_signer_pin(expected_manifest_sha256) or not valid_signer_pin(expected_archive_sha256):
        raise ValueError("invalid PC archive SHA-256 pin")

    def unlinked_file(path: Path, suffix: str) -> Path:
        path = path.absolute()
        for component in (path, *path.parents):
            if component.is_symlink() or getattr(component.lstat(), "st_file_attributes", 0) & REPARSE:
                raise ValueError("linked PC archive input")
        if not path.is_file() or path.suffix.lower() != suffix:
            raise ValueError("invalid PC archive input")
        return path.resolve(strict=True)

    def manifest_digest(path: Path) -> str:
        with path.open("rb") as stream:
            data = stream.read(64 * 1024 + 1)
        if len(data) > 64 * 1024:
            raise ValueError("stage manifest too large")
        return hashlib.sha256(data).hexdigest()

    def payload() -> tuple[str, dict[str, tuple[int, str]]]:
        version, names = version_and_payload(repo)
        binaries = artifact_bytes(stage_manifest)
        expected = {}
        for name, data in portable_payload(repo, names, binaries):
            expected[name] = (len(data), hashlib.sha256(data).hexdigest())
        return version, expected

    archive = unlinked_file(archive, ".zip")
    stage_manifest = unlinked_file(stage_manifest, ".json")
    expected_archive_sha256 = expected_archive_sha256.lower()
    expected_manifest_sha256 = expected_manifest_sha256.lower()

    def require_pins() -> None:
        if manifest_digest(unlinked_file(stage_manifest, ".json")) != expected_manifest_sha256:
            raise ValueError("PC stage manifest pin mismatch")
        if sha256_file(unlinked_file(archive, ".zip"), pc_archive=True) != expected_archive_sha256:
            raise ValueError("PC ZIP pin mismatch")

    require_pins()
    version, expected = payload()
    if archive.name != f"VRFusion_PC_Binaries_v{version}.zip":
        raise ValueError("PC ZIP name does not match canonical version")
    verify_archive_payload(archive, expected, canonical=True)
    # Detect ordinary edits during inspection; not an adversarial ABA proof.
    if payload() != (version, expected):
        raise ValueError("PC ZIP source inputs changed during verification")
    require_pins()
    return {"tag": "v" + version, "pc_x64_count": len(BINARIES), "payload_count": len(expected),
            "archive_sha256": expected_archive_sha256, "pc_manifest_sha256": expected_manifest_sha256,
            "scope": "declared pins and current exact ZIP payload only; not build provenance"}


def package(repo: Path, stage_manifest: Path, output_dir: Path, tag: str) -> Path:
    repo = repo.resolve(strict=True)
    version, paths = version_and_payload(repo)
    if tag != "v" + version:
        raise ValueError("release tag does not match canonical version")
    output_dir = output_dir.absolute()
    for component in (output_dir, *output_dir.parents):
        if component.is_symlink() or getattr(component.lstat(), "st_file_attributes", 0) & REPARSE:
            raise ValueError("linked staging output")
    output_dir = output_dir.resolve(strict=True)
    if not output_dir.is_dir() or output_dir.is_relative_to(repo):
        raise ValueError("output must be an existing staging directory outside checkout")
    dest = output_dir / f"VRFusion_PC_Binaries_{tag}.zip"
    if dest.exists():
        raise FileExistsError("release ZIP already exists")
    binaries = artifact_bytes(stage_manifest)
    fd, temporary = tempfile.mkstemp(prefix=".vrfusion-package-", suffix=".zip", dir=output_dir)
    os.close(fd)
    try:
        expected: dict[str, tuple[int, str]] = {}
        with zipfile.ZipFile(temporary, "w", compression=zipfile.ZIP_DEFLATED,
                             compresslevel=9, allowZip64=True) as z:
            for name, data in portable_payload(repo, paths, binaries):
                expected[name] = (len(data), hashlib.sha256(data).hexdigest())
                info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                info.compress_type = zipfile.ZIP_DEFLATED
                z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
        verify_archive_payload(Path(temporary), expected, canonical=True)
        # Same-directory link is atomic and refuses an already existing target.
        os.link(temporary, dest)
    finally:
        os.unlink(temporary)
    return dest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--stage-manifest", type=Path)
    mode.add_argument("--verify-bundle", type=Path,
                      help="read-only manifest: schema 1, tag, pc_manifest {file,sha256}, apk {file,sha256,package,version_name,version_code,native_abis}")
    mode.add_argument("--verify-pc-archive", type=Path, help="read-only verification of an existing portable PC ZIP")
    parser.add_argument("--archive-stage-manifest", type=Path)
    parser.add_argument("--expected-archive-sha256", action="append", metavar="HEX")
    parser.add_argument("--expected-stage-manifest-sha256", action="append", metavar="HEX")
    parser.add_argument("--output-dir", type=Path)
    parser.add_argument("--tag")
    parser.add_argument("--sdk-root", type=Path, help="installed Android SDK34 root for verify-only mode")
    parser.add_argument("--expected-apk-signer-sha256", action="append", metavar="HEX",
                        help="verify-only: require one APK signer matching a caller-trusted certificate SHA-256")
    args = parser.parse_args()
    archive_args=(args.archive_stage_manifest,args.expected_archive_sha256,args.expected_stage_manifest_sha256)
    if args.verify_pc_archive is not None:
        if (args.output_dir is not None or args.tag is not None or args.sdk_root is not None
                or args.expected_apk_signer_sha256 is not None or any(value is None for value in archive_args)
                or len(args.expected_archive_sha256)!=1 or len(args.expected_stage_manifest_sha256)!=1):
            parser.error("--verify-pc-archive requires --archive-stage-manifest and both SHA-256 pins once")
        try:
            result=verify_existing_pc_archive(REPO,args.archive_stage_manifest,args.verify_pc_archive,
                                               args.expected_stage_manifest_sha256[0],args.expected_archive_sha256[0])
        except (OSError,ValueError,ET.ParseError,zipfile.BadZipFile,RuntimeError,NotImplementedError):
            print("PC ZIP verification rejected",file=sys.stderr)
            raise SystemExit(1) from None
        print(json.dumps(result,ensure_ascii=True,sort_keys=True))
        return
    if any(value is not None for value in archive_args):
        parser.error("archive pins and stage manifest require --verify-pc-archive")
    pin = None
    if args.expected_apk_signer_sha256 is not None:
        if args.verify_bundle is None or len(args.expected_apk_signer_sha256) != 1:
            parser.error("--expected-apk-signer-sha256 requires --verify-bundle and may be given once")
        pin = args.expected_apk_signer_sha256[0]
        if not valid_signer_pin(pin):
            parser.error("APK signer SHA-256 pin must be 64 hexadecimal characters")
    if args.verify_bundle is not None:
        if args.output_dir is not None or args.tag is not None or args.sdk_root is None:
            parser.error("--verify-bundle requires --sdk-root and never takes --output-dir or --tag")
        try:
            result = verify_bundle(REPO,args.verify_bundle,lambda apk: inspect_apk(
                apk,args.sdk_root,expected_signer_sha256=pin))
        except VerifierUnavailable:
            print("APK verifier unavailable",file=sys.stderr)
            raise SystemExit(1) from None
        except InvalidApk:
            print("APK verification rejected",file=sys.stderr)
            raise SystemExit(1) from None
        except (OSError, ValueError, ET.ParseError, zipfile.BadZipFile) as exc:
            # Expected external bundle errors must not echo absolute private
            # paths or arbitrary exception text. Keep existing schema category.
            category = "invalid bundle schema/tag" if str(exc) == "invalid bundle schema/tag" else (
                "bundle input unavailable" if isinstance(exc,OSError) else "bundle verification rejected")
            print(category,file=sys.stderr)
            raise SystemExit(1) from None
        if pin is not None:
            result["apk_signer_pin_verified"] = True
        print(json.dumps(result,ensure_ascii=True,sort_keys=True))
        return
    if args.output_dir is None or args.tag is None or args.sdk_root is not None:
        parser.error("--stage-manifest requires --output-dir and --tag")
    output = package(REPO, args.stage_manifest, args.output_dir, args.tag)
    print(f"{output.name} SHA256={sha256_file(output, pc_archive=True).upper()}")


if __name__ == "__main__":
    main()
