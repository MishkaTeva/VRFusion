package com.vrfusion.tracker;

/** Deterministic raw heading evidence fixtures, no Android or actual device. */
public final class CableTurnEstimateTest {
    private static final long MS=1_000_000L;
    private static final long BASE=10_000*MS;
    private static final Object OWNER=new Object(),EPOCH=new Object(),OTHER=new Object();
    private static final CableTurnEstimate.Source GAME=CableTurnEstimate.Source.GAME;
    private static final CableTurnEstimate.Source FUSED=CableTurnEstimate.Source.FUSED;

    private static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
    private static void state(CableTurnEstimate estimate,Object owner,Object epoch,long now,CableTurnEstimate.State expected){
        check(estimate.snapshot(owner,epoch,now).state==expected,"state "+expected);
    }
    private static void raw(CableTurnEstimate estimate,Object owner,Object epoch,CableTurnEstimate.Source source,
                            long sample,long now,double degrees,double horizontal){
        double rad=Math.toRadians(degrees);
        estimate.observe(owner,epoch,source,sample,now,horizontal*Math.sin(rad),horizontal*Math.cos(rad));
    }
    private static void at(CableTurnEstimate estimate,long now,double degrees){
        raw(estimate,OWNER,EPOCH,GAME,now,now,degrees,1.0);
    }
    private static CableTurnEstimate zero(long now,double degrees){
        CableTurnEstimate estimate=new CableTurnEstimate();
        check(estimate.requestZero(OWNER,EPOCH,now-MS),"explicit zero");
        at(estimate,now,degrees);
        check(estimate.snapshot(OWNER,EPOCH,now).tenths==0,"zero count");
        return estimate;
    }
    private static void count(CableTurnEstimate estimate,long now,int expected){
        CableTurnEstimate.Snapshot result=estimate.snapshot(OWNER,EPOCH,now);
        check(result.state==CableTurnEstimate.State.ESTIMATE&&result.tenths==expected,"tenths "+expected);
    }
    private static void unknownSticky(CableTurnEstimate estimate,long now){
        state(estimate,OWNER,EPOCH,now,CableTurnEstimate.State.UNKNOWN);
        at(estimate,now+MS,0.0);
        state(estimate,OWNER,EPOCH,now+MS,CableTurnEstimate.State.UNKNOWN);
    }

    private static void consentAndZero(){
        CableTurnEstimate estimate=new CableTurnEstimate();
        at(estimate,BASE,0.0);
        state(estimate,OWNER,EPOCH,BASE,CableTurnEstimate.State.DISABLED);
        check(!estimate.requestZero(null,EPOCH,BASE),"no owner");
        unknownSticky(estimate,BASE);
        check(!estimate.requestZero(OWNER,null,BASE+2*MS),"no epoch");
        check(!estimate.requestZero(OWNER,EPOCH,0),"zero clock");
        long start=BASE+10*MS;
        check(estimate.requestZero(OWNER,EPOCH,start),"new explicit zero");
        check(estimate.snapshot(OWNER,EPOCH,start).validUntilNs==start+CableTurnEstimate.ZERO_TIMEOUT_NS,"zero deadline");
        raw(estimate,OWNER,EPOCH,GAME,start-MS,start+MS,130,1);
        raw(estimate,OWNER,EPOCH,GAME,start,start+2*MS,140,1);
        state(estimate,OWNER,EPOCH,start+2*MS,CableTurnEstimate.State.AWAITING_ZERO);
        at(estimate,start+3*MS,170);
        count(estimate,start+3*MS,0);
        check(estimate.snapshot(OWNER,EPOCH,start+3*MS).validUntilNs==start+3*MS+CableTurnEstimate.FRESH_NS,"freshness deadline");
        at(estimate,start+53*MS,190);
        count(estimate,start+53*MS,1);
        estimate.disable();at(estimate,start+54*MS,200);
        state(estimate,OWNER,EPOCH,start+54*MS,CableTurnEstimate.State.DISABLED);

        check(estimate.requestZero(OWNER,EPOCH,start),"timeout fixture");
        state(estimate,OWNER,EPOCH,start+249*MS,CableTurnEstimate.State.AWAITING_ZERO);
        state(estimate,OWNER,EPOCH,start+250*MS,CableTurnEstimate.State.UNKNOWN);
        unknownSticky(estimate,start+251*MS);
        check(estimate.requestZero(OWNER,EPOCH,start+300*MS),"fresh manual zero after timeout");
        raw(estimate,OWNER,EPOCH,GAME,start+301*MS,start+550*MS,0,1);
        unknownSticky(estimate,start+550*MS); // exact deadline cannot accept a delayed zero
        check(estimate.requestZero(OWNER,EPOCH,start+600*MS),"rearm only explicit");
        at(estimate,start+601*MS,-179);
        count(estimate,start+601*MS,0);
    }

