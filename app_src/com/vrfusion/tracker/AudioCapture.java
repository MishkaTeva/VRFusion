package com.vrfusion.tracker;

import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import java.util.function.Predicate;
import java.util.function.Supplier;

/** Native capture resources: partial creation must follow the same fail-closed release path. */
final class AudioCapture<T> {
    private final Consumer<T> stop;
    private final Consumer<T> release;
    private final Runnable onUncertain;
    private volatile boolean uncertain;

    AudioCapture(Consumer<T> stop, Consumer<T> release, Runnable onUncertain) {
        this.stop = stop;
        this.release = release;
        this.onUncertain = onUncertain;
    }

    boolean uncertain() { return uncertain; }

    /** One atomic opt-in snapshot; even an off/on transition revokes the old stamp. */
    static final class Intent {
        private volatile long stamp;
        synchronized void setWanted(boolean wanted) {
            if (wanted() != wanted) stamp++;
        }
        boolean wanted() { return (stamp & 1L) != 0; }
        long stamp() { return stamp; }
        boolean current(long candidate) { return (candidate & 1L) != 0 && candidate == stamp; }
    }

    enum Ownership { ACQUIRED, BUSY, REVOKED, UNAVAILABLE }

    /** Retry only a known temporary ownership conflict, within one opt-in. */
    static final class OwnershipAttempt {
        static final long BUSY_RETRY_MS = 2_000L;
        private long busySince = -1L;
        private boolean terminal;

        void reset() {
            busySince = -1L;
            terminal = false;
        }

        Ownership attempt(AtomicBoolean occupied, BooleanSupplier eligible,
                BooleanSupplier permitted, BooleanSupplier uncertain, long now) {
            if (!eligible.getAsBoolean()) return Ownership.REVOKED;
            if (terminal || !permitted.getAsBoolean() || uncertain.getAsBoolean()
                    || (busySince >= 0L && now - busySince >= BUSY_RETRY_MS)) {
                terminal = true;
                return Ownership.UNAVAILABLE;
            }
            if (!occupied.compareAndSet(false, true)) {
                if (busySince < 0L) busySince = now;
                return Ownership.BUSY;
            }
            boolean acquired = false;
            try {
                // A former owner may have quarantined its resource just before
                // releasing the flag. Never start a new capture in that case.
                if (!eligible.getAsBoolean()) return Ownership.REVOKED;
                if (!permitted.getAsBoolean() || uncertain.getAsBoolean()) {
                    terminal = true;
                    return Ownership.UNAVAILABLE;
                }
                acquired = true;
                return Ownership.ACQUIRED;
            } finally {
                // Clear only the flag acquired by this attempt.
                if (!acquired) occupied.set(false);
            }
        }
    }

    private boolean allowed(BooleanSupplier wanted) {
        return !uncertain && wanted.getAsBoolean();
    }

    /** Exclusive capture ownership. Recheck opt-in around each potentially blocking native step. */
    T start(BooleanSupplier wanted, Supplier<T> allocate, Predicate<T> initialize, Predicate<T> activate) {
        if (!allowed(wanted)) return null;
        T candidate = null;
        boolean transferred = false;
        try {
            candidate = allocate.get();
            if (candidate == null || !allowed(wanted) || !initialize.test(candidate)) return null;
            if (!allowed(wanted) || !activate.test(candidate) || !allowed(wanted)) return null;
            transferred = true;
            return candidate;
        } catch (RuntimeException unavailable) {
            return null;
        } finally {
            if (!transferred) close(candidate);
        }
    }

    void close(T candidate) {
        if (candidate == null) return;
        try { stop.accept(candidate); }
        catch (RuntimeException ignored) {}
        try { release.accept(candidate); }
        catch (RuntimeException failed) {
            // Do not allocate a replacement while native release is uncertain.
            uncertain = true;
            onUncertain.run();
        }
    }
}
