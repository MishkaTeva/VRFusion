"""Compile and run the fixed synthetic production-pose replay, without devices.

Outputs one JSON document only after two byte-identical executions of the same
temporary binary. Metrics describe this deterministic synthetic fixture, not
Kinect, VRChat, HMD latency or real-world accuracy. No input recording or exports.
--joint-confidence adds a shadow-only synthetic diagnostic with no pose mutation.
"""
from collections import Counter
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import tempfile

ROOT=Path(__file__).resolve().parents[2]

# Schema v1 is a fixed synthetic schedule: exact known keys, enums and
# bounded integer metrics only. Keep the accepted report bytes unchanged for
# golden comparisons; unknown schema revisions cannot silently add data.
MAX_REPORT_BYTES = 16 * 1024
UM = range(1_000_000_001)  # C++ micrometres guard: 0..1000 metres
MDEG = range(180_001)
SETTLED_MS = (None, range(16, 29 * 33 + 17, 33))
STATES = ("lost", "measured", "held", "reacquiring")
INPUTS = ("tracked", "inferred", "not_tracked")
ROW_COUNT = 22
COUNT = range(ROW_COUNT + 1)
SAMPLE = {
    "epoch": range(1, 3), "t_ms": range(0, 661, 33),
    "input": INPUTS, "state": STATES, "fresh": bool, "synthetic": bool,
    "bone_ratio_verified": False, "duplicate_timestamp": bool,
    "residual_um": (None, UM),
}
BASE_SCHEMA = {
    "schema": 1, "scope": "synthetic_pose_replay", "seed": 0x9E3779B9,
    "sample_ms": 33, "presentation_offset_ms": 16,
    "stationary": {
        "samples": 120, "raw_rms_um": UM, "presented_rms_um": UM,
        "raw_jitter_rms_um": UM, "presented_jitter_rms_um": UM,
    },
    "step_stop": {"peak_overshoot_um": UM, "settled_after_ms": SETTLED_MS},
    "leg_dropout": {
        "held_valid_samples": range(13), "expired_samples": range(13),
        "first_expiry_age_ms": (-1, range(33, 397, 33)),
        "reacquire_velocity_um_per_s": UM,
    },
    "orientation": {
        "stationary": {
            "samples": 120, "jitter_samples": 119, "raw_rms_mdeg": MDEG,
            "presented_rms_mdeg": MDEG, "raw_jitter_rms_mdeg": MDEG,
            "presented_jitter_rms_mdeg": MDEG, "sign_flip_samples": 60,
            "sign_max_difference_mdeg": 0,
        },
        "ramp_stop": {
            "ramp_samples": 10, "stop_samples": 30, "target_yaw_mdeg": 30000,
            "settle_error_mdeg": 100, "settle_delta_mdeg": 100,
            "peak_error_mdeg": MDEG, "settled_after_ms": SETTLED_MS,
        },
    },
}
SHADOW_SCHEMA = {
    "scope": "synthetic_shadow_confidence_diagnostic", "runtime_wired": False,
    "provenance_verified": False, "pose_positions_overwritten": False,
    "heuristic_state_only": True, "bone_ratio_evidence": "unknown",
    "missing_kind_source": "explicit_alternating_synthetic",
    "residual_reference": "analytic_fixture_only", "samples": [SAMPLE] * ROW_COUNT,
    "state_counts": {state: COUNT for state in STATES},
    "fresh_measured_samples": COUNT, "inferred_input_samples": COUNT,
    "not_tracked_input_samples": COUNT, "duplicate_timestamp_samples": COUNT,
    "dropout": {"held_samples": range(13), "lost_samples": range(13),
                "first_loss_age_ms": (None, range(33, 397, 33)),
                "reacquiring_samples": range(5),
                "fresh_reacquire_after_ms": (None, range(0, 100, 33))},
    "residual": {"valid_samples": COUNT, "rms_um": UM, "max_um": UM},
    "epoch_reset": {"first_missing_is_lost": bool, "first_tracked_is_fresh_measured": bool},
}


def _matches(value, schema):
    """Strict schema, with no Python bool/int equivalence or arbitrary strings."""
    if type(schema) is dict:
        return (type(value) is dict and value.keys() == schema.keys()
                and all(_matches(value[key], rule) for key, rule in schema.items()))
    if type(schema) is list:
        return (type(value) is list and len(value) == len(schema)
                and all(_matches(item, rule) for item, rule in zip(value, schema)))
    if type(schema) is range:
        return type(value) is int and value in schema
    if type(schema) is tuple:
        return any(_matches(value, rule) for rule in schema)
    if schema is bool:
        return type(value) is bool
    return type(value) is type(schema) and value == schema


def _unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate synthetic report field")
        result[key] = value
    return result


def _not_integer(_):
    # parse_constant alone misses exponent overflow (1e999 -> float inf).
    # The producer emits no floating-point JSON numbers, finite or otherwise.
    raise ValueError("noninteger synthetic report number")


