"""Compile and run the fixed synthetic production-pose replay, without devices.

Outputs one JSON document only after two byte-identical executions of the same
temporary binary. Metrics describe this deterministic synthetic fixture, not
Kinect, VRChat, HMD latency or real-world accuracy. No input recording or exports.
--joint-confidence adds a shadow-only synthetic diagnostic with no pose mutation.
"""
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import tempfile

ROOT=Path(__file__).resolve().parents[2]


def compiler():
    return os.environ.get("CXX") or shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")


def run_replay(cxx=None, *, joint_confidence=False):
    if type(joint_confidence) is not bool:
        raise ValueError("joint_confidence must be a bool")
    cxx=cxx or compiler()
    if not cxx:
        raise RuntimeError("C++17 compiler required (Windows: VS Developer Shell)")
    msvc=Path(cxx).stem.lower() in ("cl","clang-cl")
    source=ROOT/"tools/diagnostics/pose_replay.cpp"
    driver=ROOT/"driver_vrfusion/src"
    openvr=ROOT/"driver_vrfusion/openvr"
    with tempfile.TemporaryDirectory(prefix="vrfusion-synthetic-replay-") as directory:
        root=Path(directory)
        exe=root/("pose_replay.exe" if os.name=="nt" else "pose_replay")
        if msvc:
            args=[cxx,"/nologo","/W4","/WX","/O2","/EHsc","/std:c++17","/utf-8",
                  f"/I{driver}",f"/external:I{openvr}","/external:W0",str(source),f"/Fe:{exe}"]
        else:
            args=[cxx,"-std=c++17","-Wall","-Wextra","-Werror","-pedantic","-pthread","-O2",
                  "-I",str(driver),"-isystem",str(openvr),str(source),"-o",str(exe)]
        build=subprocess.run(args,cwd=root,capture_output=True,timeout=60,check=False)
        if build.returncode:
            raise RuntimeError("synthetic replay compile failed:\n"+(build.stdout+build.stderr).decode(errors="replace"))
        command=[str(exe)]
        if joint_confidence:
            command.append("--joint-confidence")
        outputs=[subprocess.run(command,cwd=root,capture_output=True,check=True,timeout=15).stdout for _ in range(2)]
        if outputs[0]!=outputs[1]:
            raise RuntimeError("synthetic replay not deterministic")
        # Reject malformed/non-finite JSON before returning the exact original bytes.
        def nonfinite(_):
            raise ValueError("nonfinite synthetic report")
        value=json.loads(outputs[0],parse_constant=nonfinite)
        if value.get("scope")!="synthetic_pose_replay":
            raise ValueError("unexpected report scope")
        if joint_confidence:
            shadow=value.get("joint_confidence")
            if not isinstance(shadow,dict) or shadow.get("scope")!="synthetic_shadow_confidence_diagnostic" or shadow.get("pose_positions_overwritten") is not False:
                raise ValueError("unexpected joint confidence report scope")
        elif "joint_confidence" in value:
            raise ValueError("unrequested joint confidence report")
        return outputs[0]


if __name__=="__main__":
    args=sys.argv[1:]
    if args not in ([],["--joint-confidence"]):
        raise SystemExit("usage: run_pose_replay.py [--joint-confidence] (fixed synthetic fixture only)")
    sys.stdout.buffer.write(run_replay(joint_confidence=bool(args)))
