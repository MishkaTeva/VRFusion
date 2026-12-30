package com.vrfusion.tracker;

public final class HudOrbitPolicyTest {
    private static int checks = 0;

    private static void check(boolean condition, String message) {
        checks++;
        if (!condition) throw new AssertionError(message);
    }

    private static void checkEq(Object actual, Object expected, String message) {
        check(expected == null ? actual == null : expected.equals(actual),
                message + " (expected=" + expected + ", actual=" + actual + ")");
    }

    private static void testTableParityAndBounds() {
        checkEq(HudOrbitPolicy.offsetCount(), 8, "expected 8 existing orbit steps");
        int[][] expected = {
                {0, 0}, {2, 1}, {1, 2}, {-1, 2}, {-2, 0}, {-1, -2}, {1, -2}, {2, -1}
        };
        for (int i = 0; i < expected.length; i++) {
            HudOrbitPolicy.Offset o = HudOrbitPolicy.offsetAt(i);
            checkEq(o.x, expected[i][0], "x mismatch at index " + i);
            checkEq(o.y, expected[i][1], "y mismatch at index " + i);
            check(Math.abs(o.x) <= HudOrbitPolicy.MAX_OFFSET_PX, "x out of bounds at " + i);
            check(Math.abs(o.y) <= HudOrbitPolicy.MAX_OFFSET_PX, "y out of bounds at " + i);
        }
        checkEq(HudOrbitPolicy.offsetAt(0), HudOrbitPolicy.Offset.NEUTRAL, "index 0 must be neutral");
    }

    private static void testInitialAnchorDoesNotJumpOnLargeElapsedTime() {
        HudOrbitPolicy p = new HudOrbitPolicy();
        long bootUptimeMs = 7_200_000L; // 2 hours since boot, like real elapsedRealtime()
        HudOrbitPolicy.Offset first = p.update(true, true, true, bootUptimeMs);
        checkEq(first, HudOrbitPolicy.Offset.NEUTRAL, "first tick must anchor at neutral");
        checkEq(p.index(), 0, "first tick index must stay 0");
        check(p.isAnchored(), "policy must be anchored after first valid tick");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.ANCHORED, "reason must be ANCHORED");

