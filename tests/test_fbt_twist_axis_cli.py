#!/usr/bin/env python3
"""Exercise the actual C++17 CLI with independent analytic direction fixtures."""
import json
import math
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
HEADER = "VRFUSION_TWIST_AXIS_FIT_V1"
CONSENT = "--independent-proximal-directions"


def dot(a, b):
    return sum(x*y for x,y in zip(a,b))


def cross(a, b):
    return (a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0])


def unit(v):
    n = math.sqrt(dot(v,v))
    return tuple(x/n for x in v)


def plus(a,b):
    return tuple(x+y for x,y in zip(a,b))


def mul(s,v):
    return tuple(s*x for x in v)


def encode_number(v):
    return str(v) if isinstance(v,int) else format(v,".17g")


def scope(hint=(1,0,0), epoch=71, limb="left_knee"):
    return ["SCOPE",str(epoch),limb,*[encode_number(x) for x in hint]]


def rows(axis=(1,2,3), count=10, angles=None, wobble=0, scale=1, limb="left_knee", epoch=71):
    # Analytic independent reference: for a unit normal A and P perpendicular
    # to A, the lower vector cos(theta)P+sin(theta)(A×P) has known signed
    # hinge normal A. Rotate P around A between samples; not driver-derived.
    a=unit(axis)
    guide=(1,0,0) if abs(a[0])<0.7 else (0,1,0)
    p=unit(cross(a,guide)); q=cross(a,p)
    out=[]
    for i in range(count):
        angle=math.radians(angles[i%len(angles)] if angles else 20+7*(i%10))
        phase=.31*i
        u=plus(mul(math.cos(phase),p),mul(math.sin(phase),q))
        normal=a
        if wobble:
            # Independent alternating symmetric normals ±wobble degrees
            # about a. Choose upper perpendicular to the actual normal.
            beta=math.radians(wobble)*(1 if i%2==0 else -1)
            normal=plus(mul(math.cos(beta),a),mul(math.sin(beta),p))
            u=q
        lower=plus(mul(math.cos(angle),u),mul(math.sin(angle),cross(normal,u)))
        out.append(["SAMPLE",str(epoch),limb,str(1000+i*10000),
                    *[encode_number(x) for x in mul(scale,u)],
                    *[encode_number(x) for x in mul(scale,lower)]])
    return out


def make(data=None, meta=None, ending="\n", terminated=True):
    if data is None: data=rows()
    if meta is None: meta=scope((1,2,3))
    text=ending.join([HEADER," ".join(meta)]+[" ".join(row) for row in data])
    return (text+(ending if terminated else "")).encode("ascii")


class FbtTwistAxisCliTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cxx=shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")
        if not cxx: raise unittest.SkipTest("local C++17 compiler unavailable")
        cls.tmp=tempfile.TemporaryDirectory(prefix="vrfusion-twist-axis-cli-")
        cls.addClassCleanup(cls.tmp.cleanup)
        base=Path(cls.tmp.name)
        is_msvc=Path(cxx).stem.lower()=="cl"
        cls.exe=base/("fbt_twist_axis_cli.exe" if is_msvc else "fbt_twist_axis_cli")
        source=ROOT/"tools/diagnostics/fbt_twist_axis_cli.cpp"
        if is_msvc:
            args=[cxx,"/nologo","/W4","/WX","/EHsc","/std:c++17","/utf-8","/O2",str(source),f"/Fe:{cls.exe}"]
        else:
            args=[cxx,"-std=c++17","-Wall","-Wextra","-Werror","-pedantic","-O2",str(source),"-o",str(cls.exe)]
        subprocess.run(args,cwd=base,capture_output=True,check=True,timeout=60)

    def invoke(self,data,args=(CONSENT,)):
        result=subprocess.run([str(self.exe),*args],input=data,capture_output=True,timeout=3)
        self.assertEqual(result.stderr,b"")
        self.assertEqual(len(result.stdout.splitlines()),1)
        report=json.loads(result.stdout)
        self.assertEqual(report["scope"],"explicit_independent_proximal_directions")
        self.assertIs(report["provenance_verified"],False)
        self.assertIs(report["calibration_applied"],False)
        self.assertIs(report["advisory_only"],True)
        # No raw epoch, limb category, time stamps, directions or hint.
        for k in ("epoch","limb","time_us","upper","lower","hint","samples","raw"):
            self.assertNotIn(k,report)
        return result.returncode,report

    def accepted(self,data,axis,sweep=63.0,wobble=0.0,count=10):
        code,report=self.invoke(data)
        self.assertEqual(code,0,report)
        self.assertEqual(report["status"],"ACCEPTED")
        self.assertEqual(report["axis_frame"],"proximal")
        for actual,expected in zip(report["unit_axis"],unit(axis)):
            self.assertAlmostEqual(actual,expected,8)
        self.assertAlmostEqual(report["sweep_deg"],sweep,7)
        self.assertAlmostEqual(report["rms_wobble_deg"],wobble,7)
        self.assertEqual(report["sample_count"],count)
        self.assertEqual(set(report),{"scope","status","provenance_verified","calibration_applied","advisory_only","axis_frame","unit_axis","sweep_deg","rms_wobble_deg","sample_count"})

    def refused(self,data,status="INVALID_INPUT",code=2,args=(CONSENT,)):
        actual,report=self.invoke(data,args)
        self.assertEqual(actual,code,report)
        self.assertEqual(report["status"],status)
        self.assertEqual(set(report),{"scope","status","provenance_verified","calibration_applied","advisory_only"})

    def test_exact_axis_signed_hint_and_coordinate_rotation(self):
        for axis in ((1,0,0),(1,2,3),(-3,4,0),(0,0,-1)):
            with self.subTest(axis=axis):
                self.accepted(make(rows(axis=axis),scope(axis)),axis)
                self.accepted(make(rows(axis=axis),scope(mul(-1,axis)),ending="\r\n"),mul(-1,axis))
        self.accepted(make(rows(axis=(1,2,3),scale=1e200),scope((1e300,2e300,3e300))),(1,2,3))

    def test_contract_sweep_residual_sign_and_capacity(self):
        self.accepted(make(rows(wobble=11),scope((1,2,3))),(1,2,3),wobble=11)
        self.refused(make(rows(wobble=13),scope((1,2,3))),"HIGH_WOBBLE_RESIDUAL",1)
        self.refused(make(rows(angles=list(range(35,45)))),"INSUFFICIENT_SWEEP",1)
        self.refused(make(rows(count=7)),"INSUFFICIENT_SAMPLES",1)
        self.refused(make([],scope((1,2,3))),"INSUFFICIENT_SAMPLES",1)
        self.refused(make(rows(axis=(1,0,0)),scope((0,1,0))),"AMBIGUOUS_SIGN",1)
        self.refused(make(rows(axis=(1,0,0)),scope((1e-8,1,0))),"AMBIGUOUS_SIGN",1)
        self.accepted(make(rows(count=128)),(1,2,3),count=128)
        self.refused(make(rows(count=129)))

    def test_observable_frames_cannot_be_silently_discarded(self):
        for angle in (0,5,179,180):
            data=rows(); data[4]=rows(count=1,angles=[angle])[0];data[4][3]="41000"
            self.refused(make(data))
        data=rows();data[4][4:7]=["0","0","0"];self.refused(make(data))
        data=rows();data[4][7:10]=["0.001","0","0"];self.refused(make(data))
        self.refused(make(meta=scope((0,0,0))))

    def test_scope_and_strict_sample_stamps(self):
        for index,bad in ((0,"SCOPE"),(1,"72"),(1,"0"),(1,"071"),(2,"right_knee"),(2,"unknown"),(3,"0"),(3,"1000"),(3,"30000001"),(3,"18446744073709551616")):
            data=rows();data[1][index]=bad
            with self.subTest(index=index,bad=bad): self.refused(make(data))
        for meta in (scope(epoch=0),scope(limb="shoulder"),scope()+["extra"],scope()[:-1]):self.refused(make(meta=meta))
        for limb in ("left_knee","right_knee","left_elbow","right_elbow"):
            self.accepted(make(rows(limb=limb),scope((1,2,3),limb=limb)),(1,2,3))

    def test_input_framing_numeric_arity_and_usage(self):
        valid=make()
        for raw in (b"",valid[:-1],valid+b"\n",valid+b"extra\n",valid+b"\x1a",valid.replace(b"SCOPE ",b"SCOPE  ",1),
                    valid.replace(b"SAMPLE ",b"SAMPLE\t",1),valid.replace(b"SCOPE",b"SCOPE\r",1),
                    valid.replace(HEADER.encode(),b"OTHER",1),HEADER.encode()+b"\n"+b"1"*513+b"\n",HEADER.encode()+b"\n"+b"1"*200000):
            self.refused(raw)
        for index,bad in ((4,"NaN"),(5,"Inf"),(6,"1e9999"),(7,"1e-9999"),(8,"1,0"),(9,"0x1p0"),(9,"1."+"0"*48)):
            data=rows();data[1][index]=bad
            self.refused(make(data))
        for f in (lambda r:r[:-1],lambda r:r+["x"],lambda r:[""]+r):
            data=rows();data[1]=f(data[1]);self.refused(make(data))
        self.refused(valid,"INVALID_USAGE",2,args=())
        self.refused(valid,"INVALID_USAGE",2,args=(CONSENT,"extra"))
        result=subprocess.run([str(self.exe),"--help"],capture_output=True,timeout=3)
        self.assertEqual(result.returncode,0);self.assertIn(CONSENT.encode(),result.stdout)


if __name__=="__main__":
    unittest.main()
