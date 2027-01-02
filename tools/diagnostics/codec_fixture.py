#!/usr/bin/env python3
"""Run generated SDR H.264/HEVC and opt-in HEVC Main10 CPU software round trips (no phone/GPU/audio).

This checks a tiny reference fixture, not an actual Android decoder, encoder
throughput, HDR pipeline, or physical display. No external media or output file.
"""
import argparse
import json
import re
import subprocess
import threading

WIDTH, HEIGHT, FRAMES = 128, 64, 5
FPS = 10
FRAME_BYTES = WIDTH * HEIGHT * 3 // 2
ENCODED_CAP = 1024 * 1024
INFO_CAP = 256 * 1024
TIMEOUT = 15
TOLERANCE = 5  # maximum permitted center-sample absolute error, 8-bit codes
CODECS = {
    "h264": ("libx264", "Main", ("-x264-params", "cabac=1:bframes=0:keyint=10:scenecut=0:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=tv")),
    "hevc": ("libx265", "Main", ("-x265-params", "pools=none:frame-threads=1:keyint=10:scenecut=0:bframes=0:log-level=error:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=limited")),
}
# Independent visible patterns for luma and both chroma planes. Values at
# limited-range endpoints as well as interior colors. Not an RGB conversion.
LEVELS = (
    (16, 45, 80, 120, 155, 190, 220, 235),
    (16, 180, 90, 240, 40, 128, 200, 70),
    (230, 32, 170, 105, 240, 16, 65, 145),
)


class FixtureError(Exception):
    """Fixed diagnostic category, never an external process message."""
    def __init__(self, reason, primary=None):
        super().__init__(reason)
        self.primary = primary

    def report(self, status):
        result = {"status": status, "reason": str(self)}
        if self.primary is not None:
            result["primary_reason"] = self.primary
        return result


def patch_value(frame, plane, patch, bit_depth=8):
    # Independent rotations make each frame and chroma plane distinguishable.
    value = LEVELS[plane][(patch + frame * (plane + 1)) % 8]
    if bit_depth == 8:
        return value
    if bit_depth != 10:
        raise ValueError("unsupported fixture bit depth")
    # Real 10-bit limited range, not simply 8-bit values shifted by two.
    # Preserve the endpoints (Y:64..940; C:64..960) and populate low bits
    # at interior patches so an accidental 8-bit conversion cannot pass.
    maximum = 235 if plane == 0 else 240
    detail = 0 if value in (16, maximum) else 1 + (frame + plane + patch) % 3
    return value * 4 + detail