        HudOrbitPolicy.Offset justBefore = p.update(true, true, true, bootUptimeMs + 24_999L);
        checkEq(justBefore, HudOrbitPolicy.Offset.NEUTRAL, "must not shift before 25s");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.HOLD, "reason must be HOLD");

        HudOrbitPolicy.Offset atBoundary = p.update(true, true, true, bootUptimeMs + 25_000L);
        checkEq(atBoundary, HudOrbitPolicy.offsetAt(1), "must shift exactly at 25s");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.SHIFT, "reason must be SHIFT");
    }

    private static void testDeterministicCycleAndNoDrift() {
        HudOrbitPolicy p = new HudOrbitPolicy();
        long t = 100_000L;
        checkEq(p.update(true, true, true, t), HudOrbitPolicy.Offset.NEUTRAL, "anchor");
        // 1000 seconds in 100ms ticks = 40 shifts = 5 full cycles of 8 offsets.
        for (int step = 1; step <= 10_000; step++) {
            t += 100L;
            HudOrbitPolicy.Offset o = p.update(true, true, true, t);
            int expectedIdx = (step / 250) % 8;
            checkEq(p.index(), expectedIdx, "deterministic index at step " + step);
            checkEq(o, HudOrbitPolicy.offsetAt(expectedIdx), "deterministic offset at step " + step);
            check(Math.abs(o.x) <= 2 && Math.abs(o.y) <= 2, "always bounded within +/-2 px");
        }
        checkEq(p.current(), HudOrbitPolicy.Offset.NEUTRAL, "exact wrap to neutral after 5 cycles");
    }

    private static void testNoCatchUpOnLongElapsedGapInsideMaxGap() {
        HudOrbitPolicy p = new HudOrbitPolicy();
        long t0 = 50_000L;
        checkEq(p.update(true, true, true, t0), HudOrbitPolicy.Offset.NEUTRAL, "anchor");
        // Single 49s jump (<= MAX_GAP_MS): must shift ONCE (not catch up by 2 steps),
        // and must wait a full new 25s before shifting again.
        HudOrbitPolicy.Offset jumped = p.update(true, true, true, t0 + 49_000L);
        checkEq(p.index(), 1, "must advance exactly 1 step on 49s gap");
        checkEq(jumped, HudOrbitPolicy.offsetAt(1), "offset matches index 1");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.SHIFT, "reason SHIFT");

        checkEq(p.update(true, true, true, t0 + 49_100L), HudOrbitPolicy.offsetAt(1),
                "no burst catch-up on next tick");
        checkEq(p.update(true, true, true, t0 + 73_999L), HudOrbitPolicy.offsetAt(1),
                "must hold full 25s from actual shift time");
        checkEq(p.update(true, true, true, t0 + 74_000L), HudOrbitPolicy.offsetAt(2),
                "shifts to index 2 after full 25s");
    }

    private static void testDiscontinuityAndRollbackResetToNeutral() {
        HudOrbitPolicy p = new HudOrbitPolicy();
        long t0 = 10_000L;
        p.update(true, true, true, t0);
        p.update(true, true, true, t0 + 25_000L);
        checkEq(p.index(), 1, "moved to index 1");

        // Gap > MAX_GAP_MS (e.g. background sleep / UI stall) resets to neutral without catch-up.
        HudOrbitPolicy.Offset disc = p.update(true, true, true, t0 + 25_000L + HudOrbitPolicy.MAX_GAP_MS + 1L);
        checkEq(disc, HudOrbitPolicy.Offset.NEUTRAL, "discontinuity must reset to neutral");
        check(!p.isAnchored(), "discontinuity must clear anchor");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.RESET_DISCONTINUITY, "reason RESET_DISCONTINUITY");

        long tResume = 500_000L;
        checkEq(p.update(true, true, true, tResume), HudOrbitPolicy.Offset.NEUTRAL,
                "first tick after discontinuity re-anchors at neutral");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.ANCHORED, "reason ANCHORED");
        checkEq(p.update(true, true, true, tResume + 25_000L), HudOrbitPolicy.offsetAt(1),
                "shifts cleanly after full 25s");

        // Monotonic rollback resets to neutral.
        HudOrbitPolicy.Offset back = p.update(true, true, true, tResume + 24_999L);
        checkEq(back, HudOrbitPolicy.Offset.NEUTRAL, "rollback must reset to neutral");
        check(!p.isAnchored(), "rollback must clear anchor");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.RESET_NON_MONOTONIC, "reason RESET_NON_MONOTONIC");

        // Negative elapsed timestamp rejected.
        p.update(true, true, true, 1_000L);
        HudOrbitPolicy.Offset neg = p.update(true, true, true, -5L);
        checkEq(neg, HudOrbitPolicy.Offset.NEUTRAL, "negative timestamp resets to neutral");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.RESET_NON_MONOTONIC, "negative reason");
    }

    private static void testHideDisabledDisallowedAndRevokeResets() {
        HudOrbitPolicy p = new HudOrbitPolicy();
        long t = 1_000L;
        p.update(true, true, true, t);
        t += 25_000L;
        checkEq(p.update(true, true, true, t), HudOrbitPolicy.offsetAt(1), "shifted to 1");

        // Hide HUD -> neutral, clears anchor.
        checkEq(p.update(true, false, true, t + 100L), HudOrbitPolicy.Offset.NEUTRAL, "hide resets");
        check(!p.isAnchored(), "hide clears anchor");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.RESET_HIDDEN, "reason RESET_HIDDEN");

        // Show HUD later -> starts at neutral and waits full 25s.
        t += 30_000L;
        checkEq(p.update(true, true, true, t), HudOrbitPolicy.Offset.NEUTRAL, "reshow anchors neutral");
        checkEq(p.update(true, true, true, t + 25_000L), HudOrbitPolicy.offsetAt(1), "shifts after 25s");

        // Lifecycle disallowed (pause / focus loss / dialog) -> neutral.
        checkEq(p.update(true, true, false, t + 25_100L), HudOrbitPolicy.Offset.NEUTRAL, "disallowed resets");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.RESET_DISALLOWED, "reason RESET_DISALLOWED");

        // Opt-out disabled -> neutral.
        t += 40_000L;
        p.update(true, true, true, t);
        p.update(true, true, true, t + 25_000L);
        checkEq(p.update(false, true, true, t + 25_100L), HudOrbitPolicy.Offset.NEUTRAL, "disabled resets");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.RESET_DISABLED, "reason RESET_DISABLED");

        // Explicit revoke (surface change / session stop / destroy) -> neutral.
        t += 40_000L;
        p.update(true, true, true, t);
        p.update(true, true, true, t + 25_000L);
        checkEq(p.reset(), HudOrbitPolicy.Offset.NEUTRAL, "explicit reset returns neutral");
        check(!p.isAnchored(), "explicit reset clears anchor");
        checkEq(p.index(), 0, "explicit reset zeros index");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.RESET_REVOKED, "reason RESET_REVOKED");
    }

    private static void testDuplicateTimestampsStayStable() {
        HudOrbitPolicy p = new HudOrbitPolicy();
        checkEq(p.update(true, true, true, 5_000L), HudOrbitPolicy.Offset.NEUTRAL, "anchor");
        checkEq(p.update(true, true, true, 5_000L), HudOrbitPolicy.Offset.NEUTRAL, "dup stays neutral");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.HOLD, "dup is HOLD");
        checkEq(p.update(true, true, true, 30_000L), HudOrbitPolicy.offsetAt(1), "shift at 30s");
        checkEq(p.update(true, true, true, 30_000L), HudOrbitPolicy.offsetAt(1), "dup stays at index 1");
        checkEq(p.lastReason(), HudOrbitPolicy.Reason.HOLD, "dup after shift is HOLD");
    }

    private static void testLongOverflowBoundary() {
        HudOrbitPolicy p = new HudOrbitPolicy();
        long nearMax = Long.MAX_VALUE - 30_000L;
        checkEq(p.update(true, true, true, nearMax), HudOrbitPolicy.Offset.NEUTRAL, "anchor near MAX_VALUE");
        checkEq(p.update(true, true, true, nearMax + 25_000L), HudOrbitPolicy.offsetAt(1),
                "shift cleanly near MAX_VALUE");
        checkEq(p.update(true, true, true, nearMax + 30_000L), HudOrbitPolicy.offsetAt(1),
                "hold at MAX_VALUE");
    }

    public static void main(String[] args) {
        testTableParityAndBounds();
        testInitialAnchorDoesNotJumpOnLargeElapsedTime();
        testDeterministicCycleAndNoDrift();
        testNoCatchUpOnLongElapsedGapInsideMaxGap();
        testDiscontinuityAndRollbackResetToNeutral();
        testHideDisabledDisallowedAndRevokeResets();
        testDuplicateTimestampsStayStable();
        testLongOverflowBoundary();
        System.out.println("HudOrbitPolicyTest PASS (" + checks + " checks)");
    }
}
