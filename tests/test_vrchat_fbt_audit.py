import importlib.util
import contextlib
import io
import json
import subprocess
import sys
import tempfile
from pathlib import Path
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location("audit_fbt_bindings", Path(__file__).resolve().parents[1] / "tools/vrchat/audit_fbt_bindings.py")
a = importlib.util.module_from_spec(spec)
spec.loader.exec_module(a)


def row(message, time="15:00:00"):
    return f"2026.12.25 {time} Debug      -  [VRCTrackingManager] [IK Debug Log] {message}"


def bind(name, role, kind="primary", time="15:00:00"):
    return row(f"[Steam] Avatar calibration for tracker: vrfusion_tracker_{name} as {role} ({kind})", time)


class FbtAuditTest(unittest.TestCase):
    def full_attempt(self):
        return [row("Calibrating trackers..."), row("Applying calibration to avatar..."),
                *(bind(name, role) for name, role in a.EXPECTED.items())]

    def test_lifecycle_and_mapping_are_independent(self):
        rows = self.full_attempt()
        self.assertEqual(a.audit(rows)["evidence"], "historical_match")
        partial = a.audit(rows[:-1])
        self.assertEqual(partial["status"], "complete")
        self.assertEqual(partial["evidence"], "incomplete")
        for records in ([], rows[:1] + rows[2:], rows + [row("Preparing for calibration...")],
                        rows + [row("Calibrating trackers...")]):
            self.assertEqual(a.audit(records)["evidence"], "unknown")

    def test_pre_begin_records_cannot_verify_a_new_attempt(self):
        current = self.full_attempt()
        early = [line.replace("15:00:00", "14:59:59") for line in current]
        for records in (current[:2] + early[2:], current[:1] + early[1:2] + current[2:],
                        current + [early[-1]]):
            result = a.audit(records)
            self.assertEqual(result["status"], "complete")
            self.assertEqual(result["evidence"], "unknown")
            self.assertEqual(a.audit(records + current)["evidence"], "historical_match")

    def test_latest_begin_cannot_regress_behind_observed_calibration(self):
        rows=self.full_attempt()
        newer=[line.replace("15:00:00","15:10:00") for line in rows]
        fresh=[line.replace("15:00:00","15:11:00") for line in rows]
        self.assertEqual(a.audit(newer)["evidence"],"historical_match")
        result=a.audit(newer+rows)
        self.assertEqual(result["status"],"complete")
        self.assertEqual(result["primary_count"],8)
        self.assertEqual(result["evidence"],"unknown")
        self.assertEqual(a.audit(newer+rows+fresh)["evidence"],"historical_match")

    def test_relevant_row_regression_since_begin_poisons_until_fresh_begin(self):
        rows=self.full_attempt()
        begin=rows[:1]
        apply=row("Applying calibration to avatar...","15:02:00")
        bindings=[line.replace("15:00:00","15:03:00") for line in rows[2:]]
        valid=begin+[apply]+bindings
        self.assertEqual(a.audit(valid)["evidence"],"historical_match")
        # Both stale rows remain newer than BEGIN, but regress relative to a
        # more recently observed relevant line in the same log.
        stale_bind=bind("waist",a.EXPECTED["waist"],time="15:01:00")
        stale_apply=row("Applying calibration to avatar...","15:02:30")
        stale_prep=row("Preparing for calibration...","15:02:59")
        for extra in (stale_bind,stale_apply,stale_prep):
            with self.subTest(extra=extra):
                result=a.audit(valid+[extra])
                self.assertEqual(result["evidence"],"unknown")
                fresh=[line.replace("15:00:00","15:03:01") for line in rows]
                self.assertEqual(a.audit(valid+[extra]+fresh)["evidence"],"historical_match")
        # The same-second legacy format is ordered only by its observed sequence.
        self.assertEqual(a.audit(rows+rows)["evidence"],"historical_match")

    def test_full_timestamp_rollover_and_unrelated_rows(self):
        rows=self.full_attempt()
        before=[line.replace("15:00:00","23:59:59") for line in rows]
        after=[line.replace("2026.12.25 15:00:00","2026.12.26 00:00:00") for line in rows]
        self.assertEqual(a.audit(before+after)["evidence"],"historical_match")
        self.assertEqual(a.audit(before+after+before)["evidence"],"unknown")
        invalid=[line.replace("2026.12.25","2026.99.25") for line in rows]
        self.assertEqual(a.audit(invalid)["evidence"],"unknown")
        self.assertEqual(a.audit(invalid+rows)["evidence"],"historical_match")
        # Unrelated future-looking log lines must not establish a high-water mark.
        unrelated=row("Unrelated debug text","23:59:59")
        self.assertEqual(a.audit([unrelated]+rows)["evidence"],"historical_match")
        self.assertEqual(a.audit(rows+[unrelated]+rows)["evidence"],"historical_match")
        self.assertNotIn("Unrelated debug text",str(a.audit(rows+[unrelated])))

    def test_relevant_pre_begin_and_malformed_rows_do_not_create_authority(self):
        rows=self.full_attempt()
        for extra in (row("Applying calibration to avatar...","15:01:00"),
                      bind("waist",a.EXPECTED["waist"],time="15:01:00")):
            self.assertEqual(a.audit([extra]+rows)["evidence"],"unknown")
            fresh=[line.replace("15:00:00","15:01:01") for line in rows]
            self.assertEqual(a.audit([extra]+rows+fresh)["evidence"],"historical_match")
        # Unparseable or noncanonical binding rows still poison this attempt,
        # but their timestamps must not prevent a later clean BEGIN.
        for malformed in (bind("waist","013",time="23:59:59"),
                          bind("waist",13,time="23:59:59")+" unexpected suffix",
                          bind("waist",13).split(" Debug",1)[1]):
            self.assertEqual(a.audit(rows+[malformed])["evidence"],"unknown")
            self.assertEqual(a.audit(rows+[malformed]+rows)["evidence"],"historical_match")

    def test_missing_or_shape_invalid_lifecycle_stamp_is_unknown_not_new_attempt(self):
        rows=self.full_attempt()
        for message in ("Preparing for calibration...", "Calibrating trackers...",
                        "Applying calibration to avatar... type: 11"):
            for malformed in (f"[IK Debug Log] {message}",
                              f"Debug      -  [VRCTrackingManager] [IK Debug Log] {message}",
                              f"2026.12.2 15:00:0 Debug      -  [VRCTrackingManager] [IK Debug Log] {message}",
                              f"bad-date bad-time Debug      -  [VRCTrackingManager] [IK Debug Log] {message}"):
                with self.subTest(message=message,malformed=malformed):
                    result=a.audit(rows+[malformed])
                    self.assertEqual(result["evidence"],"unknown")
                    self.assertEqual(result["status"],"complete")
                    self.assertEqual(result["primary_count"],8)
                    self.assertEqual(a.audit([malformed]+rows)["evidence"],"historical_match")
                    self.assertEqual(a.audit(rows+[malformed]+rows)["evidence"],"historical_match")
                    self.assertEqual(a.audit([malformed])["status"],"no_attempt")
        # Do not let an arbitrary user-chat quote of the marker/message affect evidence.
        for unrelated in ('2026.12.2 15:00:0 Debug - [UserChat] [IK Debug Log] Calibrating trackers...',
                          'Somebody wrote "[IK Debug Log] Applying calibration to avatar"',
                          '[IK Debug Log] Calibration settings are ordinary debug text'):
            self.assertEqual(a.audit(rows+[unrelated])["evidence"],"historical_match")

    def test_malformed_date_like_prefix_before_bare_or_tagged_marker(self):
        rows=self.full_attempt()
        for logger in ("[IK Debug Log]", "[VRCTrackingManager] [IK Debug Log]"):
            for stamp in ("2026.12.2 15:00:0", "2026.12.2", "15:00:0"):
                for message in ("Preparing for calibration...", "Calibrating trackers...",
                                "Applying calibration to avatar... type: 11",
                                "[Steam] Avatar calibration for tracker: vrfusion_tracker_waist as 13 (primary)"):
                    malformed=f"{stamp} {logger} {message}"
                    with self.subTest(logger=logger,stamp=stamp,message=message):
                        result=a.audit(rows+[malformed])
                        self.assertEqual(result["evidence"],"unknown")
                        self.assertEqual(result["status"],"complete")
                        self.assertEqual(result["bindings"],a.audit(rows)["bindings"])
                        self.assertIsNone(result["pending_since"])
                        self.assertEqual(a.audit([malformed])["status"],"no_attempt")
                        self.assertEqual(a.audit([malformed]+rows)["evidence"],"historical_match")
                        self.assertEqual(a.audit(rows+[malformed]+rows)["evidence"],"historical_match")
        for unrelated in ('bad-date bad-time [IK Debug Log] Calibrating trackers...',
                          '2026.12.25 15:00:00 Debug - [UserChat] [IK Debug Log] Preparing for calibration...',
                          'someone wrote [VRCTrackingManager] [IK Debug Log] Applying calibration to avatar'):
            self.assertEqual(a.audit(rows+[unrelated]),a.audit(rows))

    def test_invalid_calendar_lifecycle_is_uncertainty_only(self):
        rows=self.full_attempt()
        for message in ("Preparing for calibration...", "Calibrating trackers...",
                        "Applying calibration to avatar... type: 11"):
            malformed=row(message).replace("2026.12.25","2026.02.30")
            with self.subTest(message=message):
                result=a.audit(rows+[malformed])
                self.assertEqual(result["evidence"],"unknown")
                self.assertEqual(result["status"],"complete")
                self.assertEqual(result["time"],a.audit(rows)["time"])
                self.assertEqual(result["bindings"],a.audit(rows)["bindings"])
                self.assertIsNone(result["pending_since"])
                self.assertEqual(a.audit([malformed])["status"],"no_attempt")
                self.assertEqual(a.audit([malformed]+rows)["evidence"],"historical_match")
                self.assertEqual(a.audit(rows+[malformed]+rows)["evidence"],"historical_match")
        no_apply=rows[:1]+rows[2:]
        malformed=row("Applying calibration to avatar...").replace("2026.12.25","2026.02.30")
        self.assertEqual(a.audit(no_apply+[malformed])["status"],"incomplete")

    def test_logger_prefix_and_valid_date_chat_quote(self):
        rows=self.full_attempt()
        for message in ("Preparing for calibration...", "Calibrating trackers...",
                        "Applying calibration to avatar... type: 11",
                        "[Steam] Avatar calibration for tracker: vrfusion_tracker_waist as 24 (primary)"):
            quoted=row(message).replace("[VRCTrackingManager]","[UserChat]")
            self.assertEqual(a.audit(rows+[quoted]),a.audit(rows))
        for prefix in ("[VRCTrackingManager] [IK Debug Log]", "[IK Debug Log]"):
            simple=[line.replace("Debug      -  [VRCTrackingManager] [IK Debug Log]",prefix) for line in rows]
            self.assertEqual(a.audit(simple)["evidence"],"historical_match")

    def test_conflicting_primary_and_unexpected_secondary(self):
        for extra in (bind("waist", 24), bind("right_elbow", 22, "secondary"),
                      bind("waist", 13, "secondary")):
            result = a.audit(self.full_attempt() + [extra])
            self.assertEqual(result["evidence"], "observed_mismatch")

    def test_unknown_format_is_private_and_scoped_to_latest_attempt(self):
        rows = self.full_attempt()
        for extra in (bind("private_fixture", 1), bind("waist", "private_fixture"),
                      bind("waist", 13, "new_kind"), bind("waist", "9" * 5000),
                      bind("waist", 13) + " private_fixture", row("VRFusion_Tracker_v2"),
                      row("[Steam] Avatar calibration for tracker: VRFusion-v3")):
            result = a.audit(rows + [extra])
            self.assertEqual(result["evidence"], "unknown")
            self.assertNotIn("private_fixture", str(result))
            self.assertEqual(a.audit(rows + [extra] + rows)["evidence"], "historical_match")

    def test_correct_eight_and_secondary_not_counted(self):
        rows = [row("Calibrating trackers..."), row("Applying calibration to avatar... type: 11")]
        rows += [bind(name, role) for name, role in a.EXPECTED.items()]
        rows += [bind("left_elbow", 22, "secondary"), bind("right_elbow", 23, "secondary")]
        result = a.audit(rows)
        self.assertEqual(result["status"], "complete")
        self.assertEqual(result["primary_count"], 8)
        self.assertEqual(result["evidence"], "historical_match")
        self.assertEqual(result["missing"], [])
        self.assertEqual(result["unexpected_primary"], {})
        self.assertEqual(result["unexpected_secondary"], {})

    def test_swapped_and_missing_roles(self):
        result = a.audit([row("Calibrating trackers..."), row("Applying calibration to avatar..."), bind("left_knee", 11), bind("left_foot", 12), bind("right_elbow", 19), bind("right_elbow", 23, "secondary")])
        self.assertEqual(result["primary_count"], 3)
        self.assertEqual(result["evidence"], "observed_mismatch")
        self.assertIn("right_foot", result["missing"])
        self.assertEqual(result["unexpected_primary"]["left_knee"]["observed"], [11])
        self.assertEqual(result["unexpected_primary"]["left_foot"]["observed"], [12])

    def test_latest_attempt_only_and_pending(self):
        records = [row("Calibrating trackers..."), row("Applying calibration to avatar..."), bind("waist", 13),
                   row("Calibrating trackers...", "15:01:00"), row("Applying calibration to avatar...", "15:01:00"),
                   bind("right_foot", 12, time="15:01:00"), row("Preparing for calibration...", "15:02:00")]
        result = a.audit(records)
        self.assertEqual(result["status"], "pending")
        self.assertIn("waist", result["missing"])
        self.assertEqual(result["primary_count"], 1)

    def test_duplicate_and_unknown_serial(self):
        r = a.audit([row("Calibrating trackers..."), row("Applying calibration to avatar..."), bind("left_knee", 11), bind("left_foot", 11), bind("left_foot", 11), bind("unknown", 15)])
        self.assertEqual(r["primary_count"], 2)
        self.assertEqual(r["duplicate_primary_roles"], {"11": ["left_knee", "left_foot"]})
        self.assertNotIn("unknown", r["bindings"])

    def test_missing_and_incomplete(self):
        self.assertEqual(a.audit(["unrelated"]) ["status"], "no_attempt")
        self.assertEqual(a.audit([row("Calibrating trackers...")])["status"], "incomplete")

    def test_lifecycle_prefix_with_noncanonical_suffix_cannot_grant_or_reset(self):
        rows=self.full_attempt()
        no_apply=rows[:1]+rows[2:]
        for suffix in (" failed", "... type: 11 failed", "... type: 011", "... type: +11",
                       "... type: 99999999999", "... type: ١١", "ization"):
            with self.subTest(suffix=suffix):
                result=a.audit(no_apply+[row("Applying calibration to avatar"+suffix,"23:59:59")])
                self.assertEqual(result["status"],"incomplete")
                self.assertEqual(result["evidence"],"unknown")
                self.assertEqual(a.audit(no_apply+[row("Applying calibration to avatar"+suffix,"23:59:59")]+rows)["evidence"],"historical_match")
        for message in ("Calibrating trackers... cancelled", "Preparing for calibration... failed",
                        "Applying calibration to avatar failed"):
            with self.subTest(message=message):
                malformed=row(message,"23:59:59")
                result=a.audit(rows+[malformed])
                self.assertEqual(result["status"],"complete")
                self.assertEqual(result["primary_count"],8)
                self.assertIsNone(result["pending_since"])
                self.assertEqual(result["evidence"],"unknown")
                self.assertEqual(a.audit(rows+[malformed]+rows)["evidence"],"historical_match")
        for apply in ("Applying calibration to avatar", "Applying calibration to avatar...",
                      "Applying calibration to avatar... type: 11\t"):
            self.assertEqual(a.audit(rows[:1]+[row(apply)]+rows[2:])["evidence"],"historical_match")

    def test_preparation_fences_previous_attempt_even_before_new_begin(self):
        previous=[row("Calibrating trackers..."),bind("waist",13)]
        pending=previous+[row("Preparing for calibration...","15:01:00"),
                          row("Applying calibration to avatar...","15:01:01"),
                          bind("right_foot",12,time="15:01:02")]
        result=a.audit(pending)
        self.assertEqual(result["status"],"pending")
        self.assertEqual(result["evidence"],"unknown")
        self.assertEqual(result["bindings"],a.audit(previous)["bindings"])
        self.assertEqual(result["primary_count"],1)
        self.assertIn("apply_not_observed",a.audit(pending,explain=True)["diagnostics"]["reason_codes"])
        # Valid pending rows still set the high-water mark, so a stale BEGIN
        # cannot reclaim authority by hiding behind the PREP barrier.
        stale=[line.replace("15:00:00","15:01:01") for line in self.full_attempt()]
        fresh=[line.replace("15:00:00","15:01:03") for line in self.full_attempt()]
        self.assertEqual(a.audit(pending+stale)["evidence"],"unknown")
        self.assertEqual(a.audit(pending+fresh)["evidence"],"historical_match")

    def test_unique_binding_variants_are_bounded_and_overflow_is_unknown(self):
        rows=self.full_attempt()
        for role in range(1000,1100):
            rows.append(bind("waist",role))
        result=a.audit(rows)
        self.assertEqual(result["evidence"],"unknown")
        self.assertLessEqual(len(result["bindings"]["waist"]),32)
        self.assertEqual(a.audit(rows+self.full_attempt())["evidence"],"historical_match")
        limited=a.audit(rows,explain=True)
        self.assertIn("binding_variant_limit",limited["diagnostics"]["reason_codes"])
        self.assertEqual(limited["diagnostics"]["binding_variant_limit_per_tracker"],32)
        # An exact duplicate is harmless, and the next distinct variant after
        # the capacity boundary is rejected irrespective of primary/secondary.
        base=self.full_attempt()
        exact=base+[bind("waist",role) for role in range(1000,1031)]
        duplicates=exact+[bind("waist",1000)]*100
        self.assertEqual(a.audit(duplicates)["evidence"],"observed_mismatch")
        overflow=a.audit(duplicates+[bind("waist",13,"secondary")],explain=True)
        self.assertEqual(overflow["evidence"],"unknown")
        self.assertEqual(len(overflow["bindings"]["waist"]),32)
        self.assertIn("binding_variant_limit",overflow["diagnostics"]["reason_codes"])

    def test_explanation_is_opt_in_reason_scoped_and_never_grants_physical_proof(self):
        rows=self.full_attempt()
        cases=(
            ([],{"no_begin"}),
            (rows[:1]+rows[2:],{"apply_not_observed"}),
            (rows+[row("Preparing for calibration...","15:01:00"),bind("waist",24,time="15:01:01")],
             {"prepare_pending","pending_rows_ignored"}),
            (rows+[row("Applying calibration to avatar failed","23:59:59")],{"malformed_lifecycle"}),
            (rows+[row("Applying calibration to avatar").replace("2026.12.25","2026.02.30")],{"invalid_timestamp"}),
            (rows+[bind("waist",13,time="14:59:59")],{"timestamp_regression"}),
            (rows+[bind("waist","013")],{"malformed_binding"}),
            (rows+[bind("private_fixture",13)],{"unrecognized_binding"}),
            (rows[:-1],{"missing_primary"}),
            (rows+[bind("waist",24),bind("left_elbow",23,"secondary")],
             {"unexpected_primary","duplicate_primary","unexpected_secondary"}),
            (rows,{"historical_mapping_only"}),
        )
        for records,expected in cases:
            with self.subTest(expected=expected):
                default=a.audit(records)
                self.assertNotIn("diagnostics",default)
                result=a.audit(records,explain=True)
                details=result.pop("diagnostics")
                self.assertEqual(result,default)
                self.assertEqual(set(details["reason_codes"]),expected)
                self.assertEqual(len(details["next_steps"]),len(expected))
                self.assertFalse(details["physical_tracking_verified"])
                self.assertFalse(details["profile_changed_by_audit"])
                self.assertNotIn("private_fixture",str(details))
        # Fresh nonregressing BEGIN clears prior pending/format reasons.
        reset=a.audit(rows+[row("Preparing for calibration..."),bind("waist",24),
                            row("Applying calibration to avatar failed")]+rows,explain=True)
        self.assertEqual(reset["diagnostics"]["reason_codes"],["historical_mapping_only"])

    def test_cli_explain_uses_explicit_synthetic_log_and_redacts_missing_path(self):
        script=Path(a.__file__)
        with tempfile.TemporaryDirectory(prefix="vrfusion-audit-fixture-") as temp:
            path=Path(temp)/"fixture.log"
            rows=self.full_attempt()+[bind("private_fixture",13)]
            path.write_text("\n".join(rows)+"\n",encoding="utf-8")
            def run(args):
                return subprocess.run([sys.executable,str(script),"--log",str(path),*args],
                                      capture_output=True,text=True,timeout=10)
            plain=run([]);explained=run(["--explain"])
            self.assertEqual(plain.returncode,0);self.assertEqual(explained.returncode,0)
            self.assertEqual(plain.stderr,"");self.assertEqual(explained.stderr,"")
            payload=json.loads(explained.stdout);details=payload.pop("diagnostics")
            self.assertEqual(payload,json.loads(plain.stdout))
            self.assertEqual(details["reason_codes"],["unrecognized_binding"])
            self.assertNotIn("private_fixture",explained.stdout)
            path=Path(temp)/"private-path-does-not-exist.log"
            missing=run(["--explain"])
            self.assertEqual(missing.returncode,2)
            self.assertEqual(json.loads(missing.stdout)["diagnostics"]["reason_codes"],["unreadable_log"])
            self.assertNotIn(str(path),missing.stdout+missing.stderr)
            # No-log lookup is exercised in an isolated empty home only.
            with mock.patch.object(a.Path,"home",return_value=Path(temp)),contextlib.redirect_stdout(io.StringIO()) as capture:
                self.assertEqual(a.main(["--explain"]),2)
            no_log=json.loads(capture.getvalue())
            self.assertEqual(no_log["diagnostics"]["reason_codes"],["no_log"])
            self.assertNotIn(temp,capture.getvalue())


if __name__ == "__main__":
    unittest.main()
