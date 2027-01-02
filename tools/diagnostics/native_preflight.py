"""Run the exact Windows CPU-only native fixture groups shared with CI.

No workflow scripts are interpreted; compiler arguments and runnable fixtures
are explicit. GPU-dependent fixtures are compiled/linked, never executed.
Run inside an x64 Visual Studio developer shell. Outputs are isolated.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
BASE = ("/nologo", "/W4", "/WX", "/EHsc", "/std:c++17")
OPT = ("/O2", "/utf-8")
NATIVE_INC = ("driver_vrfusion/src", "tools/native_nvenc/third_party")
NATIVE_LIB = ("d3d11.lib", "dxgi.lib", "ws2_32.lib")


@dataclass(frozen=True)
class Fixture:
    source: str
    flags: tuple[str, ...] = OPT
    includes: tuple[str, ...] = ()
    libraries: tuple[str, ...] = ()
    run: bool = True


DETERMINISTIC = tuple(Fixture(p) for p in (
    'tests/test_vra1_parser_properties.cpp',
    'tests/test_kvri_parser_properties.cpp',
    'tests/test_coordinate_frames.cpp',
    'tests/test_neck_offset_fit.cpp',
    'tests/test_stick_calibration.cpp',
    'tests/test_kinect_body_selection.cpp',
    'tests/test_kinect_sensor_selection.cpp',
    'tests/test_kinect_silhouette.cpp',
    'tests/test_kinect_heading_arrow.cpp',
    'tests/test_physical_yaw_turn_preview.cpp',
    'tests/test_primary_handoff.cpp',
    'tests/test_menu_owner_lease.cpp',
    'tests/test_gamepad_input_owner.cpp',
    'tests/test_pad_route.cpp',
    'tests/test_input_publish_retry.cpp',
    'tools/diagnostics/test_usb_topology_evidence.cpp',
    'tools/diagnostics/test_manual_input.cpp',
    'tools/pc_audio/test_audio_soft_ramp.cpp',
    'tools/pc_audio/test_audio_drift_advisor.cpp',
    'tools/pc_audio/test_fractional_playback_resampler.cpp',
    'tools/pc_audio/test_audio_clock_evidence.cpp',
    'tools/native_nvenc/test_vram_budget_guard.cpp',
    'tests/test_stereo_downscale_plan.cpp',
    'tools/native_nvenc/test_h2_decoder_ack.cpp',
    'tools/native_nvenc/test_h2_wire.cpp',
    'tools/native_nvenc/test_h2_au_frame.cpp',
    'tools/native_nvenc/test_h2_sender_session.cpp',
    'tools/native_nvenc/test_h2_preview_pipe.cpp',
    'tests/test_vsync_phase_advisor.cpp',
    'tests/test_phone_mount_alignment.cpp',
    'tests/test_focus_zoom_preview.cpp',
    'tests/test_reading_lock_preview.cpp',
    'tests/test_depth_hand_gesture_preview.cpp',
    'tests/test_lens_calibration_preview.cpp',
    'tests/test_rotational_timewarp_preview.cpp',
    'tests/test_kinect_beam_azimuth_preview.cpp',
    'tools/pc_audio/test_kinect_capture_route_preview.cpp',
    'tests/test_scanout_skew_preview.cpp',
    'tests/test_planar_marker_pose_preview.cpp',
    'tests/test_hybrid_position_preview.cpp',
    'tools/diagnostics/test_adaptive_arbiter.cpp',
))
NATIVE = (
    Fixture("tools/native_nvenc/test_stream_policy.cpp", ()),
    Fixture("tools/native_nvenc/test_hdr10plus_metadata.cpp", ()),
    Fixture("tools/native_nvenc/test_sdr_luma_contrast.cpp"),
    Fixture("tools/native_nvenc/test_sdr_contrast_session.cpp"),
    Fixture("tests/test_gpu_geometry_sidecar.cpp"),
    Fixture("tools/native_nvenc/test_h264_qp_preview.cpp"),
    Fixture("tools/native_nvenc/test_focus_zoom_gpu.cpp",
            libraries=("d3d11.lib", "d3dcompiler.lib"), run=False),
    Fixture("tools/native_nvenc/test_h264_qp_nvenc.cpp",
            includes=NATIVE_INC, libraries=("d3d11.lib", "dxgi.lib"), run=False),
    Fixture("tools/native_nvenc/test_sdr_pip_color_preview.cpp"),
    Fixture("tools/native_nvenc/test_dovi_bridge.cpp", includes=("tools/native_nvenc",)),
    Fixture("tools/native_nvenc/test_mapping_wait.cpp", includes=("driver_vrfusion/src",)),
    Fixture("tools/native_nvenc/test_consumer_network.cpp", ("/DNDEBUG", *OPT),
            NATIVE_INC, NATIVE_LIB),
    Fixture("tools/native_nvenc/test_stereo_downscale_session.cpp", ("/DNDEBUG", *OPT),
            NATIVE_INC, NATIVE_LIB),
)
QUICK = tuple(f for f in (*DETERMINISTIC, *NATIVE) if f.source in {
    "tests/test_kvri_parser_properties.cpp",
    "tools/native_nvenc/test_stereo_downscale_session.cpp",
})
GROUPS = {"deterministic": DETERMINISTIC, "native": NATIVE,
          "all": (*DETERMINISTIC, *NATIVE), "quick": QUICK}


def under_root(root: Path, relative: str) -> Path:
    path = (root / relative).resolve(strict=True)
    if not path.is_relative_to(root.resolve()):
        raise ValueError(f"source/include escapes checkout: {relative}")
    return path


def commands(fixture: Fixture, compiler: str, root: Path, output: Path):
    source = under_root(root, fixture.source)
    stem = source.stem
    exe = output / (stem + ".exe")
    compile_command = [compiler, *BASE, *fixture.flags,
                       *("/I" + str(under_root(root, p)) for p in fixture.includes),
                       "/Fo" + str(output / (stem + ".obj")), "/Fe" + str(exe), str(source)]
    if fixture.libraries:
        compile_command.extend(("/link", *fixture.libraries))
    return compile_command, [str(exe)] if fixture.run else None


def preflight(fixtures, compiler: str, output: Path, root: Path = ROOT,
              runner=subprocess.run):
    # Ignore ambient CL/LINK switches: an inherited /w or /D could hide defects.
    env = {k: v for k, v in os.environ.items()
           if k.upper() not in {"CL", "_CL_", "LINK", "_LINK_"}}
    stems = [Path(f.source).stem for f in fixtures]
    if len(set(stems)) != len(stems):
        raise ValueError("fixture output name collision")
    passed = linked = 0
    for fixture in fixtures:
        compile_command, run_command = commands(fixture, compiler, root, output)
        print(f"[compile] {fixture.source}", flush=True)
        runner(compile_command, cwd=output, env=env, check=True, timeout=180)
        if run_command is None:
            linked += 1
            print("[link only] GPU fixture not run", flush=True)
            continue
        # Golden TSV fixtures are resolved relative to the repository, as in CI.
        runner(run_command, cwd=root, env=env, check=True, timeout=120)
        passed += 1
    print(f"PREFLIGHT PASS: {passed} CPU fixtures; {linked} link-only fixtures", flush=True)
    return passed, linked


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--group", choices=GROUPS, default="all")
    parser.add_argument("--output-dir", type=Path,
                        help="new directory only; default is a unique directory under build/")
    args = parser.parse_args(argv)
    if sys.platform != "win32" or os.environ.get("VSCMD_ARG_TGT_ARCH", "").lower() != "x64":
        parser.error("run from an x64 Visual Studio Developer Command Prompt/PowerShell")
    compiler = shutil.which("cl.exe")
    if compiler is None:
        parser.error("MSVC cl.exe not found")
    try:
        if args.output_dir is None:
            parent = ROOT / "build"
            parent.mkdir(exist_ok=True)
            output = Path(tempfile.mkdtemp(prefix="native-preflight-", dir=parent)).resolve()
        else:
            output = args.output_dir.absolute()
            output.mkdir()  # exclusive; never reuse an old executable
            output = output.resolve()
        print(f"Preflight output: {output}", flush=True)
        preflight(GROUPS[args.group], str(Path(compiler).resolve()), output)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"PREFLIGHT FAILED: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
