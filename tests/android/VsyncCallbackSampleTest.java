package com.vrfusion.tracker;

public final class VsyncCallbackSampleTest {
    private static void check(boolean b) { if (!b) throw new AssertionError(); }
    private static void near(double a,double b) { check(Math.abs(a-b)<0.001); }
    private static final long MS=1_000_000L;
    public static void main(String[] args) {
        for (int hz : new int[]{30,60,90,120,144}) {
            long step=1_000_000_000L/hz;
            VsyncCallbackSample s=new VsyncCallbackSample(100*MS);
            for (int i=0;i<=60;i++) {
                // Frame time and receipt deliberately use unrelated epochs.
                check(s.observe(999_000_000_000L+i*step,100*MS+i*step)==
                        (i<60?VsyncCallbackSample.State.COLLECTING:VsyncCallbackSample.State.MEASURED));
                if (i<60) check(s.result()==null);
            }
            near(s.result().callbackHz,hz); near(s.result().medianMs,step/1e6);
            near(s.result().jitterP95Ms,0);
            check(s.observe(-1,-1)==VsyncCallbackSample.State.MEASURED);
        }
        VsyncCallbackSample jitter=new VsyncCallbackSample(0);
        long frame=0; jitter.observe(frame,0);
        for(int i=1;i<=60;i++) { frame+=(i<=3?24:16)*MS; jitter.observe(frame,i*16*MS); }
        near(jitter.result().medianMs,16); near(jitter.result().jitterP95Ms,0);
        jitter=new VsyncCallbackSample(0);frame=0;jitter.observe(frame,0);
        for(int i=1;i<=60;i++) { frame+=(i<=4?24:16)*MS;jitter.observe(frame,i*16*MS); }
        near(jitter.result().jitterP95Ms,8);
        for(long bad:new long[]{-1,0,500_000L,251*MS}) {
            VsyncCallbackSample s=new VsyncCallbackSample(0);
            s.observe(10*MS,0);
            check(s.observe(bad<0?bad:10*MS+bad,16*MS)==VsyncCallbackSample.State.UNKNOWN);
            check(s.result()==null);
            check(s.observe(30*MS,32*MS)==VsyncCallbackSample.State.UNKNOWN);
        }
        VsyncCallbackSample expired=new VsyncCallbackSample(0);
        check(expired.expire(VsyncCallbackSample.TIMEOUT_NS-1)==VsyncCallbackSample.State.COLLECTING);
        check(expired.expire(VsyncCallbackSample.TIMEOUT_NS)==VsyncCallbackSample.State.UNKNOWN);
        VsyncCallbackSample rollback=new VsyncCallbackSample(100);
        rollback.observe(1,200);
        check(rollback.observe(16*MS,199)==VsyncCallbackSample.State.UNKNOWN);
        VsyncCallbackSample tooLate=new VsyncCallbackSample(0);
        for(int i=0;i<60;i++) tooLate.observe(i*16*MS,i*16*MS);
        check(tooLate.observe(60*16*MS,VsyncCallbackSample.TIMEOUT_NS)==VsyncCallbackSample.State.UNKNOWN);
        check(tooLate.result()==null);
        check(new VsyncCallbackSample(-1).state()==VsyncCallbackSample.State.UNKNOWN);
        System.out.println("VsyncCallbackSampleTest PASS");
    }
}
