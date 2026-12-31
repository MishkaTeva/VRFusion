package com.vrfusion.tracker;

import java.util.Arrays;

/** C1: software scheduler evidence only. No renderer, display policy or physical presentation proof. */
final class FrameTimelineSample {
    static final int COUNT=60;
    static final long TIMEOUT_NS=3_000_000_000L, RESULT_TTL_NS=10_000_000_000L;
    private static final long LIMIT_NS=250_000_000L;
    enum State { COLLECTING, MEASURED, UNKNOWN }
    static final class Result {
        final double minSlackMs,medianSlackMs,medianExpectedGapMs;
        final int deadlineReached;
        Result(double min,double median,double gap,int reached){minSlackMs=min;medianSlackMs=median;medianExpectedGapMs=gap;deadlineReached=reached;}
    }
    private final long started;
    private long lastReceipt,lastMono;
    private final long[] ids=new long[COUNT], slack=new long[COUNT], expectedGap=new long[COUNT];
    private int count,reached;
    private State state=State.COLLECTING;
    private Result result;
    FrameTimelineSample(long receipt){started=receipt;lastReceipt=receipt;if(receipt<0)fail();}
    private State fail(){state=State.UNKNOWN;result=null;return state;}
    State expire(long receipt){
        if(state==State.COLLECTING){if(receipt<lastReceipt||receipt-started>=TIMEOUT_NS)return fail();lastReceipt=receipt;}
        return state;
    }
    State observe(long id,long deadline,long expected,long monoNow,long receipt){
        if(expire(receipt)!=State.COLLECTING)return state;
        if(id<=0||(count>0&&monoNow<=lastMono))return fail();
        for(int i=0;i<count;i++)if(ids[i]==id)return fail();
        // Both timeline timestamps are in System.nanoTime's domain, not elapsedRealtime.
        final long remaining,gap,ahead;
        try{remaining=Math.subtractExact(deadline,monoNow);gap=Math.subtractExact(expected,deadline);ahead=Math.subtractExact(expected,monoNow);}
        catch(ArithmeticException overflow){return fail();}
        if(remaining<-LIMIT_NS||remaining>LIMIT_NS||gap<0||gap>LIMIT_NS||ahead<-LIMIT_NS||ahead>LIMIT_NS)return fail();
        ids[count]=id;slack[count]=remaining;expectedGap[count]=gap;lastMono=monoNow;
        if(remaining<=0)reached++;
        if(++count<COUNT)return state;
        Arrays.sort(slack);Arrays.sort(expectedGap);
        result=new Result(slack[0]/1e6,(slack[COUNT/2-1]+slack[COUNT/2])/2e6,
                (expectedGap[COUNT/2-1]+expectedGap[COUNT/2])/2e6,reached);
        state=State.MEASURED;return state;
    }
    Result result(){return state==State.MEASURED?result:null;}
}
