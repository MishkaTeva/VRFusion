"""Build the portable PC update payload from an explicit, hashed staging manifest.

No checkout files are updated. APK is a separate release asset; existing ADB,
FFmpeg and SteamVR prerequisites are intentionally not redistributed here.
Manifest: {"artifacts":[{"path":"vrfusion_ui.exe","file":"ui/vrfusion_ui.exe",
"sha256":"..."} ...]}; file paths are relative to the manifest directory.
"""
from __future__ import annotations

import argparse
from contextlib import contextmanager, nullcontext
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
# The deployed updater embeds the exact payload path set, not just the
# executable set. These existing resource names (including icon aliases) are
# part of its portable release compatibility contract. An intentional path
# migration needs a coordinated updater change, not just a list edit.
RESOURCE_ROOT = "driver_vrfusion/resources/"
DRIVER_RESOURCES = {
    RESOURCE_ROOT + "driver.vrresources",
    *(RESOURCE_ROOT + "input/vrfusion_" + kind + "_profile.json"
      for kind in ("controller", "hmd", "tracker")),
}
ICON_STATES = {"error": "b4bfb144", "off": "6e6c89c9", "ready_alert": "b4bfb144",
               "ready": "b4bfb144", "standby": "b4bfb144"}
DRIVER_RESOURCES.update(
    RESOURCE_ROOT + f"icons/{kind}_status_{state}{suffix}.png"
    for kind in ("controller", "headset")
    for state, alias in ICON_STATES.items()
    for suffix in ("", "." + alias)
)
COMPATIBLE_PC_PAYLOAD = frozenset(BINARIES | ROOT_FILES | DRIVER_RESOURCES)
MAX_PC_PAYLOAD_LIST_BYTES = 16 * 1024
MAX_STAGE_MANIFEST_BYTES = 64 * 1024
# Exact installed Android UpdateChecker.MAX_APK_BYTES contract. A locally
# valid/signed APK outside this inclusive update budget is not deployable by
# the existing updater; reject it before running the SDK verification tools.
MAX_APK_BYTES = 100 * 1024 * 1024
ANDROID = "{http://schemas.android.com/apk/res/android}"
REPARSE = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)
# Keep these inclusive byte budgets in sync with the Rust downloader and
# embedded PowerShell installer in vrfusion_ui/src/update_check.rs.
MAX_PC_ARCHIVE_BYTES = 200 * 1024 * 1024
MAX_PC_MEMBER_BYTES = 200 * 1024 * 1024
MAX_PC_EXPANDED_BYTES = 400 * 1024 * 1024
PC_CHUNK_BYTES = 1024 * 1024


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
    with inside(repo, VERSION_FILE).open("rb") as stream:
        version_bytes = stream.read(32)
    if len(version_bytes) > 31:
        raise ValueError("invalid canonical release version")
    version = version_bytes.decode("ascii")
    if (not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", version)
            or any(int(part) > 2147483647 for part in version.split("."))):
        raise ValueError("invalid canonical release version")
    manifest = ET.parse(inside(repo, "app_src/AndroidManifest.xml")).getroot()
    if manifest.get(ANDROID + "versionName") != version:
        raise ValueError("Android manifest and PC release version differ")
    with inside(repo, PAYLOAD_FILE).open("rb") as stream:
        raw_paths = bounded_read(stream, MAX_PC_PAYLOAD_LIST_BYTES, "PC payload list too large")
    # Match the PowerShell updater's LF/CRLF split. Python universal newline
    # conversion / splitlines() additionally accept bare CR, VT, FF and other
    # separators which would become a different literal path in the updater.
    normalized = raw_paths.replace(b"\r\n", b"\n")
    if b"\r" in normalized:
        raise ValueError("PC payload list requires ASCII LF/CRLF lines")
    try:
        rows = normalized.decode("ascii").split("\n")
    except UnicodeDecodeError:
        raise ValueError("PC payload list requires ASCII LF/CRLF lines") from None
    if rows[-1] == "":
        rows.pop()  # a single optional terminal line ending
    paths = [relative_name(line) for line in rows]
    if len(set(p.casefold() for p in paths)) != len(paths):
        raise ValueError("duplicate payload path")
    names = set(paths)
    if COMPATIBLE_PC_PAYLOAD - names:
        raise ValueError("incomplete PC payload: restore all existing updater paths before packaging")
    if names - COMPATIBLE_PC_PAYLOAD:
        raise ValueError("unexpected portable payload path: coordinate updater path migration before packaging")
    for p in paths:
        low = p.lower()
        if ("_cfg.json" in low or "token" in low or "secret" in low or low.endswith((".apk", ".keystore", ".log", "_win.json"))
                or any(part in (".git", "target", "build", "platform-tools", "sdk")
                       for part in low.split("/"))):
            raise ValueError("forbidden release payload path")
    # Keep the existing updater's exact payload names compatible. The notice
    # source is mandatory, but its bytes travel in the already allowed LICENSE.
    inside(repo, H2_NOTICES)
    return version, sorted(paths)


