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
from datetime import datetime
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
# Exact observed logger shape, or the bare IK marker (with/without its
# VRCTrackingManager tag). Do not match an arbitrary embedded chat quote.
PREFIX = STAMP + r"[ \t]+(?:(?:Debug[ \t]+-[ \t]+)?\[VRCTrackingManager\][ \t]+)?\[IK Debug Log\]"
STAMPED_ROW = re.compile(PREFIX)
BEGIN = re.compile(PREFIX + r"\s*Calibrating trackers\.\.\.")
PREP = re.compile(PREFIX + r"\s*Preparing for calibration\.\.\.")
APPLY = re.compile(PREFIX + r"\s*Applying calibration to avatar")
# Fallback only for a recognizable IK lifecycle row without a shaped stamp.
# Anchor to the marker itself or the observed Debug/VRCTrackingManager prefix
# (with up to two bounded malformed timestamp tokens), never a chat substring.
# Bare/tagged rows have no Debug prefix to establish their shape. Allow only
# one or two bounded date/time-like tokens (digits plus a separator), never
# arbitrary words in front of those markers. The explicit Debug/logger form
# retains the existing fallback for up to two malformed timestamp tokens.
DATE_TIME_LIKE = r"[0-9]{1,4}[.:/-][0-9A-Za-z.:/-]{1,27}"
UNSTAMPED_PREFIX = (
    r"^(?:(?:[0-9A-Za-z.+:-]{1,32}(?:[ \t]+[0-9A-Za-z.+:-]{1,32})?[ \t]+)?"
    r"Debug[ \t]+-[ \t]+\[VRCTrackingManager\][ \t]+|"
    rf"(?:{DATE_TIME_LIKE}(?:[ \t]+{DATE_TIME_LIKE})?[ \t]+)?"
    r"(?:(?:Debug[ \t]+-[ \t]+|[ \t]*-[ \t]+)?\[VRCTrackingManager\][ \t]+)?)\[IK Debug Log\]"
)
UNSTAMPED_ROW = re.compile(UNSTAMPED_PREFIX)
UNSTAMPED_LIFECYCLE = re.compile(
    UNSTAMPED_PREFIX + r"[ \t]*(?:Preparing for calibration\.\.\.|Calibrating trackers\.\.\."
    r"|Applying calibration to avatar)(?:[ \t]|\.\.\.|$)"
)
BIND = re.compile(PREFIX + r"\s*\[Steam\]\s*Avatar calibration for tracker: vrfusion_tracker_(?P<name>[a-z_]+) as (?P<role>\d+) \((?P<kind>primary|secondary)\)")
APPLY_TYPE_SUFFIX = re.compile(r"\.\.\.[ \t]+type:[ \t]+(?:0|[1-9][0-9]{0,9})")


def canonical_lifecycle_tail(line, match, apply=False):
    # A recognized prefix is not a successful lifecycle event. Preserve the
    # observed bare/apply-ellipsis/type forms without interpreting errors or
    # arbitrary new suffixes as completion. Malformed rows are uncertainty
    # only, never timestamp or attempt authority.
    tail = line[match.end():].rstrip()
    return not tail or (apply and (tail == "..." or APPLY_TYPE_SUFFIX.fullmatch(tail) is not None))


def audit(lines):
    attempt = None
    preparing = None
    uncertain = False
    high_water = None

    def parse_stamp(match):
        raw = match["stamp"]
        if not raw.isascii():
            return None
        try:
            return datetime.strptime(raw, "%Y.%m.%d %H:%M:%S")
        except ValueError:
            return None

    def observe_stamp(stamp):
        # Only recognized relevant records advance this log-local timestamp.
        # Equal-second events retain observed order; a backward wall clock or
        # reordered records cannot provide reliable historical evidence.
        nonlocal high_water
        if stamp is None or (high_water is not None and stamp < high_water):
            return False
        high_water = stamp
        return True

    for line in lines:
        if "[IK Debug Log]" not in line:
            continue
        if match := PREP.match(line):
            stamp = parse_stamp(match)
            if stamp is None or not canonical_lifecycle_tail(line, match):
                uncertain = True
                continue
            uncertain |= not observe_stamp(stamp)
            preparing = match["stamp"]
        elif match := BEGIN.match(line):
            stamp = parse_stamp(match)
            if stamp is None or not canonical_lifecycle_tail(line, match):
                uncertain = True
                continue
            attempt = {"time": match["stamp"], "applied": False, "bindings": {}}
            # A stale BEGIN cannot erase the prior high-water mark. Only a
            # non-regressing fresh attempt resets uncertainty.
            uncertain = not observe_stamp(stamp)
            preparing = None
        elif match := APPLY.match(line):
            stamp = parse_stamp(match)
            if stamp is None or not canonical_lifecycle_tail(line, match, apply=True):
                uncertain = True
                continue
            ordered = observe_stamp(stamp)
            if attempt is not None:
                uncertain |= not ordered
                attempt["applied"] = True
        elif UNSTAMPED_LIFECYCLE.match(line):
            # A malformed lifecycle record cannot grant/reset an attempt or
            # advance the timestamp watermark, but its chronology is unknown.
            uncertain = True
        elif "vrfusion" in line.lower() and (STAMPED_ROW.match(line) or UNSTAMPED_ROW.match(line)):
            match = BIND.match(line)
            if not match or match["name"] not in EXPECTED or len(match["role"]) > 10:
                if attempt is not None:
                    uncertain = True
                continue
            role = int(match["role"])
            # Preserve legacy rows in the result, but never let a malformed
            # record advance the chronology used by a later clean BEGIN.
            canonical = not line[match.end():].strip() and match["role"] == str(role)
            ordered = canonical and observe_stamp(parse_stamp(match))
            if attempt is not None:
                uncertain |= not ordered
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