def plane_size(plane):
    return (WIDTH, HEIGHT, 32) if plane == 0 else (WIDTH // 2, HEIGHT // 2, 16)


def fixture(bit_depth=8):
    if bit_depth not in (8, 10):
        raise ValueError("unsupported fixture bit depth")
    sample_bytes = 1 if bit_depth == 8 else 2
    raw = bytearray()
    for frame in range(FRAMES):
        for plane in range(3):
            width, height, block = plane_size(plane)
            for y in range(height):
                row = b"".join(patch_value(frame, plane, y // block * 4 + x, bit_depth)
                               .to_bytes(sample_bytes, "little") * block for x in range(4))
                assert len(row) == width * sample_bytes
                raw.extend(row)
    return bytes(raw)


def validate_decoded(raw, bit_depth=8):
    """Check exact extent; SDR8 patch centers or every lossless Main10 sample."""
    if bit_depth not in (8, 10):
        raise ValueError("unsupported fixture bit depth")
    sample_bytes = 1 if bit_depth == 8 else 2
    tolerance = TOLERANCE if bit_depth == 8 else 0
    if len(raw) != FRAME_BYTES * FRAMES * sample_bytes:
        raise FixtureError("decoded_extent")
    offset = 0
    worst = 0
    checked = 0
    for frame in range(FRAMES):
        for plane in range(3):
            width, height, block = plane_size(plane)
            for patch in range(8):
                x0, y0 = (patch % 4) * block, (patch // 4) * block
                expected = patch_value(frame, plane, patch, bit_depth)
                margin = block // 4 if bit_depth == 8 else 0
                for y in range(y0 + margin, y0 + block - margin):
                    for x in range(x0 + margin, x0 + block - margin):
                        pos = offset + (y * width + x) * sample_bytes
                        value = raw[pos] if bit_depth == 8 else int.from_bytes(raw[pos:pos + 2], "little")
                        worst = max(worst, abs(value - expected))
                        checked += 1
            offset += width * height * sample_bytes
    if worst > tolerance:
        raise FixtureError("decoded_samples")
    return {"frames": FRAMES, "checked_samples": checked, "max_abs_error_code": worst,
            "tolerance_code": tolerance}


def run_bounded(argv, data, cap, timeout=TIMEOUT):
    """Bound output before allocation and attempt bounded owned-child cleanup.
    Stderr deliberately discarded; no shell, arbitrary input URL, or replay.
    """
    if not 0 < cap <= ENCODED_CAP or not 0 < timeout <= TIMEOUT:
        raise ValueError("invalid bounded process limits")
    try:
        process = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                   stderr=subprocess.DEVNULL, shell=False)
    except OSError:
        raise FixtureError("tool_unavailable") from None
    except (ValueError, RuntimeError):
        raise FixtureError("tool_failed") from None
    output = bytearray()
    errors = []

    def feed():
        try:
            with process.stdin as stream:
                stream.write(data)
        except (OSError, ValueError, RuntimeError):
            errors.append("input_failed")

    def read():
        try:
            with process.stdout as stream:
                while len(output) <= cap:
                    block = stream.read(min(16384, cap + 1 - len(output)))
                    if not block:
                        return
                    output.extend(block)
                    if len(output) > cap:
                        errors.append("output_cap")
                        # Main thread independently confirms exit or attempts
                        # cleanup; an unsuccessful kill here is not a success.
                        try:
                            process.kill()
                        except (OSError, RuntimeError):
                            pass
                        return
        except (OSError, ValueError, RuntimeError):
            errors.append("output_failed")

    workers = []
    code = None
    primary = None
    cleanup_confirmed = True
    try:
        workers.append((threading.Thread(target=feed, daemon=True), process.stdin))
        workers.append((threading.Thread(target=read, daemon=True), process.stdout))
        for worker, _ in workers:
            worker.start()
        code = process.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        primary = "tool_timeout"
    except (OSError, ValueError, RuntimeError):
        primary = "tool_failed"
    finally:
        # Even if thread construction/start or wait failed, attempt termination
        # and reap independently. Never allow platform exception detail/argv
        # into the CLI, nor describe a failed cleanup as confirmed.
        try:
            exited = process.poll() is not None
        except (OSError, ValueError, RuntimeError):
            exited = False
        if not exited:
            try:
                process.kill()
            except (OSError, ValueError, RuntimeError):
                pass  # may have exited concurrently; wait is the confirmation
            try:
                process.wait(timeout=2)
                exited = True
            except (subprocess.TimeoutExpired, OSError, ValueError, RuntimeError):
                try:
                    exited = process.poll() is not None
                except (OSError, ValueError, RuntimeError):
                    exited = False
        cleanup_confirmed = exited
        # Don't close a pipe from another thread while it may be blocked in
        # native I/O. Unstarted workers' pipes are ours to close.
        for stream in (process.stdin, process.stdout):
            try:
                owner = next((w for w, pipe in workers if pipe is stream), None)
                if owner is not None and owner.ident is not None:
                    owner.join(2)
                    if owner.is_alive():
                        cleanup_confirmed = False
                        continue
                stream.close()
            except (OSError, ValueError, RuntimeError):
                cleanup_confirmed = False

    if "output_cap" in errors:
        primary = "output_cap"
    elif primary is None and (code != 0 or errors):
        primary = "tool_failed"
    if not cleanup_confirmed:
        raise FixtureError("tool_cleanup_unconfirmed", primary or "tool_failed")
    if primary is not None:
        raise FixtureError(primary)
    return bytes(output)


def tool_version(tool):
    raw = run_bounded((tool, "-version"), b"", INFO_CAP)
    # Return only the bounded build version token, not arbitrary tool output.
    match = re.match(rb"(?:ffmpeg|ffprobe) version ([A-Za-z0-9._+~-]{1,100})(?:\s|$)", raw)
    if not match:
        raise FixtureError("tool_version_unknown")
    return match.group(1).decode("ascii")


def available_encoders(ffmpeg):
    raw = run_bounded((ffmpeg, "-hide_banner", "-encoders"), b"", INFO_CAP)
    return set(re.findall(rb"(?m)^\s*V[A-Z.]{5}\s+(libx264|libx265)\s+", raw))


def main10_encoder_available(ffmpeg):
    raw = run_bounded((ffmpeg, "-hide_banner", "-h", "encoder=libx265"), b"", INFO_CAP)
    # A libx265 binary may be an 8-bit-only build. Lack of the exact advertised
    # input format is unavailable, rather than a failed generated round trip.
    formats = re.findall(rb"(?m)^[ \t]*Supported pixel formats:[ \t]+([^\r\n]+)", raw)
    return len(formats) == 1 and b"yuv420p10le" in formats[0].split()


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate key")
        result[key] = value
    return result


def codec_parameters(codec):
    # Keep CODECS limited to the public 8-bit registry used by annexb_fixture.
    # Main10 is separately opted into with lossless encoding to prove that even
    # the least significant bits survive the generated software round trip.
    if codec == "hevc10":
        encoder, _, options = CODECS["hevc"]
        return encoder, "Main 10", (options[0], options[1] + ":lossless=1"), "hevc", "main10", "yuv420p10le", 10
    encoder, profile, options = CODECS[codec]
    return encoder, profile, options, codec, "main", "yuv420p", 8


def validate_probe(raw, codec):
    """Exactly one video stream, native expected profile, sample format and tags."""
    try:
        _, profile, _, elementary, _, pixel_format, _ = codec_parameters(codec)
        report = json.loads(raw.decode("utf-8", errors="strict"), object_pairs_hook=unique_object)
        streams = report["streams"]
        if not isinstance(streams, list) or len(streams) != 1:
            raise ValueError
        stream = streams[0]
        expected = {"codec_name": elementary, "codec_type": "video", "profile": profile,
                    "width": WIDTH, "height": HEIGHT, "pix_fmt": pixel_format,
                    "color_range": "tv", "color_space": "bt709",
                    "color_transfer": "bt709", "color_primaries": "bt709"}
        if not isinstance(stream, dict) or any(
                type(stream.get(k)) is not type(v) or stream.get(k) != v for k, v in expected.items()):
            raise ValueError
    except (UnicodeError, ValueError, KeyError, TypeError, RecursionError):
        raise FixtureError("stream_metadata") from None
    return expected


def round_trip(ffmpeg, ffprobe, codec, encoders):
    encoder, _, options, elementary, profile_cli, pixel_format, bit_depth = codec_parameters(codec)
    if encoder.encode("ascii") not in encoders:
        raise FixtureError("encoder_unavailable")
    if bit_depth == 10 and not main10_encoder_available(ffmpeg):
        raise FixtureError("encoder_unavailable")
    raw = fixture(bit_depth)
    quality = ("-crf", "12") if bit_depth == 8 else ()
    # Tag input as well as output: changing an untagged raw input to BT.709
    # can insert a sample conversion, rather than only encode matching tags.
    encoded = run_bounded((ffmpeg, "-hide_banner", "-loglevel", "error", "-nostdin",
                           "-f", "rawvideo", "-pixel_format", pixel_format, "-video_size", f"{WIDTH}x{HEIGHT}",
                           "-framerate", str(FPS), "-color_range", "tv", "-colorspace", "bt709",
                           "-color_trc", "bt709", "-color_primaries", "bt709",
                           "-i", "pipe:0", "-map", "0:v:0", "-an",
                           "-c:v", encoder, "-threads", "1", "-preset", "medium", *quality,
                           "-profile:v", profile_cli, "-pix_fmt", pixel_format, "-color_range", "tv",
                           "-colorspace", "bt709", "-color_trc", "bt709", "-color_primaries", "bt709",
                           *options, "-frames:v", str(FRAMES), "-f", elementary, "pipe:1"),
                          raw, ENCODED_CAP)
    if not encoded:
        raise FixtureError("encoded_empty")
    probe = run_bounded((ffprobe, "-v", "error", "-f", elementary, "-i", "pipe:0",
                         "-show_entries", "stream=codec_name,codec_type,profile,width,height,pix_fmt,"
                                          "color_range,color_space,color_transfer,color_primaries",
                         "-of", "json"), encoded, INFO_CAP)
    metadata = validate_probe(probe, codec)
    # Explicit native software decoder, no hwaccel, no audio, no scaling/filter.
    # No -frames cap: extra decoded frames fail exact extent/cap.
    decoded = run_bounded((ffmpeg, "-hide_banner", "-loglevel", "error", "-nostdin",
                           "-hwaccel", "none", "-c:v", elementary, "-threads", "1",
                           "-f", elementary, "-i", "pipe:0", "-map", "0:v:0", "-an",
                           "-fps_mode", "passthrough", "-pix_fmt", pixel_format, "-f", "rawvideo", "pipe:1"),
                          encoded, len(raw))
    evidence = validate_decoded(decoded, bit_depth)
    if bit_depth == 10:
        evidence.update(bit_depth=10, sample_check="all_lossless")
    return {"status": "PASS", "encoder": encoder, **metadata, **evidence}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--codec", choices=("h264", "hevc", "both", "hevc10"), default="both")
    parser.add_argument("--ffmpeg", default="ffmpeg", help="explicit trusted local ffmpeg executable")
    parser.add_argument("--ffprobe", default="ffprobe", help="explicit trusted local ffprobe executable")
    args = parser.parse_args()
    selected = tuple(CODECS) if args.codec == "both" else (args.codec,)
    result = {"scope": "generated SDR CPU software fixture only", "results": {},
              "android_decoder": "UNKNOWN", "display_throughput": "UNKNOWN", "hdr": "NOT_TESTED"}
    try:
        result["ffmpeg_version"] = tool_version(args.ffmpeg)
        result["ffprobe_version"] = tool_version(args.ffprobe)
        encoders = available_encoders(args.ffmpeg)
    except FixtureError as error:
        result["preflight"] = error.report("UNAVAILABLE" if str(error) == "tool_unavailable" else "FAIL")
        print(json.dumps(result, indent=2))
        return 2
    for codec in selected:
        try:
            result["results"][codec] = round_trip(args.ffmpeg, args.ffprobe, codec, encoders)
        except FixtureError as error:
            status = "UNAVAILABLE" if str(error) in ("encoder_unavailable", "tool_unavailable") else "FAIL"
            result["results"][codec] = error.report(status)
            if str(error) == "tool_cleanup_unconfirmed":
                break  # never start another tool with uncertain prior cleanup
    print(json.dumps(result, indent=2))
    return 0 if all(row["status"] == "PASS" for row in result["results"].values()) else 1


if __name__ == "__main__":
    raise SystemExit(main())
