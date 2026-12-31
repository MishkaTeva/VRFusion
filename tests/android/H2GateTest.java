package com.vrfusion.tracker;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/** Alternate framed session uses the production exclusive Gate, not a second codec reservation. */
public final class H2GateTest {
    private static void check(boolean b){if(!b)throw new AssertionError("H2 exclusive gate");}
    private static void await(CountDownLatch latch)throws InterruptedException{check(latch.await(3,TimeUnit.SECONDS));}
    private static final class Session extends VideoSession {
        final CountDownLatch started=new CountDownLatch(1),unblock=new CountDownLatch(1),retired=new CountDownLatch(1);
        final boolean failRelease;
        Session(boolean failRelease){super(AVC);this.failRelease=failRelease;}
        @Override void receive()throws InterruptedException{synchronized(this){while(!stopped())wait();}}
        @Override Decoder openDecoder(String mime){throw new AssertionError("legacy decoder called for framed owner");}
        @Override void error(String where,Exception failure){throw new AssertionError(failure);}
        @Override void decodeOwned()throws InterruptedException{
            check(Thread.currentThread().getName().equals("VRFusion-Decoder"));started.countDown();
            try{await(unblock);}finally{if(failRelease)releaseUncertain();retired.countDown();}
        }
    }
    private static void run(boolean uncertain)throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();Session first=new Session(uncertain),next=new Session(false);
        try{
            gate.start(first);await(first.started);gate.start(next);
            check(first.stopped()&&!next.started.await(100,TimeUnit.MILLISECONDS));
            first.unblock.countDown();await(first.retired);
            if(uncertain){
                long deadline=System.nanoTime()+3_000_000_000L;
                while(!gate.isQuarantined()&&System.nanoTime()<deadline)Thread.sleep(1);
                check(gate.isQuarantined()&&next.stopped()&&next.started.getCount()==1);
            }else{await(next.started);check(!gate.isQuarantined());}
        }finally{first.unblock.countDown();next.unblock.countDown();gate.stop(first);gate.stop(next);}
    }
    public static void main(String[] args)throws Exception{run(false);run(true);System.out.println("H2 same Gate: retirement barrier and uncertain release quarantine PASS");}
}
