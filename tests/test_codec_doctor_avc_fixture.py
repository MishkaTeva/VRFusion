#!/usr/bin/env python3
"""Read pinned original source-only AVC bytes and independently verify them.

Generation provenance: codec_fixture.fixture(), FFmpeg 7.1.6 libx264,
128x64 yuv420p 10fps, Main CRF12 medium threads=1, BT.709 limited input/output,
cabac=1:bframes=0:keyint=1:min-keyint=1:scenecut=0:aud=1:repeat-headers=1:
slices=1:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=tv.
Remove only NAL type 6 encoder user-data SEI from original AUD-to-AUD stream.
These immutable bytes are not rebuilt when the APK is compiled.
"""
import hashlib
from pathlib import Path
import re
import shutil
import sys
import unittest

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/"tools"/"diagnostics"))
import codec_fixture as oracle

SOURCE=ROOT/"app_src"/"com"/"vrfusion"/"tracker"/"CodecDoctorAvcFixture.java"
EXPECTED_SHA="7c2cfe6cdeb5b36595e2de8f9f54dba17b81581fadf2b9a7335811f3d745ec46"
START=re.compile(rb"\x00\x00(?:\x00)?\x01")


def read_pinned():
    text=SOURCE.read_text(encoding="utf-8")
    match=re.search(r'private static final String STREAM_HEX\s*=\s*((?:"[0-9a-f]+"\s*\+\s*)*"[0-9a-f]+")\s*;',text)
    if not match:
        raise AssertionError("bounded literal missing")
    joined="".join(re.findall(r'"([0-9a-f]+)"',match.group(1)))
    if len(joined)!=1676:
        raise AssertionError("literal extent")
    return text,bytes.fromhex(joined)


def parse_access_units(stream):
    starts=list(START.finditer(stream))
    if not starts or starts[0].start()!=0 or len(starts)!=20:
        raise AssertionError("exact Annex-B structure")
    units=[]
    for i,match in enumerate(starts):
        end=starts[i+1].start() if i+1<len(starts) else len(stream)
        if end-match.end()<2:
            raise AssertionError("short NAL")
        header=stream[match.end()]
        if header&0x80:
            raise AssertionError("forbidden bit")
        kind=header&31
        if kind==9:
            units.append([])
        if not units:
            raise AssertionError("AUD must start access unit")
        if kind==5 and (not header&0x60 or not stream[match.end()+1]&0x80):
            raise AssertionError("not a literal first-slice IDR")
        units[-1].append((kind,stream[match.start():end]))
    return units


class CodecDoctorAvcFixtureTest(unittest.TestCase):
    def test_exact_pinned_structure(self):
        text,stream=read_pinned()
        self.assertEqual(len(stream),838)
        self.assertEqual(hashlib.sha256(stream).hexdigest(),EXPECTED_SHA)
        self.assertIn('SHA256="'+EXPECTED_SHA+'"',text)
        units=parse_access_units(stream)
        self.assertEqual(len(units),oracle.FRAMES)
        self.assertEqual([sum(len(nal) for _,nal in au) for au in units],[175,166,166,165,166])
        self.assertIn("AU_BYTES={175,166,166,165,166}",text)
        for au in units:
            self.assertEqual([kind for kind,_ in au],[9,7,8,5])
            self.assertEqual(au[1][1],units[0][1][1])
            self.assertEqual(au[2][1],units[0][2][1])
        self.assertEqual([len(nal) for _,nal in units[0]][:3],[6,28,9])
        self.assertIn("SPS_OFFSET=6, SPS_BYTES=28, PPS_OFFSET=34, PPS_BYTES=9",text)

    def test_oracle_and_manifest_match_independent_source(self):
        text,_=read_pinned()
        level_block=re.search(r"private static final int\[\]\[\] LEVELS\s*=\s*\{(.*?)\};",text,re.S)
        self.assertIsNotNone(level_block)
        levels=tuple(tuple(map(int,row.split(","))) for row in re.findall(r"\{([0-9,]+)\}",level_block.group(1)))
        self.assertEqual(levels,oracle.LEVELS)
        self.assertEqual((oracle.WIDTH,oracle.HEIGHT,oracle.FRAMES,oracle.FPS),(128,64,5,10))
        self.assertEqual(oracle.TOLERANCE,5)
        self.assertIn("WIDTH=128, HEIGHT=64, FRAME_COUNT=5, SOURCE_FPS=10",text)
        self.assertIn("SAMPLES_PER_FRAME=24, TOLERANCE=5",text)
        self.assertIn("PTS_STEP_US=100_000L",text)
        # 24 independent center samples per frame, in Y/U/V plane units.
        raw=oracle.fixture()
        for frame in range(oracle.FRAMES):
            base=frame*oracle.FRAME_BYTES
            for plane in range(3):
                width,height,block=oracle.plane_size(plane)
                for patch in range(8):
                    x=(patch%4)*block+block//2
                    y=(patch//4)*block+block//2
                    self.assertEqual(raw[base+y*width+x],oracle.patch_value(frame,plane,patch))
                base+=width*height

    def test_actual_local_software_decode_matches_independent_source(self):
        ffmpeg,ffprobe=shutil.which("ffmpeg"),shutil.which("ffprobe")
        if not ffmpeg or not ffprobe:
            self.skipTest("local FFmpeg/ffprobe unavailable; pinned stream decode not verified")
        _,stream=read_pinned()
        metadata=oracle.run_bounded((ffprobe,"-v","error","-f","h264","-i","pipe:0",
                "-show_entries","stream=codec_name,codec_type,profile,width,height,pix_fmt,color_range,"
                "color_space,color_transfer,color_primaries","-of","json"),stream,oracle.INFO_CAP)
        oracle.validate_probe(metadata,"h264")
        decoded=oracle.run_bounded((ffmpeg,"-hide_banner","-loglevel","error","-nostdin",
                "-hwaccel","none","-c:v","h264","-threads","1","-f","h264","-i","pipe:0",
                "-map","0:v:0","-an","-fps_mode","passthrough","-pix_fmt","yuv420p",
                "-f","rawvideo","pipe:1"),stream,oracle.FRAME_BYTES*oracle.FRAMES)
        report=oracle.validate_decoded(decoded)
        self.assertEqual(report["frames"],5)
        self.assertEqual(report["checked_samples"],15360)
        self.assertLessEqual(report["max_abs_error_code"],oracle.TOLERANCE)


if __name__=="__main__":
    unittest.main()
