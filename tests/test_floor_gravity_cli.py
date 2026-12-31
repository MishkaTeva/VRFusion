#!/usr/bin/env python3
"""Actual portable F2 CLI, with independent synthetic vector evidence only."""
import json
import math
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT=Path(__file__).resolve().parents[1]
HEADER="VRFUSION_FLOOR_GRAVITY_V1"
CONSENT="--independent-same-frame-vectors"


def encode(floor=("0","1","0"),up=("0","1","0"),ending="\n",terminated=True):
    return (ending.join((HEADER,"floor_normal "+" ".join(floor),"imu_up "+" ".join(up)))+
            (ending if terminated else "")).encode("ascii")


class FloorGravityCliTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cxx=shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")
        if not cxx:
            raise unittest.SkipTest("local C++17 compiler unavailable")
        cls.tmp=tempfile.TemporaryDirectory(prefix="vrfusion-floor-gravity-cli-")
        cls.addClassCleanup(cls.tmp.cleanup)
        base=Path(cls.tmp.name)
        msvc=Path(cxx).stem.lower()=="cl"
        cls.exe=base/("floor_gravity_cli.exe" if msvc else "floor_gravity_cli")
        source=ROOT/"tools/diagnostics/floor_gravity_cli.cpp"
        if msvc:
            args=[cxx,"/nologo","/W4","/WX","/EHsc","/std:c++17","/utf-8","/O2",str(source),f"/Fe:{cls.exe}"]
        else:
            args=[cxx,"-std=c++17","-Wall","-Wextra","-Werror","-pedantic","-O2",str(source),"-o",str(cls.exe)]
        subprocess.run(args,cwd=base,capture_output=True,check=True,timeout=60)

    def invoke(self,data,args=(CONSENT,)):
        result=subprocess.run([str(self.exe),*args],cwd=self.tmp.name,input=data,capture_output=True,timeout=3)
        self.assertEqual(result.stderr,b"")
        self.assertEqual(result.stdout.count(b"\n"),1)
        report=json.loads(result.stdout)
        self.assertEqual(set(report),{"scope","status","angle_deg","provenance_verified","mutatesSavedFloor"})
        self.assertEqual(report["scope"],"explicit_independent_same_frame")
        self.assertIs(report["provenance_verified"],False)
        self.assertIs(report["mutatesSavedFloor"],False)
        return result.returncode,report

    def valid(self,data,status,angle):
        code,report=self.invoke(data)
        self.assertEqual(code,0 if status=="CONSISTENT" else 1)
        self.assertEqual(report["status"],status)
        self.assertIs(type(report["angle_deg"]) in (int,float),True)
        self.assertTrue(math.isfinite(report["angle_deg"]))
        self.assertAlmostEqual(report["angle_deg"],angle,places=10)

    def invalid(self,data,status="INVALID_INPUT",args=(CONSENT,)):
        code,report=self.invoke(data,args)
        self.assertEqual(code,2)
        self.assertEqual(report["status"],status)
        self.assertIsNone(report["angle_deg"])

    def test_explicit_opt_in_and_help(self):
        for args in ((),("--file","private_path"),("--warning-deg","20"),(CONSENT,"--save"),("unrecognized",)):
            with self.subTest(args=args):
                self.invalid(encode(),"INVALID_USAGE",args)
        result=subprocess.run([str(self.exe),"--help"],capture_output=True,timeout=3)
        self.assertEqual(result.returncode,0)
        self.assertIn(b"independently measured",result.stdout)
        self.assertIn(b"same physical coordinate frame",result.stdout)
        self.assertIn(b"UP (opposite gravity-down)",result.stdout)
        self.assertIn(b"Do not apply automatically",result.stdout)

    def test_consistent_warning_and_critical_vectors(self):
        self.valid(encode(),"CONSISTENT",0)
        self.valid(encode(("1","1","0")),"CRITICAL_DISCREPANCY",45)
        for degrees,status in ((1,"CONSISTENT"),(5,"WARNING_SKEW"),(10,"CRITICAL_DISCREPANCY")):
            angle=math.radians(degrees)
            floor=tuple(map(repr,(math.sin(angle),math.cos(angle),0.0)))
            self.valid(encode(floor),status,degrees)
        self.valid(encode(("0","-1","0")),"CRITICAL_DISCREPANCY",180)
        self.valid(encode(("1","0","0")),"CRITICAL_DISCREPANCY",90)
        self.valid(encode(("1","0","0"),up=("2","0","0"),ending="\r\n"),"CONSISTENT",0)

    def test_fixed_threshold_boundaries(self):
        # Samples on both sides, plus representable decimal direction very
        # near each inclusive threshold. max_digits10 output preserves the
        # helper's actual floating-point comparison at the numerical boundary.
        for degrees,status in ((2.999,"CONSISTENT"),(3.001,"WARNING_SKEW"),
                               (7.999,"WARNING_SKEW"),(8.001,"CRITICAL_DISCREPANCY")):
            floor=(repr(math.tan(math.radians(degrees))),"1","0")
            self.valid(encode(floor),status,degrees)
        for degrees,x in ((3.0,"0.0524077792830412"),(8.0,"0.14054083470239143")):
            code,report=self.invoke(encode((x,"1","0")))
            angle=report["angle_deg"]
            self.assertAlmostEqual(angle,degrees,places=12)
            status=("CRITICAL_DISCREPANCY" if angle>=8.0 else
                    "WARNING_SKEW" if angle>=3.0 else "CONSISTENT")
            self.assertEqual(report["status"],status)
            self.assertEqual(code,0 if status=="CONSISTENT" else 1)

    def test_decimal_grammar_and_huge_finite(self):
        self.valid(encode(("+0.","+1E+0","-.0"),up=("0","1.000e0","-0")),"CONSISTENT",0)
        self.valid(encode((".5","0.5","0")),"CRITICAL_DISCREPANCY",45)
        self.valid(encode(("1e308","1e308","0"),up=("0","1e308","0")),"CRITICAL_DISCREPANCY",45)
        self.valid(encode(("1e-300","1","0")),"CONSISTENT",0)
        for bad in ("NaN","nan","Inf","-infinity","1e9999","1e-9999","0x1p0","1,0",
                    "1x","--1","+","-",".","1e","1e+","1e-","1.2.3","1"+"0"*48):
            with self.subTest(bad=bad):
                self.invalid(encode((bad,"1","0")))
                self.invalid(encode(up=("0",bad,"0")))

    def test_zero_and_degenerate_vectors(self):
        for bad in (("0","0","0"),("-0","+0","-0.0"),("1e-5","1e-5","1e-5")):
            with self.subTest(bad=bad):
                self.invalid(encode(bad))
                self.invalid(encode(up=bad))
        self.valid(encode(("0","0.0001","0")),"CONSISTENT",0)

    def test_strict_framing_and_no_partial_reports(self):
        data=encode()
        cases=(b"",b"\xef\xbb\xbf"+data,data.replace(b"_V1",b"_V2"),encode(terminated=False),
               data+b"\n",data+b"x",data+b"\x1a",data[:-1]+b"\r",
               data.replace(b"floor_normal",b"imu_up"),data.replace(b"imu_up",b"floor_normal"),
               data.replace(b"imu_up 0 1 0",b"imu_up 0 1"),data.replace(b"imu_up 0 1 0",b"imu_up 0 1 0 0"),
               data.replace(b"imu_up 0",b" imu_up 0"),data.replace(b"imu_up 0",b"imu_up  0"),
               data.replace(b"imu_up 0",b"imu_up\t0"),data.replace(b"imu_up 0",b"imu_up\r0"),
               data.replace(b"imu_up 0",b"imu_up \x000"),data.replace(b"imu_up 0",b"imu_up \x1a0"),
               data.replace(b"imu_up 0",b"imu_up \xff0"),data.replace(b"imu_up 0 1 0",b"imu_up 0 1 0 "),
               data.replace(b"imu_up 0",b"imu_up private_path"),data.replace(b"imu_up 0",b"imu_up "+b"1"*193),
               data.replace(b"imu_up 0",b"imu_up "+b"1"*200000))
        for bad in cases:
            with self.subTest(length=len(bad),prefix=bad[:40]):
                self.invalid(bad)


class FloorGravityDesktopTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        rustc=shutil.which("rustc")
        if not rustc:
            raise unittest.SkipTest("rustc unavailable")
        cls.tmp=tempfile.TemporaryDirectory(prefix="vrfusion-floor-gravity-desktop-")
        cls.addClassCleanup(cls.tmp.cleanup)
        base=Path(cls.tmp.name)
        cls.exe=base/("floor_gravity_desktop.exe" if __import__("os").name=="nt" else "floor_gravity_desktop")
        src=base/"harness.rs"
        src.write_text('''#![allow(dead_code)]
#[path = "{manual}"] mod manual_measurements;
#[path = "{floor}"] mod floor_fit_manual;
#[path = "{gravity}"] mod floor_gravity_manual;
use std::io::Read;
fn main() {{
    let mut raw = String::new();
    if std::io::stdin().take(67001).read_to_string(&mut raw).is_err() {{println!("Invalid");return;}}
    match floor_gravity_manual::fit(&raw,None) {{ Ok(f)=>println!("{{:?}} {{:.15}}",f.status,f.angle_deg), Err(e)=>println!("{{:?}}",e) }}
}}
'''.format(manual=(ROOT/"vrfusion_ui/src/manual_measurements.rs").as_posix(),floor=(ROOT/"vrfusion_ui/src/floor_fit_manual.rs").as_posix(),gravity=(ROOT/"vrfusion_ui/src/floor_gravity_manual.rs").as_posix()),encoding="ascii")
        subprocess.run([rustc,"--edition=2021","-Dwarnings",str(src),"-o",str(cls.exe)],cwd=base,capture_output=True,check=True,timeout=60)

    def invoke(self,data):
        r=subprocess.run([str(self.exe)],input=data,capture_output=True,check=True,timeout=3)
        self.assertEqual(r.stderr,b"")
        return r.stdout.decode().split()

    def test_signed_angles_scale_and_thresholds(self):
        # Analytic orthonormal pair in a non-axis-aligned basis; no solver reuse.
        for deg in (0,.001,2.999,3.001,7.999,8.001,45,90,135,179.999,180):
            c,s=math.cos(math.radians(deg)), math.sin(math.radians(deg))
            up=(1/math.sqrt(3),1/math.sqrt(3),1/math.sqrt(3))
            perpendicular=(1/math.sqrt(2),-1/math.sqrt(2),0)
            n=tuple(c*a+s*b for a,b in zip(up,perpendicular))
            for scale in (.001,1,1e308):
                with self.subTest(deg=deg,scale=scale):
                    result=self.invoke(encode(tuple(repr(x*scale) for x in n),tuple(repr(x*scale) for x in up),ending="\r\n"))
                    self.assertEqual(result[0],"Critical" if deg>=8 else "Warning" if deg>=3 else "Consistent")
                    self.assertAlmostEqual(float(result[1]),deg,places=10)
        for x,deg in (('0.0524077792830412',3),('0.14054083470239143',8)):
            status,angle=self.invoke(encode((x,"1","0")));angle=float(angle)
            self.assertAlmostEqual(angle,deg,places=12)
            self.assertEqual(status,"Critical" if angle>=8 else "Warning" if angle>=3 else "Consistent")

    def test_invalid_is_not_consistent(self):
        data=encode()
        for bad in (b"",data[:-1],data+b"\n",data.replace(b"floor_normal",b"imu_up"),data.replace(b"imu_up 0",b"imu_up  0"),data.replace(b"imu_up 0",b"imu_up \xff"),encode(("0","0","0")),encode(up=("1e-5","1e-5","1e-5")),encode(("NaN","1","0")),encode(("1e-9999","1","0"))):
            self.assertEqual(self.invoke(bad),["Invalid"])


if __name__=="__main__":
    unittest.main()
