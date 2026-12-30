#!/usr/bin/env python3
"""Actual E2 offline CLI; fixed synthetic inputs, no device or pose access."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT=Path(__file__).resolve().parents[1]
CONSENT="--synthetic-preview"

class SeatedPreviewCliTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cxx=shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")
        if not cxx:raise unittest.SkipTest("local C++17 compiler unavailable")
        cls.tmp=tempfile.TemporaryDirectory(prefix="vrfusion-seated-preview-")
        cls.addClassCleanup(cls.tmp.cleanup)
        base=Path(cls.tmp.name)
        msvc=Path(cxx).stem.lower()=="cl"
        cls.exe=base/("seated_preview.exe" if msvc else "seated_preview")
        source=ROOT/"tools/diagnostics/seated_accessibility_preview_cli.cpp"
        if msvc:
            args=[cxx,"/nologo","/W4","/WX","/EHsc","/std:c++17","/utf-8","/O2",str(source),f"/Fe:{cls.exe}"]
        else:
            args=[cxx,"-std=c++17","-Wall","-Wextra","-Werror","-pedantic","-O2",str(source),"-o",str(cls.exe)]
        subprocess.run(args,cwd=base,capture_output=True,check=True,timeout=60)

    def invoke(self,data,args=(CONSENT,)):
        return subprocess.run([str(self.exe),*args],cwd=self.tmp.name,input=data,capture_output=True,timeout=4)

    def report(self,rows,ending="\n"):
        p=self.invoke((ending.join(rows)+ending).encode("ascii"))
        self.assertEqual(p.returncode,0,p.stderr)
        self.assertEqual(p.stderr,b"")
        self.assertEqual(p.stdout.count(b"\n"),1)
        result=json.loads(p.stdout)
        self.assertEqual(set(result),{"schema","advisory_only","provenance_verified","applies_offsets","events"})
        self.assertEqual(result["schema"],"seated_accessibility_preview_v1")
        self.assertIs(result["advisory_only"],True)
        self.assertIs(result["provenance_verified"],False)
        self.assertIs(result["applies_offsets"],False)
        self.assertEqual(len(result["events"]),len(rows))
        return result["events"],p.stdout

    @staticmethod
    def none(state):
        return {"state":state,"offset":None}

    @staticmethod
    def value(h,l):
        return {"state":"preview","offset":{"virtual_height_m":h,"virtual_lean_deg":l,"nonzero":bool(h or l)}}

    def test_literal_route_neutral_rearm_and_stale_ticket_oracle(self):
        rows=[
            "BEGIN 101 202 303 100 1",
            "SAMPLE 101 202 303 1 100 100 1 1 1 -1000 1000",
            "SAMPLE 101 202 303 2 110 110 1 1 1 79 -79",
            "SAMPLE 101 202 303 3 160 160 1 1 1 -1000 1000",
            "POLL 101 202 303 170 1 1",
            "RESET 101 202 303 180 1 1",
            "SAMPLE 101 202 303 4 190 190 1 1 1 -1000 1000",
            "SAMPLE 101 202 303 5 200 200 1 1 1 0 0",
            "SAMPLE 101 202 303 6 220 220 1 1 1 1000 -1000",
            "BEGIN 101 203 304 225 1",
            "SAMPLE 101 202 303 7 226 226 1 1 1 1000 1000",
            "SAMPLE 101 203 304 1 230 230 1 1 1 0 0",
            "SAMPLE 101 203 304 2 240 240 1 1 1 1000 1000",
            "REVOKE 101 202 303",
            "POLL 101 203 304 241 1 1",
            "POLL 101 203 304 242 1 0",
            "BEGIN 101 202 303 243 1",
            "BEGIN 101 202 305 244 1",
            "SAMPLE 101 202 305 1 244 244 1 1 1 0 0",
        ]
        expected=[self.none("await_neutral"),self.none("await_neutral"),self.value(0,0),
                  self.value(-.03,1.75),self.value(-.03,1.75),self.none("await_neutral"),
                  self.none("await_neutral"),self.value(0,0),self.value(.012,-.7),
                  self.none("await_neutral"),self.none("rejected"),self.value(0,0),
                  self.value(.006,.35),self.none("rejected"),self.value(.006,.35),
                  self.none("revoked"),self.none("rejected"),self.none("await_neutral"),self.value(0,0)]
        events,raw=self.report(rows)
        self.assertEqual(events,expected)
        self.assertEqual(self.report(rows)[1],raw)
        self.assertEqual(self.report(rows,"\r\n")[1],raw)
        for token in (b"101",b"202",b"303",b"304",b"305"):
            self.assertNotIn(token,raw)

    def test_fail_closed_scope_clock_staleness_and_current_opt_in(self):
        for final in (
            "SAMPLE 1 2 3 3 150 150 0 1 1 1000 1000",
            "SAMPLE 1 2 3 3 150 150 1 0 1 1000 1000",
            "SAMPLE 1 2 3 3 150 150 1 1 0 1000 1000",
            "SAMPLE 1 2 3 2 150 150 1 1 1 1000 1000",
            "SAMPLE 1 2 3 3 140 150 1 1 1 1000 1000",
            "SAMPLE 1 2 3 3 150 139 1 1 1 1000 1000",
            "SAMPLE 1 2 3 3 150 240 1 1 1 1000 1000",
            "POLL 1 2 3 240 1 1",
            "POLL 1 2 3 150 0 1",
            "RESET 1 2 3 150 1 0",
        ):
            with self.subTest(final=final):
                rows=["BEGIN 1 2 3 100 1","SAMPLE 1 2 3 1 100 100 1 1 1 0 0",
                      "SAMPLE 1 2 3 2 140 140 1 1 1 1000 1000",final,
                      "POLL 1 2 3 241 1 1","BEGIN 1 2 3 242 1","BEGIN 1 2 4 243 1"]
                events,_=self.report(rows)
                self.assertEqual(events[-4:], [self.none("revoked"),self.none("rejected"),
                                                 self.none("rejected"),self.none("await_neutral")])

    def test_parser_atomic_bounds_and_no_runtime_options(self):
        valid=b"BEGIN 1 2 3 100 1\n"
        for data in (b"",valid[:-1],valid+b"\n",valid+b"garbage\n",valid+b"\x1a",
                     valid+b"REVOKE 1 2 3\x00\n",valid+b"REVOKE 1 2 3\rX\n",
                     b"BEGIN 01 2 3 100 1\n",b"BEGIN 1 2 18446744073709551616 100 1\n",
                     b"BEGIN 1 2 3 100 true\n",b"BEGIN 1  2 3 100 1\n",b" BEGIN 1 2 3 100 1\n",
                     valid+b"SAMPLE 1 2 3 1 100 100 1 1 1 1001 0\n",
                     valid+b"SAMPLE 1 2 3 1 100 100 1 1 1 nan 0\n",
                     valid+b"SAMPLE 1 2 3 1 100 100 1 1 1 -0 0\n",
                     b"x"*193+b"\n",valid*129,b"x"*16385):
            with self.subTest(data=data[:60]):
                r=self.invoke(data)
                self.assertEqual(r.returncode,2)
                self.assertEqual(r.stdout,b"")
                self.assertEqual(r.stderr.strip(),b"invalid seated preview script")
        for args in ((),("--file","private"),(CONSENT,"--apply"),(CONSENT,"--port","1")):
            r=self.invoke(valid,args)
            self.assertEqual(r.returncode,2)
            self.assertEqual(r.stdout,b"")
        help_result=self.invoke(b"",("--help",))
        self.assertEqual(help_result.returncode,0)
        self.assertIn(b"no live input, pose, floor or settings writes",help_result.stdout)

if __name__=="__main__":unittest.main(verbosity=2)
