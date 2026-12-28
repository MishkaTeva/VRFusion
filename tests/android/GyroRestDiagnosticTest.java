package com.vrfusion.tracker;

/** Deterministic host-only tests; no Android runtime or actual sensors. */
public final class GyroRestDiagnosticTest {
    private static final long MS = 1_000_000L;
    private static final double G = GyroRestDiagnostic.GRAVITY;

    private static void check(boolean value, String message) {
        if (!value) throw new AssertionError(message);
    }

    private static void near(double actual, double expected, double tolerance) {
        check(Double.isFinite(actual) && Math.abs(actual-expected)<=tolerance, "aggregate mismatch");
    }

    private static GyroRestDiagnostic.Outcome verdict(GyroRestDiagnostic diagnostic, long now,
                                                     GyroRestDiagnostic.Verdict expected) {
        GyroRestDiagnostic.Outcome outcome = diagnostic.evaluate(now);
        check(outcome.verdict == expected, "expected " + expected + ", got " + outcome.verdict);
        check((outcome.result != null) == (expected == GyroRestDiagnostic.Verdict.MEASURED),
                "only a qualified observation may return a residual");
        return outcome;
    }

    private static void pair(GyroRestDiagnostic d, long gt, long at, double gx, double gy, double gz,
                             double ax, double ay, double az) {
        long receipt = Math.max(gt,at);
        check(d.gyro(gt,receipt,gx,gy,gz), "gyro fixture refused");
        check(d.accel(at,receipt,ax,ay,az), "accel fixture refused");
    }

    private static void quiet(GyroRestDiagnostic d, long start, int count, long step, long offset,
                              double gx, double gy, double gz) {
        for (int i=0; i<count; i++) {
            long t=start+i*step;
            pair(d,t,t+offset,gx,gy,gz,0,0,G);
        }
    }

    private static void aggregateAndAmbiguity() {
        long start=1_000*MS;
        GyroRestDiagnostic d=new GyroRestDiagnostic(start);
        for (int i=0; i<76; i++) {
            long t=start+20*MS*i;
            double sign=(i&1)==0?1:-1;
            pair(d,t,t,.003+sign*.001,-.002,.001,0,0,G+sign*.02);
        }
        long end=start+1_500*MS;
        GyroRestDiagnostic.Result result=verdict(d,end,GyroRestDiagnostic.Verdict.MEASURED).result;
        check(result.elapsedNs==1_500*MS && result.pairCount==76,"actual count/span");
        near(result.meanX,.003,1e-12);near(result.meanY,-.002,1e-12);near(result.meanZ,.001,1e-12);
        near(result.gyroMeanNorm,Math.sqrt(.003*.003+.002*.002+.001*.001),1e-12);
        near(result.gyroRms,.001,1e-12);near(result.accelRms,.02,1e-12);
        verdict(d,end,GyroRestDiagnostic.Verdict.UNKNOWN); // one-shot, no replay
        check(!d.gyro(end+MS,end+MS,0,0,0),"retired observation accepted input");

        // This is a true physical ambiguity: constant 0.5 degrees/s yaw
        // around the gravity vector is indistinguishable from gyro residual
        // under these observations. Passing is NOT proof of stillness/bias.
        GyroRestDiagnostic slowYaw=new GyroRestDiagnostic(start);
        double rate=Math.toRadians(.5);
        quiet(slowYaw,start,76,20*MS,0,0,0,rate);
        result=verdict(slowYaw,end,GyroRestDiagnostic.Verdict.MEASURED).result;
        near(result.meanZ,rate,1e-12);near(result.gyroRms,0,1e-12);

        // Ordered arithmetic remains valid close to the maximum timestamp.
        long high=Long.MAX_VALUE-2_000*MS;
        GyroRestDiagnostic nearLimit=new GyroRestDiagnostic(high);
        quiet(nearLimit,high,76,20*MS,0,0,0,0);
        verdict(nearLimit,high+1_500*MS,GyroRestDiagnostic.Verdict.MEASURED);
    }

