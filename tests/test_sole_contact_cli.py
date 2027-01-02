#!/usr/bin/env python3
"""Actual T4 CLI with independent analytic synthetic sole/floor references."""
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT=Path(__file__).resolve().parents[1]
CONSENT="--independent-sole-floor"
EPOCH=987654321
HEADER=f"VRFUSION_SOLE_CONTACT_V1 {EPOCH}"
COMMON={
    "scope":"explicit_independent_sole_floor_references",
    "provenance_verified":False,"calibration_applied":False,
    "physical_accuracy_verified":False,"safe_boundary_verified":False,
}
FIELDS={"used_samples","bin_counts","rms_residual_m","max_residual_m","clamp_outside_observed_knots","knots"}

# Independent linear offsets: 0.01 m offset per metre of depth from 1.5 m.
DEPTHS=(1500,1600,2000,2100,2400,2500,3100,3200)
LINEAR=(0,1,5,6,9,10,16,17)
def rows(offsets=LINEAR, floor=-500):
    return [[EPOCH,i+1,i//2,depth,floor+offsets[i],floor,1] for i,depth in enumerate(DEPTHS)]
def encode(data=None,ending="\n",header=HEADER,terminated=True):
    data=rows() if data is None else data
    text=ending.join([header]+[" ".join(str(x) for x in row) for row in data])
    return (text+(ending if terminated else "")).encode("ascii")


class SoleContactCliTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cxx=shutil.which("cl") or shutil.which("g++") or shutil.which("clang++")
        if not cxx:raise unittest.SkipTest("local C++17 compiler unavailable")
        cls.tmp=tempfile.TemporaryDirectory(prefix="vrfusion-sole-contact-")
        cls.addClassCleanup(cls.tmp.cleanup)
        base=Path(cls.tmp.name)
        msvc=Path(cxx).stem.lower()=="cl"
        cls.exe=base/("sole_contact.exe" if msvc else "sole_contact")
        source=ROOT/"tools/diagnostics/sole_contact_cli.cpp"
        sanitize=os.environ.get("VRFUSION_TEST_UBSAN")=="1"
        if msvc:
            if sanitize:raise unittest.SkipTest("UBSan requires GCC/Clang")
            args=[cxx,"/nologo","/W4","/WX","/EHsc","/std:c++17","/utf-8","/O2",str(source),f"/Fe:{cls.exe}"]
        else:
            args=[cxx,"-std=c++17","-Wall","-Wextra","-Werror","-pedantic","-O2"]
            if sanitize:args+=["-fsanitize=undefined","-fno-sanitize-recover=all"]
            args+=[str(source),"-o",str(cls.exe)]
        subprocess.run(args,cwd=base,capture_output=True,check=True,timeout=60)

    def invoke(self,data,args=(CONSENT,)):
        p=subprocess.run([str(self.exe),*args],cwd=self.tmp.name,input=data,capture_output=True,timeout=4)
        self.assertEqual(p.stderr,b"")
        self.assertEqual(p.stdout.count(b"\n"),1)
        result=json.loads(p.stdout)
        for k,v in COMMON.items():self.assertEqual(result[k],v)
        self.assertNotIn(str(EPOCH).encode(),p.stdout)
        return p,result

    def accepted(self,data):
        proc,result=self.invoke(data)
        self.assertEqual(proc.returncode,0,proc.stdout)
        self.assertEqual(result["status"],"CANDIDATE_ACCEPTED")
        self.assertEqual(set(result),set(COMMON)|{"status"}|FIELDS)
        self.assertIs(result["clamp_outside_observed_knots"],True)
        self.assertEqual(len(result["knots"]),4)
        for knot in result["knots"]:
            self.assertEqual(set(knot),{"depth_m","offset_m"})
            self.assertTrue(math.isfinite(knot["depth_m"]))
            self.assertLessEqual(abs(knot["offset_m"]),.040000000001)
        for a,b in zip(result["knots"],result["knots"][1:]):
            self.assertGreater(b["depth_m"],a["depth_m"])
            self.assertLessEqual(abs(b["offset_m"]-a["offset_m"])/(b["depth_m"]-a["depth_m"]),.030000000001)
        self.assertLessEqual(result["rms_residual_m"],.025)
        return result,proc.stdout

    def refuse(self,data,status,code=1,args=(CONSENT,)):
        p,r=self.invoke(data,args)
        self.assertEqual(p.returncode,code,p.stdout)
        self.assertEqual(r["status"],status)
        self.assertEqual(set(r),set(COMMON)|{"status"}) # no fallback or partial curve

    def invalid(self,data):
        self.refuse(data,"INVALID_INPUT",2)

    def test_literal_linear_candidate_and_reference_shift(self):
        r,raw=self.accepted(encode())
        self.assertEqual(r["bin_counts"],[2,2,2,2])
        self.assertEqual(r["used_samples"],8)
        # Means of each input bin; two endpoints clamp to their nearest knot.
        for knot,(depth,offset) in zip(r["knots"],((1.55,.0005),(2.05,.0055),(2.45,.0095),(3.15,.0165))):
            self.assertAlmostEqual(knot["depth_m"],depth,places=12)
            self.assertAlmostEqual(knot["offset_m"],offset,places=12)
        self.assertAlmostEqual(r["rms_residual_m"],.00025,places=12)
        self.assertAlmostEqual(r["max_residual_m"],.0005,places=12)
        self.assertEqual(self.accepted(encode(ending="\r\n"))[1],raw)
        self.assertEqual(self.accepted(encode(rows(floor=9000)))[1],raw)
        self.assertEqual(self.accepted(encode())[1],raw)

    def test_model_slope_and_offset_clamps_with_independent_residuals(self):
        offsets=(-10,-10,30,30,30,30,30,30)
        r,_=self.accepted(encode(rows(offsets)))
        # Hand AP envelope: 0.5*(low+high) = [2.5,17.5,23.5,30] mm.
        for actual,expected in zip(r["knots"],(.0025,.0175,.0235,.03)):
            self.assertAlmostEqual(actual["offset_m"],expected,places=12)
        predictions=[]
        knots=r["knots"]
        for depth in DEPTHS:
            z=depth/1000
            if z<=knots[0]["depth_m"]:pred=knots[0]["offset_m"]
            elif z>=knots[-1]["depth_m"]:pred=knots[-1]["offset_m"]
            else:
                lo,hi=next((x,y) for x,y in zip(knots,knots[1:]) if x["depth_m"]<=z<=y["depth_m"])
                pred=lo["offset_m"]+(hi["offset_m"]-lo["offset_m"])*(z-lo["depth_m"])/(hi["depth_m"]-lo["depth_m"])
            predictions.append(pred)
        residuals=[abs(offset/1000-pred) for offset,pred in zip(offsets,predictions)]
        self.assertAlmostEqual(r["rms_residual_m"],math.sqrt(sum(x*x for x in residuals)/8),places=12)
        self.assertAlmostEqual(r["max_residual_m"],max(residuals),places=12)
        r,_=self.accepted(encode(rows((50,)*8)))
        self.assertTrue(all(abs(knot["offset_m"]-.04)<1e-12 for knot in r["knots"]))
        self.assertAlmostEqual(r["rms_residual_m"],.01,places=12)

    def test_refused_never_reports_fallback_or_subset_as_accepted(self):
        changed=rows();changed[-1][-1]=0
        self.refuse(encode(changed),"LOW_CONFIDENCE_REFUSED")
        self.refuse(encode(rows()[:-1]),"INSUFFICIENT_BIN_EVIDENCE")
        changed=rows();changed[1][3]=changed[0][3]
        self.refuse(encode(changed),"INSUFFICIENT_BIN_EVIDENCE")
        self.refuse(encode(rows((100,-100)*4)),"FIT_REFUSED")
        self.refuse(encode(rows((200,)*8)),"FIT_REFUSED")

    def test_epoch_stamp_bin_depth_and_parser_fail_closed(self):
        for index,field,value in (
            (2,0,EPOCH+1), (0,0,0), (1,1,1), (1,1,0), (7,1,120001),
            (0,2,1), (0,2,4), (0,3,1499), (7,3,3201),
            (2,3,1925), (4,3,2350), (6,3,2775),
            (0,4,"NaN"),(0,4,"-0"),(0,4,10001),(0,5,-10001),
            (0,4,1000),(0,6,2),(0,6,"true"),(0,1,"01"),
            (0,1,18446744073709551616),
        ):
            with self.subTest(index=index,field=field,value=value):
                changed=rows();changed[index][field]=value;self.invalid(encode(changed))
        for data in (b"",encode(terminated=False),encode()+b"\n",encode()+b"\x1a",
                     encode()+b"bad\n",encode().replace(b" 1 0 ",b"  1 0 ",1),
                     encode().replace(b" -500 ",b" -500\x00 ",1),
                     encode(header="VRFUSION_SOLE_CONTACT_V1 0"),
                     encode(header="VRFUSION_SOLE_CONTACT_V1 0987654321"),
                     encode(header="VRFUSION_SOLE_CONTACT_V1 987654321 extra"),
                     encode(data=[]),b"x"*193+b"\n"):
            self.invalid(data)

    def test_source_count_and_time_caps_and_usage(self):
        many=[row[:] for _ in range(32) for row in rows()]
        for i,row in enumerate(many):row[1]=i+1
        many[-1][1]=120000
        r,_=self.accepted(encode(many))
        self.assertEqual(r["used_samples"],256);self.assertEqual(r["bin_counts"],[64]*4)
        extra=many+[many[-1][:]]
        extra[-2][1]=119999;extra[-1][1]=120000
        self.invalid(encode(extra))
        for args in ((),("--file","private"),(CONSENT,"--save"),(CONSENT,"--port","1")):
            self.refuse(encode(),"INVALID_USAGE",2,args)
        help_result=subprocess.run([str(self.exe),"--help"],capture_output=True,timeout=3)
        self.assertEqual(help_result.returncode,0)
        self.assertIn(b"NOT verified",help_result.stdout)

    def test_explain_identifies_missing_and_repeated_depth_without_candidate(self):
        data=rows();data[1][3]=data[0][3];data=data[:-1]
        plain,result=self.invoke(encode(data))
        explained,out=self.invoke(encode(data),(CONSENT,"--explain"))
        self.assertEqual(explained.returncode,plain.returncode)
        details=out.pop("diagnostics")
        self.assertEqual(out,result)
        self.assertEqual(details["reason"],"INSUFFICIENT_BIN_EVIDENCE")
        self.assertIsNone(details["input_line"])
        self.assertEqual([x["coverage"] for x in details["bins"]],
                         ["REPEATED_DEPTH","COVERED","COVERED","NEED_SECOND_SAMPLE"])
        self.assertEqual([x["rows"] for x in details["bins"]],[2,2,2,1])
        self.assertNotIn("knots",out)

    def test_explain_rejection_reason_first_line_and_no_partial_input(self):
        cases=[(b"",1,"HEADER_FRAMING"),
               (encode(header="VRFUSION_SOLE_CONTACT_V2 987654321"),1,"HEADER_FORMAT"),
               (encode(header="VRFUSION_SOLE_CONTACT_V1 0"),1,"HEADER_EPOCH"),
               (encode(data=[]),2,"NO_SAMPLES"),
               (encode(terminated=False),9,"ROW_FRAMING"),
               (encode()+b"private_fixture\n",10,"ROW_FIELDS")]
        for index,field,value,label in (
            (2,0,EPOCH+1,"ROW_EPOCH"),(1,1,1,"ROW_TIMESTAMP"),(7,1,120001,"ROW_TIMESTAMP"),
            (0,2,4,"ROW_BIN"),(0,3,1499,"ROW_DEPTH"),(2,3,1925,"DEPTH_BIN_BOUNDARY"),
            (0,2,1,"DEPTH_BIN_MISMATCH"),(0,4,"private_fixture","ROW_FOOT_REFERENCE"),
            (0,5,-10001,"ROW_FLOOR_REFERENCE"),(0,6,2,"ROW_CONFIDENCE"),
            (0,4,1000,"REFERENCE_DIFFERENCE")):
            data=rows();data[index][field]=value;cases.append((encode(data),index+2,label))
        many=[row[:] for _ in range(32) for row in rows()]+[rows()[-1][:]]
        for i,row in enumerate(many):row[1]=i+1
        cases.append((encode(many),258,"ROW_LIMIT"))
        for raw,line,reason in cases:
            with self.subTest(line=line,reason=reason):
                p,r=self.invoke(raw,(CONSENT,"--explain"))
                self.assertEqual(p.returncode,2)
                self.assertEqual(r["status"],"INVALID_INPUT")
                self.assertEqual(set(r),set(COMMON)|{"status","diagnostics"})
                d=r["diagnostics"]
                self.assertEqual(set(d),{"reason","next","input_line"})
                self.assertEqual(d["reason"],reason);self.assertEqual(d["input_line"],line)
                self.assertNotIn(b"private_fixture",p.stdout)

    def test_explain_confidence_and_all_bins_separately_without_relaxing_refusal(self):
        data=rows();data[0][-1]=0;data[1][3]=data[0][3];data=data[:4]+data[6:7]
        p,r=self.invoke(encode(data),(CONSENT,"--explain"))
        self.assertEqual(p.returncode,1);self.assertEqual(r["status"],"LOW_CONFIDENCE_REFUSED")
        d=r["diagnostics"]
        self.assertEqual(d["reason"],"LOW_CONFIDENCE_REFUSED")
        self.assertEqual(d["bins"],[
            {"bin":0,"rows":2,"confident_rows":1,"distinct_depths":False,"coverage":"REPEATED_DEPTH","confidence":"LOW_CONFIDENCE_PRESENT"},
            {"bin":1,"rows":2,"confident_rows":2,"distinct_depths":True,"coverage":"COVERED","confidence":"ALL_CONFIDENT"},
            {"bin":2,"rows":0,"confident_rows":0,"distinct_depths":False,"coverage":"NO_SAMPLES","confidence":"NO_SAMPLES"},
            {"bin":3,"rows":1,"confident_rows":1,"distinct_depths":False,"coverage":"NEED_SECOND_SAMPLE","confidence":"ALL_CONFIDENT"}])
        self.assertEqual(set(r),set(COMMON)|{"status","diagnostics"})
        for forbidden in (b"depth_m",b"offset_m",b"stamp",b"epoch"):
            self.assertNotIn(forbidden,p.stdout)

    def test_explain_accepted_parity_and_model_refusal_no_partial_knots(self):
        for raw,reason in ((encode(),"NO_REJECTION"),(encode(rows((100,-100)*4)),"MODEL_REFUSED"),
                           (encode(rows((200,)*8)),"MODEL_REFUSED")):
            default,report=self.invoke(raw)
            p,r=self.invoke(raw,(CONSENT,"--explain"))
            self.assertEqual(default.returncode,p.returncode)
            d=r.pop("diagnostics")
            self.assertEqual(r,report)
            self.assertEqual(d["reason"],reason)
            self.assertIsNone(d["input_line"])
            self.assertTrue(all(b["coverage"]=="COVERED" and b["confidence"]=="ALL_CONFIDENT" for b in d["bins"]))
            if p.returncode!=0:
                self.assertEqual(set(r),set(COMMON)|{"status"})
                self.assertNotIn("knots",r)
        for args in (("--explain",),("--explain",CONSENT),(CONSENT,"--explain","--save")):
            self.refuse(encode(),"INVALID_USAGE",2,args)

if __name__=="__main__":unittest.main(verbosity=2)
