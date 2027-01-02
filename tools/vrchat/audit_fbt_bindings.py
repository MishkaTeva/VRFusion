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
# Bound aggregate memory and output even if a damaged log repeats many
# different role assignments. Overflow cannot establish a complete mapping.
MAX_BINDING_VARIANTS_PER_TRACKER = 32
EXPLANATIONS = {
    "no_log": "No matching VRChat output log found; select the intended log explicitly.",
    "unreadable_log": "Check that the selected log is readable and retry the same file.",
    "no_begin": "Look for a new canonical Calibrating trackers marker in the intended log.",
    "prepare_pending": "Wait for the new calibration to begin and finish before interpreting its mapping.",
    "pending_rows_ignored": "Rows between preparation and BEGIN cannot change the prior attempt.",
    "apply_not_observed": "No canonical Applying calibration marker for this BEGIN; inspect the completed attempt.",
    "malformed_lifecycle": "A lifecycle marker has an unrecognized form; inspect its format or use a clean attempt.",
    "invalid_timestamp": "A relevant row has an invalid timestamp; use an ordered clean attempt.",
    "timestamp_regression": "Relevant rows are out of wall-clock order; use an ordered clean attempt.",
    "malformed_binding": "A binding row is not canonical; verify the logger format and retry the calibration.",
    "unrecognized_binding": "A binding row is unrecognized; inspect the tracker-role logger format.",
    "binding_variant_limit": "Too many conflicting role variants were observed; inspect a clean calibration attempt.",
    "missing_primary": "Check the missing primary tracker roles after a completed calibration.",
    "unexpected_primary": "Compare the listed unexpected primary assignments with the historical mapping.",
    "duplicate_primary": "Check the listed primary role assigned to more than one tracker.",
    "unexpected_secondary": "Check the listed optional secondary role assignments.",
    "historical_mapping_only": "Recorded roles match the historical mapping; physical tracker placement still needs verification.",
}


def with_explanation(result, enabled, reasons=()):
    if not enabled:
        return result
    codes = set(reasons)
    status = result["status"]
    if status == "no_attempt":
        codes.add("no_begin")
    if result.get("pending_since") is not None:
        codes.add("prepare_pending")
    if status == "no_log":
        codes.add("no_log")
    if status == "unreadable":
        codes.add("unreadable_log")
    for key, code in (("missing", "missing_primary"), ("unexpected_primary", "unexpected_primary"),
                      ("duplicate_primary_roles", "duplicate_primary"), ("unexpected_secondary", "unexpected_secondary")):
        if result.get(key):
            codes.add(code)
    if result["evidence"] == "historical_match":
        codes.add("historical_mapping_only")
    ordered = [code for code in EXPLANATIONS if code in codes]
    result["diagnostics"] = {
        "reason_codes": ordered,
        "next_steps": [EXPLANATIONS[code] for code in ordered],
        "bindings_scope": "last_begun_attempt",
        "binding_variant_limit_per_tracker": MAX_BINDING_VARIANTS_PER_TRACKER,
        "physical_tracking_verified": False,
        "profile_changed_by_audit": False,
    }
    return result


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


def audit(lines, *, explain=False):
    attempt = None
    preparing = None
    issues = set()
    pending_rows_ignored = False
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

    def record_stamp(stamp):
        if stamp is None:
            issues.add("invalid_timestamp")
        elif not observe_stamp(stamp):
            issues.add("timestamp_regression")

    def lifecycle_stamp(line, match, apply=False):
        stamp = parse_stamp(match)
        canonical = canonical_lifecycle_tail(line, match, apply=apply)
        if stamp is None:
            issues.add("invalid_timestamp")
        if not canonical:
            issues.add("malformed_lifecycle")
        return stamp if canonical else None

    for line in lines:
        if "[IK Debug Log]" not in line:
            continue
        if match := PREP.match(line):
            stamp = lifecycle_stamp(line, match)
            if stamp is None:
                continue
            record_stamp(stamp)
            preparing = match["stamp"]
        elif match := BEGIN.match(line):
            stamp = lifecycle_stamp(line, match)
            if stamp is None:
                continue
            attempt = {"time": match["stamp"], "applied": False, "bindings": {}}
            # A stale BEGIN cannot erase the prior high-water mark. Only a
            # non-regressing fresh attempt resets uncertainty.
            issues.clear()
            record_stamp(stamp)
            preparing = None
            pending_rows_ignored = False
        elif match := APPLY.match(line):
            stamp = lifecycle_stamp(line, match, apply=True)
            if stamp is None:
                continue
            record_stamp(stamp)
            # PREP opens a pending boundary, not a new begun attempt. Such
            # rows retain chronological authority but cannot mutate the old
            # BEGIN's applied state or bind roles to the wrong calibration.
            if preparing is not None:
                pending_rows_ignored = True
            elif attempt is not None:
                attempt["applied"] = True
        elif UNSTAMPED_LIFECYCLE.match(line):
            # A malformed lifecycle record cannot grant/reset an attempt or
            # advance the timestamp watermark, but its chronology is unknown.
            issues.add("malformed_lifecycle")
        elif "vrfusion" in line.lower() and (STAMPED_ROW.match(line) or UNSTAMPED_ROW.match(line)):
            match = BIND.match(line)
            if not match or match["name"] not in EXPECTED or len(match["role"]) > 10:
                if attempt is not None:
                    issues.add("unrecognized_binding")
                continue
            role = int(match["role"])
            # Preserve bounded legacy rows in the result, but never let a
            # malformed record advance chronology for a later clean BEGIN.
            canonical = not line[match.end():].strip() and match["role"] == str(role)
            if canonical:
                record_stamp(parse_stamp(match))
            elif attempt is not None:
                issues.add("malformed_binding")
            if preparing is not None:
                pending_rows_ignored = True
            elif attempt is not None:
                rows = attempt["bindings"].setdefault(match["name"], set())
                value = (role, match["kind"])
                if value not in rows:
                    if len(rows) >= MAX_BINDING_VARIANTS_PER_TRACKER:
                        issues.add("binding_variant_limit")
                    else:
                        rows.add(value)
    explanations = set(issues)
    if pending_rows_ignored:
        explanations.add("pending_rows_ignored")
    if attempt is None:
        return with_explanation({"status": "no_attempt", "pending_since": preparing, "evidence": "unknown"},
                                explain, explanations)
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
    if not attempt["applied"]:
        explanations.add("apply_not_observed")
    if preparing or issues or not attempt["applied"]:
        evidence = "unknown"
    elif mismatches or duplicates or secondary_mismatches:
        evidence = "observed_mismatch"
    elif missing:
        evidence = "incomplete"
    else:
        evidence = "historical_match"
    return with_explanation({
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
    }, explain, explanations)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, help="Explicit VRChat output_log file; default newest in LocalLow")
    parser.add_argument("--explain", action="store_true", help="Add fixed diagnostic reasons and next steps; no raw log lines")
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
            print(json.dumps(with_explanation({"status": "no_log", "evidence": "unknown"}, args.explain)))
            return 2
        stamped.sort(key=lambda item: item[0], reverse=True)
        log = stamped[0][1]
    try:
        with log.open("r", encoding="utf-8-sig", errors="replace") as stream:
            result = audit(stream, explain=args.explain)
    except OSError:
        print(json.dumps(with_explanation({"status": "unreadable", "evidence": "unknown"}, args.explain)))
        return 2
    print(json.dumps(result, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
