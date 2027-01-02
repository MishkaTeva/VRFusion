#!/usr/bin/env python3
"""Actual portable explicit-input CLI fixture; independent synthetic marker oracle."""
import json
import math
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT=Path(__file__).resolve().parents[1]
HEADER="VRFUSION_NECK_FIT_V1"
CONSENT="--independent-marker-model"
COMPARE_HEADER="VRFUSION_NECK_COMPARE_V1"
COMPARE="--compare-fixed-offsets"


def qmul(a,b):
    w,x,y,z=a
    v,i,j,k=b
    return (w*v-x*i-y*j-z*k,w*i+x*v+y*k-z*j,
            w*j-x*k+y*v+z*i,w*k+x*j-y*i+z*v)


def rows(offset=.09,count=9,world=False,sign=False,flat=False):
    pivot=(1.2,1.4,-2.1)
    torso=(1.2,.9,-2.1)
    angles=[(yaw,pitch) for yaw in (0,-.5,.5) for pitch in (0,-.5,.5)]
    def transform(p):
        c,s=math.cos(.7),math.sin(.7)
        return (45+c*p[0]+s*p[2],-30+p[1],70-s*p[0]+c*p[2])
    output=[]
    for i in range(count):
        yaw,pitch=(0,0) if flat else angles[i%len(angles)]
        # Independent analytic matrix marker and quaternion, not driver pose.
        yy=min(.03,1.5*offset)
        zz=-offset
        py=math.cos(pitch)*yy-math.sin(pitch)*zz
        pz=math.sin(pitch)*yy+math.cos(pitch)*zz
        eye=(pivot[0]+math.sin(yaw)*pz,pivot[1]+py,pivot[2]+math.cos(yaw)*pz)
        cy,sy=math.cos(yaw/2),math.sin(yaw/2)
        cp,sp=math.cos(pitch/2),math.sin(pitch/2)
        q=(cy*cp,cy*sp,sy*cp,-sy*sp)
        if world:
            eye=transform(eye)
            q=qmul((math.cos(.35),0,math.sin(.35),0),q)
        if sign and i%2:
            q=tuple(-v for v in q)
        values=(7,1000+10000*i,*eye,*(transform(torso) if world else torso),*q)
        output.append([str(v) if isinstance(v,int) else format(v,".16g") for v in values])
    return output


def encode(data, ending="\n", terminated=True):
    return (ending.join([HEADER]+[" ".join(row) for row in data])+(ending if terminated else "")).encode("ascii")


def encode_comparison(data,saved,draft,ending="\n",terminated=True):
    return (ending.join([COMPARE_HEADER,f"OFFSETS_M {saved} {draft}"]+
                         [" ".join(row) for row in data])+(ending if terminated else "")).encode("ascii")


def model_residual(actual,offset,world=False):
    predicted=rows(offset,count=len(actual),world=world)
    differences=[[float(a[k])-float(p[k]) for k in (2,3,4)] for a,p in zip(actual,predicted)]
    mean=[sum(v[k] for v in differences)/len(differences) for k in range(3)]
    residual=[math.sqrt(sum((v[k]-mean[k])**2 for k in range(3))) for v in differences]
    rms=math.sqrt(sum(x*x for x in residual)/len(residual))
    return rms,max(residual),rms<=.004 and max(residual)<=.010


class NeckOffsetCliTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cxx=shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")
        if not cxx:
            raise unittest.SkipTest("local C++17 compiler unavailable")
        cls.tmp=tempfile.TemporaryDirectory(prefix="vrfusion-neck-fit-cli-")
        cls.addClassCleanup(cls.tmp.cleanup)
        base=Path(cls.tmp.name)
        cls.exe=base/("neck_offset_cli.exe" if Path(cxx).stem.lower()=="cl" else "neck_offset_cli")
        source=ROOT/"tools/diagnostics/neck_offset_cli.cpp"
        if Path(cxx).stem.lower()=="cl":
            args=[cxx,"/nologo","/W4","/WX","/EHsc","/std:c++17","/utf-8","/O2",str(source),f"/Fe:{cls.exe}"]
        else:
            args=[cxx,"-std=c++17","-Wall","-Wextra","-Werror","-pedantic","-O2",str(source),"-o",str(cls.exe)]
        subprocess.run(args,cwd=base,capture_output=True,check=True,timeout=60)

    def invoke(self,data,args=(CONSENT,)):
        result=subprocess.run([str(self.exe),*args],input=data,capture_output=True,timeout=3)
        self.assertEqual(result.stderr,b"")
        report=json.loads(result.stdout)
        self.assertEqual(report["scope"],"explicit_independent_marker_model")
        self.assertIs(report["provenance_verified"],False)
        self.assertIs(report["calibration_applied"],False)
        self.assertNotIn("pivot",result.stdout.decode())
        return result.returncode,report

    def accepted(self,data,offset):
        code,report=self.invoke(data)
        self.assertEqual(code,0)
        self.assertEqual(report["status"],"ACCEPTED")
        self.assertEqual(set(report),{"scope","status","provenance_verified","calibration_applied",
                                      "neck_offset_m","neck_offset_cm","rms_residual_m","max_residual_m",
                                      "predictor_rms","torso_span_m"})
        self.assertAlmostEqual(report["neck_offset_m"],offset,places=8)
        self.assertAlmostEqual(report["neck_offset_cm"],offset*100,places=6)
        self.assertLess(report["rms_residual_m"],1e-8)
        self.assertLess(report["max_residual_m"],1e-8)
        self.assertGreaterEqual(report["predictor_rms"],.20)
        self.assertLess(report["torso_span_m"],1e-8)

    def refused(self,data,status="INVALID_INPUT",exit_code=2,args=(CONSENT,)):
        code,report=self.invoke(data,args)
        self.assertEqual(code,exit_code)
        self.assertEqual(report["status"],status)
        self.assertEqual(set(report),{"scope","status","provenance_verified","calibration_applied"})

    def test_explicit_opt_in_and_help(self):
        for args in ((),("--file","private_path"),("unrecognized",)):
            self.refused(encode(rows()),"INVALID_USAGE",args=args)
        result=subprocess.run([str(self.exe),"--help"],capture_output=True,timeout=3)
        self.assertEqual(result.returncode,0)
        self.assertIn(b"independently measured",result.stdout)
        self.assertIn(b"VRFusion-generated eye position (circular)",result.stdout)
        self.assertIn(b"Do not apply automatically",result.stdout)

    def test_real_model_branches_sign_and_world_transform(self):
        for d in (0,.005,.019,.02,.021,.09,.18,.25):
            with self.subTest(d=d):
                self.accepted(encode(rows(d)),d)
        self.accepted(encode(rows(.125,world=True,sign=True),ending="\r\n"),.125)

    def test_exact_sample_bounds(self):
        self.refused(encode(rows(count=7)))
        self.accepted(encode(rows(count=8)),.09)
        self.accepted(encode(rows(count=256)),.09)
        self.refused(encode(rows(count=257)))

    def test_strict_framing_size_ascii_and_no_echo(self):
        valid=encode(rows())
        for data in (b"",b"VRFUSION_NECK_FIT_V2\n"+valid.split(b"\n",1)[1],
                     encode(rows(),terminated=False),valid+b"\n",
                     valid.replace(b"7 1000",b"7  1000",1),
                     valid.replace(b"7 1000",b"7\t1000",1),
                     valid.replace(b"7 1000",b"7\x001000",1),
                     valid.replace(b"7 1000",b"7\x1a1000",1),
                     valid.replace(b"7 1000",b"7\xff1000",1),
                     valid.replace(b"7 1000",b" 7 1000",1),
                     valid.replace(b"7 1000",b"7 1000 private_path",1),
                     HEADER.encode()+b"\n"+b"1"*513+b"\n",
                     HEADER.encode()+b"\n"+b"1"*200000):
            with self.subTest(length=len(data)):
                self.refused(data)

    def test_numeric_arity_epoch_time_and_unit_quaternion(self):
        for index,bad in ((0,"0"),(0,"07"),(0,"8"),(1,"0"),(1,"1000"),
                          (1,"18446744073709551616"),(2,"NaN"),(2,"inf"),(2,"1e9999"),
                          (2,"1e-9999"),(2,"1,0"),(2,"0x1p0"),(2,"1001"),
                          (2,"1."+"0"*48),(8,"2"),(8,"nan")):
            data=rows()
            data[1][index]=bad
            with self.subTest(index=index,bad=bad):
                self.refused(encode(data))
        for transform in (lambda row:row[:-1],lambda row:row+["0"]):
            data=rows()
            data[1]=transform(data[1])
            self.refused(encode(data))

    def test_fit_refusal_distinct_from_invalid_input(self):
        self.refused(encode(rows(flat=True)),"INSUFFICIENT_EXCITATION",1)
        data=rows()
        data[4][3]=str(float(data[4][3])+.05)
        self.refused(encode(data),"RESIDUAL_TOO_HIGH",1)
        data=rows()
        data[1][5]=str(float(data[1][5])+.04)
        self.refused(encode(data),"MOVING_TORSO",1)
        self.refused(encode(rows(.251)),"OUT_OF_RANGE",1)


    def compare(self,data,status="COMPARISON_READY",exit_code=0):
        result=subprocess.run([str(self.exe),CONSENT,COMPARE],input=data,capture_output=True,timeout=3)
        self.assertEqual(result.returncode,exit_code)
        self.assertEqual(result.stderr,b"")
        report=json.loads(result.stdout)
        self.assertEqual(report["scope"],"explicit_independent_marker_fixed_offsets")
        self.assertEqual(report["status"],status)
        for key in ("provenance_verified","calibration_applied","offsets_refit"):
            self.assertIs(report[key],False)
        keys={"scope","status","provenance_verified","calibration_applied","offsets_refit"}
        if status=="COMPARISON_READY":
            keys.update({"saved_rms_residual_m","saved_max_residual_m","saved_passes_model_limits",
                         "draft_rms_residual_m","draft_max_residual_m","draft_passes_model_limits",
                         "draft_minus_saved_rms_m","draft_minus_saved_max_m"})
        self.assertEqual(set(report),keys)
        return report

    def test_compare_fixed_offsets_analytic_oracle(self):
        for true_d,saved,draft in ((0,0,.09),(.019,.019,.02),(.02,.019,.02),(.021,.02,.021),
                                    (.09,.18,.09),(.18,.18,.09),(.25,.25,0),(.09,.18,.25)):
            for world in (False,True):
                for count in (8,9,256):
                    with self.subTest(true_d=true_d,saved=saved,draft=draft,world=world,count=count):
                        samples=rows(true_d,count=count,world=world,sign=True)
                        # Small deterministic error avoids trivial zero-only tests.
                        samples[3][2]=str(float(samples[3][2])+.0002)
                        r=self.compare(encode_comparison(samples,saved,draft,ending="\r\n" if world else "\n"))
                        a=model_residual(samples,saved,world)
                        b=model_residual(samples,draft,world)
                        for label,expected in (("saved",a),("draft",b)):
                            self.assertAlmostEqual(r[label+"_rms_residual_m"],expected[0],places=9)
                            self.assertAlmostEqual(r[label+"_max_residual_m"],expected[1],places=9)
                            self.assertIs(r[label+"_passes_model_limits"],expected[2])
                        self.assertAlmostEqual(r["draft_minus_saved_rms_m"],b[0]-a[0],places=9)
                        self.assertAlmostEqual(r["draft_minus_saved_max_m"],b[1]-a[1],places=9)

    def test_compare_no_automatic_winner_and_dual_residual_limits(self):
        same=self.compare(encode_comparison(rows(.09),.18,.18))
        self.assertEqual(same["draft_minus_saved_rms_m"],0)
        self.assertEqual(same["draft_minus_saved_max_m"],0)
        self.assertIs(same["saved_passes_model_limits"],False)
        self.assertIs(same["draft_passes_model_limits"],False)
        data=rows(.09)
        data[4][3]=str(float(data[4][3])+.012)
        spike=self.compare(encode_comparison(data,.09,.09))
        self.assertLess(spike["saved_rms_residual_m"],.004)
        self.assertGreater(spike["saved_max_residual_m"],.010)
        self.assertIs(spike["saved_passes_model_limits"],False)
        self.assertIs(spike["draft_passes_model_limits"],False)

    def test_compare_strict_whole_sweep_and_consent(self):
        valid=encode_comparison(rows(),.09,.18)
        for args in ((COMPARE,), (COMPARE,CONSENT), (CONSENT,COMPARE,"--apply")):
            self.refused(valid,"INVALID_USAGE",args=args)
        self.refused(valid)
        for raw in (encode(rows()),valid[:-1],valid+b"\n",valid.replace(b"OFFSETS_M ",b"OFFSETS_M  "),
                    valid.replace(b"OFFSETS_M ",b"OFFSET_M "),valid.replace(b".09",b"NaN",1),
                    valid.replace(b"0.09",b"1e-9999",1),valid.replace(b"0.18",b"inf",1),
                    valid.replace(b"OFFSETS_M 0.09 0.18",b"OFFSETS_M 0.09 0.18 0.2"),
                    valid.replace(b"7 1000",b"7\x1a1000",1),encode_comparison(rows(count=7),.09,.18),
                    encode_comparison(rows(count=257),.09,.18)):
            self.compare(raw,"INVALID_INPUT",2)
        for a,b in ((-.001,.09),(.09,.251)):
            self.compare(encode_comparison(rows(),a,b),"OUT_OF_RANGE",1)
        for index,bad in ((0,"8"),(1,"1000"),(8,"2"),(2,"NaN"),(5,"1001")):
            data=rows();data[1][index]=bad
            self.compare(encode_comparison(data,.09,.18),"INVALID_INPUT",2)
        data=rows();data[1][5]=str(float(data[1][5])+.04)
        self.compare(encode_comparison(data,.09,.18),"MOVING_TORSO",1)
        self.compare(encode_comparison(rows(flat=True),.09,.18),"INSUFFICIENT_EXCITATION",1)
        # One low-branch predictor is excited, high-branch is not. Full range
        # of directions alone does not establish a useful comparable sweep.
        data=rows(count=256,flat=True)
        excited=rows(count=72)
        for i,j in enumerate([1,2,3,6]*8):
            data[-32+i]=data[-32+i][:2]+excited[j][2:]
        self.compare(encode_comparison(data,.01,.09),"INSUFFICIENT_EXCITATION",1)


