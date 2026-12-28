"""Check a synthetic native NVENC stream, including sequence-coded RGB patches."""
import argparse
import importlib.util
import json
import statistics
import sys
from pathlib import Path

# Reuse the repository's already-tested bounded owned-child runner. Resolve
# this exact sibling source, not a module from the user's working directory.
_spec = importlib.util.spec_from_file_location(
    "vrfusion_codec_fixture", Path(__file__).resolve().parents[1] / "diagnostics" / "codec_fixture.py")
_runner = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_runner)

MAX_FRAMES = 600  # same documented limit as proof.cpp
PROBE_CAP = _runner.ENCODED_CAP
PATCH_FRAME_BYTES = 48  # four 2x2 RGB24 patches; never return full decoded images
EXPECTED = {
    "codec_name": "hevc", "codec_type": "video", "profile": "Main", "width": 2160,
    "height": 1080, "pix_fmt": "yuv420p", "color_range": "tv", "color_space": "bt709",
    "color_transfer": "iec61966-2-1", "color_primaries": "bt709", "r_frame_rate": "120/1",
    "has_b_frames": 0,
}
FILTER = ('[0:v]format=rgb24,split=4[a][b][c][d];[a]crop=2:2:100:100[a0];'
          '[b]crop=2:2:1180:100[b0];[c]crop=2:2:100:640[c0];'
          '[d]crop=2:2:1180:640[d0];[a0][b0][c0][d0]hstack=inputs=4[v]')


class VerificationError(Exception):
    """Fixed failure category, never an input path, sample or process message."""


def checked_count(count):
    if type(count) is not int or not 1 <= count <= MAX_FRAMES:
        raise VerificationError("frame_count")


def validate_probe(raw, count):
    checked_count(count)
    if len(raw) > PROBE_CAP:
        raise VerificationError("probe_extent")
    try:
        report = json.loads(raw.decode("utf-8", errors="strict"), object_pairs_hook=_runner.unique_object)
        streams, frames = report["streams"], report["frames"]
        if not isinstance(streams, list) or len(streams) != 1:
            raise ValueError
        stream = streams[0]
        if (not isinstance(stream, dict) or type(stream.get("index")) is not int or stream["index"] != 0
                or any(type(stream.get(k)) is not type(v) or stream.get(k) != v for k, v in EXPECTED.items())):
            raise ValueError
    except (UnicodeError, ValueError, KeyError, TypeError, RecursionError):
        raise VerificationError("stream_metadata") from None
    if not isinstance(frames, list) or len(frames) != count:
        raise VerificationError("frame_count")
    if any(not isinstance(frame, dict) or frame.get("media_type") != "video"
           or type(frame.get("stream_index")) is not int or frame["stream_index"] != 0
           or frame.get("pict_type") not in ("I", "P") for frame in frames):
        raise VerificationError("frame_type")


def validate_patches(rgb, count, stress):
    checked_count(count)
    if len(rgb) != count * PATCH_FRAME_BYTES:
        raise VerificationError("decoded_extent")
    errors = []
    for i in range(count):
        p = rgb[i * PATCH_FRAME_BYTES:(i + 1) * PATCH_FRAME_BYTES]
        got = [tuple(p[x:x + 3]) for x in (0, 6, 12, 18)]
        v = round((.1 + .1 * (i % 8)) * 255)
        expected = [(255, 0, 0), (0, 255, 0), (0, 0, 255), (v, v, v)]
        error = max(abs(a - b) for patch, target in zip(got, expected) for a, b in zip(patch, target))
        if error > (20 if stress else 15):
            raise VerificationError("decoded_samples")
        errors.append(error)
    return statistics.mean(errors), max(errors)


def run_tool(argv, cap):
    try:
        # 15-second timeout per child, bounded stdout cap+one sentinel and
        # owned-child cleanup from codec_fixture; no shell or stderr contents.
        return _runner.run_bounded(argv, b"", cap)
    except _runner.FixtureError as error:
        reason = str(error)
        if reason not in ("tool_unavailable", "tool_failed", "tool_timeout", "output_cap", "tool_cleanup_unconfirmed"):
            reason = "tool_failed"
        raise VerificationError(reason) from None


def verify(path: Path, ffmpeg: str, ffprobe: str, count: int, stress: bool):
    checked_count(count)  # before file inspection or either external tool
    try:
        local = path.resolve(strict=True)
        if not local.is_file():
            raise OSError
        size = local.stat().st_size
    except (OSError, ValueError, RuntimeError):
        raise VerificationError("input_file") from None

    # The proof creates only an elementary HEVC file. Explicit demuxer/local
    # protocols avoid probing arbitrary media/container or remote resources.
    fields = "stream=index," + ",".join(EXPECTED) + ":frame=media_type,stream_index,pict_type"
    report = run_tool((ffprobe, "-v", "error", "-protocol_whitelist", "file,pipe", "-f", "hevc",
                       "-show_streams", "-show_frames", "-show_entries", fields, "-of", "json", str(local)), PROBE_CAP)
    validate_probe(report, count)
    # CPU decode + original four patch samples. No output-frame truncation:
    # passthrough cadence and cap+one reject extra decoded frames/bytes.
    rgb = run_tool((ffmpeg, "-v", "error", "-nostdin", "-protocol_whitelist", "file,pipe",
                    "-hwaccel", "none", "-threads", "4", "-f", "hevc", "-i", str(local),
                    "-filter_complex", FILTER, "-map", "[v]", "-pix_fmt", "rgb24", "-vsync", "0",
                    "-f", "rawvideo", "-"), count * PATCH_FRAME_BYTES)
    mean, worst = validate_patches(rgb, count, stress)
    print(f'PASS {path.name}: {count} ordered pictures, correct SDR VUI, no B, '
          f'RGB reference patches mean error {mean:.2f}, max {worst} /255; {size} bytes')


class Parser(argparse.ArgumentParser):
    def error(self, message):
        self.exit(2, "FAIL: invalid_arguments\n")


def main(argv=None):
    parser = Parser(description=__doc__)
    parser.add_argument("file", type=Path)
    parser.add_argument("--ffmpeg", required=True)
    parser.add_argument("--ffprobe", default="ffprobe")
    parser.add_argument("--frames", type=int, default=240)
    parser.add_argument("--stress", action="store_true")
    args = parser.parse_args(argv)
    try:
        verify(args.file, args.ffmpeg, args.ffprobe, args.frames, args.stress)
    except VerificationError as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
