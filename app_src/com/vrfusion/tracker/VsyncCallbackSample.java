package com.vrfusion.tracker;

import java.util.Arrays;

/** Bounded, local software frame-callback observation. No display/PLL policy. */
final class VsyncCallbackSample {
    static final int INTERVALS = 60;
    static final long TIMEOUT_NS = 3_000_000_000L;
    static final long MIN_INTERVAL_NS = 1_000_000L;
    static final long MAX_INTERVAL_NS = 250_000_000L;
    enum State { COLLECTING, MEASURED, UNKNOWN }
    static final class Result {
        final double callbackHz, medianMs, jitterP95Ms;
        Result(double hz, double medianMs, double jitterP95Ms) {
            callbackHz=hz; this.medianMs=medianMs; this.jitterP95Ms=jitterP95Ms;
        }
    }
    private final long startedNs;
    private long lastReceiptNs, lastFrameNs;
    private final long[] periods = new long[INTERVALS];
    private int count;
    private boolean first = true;
    private State state = State.COLLECTING;
    private Result result;
    VsyncCallbackSample(long startedNs) {
        this.startedNs=startedNs;
        lastReceiptNs=startedNs;
        if (startedNs<0) state=State.UNKNOWN;
    }
    State state() { return state; }
    Result result() { return state==State.MEASURED ? result : null; }
    private State fail() { state=State.UNKNOWN; result=null; return state; }
    State expire(long receiptNs) {
        if (state!=State.COLLECTING) return state;
        if (receiptNs<lastReceiptNs || receiptNs-startedNs>=TIMEOUT_NS) return fail();
        lastReceiptNs=receiptNs;
        return state;
    }
    State observe(long frameNs, long receiptNs) {
        if (expire(receiptNs)!=State.COLLECTING) return state;
        if (frameNs<0) return fail();
        if (first) { first=false; lastFrameNs=frameNs; return state; }
        // Frame timestamps and elapsedRealtime are deliberately never subtracted.
        if (frameNs<=lastFrameNs) return fail();
        long interval=frameNs-lastFrameNs;
        if (interval<MIN_INTERVAL_NS || interval>MAX_INTERVAL_NS) return fail();
        lastFrameNs=frameNs;
        periods[count++]=interval;
        if (count<INTERVALS) return state;
        Arrays.sort(periods);
        double median=(periods[INTERVALS/2-1]+periods[INTERVALS/2])/2.0;
        double[] deviations=new double[INTERVALS];
        for (int i=0;i<INTERVALS;i++) deviations[i]=Math.abs(periods[i]-median);
        Arrays.sort(deviations);
        double p95=deviations[(int)Math.ceil(INTERVALS*0.95)-1];
        result=new Result(1e9/median,median/1e6,p95/1e6);
        state=State.MEASURED;
        return state;
    }
}
