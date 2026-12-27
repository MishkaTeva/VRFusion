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
import stat
import tempfile
import xml.etree.ElementTree as ET
import zipfile

REPO = Path(__file__).resolve().parents[2]
VERSION_FILE = "tools/release/version.txt"
PAYLOAD_FILE = "tools/release/pc_payload.txt"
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
    "Stop_VR_Session.bat", "SteamVR_Render_Cap.ps1",
    "SteamVR_Render_Cap_Watchdog.ps1", "SteamVR_Render_Settings.cs",
    "Video_Frame_Marker.cs", "VRFusion_Control_Center.bat",
    "VRFusion_Control_Center.py", VERSION_FILE, "driver_vrfusion/driver.vrdrivermanifest",
    "tools/hdr10plus/stream.py",
}
ANDROID = "{http://schemas.android.com/apk/res/android}"
REPARSE = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)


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
    if not BINARIES <= set(paths) or VERSION_FILE not in paths:
        raise ValueError("incomplete PC payload")
    for p in paths:
        low = p.lower()
        if ("_cfg.json" in low or "token" in low or "secret" in low or low.endswith((".apk", ".keystore", ".log", "_win.json"))
                or any(part in (".git", "target", "build", "platform-tools", "sdk")
                       for part in low.split("/"))):
            raise ValueError("forbidden release payload path")
        if p not in BINARIES | ROOT_FILES and not (p.startswith("driver_vrfusion/resources/") and p.endswith((".png", ".json", ".vrresources"))):
            raise ValueError("unexpected portable payload path")
    return version, sorted(paths)


def unique_pairs(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError("duplicate artifact manifest key")
        result[key] = value
    return result


def artifact_bytes(manifest_path: Path) -> dict[str, bytes]:
    manifest_path = manifest_path.resolve(strict=True)
    raw = json.loads(manifest_path.read_text(encoding="utf-8-sig"),
                     object_pairs_hook=unique_pairs)
    if not isinstance(raw, dict) or set(raw) != {"artifacts"} or not isinstance(raw["artifacts"], list):
        raise ValueError("invalid stage manifest")
    files: dict[str, bytes] = {}
    for entry in raw["artifacts"]:
        if not isinstance(entry, dict) or set(entry) != {"path", "file", "sha256"}:
            raise ValueError("invalid artifact entry")
        name, file, digest = entry["path"], entry["file"], entry["sha256"]
        if not isinstance(name, str) or name not in BINARIES or name in files or not isinstance(digest, str) or not re.fullmatch(r"[0-9a-fA-F]{64}", digest):
            raise ValueError("unknown/duplicate/unhashed binary")
        data = inside(manifest_path.parent, file).read_bytes()
        if not data or hashlib.sha256(data).hexdigest() != digest.lower():
            raise ValueError("staged artifact SHA-256 mismatch")
        offset = int.from_bytes(data[60:64], "little")
        if (len(data) < 64 or data[:2] != b"MZ" or offset < 64 or offset + 6 > len(data)
                or data[offset:offset+4] != b"PE\0\0" or data[offset+4:offset+6] != b"\x64\x86"):
            raise ValueError("staged binary is not a Windows x64 PE")
        files[name] = data
    if set(files) != BINARIES:
        raise ValueError("missing staged PC binary")
    return files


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
        with zipfile.ZipFile(temporary, "w", compression=zipfile.ZIP_DEFLATED,
                             compresslevel=9, allowZip64=True) as z:
            for name in paths:
                data = binaries[name] if name in BINARIES else inside(repo, name).read_bytes()
                info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                info.compress_type = zipfile.ZIP_DEFLATED
                z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
        with zipfile.ZipFile(temporary, "r") as z:
            if z.namelist() != paths or z.testzip() is not None:
                raise ValueError("ZIP verification failed")
        # Same-directory link is atomic and refuses an already existing target.
        os.link(temporary, dest)
    finally:
        os.unlink(temporary)
    return dest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage-manifest", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--tag", required=True)
    args = parser.parse_args()
    output = package(REPO, args.stage_manifest, args.output_dir, args.tag)
    print(f"{output.name} SHA256={hashlib.sha256(output.read_bytes()).hexdigest().upper()}")


if __name__ == "__main__":
    main()