    private static void unwrapAndRecenterInert(){
        for(int direction:new int[]{1,-1}){
            CableTurnEstimate estimate=zero(BASE,170.0);
            long now=BASE;
            for(int i=1;i<=72;i++){
                now+=50*MS;
                at(estimate,now,170+direction*15.0*i);
            }
            count(estimate,now,direction*30); // ±1080 degrees across wrap many times
            // A software recenter/flip is intentionally not an input: actual
            // raw heading unchanged, so count is unchanged.
            at(estimate,now+=50*MS,170+direction*1080.0);
            count(estimate,now,direction*30);
            for(int i=1;i<=72;i++){
                now+=50*MS;
                at(estimate,now,170+direction*(1080-15.0*i));
            }
            count(estimate,now,0);
        }
        CableTurnEstimate a=zero(BASE,179);
        at(a,BASE+50*MS,-179);count(a,BASE+50*MS,0);
        CableTurnEstimate b=zero(BASE,-179);
        at(b,BASE+50*MS,179);count(b,BASE+50*MS,0);
        at(a,BASE+100*MS,-159);count(a,BASE+100*MS,1);
        at(b,BASE+100*MS,159);count(b,BASE+100*MS,-1);
    }

    private static void timingAndScope(){
        CableTurnEstimate estimate=zero(BASE,0);
        state(estimate,OWNER,EPOCH,BASE+99*MS,CableTurnEstimate.State.ESTIMATE);
        state(estimate,OWNER,EPOCH,BASE+100*MS,CableTurnEstimate.State.UNKNOWN);
        unknownSticky(estimate,BASE+100*MS);
        estimate=zero(BASE,0);
        at(estimate,BASE+100*MS,30);count(estimate,BASE+100*MS,1);
        at(estimate,BASE+201*MS,40);unknownSticky(estimate,BASE+201*MS);
        estimate=zero(BASE,0);
        raw(estimate,OWNER,EPOCH,GAME,BASE,BASE+MS,0,1);
        unknownSticky(estimate,BASE+MS); // duplicate accepted stamp is ambiguous
        estimate=zero(BASE,0);
        raw(estimate,OWNER,EPOCH,GAME,BASE-MS,BASE+MS,0,1);
        unknownSticky(estimate,BASE+MS); // rollback sample
        estimate=zero(BASE,0);
        raw(estimate,OWNER,EPOCH,GAME,BASE+2*MS,BASE+MS,0,1);
        unknownSticky(estimate,BASE+MS); // future sample
        estimate=zero(BASE,0);
        raw(estimate,OWNER,EPOCH,GAME,BASE+MS,BASE+101*MS,0,1);
        unknownSticky(estimate,BASE+101*MS); // stale receipt at exact freshness
        estimate=zero(BASE,0);
        state(estimate,OWNER,EPOCH,BASE-MS,CableTurnEstimate.State.UNKNOWN);
        unknownSticky(estimate,BASE);
        estimate=zero(BASE,0);
        state(estimate,OTHER,EPOCH,BASE+MS,CableTurnEstimate.State.UNKNOWN);
        unknownSticky(estimate,BASE+MS);
        estimate=zero(BASE,0);
        raw(estimate,OWNER,OTHER,GAME,BASE+MS,BASE+MS,0,1);
        unknownSticky(estimate,BASE+MS);
        estimate=zero(BASE,0);
        raw(estimate,OWNER,EPOCH,FUSED,BASE+MS,BASE+MS,0,1);
        unknownSticky(estimate,BASE+MS);
        estimate=zero(BASE,0);estimate.invalidate();unknownSticky(estimate,BASE+MS);
    }