def bounded_chunks(stream, limit: int, error: str):
    """Read at most the remaining budget plus one sentinel byte, in chunks."""
    if limit < 0 or os.fstat(stream.fileno()).st_size > limit:
        raise ValueError(error)
    observed = 0
    while True:
        chunk = stream.read(min(PC_CHUNK_BYTES, limit - observed + 1))
        if not chunk:
            return
        observed += len(chunk)
        if observed > limit:
            raise ValueError(error)
        yield chunk


def member_budget(total: int) -> tuple[int, str]:
    remaining = MAX_PC_EXPANDED_BYTES - total
    if MAX_PC_MEMBER_BYTES <= remaining:
        return MAX_PC_MEMBER_BYTES, "PC expanded member exceeds updater limit"
    return remaining, "PC expanded payload exceeds updater limit"


def stream_portable_member(repo: Path, name: str, artifacts, total: int, write) -> tuple[int, str]:
    """Hash exactly the chunks handed to the ZIP (or a no-op verifier sink)."""
    if name in BINARIES:
        return artifacts.stream_member(name, total, write)
    digest = hashlib.sha256()
    observed = 0

    def emit(chunk):
        nonlocal observed
        add_pc_member(total, observed + len(chunk))
        digest.update(chunk)
        write(chunk)
        observed += len(chunk)

    path = inside(repo, name)
    if name == "LICENSE":
        # Preserve the exact existing LICENSE merge, including arbitrary
        # interior CR/LF runs, without retaining an unbounded trailing run.
        # Both passes are on one descriptor. The second raw hash/size must
        # agree with the first before the temporary ZIP can be published.
        with path.open("rb") as stream:
            error = "PC expanded member exceeds updater limit"
            first = hashlib.sha256()
            raw_size = trimmed_size = 0
            for chunk in bounded_chunks(stream, MAX_PC_MEMBER_BYTES, error):
                first.update(chunk)
                stripped = len(chunk.rstrip(b"\r\n"))
                if stripped:
                    trimmed_size = raw_size + stripped
                raw_size += len(chunk)
            stream.seek(0)
            second = hashlib.sha256()
            second_size = 0
            for chunk in bounded_chunks(stream, MAX_PC_MEMBER_BYTES, error):
                second.update(chunk)
                if second_size < trimmed_size:
                    emit(chunk[:trimmed_size - second_size])
                second_size += len(chunk)
            if second_size != raw_size or second.digest() != first.digest():
                raise ValueError("LICENSE changed during streaming")
        emit(b"\n\n")
        notices_start = observed
        with inside(repo, H2_NOTICES).open("rb") as stream:
            # The notices also belong to the same expanded LICENSE member.
            add_pc_member(total, observed + os.fstat(stream.fileno()).st_size)
            member_remaining = MAX_PC_MEMBER_BYTES - observed
            expanded_remaining = MAX_PC_EXPANDED_BYTES - total - observed
            if member_remaining <= expanded_remaining:
                limit, error = member_remaining, "PC expanded member exceeds updater limit"
            else:
                limit, error = expanded_remaining, "PC expanded payload exceeds updater limit"
            for chunk in bounded_chunks(stream, limit, error):
                emit(chunk)
        if observed == notices_start:
            raise ValueError("empty H2 third-party notices")
    else:
        with path.open("rb") as stream:
            add_pc_member(total, os.fstat(stream.fileno()).st_size)
            limit, error = member_budget(total)
            for chunk in bounded_chunks(stream, limit, error):
                emit(chunk)
    return observed, digest.hexdigest()


