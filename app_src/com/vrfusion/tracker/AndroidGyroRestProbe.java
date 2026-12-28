package com.vrfusion.tracker;

/**
 * One explicit, local resting-gyro diagnostic. The owner supplies current
 * activity/dialog eligibility and calls cancel synchronously on lifecycle loss.
 * All methods, callbacks and timer actions are serialized on the UI thread;
 * the host seams deliberately contain no Android, I/O or tracking state.
 */
final class AndroidGyroRestProbe {
    enum Kind { GYROSCOPE, ACCELEROMETER }
    enum Start { STARTED, BUSY, INELIGIBLE, UNAVAILABLE }
    enum End { MEASURED, MOTION, UNKNOWN, UNAVAILABLE }

    interface Clock { long nowNs(); }
    interface Scope { boolean current(); }
    interface Listener {
        void sample(Kind kind, long timestampNs, double x, double y, double z);
    }
    interface Source {
        boolean register(Kind kind, Listener listener);
        // Unregister this generation's dedicated listener from both sensors.
        void unregister(Listener listener);
    }
    interface Timer {
        boolean schedule(Runnable task, long delayNs);
        void cancel(Runnable task);
    }
    interface Sink { void complete(Completion completion); }

    // The Android adapter owns one instance for the process lifetime, not
    // per Activity/dialog. Uncertain native retirement is irreversible
    // within that lifetime and never bypassed by constructing a new probe.
    static final class ProcessGate {
        private Object owner;
        private boolean uncertain;

        synchronized boolean acquire(Object token) {
            if (token == null || uncertain || owner != null) return false;
            owner = token;
            return true;
        }

        synchronized void release(Object token, boolean confirmedRetired) {
            if (token == null || owner != token) return;
            owner = null;
            if (!confirmedRetired) uncertain = true;
        }
    }

    static final class Completion {
        final End end;
        final GyroRestDiagnostic.Result result;

        private Completion(End end, GyroRestDiagnostic.Result result) {
            this.end = end;
            this.result = result;
        }
    }

    private final Clock clock;
    private final Source source;
    private final Timer timer;
    private long generation;
    private Session active;
    private Session starting;
    private boolean cleaning;
    private Session cleaningSession;
    // A thrown unregister cannot establish successful resource retirement.
    // Never start another listener on that source lifetime in this case.
    private boolean sourceBroken;

    AndroidGyroRestProbe(Clock clock, Source source, Timer timer) {
        this.clock = clock;
        this.source = source;
        this.timer = timer;
    }

    private final class Session {
        final long generation;
        final long startedNs;
        final long deadlineNs;
        final Scope scope;
        final Sink sink;
        final GyroRestDiagnostic estimator;
        final Listener listener;
        final Runnable timeout;
        long lastClockNs;
        boolean registrationAttempted;
        boolean timerAttempted;
        boolean armed;
        boolean retired;
        boolean cleaned;
        Completion pending;

        Session(long generation, long startedNs, long deadlineNs, Scope scope, Sink sink) {
            this.generation = generation;
            this.startedNs = startedNs;
            this.deadlineNs = deadlineNs;
            this.scope = scope;
            this.sink = sink;
            this.estimator = new GyroRestDiagnostic(startedNs);
            this.lastClockNs = startedNs;
            this.listener = (kind, timestampNs, x, y, z) ->
                    onSample(this, kind, timestampNs, x, y, z);
            this.timeout = () -> onTimeout(this);
        }
    }

    boolean running() { return active != null; }

    private static boolean eligible(Scope scope) {
        if (scope == null) return false;
        try { return scope.current(); }
        catch (RuntimeException ignored) { return false; }
    }

    private long clockNow() {
        try { return clock.nowNs(); }
        catch (RuntimeException ignored) { return -1; }
    }

    private boolean owns(Session session) {
        return active == session && !session.retired && session.generation == generation;
    }

    private boolean scopeCurrent(Session session) {
        if (!owns(session)) return false;
        if (!eligible(session.scope) || !owns(session)) {
            retire(session, null);
            return false;
        }
        return true;
    }

    private boolean clockCurrent(Session session, long now) {
        if (now < session.startedNs || now < session.lastClockNs) return false;
        session.lastClockNs = now;
        return true;
    }

