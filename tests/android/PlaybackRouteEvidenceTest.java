package com.vrfusion.tracker;

public final class PlaybackRouteEvidenceTest {
    private static void check(boolean value,String what){if(!value)throw new AssertionError(what);}
    private static void blockedReadCancellation()throws Exception{
        PlaybackRouteEvidence.Flight flight=new PlaybackRouteEvidence.Flight();Object token=flight.acquire();
        PlaybackRouteEvidence.Request request=new PlaybackRouteEvidence.Request(20);
        java.util.concurrent.CountDownLatch entered=new java.util.concurrent.CountDownLatch(1),
                finish=new java.util.concurrent.CountDownLatch(1),cancelled=new java.util.concurrent.CountDownLatch(1);
        java.util.concurrent.atomic.AtomicReference<PlaybackRouteEvidence.Kind> result=new java.util.concurrent.atomic.AtomicReference<>();
        Thread worker=new Thread(()->{
            try{result.set(request.read(()->20L,()->true,()->{
                entered.countDown();
                try{check(finish.await(3,java.util.concurrent.TimeUnit.SECONDS),"vendor fixture timed out");}
                catch(InterruptedException e){Thread.currentThread().interrupt();throw new AssertionError(e);}
                return PlaybackRouteEvidence.Kind.WIRED;
            }));}finally{flight.release(token);}
        });
        Thread cancel=new Thread(()->{request.cancel();cancelled.countDown();});
        worker.setDaemon(true);cancel.setDaemon(true);worker.start();
        try{
            check(entered.await(3,java.util.concurrent.TimeUnit.SECONDS),"native fixture did not enter");
            cancel.start();check(cancelled.await(2,java.util.concurrent.TimeUnit.SECONDS),"UI cancellation waits on native read");
            check(flight.busy()&&flight.acquire()==null&&!request.current(()->21L,true),"cancelled UI cannot release in-flight native observation");
        }finally{finish.countDown();}
        worker.join(3000);cancel.join(3000);
        check(!worker.isAlive()&&!cancel.isAlive()&&result.get()==PlaybackRouteEvidence.Kind.UNKNOWN&&!flight.busy(),
                "late native return retires exact flight but cannot publish receipt");
    }
    public static void main(String[] args)throws Exception{
        PlaybackRouteEvidence.Flight f=new PlaybackRouteEvidence.Flight();Object a=f.acquire();
        check(a!=null&&f.busy()&&f.acquire()==null,"one flight");f.release(new Object());check(f.busy(),"foreign completion cannot release");
        f.release(a);Object b=f.acquire();check(b!=null&&b!=a,"new lifetime");f.release(a);check(f.busy(),"late old completion cannot release");f.release(b);
        long[] time={20};boolean[] current={true};int[] calls={0};
        java.util.function.LongSupplier clock=()->time[0];
        java.util.function.Supplier<PlaybackRouteEvidence.Kind> read=()->{calls[0]++;return PlaybackRouteEvidence.Kind.BLUETOOTH;};
        PlaybackRouteEvidence.Request r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->current[0],read)==PlaybackRouteEvidence.Kind.BLUETOOTH&&calls[0]==1,"current bounded read");
        // A completed category is historical. Delayed UI delivery, or scrolling
        // from Read to the adjacent report/copy, does not consume another read.
        time[0]=3020;check(r.current(clock,true),"completed result survives old request deadline");
        check(r.read(clock,()->true,read)==PlaybackRouteEvidence.Kind.UNKNOWN&&calls[0]==1,"exact one read per request");
        time[0]=10019;check(r.current(clock,true),"last historical result millisecond");
        time[0]=10020;check(!r.current(clock,true),"strict ten-second expiry");
        time[0]=10019;check(!r.current(clock,true),"expiry cannot revive after clock rollback");
        time[0]=20;current[0]=false;r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->current[0],read)==PlaybackRouteEvidence.Kind.UNKNOWN&&calls[0]==1,"no read without owner");
        current[0]=true;check(!r.current(clock,true),"lost owner cannot rearm request");
        r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->current[0],()->{current[0]=false;return PlaybackRouteEvidence.Kind.USB;})==PlaybackRouteEvidence.Kind.UNKNOWN,"loss during read");
        current[0]=true;r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->current[0],()->{time[0]=3020;return PlaybackRouteEvidence.Kind.WIRED;})==PlaybackRouteEvidence.Kind.UNKNOWN,"deadline during call");
        check(!PlaybackRouteEvidence.fresh(20,19)&&!PlaybackRouteEvidence.fresh(20,3020)&&PlaybackRouteEvidence.fresh(20,3019),"strict expiry and clock regression");
        // Request deadline is strict even during the post-native owner check.
        time[0]=20;r=new PlaybackRouteEvidence.Request(20);int[] owners={0};
        check(r.read(clock,()->{if(++owners[0]==2)time[0]=3020;return true;},()->{time[0]=3019;return PlaybackRouteEvidence.Kind.WIRED;})==PlaybackRouteEvidence.Kind.UNKNOWN,
                "owner monitor delay consumes remaining request deadline");
        // A read completed at 2999ms is valid, with the result TTL anchored to
        // its native completion instead of the owner gate or UI delivery.
        time[0]=20;r=new PlaybackRouteEvidence.Request(20);owners[0]=0;
        check(r.read(clock,()->{if(++owners[0]==2)time[0]=3019;return true;},()->{time[0]=3018;return PlaybackRouteEvidence.Kind.WIRED;})==PlaybackRouteEvidence.Kind.WIRED,"last bounded read");
        time[0]=13017;check(r.current(clock,true),"receipt based on actual read completion");
        time[0]=13018;check(!r.current(clock,true),"owner check cannot extend result lifetime");
        time[0]=20;r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->true,()->{time[0]=3019;return PlaybackRouteEvidence.Kind.USB;})==PlaybackRouteEvidence.Kind.USB,"2999ms native read accepted");
        time[0]=13018;check(r.current(clock,true),"9999ms result accepted");
        time[0]=13019;check(!r.current(clock,true),"10000ms result expires");
        time[0]=3020;r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->true,read)==PlaybackRouteEvidence.Kind.UNKNOWN&&calls[0]==1,"expired before native read");
        time[0]=100;r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->true,()->{time[0]=99;return PlaybackRouteEvidence.Kind.USB;})==PlaybackRouteEvidence.Kind.UNKNOWN,"clock regression inside vendor read even if above request start");
        time[0]=100;r=new PlaybackRouteEvidence.Request(20);check(r.current(clock,true),"pending high-water");
        time[0]=99;check(r.read(clock,()->true,read)==PlaybackRouteEvidence.Kind.UNKNOWN&&calls[0]==1,"regressing pending time cannot begin native read");
        time[0]=20;r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->true,read)==PlaybackRouteEvidence.Kind.BLUETOOTH,"fresh result for scroll/focus fixture");
        time[0]=500;check(r.current(clock,true),"same owner and focused section");
        check(!r.current(clock,false)&&!r.current(clock,true),"leaving the report section or losing focus permanently retires receipt");
        time[0]=20;r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->true,read)==PlaybackRouteEvidence.Kind.BLUETOOTH,"fresh result for receipt regression");
        time[0]=500;check(r.current(clock,true),"result high-water");time[0]=499;
        check(!r.current(clock,true),"regressing result clock retires receipt");time[0]=501;check(!r.current(clock,true),"retired result cannot revive");
        time[0]=20;r=new PlaybackRouteEvidence.Request(20);r.cancel();int countBeforeCancel=calls[0];
        check(r.read(clock,()->true,read)==PlaybackRouteEvidence.Kind.UNKNOWN&&calls[0]==countBeforeCancel,"cancel before native read");
        final PlaybackRouteEvidence.Request entering=new PlaybackRouteEvidence.Request(20);
        check(entering.read(clock,()->true,()->{entering.cancel();return PlaybackRouteEvidence.Kind.SPEAKER;})==PlaybackRouteEvidence.Kind.UNKNOWN&&!entering.current(clock,true),"vendor completion after UI cancellation cannot publish");
        r=new PlaybackRouteEvidence.Request(20);
        check(r.read(clock,()->true,()->{throw new IllegalStateException();})==PlaybackRouteEvidence.Kind.UNKNOWN&&!r.current(clock,true),"vendor failure");
        r=new PlaybackRouteEvidence.Request(20);check(r.read(clock,()->true,()->null)==PlaybackRouteEvidence.Kind.UNKNOWN&&!r.current(clock,true),"missing category");
        r=new PlaybackRouteEvidence.Request(20);check(r.read(clock,()->true,()->PlaybackRouteEvidence.Kind.UNKNOWN)==PlaybackRouteEvidence.Kind.UNKNOWN&&!r.current(clock,true),"unknown category has no historical receipt");
        r=new PlaybackRouteEvidence.Request(-1);check(!r.current(clock,true),"invalid request clock");
        blockedReadCancellation();
        System.out.println("PlaybackRouteEvidenceTest PASS");
    }
}
