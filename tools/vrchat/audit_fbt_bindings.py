#!/usr/bin/env python3
"""Read only VRChat IK calibration lines and report the last attempt.

Numeric role IDs are empirical mappings for the observed VRChat build, not a
published stable API. Accepted counts do not prove tracker placement accuracy.
status tracks the calibration lifecycle. evidence compares primary assignments
and any observed optional secondary roles with the historical mapping only.
No automatic profile changes; unrelated log contents are never printed.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import sys

# Known-good historical mappings for this user's VRFusion configuration.
EXPECTED = {
    "waist": 13, "chest": 24, "left_foot": 11, "right_foot": 12,
    "left_knee": 20, "right_knee": 21, "left_elbow": 18, "right_elbow": 19,
}
EXPECTED_SECONDARY = {"left_elbow": 22, "right_elbow": 23}
STAMP = r"(?P<stamp>\d{4}\.\d{2}\.\d{2} \d{2}:\d{2}:\d{2})"
PREFIX = STAMP + r".*?\[IK Debug Log\]"
BEGIN = re.compile(PREFIX + r"\s*Calibrating trackers\.\.\.")
PREP = re.compile(PREFIX + r"\s*Preparing for calibration\.\.\.")
APPLY = re.compile(PREFIX + r"\s*Applying calibration to avatar")
BIND = re.compile(PREFIX + r"\s*\[Steam\]\s*Avatar calibration for tracker: vrfusion_tracker_(?P<name>[a-z_]+) as (?P<role>\d+) \((?P<kind>primary|secondary)\)")


def audit(lines):
    attempt = None
    preparing = None
    for line in lines:
        if "[IK Debug Log]" not in line:
            continue
        if match := PREP.match(line):
            preparing = match["stamp"]
        elif match := BEGIN.match(line):
            attempt = {"time": match["stamp"], "applied": False, "bindings": {}}
            uncertain = False
            preparing = None
        elif attempt is not None and (match := APPLY.match(line)):
            # Keep legacy lifecycle fields. Older records cannot prove this attempt.
            uncertain |= match["stamp"] < attempt["time"]
            attempt["applied"] = True
        elif attempt is not None and "vrfusion" in line.lower():
            match = BIND.match(line)
            if not match or match["name"] not in EXPECTED or len(match["role"]) > 10:
                uncertain = True
                continue
            role = int(match["role"])
            if (match["stamp"] < attempt["time"] or line[match.end():].strip()
                    or match["role"] != str(role)):
                uncertain = True
            rows = attempt["bindings"].setdefault(match["name"], set())
            rows.add((role, match["kind"]))
    if attempt is None:
        return {"status": "no_attempt", "pending_since": preparing, "evidence": "unknown"}
    bindings = attempt["bindings"]
    primary = {name: sorted(role for role, kind in rows if kind == "primary")
               for name, rows in bindings.items()}
    missing = [name for name in EXPECTED if not primary.get(name)]
    mismatches = {name: {"expected": EXPECTED[name], "observed": roles}
                  for name, roles in primary.items() if roles and roles != [EXPECTED[name]]}
    role_users = {}
    for name, roles in primary.items():
        for role in roles:
            role_users.setdefault(role, []).append(name)
    duplicates = {str(role): names for role, names in role_users.items() if len(names) > 1}
    secondary_mismatches = {}
    for name, rows in bindings.items():
        values = sorted(role for role, kind in rows if kind == "secondary")
        if values and values != [EXPECTED_SECONDARY.get(name)]:
            secondary_mismatches[name] = values
    if preparing or uncertain or not attempt["applied"]:
        evidence = "unknown"
    elif mismatches or duplicates or secondary_mismatches:
        evidence = "observed_mismatch"
    elif missing:
        evidence = "incomplete"
    else:
        evidence = "historical_match"
    return {
        "evidence": evidence,
        "status": "pending" if preparing else "complete" if attempt["applied"] and bindings else "incomplete",
        "time": attempt["time"], "pending_since": preparing,
        "primary_count": sum(bool(roles) for roles in primary.values()),
        "expected_count": len(EXPECTED), "missing": missing,
        "unexpected_primary": mismatches, "duplicate_primary_roles": duplicates,
        "unexpected_secondary": secondary_mismatches,
        "bindings": {name: [{"role": role, "kind": kind} for role, kind in sorted(rows)]
                     for name, rows in bindings.items()},
        "mapping": "empirical; not a stable VRChat API",
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, help="Explicit VRChat output_log file; default newest in LocalLow")
    args = parser.parse_args(argv)
    log = args.log
    if log is None:
        folder = Path.home() / "AppData/LocalLow/VRChat/VRChat"
        stamped = []
        for candidate in folder.glob("output_log_*.txt"):
            try:
                stamped.append((candidate.stat().st_mtime, candidate))
            except OSError:
                continue
        if not stamped:
            print(json.dumps({"status": "no_log", "evidence": "unknown"}))
            return 2
        stamped.sort(key=lambda item: item[0], reverse=True)
        log = stamped[0][1]
    try:
        with log.open("r", encoding="utf-8-sig", errors="replace") as stream:
            result = audit(stream)
    except OSError:
        print(json.dumps({"status": "unreadable", "evidence": "unknown"}))
        return 2
    print(json.dumps(result, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