    /**
     * Starts only on an explicit caller action. STARTED means accepted, not
     * proof that it is still running (a seam could complete synchronously).
     * Registration and scheduling failure return a fixed unavailable status;
     * no automatic retry or fallback is attempted.
     */
    Start start(Scope scope, Sink sink) {
        if (active != null || starting != null || cleaning) return Start.BUSY;
        if (sourceBroken || clock == null || source == null || timer == null
                || generation == Long.MAX_VALUE) return Start.UNAVAILABLE;
        if (sink == null || scope == null) return Start.INELIGIBLE;
        // No arithmetic wrap, no future or synthetic zero receipt.
        long now = clockNow();
        if (now <= 0 || now > Long.MAX_VALUE - GyroRestDiagnostic.MAX_DURATION_NS) {
            return Start.UNAVAILABLE;
        }

        Session session = new Session(++generation, now,
                now + GyroRestDiagnostic.MAX_DURATION_NS, scope, sink);
        active = session;
        starting = session;
        try {
            if (!scopeCurrent(session)) return Start.INELIGIBLE;
            // Mark before calling the external seam. A partial failure (even
            // an exception) must unregister the same listener exactly once.
            session.registrationAttempted = true;
            if (!source.register(Kind.GYROSCOPE, session.listener)) {
                retire(session, null);
                return Start.UNAVAILABLE;
            }
            if (!scopeCurrent(session)) return Start.INELIGIBLE;
            if (!source.register(Kind.ACCELEROMETER, session.listener)) {
                retire(session, null);
                return Start.UNAVAILABLE;
            }
            if (!scopeCurrent(session)) return Start.INELIGIBLE;
            long checked = clockNow();
            if (!clockCurrent(session, checked) || checked >= session.deadlineNs) {
                retire(session, null);
                return Start.UNAVAILABLE;
            }
            // One wall-clock deadline, including registration time. A timer
            // can still run if neither sensor delivers callbacks. On Android,
            // delayed main-thread dispatch is not a hard real-time guarantee.
            session.armed = true;
            session.timerAttempted = true;
            if (!timer.schedule(session.timeout, session.deadlineNs - checked)) {
                retire(session, null);
                return Start.UNAVAILABLE;
            }
            if (owns(session) && !scopeCurrent(session)) return Start.INELIGIBLE;
            return Start.STARTED;
        } catch (RuntimeException ignored) {
            retire(session, null);
            return Start.UNAVAILABLE;
        } finally {
            starting = null;
            // Defensive reentrancy: cancellation during register revokes the
            // generation immediately, but cleanup waits until register returns.
            if (!owns(session)) cleanup(session);
        }
    }

    void cancel() {
        Session session = active;
        if (session != null) retire(session, null);
        // A reentrant explicit cancellation during registration retirement or
        // source cleanup also revokes a not-yet-delivered result.
        if (starting != null && starting.retired) starting.pending = null;
        if (cleaningSession != null) cleaningSession.pending = null;
    }

    private void onSample(Session session, Kind kind, long timestampNs,
                          double x, double y, double z) {
        if (!owns(session) || !session.armed) return;
        // Actual host receipt is captured before checking the scope or
        // evaluating samples. Android supplies the same boot monotonic base.
        long received = clockNow();
        if (!scopeCurrent(session)) return;
        if (!clockCurrent(session, received)) {
            retire(session, new Completion(End.UNKNOWN, null));
            return;
        }
        if (received >= session.deadlineNs) {
            evaluate(session, received, true);
            return;
        }
        // Never feed cached pre-consent samples into the new estimator.
        if (timestampNs > 0 && timestampNs < session.startedNs) return;
        if (kind == null) {
            retire(session, new Completion(End.UNKNOWN, null));
            return;
        }
        boolean accepted = kind == Kind.GYROSCOPE
                ? session.estimator.gyro(timestampNs, received, x, y, z)
                : session.estimator.accel(timestampNs, received, x, y, z);
        // A false sample result is terminal, not permission to silently skip
        // bad/motion evidence and continue a new measurement.
        evaluate(session, received, !accepted);
    }

    private void onTimeout(Session session) {
        if (!owns(session) || !session.armed) return;
        long now = clockNow();
        if (!scopeCurrent(session)) return;
        if (!clockCurrent(session, now) || now < session.deadlineNs) {
            // ceil-delay scheduler should not fire early; fail closed rather
            // than silently extending/restarting the measurement.
            retire(session, new Completion(End.UNKNOWN, null));
            return;
        }
        evaluate(session, now, true);
    }

    private void evaluate(Session session, long now, boolean mustFinish) {
        if (!scopeCurrent(session)) return;
        GyroRestDiagnostic.Outcome outcome = session.estimator.evaluate(now);
        switch (outcome.verdict) {
            case MEASURED:
                retire(session, outcome.result == null
                        ? new Completion(End.UNKNOWN, null)
                        : new Completion(End.MEASURED, outcome.result));
                break;
            case MOTION:
                retire(session, new Completion(End.MOTION, null));
                break;
            case UNKNOWN:
                retire(session, new Completion(End.UNKNOWN, null));
                break;
            case COLLECTING:
                if (mustFinish) retire(session, new Completion(End.UNKNOWN, null));
                break;
        }
    }

    private void retire(Session session, Completion completion) {
        if (session.retired) return;
        session.retired = true;
        session.armed = false;
        session.pending = completion;
        if (active == session) active = null; // revoke before ANY external cleanup
        session.estimator.cancel();
        if (starting != session) cleanup(session);
    }

    private void cleanup(Session session) {
        if (session.cleaned) return;
        session.cleaned = true;
        cleaning = true;
        cleaningSession = session;
        Completion completion = null;
        try {
            if (session.timerAttempted) {
                try { timer.cancel(session.timeout); }
                catch (RuntimeException ignored) { /* revoked late timer cannot publish */ }
            }
            if (session.registrationAttempted) {
                try { source.unregister(session.listener); }
                catch (RuntimeException ignored) {
                    sourceBroken = true;
                    if (session.pending != null) session.pending = new Completion(End.UNAVAILABLE, null);
                }
            }
            // Scope may have changed or an explicit cancel may have occurred
            // during cleanup. A new start is fenced until cleanup retires.
            if (session.pending != null && generation == session.generation && active == null
                    && eligible(session.scope)) completion = session.pending;
            session.pending = null;
        } finally {
            cleaningSession = null;
            cleaning = false;
        }
        if (completion != null) {
            try { session.sink.complete(completion); }
            catch (RuntimeException ignored) { /* no raw diagnostic/error logging */ }
        }
    }
}
