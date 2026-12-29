#!/usr/bin/env python3
"""Generate and verify a bounded closed-GOP CPU Annex-B test stream.

The source is a generated SDR BT.709 pattern, with one AUD and one VCL NAL
per access unit and a literal IDR carrying repeated parameter sets every GOP.
Only offline structure and software-decoded frame metadata/count are checked.
No phone, network streaming/pacing, actual FPS, HDR or physical display test.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import tempfile

from codec_fixture import (CODECS, ENCODED_CAP, INFO_CAP, FixtureError,
                           available_encoders, run_bounded, tool_version, unique_object)


RATES = (60, 90, 120)
SIZES = ("128x64", "320x160", "640x320", "1280x640")
SECONDS = tuple(range(1, 7))
START = re.compile(rb"\x00\x00(?:\x00)?\x01")
MAX_NALS_PER_AU = 16


def parameters(codec, size, rate, seconds):
    # Validate direct callers as well as argparse; no arbitrary filters/argv.
    if (not isinstance(codec, str) or codec not in CODECS or not isinstance(size, str) or size not in SIZES
            or type(rate) is not int or rate not in RATES
            or type(seconds) is not int or seconds not in SECONDS):
        raise FixtureError("fixture_arguments")
    # Match the production consumer's positive lround(rate / 4.0).
    # In particular the 90 Hz interval is 23, not integer-floor 22.
    return rate * seconds, (rate + 2) // 4


def nal_type(codec, payload):
    if codec == "h264":
        if len(payload) < 2 or payload[0] & 0x80:
            raise FixtureError("nal_header")
        kind = payload[0] & 31
        if kind not in (1, 5, 6, 7, 8, 9, 12):
            raise FixtureError("nal_type")
        # first_mb_in_slice == 0 is encoded as unsigned Exp-Golomb '1'.
        if kind in (1, 5) and (not payload[1] & 0x80 or (kind == 5 and not payload[0] & 0x60)):
            raise FixtureError("slice_header")
        return kind
    # This fixture is single-layer HEVC. Validate the forbidden, layer and
    # temporal-id bits, and admit only generated fixture NAL types.
    if (len(payload) < 3 or payload[0] & 0x81 or payload[1] & 0xf8
            or not payload[1] & 7):
        raise FixtureError("nal_header")
    kind = (payload[0] >> 1) & 63
    if kind not in (*range(10), 19, 20, 32, 33, 34, 35, 38, 39, 40):
        # In particular reject CRA (21), even if ffprobe marks it a keyframe.
        raise FixtureError("nal_type")
    if kind in (*range(10), 19, 20) and not payload[2] & 0x80:
        raise FixtureError("slice_header")
    return kind


def validate_annexb(encoded, codec, size, rate, seconds):
    """Return structural evidence and AUD-to-AUD byte lengths for replay.

    This is deliberately not a general H.26x parser. Accept only the fixture's
    narrow NAL set and exact GOP/AUD/VCL contract, not arbitrary bitstreams.
    Parameter-set presence is structural; ffprobe separately decodes frames.
    """
    frames, gop = parameters(codec, size, rate, seconds)
    if not isinstance(encoded, bytes) or not 0 < len(encoded) <= ENCODED_CAP:
        raise FixtureError("encoded_extent")
    aud = 9 if codec == "h264" else 35
    idrs = {5} if codec == "h264" else {19, 20}
    pictures = {1, 5} if codec == "h264" else {*range(10), 19, 20}
    headers = {7, 8} if codec == "h264" else {32, 33, 34}
    starts = iter(START.finditer(encoded))
    first = next(starts, None)
    if first is None or first.start() != 0:
        raise FixtureError("annexb_prefix")
    counts = []
    idr_frames = []
    kinds = []
    au_start = 0

    def finish(end):
        frame = len(counts)
        if frame >= frames or not kinds or kinds[0] != aud or kinds.count(aud) != 1:
            raise FixtureError("au_count")
        vcls = [(i, kind) for i, kind in enumerate(kinds) if kind in pictures]
        if len(vcls) != 1:
            raise FixtureError("au_vcl_count")
        position, picture = vcls[0]
        literal_idr = picture in idrs
        if literal_idr != (frame % gop == 0):
            raise FixtureError("idr_interval")
        if literal_idr and not headers.issubset(kinds[:position]):
            raise FixtureError("idr_headers")
        # Parameter sets after the VCL don't count as this IDR's configuration.
        if headers.intersection(kinds[position + 1:]):
            raise FixtureError("au_header_order")
        if literal_idr:
            idr_frames.append(frame)
        counts.append(end - au_start)

    current = first
    while current is not None:
        following = next(starts, None)
        end = following.start() if following is not None else len(encoded)
        # Limit the header/payload prefix slice; no retained duplicate of a
        # potentially large NAL. H.264 requires one byte past its header,
        # HEVC two header bytes plus at least one payload byte.
        kind = nal_type(codec, encoded[current.end():min(end, current.end() + 3)])
        if kind == aud and kinds:
            finish(current.start())
            kinds = []
            au_start = current.start()
        if not kinds and kind != aud:
            raise FixtureError("au_aud_first")
        if len(kinds) >= MAX_NALS_PER_AU:
            raise FixtureError("au_nal_cap")
        kinds.append(kind)
        current = following
    finish(len(encoded))
    if len(counts) != frames or len(idr_frames) < 2 or sum(counts) != len(encoded):
        raise FixtureError("au_count")
    return {"aud_access_units": len(counts), "literal_idr_frames_zero_based": idr_frames,
            "au_bytes": counts, "max_au_bytes": max(counts)}


def validate_frames(raw, codec, size, rate, seconds):
    frames, gop = parameters(codec, size, rate, seconds)
    width, height = map(int, size.split("x"))
    expected = {"codec_name": codec, "codec_type": "video", "profile": "Main",
                "width": width, "height": height, "pix_fmt": "yuv420p",
                "color_range": "tv", "color_space": "bt709",
                "color_transfer": "bt709", "color_primaries": "bt709"}
    try:
        if not isinstance(raw, bytes) or len(raw) > INFO_CAP:
            raise ValueError
        report = json.loads(raw.decode("utf-8", errors="strict"), object_pairs_hook=unique_object)
        streams, pictures = report["streams"], report["frames"]
        if not isinstance(streams, list) or len(streams) != 1:
            raise ValueError
        stream = streams[0]
        if not isinstance(stream, dict) or any(type(stream.get(k)) is not type(v)
                or stream.get(k) != v for k, v in expected.items()):
            raise ValueError
        if not isinstance(pictures, list) or len(pictures) != frames:
            raise ValueError
        for i, picture in enumerate(pictures):
            key = int(i % gop == 0)
            fields = {"media_type": "video", "stream_index": 0,
                      "key_frame": key, "pict_type": "I" if key else "P",
                      "width": width, "height": height, "pix_fmt": "yuv420p"}
            if not isinstance(picture, dict) or any(type(picture.get(k)) is not type(v)
                    or picture.get(k) != v for k, v in fields.items()):
                raise ValueError
    except (UnicodeError, ValueError, KeyError, TypeError, RecursionError):
        raise FixtureError("decoded_frame_metadata") from None
    return {**expected, "software_decoded_frames": frames, "b_frames": 0}


def generate(ffmpeg, ffprobe, codec, size, rate, seconds, encoders):
    frames, gop = parameters(codec, size, rate, seconds)
    encoder = CODECS[codec][0]
    if encoder.encode("ascii") not in encoders:
        raise FixtureError("encoder_unavailable")
    common = (f"aud=1:repeat-headers=1:open-gop=0:keyint={gop}:min-keyint={gop}:"
              "scenecut=0:bframes=0:slices=1:colorprim=bt709:transfer=bt709:colormatrix=bt709:")
    options = ("-x264-params", common + "cabac=1:range=tv") if codec == "h264" else (
        "-x265-params", common + "pools=none:frame-threads=1:log-level=error:range=limited")
    # Fixed local lavfi generator only; no paths/URLs or user command strings.
    # VBV budget keeps the six-second practical fixture under the existing
    # runner's 1 MiB output cap; the hard cap/time limit still wins on failure.
    encoded = run_bounded((ffmpeg, "-hide_banner", "-loglevel", "error", "-nostdin",
                           "-f", "lavfi", "-i", f"testsrc2=size={size}:rate={rate}",
                           "-map", "0:v:0", "-an", "-c:v", encoder, "-threads", "1",
                           "-preset", "ultrafast", "-crf", "25", "-maxrate", "800k",
                           "-bufsize", "400k", "-profile:v", "main", "-pix_fmt", "yuv420p",
                           "-color_range", "tv", "-colorspace", "bt709", "-color_trc", "bt709",
                           "-color_primaries", "bt709", *options, "-frames:v", str(frames),
                           "-f", codec, "pipe:1"), b"", ENCODED_CAP)
    structure = validate_annexb(encoded, codec, size, rate, seconds)
    # FFprobe -show_frames decodes the elementary stream with native CPU
    # decoders; compare exact frame count/types, never demuxer-derived FPS.
    probe = run_bounded((ffprobe, "-v", "error", "-threads", "1", "-f", codec, "-i", "pipe:0",
                         "-show_frames", "-show_entries",
                         "stream=codec_name,codec_type,profile,width,height,pix_fmt,color_range,"
                         "color_space,color_transfer,color_primaries:frame=media_type,stream_index,"
                         "key_frame,pict_type,width,height,pix_fmt", "-of", "json"), encoded, INFO_CAP)
    metadata = validate_frames(probe, codec, size, rate, seconds)
    return encoded, {"status": "PASS", "encoder": encoder, **metadata, **structure,
                     "sha256": hashlib.sha256(encoded).hexdigest(), "encoded_bytes": len(encoded),
                     "source_frames": frames, "requested_source_rate": rate,
                     "nominal_seconds": seconds, "gop_frames": gop,
                     "nominal_pacing_period_ns": {"numerator": 1_000_000_000,
                                                  "denominator": rate}}


def write_exclusive(path, data):
    """Publish verified bytes without overwriting an existing destination.

    Stage in the same directory, then hard-link the complete file exclusively.
    Unsupported filesystems fail closed; no destructive fallback or partial
    final name, assuming an ordinary local directory (not hostile races).
    """
    path = Path(path)
    temp = None
    problem = None
    try:
        with tempfile.NamedTemporaryFile(dir=path.parent, prefix=".vrfusion-annexb-",
                                         suffix=".tmp", delete=False) as stream:
            temp = Path(stream.name)
            if stream.write(data) != len(data):
                raise OSError
            stream.flush()
            os.fsync(stream.fileno())
        try:
            os.link(temp, path)
        except FileExistsError:
            # Only the final link can establish a destination collision.
            problem = "output_exists"
    except (OSError, ValueError, RuntimeError):
        problem = "output_failed"
    finally:
        if temp is not None:
            try:
                temp.unlink()
            except OSError:
                raise FixtureError("output_cleanup_unconfirmed", problem) from None
    if problem is not None:
        raise FixtureError(problem)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--codec", choices=tuple(CODECS), required=True)
    parser.add_argument("--size", choices=SIZES, default="128x64")
    parser.add_argument("--rate", type=int, choices=RATES, default=60)
    parser.add_argument("--seconds", type=int, choices=SECONDS, default=2)
    parser.add_argument("--output", type=Path, help="optional new local elementary-stream file (never overwrite)")
    parser.add_argument("--ffmpeg", default="ffmpeg", help="explicit trusted local ffmpeg executable")
    parser.add_argument("--ffprobe", default="ffprobe", help="explicit trusted local ffprobe executable")
    args = parser.parse_args()
    result = {"scope": "generated closed-GOP SDR CPU Annex-B fixture only",
              "android_decoder": "UNKNOWN", "stream_pacing": "NOT_TESTED",
              "actual_fps": "UNKNOWN", "physical_display": "UNKNOWN", "hdr": "NOT_TESTED"}
    try:
        result["ffmpeg_version"] = tool_version(args.ffmpeg)
        result["ffprobe_version"] = tool_version(args.ffprobe)
        encoders = available_encoders(args.ffmpeg)
        data, evidence = generate(args.ffmpeg, args.ffprobe, args.codec, args.size,
                                  args.rate, args.seconds, encoders)
        if args.output is not None:
            write_exclusive(args.output, data)
        result["result"] = {**evidence, "output_written": args.output is not None}
    except FixtureError as error:
        result["result"] = error.report("UNAVAILABLE" if str(error) in (
            "tool_unavailable", "encoder_unavailable") else "FAIL")
        if str(error) == "output_cleanup_unconfirmed":
            # Only temporary-name removal failed if publication had no prior error.
            result["result"]["output_written"] = error.primary is None
    print(json.dumps(result, indent=2))
    return 0 if result["result"]["status"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
