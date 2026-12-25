"""CPU-only actual HEVC/ffprobe verification of ST2094-40 App1 payload.
Requires FFmpeg with libx265 and zscale, ffprobe and NumPy; never opens NVENC.
All pictures are synthetic and temporary. No video or display session required.
"""
from __future__ import annotations
import argparse
from fractions import Fraction
from pathlib import Path
import re
import subprocess
import tempfile
import numpy as np
import stream


def run(ffmpeg: str, ffprobe: str, temp: Path):
    w = h = 100
    # 0.5% white, so literal 99th is black while the required 99.98th is white.
    frame = np.zeros((h, w, 4), dtype=np.uint8)
    frame[:, :, 3] = 255
    frame.reshape(-1, 4)[-50:, :3] = 255
    stats = stream.measure(frame.tobytes(), w, h, stride=1)
    assert stats.percentiles == (0, 0, 255, 0, 0, 0, 0, 0, 2030)
    base, hdr = temp / 'base.hevc', temp / 'hdr10plus.hevc'
    # Explicit software encoder and bounded tiny fixture; no real GPU or pipe.
    args = [ffmpeg, '-hide_banner', '-loglevel', 'error', '-nostdin', '-threads', '1',
            '-filter_threads', '1', '-f', 'rawvideo', '-pixel_format', 'rgba',
            '-video_size', f'{w}x{h}', '-framerate', '60', '-i', 'pipe:0',
            '-vf', stream.COLOR_FILTER, '-c:v', 'libx265', '-preset', 'ultrafast',
            '-pix_fmt', 'yuv420p10le', '-color_primaries', 'bt2020', '-color_trc',
            'smpte2084', '-colorspace', 'bt2020nc', '-color_range', 'tv',
            '-x265-params', 'pools=none:frame-threads=1:aud=1:repeat-headers=1:keyint=1:slices=1',
            '-frames:v', '1', '-f', 'hevc', str(base)]
    subprocess.run(args, input=frame.tobytes(), capture_output=True, check=True, timeout=30)
    hdr.write_bytes(stream.insert_sei(base.read_bytes(), stats))
    raw = subprocess.check_output([ffprobe, '-v', 'error', '-show_frames', '-of', 'json', str(hdr)], text=True, timeout=20)
    assert raw.count('HDR Dynamic Metadata SMPTE2094-40 (HDR10+)') == 1, raw
    # ffprobe's JSON emits repeated distribution/maxSCL property names. Parse
    # their ordered occurrences rather than json.loads silently discarding 8.
    labels = [int(x) for x in re.findall(r'"distribution_maxrgb_percentage"\s*:\s*"?(\d+)"?', raw)]
    values = [Fraction(x) for x in re.findall(r'"distribution_maxrgb_percentile"\s*:\s*"([0-9/]+)"', raw)]
    peaks = [Fraction(x) for x in re.findall(r'"maxscl"\s*:\s*"([0-9/]+)"', raw)]
    avg = re.search(r'"average_maxrgb"\s*:\s*"([0-9/]+)"', raw)
    fraction = re.search(r'"fraction_bright_pixels"\s*:\s*"([0-9/]+)"', raw)
    assert labels == list(stream.PERCENTILES), labels
    assert values == [Fraction(x, 100000) for x in stats.percentiles], values
    assert peaks == [Fraction(x, 100000) for x in stats.maxscl], peaks
    assert avg and Fraction(avg.group(1)) == Fraction(stats.average, 100000), raw
    assert fraction and Fraction(fraction.group(1)) == 0, raw
    def digest(path):
        output = subprocess.check_output([ffmpeg,'-v','error','-threads','1','-i',str(path),'-f','framemd5','-'],timeout=20)
        return [line for line in output.splitlines() if not line.startswith(b'#')]
    assert digest(base) == digest(hdr), 'metadata injection changed decoded pixels'
    print('FFprobe recognized one HDR10+ frame; labels:', labels)
    print('Wire distribution:', [int(x*100000) for x in values], 'MaxSCL:', stats.maxscl, 'Average:', stats.average, 'FBP:', stats.fraction)
    print('CPU-decoded frame hashes identical; no GPU encoder used.')


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--ffmpeg', default='ffmpeg')
    p.add_argument('--ffprobe', default='ffprobe')
    a=p.parse_args()
    with tempfile.TemporaryDirectory(prefix='vrfusion-hdr10plus-cpu-metadata-') as td:
        run(a.ffmpeg,a.ffprobe,Path(td))

if __name__ == '__main__':main()
