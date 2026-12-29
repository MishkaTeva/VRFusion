package com.vrfusion.tracker;

/**
 * Bounded, explicitly started local observation of a proximity sensor's
 * reported value. No headset presence inference; on-change silence is not
 * fresh evidence. All operations and seams run on the main looper.
 */
final class LocalProximityProbe {
    static final long MAX_DURATION_NS = 8_000_000_000L;
    static final long FRESH_NS = 2_000_000_000L;

    enum Start { STARTED, BUSY, INELIGIBLE, UNAVAILABLE }
    enum State { NEAR, FAR, UNKNOWN }

    static final class Reading {
        final State state;
        final long ageNs; // -1 when no current, finite observation
        private Reading(State state, long ageNs) { this.state=state; this.ageNs=ageNs; }
    }

    private static final Reading UNKNOWN = new Reading(State.UNKNOWN, -1L);
    interface Clock { long nowNs(); }
    interface Scope { boolean current(); }
    interface Listener { void sample(long timestampNs, double distanceCm, double maxRangeCm); }
    interface Source {
        boolean register(Listener listener);
        void unregister(Listener listener);
    }
    interface Timer {
        boolean schedule(Runnable task, long delayNs);
        void cancel(Runnable task);
    }

    /** The Android adapter uses one process-wide gate. A thrown native
     * retirement never permits another registration to bypass uncertainty. */
    static final class ProcessGate {
        private Object owner;
        private boolean uncertain;
        synchronized boolean acquire(Object token) {
            if (token==null || owner!=null || uncertain) return false;
            owner=token;
            return true;
        }
        synchronized void release(Object token, boolean confirmedRetired) {
            if (token==null || owner!=token) return;
            owner=null;
            if (!confirmedRetired) uncertain=true;
        }
    }

    private final Clock clock;
    private final Source source;
    private final Timer timer;
    private Session active, starting;
    private boolean cleaning, sourceBroken;

    private final class Session {
        final Scope scope;
        final long startNs, deadlineNs;
        final Listener listener;
        final Runnable timeout;
        long lastClockNs, lastStampNs;
        double maxRange=Double.NaN, lastDistance=Double.NaN;
        State state=State.UNKNOWN;
        boolean registrationAttempted, timerAttempted, retired, cleaned;

        Session(Scope scope,long now) {
            this.scope=scope;
            startNs=lastClockNs=now;
            deadlineNs=now+MAX_DURATION_NS;
            listener=(stamp,distance,max)->onSample(this,stamp,distance,max);
            timeout=()->retire(this); // early/late wake both fail closed, never extend the window
        }
    }

    LocalProximityProbe(Clock clock,Source source,Timer timer) {
        this.clock=clock;this.source=source;this.timer=timer;
    }

    boolean running() { return active!=null && starting==null; }

    private long clockNow() {
        try { return clock.nowNs(); }
        catch (RuntimeException unavailable) { return -1L; }
    }

    private boolean owns(Session session) { return active==session && !session.retired; }

    private boolean current(Session session) {
        if (!owns(session)) return false;
        boolean allowed;
        try { allowed=session.scope.current(); }
        catch (RuntimeException unavailable) { allowed=false; }
        if (!allowed || !owns(session)) { retire(session); return false; }
        return true;
    }

    private boolean clockCurrent(Session session,long now) {
        if (!owns(session)) return false;
        if (now<session.startNs || now<session.lastClockNs || now>=session.deadlineNs) {
            retire(session);
            return false;
        }
        session.lastClockNs=now;
        return true;
    }

