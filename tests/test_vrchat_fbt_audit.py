import importlib.util
from pathlib import Path
import unittest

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


if __name__ == "__main__":
    unittest.main()
