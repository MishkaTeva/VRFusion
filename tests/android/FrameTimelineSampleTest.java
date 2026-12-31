package com.vrfusion.tracker;
public final class FrameTimelineSampleTest {
    static final long MS=1_000_000L;
    static void check(boolean yes){if(!yes)throw new AssertionError();}
    static void near(double a,double b){check(Math.abs(a-b)<0.00001);}
    public static void main(String[] args){
        FrameTimelineSample s=new FrameTimelineSample(100*MS);
        for(int i=0;i<60;i++){
            long mono=-9_000_000_000L+i*16*MS,remain=(i<5?-2:6)*MS;
            check(s.observe(10+i,mono+remain,mono+remain+8*MS,mono,100*MS+i*16*MS)==(i==59?FrameTimelineSample.State.MEASURED:FrameTimelineSample.State.COLLECTING));
            if(i<59)check(s.result()==null);
        }
        FrameTimelineSample.Result r=s.result();near(r.minSlackMs,-2);near(r.medianSlackMs,6);near(r.medianExpectedGapMs,8);check(r.deadlineReached==5);
        s=new FrameTimelineSample(0);check(s.observe(1,0,0,0,0)==FrameTimelineSample.State.COLLECTING);check(s.observe(1,16*MS,24*MS,16*MS,16*MS)==FrameTimelineSample.State.UNKNOWN);
        for(long[] bad:new long[][]{{0,1,2,0},{1,5,4,0},{1,251*MS,252*MS,0},{1,0,251*MS,0},{1,Long.MAX_VALUE,Long.MAX_VALUE,Long.MIN_VALUE}}){s=new FrameTimelineSample(0);check(s.observe(bad[0],bad[1],bad[2],bad[3],0)==FrameTimelineSample.State.UNKNOWN);check(s.result()==null);}
        s=new FrameTimelineSample(0);s.observe(1,10,20,0,1);s.observe(2,20,30,1,2);check(s.observe(1,30,40,2,3)==FrameTimelineSample.State.UNKNOWN);
        s=new FrameTimelineSample(0);s.observe(1,10,20,0,2);check(s.observe(2,20,30,1,1)==FrameTimelineSample.State.UNKNOWN);
        s=new FrameTimelineSample(0);s.observe(1,10,20,0,1);check(s.observe(2,20,30,0,2)==FrameTimelineSample.State.UNKNOWN);
        s=new FrameTimelineSample(0);check(s.expire(FrameTimelineSample.TIMEOUT_NS-1)==FrameTimelineSample.State.COLLECTING);check(s.expire(FrameTimelineSample.TIMEOUT_NS)==FrameTimelineSample.State.UNKNOWN);
        System.out.println("FrameTimelineSampleTest PASS");
    }
}