def portable_metadata(repo: Path, names: list[str], artifacts, write_member, version: str):
    # The writer opens exactly one destination member at a time; only
    # size/hash metadata survives a member's end.
    version_bytes = version.encode("ascii")
    version_metadata = len(version_bytes), hashlib.sha256(version_bytes).hexdigest()
    total = 0
    for name in names:
        with write_member(name) as write:
            size, digest = stream_portable_member(repo, name, artifacts, total, write)
        if name == VERSION_FILE and (size, digest) != version_metadata:
            raise ValueError("PC release version changed during streaming")
        total = add_pc_member(total, size)
        yield name, (size, digest)

def unique_pairs(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError("duplicate artifact manifest key")
        result[key] = value
    return result


class PeHeaderProbe:
    """Capture at most 64 + 136 header bytes from the same streamed payload.

    e_lfanew may point far beyond the first chunk; the bounded fixed header
    fields and total observed size preserve the existing structural check.
    """
    def __init__(self):
        self.dos = bytearray()
        self.pe = bytearray()
        self.offset = None
        self.observed = 0

    def update(self, chunk: bytes) -> None:
        start = self.observed
        self.observed += len(chunk)
        if start < 64:
            self.dos.extend(chunk[:64-start])
            if len(self.dos) == 64 and self.dos[:2] == b"MZ":
                offset = int.from_bytes(self.dos[60:64], "little")
                if offset >= 64:
                    self.offset = offset
        if self.offset is not None:
            low = max(start, self.offset)
            high = min(self.observed, self.offset + 136)
            if low < high:
                self.pe.extend(chunk[low-start:high-start])

    def valid(self, name: str) -> bool:
        offset, data = self.offset, self.pe
        if offset is None or len(data) < 136 or data[:4] != b"PE\0\0":
            return False
        machine = int.from_bytes(data[4:6], "little")
        sections = int.from_bytes(data[6:8], "little")
        optional_size = int.from_bytes(data[20:22], "little")
        characteristics = int.from_bytes(data[22:24], "little")
        if (machine != 0x8664 or sections == 0 or not characteristics & 0x0002
                or bool(characteristics & 0x2000) != name.endswith(".dll")):
            return False
        if (optional_size < 112 or offset + 24 + optional_size + sections * 40 > self.observed
                or int.from_bytes(data[24:26], "little") != 0x20b):
            return False
        directories = int.from_bytes(data[132:136], "little")
        return directories <= (optional_size - 112) // 8


def valid_x64_pe_headers(data: bytes, name: str) -> bool:
    """Bounded header sanity for the logical payload role, not a loader/signature check."""
    probe = PeHeaderProbe()
    probe.update(data)
    return probe.valid(name)


class ArtifactReader:
    def __init__(self, manifest_path: Path):
        self.manifest_path = manifest_path.resolve(strict=True)
        # Parse one bounded manifest snapshot before opening any staged binary.
        with self.manifest_path.open("rb") as stream:
            manifest_bytes = stream.read(MAX_STAGE_MANIFEST_BYTES + 1)
        if len(manifest_bytes) > MAX_STAGE_MANIFEST_BYTES:
            raise ValueError("stage manifest too large")
        raw = json.loads(manifest_bytes.decode("utf-8-sig"), object_pairs_hook=unique_pairs)
        if not isinstance(raw, dict) or set(raw) != {"artifacts"} or not isinstance(raw["artifacts"], list):
            raise ValueError("invalid stage manifest")
        self.files = {}
        self.sources: set[str] = set()
        self.identities: set[tuple[int, int]] = set()
        self.digests: set[str] = set()
        for entry in raw["artifacts"]:
            if not isinstance(entry, dict) or set(entry) != {"path", "file", "sha256"}:
                raise ValueError("invalid artifact entry")
            name, file, digest = entry["path"], entry["file"], entry["sha256"]
            if not isinstance(name, str) or name not in BINARIES or name in self.files or not isinstance(digest, str) or not re.fullmatch(r"[0-9a-fA-F]{64}", digest):
                raise ValueError("unknown/duplicate/unhashed binary")
            self.files[name] = relative_name(file), digest.lower()
        if set(self.files) != BINARIES:
            raise ValueError("missing staged PC binary")

    def stream_member(self, name: str, total: int, write) -> tuple[int, str]:
        file, expected = self.files[name]
        source = inside(self.manifest_path.parent, file)
        # Preserve separate artifact-role identities. This is not an atomic
        # pathname/namespace guarantee; the opened bytes themselves are bound
        # to their expected SHA and to the exact ZIP input stream.
        source_key = str(source.resolve(strict=True)).casefold()
        if source_key in self.sources:
            raise ValueError("duplicate staged artifact source")
        digest = hashlib.sha256()
        probe = PeHeaderProbe()
        with source.open("rb") as stream:
            info = os.fstat(stream.fileno())
            identity = (info.st_dev, info.st_ino) if info.st_ino else None
            if identity is not None and identity in self.identities:
                raise ValueError("duplicate staged artifact source")
            add_pc_member(total, info.st_size)
            limit, error = member_budget(total)
            for chunk in bounded_chunks(stream, limit, error):
                digest.update(chunk)
                probe.update(chunk)
                write(chunk)
        size = probe.observed
        add_pc_member(total, size)
        actual = digest.hexdigest()
        if not size or actual != expected:
            raise ValueError("staged artifact SHA-256 mismatch")
        if not probe.valid(name):
            raise ValueError("staged binary is not a Windows x64 PE")
        if actual in self.digests:
            raise ValueError("duplicate staged artifact SHA-256")
        self.sources.add(source_key)
        if identity is not None:
            self.identities.add(identity)
        self.digests.add(actual)
        return size, actual


def artifact_metadata(manifest_path: Path) -> dict[str, tuple[int, str]]:
    artifacts = ArtifactReader(manifest_path)
    total = 0
    result = {}
    for name in artifacts.files:
        size, digest = artifacts.stream_member(name, total, lambda _: None)
        total = add_pc_member(total, size)
        result[name] = size, digest
    return result


def artifact_bytes(manifest_path: Path) -> dict[str, bytes]:
    # Compatibility helper for callers explicitly requesting materialized
    # bytes. Packaging and verify-only modes use streaming metadata instead.
    artifacts = ArtifactReader(manifest_path)
    total = 0
    files = {}
    for name in artifacts.files:
        data = bytearray()
        size, _ = artifacts.stream_member(name, total, data.extend)
        total = add_pc_member(total, size)
        files[name] = bytes(data)
    return files

def _file_sha256(path: Path, limit: int | None, size_error: str) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        if limit is not None and not 1 <= os.fstat(stream.fileno()).st_size <= limit:
            raise ValueError(size_error)
        total = 0
        while True:
            # Charge the actual bytes read, including at most one overflow
            # sentinel, not just the size seen before the read.
            length = min(PC_CHUNK_BYTES, limit - total + 1) if limit is not None else PC_CHUNK_BYTES
            chunk = stream.read(length)
            if not chunk:
                break
            total += len(chunk)
            if limit is not None and total > limit:
                raise ValueError(size_error)
            digest.update(chunk)
        if limit is not None and total == 0:
            raise ValueError(size_error)
    return digest.hexdigest()


def sha256_file(path: Path, *, pc_archive=False) -> str:
    return _file_sha256(path, MAX_PC_ARCHIVE_BYTES if pc_archive else None,
                        "PC ZIP exceeds updater size limit")


def bundle_reference_sha256(path: Path, suffix: str) -> str:
    if suffix == ".apk":
        return _file_sha256(path, MAX_APK_BYTES, "APK size outside Android updater limit")
    if suffix == ".json":
        return _file_sha256(path, MAX_STAGE_MANIFEST_BYTES, "stage manifest too large or empty")
    raise ValueError("invalid bundle file/hash reference")

def checked_reference(root: Path, entry: dict, expected_suffix: str) -> Path:
    if (not isinstance(entry.get("file"), str)
            or not entry["file"].lower().endswith(expected_suffix)
            or not isinstance(entry.get("sha256"), str)
            or not re.fullmatch(r"[0-9a-fA-F]{64}", entry["sha256"])):
        raise ValueError("invalid bundle file/hash reference")
    file = inside(root, entry["file"])
    if bundle_reference_sha256(file, expected_suffix) != entry["sha256"].lower():
        raise ValueError("bundle artifact SHA-256 mismatch")
    return file


def apk_metadata(badging: str, apk: Path) -> dict:
    """Parse actual SDK badging and ZIP ABI entries; no installation or extraction."""
    require_apk_input(apk)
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
    """An invalid APK input or a verifier rejected its required payload."""


def require_apk_input(apk: Path) -> None:
    """Cheap local path/size check before each SDK phase, no SDK access.

    This is not a filesystem lock. The bundle path additionally hashes
    actual bounded bytes before and after the SDK inspection.
    """
    try:
        info = apk.lstat()
    except OSError as exc:
        raise InvalidApk("APK input unavailable") from exc
    if not stat.S_ISREG(info.st_mode) or getattr(info, "st_file_attributes", 0) & REPARSE:
        raise InvalidApk("APK input unavailable")
    if not 1 <= info.st_size <= MAX_APK_BYTES:
        raise InvalidApk("APK size outside Android updater limit")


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
    require_apk_input(apk)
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
    require_apk_input(apk)
    verify = run_verifier([*verify_args,str(apk)])
    if verify.returncode != 0:
        raise InvalidApk("APK signature verification failed")
    if expected_signer_sha256 is not None:
        require_signer_pin(verify.stdout, expected_signer_sha256)
    require_apk_input(apk)
    badging = run_verifier([str(aapt),"dump","badging",str(apk)])
    if badging.returncode != 0:
        raise InvalidApk("APK SDK metadata read failed")
    try:
        metadata = apk_metadata(badging.stdout.decode("utf-8", errors="strict"), apk)
    except InvalidApk:
        raise
    except (OSError, ValueError, UnicodeDecodeError, zipfile.BadZipFile) as exc:
        raise InvalidApk("APK metadata or payload invalid") from exc
    require_apk_input(apk)
    return metadata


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
    pc_count = len(artifact_metadata(pc_path))
    apk_path = checked_reference(bundle_manifest.parent, apk, ".apk")
    actual = inspect(apk_path)
    if actual != expected:
        raise ValueError("actual APK package/version/ABI does not match bundle")
    # SDK inspection may take time. Revalidate every staged PC binary,
    # not just the unchanged manifest that names it. This detects ordinary
    # local edits during verification, not adversarial ABA or later edits.
    # Do not follow a manifest already known to differ from the original.
    def reference_matches(path: Path, entry: dict, suffix: str) -> bool:
        # Do not follow a newly linked/reparented reference on the second
        # hash. Both hashes charge the same exact local byte budgets.
        candidate = inside(bundle_manifest.parent, entry["file"])
        return candidate == path and bundle_reference_sha256(candidate, suffix) == entry["sha256"].lower()

    require_unchanged_manifest()
    if not reference_matches(pc_path, pc, ".json"):
        raise ValueError("bundle changed during verification")
    artifact_metadata(pc_path)
    if not reference_matches(pc_path, pc, ".json") or not reference_matches(apk_path, apk, ".apk"):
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
            data = stream.read(MAX_STAGE_MANIFEST_BYTES + 1)
        if len(data) > MAX_STAGE_MANIFEST_BYTES:
            raise ValueError("stage manifest too large")
        return hashlib.sha256(data).hexdigest()

    def payload() -> tuple[str, dict[str, tuple[int, str]]]:
        version, names = version_and_payload(repo)
        expected = dict(portable_metadata(repo, names, ArtifactReader(stage_manifest),
                                          lambda _: nullcontext(lambda _: None), version))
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
    artifacts = ArtifactReader(stage_manifest)
    fd, temporary = tempfile.mkstemp(prefix=".vrfusion-package-", suffix=".zip", dir=output_dir)
    os.close(fd)
    try:
        with zipfile.ZipFile(temporary, "w", compression=zipfile.ZIP_DEFLATED,
                             compresslevel=9, allowZip64=True) as z:
            @contextmanager
            def write_member(name):
                info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                info.compress_type = zipfile.ZIP_DEFLATED
                # Explicit ZipInfo uses its own compression level in open(),
                # matching the former writestr(..., compresslevel=9).
                info._compresslevel = 9
                with z.open(info, "w") as member:
                    yield member.write
            expected = dict(portable_metadata(repo, paths, artifacts, write_member, version))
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