def _consistent_shadow(shadow):
    rows = shadow["samples"]
    # Validate the fixed source schedule separately from the result states.
    expected_inputs = (["tracked"] * 3 + list(("inferred", "not_tracked") * 6)
                       + ["tracked"] * 5 + ["not_tracked", "tracked"])
    expected_times = list(range(0, 595, 33)) + [594, 627, 660]
    for i, row in enumerate(rows):
        if (row["epoch"] != (1 if i < 20 else 2) or row["t_ms"] != expected_times[i]
                or row["input"] != expected_inputs[i] or row["duplicate_timestamp"] != (i == 19)
                or row["synthetic"] != (row["state"] in ("held", "reacquiring"))
                or (row["fresh"] and (row["state"] != "measured" or row["input"] != "tracked" or row["duplicate_timestamp"]))
                or ((row["residual_um"] is None) != (row["state"] == "lost" or row["duplicate_timestamp"]))):
            return False
    state_counts = Counter(row["state"] for row in rows)
    missing = rows[3:15]
    recovery = rows[15:19]
    errors = [row["residual_um"] for row in rows if row["residual_um"] is not None]
    first_loss = next((row["t_ms"] - rows[2]["t_ms"] for row in missing if row["state"] == "lost"), None)
    fresh_recovery = next((row["t_ms"] - recovery[0]["t_ms"] for row in recovery if row["fresh"] and row["state"] == "measured"), None)
    return (shadow["state_counts"] == {state: state_counts[state] for state in STATES}
            and shadow["fresh_measured_samples"] == sum(row["fresh"] for row in rows)
            and shadow["inferred_input_samples"] == sum(row["input"] == "inferred" for row in rows)
            and shadow["not_tracked_input_samples"] == sum(row["input"] == "not_tracked" for row in rows)
            and shadow["duplicate_timestamp_samples"] == sum(row["duplicate_timestamp"] for row in rows)
            and shadow["dropout"] == {
                "held_samples": sum(row["state"] == "held" for row in missing),
                "lost_samples": sum(row["state"] == "lost" for row in missing),
                "first_loss_age_ms": first_loss,
                "reacquiring_samples": sum(row["state"] == "reacquiring" for row in recovery),
                "fresh_reacquire_after_ms": fresh_recovery,
            }
            and bool(errors) and shadow["residual"]["valid_samples"] == len(errors)
            and shadow["residual"]["max_um"] == max(errors)
            and shadow["residual"]["rms_um"] <= shadow["residual"]["max_um"]
            and shadow["epoch_reset"] == {
                "first_missing_is_lost": rows[20]["state"] == "lost" and not rows[20]["fresh"],
                "first_tracked_is_fresh_measured": rows[21]["state"] == "measured" and rows[21]["fresh"],
            })


def validate_report(raw, *, joint_confidence=False):
    """Reject non-whitelisted output without echoing any invalid report text."""
    if type(joint_confidence) is not bool:
        raise ValueError("joint_confidence must be a bool")
    if type(raw) is not bytes or not 0 < len(raw) <= MAX_REPORT_BYTES:
        raise ValueError("synthetic report size invalid")
    try:
        value = json.loads(raw.decode("ascii"), object_pairs_hook=_unique_object,
                           parse_float=_not_integer, parse_constant=_not_integer)
    except (ValueError, RecursionError):
        raise ValueError("malformed synthetic report") from None
    schema = {**BASE_SCHEMA, "joint_confidence": SHADOW_SCHEMA} if joint_confidence else BASE_SCHEMA
    if not _matches(value, schema):
        raise ValueError("synthetic report schema invalid")
    dropout = value["leg_dropout"]
    expected_expiry = (dropout["held_valid_samples"] + 1) * 33 if dropout["expired_samples"] else -1
    if (dropout["held_valid_samples"] + dropout["expired_samples"] != 12
            or dropout["first_expiry_age_ms"] != expected_expiry):
        raise ValueError("synthetic dropout report inconsistent")
    if joint_confidence and not _consistent_shadow(value["joint_confidence"]):
        raise ValueError("synthetic confidence report inconsistent")
    return raw


def compiler():
    return os.environ.get("CXX") or shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")


def run_replay(cxx=None, *, joint_confidence=False):
    if type(joint_confidence) is not bool:
        raise ValueError("joint_confidence must be a bool")
    cxx=cxx or compiler()
    if not cxx:
        raise RuntimeError("C++17 compiler required (Windows: VS Developer Shell)")
    msvc=Path(cxx).stem.lower() in ("cl","clang-cl")
    # Ignore ambient MSVC/Linker command-line injection, but retain INCLUDE,
    # LIB, LIBPATH, PATH and all other selected toolchain environment values.
    env={key: value for key, value in os.environ.items()
         if not msvc or key.upper() not in {"CL", "_CL_", "LINK", "_LINK_"}}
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
        build=subprocess.run(args,cwd=root,env=env,capture_output=True,timeout=60,check=False)
        if build.returncode:
            raise RuntimeError("synthetic replay compile failed:\n"+(build.stdout+build.stderr).decode(errors="replace"))
        command=[str(exe)]
        if joint_confidence:
            command.append("--joint-confidence")
        outputs=[subprocess.run(command,cwd=root,env=env,capture_output=True,check=True,timeout=15).stdout for _ in range(2)]
        if outputs[0]!=outputs[1]:
            raise RuntimeError("synthetic replay not deterministic")
        return validate_report(outputs[0],joint_confidence=joint_confidence)


if __name__=="__main__":
    args=sys.argv[1:]
    if args not in ([],["--joint-confidence"]):
        raise SystemExit("usage: run_pose_replay.py [--joint-confidence] (fixed synthetic fixture only)")
    sys.stdout.buffer.write(run_replay(joint_confidence=bool(args)))
