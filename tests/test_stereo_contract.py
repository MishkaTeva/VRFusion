#!/usr/bin/env python3
"""Check the wire geometry shared by the independent driver, launcher and client.

The native and Java tests exercise their geometry helpers; test_session_launcher
exercises the actual FFmpeg argument vector under the launcher fixture. This
small contract test catches drift between the three language boundaries.
"""
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
DRIVER = ROOT / "driver_vrfusion/src/stereo_layout.h"
ANDROID = ROOT / "app_src/com/vrfusion/tracker/StereoGeometry.java"
LAUNCHER = ROOT / "Start_VR_Session.ps1"


def source(path):
    return path.read_text(encoding="utf-8-sig")


def initializer(text, name):
    """Read exactly one named constant initializer, ignoring surrounding whitespace."""
    matches = re.findall(
        r"^\s*(?:constexpr|static final)\s+\S+\s+" + re.escape(name) + r"\s*=\s*([^;]+);",
        text, re.MULTILINE,
    )
    if len(matches) != 1:
        raise AssertionError(f"Expected exactly one {name} constant, got {len(matches)}")
    return re.sub(r"\s+", "", matches[0])


def product(expression, constants):
    """Evaluate unsigned integer factors and previously checked constant names only."""
    total = 1
    for factor in expression.split("*"):
        cast = re.fullmatch(r"std::size_t\(([A-Za-z_][A-Za-z_0-9]*)\)", factor)
        if cast:
            factor = cast.group(1)
        if factor in constants:
            total *= constants[factor]
        elif re.fullmatch(r"[0-9]+[uUlL]*", factor):
            total *= int(factor.rstrip("uUlL"))
        else:
            raise AssertionError(f"Unsupported geometry factor: {factor!r}")
    return total


def driver_geometry():
    text = source(DRIVER)
    constants = {}
    for key in ("kEyeWidth", "kEyeHeight", "kStereoWidth", "kStereoHeight", "kStereoPitch", "kStereoFrameBytes"):
        constants[key] = product(initializer(text, key), constants)
    return constants


class StereoContractTest(unittest.TestCase):
    def test_driver_eye_and_pipe_geometry(self):
        geometry = driver_geometry()
        self.assertEqual((geometry["kEyeWidth"], geometry["kEyeHeight"]), (1080, 1080))
        self.assertEqual(
            (geometry["kStereoWidth"], geometry["kStereoHeight"]),
            (2 * geometry["kEyeWidth"], geometry["kEyeHeight"]),
        )
        self.assertEqual(geometry["kStereoFrameBytes"], 2160 * 1080 * 4)

    def test_launcher_rawvideo_matches_driver_rgba_pipe(self):
        geometry = driver_geometry()
        # This is the rawvideo input argument group, not the unrelated Kinect
        # camera preview. Command execution is covered by test_session_launcher.
        args = re.search(
            r"'-f'\s*,\s*'rawvideo'\s*,\s*'-pixel_format'\s*,\s*'([^']+)'\s*,"
            r"\s*'-video_size'\s*,\s*'([0-9]+)x([0-9]+)'",
            source(LAUNCHER),
        )
        self.assertIsNotNone(args, "missing launcher rawvideo geometry")
        pixel_format, width, height = args.groups()
        self.assertEqual(pixel_format, "rgba")
        self.assertEqual((int(width), int(height)), (geometry["kStereoWidth"], geometry["kStereoHeight"]))
        self.assertEqual(int(width) * int(height) * 4, geometry["kStereoFrameBytes"])
        # NVENC uses yuv420p; both dimensions must be even.
        self.assertEqual(int(width) % 2, 0)
        self.assertEqual(int(height) % 2, 0)


    def test_versioned_pipe_names_reject_old_frame_size(self):
        # The pipe carries raw bytes, with no frame-size header. An old driver
        # at the old name must not satisfy the new FFmpeg reader.
        driver = source(ROOT / "driver_vrfusion/src/driver_vrfusion.cpp")
        literals = re.findall(r'CreateNamedPipeA\(\s*"([^"]+)"', driver)
        driver_pipes = [literal.replace("\\\\", "\\") for literal in literals]
        expected_stream = r"\\.\pipe\vrfusion_stream_sbs2160"
        expected_mirror = r"\\.\pipe\vrfusion_mirror_sbs2160"
        self.assertIn(expected_stream, driver_pipes)
        self.assertIn(expected_mirror, driver_pipes)
        self.assertNotIn(r"\\.\pipe\vrfusion_stream", driver_pipes)
        self.assertNotIn(r"\\.\pipe\vrfusion_mirror", driver_pipes)

        launcher = source(LAUNCHER)
        raw_input = re.findall(r"'-i'\s*,\s*'([^']+)'", launcher)
        self.assertIn(expected_stream, raw_input)
        self.assertNotIn(r"\\.\pipe\vrfusion_stream", raw_input)
        # Match the raw input directly, not the unrelated stream config file.
        self.assertEqual(raw_input.count(expected_stream), 1)

    def test_android_default_geometry_matches_stream(self):
        geometry = driver_geometry()
        text = source(ANDROID)
        constants = {}
        for key in ("EYE_SIZE", "STREAM_WIDTH", "STREAM_HEIGHT"):
            constants[key] = product(initializer(text, key), constants)
        self.assertEqual(
            (constants["STREAM_WIDTH"], constants["STREAM_HEIGHT"]),
            (geometry["kStereoWidth"], geometry["kStereoHeight"]),
        )
        self.assertEqual(constants["STREAM_WIDTH"], 2 * constants["STREAM_HEIGHT"])
        worker = source(ROOT / "app_src/com/vrfusion/tracker/VideoWorker.java")
        self.assertRegex(
            worker,
            r"MediaFormat\.createVideoFormat\(\s*mime\s*,\s*StereoGeometry\.STREAM_WIDTH\s*,\s*"
            r"StereoGeometry\.STREAM_HEIGHT\s*\)",
            "MediaCodec must use the shared negotiated geometry as its initial dimensions",
        )


if __name__ == "__main__":
    unittest.main()