class NeckOffsetDesktopTest(unittest.TestCase):
    """Compile the actual desktop solver and challenge it with independent analytic data."""
    @classmethod
    def setUpClass(cls):
        rustc=shutil.which("rustc")
        if not rustc:
            raise unittest.SkipTest("rustc unavailable")
        cls.tmp=tempfile.TemporaryDirectory(prefix="vrfusion-neck-desktop-")
        cls.addClassCleanup(cls.tmp.cleanup)
        base=Path(cls.tmp.name)
        cls.exe=base/("neck_desktop.exe" if __import__("os").name=="nt" else "neck_desktop")
        src=base/"harness.rs"
        src.write_text('''#![allow(dead_code)]
#[path = "{manual}"] mod manual_measurements;
#[path = "{neck}"] mod neck_fit_manual;
use std::io::Read;
fn main() {{
    let mut raw = String::new();
    if std::io::stdin().take(67001).read_to_string(&mut raw).is_err() {{println!("Invalid");return;}}
    match neck_fit_manual::fit(&raw) {{ Ok(f)=>println!("Accepted {{:.12}} {{:.12}} {{:.12}} {{:.12}} {{:.12}}",f.offset_m,f.rms_m,f.max_m,f.excitation,f.torso_span_m), Err(e)=>println!("{{:?}}",e) }}
}}
'''.format(manual=(ROOT/"vrfusion_ui/src/manual_measurements.rs").as_posix(),neck=(ROOT/"vrfusion_ui/src/neck_fit_manual.rs").as_posix()),encoding="ascii")
        subprocess.run([rustc,"--edition=2021","-Dwarnings",str(src),"-o",str(cls.exe)],cwd=base,capture_output=True,check=True,timeout=60)

    def invoke(self,data):
        r=subprocess.run([str(self.exe)],input=data,capture_output=True,check=True,timeout=3)
        self.assertEqual(r.stderr,b"")
        return r.stdout.decode().split()

    def test_independent_markers_across_range_and_world_rotation(self):
        for d in (0,.005,.019,.02,.021,.09,.15,.18,.25):
            for world in (False,True):
                for count in (8,9,256):
                    with self.subTest(d=d,world=world,count=count):
                        report=self.invoke(encode(rows(d,count=count,world=world,sign=True),ending="\r\n"))
                        self.assertEqual(report[0],"Accepted")
                        self.assertEqual(len(report),6)
                        offset,rms,max_err,excitation,span=map(float,report[1:])
                        self.assertAlmostEqual(offset,d,places=8)
                        self.assertLess(rms,1e-8);self.assertLess(max_err,1e-8)
                        self.assertGreaterEqual(excitation,.20);self.assertLess(span,1e-8)

    def test_refusals(self):
        valid=encode(rows())
        for value in (b"",valid[:-1],valid+b"\n",valid.replace(b"7 1000",b"7  1000",1),valid.replace(b"7 1000",b"7\xff1000",1),encode(rows(count=7)),encode(rows(count=257))):
            self.assertEqual(self.invoke(value),["Invalid"])
        for index,bad in ((0,"8"),(1,"1000"),(2,"NaN"),(2,"1e-9999"),(2,"1001"),(8,"2")):
            data=rows();data[1][index]=bad
            self.assertEqual(self.invoke(encode(data)),["Invalid"])
        self.assertEqual(self.invoke(encode(rows(flat=True))),["Excitation"])
        data=rows();data[4][3]=str(float(data[4][3])+.05)
        self.assertEqual(self.invoke(encode(data)),["Residual"])
        data=rows();data[1][5]=str(float(data[1][5])+.04)
        self.assertEqual(self.invoke(encode(data)),["MovingTorso"])
        self.assertEqual(self.invoke(encode(rows(.251))),["Range"])


if __name__=="__main__":
    unittest.main()