    private static void coverageAndPairing() {
        GyroRestDiagnostic d=new GyroRestDiagnostic(0);
        quiet(d,0,31,50*MS,0,0,0,0); // span sufficient, count insufficient
        verdict(d,1_500*MS,GyroRestDiagnostic.Verdict.COLLECTING);
        pair(d,1_550*MS,1_550*MS,0,0,0,0,0,G);
        check(verdict(d,1_550*MS,GyroRestDiagnostic.Verdict.MEASURED).result.pairCount==32,"32 actual pairs");

        d=new GyroRestDiagnostic(0);
        quiet(d,0,32,20*MS,0,0,0,0); // count alone cannot manufacture time
        verdict(d,620*MS,GyroRestDiagnostic.Verdict.COLLECTING);

        d=new GyroRestDiagnostic(0);
        quiet(d,0,76,20*MS,10*MS,0,0,0);
        verdict(d,1_510*MS,GyroRestDiagnostic.Verdict.COLLECTING); // common overlap only 1490ms
        pair(d,1_520*MS,1_530*MS,0,0,0,0,0,G);
        check(verdict(d,1_530*MS,GyroRestDiagnostic.Verdict.MEASURED).result.elapsedNs==1_510*MS,
                "shared overlap, not separate span or receive time");

        d=new GyroRestDiagnostic(0);
        quiet(d,0,32,60*MS,GyroRestDiagnostic.MAX_PAIR_SKEW_NS,0,0,0);
        GyroRestDiagnostic.Result result=verdict(d,1_860*MS+GyroRestDiagnostic.MAX_PAIR_SKEW_NS,
                GyroRestDiagnostic.Verdict.MEASURED).result;
        check(result.pairCount==32,"inclusive skew boundary");

        d=new GyroRestDiagnostic(0);
        quiet(d,0,50,60*MS,30*MS,0,0,0); // every possible match is >25ms
        verdict(d,GyroRestDiagnostic.MAX_DURATION_NS,GyroRestDiagnostic.Verdict.UNKNOWN);

        d=new GyroRestDiagnostic(0);
        // Gyro at 50Hz, accel at 10Hz. Both raw streams meet their individual
        // age/gap gates, but no more than 31 unique pairs exist in three seconds.
        for(int i=0;i<=150;i++) {
            long t=i*20*MS;
            check(d.gyro(t,t,0,0,0),"gyro coverage");
            if(i%5==0)check(d.accel(t,t,0,0,G),"accel coverage");
        }
        verdict(d,GyroRestDiagnostic.MAX_DURATION_NS,GyroRestDiagnostic.Verdict.UNKNOWN);

        // An older event arriving after the stream watermark is never backfill.
        d=new GyroRestDiagnostic(0);
        check(d.gyro(0,0,0,0,0)&&d.accel(30*MS,30*MS,0,0,G),"watermark fixture");
        check(!d.accel(20*MS,30*MS,0,0,G),"retroactive earlier accel");
        verdict(d,30*MS,GyroRestDiagnostic.Verdict.UNKNOWN);

        // Individually current raw streams but a lost coherent pair interval.
        d=new GyroRestDiagnostic(0);
        pair(d,0,0,0,0,0,0,0,G);
        check(d.gyro(60*MS,60*MS,0,0,0),"first unmatched gyro");
        check(d.accel(90*MS,90*MS,0,0,G),"first unmatched accel");
        check(d.gyro(120*MS,120*MS,0,0,0),"second unmatched gyro");
        check(!d.accel(120*MS,120*MS,0,0,G),"paired gap beyond 100ms accepted");
        verdict(d,120*MS,GyroRestDiagnostic.Verdict.UNKNOWN);
    }

    private static void restGate() {
        GyroRestDiagnostic d=new GyroRestDiagnostic(0);
        check(!d.gyro(0,0,.016,0,0),"large gyro accepted");
        verdict(d,0,GyroRestDiagnostic.Verdict.MOTION);
        d=new GyroRestDiagnostic(0);
        check(!d.accel(0,0,0,0,G+.6),"gravity magnitude violation accepted");
        verdict(d,0,GyroRestDiagnostic.Verdict.MOTION);

        for (int variant=0;variant<4;variant++) {
            d=new GyroRestDiagnostic(0);
            for (int i=0;i<76;i++) {
                long t=i*20*MS;
                double sign=(i&1)==0?1:-1;
                double gx=variant==0?sign*.010:variant==2&&i>=38?.008:0;
                double ax=variant==1?sign*.35:variant==3&&i>=38?.20:0;
                pair(d,t,t,gx,0,0,ax,0,G);
            }
            // Per-sample magnitudes pass; RMS/vector direction/half drift fail.
            verdict(d,1_500*MS,GyroRestDiagnostic.Verdict.MOTION);
        }

        // Even motion evidence in an unpaired faster stream cannot be hidden
        // by selecting only its quieter paired observations.
        d=new GyroRestDiagnostic(0);
        for(int i=0;i<=160;i++){
            long t=i*10*MS;
            check(d.gyro(t,t,(i&1)==0?0:.014,0,0),"raw gyro fixture");
            if((i&1)==0)check(d.accel(t,t,0,0,G),"raw accel fixture");
        }
        verdict(d,1_600*MS,GyroRestDiagnostic.Verdict.MOTION);
    }

