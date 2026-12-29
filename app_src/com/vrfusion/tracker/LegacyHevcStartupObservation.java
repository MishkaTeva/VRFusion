package com.vrfusion.tracker;

/** Codec-thread-local, bounded observation of ordinary legacy Qualcomm HEVC startup.
 * No frame data, presentation timestamps, address, or identity is reported. */
final class LegacyHevcStartupObservation {
    static final int MAX_AUS = 8, MAX_US = 2_000_000;
    private final long started;
    private long firstAu, last;
    private Object owner;
    private boolean closed, capped, clockValid = true, readySeen, queueSeen, formatSeen, submittedSeen;
    private boolean acceptedAu, firstDone, secondDone, availableInput, terminal;
    private int aus, accepted, skipped, queued, timeouts, tooLarge, firstTimeoutAu, timeoutBeforeReady = -1;
    private int firstAttempts, firstUnavailable, secondAttempts, secondUnavailable;
    private int firstWaitTotal, firstWaitMax, secondWaitTotal, secondWaitMax;
    private int startToAu = -1, firstQueue = -1, firstFormat = -1, firstReady = -1, firstSubmitted = -1;

    LegacyHevcStartupObservation(long started) { this.started = last = started; }

    /** At entry of AU 9 close the observation, preserving the bounded sample for publication. */
    boolean canBegin() {
        if (aus == MAX_AUS) capped = true;
        return !closed && !capped;
    }
    boolean collecting() { return !closed && !capped && owner != null; }
    private boolean same(Object candidate) {
        if (candidate == null || owner != candidate) { closed = true; return false; }
        return !closed;
    }
    private boolean event(Object candidate) { return collecting() && same(candidate); }

    private boolean clock(long now) {
        if (!clockValid) return false;
        if (now < last || now - last < 0) { clockValid = false; return false; }
        last = now;
        return true;
    }
    private int delta(long from, long now) {
        if (!clock(now) || now < from || now - from < 0) { clockValid = false; return -1; }
        return (int)Math.min(MAX_US, (now - from) / 1000L);
    }
    private int sinceAu(long now) { return delta(firstAu, now); }

    boolean begin(Object candidate, boolean allowed, long now) {
        if (!canBegin()) return false;
        if (owner == null && candidate != null) {
            owner = candidate; firstAu = now; startToAu = delta(started, now);
        }
        if (!same(candidate)) return false;
        clock(now);
        aus++;
        acceptedAu = allowed; firstDone = secondDone = availableInput = terminal = false;
        if (allowed) accepted++; else skipped++;
        return allowed;
    }
    void dequeue(Object candidate, boolean second, boolean available, long before, long after) {
        if (!event(candidate) || !acceptedAu || terminal
                || (second ? !firstDone || secondDone || availableInput : firstDone)) return;
        if (second) secondDone = true; else firstDone = true;
        availableInput = available;
        // Only actual calls that completed are observed; no clock or availability inference.
        int us = clock(before) ? delta(before, after) : -1;
        if (second) {
            secondAttempts++; if (!available) secondUnavailable++;
            if (us >= 0) { secondWaitTotal = Math.min(MAX_US, secondWaitTotal + us); secondWaitMax = Math.max(secondWaitMax, us); }
        } else {
            firstAttempts++; if (!available) firstUnavailable++;
            if (us >= 0) { firstWaitTotal = Math.min(MAX_US, firstWaitTotal + us); firstWaitMax = Math.max(firstWaitMax, us); }
        }
    }
    void timeout(Object candidate, long now) {
        if (!event(candidate) || !acceptedAu || terminal || !secondDone || availableInput) return;
        terminal = true;
        clock(now); timeouts++;
        if (firstTimeoutAu == 0) { firstTimeoutAu = aus; timeoutBeforeReady = readySeen ? 0 : 1; }
    }
    void queued(Object candidate, long now) {
        if (!event(candidate) || !acceptedAu || terminal || !availableInput) return;
        terminal = true;
        queued++;
        if (!queueSeen) { queueSeen = true; firstQueue = sinceAu(now); }
        else clock(now);
    }
    void tooLarge(Object candidate, long now) {
        if (!event(candidate) || !acceptedAu || terminal || !availableInput) return;
        terminal = true;
        clock(now); tooLarge++;
    }
    void format(Object candidate, long now) {
        if (!event(candidate) || accepted == 0 || formatSeen) return;
        formatSeen = true; firstFormat = sinceAu(now);
    }
    void output(Object candidate, boolean ready, boolean submitted, long now) {
        if (!event(candidate) || accepted == 0) return;
        if (ready && !readySeen) { readySeen = true; firstReady = sinceAu(now); }
        if (submitted && !submittedSeen) { submittedSeen = true; firstSubmitted = sinceAu(now); }
    }
    void cancel() { closed = true; }
    private int time(int value) { return clockValid ? value : -1; }

    /** Called once in the existing first two-second sample, only while the same peer is current. */
    String finish(Object candidate) {
        if (!same(candidate) || owner == null || aus == 0) return "";
        closed = true;
        return " legacyStartupAus=" + aus + " startupAccepted=" + accepted + " startupSkipped=" + skipped
                + " startupQueued=" + queued + " startupTimeouts=" + timeouts + " startupTooLarge=" + tooLarge
                // The existing sample can expire inside the drain between dequeue calls.
                // Do not infer success or a final timeout for that unfinished accepted AU.
                + " startupIncompleteAu=" + (acceptedAu && !terminal ? aus : 0)
                + " startupFirstTimeoutAu=" + firstTimeoutAu
                + " startupTimeoutBeforeReady=" + timeoutBeforeReady + " startupCap=" + (capped ? 1 : 0)
                + " startupFirstCalls=" + firstAttempts + " startupFirstUnavailable=" + firstUnavailable
                + " startupFirstWaitTotalUs=" + time(firstAttempts == 0 ? -1 : firstWaitTotal)
                + " startupFirstWaitMaxUs=" + time(firstAttempts == 0 ? -1 : firstWaitMax)
                + " startupSecondCalls=" + secondAttempts + " startupSecondUnavailable=" + secondUnavailable
                + " startupSecondWaitTotalUs=" + time(secondAttempts == 0 ? -1 : secondWaitTotal)
                + " startupSecondWaitMaxUs=" + time(secondAttempts == 0 ? -1 : secondWaitMax)
                + " startupStartToAuUs=" + time(startToAu)
                + " startupFirstQueueUs=" + time(firstQueue) + " startupFirstFormatUs=" + time(firstFormat)
                + " startupFirstReadyUs=" + time(firstReady) + " startupFirstSubmittedUs=" + time(firstSubmitted);
    }
}
