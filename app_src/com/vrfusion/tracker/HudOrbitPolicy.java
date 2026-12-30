package com.vrfusion.tracker;

/**
 * Pure monotonic lifecycle policy for E3 static HUD pixel orbiting.
 *
 * <p>Applies strictly to the two static eye info cards in {@link MainActivity}
 * (never to stereo projection, IPD, divider, video surface, brightness policy,
 * or codecs). Offsets are bounded to {@code +/-2 px} integer steps matching the
 * existing 25 s table, with fail-closed neutral resets on hide, lifecycle
 * loss, non-monotonic time, or elapsed-time discontinuities so no catch-up or
 * drift can accumulate after pause, background, session, or Surface transitions.
 *
 * <p>Does not guarantee burn-in prevention. Main-looper confined.
 */
final class HudOrbitPolicy {
    static final long SHIFT_INTERVAL_MS = 25_000L;
    static final long MAX_GAP_MS = 50_000L;
    static final int MAX_OFFSET_PX = 2;

    static final class Offset {
        static final Offset NEUTRAL = new Offset(0, 0);

        final int x;
        final int y;

        private Offset(int x, int y) {
            this.x = x;
            this.y = y;
        }

        @Override
        public boolean equals(Object other) {
            if (this == other) return true;
            if (!(other instanceof Offset)) return false;
            Offset that = (Offset) other;
            return x == that.x && y == that.y;
        }

        @Override
        public int hashCode() {
            return 31 * x + y;
        }

        @Override
        public String toString() {
            return "(" + x + "," + y + ")";
        }
    }

    enum Reason {
        ANCHORED,
        HOLD,
        SHIFT,
        RESET_DISABLED,
        RESET_HIDDEN,
        RESET_DISALLOWED,
        RESET_NON_MONOTONIC,
        RESET_DISCONTINUITY,
        RESET_REVOKED
    }

    private static final Offset[] OFFSETS = {
            Offset.NEUTRAL,
            new Offset(2, 1),
            new Offset(1, 2),
            new Offset(-1, 2),
            new Offset(-2, 0),
            new Offset(-1, -2),
            new Offset(1, -2),
            new Offset(2, -1)
    };

    private int index = 0;
    private boolean anchored = false;
    private long lastTickMs = 0L;
    private long lastShiftMs = 0L;
    private Reason lastReason = Reason.RESET_REVOKED;

    static int offsetCount() {
        return OFFSETS.length;
    }

    static Offset offsetAt(int idx) {
        return OFFSETS[idx];
    }

    Offset current() {
        return OFFSETS[index];
    }

    int index() {
        return index;
    }

    boolean isAnchored() {
        return anchored;
    }

    Reason lastReason() {
        return lastReason;
    }

    Offset reset() {
        return reset(Reason.RESET_REVOKED);
    }

    Offset reset(Reason reason) {
        index = 0;
        anchored = false;
        lastTickMs = 0L;
        lastShiftMs = 0L;
        lastReason = reason != null ? reason : Reason.RESET_REVOKED;
        return Offset.NEUTRAL;
    }

    /**
     * Evaluate one monotonic UI tick and return the bounded pixel offset that
     * should be applied to both static eye info boxes.
     *
     * <p>The first allowed tick anchors at neutral {@code (0, 0)} rather than
     * jumping immediately when {@code nowMs > SHIFT_INTERVAL_MS}. Any gap over
     * {@link #MAX_GAP_MS} or rollback resets to neutral without catch-up.
     */
    Offset update(boolean enabled, boolean hudVisible, boolean lifecycleAllowed, long nowMs) {
        if (!enabled) return reset(Reason.RESET_DISABLED);
        if (!hudVisible) return reset(Reason.RESET_HIDDEN);
        if (!lifecycleAllowed) return reset(Reason.RESET_DISALLOWED);
        if (nowMs < 0L) return reset(Reason.RESET_NON_MONOTONIC);

        if (!anchored) {
            index = 0;
            anchored = true;
            lastTickMs = nowMs;
            lastShiftMs = nowMs;
            lastReason = Reason.ANCHORED;
            return Offset.NEUTRAL;
        }

        if (nowMs < lastTickMs) {
            return reset(Reason.RESET_NON_MONOTONIC);
        }

        if (nowMs - lastTickMs > MAX_GAP_MS) {
            return reset(Reason.RESET_DISCONTINUITY);
        }

        lastTickMs = nowMs;

        if (nowMs - lastShiftMs >= SHIFT_INTERVAL_MS) {
            index = (index + 1) % OFFSETS.length;
            lastShiftMs = nowMs;
            lastReason = Reason.SHIFT;
            return OFFSETS[index];
        }

        lastReason = Reason.HOLD;
        return OFFSETS[index];
    }
}