    Start start(Scope scope) {
        if (active!=null || starting!=null || cleaning) return Start.BUSY;
        if (sourceBroken || clock==null || source==null || timer==null) return Start.UNAVAILABLE;
        if (scope==null) return Start.INELIGIBLE;
        long now=clockNow();
        if (now<=0 || now>Long.MAX_VALUE-MAX_DURATION_NS) return Start.UNAVAILABLE;
        Session session=new Session(scope,now);
        active=starting=session;
        try {
            if (!current(session)) return Start.INELIGIBLE;
            // Mark before calling the external seam. A partial failure (even
            // an exception) must retire exactly the attempted listener.
            session.registrationAttempted=true;
            if (!source.register(session.listener)) {
                retire(session);
                return Start.UNAVAILABLE;
            }
            if (!current(session)) return Start.INELIGIBLE;
            long checked=clockNow();
            if (!clockCurrent(session,checked)) return Start.UNAVAILABLE;
            // A single deadline includes registration time and also handles
            // an on-change sensor that emits no event at all.
            session.timerAttempted=true;
            if (!timer.schedule(session.timeout,session.deadlineNs-checked)) {
                retire(session);
                return Start.UNAVAILABLE;
            }
            return current(session)?Start.STARTED:Start.INELIGIBLE;
        } catch (RuntimeException unavailable) {
            retire(session);
            return Start.UNAVAILABLE;
        } finally {
            starting=null;
            if (!owns(session)) cleanup(session);
        }
    }

    void cancel() {
        Session session=active;
        if (session!=null) retire(session);
    }

    Reading reading() {
        Session session=active;
        if (session==null || starting!=null || !current(session)) return UNKNOWN;
        long now=clockNow();
        if (!clockCurrent(session,now) || !current(session)) return UNKNOWN;
        if (session.state==State.UNKNOWN || session.lastStampNs<=0) return UNKNOWN;
        long age=now-session.lastStampNs;
        if (age<0 || age>=FRESH_NS) {
            session.state=State.UNKNOWN;
            return UNKNOWN;
        }
        return new Reading(session.state,age);
    }

    private void onSample(Session session,long stamp,double distance,double maximum) {
        if (!owns(session)) return;
        long now=clockNow();
        if (!current(session) || !clockCurrent(session,now)) return;
        if (stamp<=0 || stamp<session.startNs || stamp>now || stamp<session.lastStampNs) {
            // Reject, never lower the accepted timestamp watermark.
            session.state=State.UNKNOWN;
            return;
        }
        if (stamp==session.lastStampNs) {
            // Exact repeated data does not refresh age. Conflicting duplicate
            // may only revoke evidence, never turn UNKNOWN back into a reading.
            if (Double.compare(distance,session.lastDistance)!=0 ||
                    Double.compare(maximum,session.maxRange)!=0) session.state=State.UNKNOWN;
            return;
        }
        session.lastStampNs=stamp;
        session.lastDistance=distance;
        session.state=State.UNKNOWN;
        if (!Double.isFinite(maximum) || maximum<=0.0 ||
                !Double.isFinite(distance) || distance<0.0 || distance>maximum ||
                now-stamp>=FRESH_NS) return;
        if (Double.isFinite(session.maxRange) && Double.compare(maximum,session.maxRange)!=0) {
            // The chosen sensor's metadata must remain one exact source.
            retire(session);
            return;
        }
        session.maxRange=maximum;
        // A below-maximum report means only within the sensor's advertised
        // range; it does not identify an object/person or mounting state.
        session.state=distance<maximum?State.NEAR:State.FAR;
    }

    private void retire(Session session) {
        if (session.retired) return;
        session.retired=true;
        session.state=State.UNKNOWN;
        if (active==session) active=null; // revoke before any external cleanup
        if (starting!=session) cleanup(session);
    }

    private void cleanup(Session session) {
        if (session.cleaned) return;
        session.cleaned=true;
        cleaning=true;
        try {
            if (session.timerAttempted) {
                try { timer.cancel(session.timeout); }
                catch (RuntimeException ignored) { /* revoked late timer cannot publish */ }
            }
            if (session.registrationAttempted) {
                try { source.unregister(session.listener); }
                catch (RuntimeException ignored) { sourceBroken=true; }
            }
        } finally { cleaning=false; }
    }
}