    private static void invalidAndTimeBoundaries() {
        GyroRestDiagnostic d=new GyroRestDiagnostic(-1);
        verdict(d,0,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(10*MS);
        check(!d.gyro(9*MS,10*MS,0,0,0),"pre-start sample");
        verdict(d,10*MS,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(0);
        check(!d.accel(1,0,0,0,G),"future sample");
        verdict(d,0,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(0);
        check(d.gyro(0,GyroRestDiagnostic.MAX_SAMPLE_AGE_NS,0,0,0),"inclusive sample age");
        check(d.accel(0,GyroRestDiagnostic.MAX_SAMPLE_AGE_NS,0,0,G),"inclusive equal receipt");
        verdict(d,GyroRestDiagnostic.MAX_SAMPLE_AGE_NS,GyroRestDiagnostic.Verdict.COLLECTING);
        d=new GyroRestDiagnostic(0);
        check(!d.gyro(0,GyroRestDiagnostic.MAX_SAMPLE_AGE_NS+1,0,0,0),"stale sample");
        verdict(d,GyroRestDiagnostic.MAX_SAMPLE_AGE_NS+1,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(0);
        check(d.gyro(0,0,0,0,0)&&d.gyro(GyroRestDiagnostic.MAX_GAP_NS,GyroRestDiagnostic.MAX_GAP_NS,0,0,0),"inclusive gap");
        d=new GyroRestDiagnostic(0);
        check(d.gyro(0,0,0,0,0)&&!d.gyro(GyroRestDiagnostic.MAX_GAP_NS+1,GyroRestDiagnostic.MAX_GAP_NS+1,0,0,0),"gap above cap");
        verdict(d,GyroRestDiagnostic.MAX_GAP_NS+1,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(0);
        check(d.gyro(GyroRestDiagnostic.MAX_FIRST_DELAY_NS,GyroRestDiagnostic.MAX_FIRST_DELAY_NS,0,0,0),"inclusive first delay");
        d=new GyroRestDiagnostic(0);
        check(!d.gyro(GyroRestDiagnostic.MAX_FIRST_DELAY_NS+1,GyroRestDiagnostic.MAX_FIRST_DELAY_NS+1,0,0,0),"late first sample");
        verdict(d,GyroRestDiagnostic.MAX_FIRST_DELAY_NS+1,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(0);
        check(d.gyro(0,0,0,0,0)&&!d.gyro(0,1,0,0,0),"duplicate timestamp");
        verdict(d,1,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(0);
        check(d.gyro(0,2,0,0,0)&&!d.accel(0,1,0,0,G),"receipt rollback");
        verdict(d,2,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(0);
        verdict(d,10,GyroRestDiagnostic.Verdict.COLLECTING);
        verdict(d,9,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(0);
        verdict(d,GyroRestDiagnostic.MAX_DURATION_NS,GyroRestDiagnostic.Verdict.UNKNOWN);
        d=new GyroRestDiagnostic(0);
        check(!d.gyro(0,GyroRestDiagnostic.MAX_DURATION_NS+1,0,0,0),"past deadline");
        verdict(d,GyroRestDiagnostic.MAX_DURATION_NS+1,GyroRestDiagnostic.Verdict.UNKNOWN);

        for(double invalid:new double[]{Double.NaN,Double.POSITIVE_INFINITY,Double.NEGATIVE_INFINITY,201}){
            d=new GyroRestDiagnostic(0);
            check(!d.gyro(0,0,invalid,0,0),"invalid vector accepted");
            verdict(d,0,GyroRestDiagnostic.Verdict.UNKNOWN);
        }
        d=new GyroRestDiagnostic(0);
        for(int i=0;i<GyroRestDiagnostic.MAX_SAMPLES;i++)check(d.gyro(i,i,0,0,0),"sample capacity");
        check(!d.gyro(GyroRestDiagnostic.MAX_SAMPLES,GyroRestDiagnostic.MAX_SAMPLES,0,0,0),"sample overflow");
        verdict(d,GyroRestDiagnostic.MAX_SAMPLES,GyroRestDiagnostic.Verdict.UNKNOWN);

        d=new GyroRestDiagnostic(0);
        quiet(d,0,76,20*MS,0,0,0,0);
        verdict(d,1_600*MS,GyroRestDiagnostic.Verdict.MEASURED); // exact current-age boundary
        d=new GyroRestDiagnostic(0);
        quiet(d,0,76,20*MS,0,0,0,0);
        verdict(d,1_600*MS+1,GyroRestDiagnostic.Verdict.UNKNOWN); // no stale result

        d=new GyroRestDiagnostic(0);
        pair(d,0,0,0,0,0,0,0,G);
        d.cancel();
        check(!d.gyro(MS,MS,0,0,0),"cancelled scope accepted sample");
        verdict(d,MS,GyroRestDiagnostic.Verdict.UNKNOWN);
    }

    public static void main(String[] args) {
        aggregateAndAmbiguity();
        coverageAndPairing();
        restGate();
        invalidAndTimeBoundaries();
        System.out.println("Gyro rest diagnostic: actual timing/pairing, residual aggregate, ambiguity, invalid/motion/cancel boundaries passed");
    }
}