    private static void projectionRateAndBound(){
        CableTurnEstimate estimate=zero(BASE,0);
        raw(estimate,OWNER,EPOCH,GAME,BASE+50*MS,BASE+50*MS,0,0.5);
        count(estimate,BASE+50*MS,0); // exact horizontal projection threshold
        raw(estimate,OWNER,EPOCH,GAME,BASE+100*MS,BASE+100*MS,0,0.499);
        unknownSticky(estimate,BASE+100*MS);
        for(double invalid:new double[]{Double.NaN,Double.POSITIVE_INFINITY,0,1.1}){
            estimate=zero(BASE,0);
            raw(estimate,OWNER,EPOCH,GAME,BASE+MS,BASE+MS,0,invalid);
            unknownSticky(estimate,BASE+MS);
        }
        estimate=zero(BASE,0);
        at(estimate,BASE+50*MS,36);count(estimate,BASE+50*MS,1); // exact rate boundary
        at(estimate,BASE+51*MS,37);unknownSticky(estimate,BASE+51*MS);
        estimate=zero(BASE,0);
        at(estimate,BASE+100*MS,179);unknownSticky(estimate,BASE+100*MS); // ambiguous large delta
        for(int direction:new int[]{1,-1}){
            estimate=zero(BASE,0);long now=BASE;
            for(int i=1;i<=288;i++)at(estimate,now+=50*MS,direction*15.0*i);
            count(estimate,now,direction*120);
            at(estimate,now+=50*MS,direction*4335.0);unknownSticky(estimate,now);
        }
        estimate=new CableTurnEstimate();
        check(estimate.requestZero(OWNER,EPOCH,BASE),"manual zero nominal source");
        raw(estimate,OWNER,EPOCH,null,BASE+MS,BASE+MS,0,1);
        unknownSticky(estimate,BASE+MS);
    }

    public static void main(String[] args){
        consentAndZero();unwrapAndRecenterInert();timingAndScope();projectionRateAndBound();
        // Five minutes of plausible stationary readings do not establish
        // indefinite physical heading stability. The request-wide limit is
        // independent of receipt freshness, and requires a new manual zero.
        CableTurnEstimate drift=zero(BASE,0);
        long deadline=BASE-MS+300_000*MS;
        for(long time=BASE+50*MS;time<deadline;time+=50*MS)at(drift,time,0);
        at(drift,deadline-MS,0);count(drift,deadline-MS,0);
        check(drift.snapshot(OWNER,EPOCH,deadline-MS).validUntilNs==deadline,"display deadline must be clipped to zero lifetime");
        at(drift,deadline,0);unknownSticky(drift,deadline);
        check(drift.snapshot(OWNER,EPOCH,deadline+MS).validUntilNs==0,"unknown has no deadline");
        check(drift.requestZero(OWNER,EPOCH,deadline+2*MS),"explicit new zero after lifetime");
        at(drift,deadline+3*MS,0);count(drift,deadline+3*MS,0);
        long nearMax=Long.MAX_VALUE-CableTurnEstimate.MAX_OBSERVATION_NS;
        CableTurnEstimate extreme=new CableTurnEstimate();
        check(!extreme.requestZero(OWNER,EPOCH,nearMax+1),"reject unrepresentable lifetime");
        check(extreme.requestZero(OWNER,EPOCH,nearMax),"exact representable lifetime");
        at(extreme,nearMax+MS,0);count(extreme,nearMax+MS,0);
        System.out.println("CABLE_TURN_ESTIMATE_PASS");
    }
}
