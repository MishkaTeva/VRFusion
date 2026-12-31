package com.vrfusion.tracker;

/**
 * P4 local phone yaw-turn advisory, not a cable sensor, physical twist,
 * Kinect direction, or safety indicator. Caller owns the existing sensor
 * and exact local session lock. All times are elapsed realtime nanoseconds
 * from the same boot, and only accepted raw pre-recenter headings qualify.
 * No recording, sensor registration, network, calibration or settings.
 */
final class CableTurnEstimate {
    enum Source { GAME, FUSED }
    enum State { DISABLED, AWAITING_ZERO, ESTIMATE, UNKNOWN }

    static final long ZERO_TIMEOUT_NS=250_000_000L;
    static final long FRESH_NS=100_000_000L, MAX_GAP_NS=100_000_000L;
    // Bound the lifetime of a single zero even if callbacks remain fresh.
    // This does not measure drift or promise accuracy during the interval.
    static final long MAX_OBSERVATION_NS=300_000_000_000L;
    // Conservative prototype thresholds, not physical/safety guarantees.
    static final double MIN_HORIZONTAL_SQ=0.25, MAX_HORIZONTAL_SQ=1.001;
    static final double MAX_DELTA=Math.PI/2.0, MAX_RATE=4.0*Math.PI; // rad, rad/s
    static final double MAX_TURNS=12.0, TWO_PI=2.0*Math.PI;
    private static final double NUMERIC_EPS=1e-12;

    /** Only a coarse signed tenth-turn count leaves the estimator. */
    static final class Snapshot {
        final State state;
        final int tenths; // meaningful only for ESTIMATE
        final long validUntilNs; // same monotonic clock, exclusive; 0 if unknown/off
        private Snapshot(State state,int tenths,long validUntilNs){
            this.state=state;this.tenths=tenths;this.validUntilNs=validUntilNs;
        }
    }
    private static final Snapshot DISABLED=new Snapshot(State.DISABLED,0,0);
    private static final Snapshot UNKNOWN=new Snapshot(State.UNKNOWN,0,0);

    private State state=State.DISABLED;
    private Object owner,epoch;
    private Source source;
    private long requestedAt,lastNow,lastSample;
    private double lastHeading,total;

    private void reset(State next){
        state=next;owner=epoch=null;source=null;
        requestedAt=lastNow=lastSample=0L;lastHeading=total=0.0;
    }

    /** Explicit local disable; nothing can restart it implicitly. */
    void disable(){reset(State.DISABLED);}

    /** Retire an observed lost owner, route, sensor or ambiguous interval.
     * A new explicit zero is required, never a guessed continuation. */
    void invalidate(){if(state!=State.DISABLED)reset(State.UNKNOWN);}

    /**
     * Caller has already verified the visible local user gesture and exact
     * session. User checked the cable independently and requests a new
     * reference. No previously cached heading can supply this zero.
     */
    boolean requestZero(Object currentOwner,Object currentEpoch,long now){
        reset(State.UNKNOWN);
        if(currentOwner==null||currentEpoch==null||now<=0L||now>Long.MAX_VALUE-MAX_OBSERVATION_NS)return false;
        owner=currentOwner;epoch=currentEpoch;requestedAt=lastNow=now;
        state=State.AWAITING_ZERO;
        return true;
    }

    private boolean current(Object currentOwner,Object currentEpoch,long now){
        if(state==State.DISABLED||state==State.UNKNOWN)return false;
        if(owner!=currentOwner||epoch!=currentEpoch||now<=0L||now<lastNow){
            invalidate();return false;
        }
        lastNow=now;
        if(now-requestedAt>=MAX_OBSERVATION_NS){invalidate();return false;}
        if(state==State.AWAITING_ZERO&&now-requestedAt>=ZERO_TIMEOUT_NS){
            invalidate();return false;
        }
        return true;
    }

    /**
     * An actual accepted raw horizontal heading, using forward x,z in the
     * pre-recenter local sensor convention. atan2(x,z) is the existing raw
     * yaw sign. No corrected/output yaw, no interpolation or catch-up.
     */
    void observe(Object currentOwner,Object currentEpoch,Source actualSource,long sample,long now,
                 double forwardX,double forwardZ){
        if(!current(currentOwner,currentEpoch,now))return;
        if(actualSource==null||sample<=0L||sample>now){
            invalidate();return;
        }
        // An already queued pre-click callback cannot establish the zero.
        // Ignore it only while waiting, without extending the click deadline.
        if(state==State.AWAITING_ZERO&&sample<=requestedAt)return;
        double horizontalSq=forwardX*forwardX+forwardZ*forwardZ;
        if(now-sample>=FRESH_NS||!Double.isFinite(horizontalSq)
                ||horizontalSq<MIN_HORIZONTAL_SQ||horizontalSq>MAX_HORIZONTAL_SQ){
            invalidate();return;
        }
        double heading=Math.atan2(forwardX,forwardZ);
        if(!Double.isFinite(heading)){invalidate();return;}
        if(state==State.AWAITING_ZERO){
            source=actualSource;lastHeading=heading;lastSample=sample;total=0.0;
            state=State.ESTIMATE;return;
        }
        if(actualSource!=source||sample<=lastSample||sample-lastSample>MAX_GAP_NS){
            invalidate();return;
        }
        long dt=sample-lastSample;
        double delta=Math.atan2(Math.sin(heading-lastHeading),Math.cos(heading-lastHeading));
        double maxRateDelta=MAX_RATE*(dt/1_000_000_000.0);
        if(!Double.isFinite(delta)||Math.abs(delta)>MAX_DELTA+NUMERIC_EPS
                ||Math.abs(delta)>maxRateDelta+NUMERIC_EPS){
            invalidate();return;
        }
        double next=total+delta;
        // Beyond the bounded model, report unknown rather than clamp a
        // count which could appear valid or silently wrap on further turns.
        if(!Double.isFinite(next)||Math.abs(next)>MAX_TURNS*TWO_PI+NUMERIC_EPS){
            invalidate();return;
        }
        total=next;lastHeading=heading;lastSample=sample;
    }

    Snapshot snapshot(Object currentOwner,Object currentEpoch,long now){
        if(!current(currentOwner,currentEpoch,now))
            return state==State.DISABLED?DISABLED:UNKNOWN;
        if(state==State.AWAITING_ZERO)return new Snapshot(State.AWAITING_ZERO,0,requestedAt+ZERO_TIMEOUT_NS);
        if(now<lastSample||now-lastSample>=FRESH_NS){invalidate();return UNKNOWN;}
        int magnitude=(int)Math.floor(Math.abs(total)/TWO_PI*10.0+0.5);
        // Rounding is symmetric around zero and only a coarse advisory.
        long sessionDeadline=requestedAt+MAX_OBSERVATION_NS;
        // Avoid adding past the range of a long when the horizon comes first.
        long deadline=sessionDeadline-lastSample<=FRESH_NS?sessionDeadline:lastSample+FRESH_NS;
        return new Snapshot(State.ESTIMATE,total<0.0?-magnitude:magnitude,deadline);
    }
}
