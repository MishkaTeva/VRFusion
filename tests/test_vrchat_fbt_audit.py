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


if __name__ == "__main__":
    unittest.main()
