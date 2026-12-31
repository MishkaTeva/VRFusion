"""Explicit independent normalized-radius CLI: real native fit, no device.

CI supplies the just-built lens_calibration_preview_cli executable.
"""
import json
import math
import subprocess
import sys
from pathlib import Path


def dataset(k1=0.0, k2=0.0, eye="left", channel="red", noise=0.0):
    rows = ["VRFUSION_LENS_RADIAL_V1", f"SCOPE {eye} {channel} 1"]
    for i in range(1, 11):
        r = i / 10
        rd = r * (1 + k1*r*r + k2*r**4) + (noise if i == 4 else 0)
        rows.append(f"POINT {r:.12f} {rd:.12f}")
    return ("\n".join(rows) + "\n").encode("ascii")


def main(exe):
    def run(raw):
        p = subprocess.run([str(exe), "--independent-normalized-radii"], input=raw, capture_output=True, timeout=5)
        assert not p.stderr, p.stderr
        result = json.loads(p.stdout)
        assert result["provenance_verified"] is False and result["runtime_applied"] is False
        assert result["physical_lens_claim"] is False and result["advisory_only"] is True
        if p.returncode:
            assert "k1" not in result and "k2" not in result and "eye" not in result
        return p.returncode, result

    count = 0
    for eye in ("left", "right"):
        for channel in ("red", "green", "blue"):
            for k1, k2 in ((0., 0.), (-.15, .07), (.10, -.04), (-.8, .6)):
                code, r = run(dataset(k1, k2, eye, channel))
                assert code == 0 and r["status"] == "ACCEPTED" and r["eye"] == eye and r["channel"] == channel
                assert abs(r["k1"] - k1) < 1e-8 and abs(r["k2"] - k2) < 1e-8
                assert r["count"] == 10 and r["max_residual"] < 1e-8 and r["min_derivative"] >= .05
                assert math.isfinite(r["condition"])
                count += 1
    good = dataset(-.1, .05)
    for raw, reason in ((dataset(-.15,.07,noise=.03), "high_residual"),
                        (dataset(-.6,0), "non_monotonic"), (dataset(2,0), "coeff_out_of_range"),
                        (good.replace(b"red 1",b"red 0"), "invalid_domain"),
                        (b"\n".join(good.splitlines()[:5])+b"\n", "insufficient_points"),
                        (b"VRFUSION_LENS_RADIAL_V1\nSCOPE left red 1\n"+b"POINT .1 .1\n"*6,"degenerate_radii")):
        code,r=run(raw);assert code==1 and r["reason"]==reason,(code,r,reason);count+=1
    for raw in (good[:-1],good.replace(b"SCOPE left",b"SCOPE unknown"),good.replace(b"red 1",b"red nan"),
                good.replace(b"red 1",b"red 1e-999"),good.replace(b"POINT ",b"POINT  "),
                good+ b"\x1a",good+b"\n",good.replace(b"POINT",b"POINT\t"),
                b"VRFUSION_LENS_RADIAL_V1\nSCOPE left red 1\n"+b"POINT .1 .1\n"*257,
                good.replace(b"POINT 0.100000000000",b"POINT "+b"1"*513)):
        code,r=run(raw);assert code==2 and r["status"]=="INVALID_INPUT",(code,r);count+=1
    code,r=run(good.replace(b"\n",b"\r\n"));assert code==0 and r["status"]=="ACCEPTED";count+=1
    print(f"LENS_MANUAL_CLI_PASS {count} cases")


if __name__ == "__main__":
    if len(sys.argv)!=2:
        raise SystemExit("usage: test_lens_calibration_manual_cli.py <built CLI>")
    main(Path(sys.argv[1]).resolve(strict=True))
