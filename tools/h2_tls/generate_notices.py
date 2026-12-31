"""Reproduce the Windows x64 H2 static-link dependency license notices.

Use the locked Cargo graph, not optional/dev-only packages or local paths.
The registry files are included verbatim (only text newline normalization).
"""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "tools/h2_tls/Cargo.toml"
OUTPUT = ROOT / "tools/native_nvenc/H2_THIRD_PARTY_LICENSES.txt"
TARGET = "x86_64-pc-windows-msvc"


def cargo(*args: str) -> str:
    return subprocess.check_output(["cargo", *args], cwd=ROOT, encoding="utf-8")


def generate(allow_fetch: bool = False) -> str:
    common = ["--locked", "--manifest-path", str(MANIFEST)]
    if not allow_fetch:
        common.append("--offline")
    graph = cargo("tree", *common, "--target", TARGET, "--edges", "normal,build",
                  "--prefix", "none", "--format", "{p}")
    selected = set()
    for line in graph.splitlines():
        match = re.fullmatch(r"([a-zA-Z0-9_-]+) v([0-9A-Za-z.+-]+)(?: \(\*\))?", line)
        if match:
            selected.add(match.groups())
        elif not line.startswith("vrfusion_h2_tls v"):
            raise ValueError("unexpected dependency graph")
    meta = json.loads(cargo("metadata", *common, "--format-version", "1",
                            "--filter-platform", TARGET))
    crates = {(p["name"], p["version"]): p for p in meta["packages"] if p["source"]}
    if not selected or not selected <= crates.keys():
        raise ValueError("incomplete locked dependency graph")
    result = ["VRFusion optional H2 native preview — third-party notices\n",
              "Windows x64, locked normal/build dependency graph. Each section retains\n"
              "the copyright and licensing notices delivered by that crate.\n"]
    for key in sorted(selected):
        p = crates[key]
        directory = Path(p["manifest_path"]).parent
        files = sorted((f for f in directory.rglob("*") if f.is_file()
                        and re.match(r"^(LICENSE|LICENCE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)", f.name, re.I)),
                       key=lambda f: f.relative_to(directory).as_posix())
        if not files or not p["license"]:
            raise ValueError(f"missing published notices for {key}")
        result.append(f'\n{"=" * 72}\n{key[0]} {key[1]} — {p["license"]}\n')
        for file in files:
            if file.is_symlink() or not file.resolve().is_relative_to(directory.resolve()):
                raise ValueError("linked license file")
            result.append(f"\n--- {file.relative_to(directory).as_posix()} ---\n")
            result.append(file.read_text(encoding="utf-8").rstrip("\n") + "\n")
    return "".join(result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--allow-fetch", action="store_true", help="allow Cargo to fetch locked metadata/crates")
    args = parser.parse_args()
    output = generate(args.allow_fetch).encode("utf-8")
    if args.check:
        if OUTPUT.read_bytes() != output:
            raise SystemExit("H2 dependency license notices differ from locked graph")
    else:
        OUTPUT.write_bytes(output)
    print("H2 locked dependency notices verified")
